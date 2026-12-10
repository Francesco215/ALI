use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Write};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use semver::Version;
use serde::Deserialize;

pub const RELEASES: &str = "https://github.com/Francesco215/ALI/releases";
const REPO_API: &str = "repos/Francesco215/ALI/releases";
const LATEST: &str = "https://api.github.com/repos/Francesco215/ALI/releases/latest";
const ARCHIVE: &str = "ALI-macos-arm64.zip";
const EXECUTABLE: &str = "Contents/MacOS/ali";
const BUNDLE_ID: &str = "com.francesco215.ali";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
}

#[derive(Clone, Copy)]
enum ReleaseAccess {
    Public,
    SignedIn,
}

fn installed_bundle() -> Option<PathBuf> {
    if !cfg!(target_arch = "aarch64") {
        return None;
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe.ancestors().nth(3)?;
    let folder = app.parent()?;
    let user_apps = std::env::var_os("HOME")
        .and_then(|home| PathBuf::from(home).join("Applications").canonicalize().ok());
    (app.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        && exe == app.join(EXECUTABLE)
        && (folder == Path::new("/Applications") || user_apps.as_deref() == Some(folder)))
        .then(|| app.to_path_buf())
}

pub fn managed() -> bool {
    installed_bundle().is_some()
}

pub fn check() -> Result<bool, String> {
    let app = installed_bundle().ok_or("Move ALI to Applications to get updates in the app.")?;
    let team = signing_team(&app).ok_or("Download the signed copy of ALI to get updates in the app.")?;
    let (release, access) = latest_release()?;
    let version = release.tag_name.strip_prefix('v').and_then(stable_version)
        .ok_or("The latest ALI release has an invalid version.")?;
    let running = bundle_version(&app).ok_or("Could not read the installed version of ALI.")?;
    if version <= running {
        return Ok(false);
    }
    let missing = "The latest ALI release has no macOS download. Try again later.";
    let checksum_name = format!("{ARCHIVE}.sha256");
    let checksum_asset = release.assets.iter().find(|asset| asset.name == checksum_name).ok_or(missing)?;
    let zip_asset = release.assets.iter().find(|asset| asset.name == ARCHIVE).ok_or(missing)?;
    let parent = app.parent().expect("installed app has a parent directory");
    let lock = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(parent.join(".ali-update.lock"))
        .map_err(|_| "Could not write to Applications. Use the download to update ALI.")?;
    lock.try_lock().map_err(|_| "Another ALI update is in progress. Try again in a moment.")?;
    // Another instance may have finished while this one looked up the release.
    let current = bundle_version(&app).ok_or("Could not read the installed version of ALI.")?;
    if version <= current {
        return Ok(running < current);
    }
    if !signature_matches(&app, &team, false) {
        return Err("ALI could not verify the installed copy. Download ALI from GitHub to update it.".into());
    }

    let stage = tempfile::Builder::new().prefix(".ali-update.").tempdir_in(parent)
        .map_err(|_| "Could not make room for the update in Applications.")?;
    let mut checksum = Vec::new();
    download_asset(access, &release.tag_name, checksum_asset, 1024, &mut checksum)
        .map_err(|_| "Could not get the ALI update checksum. Try again later.")?;
    let expected = std::str::from_utf8(&checksum).ok().and_then(parse_checksum)
        .ok_or("The ALI update checksum is invalid.")?;
    let zip = stage.path().join(ARCHIVE);
    let file = File::create(&zip).map_err(|_| "Could not save the ALI update download.")?;
    download_asset(access, &release.tag_name, zip_asset, 256 * 1024 * 1024, file)
        .map_err(|_| "Could not download the ALI update. Use Releases on GitHub in the ALI menu or try again later.")?;
    verify_checksum(&zip, expected)?;

    let unpacked = stage.path().join("unpacked");
    std::fs::create_dir(&unpacked).map_err(|_| "Could not make room to open the ALI update.")?;
    Command::new("/usr/bin/tar").arg("-xf").arg(&zip)
        .args(["--no-same-owner", "--mac-metadata", "-C"]).arg(&unpacked)
        .stdout(Stdio::null()).stderr(Stdio::null()).status().ok().filter(|status| status.success())
        .ok_or("Could not open the ALI update download.")?;
    let next = unpacked.join("ALI.app");
    if !next.symlink_metadata().is_ok_and(|info| info.is_dir())
        || !next.join(EXECUTABLE).symlink_metadata().is_ok_and(|info| info.is_file())
        || bundle_version(&next).as_ref() != Some(&version)
        || !signature_matches(&next, &team, true)
    {
        return Err("ALI could not verify the update. Download ALI from GitHub to update it.".into());
    }

    exchange(&app, &next).map_err(|_| "Could not replace ALI in Applications. Use the download to update it.")?;
    // The old bundle is now in the temporary directory and the running
    // editor keeps its executable open until it closes.
    Ok(true)
}

fn latest_release() -> Result<(Release, ReleaseAccess), String> {
    let limit = 1024 * 1024;
    let mut body = Vec::new();
    if receive(&mut curl(LATEST), limit, Duration::from_secs(15), &mut body).is_ok()
        && let Ok(release) = serde_json::from_slice(&body)
    {
        return Ok((release, ReleaseAccess::Public));
    }
    body.clear();
    receive(&mut github_api(&format!("{REPO_API}/latest")), limit, Duration::from_secs(15), &mut body)
        .ok().and_then(|_| serde_json::from_slice(&body).ok())
        .map(|release| (release, ReleaseAccess::SignedIn))
        .ok_or_else(|| "Could not check for updates. Open Releases on GitHub from the ALI menu and sign in to download an update.".into())
}

fn download_asset(access: ReleaseAccess, tag: &str, asset: &Asset, limit: u64, file: impl Write + Send) -> io::Result<()> {
    if asset.size == 0 || asset.size > limit {
        return Err(io::Error::other("Invalid release asset size"));
    }
    let mut command = match access {
        ReleaseAccess::Public => curl(&format!("{RELEASES}/download/{tag}/{}", asset.name)),
        ReleaseAccess::SignedIn => {
            let mut command = github_api(&format!("{REPO_API}/assets/{}", asset.id));
            command.args(["-H", "Accept: application/octet-stream"]);
            command
        }
    };
    let received = receive(&mut command, asset.size, Duration::from_secs(180), file)?;
    if received == asset.size { Ok(()) } else { Err(io::Error::other("Incomplete release asset")) }
}

fn curl(url: &str) -> Command {
    let mut command = Command::new("/usr/bin/curl");
    command.args(["--disable", "--fail", "--silent", "--location", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--connect-timeout", "10", "--max-time", "180", "--user-agent", "ALI"])
        .arg(url);
    command
}

fn github_api(endpoint: &str) -> Command {
    // Finder may launch ALI without Homebrew's directory in PATH.
    let gh = ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"].into_iter()
        .find(|path| Path::new(path).is_file()).unwrap_or("gh");
    let mut command = Command::new(gh);
    command.args(["api", "--hostname", "github.com", endpoint])
        .env("GH_PROMPT_DISABLED", "1").env("GH_PAGER", "cat")
        .env("GH_NO_UPDATE_NOTIFIER", "1").env_remove("GH_FORCE_TTY");
    command
}

fn receive(command: &mut Command, limit: u64, timeout: Duration, mut target: impl Write + Send) -> io::Result<u64> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let stdout = child.stdout.take().expect("download output is piped");
    std::thread::scope(|scope| {
        let reader = scope.spawn(move || io::copy(&mut stdout.take(limit + 1), &mut target));
        let started = Instant::now();
        while !reader.is_finished() && started.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(25));
        }
        if !reader.is_finished() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(io::ErrorKind::TimedOut, "Download timed out"));
        }
        let result = reader.join().unwrap_or_else(|_| Err(io::Error::other("Could not read the download")));
        if !matches!(result, Ok(count) if count <= limit) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("Could not read the download within the size limit"));
        }
        if child.wait()?.success() { result } else { Err(io::Error::other("Download failed")) }
    })
}

