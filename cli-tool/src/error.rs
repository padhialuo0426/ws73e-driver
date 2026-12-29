// SPDX-License-Identifier: GPL-2.0-only
//! Stable CLI error categories. Preserve the source error chain for diagnostics.
use std::{fmt, io};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Code {
    Other = 1,
    Usage = 2,
    NotFound = 3,
    Busy = 4,
    Permission = 5,
    Init = 6,
    Timeout = 7,
    Disconnected = 8,
    Validation = 9,
    Unsupported = 10,
    Partial = 11,
    Interrupted = 130,
}

impl Code {
    pub fn name(self) -> &'static str {
        match self {
            Self::Other => "ERROR",
            Self::Usage => "INVALID_ARGUMENT",
            Self::NotFound => "DEVICE_NOT_FOUND",
            Self::Busy => "DEVICE_BUSY",
            Self::Permission => "PERMISSION_DENIED",
            Self::Init => "INIT_FAILED",
            Self::Timeout => "TIMEOUT",
            Self::Disconnected => "DISCONNECTED",
            Self::Validation => "VALIDATION_FAILED",
            Self::Unsupported => "UNSUPPORTED",
            Self::Partial => "PARTIAL_FAILURE",
            Self::Interrupted => "INTERRUPTED",
        }
    }
    pub fn classify(err: &anyhow::Error) -> Self {
        if let Some(code) = err.downcast_ref::<Self>() {
            return *code;
        }
        if let Some(e) = err.downcast_ref::<io::Error>() {
            return match e.kind() {
                io::ErrorKind::PermissionDenied => Self::Permission,
                io::ErrorKind::TimedOut => Self::Timeout,
                io::ErrorKind::ResourceBusy => Self::Busy,
                io::ErrorKind::Unsupported => Self::Unsupported,
                io::ErrorKind::NotConnected
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::UnexpectedEof => Self::Disconnected,
                _ => Self::Other,
            };
        }
        #[cfg(not(all(target_os = "linux", feature = "linux-kernel")))]
        {
            if let Some(e) = err.downcast_ref::<nusb::Error>() {
                return match e.kind() {
                    nusb::ErrorKind::Busy => Self::Busy,
                    nusb::ErrorKind::PermissionDenied => Self::Permission,
                    nusb::ErrorKind::Disconnected => Self::Disconnected,
                    nusb::ErrorKind::NotFound => Self::NotFound,
                    nusb::ErrorKind::Unsupported => Self::Unsupported,
                    _ => Self::Other,
                };
            }
            if let Some(e) = err.downcast_ref::<nusb::transfer::TransferError>() {
                use nusb::transfer::TransferError::*;
                return match e {
                    Cancelled => Self::Timeout,
                    Disconnected => Self::Disconnected,
                    _ => Self::Other,
                };
            }
        }
        Self::Other
    }
}
impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
impl std::error::Error for Code {}
