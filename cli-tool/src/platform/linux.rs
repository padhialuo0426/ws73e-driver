// SPDX-License-Identifier: GPL-2.0-only
//! Linux: enumerate the USB interface, including unbound and booting devices.
//! Never infer a controller index from a SLE number or change system power.
use super::Transport;
use crate::{
    device::check,
    error::Code,
    radio::{BLE, Radio, SLE},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    path::Path,
    thread,
    time::{Duration, Instant},
};

const SYS_USB: &str = "/sys/bus/usb/devices";
const RUNTIME: u16 = 0x0318;

#[derive(Clone, Debug)]
pub struct Device {
    port: String,
    serial: String,
    revision: u16,
    driver: Option<String>,
    hci: Option<u16>,
    sle: Option<u16>,
}

fn index(dir: &Path, prefix: &str) -> Option<u16> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find_map(|e| e.file_name().to_str()?.strip_prefix(prefix)?.parse().ok())
}
fn attr(dir: &Path, name: &str) -> Option<String> {
    fs::read_to_string(dir.join(name))
        .ok()
        .map(|s| s.trim_end_matches(['\n', '\r']).to_owned())
}
fn hex(dir: &Path, name: &str) -> Option<u16> {
    u16::from_str_radix(attr(dir, name)?.trim(), 16).ok()
}

fn enumerate(root: &Path) -> Result<Vec<Device>> {
    if !root.exists() {
        return Ok(vec![]);
    }
    let mut out = vec![];
    for e in fs::read_dir(root)? {
        let e = e?;
        let Some(port) = e
            .file_name()
            .to_str()
            .and_then(|s| s.strip_suffix(":1.0"))
            .map(str::to_owned)
        else {
            continue;
        };
        let iface = e.path();
        let dev = root.join(&port);
        if hex(&dev, "idVendor") != Some(0xffff)
            || hex(&dev, "idProduct") != Some(0x3733)
            || hex(&iface, "bInterfaceClass") != Some(0xe0)
            || hex(&iface, "bInterfaceSubClass") != Some(2)
            || hex(&iface, "bInterfaceProtocol") != Some(2)
        {
            continue;
        }
        let driver = fs::read_link(iface.join("driver"))
            .ok()
            .and_then(|p| p.file_name()?.to_str().map(str::to_owned));
        out.push(Device {
            port,
            serial: attr(&dev, "serial").unwrap_or_default(),
            revision: hex(&dev, "bcdDevice").context("USB descriptor became unavailable")?,
            driver,
            hci: index(&iface.join("bluetooth"), "hci"),
            sle: index(&iface.join("misc"), "hwsle"),
        });
    }
    out.sort_by_cached_key(|d| {
        d.port
            .split(['-', '.'])
            .filter_map(|v| v.parse::<u32>().ok())
            .collect::<Vec<_>>()
    });
    Ok(out)
}
pub fn devices() -> Result<Vec<Device>> {
    enumerate(Path::new(SYS_USB))
}

impl Device {
    pub fn port_id(&self) -> String {
        self.port.clone()
    }
    pub fn port(&self) -> String {
        format!("USB {}", self.port)
    }
    pub fn serial(&self) -> String {
        self.serial.clone()
    }
    pub fn path(&self) -> String {
        format!("{}:{}", self.port, self.serial)
    }
    pub fn is_rom(&self) -> bool {
        self.revision == 0x0100
    }
    pub fn revision(&self) -> u16 {
        self.revision
    }
    pub fn driver(&self) -> Option<&str> {
        self.driver.as_deref()
    }
    pub fn can_auto_boot(&self) -> bool {
        false
    }
    pub fn supports_reset(&self) -> bool {
        false
    }
    pub fn reset_firmware(&self, _timeout: Duration) -> Result<()> {
        Err(anyhow!(Code::Unsupported)
            .context("ws73e.ko does not expose a firmware reset operation"))
    }
    fn ready(&self) -> bool {
        self.driver() == Some("ws73e")
            && self.revision == RUNTIME
            && self.hci.is_some()
            && self.sle.is_some()
    }
    fn runtime(&self, no_boot: bool, timeout: Duration) -> Result<Self> {
        if no_boot && self.is_rom() {
            return Err(anyhow!(Code::Init).context("device in ROM; --no-boot requested"));
        }
        if !self.is_rom() && self.revision != RUNTIME {
            return Err(anyhow!(Code::Unsupported).context("unsupported WS73E revision"));
        }
        let start = Instant::now();
        loop {
            if let Some(next) = devices()?.into_iter().find(|d| d.port == self.port) {
                ensure!(
                    next.serial == self.serial,
                    anyhow!(Code::Disconnected).context("USB identity changed")
                );
                if next.driver().is_some() && next.driver() != Some("ws73e") {
                    return Err(
                        anyhow!(Code::Busy).context("another kernel driver owns this interface")
                    );
                }
                if next.ready() {
                    return Ok(next);
                }
            }
            if no_boot || !Path::new("/sys/bus/usb/drivers/ws73e").is_dir() {
                return Err(anyhow!(Code::Init).context("ws73e.ko not ready; run ws73e doctor"));
            }
            ensure!(
                !self.serial.is_empty(),
                anyhow!(Code::Disconnected)
                    .context("missing serial; cannot track USB re-enumeration")
            );
            if start.elapsed() >= timeout {
                return Err(anyhow!(Code::Timeout)
                    .context("timed out waiting for ws73e.ko to register both controllers"));
            }
            thread::sleep(Duration::from_millis(100).min(timeout.saturating_sub(start.elapsed())));
        }
    }
    pub fn check(&self) -> Result<()> {
        self.runtime(true, Duration::ZERO).map(drop)
    }
    pub fn boot_with(&self, timeout: Duration) -> Result<()> {
        self.runtime(false, timeout).map(drop)
    }
    pub fn boot(&self) -> Result<()> {
        self.boot_with(Duration::from_secs(15))
    }
    pub fn open(&self) -> Result<Radio> {
        self.open_with(false, Duration::from_secs(15))
    }
    pub fn open_with(&self, no_boot: bool, timeout: Duration) -> Result<Radio> {
        let ready = self.runtime(no_boot, timeout)?;
        Ok(Radio::new(Linux {
            device: ready,
            files: [None, None],
            turn: 0,
        }))
    }
}

