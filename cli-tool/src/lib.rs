// SPDX-License-Identifier: GPL-2.0-only
//! Shared WS73E BLE/SLE controller protocol. Backends own the OS device handles.
pub mod link;
pub mod platform;
pub mod radio;
pub use platform::{Device, devices};
pub use radio::Radio;
pub mod device;
pub mod error;
pub mod flow;
pub mod message;
pub mod session;
pub mod testsuite;
