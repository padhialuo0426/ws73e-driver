// SPDX-License-Identifier: GPL-2.0-only
use super::usb::{self, IO_TIMEOUT, Usb};
use crate::error::Code;
use anyhow::{Context, Result, anyhow, ensure};
use nusb::DeviceInfo;
use sha2::{Digest, Sha256};
use std::{
    thread,
    time::{Duration, Instant},
};

// WS73 USB E profile. The same volatile setup as linux/driver/ws73e-boot.c.
const REGISTERS: &[(u32, u32)] = &[
    (0x40017750, 0x33),
    (0x40017790, 0),
    (0x40017794, 0),
    (0x4001775c, 0x430000),
    (0x40017760, 0x438000),
    (0x40017750, 0x3f),
    (0x40017750, 0x2f),
    (0x40017798, 0),
    (0x40017764, 0x440000),
    (0x40017750, 0x3f),
    (0x40019414, 1),
    (0x40019408, 0x083c),
];
const CHUNK: usize = 32768;
const IMAGES: &[(&str, usize, usize, &[u8])] = &[
    (
        "ws73.bin",
        0x400000,
        0x30000,
        include_bytes!("../../../firmware/ws73e/ws73.bin"),
    ),
    (
        "wifi_cali.bin",
        0x430000,
        CHUNK,
        include_bytes!("../../../firmware/ws73e/wifi_cali.bin"),
    ),
    (
        "btc_cali.bin",
        0x440000,
        CHUNK,
        include_bytes!("../../../firmware/ws73e/btc_cali.bin"),
    ),
];
pub(super) fn verify() -> Result<()> {
    let sums = include_str!("../../../firmware/ws73e/SHA256SUMS");
    for &(name, _, max, bytes) in IMAGES {
        ensure!(
            bytes.len() > 64 && bytes.len() <= 64 + max,
            "invalid size for {name}"
        );
        let hash = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let expected = format!("{hash}  {name}");
        ensure!(
            sums.lines().any(|s| s == expected),
            "firmware SHA256 mismatch for {name}"
        );
    }
    Ok(())
}

fn exchange(dev: &mut Usb, data: &[u8], expected: &str) -> Result<()> {
    dev.write(data)?;
    let reply = dev
        .read(IO_TIMEOUT)?
        .with_context(|| format!("ROM timeout waiting for {expected}"))?;
    ensure!(
        reply.starts_with(expected.as_bytes()),
        "ROM expected {expected}, got {:02x?}",
        &reply[..reply.len().min(32)]
    );
    Ok(())
}

fn upload(dev: &mut Usb) -> Result<()> {
    ensure!(!dev.runtime(), "firmware upload is only allowed in ROM");
    verify()?;
    for &(addr, value) in REGISTERS {
        exchange(
            dev,
            format!("WRITEM 4 0x{addr:x} {value} ").as_bytes(),
            "WRITEM OK",
        )?;
    }
    for &(name, base, _, bytes) in IMAGES {
        let image = &bytes[64..];
        for (i, data) in image.chunks(CHUNK).enumerate() {
            let offset = i * CHUNK;
            let stage = match (i == 0, offset + data.len() == image.len()) {
                (true, false) => 0,
                (false, false) => 1,
                (false, true) => 2,
                (true, true) => 3,
            };
            let cmd = format!(
                "FILES 1 0x{:x} 0x{:x} 0x{stage:x} ",
                base + offset,
                data.len()
            );
            exchange(dev, cmd.as_bytes(), "READY")?;
            thread::sleep(Duration::from_millis(5));
            exchange(dev, data, "FILES OK").with_context(|| format!("{name} offset {offset}"))?;
        }
    }
    Ok(())
}

fn serial(info: &DeviceInfo) -> Result<&str> {
    info.serial_number()
        .filter(|s| !s.is_empty())
        .context(Code::Unsupported)
        .context("no verified serial number for USB re-enumeration")
}

fn same_port(origin: &DeviceInfo) -> Result<Option<DeviceInfo>> {
    let port = usb::location(origin);
    let mut matches = usb::enumerate()?
        .into_iter()
        .filter(|d| usb::location(d) == port);
    let next = matches.next();
    ensure!(
        matches.next().is_none(),
        anyhow!(Code::Disconnected).context("ambiguous USB path")
    );
    if let Some(info) = &next {
        ensure!(
            origin.serial_number() == info.serial_number(),
            anyhow!(Code::Disconnected).context("USB device identity changed")
        );
    }
    Ok(next)
}

