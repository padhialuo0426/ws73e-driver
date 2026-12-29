// SPDX-License-Identifier: GPL-2.0-only
use super::{boot, hcc::Hcc};
use crate::{Radio, device::check, error::Code};
use anyhow::{Context, Result, anyhow, ensure};
use nusb::descriptors::TransferType;
use nusb::transfer::{
    Buffer, Bulk, ControlOut, ControlType, In, Interrupt, Out, Recipient, TransferError,
};
use nusb::{DeviceInfo, Endpoint, Interface, MaybeFuture};
use serde_json::Value;
use std::time::Duration;

pub const ROM: u16 = 0x0100;
pub const RUNTIME: u16 = 0x0318;
pub const IO_TIMEOUT: Duration = Duration::from_millis(1200);

pub(super) fn enumerate() -> Result<Vec<DeviceInfo>> {
    let mut list: Vec<_> = nusb::list_devices()
        .wait()?
        .filter(|d| d.vendor_id() == 0xffff && d.product_id() == 0x3733)
        .collect();
    #[cfg(target_os = "macos")]
    list.sort_by_key(DeviceInfo::location_id);
    #[cfg(target_os = "linux")]
    {
        list.retain(|d| {
            d.interfaces().any(|i| {
                (i.interface_number(), i.class(), i.subclass(), i.protocol()) == (0, 0xe0, 2, 2)
            })
        });
        list.sort_by(|a, b| (a.busnum(), a.port_chain()).cmp(&(b.busnum(), b.port_chain())));
    }
    #[cfg(windows)]
    list.sort_by(|a, b| {
        (a.bus_id(), a.port_chain(), a.port_number()).cmp(&(
            b.bus_id(),
            b.port_chain(),
            b.port_number(),
        ))
    });
    Ok(list)
}

pub struct Usb {
    iface: Interface,
    input: Endpoint<Bulk, In>,
    out: Endpoint<Bulk, Out>,
    interrupt: Option<Endpoint<Interrupt, In>>,
    #[cfg(windows)]
    _reservation: std::os::windows::io::OwnedHandle,
}

