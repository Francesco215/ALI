//! Building ZMK firmware locally and flashing it: no UI, no GitHub.
//!
//! - [`config`]: a zmk-config repo and its `build.yaml` targets.
//! - [`toolchain`]: the build environment under `~/.cache/zmk-keymap-studio`
//!   (set up by `scripts/zmk-setup.sh`) and `west build`.
//! - [`flash`]: finding a UF2 bootloader drive and copying firmware onto it.
//! - [`git`]: committing the keymap to the repo's local history.
//! - [`state`]: what was last built and flashed, remembered between runs.
//!
//! Everything here blocks: callers run it off the UI thread.

pub mod config;
pub mod flash;
pub mod git;
pub mod state;
pub mod studio;
pub mod toolchain;
pub mod usb;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Error {
        Error { message: message.into() }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