fn external_loader() -> Result<bool> {
    #[cfg(windows)]
    {
        super::windows::hotplug().context(Code::Init)
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

// udev applies the ACL after the device appears. Retry only opening the
// interface, never a partial upload, a user message, or a busy interface.
fn wait_for_access(code: Code, elapsed: Duration) -> bool {
    cfg!(target_os = "linux") && code == Code::Permission && elapsed < Duration::from_secs(2)
}

fn await_runtime(info: &DeviceInfo, timeout: Duration, mut upload_rom: bool) -> Result<Usb> {
    let started = Instant::now();
    let mut last = None;
    let mut denied_since = None;
    while started.elapsed() < timeout {
        if let Some(next) = same_port(info)? {
            let runtime = next.device_version() == usb::RUNTIME;
            let should_upload = upload_rom && next.device_version() == usb::ROM;
            if runtime || should_upload {
                match Usb::open(&next) {
                    Ok(dev) if runtime => return Ok(dev),
                    Ok(mut dev) => {
                        upload(&mut dev).context(Code::Init)?;
                        upload_rom = false;
                        denied_since = None;
                        // QUIT may disconnect the handle before the OUT completion arrives.
                        last = dev.write(b"QUIT ").err().map(|e| e.context("ROM QUIT"));
                    }
                    Err(e) => {
                        let code = Code::classify(&e);
                        if cfg!(target_os = "linux") && code == Code::Permission {
                            let since = denied_since.get_or_insert_with(Instant::now);
                            if !wait_for_access(code, since.elapsed()) {
                                return Err(e);
                            }
                        } else if should_upload
                            || (!cfg!(windows) && matches!(code, Code::Busy | Code::Unsupported))
                        {
                            return Err(e);
                        }
                        last = Some(e);
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(150).min(timeout.saturating_sub(started.elapsed())));
    }
    let cause = match last {
        Some(e) if matches!(Code::classify(&e), Code::Permission | Code::Busy) => e,
        Some(e) => e.context(Code::Timeout),
        None => anyhow!(Code::Timeout),
    };
    Err(cause
        .context("waiting for the original WS73E runtime; check USB ownership and hotplug status"))
}

pub fn runtime(info: &DeviceInfo, no_boot: bool, timeout: Duration) -> Result<Usb> {
    if info.device_version() != usb::ROM {
        return Usb::open(info);
    }
    serial(info)?;
    if no_boot {
        let current = same_port(info)?.context(Code::Disconnected)?;
        ensure!(
            current.device_version() == usb::RUNTIME,
            anyhow!(Code::Init).context("device in ROM; --no-boot requested")
        );
        return Usb::open(&current);
    }
    await_runtime(info, timeout, !external_loader()?)
}

// Only called by an explicit firmware reset request. Acknowledged watchdog
// pulses precede a deliberate stop. Never bounce VBUS or target another unit.
pub(super) fn restart(info: &DeviceInfo, timeout: Duration) -> Result<Usb> {
    serial(info)?;
    ensure!(
        timeout >= Duration::from_secs(8),
        anyhow!(Code::Usage).context("firmware reset needs --timeout >= 8 seconds")
    );
    verify().context(Code::Init)?;
    let external = external_loader()?;
    #[cfg(windows)]
    ensure!(
        external,
        anyhow!(Code::Unsupported)
            .context("firmware reset on Windows requires a working WS73E Hotplug installation")
    );
    let mut dev = Usb::open(info)?;
    ensure!(dev.runtime(), Code::Unsupported);
    dev.wait_ready()?;
    dev.control(9)?;
    let start = Instant::now();
    let disconnection = (|| -> Result<()> {
        for _ in 0..3 {
            thread::sleep(Duration::from_millis(900));
            dev.pulse()?;
        }
        let waiting = Instant::now();
        while waiting.elapsed() < Duration::from_secs(7) && start.elapsed() < timeout {
            thread::sleep(Duration::from_millis(50));
            if same_port(info)?
                .is_none_or(|d| d.device_version() == usb::ROM || d.id() != info.id())
            {
                return Ok(());
            }
        }
        Err(anyhow!(Code::Timeout).context("device did not exit runtime"))
    })();
    if let Err(e) = disconnection {
        let _ = dev.control(10);
        return Err(e);
    }
    drop(dev);
    await_runtime(info, timeout.saturating_sub(start.elapsed()), !external)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_linux_acl_setup_allows_a_short_retry() {
        use super::{Code, Duration, wait_for_access};
        assert_eq!(
            wait_for_access(Code::Permission, Duration::ZERO),
            cfg!(target_os = "linux")
        );
        assert!(!wait_for_access(Code::Permission, Duration::from_secs(2)));
        assert!(!wait_for_access(Code::Busy, Duration::ZERO));
        assert!(!wait_for_access(Code::Disconnected, Duration::ZERO));
    }
    #[test]
    fn embedded_firmware_matches_manifest() {
        super::verify().unwrap();
    }
}