impl Usb {
    pub fn open(info: &DeviceInfo) -> Result<Self> {
        #[cfg(windows)]
        let _reservation = super::windows::reserve(&location(info))?;
        #[cfg(windows)]
        ensure!(
            info.driver()
                .is_some_and(|name| name.eq_ignore_ascii_case("winusb")),
            anyhow!(Code::Init)
                .context("WS73E is not bound to WinUSB; check Device Manager and the hotplug task")
        );
        #[cfg(target_os = "linux")]
        ensure!(
            !linux_bound(info),
            anyhow!(Code::Busy)
                .context("USB interface is already bound. Close the other session or use the optional linux-kernel CLI with ws73e.ko")
        );
        let dev = info.open().wait().map_err(|e| {
            #[cfg(target_os = "linux")]
            if e.kind() == nusb::ErrorKind::PermissionDenied {
                return anyhow!(e).context("USB read/write access denied; see linux/udev/70-ws73e.rules and reconnect the device");
            }
            anyhow!(e).context("open WS73E")
        })?;
        let iface = dev
            .claim_interface(0)
            .wait()
            .context("claim interface 0; close other WS73E applications")?;
        let desc = iface
            .descriptor()
            .context("no active USB interface descriptor")?;
        ensure!(
            (
                desc.class(),
                desc.subclass(),
                desc.protocol(),
                desc.alternate_setting()
            ) == (0xe0, 2, 2, 0),
            anyhow!(Code::Unsupported).context("unexpected WS73E interface")
        );
        let runtime = match info.device_version() {
            ROM => false,
            RUNTIME => true,
            rev => {
                return Err(anyhow!(Code::Unsupported)
                    .context(format!("unsupported USB revision {rev:04x}")));
            }
        };
        let expected: &[u8] = if runtime {
            &[1, 2, 0x81, 0x82, 0x83]
        } else {
            &[1, 0x81]
        };
        let mut addresses = Vec::new();
        for ep in desc.endpoints() {
            let kind = if ep.address() == 0x83 {
                TransferType::Interrupt
            } else {
                TransferType::Bulk
            };
            ensure!(
                ep.transfer_type() == kind && ep.max_packet_size() != 0,
                "invalid endpoint {:02x}",
                ep.address()
            );
            addresses.push(ep.address());
        }
        addresses.sort_unstable();
        ensure!(
            addresses == expected && usize::from(desc.num_endpoints()) == expected.len(),
            "unexpected endpoints {addresses:02x?}"
        );
        let input = iface.endpoint(0x81)?;
        let out = iface.endpoint(1)?;
        let interrupt = if runtime {
            Some(iface.endpoint(0x83)?)
        } else {
            None
        };
        Ok(Self {
            iface,
            input,
            out,
            interrupt,
            #[cfg(windows)]
            _reservation,
        })
    }
    pub fn runtime(&self) -> bool {
        self.interrupt.is_some()
    }
    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let done = self.out.transfer_blocking(bytes.into(), IO_TIMEOUT);
        done.status.context("USB bulk OUT 01")?;
        ensure!(
            done.actual_len == bytes.len(),
            "short USB write {}/{}",
            done.actual_len,
            bytes.len()
        );
        // Only runtime HCC requests require a short-packet delimiter.
        if self.runtime()
            && !bytes.is_empty()
            && bytes.len().is_multiple_of(self.out.max_packet_size())
        {
            self.out
                .transfer_blocking(Buffer::new(0), IO_TIMEOUT)
                .status
                .context("HCC zero-length packet")?;
        }
        Ok(())
    }
    pub fn read(&mut self, timeout: Duration) -> Result<Option<Buffer>> {
        // Do not cancel a healthy bulk IN merely because a polling interval elapsed.
        if self.input.pending() == 0 {
            self.input
                .submit(Buffer::new(if self.runtime() { 20480 } else { 512 }));
        }
        self.input
            .wait_next_complete(timeout)
            .map(|v| v.into_result().context("USB bulk IN 81"))
            .transpose()
    }
    pub fn pulse(&mut self) -> Result<()> {
        self.control(28)?;
        let ep = self.interrupt.as_mut().context("runtime required")?;
        let reply = ep
            .transfer_blocking(
                Buffer::new(ep.max_packet_size()),
                Duration::from_millis(350),
            )
            .into_result()
            .context("heartbeat acknowledgement")?;
        ensure!(
            reply.len() == 8 && (reply[3] & 8) != 0,
            anyhow!(Code::Init).context("invalid WS73E heartbeat acknowledgement")
        );
        Ok(())
    }
    pub fn wait_ready(&mut self) -> Result<()> {
        let ep = self.interrupt.as_mut().context("runtime required")?;
        // Consume cancellation before a later heartbeat read uses the same endpoint.
        let done = ep.transfer_blocking(
            Buffer::new(ep.max_packet_size()),
            Duration::from_millis(350),
        );
        if done.status != Err(TransferError::Cancelled) {
            done.status.context("USB interrupt IN 83")?;
        }
        Ok(())
    }
    pub fn control(&self, action: u32) -> Result<()> {
        self.iface
            .control_out(
                ControlOut {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: 0,
                    value: 0,
                    index: 0,
                    data: &action.to_le_bytes(),
                },
                IO_TIMEOUT,
            )
            .wait()
            .with_context(|| format!("EP0 action {action}"))
    }
}

pub struct Device(DeviceInfo);

