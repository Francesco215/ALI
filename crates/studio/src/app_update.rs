//! Updates for the managed Linux AppImage and the installed macOS app.

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::{check, managed, RELEASES};

use std::path::PathBuf;
#[cfg(not(target_os = "macos"))]
use std::process::{Command, Stdio};

/// The outer AppImage, including when started through the `ali` symlink.
/// Desktop apps can inherit APPIMAGE from the terminal that launched them.
pub fn image() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDIR")?);
    if std::env::current_exe().ok()? != dir.join("usr/bin/ali").canonicalize().ok()? {
        return None;
    }
    PathBuf::from(std::env::var_os("APPIMAGE")?).canonicalize().ok()
}

#[cfg(not(target_os = "macos"))]
pub fn managed() -> bool {
    let Some(image) = image() else { return false };
    let data = std::env::var_os("XDG_DATA_HOME").filter(|p| !p.is_empty()).map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
    data.and_then(|p| p.join("ali/ALI-x86_64.AppImage").canonicalize().ok()).as_ref() == Some(&image)
}

#[cfg(not(target_os = "macos"))]
pub fn check() -> Result<bool, String> {
    let result = Command::new("bash")
        .args(["-c", include_str!("../../../scripts/install.sh"), "ali-installer", "--update"])
        .stdin(Stdio::null()).output().map_err(|e| format!("Could not check for an ALI update: {e}"))?;
    if result.status.success() {
        Ok(result.stdout.starts_with(b"Update ready"))
    } else {
        let errors = String::from_utf8_lossy(&result.stderr);
        Err(format!("Could not update ALI: {}", errors.lines().last().unwrap_or("try again later")))
    }
}
