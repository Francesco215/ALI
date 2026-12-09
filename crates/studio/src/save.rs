//! Saving the keymap back to disk without losing the file's identity.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Symlink hops followed before giving up (Linux's own limit).
const MAX_SYMLINKS: usize = 40;

/// Write `bytes` to the file at `path`, atomically.
///
/// - A symlink is followed: the file it points to is replaced and the link
///   itself stays a link (keymaps are often symlinked into a zmk-config
///   checkout). A dangling link is followed too: its target is created.
/// - A read-only target is refused, like other editors do, instead of being
///   replaced behind the user's back.
/// - The new content goes to a uniquely named temporary file in the target's
///   own directory (so the rename never crosses filesystems and never
///   clobbers an unrelated file), which is then renamed over the target.
///   That directory must be writable; the error says so when it is not.
/// - The target's permission bits are kept.
///
/// The rename gives the target a new inode, so other hard links to it keep
/// the old content; that is the price of never leaving a half-written keymap.
pub fn save_file(path: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let target = resolve_target(path)?;
    if let Ok(meta) = std::fs::metadata(&target) {
        if meta.is_file() && meta.permissions().readonly() {
            return Err(Error::new(ErrorKind::PermissionDenied, "the file is read-only"));
        }
    }
    let dir = match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (tmp, mut file) = create_temp(&dir, &name).map_err(|err| {
        if err.kind() == ErrorKind::PermissionDenied {
            Error::new(
                err.kind(),
                format!(
                    "the folder {} is not writable (saving writes a temporary file next to the keymap): {err}",
                    dir.display()
                ),
            )
        } else {
            err
        }
    })?;
    let result = (|| {
        file.write_all(bytes)?;
        if let Ok(meta) = std::fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map(|()| target)
}

/// The file a save writes: `path` with all symlinks resolved. A dangling
/// link resolves to the (missing) file it points to, so the save recreates
/// that file and the link stays a link; a missing plain path is itself.
fn resolve_target(path: &Path) -> std::io::Result<PathBuf> {
    if let Ok(target) = std::fs::canonicalize(path) {
        return Ok(target);
    }
    let mut target = path.to_path_buf();
    for _ in 0..MAX_SYMLINKS {
        match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let next = std::fs::read_link(&target)?;
                target = match target.parent() {
                    Some(dir) if next.is_relative() => dir.join(next),
                    _ => next,
                };
            }
            _ => return Ok(target),
        }
    }
    Err(Error::new(
        ErrorKind::InvalidInput,
        format!("too many levels of symbolic links at {}", path.display()),
    ))
}

/// Create a new, empty file `.<name>.<pid>.<n>.tmp` in `dir` that did not exist before.
fn create_temp(dir: &Path, name: &str) -> std::io::Result<(PathBuf, File)> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let pid = std::process::id();
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".{name}.{pid}.{n}.tmp"));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("studio-save-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn plain_file_is_replaced_and_no_temp_file_is_left() {
        let dir = scratch("plain");
        let path = dir.join("a.keymap");
        std::fs::write(&path, "old").unwrap();
        save_file(&path, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(entries(&dir), vec!["a.keymap"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn existing_tmp_sibling_is_left_alone() {
        let dir = scratch("sibling");
        let path = dir.join("a.keymap");
        std::fs::write(&path, "old").unwrap();
        std::fs::write(dir.join("a.keymap.tmp"), "user notes").unwrap();
        save_file(&path, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(dir.join("a.keymap.tmp")).unwrap(), "user notes");
        assert_eq!(entries(&dir), vec!["a.keymap", "a.keymap.tmp"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_is_kept_and_its_target_is_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("symlink");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        let real = dir.join("real/real.keymap");
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.join("link.keymap");
        std::os::unix::fs::symlink("real/real.keymap", &link).unwrap();

        let written = save_file(&link, b"new").unwrap();

        assert_eq!(written, std::fs::canonicalize(&real).unwrap());
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_link(&link).unwrap(), PathBuf::from("real/real.keymap"));
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(entries(&dir), vec!["link.keymap", "real"]);
        assert_eq!(entries(&dir.join("real")), vec!["real.keymap"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn read_only_file_is_refused() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("readonly");
        let path = dir.join("ro.keymap");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();

        let err = save_file(&path, b"new").unwrap_err();

        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        assert!(err.to_string().contains("read-only"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o444);
        assert_eq!(entries(&dir), vec!["ro.keymap"]);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_stays_a_link_and_its_target_is_created() {
        let dir = scratch("dangling");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        let link = dir.join("dangling.keymap");
        std::os::unix::fs::symlink("real/gone.keymap", &link).unwrap();

        let written = save_file(&link, b"x").unwrap();

        assert_eq!(written, dir.join("real/gone.keymap"));
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_link(&link).unwrap(), PathBuf::from("real/gone.keymap"));
        assert_eq!(std::fs::read_to_string(&link).unwrap(), "x");
        assert_eq!(entries(&dir.join("real")), vec!["gone.keymap"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_loop_is_an_error() {
        let dir = scratch("loop");
        let a = dir.join("a.keymap");
        std::os::unix::fs::symlink("b.keymap", &a).unwrap();
        std::os::unix::fs::symlink("a.keymap", dir.join("b.keymap")).unwrap();
        assert!(save_file(&a, b"x").is_err());
        assert!(std::fs::symlink_metadata(&a).unwrap().file_type().is_symlink());
        assert_eq!(entries(&dir), vec!["a.keymap", "b.keymap"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unwritable_folder_error_names_the_folder() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("rodir");
        let sub = dir.join("ro");
        std::fs::create_dir_all(&sub).unwrap();
        let path = sub.join("a.keymap");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Root can write anywhere: then there is nothing to check.
        let probe = OpenOptions::new().write(true).create_new(true).open(sub.join("probe"));
        if probe.is_ok() {
            let _ = std::fs::remove_file(sub.join("probe"));
        } else {
            let err = save_file(&path, b"new").unwrap_err();
            assert_eq!(err.kind(), ErrorKind::PermissionDenied);
            assert!(err.to_string().contains("not writable"), "{err}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        }
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_save_leaves_no_temp_file() {
        let dir = scratch("fail");
        // The target is a directory, so the rename fails.
        std::fs::create_dir_all(dir.join("a.keymap")).unwrap();
        assert!(save_file(&dir.join("a.keymap"), b"new").is_err());
        assert_eq!(entries(&dir), vec!["a.keymap"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
