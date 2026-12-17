// Windows companion for the optional native light mode. Uses only the Go
// standard library and Win32. No local network listener or shell commands.
package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"unsafe"
)

var (
	user   = syscall.NewLazyDLL("user32.dll")
	shell  = syscall.NewLazyDLL("shell32.dll")
	kernel = syscall.NewLazyDLL("kernel32.dll")
)

func wide(s string) *uint16 { return syscall.StringToUTF16Ptr(s) }

func image(h syscall.Handle) string {
	var buf [32768]uint16
	n := uint32(len(buf))
	ok, _, _ := kernel.NewProc("QueryFullProcessImageNameW").Call(uintptr(h), 0, uintptr(unsafe.Pointer(&buf[0])), uintptr(unsafe.Pointer(&n)))
	if ok == 0 {
		return ""
	}
	return syscall.UTF16ToString(buf[:n])
}

// Pin the process handle before checking its image and creation time. A stale
// PID alone must never give permission to terminate another process.
func openCore(pid string, stop bool) (syscall.Handle, string) {
	n, err := strconv.ParseUint(pid, 10, 32)
	if err != nil {
		os.Exit(2)
	}
	var access uint32 = 0x1000 | 0x100000 // QUERY_LIMITED_INFORMATION | SYNCHRONIZE
	if stop {
		access |= syscall.PROCESS_TERMINATE
	}
	h, err := syscall.OpenProcess(access, false, uint32(n))
	if err != nil {
		os.Exit(3)
	}
	exe, err := os.Executable()
	if err != nil {
		os.Exit(4)
	}
	dir := filepath.Join(filepath.Dir(exe), "..", "sidecar")
	path := image(h)
	if !strings.EqualFold(path, filepath.Join(dir, "mihomo.exe")) && !strings.EqualFold(path, filepath.Join(dir, "mihomo-alpha.exe")) {
		os.Exit(4)
	}
	var created, exit, kernelTime, userTime syscall.Filetime
	if syscall.GetProcessTimes(h, &created, &exit, &kernelTime, &userTime) != nil {
		os.Exit(4)
	}
	return h, fmt.Sprintf("%08x%08x", created.HighDateTime, created.LowDateTime)
}

func main() {
	if len(os.Args) < 2 {
		os.Exit(2)
	}
	cmd := os.Args[1]
	if cmd == "trim" {
		// Restrict the one-shot trim to the calling Electron process.
		h, err := syscall.OpenProcess(0x0100|0x0400, false, uint32(os.Getppid()))
		if err != nil {
			os.Exit(3)
		}
		defer syscall.CloseHandle(h)
		ok, _, _ := kernel.NewProc("K32EmptyWorkingSet").Call(uintptr(h))
		if ok == 0 {
			os.Exit(4)
		}
		return
	}
	if len(os.Args) < 3 {
		os.Exit(2)
	}
	h, stamp := openCore(os.Args[2], cmd == "stop")
	defer syscall.CloseHandle(h)
	if cmd == "identify" {
		fmt.Println(stamp)
		return
	}
	if len(os.Args) < 4 || stamp != os.Args[3] {
		os.Exit(4)
	}
	switch cmd {
	case "stop":
		if syscall.TerminateProcess(h, 0) != nil {
			os.Exit(5)
		}
		result, err := syscall.WaitForSingleObject(h, 5000)
		if err != nil || result != 0 {
			os.Exit(5)
		}
	case "tray":
		if len(os.Args) != 6 {
			os.Exit(2)
		}
		parent, err := syscall.OpenProcess(0x1000, false, uint32(os.Getppid()))
		if err != nil {
			os.Exit(3)
		}
		app := image(parent)
		syscall.CloseHandle(parent)
		if app == "" {
			os.Exit(4)
		}
		runTray(h, app, os.Args[4], os.Args[5] == "zh-CN")
	default:
		os.Exit(2)
	}
}

// Full NOTIFYICONDATAW layout, including the trailing balloon icon.
type iconData struct {
	Size                uint32
	Window              uintptr
	ID, Flags, Callback uint32
	Icon                uintptr
	Tip                 [128]uint16
	State, Mask         uint32
	Info                [256]uint16
	Timeout             uint32
	Title               [64]uint16
	InfoFlags           uint32
	GUID                [16]byte
	Balloon             uintptr
}
type point struct{ X, Y int32 }
type message struct {
	Window  uintptr
	Msg     uint32
	W, L    uintptr
	Time    uint32
	Pos     point
	Private uint32
}

