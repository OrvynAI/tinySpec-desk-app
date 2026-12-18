//! Platform-specific transport adapters.

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod ble;
pub mod usb;
pub mod wifi;
