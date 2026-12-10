//! Settings and platform registration for the desktop layout shortcut.

use std::path::PathBuf;
use zmk_firmware::usb::UsbIds;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Off,
    Enabled,
    #[cfg(target_os = "macos")]
    Approval,
    Unavailable,
}

fn keyboard_path() -> PathBuf {
    crate::settings::config_dir().join("layout-shortcut-keyboard.json")
}

pub(super) fn keyboard_ids() -> UsbIds {
    std::fs::read(keyboard_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(super) fn status() -> Status {
    platform::status()
}
pub(super) fn enabled(status: Status) -> bool {
    match status {
        Status::Enabled => true,
        #[cfg(target_os = "macos")]
        Status::Approval => true,
        _ => false,
    }
}
pub(super) fn hint() -> &'static str {
    platform::hint()
}
#[cfg(target_os = "macos")]
pub(super) use macos::open_settings;
#[cfg(target_os = "linux")]
pub(super) fn error() -> Option<String> {
    linux::error()
}

pub(super) fn set_enabled(enabled: bool, keyboard: &UsbIds) -> Result<(), String> {
    if enabled {
        let path = keyboard_path();
        let keyboard = UsbIds {
            restartable: false,
            ..keyboard.clone()
        };
        let bytes = serde_json::to_vec(&keyboard).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(crate::settings::config_dir())
            .map_err(|error| error.to_string())?;
        crate::debug_state::write_atomic(&path, &bytes).map_err(|error| error.to_string())?;
    }
    platform::set_enabled(enabled)
}

#[cfg(target_os = "linux")]
pub(super) use linux::exec_helper;
