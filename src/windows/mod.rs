mod ipc;
mod process;
mod tray;

use crate::protocol::*;
use anyhow::{bail, ensure, Context, Result};
use process::Process;
use std::{
    io::Write,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    time::Duration,
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

#[derive(Debug)]
pub struct Exit(pub i32);
impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "helper error {}", self.0)
    }
}
impl std::error::Error for Exit {}
fn check(ok: i32) -> Result<()> {
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
unsafe fn owned(h: HANDLE) -> Result<OwnedHandle> {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(OwnedHandle::from_raw_handle(h))
}
fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

pub fn run() -> Result<()> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    let cmd = a.first().context(Exit(2))?.as_str();
    match (cmd, a.len()) {
        ("--version", 1) => {
            writeln!(
                std::io::stdout(),
                "mihomo-helper {}",
                env!("CARGO_PKG_VERSION")
            )?;
            return Ok(());
        }
        ("serve", 1) => {
            let host = Process::parent()?;
            let hello = ipc::hello()?;
            hello.validate()?;
            let core = Process::core(&hello.core, false, &host)?;
            return tray::run(host, core, &hello);
        }
        ("inspect", 2) | ("stop-core", 3) => (),
        _ => bail!(Exit(2)),
    }
    let pid = a[1].parse().context(Exit(2))?;
    ensure!(pid != 0, Exit(2));
    let host = Process::parent()?;
    let core = match a.get(2) {
        Some(stamp) => Process::core(
            &Core {
                pid,
                stamp: stamp.clone(),
            },
            true,
            &host,
        ),
        None => Process::inspect(pid, &host),
    }
    .map_err(|e| {
        if Process::gone(pid) {
            anyhow::Error::new(Exit(7))
        } else if e.is::<Exit>() {
            e
        } else {
            e.context(Exit(4))
        }
    })?;
    if cmd == "stop-core" {
        let h = core.handle.as_raw_handle();
        unsafe {
            if TerminateProcess(h, 0) == 0 {
                let error = std::io::Error::last_os_error();
                if WaitForSingleObject(h, 0) == WAIT_OBJECT_0 {
                    bail!(Exit(7))
                }
                return Err(error).context(Exit(5));
            }
            if WaitForSingleObject(h, 5000) != WAIT_OBJECT_0 {
                bail!(Exit(5))
            }
        }
    } else {
        writeln!(std::io::stdout(), "{}", core.stamp)?;
    }
    Ok(())
}
