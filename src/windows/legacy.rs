// v0.1 Party adapter. Directory notifications replace the old one-second timer.
use super::*;
use windows_sys::Win32::Storage::FileSystem::*;

pub fn config(core: Core, lang: &str) -> Hello {
    let labels = if lang == "zh-CN" {
        [
            "打开 Mihomo Party",
            "系统代理…",
            "虚拟网卡…",
            "连接…",
            "设置…",
        ]
    } else {
        [
            "Open Mihomo Party",
            "System proxy…",
            "TUN…",
            "Connections…",
            "Settings…",
        ]
    };
    let menu = ["proxies", "sysproxy", "tun", "connections", "settings"]
        .into_iter()
        .zip(labels)
        .map(|(id, label)| Item {
            id: id.into(),
            label: label.into(),
            args: vec![format!("--light-page={id}")],
        })
        .collect();
    Hello {
        core,
        version: 0,
        kind: "legacy".into(),
        app_id: String::new(),
        session_id: String::new(),
        tray: Tray {
            tooltip: "Mihomo Party".into(),
            menu,
            double_click: "proxies".into(),
            on_core_exit: Some("proxies".into()),
            icon: None,
        },
    }
}

pub struct Watch {
    pub handle: HANDLE,
    file: PathBuf,
}
impl Watch {
    pub fn new(path: &Path) -> Result<Self> {
        let file = path.canonicalize()?;
        let dir = wide(file.parent().context(Exit(4))?);
        let handle =
            unsafe { FindFirstChangeNotificationW(dir.as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME) };
        ensure!(handle != INVALID_HANDLE_VALUE, "cannot watch marker");
        let w = Self { handle, file };
        ensure!(w.present(), "missing marker");
        Ok(w)
    }
    pub fn present(&self) -> bool {
        self.file.is_file()
    }
    pub fn changed(&self) -> Result<bool> {
        unsafe { check(FindNextChangeNotification(self.handle))? };
        Ok(!self.present())
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.handle);
        }
    }
}
