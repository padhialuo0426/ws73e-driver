// SPDX-License-Identifier: GPL-2.0-only
use anyhow::Result;
use std::time::Duration;

/// One open module. Reads yield one controller frame plus its logical queue ID.
pub trait Transport {
    /// USB reads, invalid receive frames, peak queued frames. Kernel backends
    /// that do not expose the underlying USB counters return None.
    fn usb_stats(&self) -> Option<(u64, u64, usize)> {
        None
    }

    fn switch(&mut self, action: u32) -> Result<()>;
    fn send(&mut self, channel: u8, kind: u8, data: &[u8]) -> Result<()>;
    fn read(&mut self, timeout: Duration) -> Result<Option<(u8, Vec<u8>)>>;
}

#[cfg(all(
    target_os = "linux",
    not(any(feature = "linux-usb", feature = "linux-kernel"))
))]
compile_error!("Linux requires the default nusb backend or --features linux-kernel");

#[cfg(not(all(target_os = "linux", feature = "linux-kernel")))]
mod boot;
#[cfg(not(all(target_os = "linux", feature = "linux-kernel")))]
mod hcc;
#[cfg(not(all(target_os = "linux", feature = "linux-kernel")))]
mod usb;
#[cfg(not(all(target_os = "linux", feature = "linux-kernel")))]
use usb as backend;
#[cfg(all(target_os = "linux", feature = "linux-kernel"))]
#[path = "linux.rs"]
mod backend;
#[cfg(windows)]
mod windows;

pub(crate) use backend::diagnose;
pub use backend::{Device, devices};

pub const KERNEL_DRIVER: bool = cfg!(all(target_os = "linux", feature = "linux-kernel"));
pub const TRANSPORT: &str = if KERNEL_DRIVER { "ws73e.ko" } else { "nusb" };
/// Only the USB bridge may load firmware while idle. Windows has its own loader.
pub const BRIDGE_LOADER: bool = !cfg!(windows) && !KERNEL_DRIVER;

#[cfg(all(target_os = "linux", feature = "linux-kernel"))]
pub fn embedded_sha256() -> Option<&'static str> {
    None
}
#[cfg(not(all(target_os = "linux", feature = "linux-kernel")))]
pub fn embedded_sha256() -> Option<&'static str> {
    include_str!("../../../firmware/ws73e/SHA256SUMS")
        .lines()
        .find_map(|line| line.strip_suffix("  ws73.bin"))
}
