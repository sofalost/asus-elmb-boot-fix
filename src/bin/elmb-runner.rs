// Logon runner: Windows-subsystem binary (no console window) that enables
// ELMB and appends to %LOCALAPPDATA%\elmb_boot.log like `elmb enable`.
#![windows_subsystem = "windows"]

#[cfg(not(windows))]
use elmb_boot_fix::{Ddc, READ_FAILED};
use elmb_boot_fix::{enable, log_to_file};
use std::env;
use std::path::PathBuf;
use std::time::Duration;

fn log_path() -> Option<PathBuf> {
    env::var("LOCALAPPDATA")
        .ok()
        .map(|d| PathBuf::from(d).join("elmb_boot.log"))
}

fn log(message: &str) {
    if let Some(p) = log_path() {
        log_to_file(&p, message);
    }
}

#[cfg(not(windows))]
struct NoDdc;

#[cfg(not(windows))]
impl Ddc for NoDdc {
    fn monitors(&mut self) -> Result<Vec<elmb_boot_fix::Monitor>, String> {
        Err("DDC/CI is only supported on Windows".to_string())
    }
    fn read_elmb(&mut self, _handle: usize) -> u32 {
        READ_FAILED
    }
    fn write_elmb(&mut self, _handle: usize, _value: u32) -> bool {
        false
    }
}

fn main() {
    #[cfg(windows)]
    let mut ddc = elmb_boot_fix::windows_backend::WindowsDdc::default();
    #[cfg(not(windows))]
    let mut ddc = NoDdc;
    enable(
        &mut ddc,
        &mut |d: Duration| std::thread::sleep(d),
        &mut |m: &str| log(m),
    );
}
