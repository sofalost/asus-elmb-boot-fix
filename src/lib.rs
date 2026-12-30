//! ELMB (Extreme Low Motion Blur) re-enable at Windows logon.
//!
//! ASUS monitors expose ELMB as manufacturer VCP code 0xEE (1 = on, 0 = off).
//! The monitor does not persist it across a cold boot, so a logon task writes
//! it back over DDC/CI.

use std::fmt::Display;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const VCP_ELMB: u8 = 0xEE;
/// Value returned by `read_elmb` when the monitor does not answer the read.
pub const READ_FAILED: u32 = 9999;
pub const MAX_ATTEMPTS: u32 = 15;
/// A monitor that refuses DDC reads is retried on attempts 1..=3 only.
pub const READ_FAILED_LAST_PENDING_ATTEMPT: u32 = 3;
pub const WRITE_SETTLE_DELAY: Duration = Duration::from_millis(500);
pub const RETRY_DELAY: Duration = Duration::from_secs(3);
pub const LOG_MAX_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub handle: usize,
    pub description: String,
}

/// DDC/CI operations needed by probe, enable and install. Implemented over
/// dxva2 on Windows and by a mock in tests.
pub trait Ddc {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String>;
    fn read_elmb(&mut self, handle: usize) -> u32;
    fn write_elmb(&mut self, handle: usize, value: u32) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    NoMonitors,
    Unsupported { total: usize },
    Supported { total: usize, supported: usize },
}

impl ProbeOutcome {
    pub fn exit_code(&self) -> i32 {
        match self {
            ProbeOutcome::NoMonitors => 1,
            ProbeOutcome::Unsupported { .. } => 2,
            ProbeOutcome::Supported { .. } => 0,
        }
    }
}

/// Read-only probe: prints one line per physical monitor and returns the lines
/// to display plus the outcome (which carries the original exit code).
pub fn probe(ddc: &mut dyn Ddc) -> Result<(ProbeOutcome, Vec<String>), String> {
    let monitors = ddc.monitors()?;
    let mut lines = Vec::new();
    lines.push(format!("Physical monitors: {}", monitors.len()));
    lines.push(String::new());
    if monitors.is_empty() {
        lines.push("No physical monitor found. Is DDC/CI enabled in the monitor OSD?".to_string());
        return Ok((ProbeOutcome::NoMonitors, lines));
    }
    let mut supported = 0usize;
    for m in &monitors {
        let cur = ddc.read_elmb(m.handle);
        if cur == READ_FAILED {
            lines.push(format!(
                "  [{}] ELMB=n/a  no answer (VCP 0xEE)",
                m.description
            ));
        } else {
            supported += 1;
            lines.push(format!(
                "  [{}] ELMB={cur}  ELMB supported (0=off, 1=on)",
                m.description
            ));
        }
    }
    lines.push(String::new());
    lines.push(format!(
        "{supported} of {} monitor(s) implement VCP 0xEE.",
        monitors.len()
    ));
    let outcome = if supported == 0 {
        lines.push(
            "This model does not expose ELMB over DDC/CI -- enable_elmb.ps1 cannot help."
                .to_string(),
        );
        ProbeOutcome::Unsupported {
            total: monitors.len(),
        }
    } else {
        ProbeOutcome::Supported {
            total: monitors.len(),
            supported,
        }
    };
    Ok((outcome, lines))
}

/// Original install.ps1 aborted only when the probe exited 2 (monitors found
/// but none implements 0xEE). With zero physical monitors it still copied the
/// files; preserve that behavior.
pub fn install_should_abort(outcome: &ProbeOutcome) -> bool {
    matches!(outcome, ProbeOutcome::Unsupported { .. })
}

fn ps_bool(v: bool) -> &'static str {
    if v { "True" } else { "False" }
}

