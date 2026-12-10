//! Flashing over a UF2 bootloader: the board shows up as a small USB drive
//! (after a double-tap of reset) and takes a `.uf2` file copied onto it.

use std::fs::File;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

use crate::Error;

/// A mounted UF2 bootloader drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uf2Drive {
    pub mount: PathBuf,
    /// `Model:` from INFO_UF2.TXT, e.g. "nice!nano".
    pub model: String,
    /// `Board-ID:` from INFO_UF2.TXT, e.g. "nRF52840-nicenano".
    pub board_id: String,
}

/// Volume labels of common ZMK boards' UF2 bootloaders. Only drives with
/// one of these labels are ever mounted by `mount_bootloaders`.
#[cfg(target_os = "linux")]
const BOOTLOADER_LABELS: &[&str] = &["NICENANO", "NRF52BOOT", "XIAO-SENSE", "RPI-RP2", "SUPERMINI"];

/// Which bootloader Board-ID a ZMK board's drive reports. None = unknown board.
fn expected_board_id(board: &str) -> Option<&'static str> {
    let table: &[(&str, &str)] = &[
        ("nice_nano", "nicenano"),
        ("nrfmicro", "nrfmicro"),
        ("seeeduino_xiao_ble", "xiao"),
        ("xiao_ble", "xiao"),
        ("rpi_pico", "RPI-RP2"),
    ];
    table.iter().find(|(prefix, _)| board.starts_with(prefix)).map(|(_, id)| *id)
}

impl Uf2Drive {
    /// Some(true/false) when the board is known, None when it is not.
    pub fn matches_board(&self, board: &str) -> Option<bool> {
        let id = expected_board_id(board)?;
        let id = id.to_ascii_lowercase();
        Some(
            self.board_id.to_ascii_lowercase().contains(&id)
                || self.model.to_ascii_lowercase().replace('!', "").contains(&id),
        )
    }
}

/// Read a drive's INFO_UF2.TXT. None = not a UF2 bootloader.
pub fn probe(mount: &Path) -> Option<Uf2Drive> {
    let info = std::fs::read_to_string(mount.join("INFO_UF2.TXT")).ok()?;
    let field = |name: &str| {
        info.lines()
            .find_map(|l| l.strip_prefix(name).map(|v| v.trim().to_string()))
            .unwrap_or_default()
    };
    Some(Uf2Drive { mount: mount.to_path_buf(), model: field("Model:"), board_id: field("Board-ID:") })
}

/// Every mounted UF2 bootloader drive.
pub fn find_drives() -> Vec<Uf2Drive> {
    mounted_paths().into_iter().filter_map(|mount| probe(&mount)).collect()
}

#[cfg(target_os = "linux")]
fn mounted_paths() -> Vec<PathBuf> {
    mounts().into_iter().map(|mount| mount.mount_point).collect()
}

#[cfg(target_os = "macos")]
fn mounted_paths() -> Vec<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt as _;

    // macOS mounts external volumes automatically. Ask for the actual mount
    // table so an ordinary folder or alias in /Volumes cannot become a drive.
    // SAFETY: a null buffer asks getfsstat for the number of mounts.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count <= 0 {
        return Vec::new();
    }
    // SAFETY: statfs is a plain C struct. getfsstat fills this buffer.
    let mut mounts: Vec<libc::statfs> = vec![unsafe { std::mem::zeroed() }; count as usize + 1];
    let Ok(bytes) = i32::try_from(std::mem::size_of_val(mounts.as_slice())) else { return Vec::new() };
    // SAFETY: the buffer is writable for exactly `bytes` bytes.
    let filled = unsafe { libc::getfsstat(mounts.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    let Ok(filled) = usize::try_from(filled) else { return Vec::new() };
    mounts.truncate(filled);
    mounts
        .iter()
        .filter_map(|mount| {
            // SAFETY: getfsstat supplies null-terminated names in these fields.
            let filesystem = unsafe { CStr::from_ptr(mount.f_fstypename.as_ptr()) }.to_bytes();
            let device = unsafe { CStr::from_ptr(mount.f_mntfromname.as_ptr()) }.to_bytes();
            let name = unsafe { CStr::from_ptr(mount.f_mntonname.as_ptr()) }.to_bytes();
            let path = Path::new(OsStr::from_bytes(name));
            (matches!(filesystem, b"msdos" | b"exfat")
                && device.starts_with(b"/dev/disk")
                && mount.f_flags & libc::MNT_RDONLY as u32 == 0
                && path.parent() == Some(Path::new("/Volumes")))
                .then(|| path.to_path_buf())
        })
        .collect()
}

#[cfg(target_os = "linux")]
struct Mount {
    device: String,
    mount_point: PathBuf,
}

#[cfg(target_os = "linux")]
fn mounts() -> Vec<Mount> {
    let text = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let device = unescape(fields.next()?);
            let mount_point = PathBuf::from(unescape(fields.next()?));
            let fstype = fields.next()?;
            matches!(fstype, "vfat" | "msdos" | "fat" | "exfat" | "fuseblk")
                .then_some(Mount { device, mount_point })
        })
        .collect()
}

