use super::*;
use std::{
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc, Arc,
    },
    thread,
    time::Instant,
};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const NOTIFY: u32 = WM_APP + 1;
const PROBE: u32 = WM_APP + 2;
const RESTORE: u32 = WM_APP + 3;
const MOUSE: u32 = WM_APP + 4;
static TASKBAR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == TASKBAR.load(std::sync::atomic::Ordering::Relaxed) {
        PostMessageW(hwnd, RESTORE, 0, 0);
        return 0;
    }
    if msg == NOTIFY {
        // Shell callbacks can also arrive synchronously, including during menu tracking.
        PostMessageW(hwnd, MOUSE, w, l);
        return 0;
    }
    if msg == WM_CLOSE {
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}

struct Window {
    icon: NOTIFYICONDATAW,
    menu: HMENU,
    owned_icon: bool,
}

impl Window {
    fn create(t: &Tray, app: &Path) -> Result<Self> {
        unsafe {
            let msg = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            ensure!(msg != 0, "taskbar message");
            TASKBAR.store(msg, std::sync::atomic::Ordering::Relaxed);
            let name = wide("MihomoHelperTray");
            let instance = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            ensure!(RegisterClassW(&class) != 0, "register tray window");
            let hwnd = CreateWindowExW(
                0,
                name.as_ptr(),
                name.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            ensure!(!hwnd.is_null(), "create tray window");
            let mut win = Self {
                icon: NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as _,
                    hWnd: hwnd,
                    uID: 1,
                    uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                    uCallbackMessage: NOTIFY,
                    ..Default::default()
                },
                menu: CreatePopupMenu(),
                owned_icon: false,
            };
            ensure!(!win.menu.is_null(), "create menu");
            let mut icon = if let Some(file) = &t.icon {
                let root = app.parent().context(Exit(4))?.canonicalize()?;
                let path = root.join(file).canonicalize()?;
                ensure!(path.parent() == Some(&root), "invalid icon path");
                LoadImageW(
                    null_mut(),
                    wide(path).as_ptr(),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                )
            } else {
                ExtractIconW(instance, wide(app).as_ptr(), 0)
            };
            if icon as usize <= 1 {
                icon = LoadIconW(null_mut(), IDI_APPLICATION)
            } else {
                win.owned_icon = true
            }
            ensure!(!icon.is_null(), "load icon");
            win.icon.hIcon = icon;
            let mut tip = [0u16; 128];
            let text = wide(&t.tooltip);
            tip[..text.len()].copy_from_slice(&text);
            win.icon.szTip = tip;
            for (i, item) in t.menu.iter().enumerate() {
                check(AppendMenuW(
                    win.menu,
                    MF_STRING,
                    i + 1,
                    wide(item.label.replace('&', "&&")).as_ptr(),
                ))?;
            }
            win.add()?;
            check(PostMessageW(hwnd, PROBE, 0, 0))?;
            Ok(win)
        }
    }
    fn add(&self) -> Result<()> {
        unsafe { check(Shell_NotifyIconW(NIM_ADD, &self.icon)).context("register tray icon") }
    }
    fn choose(&self) -> Option<usize> {
        unsafe {
            let mut pos = POINT::default();
            if GetCursorPos(&mut pos) == 0 {
                return None;
            }
            SetForegroundWindow(self.icon.hWnd);
            let id = TrackPopupMenu(
                self.menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pos.x,
                pos.y,
                0,
                self.icon.hWnd,
                null_mut(),
            );
            PostMessageW(self.icon.hWnd, WM_NULL, 0, 0);
            (id as usize).checked_sub(1)
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.icon);
            if self.owned_icon {
                DestroyIcon(self.icon.hIcon);
            }
            DestroyMenu(self.menu);
            DestroyWindow(self.icon.hWnd);
        }
    }
}

fn launch(app: &Path, item: &Item) {
    if let Some(dir) = app.parent() {
        // The handshake pipes belong to the previous host, which has already exited.
        if let Err(e) = Command::new(app)
            .current_dir(dir)
            .args(&item.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = writeln!(std::io::stderr(), "cannot open host: {e}");
        }
    }
}
fn launch_id(app: &Path, t: &Tray, id: &str) {
    if let Some(item) = t.menu.iter().find(|i| i.id == id) {
        launch(app, item)
    }
}

// TrackPopupMenu runs a nested message loop until the user makes a choice.
// Keep all HWND/HMENU operations on this thread and all protocol waits off it.
const PENDING: u8 = 0;
const ACTIVE: u8 = 1;
const CLOSING: u8 = 2;
struct TrayUi {
    hwnd: HWND,
    state: Arc<AtomicU8>,
    worker: thread::JoinHandle<()>,
}