func runTray(core syscall.Handle, app, marker string, chinese bool) {
	runtime.LockOSThread()
	const notify = 0x8001
	hwnd, _, _ := user.NewProc("CreateWindowExW").Call(0, uintptr(unsafe.Pointer(wide("STATIC"))), uintptr(unsafe.Pointer(wide("Mihomo Party"))), 0x80000000, 0, 0, 0, 0, 0, 0, 0, 0)
	if hwnd == 0 {
		os.Exit(6)
	}
	var data iconData
	data.Size = uint32(unsafe.Sizeof(data))
	data.Window = hwnd
	data.ID = 1
	data.Callback = notify
	data.Flags = 7
	data.Icon, _, _ = shell.NewProc("ExtractIconW").Call(0, uintptr(unsafe.Pointer(wide(app))), 0)
	if data.Icon <= 1 {
		data.Icon, _, _ = user.NewProc("LoadIconW").Call(0, 32512)
	}
	copy(data.Tip[:], syscall.StringToUTF16("Mihomo Party"))
	icon := func(action uintptr) bool {
		ok, _, _ := shell.NewProc("Shell_NotifyIconW").Call(action, uintptr(unsafe.Pointer(&data)))
		return ok != 0
	}
	launch := func(page string) {
		cmd := exec.Command(app, "--light-page="+page)
		cmd.Dir = filepath.Dir(app)
		if cmd.Start() == nil {
			cmd.Process.Release()
		}
	}
	pages := []string{"proxies", "sysproxy", "tun", "connections", "settings"}
	labels := []string{"Open Mihomo Party", "System proxy…", "TUN…", "Connections…", "Settings…"}
	if chinese {
		labels = []string{"打开 Mihomo Party", "系统代理…", "虚拟网卡…", "连接…", "设置…"}
	}
	menu, _, _ := user.NewProc("CreatePopupMenu").Call()
	for i, label := range labels {
		user.NewProc("AppendMenuW").Call(menu, 0, uintptr(i+1), uintptr(unsafe.Pointer(wide(label))))
	}
	taskbar, _, _ := user.NewProc("RegisterWindowMessageW").Call(uintptr(unsafe.Pointer(wide("TaskbarCreated"))))
	var old uintptr
	callback := syscall.NewCallback(func(win, msg, w, l uintptr) uintptr {
		switch msg {
		case taskbar:
			icon(0)
		case notify:
			switch l {
			case 0x203:
				launch("proxies") // WM_LBUTTONDBLCLK
			case 0x205:
				var pos point
				user.NewProc("GetCursorPos").Call(uintptr(unsafe.Pointer(&pos)))
				user.NewProc("SetForegroundWindow").Call(win)
				id, _, _ := user.NewProc("TrackPopupMenu").Call(menu, 0x102, uintptr(pos.X), uintptr(pos.Y), 0, win, 0)
				if id > 0 && id <= uintptr(len(pages)) {
					launch(pages[id-1])
				}
			}
		case 0x113: // WM_TIMER
			if _, err := os.Stat(marker); os.IsNotExist(err) {
				user.NewProc("PostQuitMessage").Call(0)
				return 0
			}
			if status, err := syscall.WaitForSingleObject(core, 0); err == nil && status == 0 {
				launch("proxies")
				user.NewProc("PostQuitMessage").Call(0)
			}
		default:
			result, _, _ := user.NewProc("CallWindowProcW").Call(old, win, msg, w, l)
			return result
		}
		return 0
	})
	setProc := "SetWindowLongPtrW"
	if unsafe.Sizeof(uintptr(0)) == 4 {
		setProc = "SetWindowLongW"
	}
	old, _, _ = user.NewProc(setProc).Call(hwnd, ^uintptr(3), callback)
	timer, _, _ := user.NewProc("SetTimer").Call(hwnd, 1, 1000, 0)
	if old == 0 || timer == 0 || !icon(0) {
		os.Exit(6)
	}
	fmt.Println("ready")
	var m message
	for {
		status, _, _ := user.NewProc("GetMessageW").Call(uintptr(unsafe.Pointer(&m)), 0, 0, 0)
		if int32(status) <= 0 {
			break
		}
		user.NewProc("DispatchMessageW").Call(uintptr(unsafe.Pointer(&m)))
	}
	icon(2)
}
