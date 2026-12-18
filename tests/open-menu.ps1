# Send a tray notification only to the temporary Helper under test. Wait for
# TrackPopupMenu to enter the nested menu loop before testing status/release.
$ErrorActionPreference = 'Stop'
Add-Type -Name Tray -Namespace Probe -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string name, string caption);
[DllImport("user32.dll")]
static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
[DllImport("user32.dll")]
static extern bool PostMessageW(IntPtr window, uint msg, IntPtr wParam, IntPtr lParam);
[StructLayout(LayoutKind.Sequential)]
struct GuiThreadInfo {
    public uint size, flags;
    public IntPtr active, focus, capture, menuOwner, moveSize, caret;
    public int left, top, right, bottom;
}
[DllImport("user32.dll")]
static extern bool GetGUIThreadInfo(uint thread, ref GuiThreadInfo info);

public static void Open(uint helperPid) {
    IntPtr hwnd = IntPtr.Zero;
    while ((hwnd = FindWindowEx(IntPtr.Zero, hwnd, "MihomoHelperTray", null)) != IntPtr.Zero) {
        uint pid;
        uint thread = GetWindowThreadProcessId(hwnd, out pid);
        if (pid != helperPid) continue;
        if (!PostMessageW(hwnd, 0x8001, (IntPtr)1, (IntPtr)0x205))
            throw new Exception("Failed to post WM_RBUTTONUP");
        var info = new GuiThreadInfo();
        info.size = (uint)Marshal.SizeOf(info);
        for (int i = 0; i < 100; i++) {
            if (GetGUIThreadInfo(thread, ref info) && info.menuOwner == hwnd) return;
            System.Threading.Thread.Sleep(20);
        }
        throw new Exception("The tray menu did not open");
    }
    throw new Exception("No test tray window");
}
'@
[Probe.Tray]::Open([uint32]$env:TEST_HELPER_PID)