impl TrayUi {
    fn start(tray: Tray, app: PathBuf) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(AtomicU8::new(PENDING));
        let ui_state = state.clone();
        let worker = thread::Builder::new().spawn(move || {
            let win = match Window::create(&tray, &app) {
                Ok(win) => win,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            };
            let mut msg = MSG::default();
            while ui_state.load(Ordering::Acquire) != CLOSING {
                unsafe {
                    if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                        return;
                    }
                    match msg.message {
                        PROBE => {
                            if tx.send(Ok(win.icon.hWnd as usize)).is_err() {
                                return;
                            }
                        }
                        RESTORE => {
                            let _ = win.add();
                        }
                        MOUSE if ui_state.load(Ordering::Acquire) == ACTIVE => {
                            let item = match msg.lParam as u32 {
                                WM_LBUTTONDBLCLK => {
                                    tray.menu.iter().find(|i| i.id == tray.double_click)
                                }
                                WM_RBUTTONUP => win.choose().and_then(|i| tray.menu.get(i)),
                                _ => None,
                            };
                            // A release or core exit may have cancelled an open menu.
                            if let Some(item) = item {
                                if ui_state.load(Ordering::Acquire) == ACTIVE {
                                    launch(&app, item);
                                }
                            }
                        }
                        _ => {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
            }
        })?;
        let hwnd = rx
            .recv_timeout(Duration::from_secs(5))
            .context("tray probe failed")?? as HWND;
        Ok(Self {
            hwnd,
            state,
            worker,
        })
    }

    fn close(&self) -> Result<()> {
        if self.state.swap(CLOSING, Ordering::AcqRel) != CLOSING && !self.worker.is_finished() {
            unsafe {
                // DefWindowProc cancels active menu tracking on WM_CANCELMODE.
                // It also wakes GetMessage when there is no open menu.
                PostMessageW(self.hwnd, WM_CANCELMODE, 0, 0);
                ensure!(
                    WaitForSingleObject(self.worker.as_raw_handle(), 1500) == WAIT_OBJECT_0,
                    "tray shutdown timeout"
                );
            }
        }
        Ok(())
    }
}

impl Drop for TrayUi {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub fn run(host: Process, core: Process, h: &Hello) -> Result<()> {
    let app = host.path.as_path();
    let tray = &h.tray;
    let control = ipc::listen(&h.app_id, h.session_id.clone(), host.path.clone())?;
    let mut handles = vec![core.handle.as_raw_handle(), control.signal.raw()];
    // Hidden sessions do not depend on Explorer or register a notification icon.
    let ui = if tray.hidden {
        None
    } else {
        let ui = TrayUi::start(tray.clone(), host.path.clone())?;
        handles.push(ui.worker.as_raw_handle());
        Some(ui)
    };

    ensure!(host.alive() && core.alive(), "handoff process exited");
    let (signal, receiver) = ipc::commit()?;
    let commit_index = handles.len() as u32;
    handles.push(signal.raw());
    let mut commit = Some((signal, receiver));
    let deadline = Instant::now() + Duration::from_secs(5);
    ipc::send(h, "ready")?;
    loop {
        let active = commit.is_none();
        let ms = if active {
            INFINITE
        } else {
            deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32
        };
        ensure!(ms > 0, "handoff timeout");
        let result = unsafe { WaitForMultipleObjects(handles.len() as _, handles.as_ptr(), 0, ms) };
        ensure!(
            result < handles.len() as u32,
            "handoff timeout or wait failure"
        );
        if result == 0 {
            drop(ui);
            if active {
                if let Some(id) = &tray.on_core_exit {
                    launch_id(app, tray, id)
                }
            }
            return Ok(());
        }
        if result == 1 {
            let action = control.requests.recv()?;
            if active && action == Action::Release {
                if let Some(ui) = &ui {
                    ui.close()?;
                }
                control.responses.send((ipc::reply(h, "released"), true))?;
                let _ = control.worker.join();
                return Ok(());
            }
            control.responses.send((
                ipc::reply(h, if active { "active" } else { "pending" }),
                false,
            ))?;
            continue;
        }
        ensure!(result == commit_index, "tray thread exited");
        handles.pop();
        let (_, rx) = commit.take().context("unexpected commit")?;
        let request: Request = rx.recv()??;
        request.check(&h.session_id)?;
        ensure!(
            request.action == Action::Commit && core.alive() && host.alive(),
            "invalid commit"
        );
        if let Some(ui) = &ui {
            ui.state.store(ACTIVE, Ordering::Release);
        }
        // Once committed, keep serving even if stdout closes before ACTIVE is read.
        let _ = ipc::send(h, "active");
    }
}