#[cfg(target_os = "linux")]
pub(super) fn location(info: &DeviceInfo) -> String {
    info.sysfs_path()
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
#[cfg(target_os = "linux")]
fn linux_bound(info: &DeviceInfo) -> bool {
    info.sysfs_path()
        .join(format!("{}:1.0/driver", location(info)))
        .is_symlink()
}

#[cfg(target_os = "macos")]
pub(super) fn location(info: &DeviceInfo) -> String {
    format!("{:08x}", info.location_id())
}
#[cfg(windows)]
pub(super) fn location(info: &DeviceInfo) -> String {
    if info.port_chain().is_empty() || info.bus_id().is_empty() {
        return format!(
            "{}:{}",
            info.parent_instance_id().to_string_lossy(),
            info.port_number()
        );
    }
    let path = info
        .port_chain()
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(".");
    format!("{}:{path}", info.bus_id())
}

pub fn devices() -> Result<Vec<Device>> {
    Ok(enumerate()?.into_iter().map(Device).collect())
}
impl Device {
    pub fn path(&self) -> String {
        format!("{}:{}", self.port_id(), self.serial())
    }
    pub fn serial(&self) -> String {
        self.0.serial_number().unwrap_or_default().to_owned()
    }
    pub fn port_id(&self) -> String {
        location(&self.0)
    }
    pub fn port(&self) -> String {
        format!("USB {}", self.port_id())
    }
    pub fn is_rom(&self) -> bool {
        self.revision() == ROM
    }
    pub fn revision(&self) -> u16 {
        self.0.device_version()
    }
    pub fn driver(&self) -> Option<&str> {
        #[cfg(windows)]
        {
            self.0.driver()
        }
        #[cfg(target_os = "linux")]
        {
            Some(if linux_bound(&self.0) {
                "kernel-bound"
            } else {
                "usbfs"
            })
        }
        #[cfg(target_os = "macos")]
        {
            Some("IOKit")
        }
    }
    fn identified_and_available(&self) -> bool {
        #[cfg(target_os = "linux")]
        if linux_bound(&self.0) {
            return false;
        }
        self.0.serial_number().is_some_and(|s| !s.is_empty())
    }
    pub fn can_auto_boot(&self) -> bool {
        self.is_rom() && self.identified_and_available()
    }
    pub fn supports_reset(&self) -> bool {
        self.revision() == RUNTIME && self.identified_and_available()
    }
    pub fn check(&self) -> Result<()> {
        Usb::open(&self.0).map(drop)
    }
    pub fn boot(&self) -> Result<()> {
        self.boot_with(Duration::from_secs(15))
    }
    pub fn boot_with(&self, timeout: Duration) -> Result<()> {
        boot::runtime(&self.0, false, timeout).map(drop)
    }
    pub fn open(&self) -> Result<Radio> {
        self.open_with(false, Duration::from_secs(15))
    }
    pub fn open_with(&self, no_boot: bool, timeout: Duration) -> Result<Radio> {
        let dev = boot::runtime(&self.0, no_boot, timeout)?;
        let hcc = Hcc::start(dev).map_err(|e| {
            if Code::classify(&e) == Code::Other {
                e.context(Code::Init)
            } else {
                e
            }
        })?;
        Ok(Radio::new(hcc))
    }
    pub fn reset_firmware(&self, timeout: Duration) -> Result<()> {
        #[cfg(target_os = "linux")]
        ensure!(
            !linux_bound(&self.0),
            anyhow!(Code::Busy).context("USB interface already bound")
        );
        ensure!(
            self.supports_reset(),
            anyhow!(Code::Unsupported)
                .context("firmware reset needs an identified REV_0318 runtime with serial number")
        );
        let dev = boot::restart(&self.0, timeout)?;
        Hcc::start(dev)
            .context("configuration after firmware restart")
            .map(drop)
    }
}

pub(crate) fn diagnose(ds: &[Device], checks: &mut Vec<Value>) {
    match boot::verify() {
        Ok(()) => checks.push(check(
            "firmware",
            "pass",
            "Embedded firmware and calibration files match SHA256SUMS",
        )),
        Err(e) => checks.push(check("firmware", "fail", format!("{e:#}"))),
    }
    #[cfg(windows)]
    checks.push(match super::windows::hotplug() {
        Ok(true) => check(
            "hotplug",
            "pass",
            "WS73E Hotplug registered with the expected executable, triggers and service account",
        ),
        Ok(false) => check(
            "hotplug",
            "warn",
            "No installed WS73E hotplug integration; standalone WinUSB access only",
        ),
        Err(e) => check("hotplug", "fail", format!("{e:#}")),
    });
    for d in ds {
        // Open and drop a normal non-seizing handle only. No power, reset,
        // interface detach or firmware operations in diagnostics.
        match d.check() {
            Ok(()) => checks.push(check(
                "usb_interface",
                "pass",
                format!("{}: interface 0 available", d.port()),
            )),
            Err(e) => checks.push(check(
                "usb_interface",
                "fail",
                format!("{}: {}: {e:#}", d.port(), Code::classify(&e).name()),
            )),
        }
    }
}
