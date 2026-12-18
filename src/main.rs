#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(any(windows, test))]
mod protocol;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    if let Err(e) = windows::run() {
        eprintln!("{e:#}");
        std::process::exit(e.downcast_ref::<windows::Exit>().map_or(6, |e| e.0));
    }
}
#[cfg(not(windows))]
fn main() {
    eprintln!("mihomo-helper requires Windows");
    std::process::exit(2);
}
