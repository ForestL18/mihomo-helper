// Marker-based handoff for clients using the original tray command.
use super::*;
use windows_sys::Win32::Storage::FileSystem::*;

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