pub(crate) fn diagnose(ds: &[Device], checks: &mut Vec<Value>) {
    if Path::new("/sys/bus/usb/drivers/ws73e").is_dir() {
        checks.push(check(
            "kernel_module",
            "pass",
            "ws73e USB driver registered",
        ));
    } else {
        checks.push(check(
            "kernel_module",
            "fail",
            "ws73e.ko is not loaded; verify the module for this kernel",
        ));
    }
    for d in ds {
        if !d.ready() {
            checks.push(check(
                "binding",
                if d.is_rom() { "warn" } else { "fail" },
                format!(
                    "{}: waiting for ws73e.ko, HCI and SLE nodes; inspect the kernel log",
                    d.port
                ),
            ));
            continue;
        }
        if let (Some(hci), Some(sle)) = (d.hci, d.sle) {
            let path = format!("/dev/hwsle{sle}");
            let name = CString::new(path.as_str()).expect("only decimal suffix");
            // SAFETY: name is a live null-terminated string. Never open the device for diagnosis.
            let permitted = unsafe { libc::access(name.as_ptr(), libc::R_OK | libc::W_OK) } == 0;
            checks.push(check(
                "sle_access",
                if permitted { "pass" } else { "fail" },
                format!("{}: hci{hci}, {path} read/write access={permitted}", d.port),
            ));
            checks.push(check("hci_access","unknown",format!("hci{hci} needs an available HCI user channel and appropriate privileges; not claimed during diagnosis")));
        }
    }
}

#[repr(C)]
struct HciAddr {
    family: libc::sa_family_t,
    dev: u16,
    channel: u16,
}
fn user_socket(dev: u16) -> Result<File> {
    let addr = HciAddr {
        family: libc::AF_BLUETOOTH as _,
        dev,
        channel: 1,
    };
    // SAFETY: no pointers, and the returned descriptor is uniquely owned by us.
    let fd = unsafe { libc::socket(libc::AF_BLUETOOTH, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 1) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: a successful socket() created an owned fd, wrapped only once.
    let file = unsafe { File::from_raw_fd(fd) };
    // SAFETY: HciAddr has the Linux sockaddr_hci layout and remains live for bind.
    if unsafe {
        libc::bind(
            fd,
            (&addr as *const HciAddr).cast(),
            std::mem::size_of_val(&addr) as _,
        )
    } < 0
    {
        return Err(std::io::Error::last_os_error()).with_context(||format!("hci{dev} user channel unavailable; check permissions and power off only the selected WS73E adapter"));
    }
    Ok(file)
}

struct Linux {
    device: Device,
    files: [Option<File>; 2],
    turn: usize,
}

fn poll_frame(
    files: &mut [Option<File>; 2],
    turn: &mut usize,
    timeout: Duration,
) -> Result<Option<(u8, Vec<u8>)>> {
    // A negative fd is ignored by poll. Keep the BLE/SLE indices stable.
    let mut fds = files.each_ref().map(|f| libc::pollfd {
        fd: f.as_ref().map_or(-1, AsRawFd::as_raw_fd),
        events: libc::POLLIN,
        revents: 0,
    });
    ensure!(fds.iter().any(|p| p.fd >= 0), "both radio channels closed");
    let ms = timeout.as_millis().clamp(1, i32::MAX as u128) as i32;
    // SAFETY: one pollfd per borrowed descriptor, fixed array remains live for poll.
    let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) };
    if n < 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() == std::io::ErrorKind::Interrupted {
            return Ok(None);
        }
        return Err(e.into());
    }
    if n == 0 {
        return Ok(None);
    }
    for i in [*turn, 1 - *turn] {
        let flags = fds[i].revents;
        if flags & libc::POLLIN != 0 {
            let mut data = vec![0; 20480];
            let n = files[i].as_mut().context("radio closed")?.read(&mut data)?;
            ensure!(n > 0, Code::Disconnected);
            *turn = 1 - i;
            data.truncate(n);
            return Ok(Some(([BLE, SLE][i], data)));
        }
        ensure!(flags == 0, Code::Disconnected);
    }
    Ok(None)
}