fn parse_checksum(text: &str) -> Option<&str> {
    let (digest, file) = text.trim_end().split_once(char::is_whitespace)?;
    (digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()) && file.trim_start() == ARCHIVE)
        .then_some(digest)
}

fn verify_checksum(zip: &Path, expected: &str) -> Result<(), String> {
    let output = Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(zip).output()
        .ok().filter(|output| output.status.success())
        .ok_or("Could not read the ALI update download.")?;
    let checksum = std::str::from_utf8(output.stdout.get(..64).unwrap_or_default()).unwrap_or_default();
    if checksum.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err("The ALI download was incomplete or changed. Try again.".into())
    }
}

fn stable_version(text: &str) -> Option<Version> {
    let version = Version::parse(text).ok()?;
    (version.pre.is_empty() && version.build.is_empty()).then_some(version)
}

fn bundle_version(app: &Path) -> Option<Version> {
    let output = Command::new("/usr/libexec/PlistBuddy").args(["-c", "Print :CFBundleShortVersionString"])
        .arg(app.join("Contents/Info.plist")).output().ok()?;
    output.status.success().then_some(())?;
    stable_version(std::str::from_utf8(&output.stdout).ok()?.trim())
}

fn signing_team(app: &Path) -> Option<String> {
    let output = Command::new("/usr/bin/codesign").args(["--display", "--verbose=4"]).arg(app).output().ok()?;
    output.status.success().then_some(())?;
    let details = std::str::from_utf8(&output.stderr).ok()?;
    let team = details.lines().find_map(|line| line.strip_prefix("TeamIdentifier="))?;
    (team.len() == 10 && team.bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()))
        .then(|| team.to_owned())
}

