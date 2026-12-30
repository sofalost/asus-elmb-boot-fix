#[cfg(not(windows))]
use elmb_boot_fix::READ_FAILED;
use elmb_boot_fix::{Ddc, enable, install_should_abort, log_to_file, probe};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "Usage: elmb <probe|enable|install|uninstall>
  probe      read-only: report which monitors answer VCP 0xEE
  enable     write 0xEE = 1 with retries (logs to %LOCALAPPDATA%\\elmb_boot.log)
  install    copy binaries to %USERPROFILE%\\Tools\\elmb and run at logon
  uninstall  remove the Startup shortcut and %USERPROFILE%\\Tools\\elmb";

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

fn run_probe(ddc: &mut dyn Ddc) -> ExitCode {
    match probe(ddc) {
        Ok((outcome, lines)) => {
            for l in lines {
                println!("{l}");
            }
            ExitCode::from(outcome.exit_code() as u8)
        }
        Err(e) => {
            eprintln!("probe error: {e}");
            ExitCode::from(1)
        }
    }
}

fn run_enable(ddc: &mut dyn Ddc) -> ExitCode {
    let mut log_line = |m: &str| log(m);
    enable(ddc, &mut |d: Duration| std::thread::sleep(d), &mut log_line);
    ExitCode::SUCCESS
}

#[cfg(windows)]
fn make_windows_ddc() -> elmb_boot_fix::windows_backend::WindowsDdc {
    elmb_boot_fix::windows_backend::WindowsDdc
}

#[cfg(not(windows))]
fn make_windows_ddc() -> UnsupportedDdc {
    UnsupportedDdc
}

#[cfg(not(windows))]
struct UnsupportedDdc;

#[cfg(not(windows))]
impl Ddc for UnsupportedDdc {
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

fn startup_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        elmb_boot_fix::windows_backend::startup_dir()
    }
    #[cfg(not(windows))]
    {
        Err("Startup folder is only available on Windows".to_string())
    }
}

fn target_dir() -> Result<PathBuf, String> {
    let profile = env::var("USERPROFILE").map_err(|_| "USERPROFILE not set".to_string())?;
    Ok(PathBuf::from(profile).join("Tools").join("elmb"))
}

fn copy_file_overwrite(src: &Path, dst: &Path) -> Result<(), String> {
    fs::copy(src, dst)
        .map(|_| ())
        .map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))
}

fn run_install(ddc: &mut dyn Ddc) -> ExitCode {
    println!("Checking monitors...");
    let outcome = match probe(ddc) {
        Ok((outcome, lines)) => {
            for l in lines {
                println!("{l}");
            }
            outcome
        }
        Err(e) => {
            eprintln!("probe error: {e}");
            return ExitCode::from(1);
        }
    };
    if install_should_abort(&outcome) {
        println!();
        println!("Install aborted: no monitor implements VCP 0xEE.");
        return ExitCode::SUCCESS;
    }

    let target = match target_dir() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("install error: {e}");
            return ExitCode::from(1);
        }
    };
    let startup = match startup_dir() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("install error: {e}");
            return ExitCode::from(1);
        }
    };
    let current = match env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("install error: current exe: {e}");
            return ExitCode::from(1);
        }
    };
    let exe_dir = current.parent().unwrap_or(Path::new(".")).to_path_buf();
    let src_elmb = if current
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("elmb"))
    {
        current.clone()
    } else {
        exe_dir.join("elmb.exe")
    };
    let src_runner = exe_dir.join("elmb-runner.exe");
    if let Err(e) = fs::create_dir_all(&target) {
        eprintln!("install error: create {}: {e}", target.display());
        return ExitCode::from(1);
    }
    let dst_elmb = target.join("elmb.exe");
    let dst_runner = target.join("elmb-runner.exe");
    if let Err(e) = copy_file_overwrite(&src_elmb, &dst_elmb) {
        eprintln!("install error: {e}");
        return ExitCode::from(1);
    }
    let has_runner = src_runner.exists();
    if has_runner && let Err(e) = copy_file_overwrite(&src_runner, &dst_runner) {
        eprintln!("install error: {e}");
        return ExitCode::from(1);
    }
    let lnk = startup.join("elmb.lnk");
    let link_res = if has_runner {
        link_startup(&lnk, &dst_runner, "", &target)
    } else {
        link_startup(&lnk, &dst_elmb, "enable", &target)
    };
    if let Err(e) = link_res {
        eprintln!("install error: {e}");
        return ExitCode::from(1);
    }

    println!();
    println!("Installed:");
    println!("  binaries : {}", target.display());
    println!("  startup  : {}", lnk.display());
    println!();
    println!("Enabling ELMB now (first run, may take up to ~45 s)...");
    let _ = run_enable(ddc);
    match log_path() {
        Some(p) => println!("Done. Log: {}", p.display()),
        None => println!("Done."),
    }
    ExitCode::SUCCESS
}

#[cfg(windows)]
fn link_startup(lnk: &Path, target: &Path, args: &str, wd: &Path) -> Result<(), String> {
    elmb_boot_fix::windows_backend::create_startup_shortcut(lnk, target, args, wd)
}

#[cfg(not(windows))]
fn link_startup(_lnk: &Path, _target: &Path, _args: &str, _wd: &Path) -> Result<(), String> {
    Err("Startup shortcut is only supported on Windows".to_string())
}

fn run_uninstall() -> ExitCode {
    let startup = match startup_dir() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("uninstall error: {e}");
            return ExitCode::from(1);
        }
    };
    let target = match target_dir() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("uninstall error: {e}");
            return ExitCode::from(1);
        }
    };
    let lnk = startup.join("elmb.lnk");
    let _ = fs::remove_file(&lnk);
    let _ = fs::remove_dir_all(&target);
    println!("Removed {} and {}", lnk.display(), target.display());
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let arg = env::args().nth(1);
    match arg.as_deref() {
        Some("probe") => run_probe(&mut make_windows_ddc()),
        Some("enable") | None => run_enable(&mut make_windows_ddc()),
        Some("install") => run_install(&mut make_windows_ddc()),
        Some("uninstall") => run_uninstall(),
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("unknown command: {other}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