/// Enable ELMB on every answering monitor, retrying up to 15 attempts.
/// `sleep` receives each delay (injected so tests can observe it), `log`
/// receives one line per event (without timestamp).
pub fn enable<S: FnMut(Duration), L: FnMut(&str)>(
    ddc: &mut dyn Ddc,
    sleep: &mut S,
    log: &mut L,
) -> bool {
    let mut succeeded = false;
    for i in 1..=MAX_ATTEMPTS {
        if succeeded {
            break;
        }
        match ddc.monitors() {
            Err(e) => log(&format!("attempt {i} error: {e}")),
            Ok(monitors) if monitors.is_empty() => {
                log(&format!("attempt {i} no physical monitor found"));
            }
            Ok(monitors) => {
                let mut pending = 0u32;
                for m in &monitors {
                    let cur = ddc.read_elmb(m.handle);
                    if cur == 1 {
                        log(&format!("attempt {i} [{}] already 1", m.description));
                        continue;
                    }
                    if cur == READ_FAILED {
                        log(&format!("attempt {i} [{}] read failed", m.description));
                        if i <= READ_FAILED_LAST_PENDING_ATTEMPT {
                            pending += 1;
                        }
                        continue;
                    }
                    let ok = ddc.write_elmb(m.handle, 1);
                    sleep(WRITE_SETTLE_DELAY);
                    let after = ddc.read_elmb(m.handle);
                    log(&format!(
                        "attempt {i} [{}] write={} readback={after}",
                        m.description,
                        ps_bool(ok)
                    ));
                    if after != 1 {
                        pending += 1;
                    }
                }
                if pending == 0 {
                    succeeded = true;
                }
            }
        }
        if !succeeded {
            sleep(RETRY_DELAY);
        }
    }
    log(&format!("exit success={}", ps_bool(succeeded)));
    succeeded
}

