use super::*;
use std::{process::Command, time::Instant};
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
        if let Err(e) = Command::new(app).current_dir(dir).args(&item.args).spawn() {
            eprintln!("cannot open host: {e}");
        }
    }
}
fn launch_id(app: &Path, t: &Tray, id: &str) {
    if let Some(item) = t.menu.iter().find(|i| i.id == id) {
        launch(app, item)
    }
}

pub enum Handoff<'a> {
    Protocol(&'a Hello),
    Marker(&'a Tray, legacy::Watch),
}

pub fn run(host: Process, core: Process, handoff: Handoff<'_>) -> Result<()> {
    let app = host.path.as_path();
    let (tray, watch, session) = match handoff {
        Handoff::Protocol(h) => {
            let control = ipc::listen(&h.app_id, h.session_id.clone(), host.path.clone())?;
            (&h.tray, None, Some((h, control)))
        }
        Handoff::Marker(t, watch) => (t, Some(watch), None),
    };
    let win = Window::create(tray, app)?;
    let mut active = false;
    let mut commit: Option<(ipc::Signal, std::sync::mpsc::Receiver<Result<Request>>)> = None;
    let mut deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut handles = vec![core.handle.as_raw_handle()];
        if let Some(w) = &watch {
            handles.push(w.handle)
        }
        if let Some((_, c)) = &session {
            handles.push(c.signal.raw())
        }
        if let Some((event, _)) = &commit {
            handles.push(event.raw())
        }
        let ms = if active {
            INFINITE
        } else {
            deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32
        };
        ensure!(ms > 0, "handoff timeout");
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(
                handles.len() as _,
                handles.as_ptr(),
                ms,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        ensure!(
            result <= handles.len() as u32,
            "handoff timeout or wait failure"
        );
        if result == 0 {
            if active && watch.as_ref().is_none_or(|w| w.present()) {
                if let Some(id) = &tray.on_core_exit {
                    launch_id(app, tray, id)
                }
            }
            return Ok(());
        }
        if result == 1 {
            if let Some(w) = &watch {
                if w.changed()? {
                    return Ok(());
                }
            } else if let Some((h, c)) = &session {
                let action = c.requests.recv()?;
                if active && action == Action::Release {
                    drop(win);
                    let (h, c) = session.unwrap();
                    c.responses.send((ipc::reply(h, "released"), true))?;
                    let _ = c.worker.join();
                    return Ok(());
                }
                c.responses.send((
                    ipc::reply(h, if active { "active" } else { "pending" }),
                    false,
                ))?;
            }
            continue;
        }
        if result == 2 && commit.is_some() {
            let (h, _) = session.as_ref().context("missing handoff session")?;
            let (_, rx) = commit.take().unwrap();
            let request: Request = rx.recv()??;
            request.check(&h.session_id)?;
            ensure!(
                request.action == Action::Commit && core.alive() && host.alive(),
                "invalid commit"
            );
            active = true;
            // Once committed, keep serving even if stdout closes before ACTIVE is read.
            let _ = ipc::send(h, "active");
            continue;
        }
        let mut msg = MSG::default();
        unsafe {
            if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                continue;
            }
            match msg.message {
                WM_QUIT => return Ok(()),
                PROBE if !active && commit.is_none() => {
                    ensure!(host.alive() && core.alive(), "handoff process exited");
                    if let Some((h, _)) = &session {
                        commit = Some(ipc::commit()?);
                        deadline = Instant::now() + Duration::from_secs(5);
                        ipc::send(h, "ready")?;
                    } else {
                        println!("ready");
                        active = true;
                    }
                }
                RESTORE => {
                    let _ = win.add();
                }
                MOUSE if active => match msg.lParam as u32 {
                    WM_LBUTTONDBLCLK => launch_id(app, tray, &tray.double_click),
                    WM_RBUTTONUP => {
                        if let Some(item) = win.choose().and_then(|i| tray.menu.get(i)) {
                            launch(app, item)
                        }
                    }
                    _ => (),
                },
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}
