# asus-elmb-boot-fix

Re-enable **ELMB** (Extreme Low Motion Blur) on ASUS monitors at every Windows logon, over DDC/CI.

## The problem

On many ASUS gaming monitors ELMB is reachable through DDC/CI as VCP code `0xEE` (`1` = on, `0` = off) — the same code ASUS DisplayWidget Center uses. The monitor does **not** persist it: after a cold boot, a switched-off power strip, or a long standby, ELMB is off again. Windows has no setting for it, and nothing re-applies it at logon.

## What this does

`elmb enable` enumerates the physical monitors through `EnumDisplayMonitors` + `GetPhysicalMonitorsFromHMONITOR`, then writes VCP `0xEE = 1` to each monitor that answers DDC/CI and reads the value back to confirm.

- Native Rust binary, pure `dxva2.dll` / `user32.dll` calls — no PowerShell, no external tools, no driver, no admin rights.
- Retries for up to ~45 s, because monitors are usually not ready to answer DDC when logon scripts fire.
- Idempotent: monitors already at `1` are left alone, the loop exits early once every answering monitor reads back `1`.
- Logs each attempt to `%LOCALAPPDATA%\elmb_boot.log`.

## Compatibility — read this first

`0xEE` is **not** a standard code. VESA MCCS reserves the whole `0xE0`–`0xFF` range for manufacturer-specific controls, and warns that using them outside the vendor's own software can be unpredictable. So support is per model and per firmware, not universal across ASUS monitors:

- Verified working on **ASUS ROG Swift PG27AQWP-W** (this repo's origin machine).
- ASUS firmware updates have changed DDC/CI behaviour before — e.g. PG27AQDP `MCM103` reworked DDC/CI so DisplayWidget Center could read values back correctly.
- A monitor that does not implement `0xEE` simply does not answer the read. It is retried three times, then ignored; the other monitors are still fixed.

Run the read-only probe before installing anything:

```powershell
elmb.exe probe
```

```
Physical monitors: 2

  [ROG SWIFT PG27AQWP] ELMB=1  ELMB supported (0=off, 1=on)
  [Generic Non-PnP Monitor] ELMB=n/a  no answer (VCP 0xEE)

1 of 2 monitor(s) implement VCP 0xEE.
```

`elmb.exe install` runs this first and aborts if no monitor answers.

### Even when `0xEE` is supported

ASUS only lets ELMB actually be *on* in specific conditions, so a write can be accepted by DDC and still leave ELMB greyed out in the OSD:

- Plain **ELMB cannot be enabled at the same time as Adaptive-Sync / FreeSync** (use ELMB *Sync* for that, on models that have it).
- ELMB is unavailable while **HDR** is active.
- ELMB only works at **fixed refresh rates** (85/100/120 Hz depending on model).

If the log shows `readback=0` run after run, fix the mode in the OSD first, then re-run.

## Requirements

- Windows 10/11.
- DDC/CI **enabled in the monitor OSD** (on ASUS: *OSD Setup → DDC/CI → On*). Enabled by default on most ASUS gaming monitors.
- No PowerShell modules, no runtime.

## Build

```powershell
cargo build --release
```

From Linux/WSL, cross-compiling with MinGW also works:

```sh
cargo build --release --target x86_64-pc-windows-gnu
```

This produces `elmb.exe` (console CLI) and `elmb-runner.exe` (Windows-subsystem logon runner). Keep both files together.

## Install

```powershell
elmb.exe install
```

That copies `elmb.exe` and `elmb-runner.exe` to `%USERPROFILE%\Tools\elmb\`, creates an `elmb.lnk` shortcut in your Startup folder pointing to `elmb-runner.exe` (no console window), removes any legacy `elmb.vbs` / `.ps1` files from the old PowerShell installer, and runs the fix once so you can see it work.

### Verify

```powershell
Get-Content "$env:LOCALAPPDATA\elmb_boot.log"
```

A clean run ends with `exit success=True`, and every supported monitor shows `readback=1`.

### Alternative: Task Scheduler

Prefer a delayed, non-Startup launch? Skip `elmb install` and register the runner directly:

```
schtasks /Create /TN "ELMB Boot" /SC ONLOGON /DELAY 0000:30 /RL LIMITED ^
  /TR "%USERPROFILE%\Tools\elmb\elmb-runner.exe"
```

## CLI

```
elmb probe       read-only: report which monitors answer VCP 0xEE
elmb enable      write 0xEE = 1 with retries (also the default command)
elmb install     copy binaries to %USERPROFILE%\Tools\elmb and run at logon
elmb uninstall   remove the Startup shortcut and %USERPROFILE%\Tools\elmb
```

## Troubleshooting

| Symptom | Cause |
| --- | --- |
| `no physical monitor found` | DDC/CI disabled in the monitor OSD, or the display is still asleep/off. |
| `no answer (VCP 0xEE)` in the probe | That model does not implement ELMB over DDC/CI. Nothing this repo can do. |
| `readback=0` every run | ELMB is greyed out by the current mode (Adaptive-Sync/FreeSync on, HDR on, wrong refresh rate). |
| `read failed` for a few attempts, then success | Normal: DDC is unavailable while the display wakes up. That is what the retry loop is for. |
| Only one of two monitors fixed | Each monitor is reported separately in the log; panels behind a KVM, a DisplayLink dock, or a headless HDMI dummy cannot do DDC/CI at all. |

## Files

| File | Role |
| --- | --- |
| `src/lib.rs` | DDC/CI logic, probe/enable/install logic, log rotation and Windows backend (dxva2, Startup shortcut). |
| `src/main.rs` | `elmb` console CLI: `probe`, `enable`, `install`, `uninstall`. |
| `src/bin/elmb-runner.rs` | Windows-subsystem logon runner (no console window). |
| `Cargo.toml` | Crate definition (`windows` 0.101 bindings). |

## Uninstall

```powershell
elmb.exe uninstall
```

## License

MIT — see [LICENSE](LICENSE).
