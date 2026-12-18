#![cfg_attr(windows, windows_subsystem = "windows")]
use std::io::Write;
#[cfg(any(windows, test))]
mod protocol;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    if let Err(e) = windows::run() {
        let _ = writeln!(std::io::stderr(), "{e:#}");
        std::process::exit(e.downcast_ref::<windows::Exit>().map_or(6, |e| e.0));
    }
}
#[cfg(not(windows))]
fn main() {
    let _ = writeln!(std::io::stderr(), "mihomo-helper requires Windows");
    std::process::exit(2);
}
