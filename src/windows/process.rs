use super::*;
use std::os::windows::ffi::OsStringExt;
use windows_sys::Win32::{
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
        TOKEN_USER,
    },
    System::{Diagnostics::ToolHelp::*, RemoteDesktop::ProcessIdToSessionId},
};

pub struct Process {
    pub handle: OwnedHandle,
    pub path: PathBuf,
    pub stamp: String,
}

pub fn user_sid(h: HANDLE) -> Result<String> {
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(h, TOKEN_QUERY, &mut token))?;
        let token = owned(token)?;
        let mut n = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut n);
        ensure!(
            n as usize >= size_of::<TOKEN_USER>(),
            "cannot read user token"
        );
        let mut buf = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            n,
            &mut n,
        ))?;
        let mut ptr = null_mut();
        check(ConvertSidToStringSidW(
            (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            &mut ptr,
        ))?;
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        LocalFree(ptr.cast());
        Ok(sid)
    }
}

fn stamp(h: HANDLE) -> Result<String> {
    unsafe {
        let mut t = [FILETIME::default(); 4];
        check(GetProcessTimes(
            h, &mut t[0], &mut t[1], &mut t[2], &mut t[3],
        ))?;
        Ok(format!(
            "{:08x}{:08x}",
            t[0].dwHighDateTime, t[0].dwLowDateTime
        ))
    }
}

impl Process {
    // A denied OpenProcess(PROCESS_TERMINATE) says nothing about liveness.
    // Only an absent PID or a signaled process is safe to forget.
    pub fn gone(pid: u32) -> bool {
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if h.is_null() {
                return pid != 0 && GetLastError() == ERROR_INVALID_PARAMETER;
            }
            let handle = OwnedHandle::from_raw_handle(h);
            WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_OBJECT_0
        }
    }

    pub fn open(pid: u32, extra: u32) -> Result<Self> {
        unsafe {
            let handle = owned(OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | extra,
                0,
                pid,
            ))
            .context(Exit(3))?;
            let h = handle.as_raw_handle();
            let mut path = [0u16; 32768];
            let mut n = path.len() as u32;
            check(QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut n))?;
            let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..n as usize]));
            let mut session = 0;
            let mut ours = 0;
            check(ProcessIdToSessionId(pid, &mut session))?;
            check(ProcessIdToSessionId(std::process::id(), &mut ours))?;
            ensure!(
                ours == session && user_sid(h)? == user_sid(GetCurrentProcess())?,
                "different Windows user or session"
            );
            let p = Self {
                handle,
                path,
                stamp: stamp(h)?,
            };
            ensure!(p.alive(), "process has exited");
            Ok(p)
        }
    }

    pub fn parent() -> Result<Self> {
        unsafe {
            let snapshot = owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0))?;
            let mut e = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as _,
                ..Default::default()
            };
            check(Process32FirstW(snapshot.as_raw_handle(), &mut e))?;
            while e.th32ProcessID != std::process::id() {
                check(Process32NextW(snapshot.as_raw_handle(), &mut e))?;
            }
            let p = Self::open(e.th32ParentProcessID, 0)?;
            ensure!(p.stamp <= stamp(GetCurrentProcess())?, "stale parent PID");
            Ok(p)
        }
    }

    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }

    pub fn core(identity: &Core, stop: bool, host: &Process) -> Result<Self> {
        let p = Self::open_core(identity.pid, stop, host)?;
        ensure!(identity.stamp == p.stamp, "core stamp mismatch");
        Ok(p)
    }

    pub fn inspect(pid: u32, host: &Process) -> Result<Self> {
        Self::open_core(pid, false, host)
    }

    fn open_core(pid: u32, stop: bool, host: &Process) -> Result<Self> {
        let p = Self::open(pid, if stop { PROCESS_TERMINATE } else { 0 })?;
        let dir = host.path.parent().context(Exit(4))?.canonicalize()?;
        let path = p.path.canonicalize()?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        ensure!(
            matches!(name.as_str(), "mihomo.exe" | "mihomo-alpha.exe"),
            "unexpected core name"
        );
        ensure!(
            dir.parent().is_some() && path.starts_with(&dir),
            "core outside application directory"
        );
        Ok(p)
    }
}