/// /proc/mounts writes spaces and the like as `\040`.
#[cfg(target_os = "linux")]
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() && bytes[i + 1..i + 4].iter().all(|b| (b'0'..=b'7').contains(b)) {
            let n = (bytes[i + 1] - b'0') * 64 + (bytes[i + 2] - b'0') * 8 + (bytes[i + 3] - b'0');
            out.push(n);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether a bootloader drive is plugged in (mounted or not yet).
#[cfg(target_os = "linux")]
pub fn bootloader_present() -> bool {
    std::fs::read_dir("/dev/disk/by-label").is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| BOOTLOADER_LABELS.contains(&e.file_name().to_string_lossy().as_ref()))
    })
}

/// Whether the bootloader drive has appeared in Finder.
#[cfg(target_os = "macos")]
pub fn bootloader_present() -> bool {
    !find_drives().is_empty()
}

/// Mount bootloader drives that are plugged in but not mounted (no desktop
/// automount, for instance), through udisks as the desktop would. Only
/// drives labelled like a known bootloader are touched.
#[cfg(target_os = "linux")]
pub fn mount_bootloaders() {
    let Ok(entries) = std::fs::read_dir("/dev/disk/by-label") else { return };
    let mounted: Vec<PathBuf> = mounts()
        .iter()
        .filter_map(|m| std::fs::canonicalize(&m.device).ok())
        .collect();
    for entry in entries.flatten() {
        let label = entry.file_name().to_string_lossy().into_owned();
        if !BOOTLOADER_LABELS.contains(&label.as_str()) {
            continue;
        }
        let Ok(device) = std::fs::canonicalize(entry.path()) else { continue };
        if mounted.contains(&device) {
            continue;
        }
        let _ = Command::new("udisksctl")
            .args(["mount", "--no-user-interaction", "-b"])
            .arg(&device)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// macOS mounts external drives automatically.
#[cfg(target_os = "macos")]
pub fn mount_bootloaders() {}

/// Copy `uf2` onto `drive`. The bootloader reboots into the new firmware as
/// soon as it has every block, often before the copy "finishes" from the
/// computer's side: once all bytes are written, the drive vanishing is
/// success, not an error.
pub fn flash(uf2: &Path, drive: &Uf2Drive) -> Result<(), Error> {
    let data = std::fs::read(uf2).map_err(|e| Error::new(format!("cannot read {}: {e}", uf2.display())))?;
    if data.len() < 512 || &data[0..4] != b"UF2\n" {
        return Err(Error::new(format!("{} is not a UF2 file", uf2.display())));
    }
    let target = drive.mount.join(uf2.file_name().unwrap_or("zmk.uf2".as_ref()));
    let mut file = File::create(&target)
        .map_err(|e| Error::new(format!("cannot write to {}: {e}", drive.mount.display())))?;
    file.write_all(&data)
        .map_err(|e| Error::new(format!("copying to {} failed: {e}", drive.mount.display())))?;
    match file.sync_all() {
        Ok(()) => Ok(()),
        // All bytes were handed over; the board rebooted under us.
        Err(_) if !drive.mount.join("INFO_UF2.TXT").exists() => Ok(()),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::BrokenPipe) => Ok(()),
        Err(e) if e.raw_os_error() == Some(5) /* EIO */ => Ok(()),
        Err(e) => Err(Error::new(format!("finishing the copy to {} failed: {e}", drive.mount.display()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zmk-fw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn probe_and_match() {
        let dir = temp_dir("probe");
        assert_eq!(probe(&dir), None);
        std::fs::write(
            dir.join("INFO_UF2.TXT"),
            "UF2 Bootloader 0.6.0 lib/nrfx (v2.0.0)\r\nModel: nice!nano\r\nBoard-ID: nRF52840-nicenano\r\n",
        )
        .unwrap();
        let drive = probe(&dir).unwrap();
        assert_eq!(drive.model, "nice!nano");
        assert_eq!(drive.board_id, "nRF52840-nicenano");
        assert_eq!(drive.matches_board("nice_nano_v2"), Some(true));
        assert_eq!(drive.matches_board("seeeduino_xiao_ble"), Some(false));
        assert_eq!(drive.matches_board("some_custom_board"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn flash_copies_and_refuses_non_uf2() {
        let dir = temp_dir("flash");
        std::fs::write(dir.join("INFO_UF2.TXT"), "Board-ID: nRF52840-nicenano\n").unwrap();
        let drive = probe(&dir).unwrap();
        let src = temp_dir("flash-src");
        let bad = src.join("bad.uf2");
        std::fs::write(&bad, b"hello").unwrap();
        assert!(flash(&bad, &drive).is_err());
        let good = src.join("zmk.uf2");
        let mut block = b"UF2\n".to_vec();
        block.resize(512, 0);
        std::fs::write(&good, &block).unwrap();
        flash(&good, &drive).unwrap();
        assert_eq!(std::fs::read(dir.join("zmk.uf2")).unwrap(), block);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(src).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mount_escapes() {
        assert_eq!(unescape("/media/me/MY\\040DRIVE"), "/media/me/MY DRIVE");
        assert_eq!(unescape("/plain"), "/plain");
    }
}