fn signature_matches(app: &Path, team: &str, notarized: bool) -> bool {
    // Apple-issued Developer ID Application certificate for this same team.
    // Team identity allows certificate renewal without breaking updates.
    let mut requirement = format!("=anchor apple generic and identifier \"{BUNDLE_ID}\" \
        and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
        and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
        and certificate leaf[subject.OU] = \"{team}\"");
    if notarized {
        requirement.push_str(" and notarized");
    }
    Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", "-R"])
        .arg(requirement).arg(app).stdout(Stdio::null()).stderr(Stdio::null())
        .status().is_ok_and(|status| status.success())
}

fn exchange(current: &Path, next: &Path) -> io::Result<()> {
    let current = CString::new(current.as_os_str().as_bytes())?;
    let next = CString::new(next.as_os_str().as_bytes())?;
    // SAFETY: both paths are NUL-terminated and valid for the duration of the call.
    let result = unsafe { libc::renamex_np(current.as_ptr(), next.as_ptr(), libc::RENAME_SWAP) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_metadata_requires_a_stable_version_and_the_matching_asset() {
        assert!(stable_version("1.10.0") > stable_version("1.9.4"));
        assert!(stable_version("1.10.0-rc.2").is_none());
        assert!(stable_version("1.10.0/../../test").is_none());
        let checksum = "d".repeat(64);
        assert_eq!(parse_checksum(&format!("{checksum}  {ARCHIVE}\n")), Some(checksum.as_str()));
        assert!(parse_checksum(&format!("{checksum}  another.zip\n")).is_none());
    }

    #[test]
    fn refuses_a_download_with_the_wrong_checksum() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join(ARCHIVE);
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        std::fs::write(&zip, b"abc").unwrap();
        assert!(verify_checksum(&zip, expected).is_ok());
        std::fs::write(&zip, b"ab").unwrap();
        assert!(verify_checksum(&zip, expected).is_err());
    }

    #[test]
    fn limits_download_size_and_duration() {
        let mut output = Vec::new();
        let mut command = Command::new("/usr/bin/printf");
        command.arg("1234");
        assert!(receive(&mut command, 3, Duration::from_secs(2), &mut output).is_err());
        let mut command = Command::new("/bin/sleep");
        command.arg("5");
        let result = receive(&mut command, 1024, Duration::from_millis(50), &mut output);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn exchanges_bundles_and_preserves_the_original_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("ALI.app");
        let next = dir.path().join("Update.app");
        std::fs::create_dir(&current).unwrap();
        std::fs::write(current.join("old"), b"ALI").unwrap();
        assert!(exchange(&current, &next).is_err());
        assert!(current.join("old").exists());
        std::fs::create_dir(&next).unwrap();
        std::fs::write(next.join("new"), b"ALI").unwrap();
        exchange(&current, &next).unwrap();
        assert!(current.join("new").exists());
        assert!(next.join("old").exists());
    }
}
