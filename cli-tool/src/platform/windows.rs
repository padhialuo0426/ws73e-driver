// SPDX-License-Identifier: GPL-2.0-only
//! Query but never start, register or overwrite privileged Windows components.
use anyhow::{Context, Result, bail};
use std::os::windows::process::CommandExt;
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// The installed task owns any ROM uploads. If an install is incomplete,
/// refuse to infer ownership from the presence of a single file.
pub(super) fn hotplug() -> Result<bool> {
    let query = r#"
$ErrorActionPreference = 'Stop'
$path='HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WS73E'
if(!(Test-Path -LiteralPath $path)){exit 2}
$entry=Get-ItemProperty -LiteralPath $path
$dir=$entry.InstallLocation
if(!$dir){exit 3}
$exe=Join-Path $dir 'Ws73eHotplug.exe'
if(!(Test-Path -LiteralPath $exe -PathType Leaf)){exit 3}
$t=Get-ScheduledTask -TaskPath '\' -TaskName 'WS73E Hotplug'
if($t.State -eq 'Disabled' -or $t.Actions.Count -ne 1 -or $t.Actions[0].Execute -ne $exe -or $t.Actions[0].WorkingDirectory -ne $dir -or $t.Principal.UserId -notin 'SYSTEM','S-1-5-18','NT AUTHORITY\SYSTEM'){exit 4}
$classes=@($t.Triggers | Where-Object Enabled | ForEach-Object { $_.CimClass.CimClassName })
if('MSFT_TaskBootTrigger' -notin $classes -or 'MSFT_TaskEventTrigger' -notin $classes){exit 5}
if($entry.HeartbeatRecovery -ne 1){exit 6}
exit 0
"#;
    let shell = std::env::var_os("SystemRoot").context("missing Windows system root")?;
    let shell =
        std::path::PathBuf::from(shell).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(shell)
        .args(["-NoProfile", "-NonInteractive", "-Command", query])
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("check WS73E Hotplug")?;
    let start = Instant::now();
    let result = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("timed out checking WS73E Hotplug");
        }
        thread::sleep(Duration::from_millis(50));
    };
    match result.code() {
        Some(0) => Ok(true),
        Some(2) => Ok(false),
        Some(3) => bail!("WS73E Hotplug executable missing; repair the Windows installation"),
        Some(4) => {
            bail!("WS73E Hotplug is disabled or has an unexpected action or user; inspect the task")
        }
        Some(5) => bail!("WS73E Hotplug startup or arrival trigger missing; inspect the task"),
        Some(6) => bail!("WS73E HeartbeatRecovery flag missing; repair the installation"),
        _ => bail!("could not verify WS73E Hotplug; check task registration and access"),
    }
}

/// WinUSB permits shared opens. A named handle prevents two Rust processes
/// (CLI and GUI) from feeding one controller. Windows releases it on exit.
pub(super) fn reserve(port: &str) -> Result<std::os::windows::io::OwnedHandle> {
    use crate::error::Code;
    use sha2::{Digest, Sha256};
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(attrs: *const core::ffi::c_void, owner: i32, name: *const u16)
        -> RawHandle;
        fn SetLastError(code: u32);
    }
    let suffix = Sha256::digest(port.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let name = format!(r"Global\WS73E-{suffix}")
        .encode_utf16()
        .chain([0])
        .collect::<Vec<_>>();
    // SAFETY: no attributes, zero initial ownership, a live NUL-terminated name.
    let raw = unsafe {
        SetLastError(0);
        CreateMutexW(std::ptr::null(), 0, name.as_ptr())
    };
    let err = std::io::Error::last_os_error();
    if raw.is_null() {
        return Err(err).context("reserve WS73E device");
    }
    // SAFETY: CreateMutexW returned a non-null owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if err.raw_os_error() == Some(183) {
        // ERROR_ALREADY_EXISTS
        return Err(anyhow::anyhow!(Code::Busy)
            .context("WS73E in use; release the other CLI or GUI session"));
    }
    Ok(handle)
}