impl Transport for Linux {
    fn switch(&mut self, action: u32) -> Result<()> {
        let slot = match action {
            0 | 1 => 0,
            2 | 3 => 1,
            _ => bail!("invalid radio action"),
        };
        if action == 1 || action == 3 {
            self.files[slot] = None;
            return Ok(());
        }
        ensure!(self.files[slot].is_none(), Code::Busy);
        let d = &self.device;
        let unchanged = devices()?.into_iter().any(|now| {
            now.path() == d.path() && now.ready() && now.sle == d.sle && now.hci == d.hci
        });
        ensure!(
            unchanged,
            anyhow!(Code::Disconnected).context("USB controller mapping changed")
        );
        self.files[slot] = Some(if slot == 0 {
            user_socket(d.hci.context("missing HCI controller")?)?
        } else {
            let sle = d.sle.context("missing SLE node")?;
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!("/dev/hwsle{sle}"))?
        });
        Ok(())
    }
    fn send(&mut self, ch: u8, _kind: u8, data: &[u8]) -> Result<()> {
        let slot = match ch {
            BLE => 0,
            SLE => 1,
            _ => bail!("wrong radio"),
        };
        let f = self.files[slot].as_mut().context("radio closed")?;
        ensure!(f.write(data)? == data.len(), "short radio write");
        Ok(())
    }
    fn read(&mut self, timeout: Duration) -> Result<Option<(u8, Vec<u8>)>> {
        poll_frame(&mut self.files, &mut self.turn, timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::{fd::OwnedFd, unix::net::UnixDatagram};

    #[test]
    fn independent_channels_and_fair_polling() {
        let (b, bt) = UnixDatagram::pair().unwrap();
        let (s, st) = UnixDatagram::pair().unwrap();
        let mut files = [
            Some(File::from(OwnedFd::from(b))),
            Some(File::from(OwnedFd::from(s))),
        ];
        let mut turn = 0;
        let ms = Duration::from_millis(2);
        bt.send(&[1]).unwrap();
        bt.send(&[2]).unwrap();
        st.send(&[3]).unwrap();
        assert_eq!(
            poll_frame(&mut files, &mut turn, ms).unwrap(),
            Some((BLE, vec![1]))
        );
        assert_eq!(
            poll_frame(&mut files, &mut turn, ms).unwrap(),
            Some((SLE, vec![3]))
        );
        files[1] = None;
        assert_eq!(
            poll_frame(&mut files, &mut turn, ms).unwrap(),
            Some((BLE, vec![2]))
        );
        assert_eq!(poll_frame(&mut files, &mut turn, ms).unwrap(), None);
    }

    #[test]
    fn mapped_interfaces_and_real_revisions() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("ws73e-sys-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for (port, rev) in [("1-10", "0100"), ("1-2", "0318")] {
            let dev = root.join(port);
            let iface = root.join(format!("{port}:1.0"));
            fs::create_dir(&dev).unwrap();
            fs::create_dir(&iface).unwrap();
            for (k, v) in [
                ("idVendor", "ffff"),
                ("idProduct", "3733"),
                ("bcdDevice", rev),
            ] {
                fs::write(dev.join(k), v).unwrap();
            }
            for (k, v) in [
                ("bInterfaceClass", "e0"),
                ("bInterfaceSubClass", "02"),
                ("bInterfaceProtocol", "02"),
            ] {
                fs::write(iface.join(k), v).unwrap();
            }
            symlink("/sys/bus/usb/drivers/ws73e", iface.join("driver")).unwrap();
            fs::create_dir_all(iface.join("bluetooth/hci11")).unwrap();
            fs::create_dir_all(iface.join("misc/hwsle2")).unwrap();
        }
        let ds = enumerate(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(ds[0].ready());
        assert_eq!((ds[0].hci, ds[0].sle), (Some(11), Some(2)));
        assert_eq!(ds[1].revision(), 0x0100);
        assert!(ds[1].is_rom());
    }
}
