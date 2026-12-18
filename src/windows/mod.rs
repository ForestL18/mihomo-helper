mod ipc;
mod legacy;
mod process;
mod tray;

use crate::protocol::*;
use anyhow::{bail, ensure, Context, Result};
use process::Process;
use std::{
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{ProcessStatus::K32EmptyWorkingSet, Threading::*},
};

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
            println!("mihomo-helper {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        ("trim", 1) => {
            let parent =
                Process::parent(PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION).context(Exit(3))?;
            return unsafe {
                check(K32EmptyWorkingSet(parent.handle.as_raw_handle())).context(Exit(4))
            };
        }
        ("serve", 1) => {
            let host = Process::parent(0)?;
            let hello = ipc::hello()?;
            hello.validate()?;
            let core = Process::core(
                &hello.core,
                false,
                host.path.parent().context(Exit(4))?,
                false,
            )?;
            return tray::run(host, core, hello, None);
        }
        ("identify" | "inspect", 2) | ("stop" | "stop-core", 3) | ("tray", 5) => (),
        _ => bail!(Exit(2)),
    }
    let identity = Core {
        pid: a[1].parse().context(Exit(2))?,
        stamp: a.get(2).cloned().unwrap_or_default(),
    };
    if a.len() > 2 && identity.stamp.len() != 16 {
        bail!(Exit(4))
    }
    let legacy = !matches!(cmd, "inspect" | "stop-core");
    let root = if legacy {
        std::env::current_exe()?
            .parent()
            .context(Exit(4))?
            .join("../sidecar")
    } else {
        Process::parent(0)?
            .path
            .parent()
            .context(Exit(4))?
            .to_owned()
    };
    let stop = matches!(cmd, "stop" | "stop-core");
    let core = Process::core(&identity, stop, &root, legacy).map_err(|e| {
        if e.is::<Exit>() {
            e
        } else {
            e.context(Exit(4))
        }
    })?;
    if stop {
        let h = core.handle.as_raw_handle();
        unsafe {
            check(TerminateProcess(h, 0)).context(Exit(5))?;
            if WaitForSingleObject(h, 5000) != WAIT_OBJECT_0 {
                bail!(Exit(5))
            }
        }
    } else if cmd == "tray" {
        let host = Process::parent(0)?;
        tray::run(
            host,
            core,
            legacy::config(identity, &a[4]),
            Some(legacy::Watch::new(Path::new(&a[3]))?),
        )?;
    } else {
        println!("{}", core.stamp);
    }
    Ok(())
}