/// Append one log line to `path`. Mirrors the PowerShell rotation: when the
/// file exceeds 512 KB it is removed before appending. Errors are ignored.
pub fn append_log_line(path: &Path, timestamp: &str, message: &str) {
    if let Ok(meta) = fs::metadata(path)
        && meta.len() > LOG_MAX_BYTES
    {
        let _ = fs::remove_file(path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        // PowerShell Out-File writes CRLF on Windows; keep the same bytes there.
        const LINE_END: &str = if cfg!(windows) { "\r\n" } else { "\n" };
        let _ = write!(f, "{timestamp} {message}{LINE_END}");
    }
}

pub fn local_timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn log_to_file(path: &Path, message: impl Display) {
    append_log_line(path, &local_timestamp(), &message.to_string());
}

/// Legacy PowerShell files copied to %USERPROFILE%\Tools\elmb by the old installer.
pub const LEGACY_PS1_FILES: [&str; 3] = ["enable_elmb.ps1", "ddc.ps1", "probe.ps1"];

/// Pick the console binary to install: the current executable, unless it is
/// `elmb-runner.exe`, in which case the sibling `elmb.exe` is used.
pub fn elmb_source_exe(current: &Path) -> Option<PathBuf> {
    let stem = current.file_stem().and_then(|s| s.to_str());
    if stem.is_some_and(|s| s.eq_ignore_ascii_case("elmb-runner")) {
        current.parent().map(|d| d.join("elmb.exe"))
    } else {
        Some(current.to_path_buf())
    }
}

#[cfg(windows)]
pub mod windows_backend {
    use super::{Ddc, Monitor, READ_FAILED, VCP_ELMB};
    use std::path::{Path, PathBuf};
    use windows::Win32::Devices::Display::{
        DestroyPhysicalMonitors, GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply,
        PHYSICAL_MONITOR, SetVCPFeature,
    };
    use windows::Win32::Foundation::{HANDLE, LPARAM, RECT, RPC_E_CHANGED_MODE, TRUE};
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize, IPersistFile,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Startup, IShellLinkW, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath, ShellLink,
    };
    use windows::core::{BOOL, HSTRING, Interface};

    #[derive(Default)]
    pub struct WindowsDdc {
        /// Physical monitor handles returned by dxva2, kept alive until drop.
        owned: Vec<PHYSICAL_MONITOR>,
    }

    impl Drop for WindowsDdc {
        fn drop(&mut self) {
            if self.owned.is_empty() {
                return;
            }
            // SAFETY: every element of `owned` was returned by a successful
            // GetPhysicalMonitorsFromHMONITOR call and is destroyed exactly once
            // here; the slice length matches the number of handles.
            let _ = unsafe { DestroyPhysicalMonitors(&self.owned) };
        }
    }

    struct ComGuard(bool);

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: called on the same thread after CoInitializeEx
                // returned S_OK/S_FALSE, exactly once (balanced init).
                unsafe { CoUninitialize() };
            }
        }
    }

    fn com_init() -> Result<ComGuard, String> {
        // SAFETY: pvReserved is null and dwCoInit is a valid COINIT value.
        // The HRESULT is checked; CoUninitialize is only called for S_OK/S_FALSE.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(ComGuard(true))
        } else if hr == RPC_E_CHANGED_MODE {
            // COM already initialized by the caller in another mode: do not uninit.
            Ok(ComGuard(false))
        } else {
            Err(format!("CoInitializeEx: {hr:?}"))
        }
    }

    unsafe extern "system" fn enum_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        // SAFETY: EnumDisplayMonitors invokes this callback synchronously with
        // the lparam passed in `monitors()`: a pointer to a live Vec<HMONITOR>
        // exclusively borrowed for the duration of that call.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
        list.push(hmonitor);
        TRUE
    }

    fn wide_to_string(w: &[u16]) -> String {
        let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..len])
    }

    impl Ddc for WindowsDdc {
        fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
            let mut hmonitors: Vec<HMONITOR> = Vec::new();
            // SAFETY: null HDC/clip are valid; `enum_proc` is a valid callback
            // and `lparam` points to `hmonitors`, which lives and is exclusively
            // borrowed during the synchronous call. The return value is ignored
            // like the original ddc.ps1 and whatever was enumerated is kept.
            unsafe {
                let _ = EnumDisplayMonitors(
                    None,
                    None,
                    Some(enum_proc),
                    LPARAM(&mut hmonitors as *mut _ as isize),
                );
            }
            let mut out = Vec::new();
            for hm in hmonitors {
                let mut arr = [PHYSICAL_MONITOR::default()];
                // SAFETY: `hm` is an HMONITOR just returned by
                // EnumDisplayMonitors; `arr` is one initialized writable
                // PHYSICAL_MONITOR slot and the API writes at most its length.
                // Failures are skipped like the original foreach body.
                if unsafe { GetPhysicalMonitorsFromHMONITOR(hm, &mut arr) }.is_err() {
                    continue;
                }
                // Original ddc.ps1 requested a single physical monitor per
                // HMONITOR; keep the first one.
                let pm = arr[0];
                self.owned.push(pm);
                // SAFETY: PHYSICAL_MONITOR is packed(1), so the field pointer is
                // unaligned; read_unaligned copies the [u16; 128] value without
                // creating a misaligned reference, and any bits are valid u16.
                let desc: [u16; 128] =
                    unsafe { std::ptr::addr_of!(pm.szPhysicalMonitorDescription).read_unaligned() };
                out.push(Monitor {
                    handle: pm.hPhysicalMonitor.0 as usize,
                    description: wide_to_string(&desc),
                });
            }
            Ok(out)
        }

        fn read_elmb(&mut self, handle: usize) -> u32 {
            let mut cur: u32 = 0;
            let mut max: u32 = 0;
            // SAFETY: `handle` was produced by `monitors()` from a
            // PHYSICAL_MONITOR kept live in `self.owned`; the out-pointers
            // reference initialized u32 locals for the duration of the call.
            let ok = unsafe {
                GetVCPFeatureAndVCPFeatureReply(
                    HANDLE(handle as *mut _),
                    VCP_ELMB,
                    None,
                    &mut cur,
                    Some(&mut max),
                )
            };
            if ok == 0 { READ_FAILED } else { cur }
        }

        fn write_elmb(&mut self, handle: usize, value: u32) -> bool {
            // SAFETY: `handle` comes from an owned PHYSICAL_MONITOR handle as in
            // read_elmb; VCP 0xEE and `value` are plain data passed by value.
            unsafe { SetVCPFeature(HANDLE(handle as *mut _), VCP_ELMB, value) != 0 }
        }
    }

    pub fn startup_dir() -> Result<PathBuf, String> {
        // SAFETY: FOLDERID_Startup is a valid static GUID, flags 0 and a null
        // token are valid; on success the API returns a CoTaskMem-allocated
        // NUL-terminated UTF-16 string freed once below.
        let pw = unsafe { SHGetKnownFolderPath(&FOLDERID_Startup, KNOWN_FOLDER_FLAG(0), None) }
            .map_err(|e| format!("SHGetKnownFolderPath(Startup): {e}"))?;
        // SAFETY: the returned PWSTR is CoTaskMem-allocated, valid and
        // NUL-terminated until CoTaskMemFree below.
        let converted = unsafe { pw.to_string() };
        // SAFETY: `pw` was allocated by SHGetKnownFolderPath and not freed yet.
        unsafe { CoTaskMemFree(Some(pw.0 as *const core::ffi::c_void)) };
        let s = converted.map_err(|e| format!("Startup path is not valid UTF-16: {e}"))?;
        Ok(PathBuf::from(s))
    }

    /// Create a shortcut (.lnk) in the user's Startup folder via IShellLinkW.
    pub fn create_startup_shortcut(
        lnk_path: &Path,
        target: &Path,
        args: &str,
        working_dir: &Path,
    ) -> Result<(), String> {
        let _com = com_init()?;
        // SAFETY: COM is initialized on this thread by `_com`; ShellLink is a
        // valid coclass and CoCreateInstance returns an owned IShellLinkW.
        let link: IShellLinkW = unsafe {
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance(ShellLink): {e}"))?
        };
        let target_w = HSTRING::from(target.as_os_str());
        let wd_w = HSTRING::from(working_dir.as_os_str());
        let args_w = HSTRING::from(args);
        let lnk_w = HSTRING::from(lnk_path.as_os_str());
        // SAFETY: `link` is a live IShellLinkW; HSTRING arguments outlive each
        // call and are valid null-terminated UTF-16; error HRESULTs are mapped.
        unsafe {
            link.SetPath(&target_w)
                .map_err(|e| format!("SetPath: {e}"))?;
            if !args.is_empty() {
                link.SetArguments(&args_w)
                    .map_err(|e| format!("SetArguments: {e}"))?;
            }
            link.SetWorkingDirectory(&wd_w)
                .map_err(|e| format!("SetWorkingDirectory: {e}"))?;
            // SAFETY: QueryInterface for IPersistFile on a live IShellLinkW
            // returns an owned interface of the requested type.
            let persist: IPersistFile =
                link.cast().map_err(|e| format!("cast IPersistFile: {e}"))?;
            // SAFETY: `persist` is a live IPersistFile and `lnk_w` is a valid
            // HSTRING path; fRemember=true saves the shortcut to that path.
            persist
                .Save(&lnk_w, true)
                .map_err(|e| format!("IPersistFile::Save: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::fs;

    struct MockDdc {
        monitors: Result<Vec<Monitor>, String>,
        reads: VecDeque<u32>,
        last_read: u32,
        write_result: bool,
        writes: Vec<(usize, u32)>,
    }

    impl MockDdc {
        fn new(monitors: Vec<(&str, u32)>) -> Self {
            MockDdc {
                monitors: Ok(monitors
                    .iter()
                    .enumerate()
                    .map(|(i, (d, _))| Monitor {
                        handle: i + 1,
                        description: d.to_string(),
                    })
                    .collect()),
                reads: monitors.iter().map(|(_, v)| *v).collect(),
                last_read: monitors.last().map(|(_, v)| *v).unwrap_or(READ_FAILED),
                write_result: true,
                writes: Vec::new(),
            }
        }
    }

    impl Ddc for MockDdc {
        fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
            self.monitors.clone()
        }
        fn read_elmb(&mut self, _handle: usize) -> u32 {
            self.reads.pop_front().unwrap_or(self.last_read)
        }
        fn write_elmb(&mut self, handle: usize, value: u32) -> bool {
            self.writes.push((handle, value));
            self.write_result
        }
    }

    #[test]
    fn probe_no_monitors_exit_1() {
        let mut ddc = MockDdc::new(vec![]);
        let (outcome, lines) = probe(&mut ddc).unwrap();
        assert_eq!(
            lines,
            vec![
                "Physical monitors: 0",
                "",
                "No physical monitor found. Is DDC/CI enabled in the monitor OSD?",
            ]
        );
        assert_eq!(outcome, ProbeOutcome::NoMonitors);
        assert_eq!(outcome.exit_code(), 1);
        assert!(!install_should_abort(&outcome));
    }

    #[test]
    fn probe_reports_supported_and_unanswered() {
        let mut ddc = MockDdc::new(vec![
            ("ROG SWIFT PG27AQWP", 1),
            ("Generic Non-PnP Monitor", READ_FAILED),
        ]);
        let (outcome, lines) = probe(&mut ddc).unwrap();
        assert_eq!(
            lines,
            vec![
                "Physical monitors: 2",
                "",
                "  [ROG SWIFT PG27AQWP] ELMB=1  ELMB supported (0=off, 1=on)",
                "  [Generic Non-PnP Monitor] ELMB=n/a  no answer (VCP 0xEE)",
                "",
                "1 of 2 monitor(s) implement VCP 0xEE.",
            ]
        );
        assert_eq!(
            outcome,
            ProbeOutcome::Supported {
                total: 2,
                supported: 1
            }
        );
        assert_eq!(outcome.exit_code(), 0);
        assert!(!install_should_abort(&outcome));
    }

    #[test]
    fn probe_all_unsupported_exit_2_and_install_aborts() {
        let mut ddc = MockDdc::new(vec![("Generic", READ_FAILED)]);
        let (outcome, lines) = probe(&mut ddc).unwrap();
        assert_eq!(
            lines.last().unwrap(),
            "This model does not expose ELMB over DDC/CI -- enable_elmb.ps1 cannot help."
        );
        assert_eq!(outcome, ProbeOutcome::Unsupported { total: 1 });
        assert_eq!(outcome.exit_code(), 2);
        assert!(install_should_abort(&outcome));
    }

    #[test]
    fn probe_propagates_error() {
        let mut ddc = MockDdc::new(vec![]);
        ddc.monitors = Err("EnumDisplayMonitors failed".into());
        assert_eq!(probe(&mut ddc).unwrap_err(), "EnumDisplayMonitors failed");
    }

    fn run_enable(ddc: &mut MockDdc) -> (bool, Vec<Duration>, Vec<String>) {
        let mut sleeps = Vec::new();
        let mut logs = Vec::new();
        let ok = enable(ddc, &mut |d| sleeps.push(d), &mut |m| {
            logs.push(m.to_string())
        });
        (ok, sleeps, logs)
    }

    #[test]
    fn enable_already_one_is_idempotent() {
        let mut ddc = MockDdc::new(vec![("M", 1)]);
        let (ok, sleeps, logs) = run_enable(&mut ddc);
        assert!(ok);
        assert!(sleeps.is_empty());
        assert!(ddc.writes.is_empty());
        assert_eq!(logs, vec!["attempt 1 [M] already 1", "exit success=True"]);
    }

    #[test]
    fn enable_writes_and_confirms_readback() {
        let mut ddc = MockDdc::new(vec![("M", 0)]);
        ddc.reads = VecDeque::from([0, 1]);
        let (ok, sleeps, logs) = run_enable(&mut ddc);
        assert!(ok);
        assert_eq!(ddc.writes, vec![(1, 1)]);
        assert_eq!(sleeps, vec![WRITE_SETTLE_DELAY]);
        assert_eq!(
            logs,
            vec!["attempt 1 [M] write=True readback=1", "exit success=True"]
        );
    }

    #[test]
    fn enable_read_failed_ignored_from_attempt_4() {
        let mut ddc = MockDdc::new(vec![("M", READ_FAILED)]);
        ddc.reads.clear();
        let (ok, sleeps, logs) = run_enable(&mut ddc);
        assert!(ok);
        assert!(ddc.writes.is_empty());
        assert_eq!(
            logs,
            vec![
                "attempt 1 [M] read failed",
                "attempt 2 [M] read failed",
                "attempt 3 [M] read failed",
                "attempt 4 [M] read failed",
                "exit success=True",
            ]
        );
        assert_eq!(sleeps, vec![RETRY_DELAY; 3]);
    }

    #[test]
    fn enable_gives_up_after_15_attempts_and_keeps_retry_sleep() {
        let mut ddc = MockDdc::new(vec![("M", 0)]);
        ddc.reads.clear();
        let (ok, sleeps, logs) = run_enable(&mut ddc);
        assert!(!ok);
        assert_eq!(ddc.writes.len(), 15);
        assert_eq!(sleeps.len(), 30);
        for (i, pair) in sleeps.chunks(2).enumerate() {
            assert_eq!(pair, [WRITE_SETTLE_DELAY, RETRY_DELAY], "attempt {}", i + 1);
        }
        assert_eq!(logs.len(), 16);
        assert_eq!(logs[0], "attempt 1 [M] write=True readback=0");
        assert_eq!(logs[15], "exit success=False");
    }

    #[test]
    fn enable_reports_write_false_and_readback_9999() {
        let mut ddc = MockDdc::new(vec![("M", 0)]);
        ddc.reads = VecDeque::from([0, READ_FAILED]);
        ddc.write_result = false;
        let (ok, _sleeps, logs) = run_enable(&mut ddc);
        assert!(!ok);
        assert_eq!(logs[0], "attempt 1 [M] write=False readback=9999");
    }

    #[test]
    fn enable_no_monitor_found_retries() {
        let mut ddc = MockDdc::new(vec![]);
        let (ok, sleeps, logs) = run_enable(&mut ddc);
        assert!(!ok);
        assert_eq!(logs.len(), 16);
        assert_eq!(logs[0], "attempt 1 no physical monitor found");
        assert_eq!(logs[14], "attempt 15 no physical monitor found");
        assert_eq!(logs[15], "exit success=False");
        assert_eq!(sleeps.len(), 15);
        assert!(sleeps.iter().all(|d| *d == RETRY_DELAY));
    }

    #[test]
    fn enable_logs_monitor_enumeration_error() {
        let mut ddc = MockDdc::new(vec![]);
        ddc.monitors = Err("boom".into());
        let (ok, _sleeps, logs) = run_enable(&mut ddc);
        assert!(!ok);
        assert_eq!(logs[0], "attempt 1 error: boom");
        assert_eq!(logs[15], "exit success=False");
    }

    #[test]
    fn log_appends_and_rotates_above_512kb() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("elmb_boot.log");
        fs::write(
            &path,
            b"old line
",
        )
        .unwrap();
        append_log_line(&path, "2026-12-30 10:00:00", "attempt 1");
        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(
            content,
            "old line
2026-12-30 10:00:00 attempt 1
"
        );

        let big = vec![b'x'; (LOG_MAX_BYTES as usize) + 1];
        fs::write(&path, big).unwrap();
        append_log_line(&path, "2026-12-30 10:00:01", "attempt 2");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "2026-12-30 10:00:01 attempt 2
"
        );
    }

    #[test]
    fn log_exact_512kb_is_not_rotated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("elmb_boot.log");
        fs::write(&path, vec![b'x'; LOG_MAX_BYTES as usize]).unwrap();
        append_log_line(&path, "ts", "line");
        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(
            content.len(),
            LOG_MAX_BYTES as usize
                + "ts line
"
                .len()
        );
    }

    #[test]
    fn elmb_source_exe_handles_renamed_binary_and_runner() {
        let dir = Path::new("/opt/elmb");
        assert_eq!(
            elmb_source_exe(&dir.join("elmb.exe")),
            Some(dir.join("elmb.exe"))
        );
        assert_eq!(
            elmb_source_exe(&dir.join("renamed.exe")),
            Some(dir.join("renamed.exe"))
        );
        assert_eq!(
            elmb_source_exe(&dir.join("elmb-runner.exe")),
            Some(dir.join("elmb.exe"))
        );
        let opt = elmb_source_exe(&dir.join("elmb-runner.exe")).unwrap();
        assert_eq!(opt, dir.join("elmb.exe"));
        assert_eq!(
            elmb_source_exe(&PathBuf::from("elmb-runner.exe")),
            Some(PathBuf::from("elmb.exe"))
        );
    }

    #[test]
    fn log_errors_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        append_log_line(dir.path(), "ts", "message");
    }
}
