//! The local build environment (west, Zephyr SDK, ZMK workspace) and builds.

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::config::{ConfigRepo, Target};
use crate::Error;

/// The setup script, built into the binary.
const SETUP_SCRIPT: &str = include_str!("../../../scripts/zmk-setup.sh");

/// The Zephyr module every local build gets (see `module/`): it lets the
/// app restart the keyboard into its bootloader over USB.
const MODULE_FILES: &[(&str, &str)] = &[
    ("zephyr/module.yml", include_str!("../module/zephyr/module.yml")),
    ("CMakeLists.txt", include_str!("../module/CMakeLists.txt")),
    ("Kconfig", include_str!("../module/Kconfig")),
    ("src/usb_restart.c", include_str!("../module/src/usb_restart.c")),
];

/// Something a long-running step reports while it runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A step of setup started ("Fetching ZMK and Zephyr").
    Step(String),
    /// Build progress: ninja's `[done/total]`.
    Progress { done: u32, total: u32 },
    /// Any other line of output.
    Line(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// Nothing installed yet.
    NotInstalled,
    /// Installed, but the config's west.yml changed since (setup must run again).
    Outdated,
}

#[derive(Clone, Debug)]
pub struct Toolchain {
    pub home: PathBuf,
}

#[derive(Clone, Debug)]
pub struct BuildOutput {
    pub uf2: PathBuf,
    pub duration: Duration,
}

impl Default for Toolchain {
    fn default() -> Self {
        Toolchain::new(default_home())
    }
}

/// `$ZMK_STUDIO_HOME`, else `$XDG_CACHE_HOME/zmk-keymap-studio`, else `~/.cache/zmk-keymap-studio`.
pub fn default_home() -> PathBuf {
    if let Some(home) = std::env::var_os("ZMK_STUDIO_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home);
    }
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"));
    cache.join("zmk-keymap-studio")
}

impl Toolchain {
    pub fn new(home: PathBuf) -> Toolchain {
        Toolchain { home }
    }

    fn venv_bin(&self) -> PathBuf {
        self.home.join("venv/bin")
    }

    pub fn workspace(&self) -> PathBuf {
        self.home.join("workspace")
    }

    /// The SDK setup picked (it writes its path to `sdk/selected`).
    fn sdk_dir(&self) -> Option<PathBuf> {
        let dir = std::fs::read_to_string(self.home.join("sdk/selected")).ok()?;
        Some(PathBuf::from(dir.trim()))
    }

    pub fn readiness(&self, repo: &ConfigRepo) -> Readiness {
        let installed = self.venv_bin().join("west").is_file()
            && self.workspace().join("zmk/app/CMakeLists.txt").is_file()
            && self
                .sdk_dir()
                .is_some_and(|sdk| sdk.join("arm-zephyr-eabi/bin/arm-zephyr-eabi-gcc").is_file());
        if !installed {
            return Readiness::NotInstalled;
        }
        let ours = std::fs::read(self.workspace().join("config/west.yml")).ok();
        let theirs = std::fs::read(repo.config_dir.join("west.yml")).ok();
        if ours != theirs { Readiness::Outdated } else { Readiness::Ready }
    }

    /// Install (or update) everything for `repo`. Blocks; reports each step.
    pub fn setup(&self, repo: &ConfigRepo, on_event: &mut dyn FnMut(Event)) -> Result<(), Error> {
        let mut cmd = Command::new("bash");
        cmd.arg("-c").arg(SETUP_SCRIPT).arg("zmk-setup.sh").arg(&repo.root);
        cmd.env("ZMK_STUDIO_HOME", &self.home);
        #[cfg(target_os = "macos")]
        cmd.env("PATH", path_for_west(None)?);
        run(cmd, on_event).map_err(|tail| Error::new(format!("setup failed:\n{tail}")))
    }

    /// Where `target`'s build lives. One folder per repo and target, so
    /// rebuilds are incremental.
    pub fn build_dir(&self, repo: &ConfigRepo, target: &Target) -> PathBuf {
        let repo_name = repo.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let hash = fnv1a(repo.root.to_string_lossy().as_bytes());
        self.home.join("builds").join(format!("{repo_name}-{hash:08x}")).join(&target.artifact_name)
    }

    /// Write the built-in Zephyr module under the home folder (only the
    /// files that changed, so builds stay incremental). Returns its path.
    pub fn install_module(&self) -> Result<PathBuf, Error> {
        let dir = self.home.join("module/zmk-keymap-studio");
        for (name, text) in MODULE_FILES {
            let path = dir.join(name);
            if std::fs::read_to_string(&path).is_ok_and(|t| t == *text) {
                continue;
            }
            let write = || -> std::io::Result<()> {
                std::fs::create_dir_all(path.parent().expect("has a parent"))?;
                std::fs::write(&path, text)
            };
            write().map_err(|e| Error::new(format!("cannot write {}: {e}", path.display())))?;
        }
        Ok(dir)
    }

    /// The command that builds `target`, mirroring ZMK's GitHub workflow
    /// (build-user-config.yml) but reading the config in place.
    pub fn build_command(&self, repo: &ConfigRepo, target: &Target) -> Result<Command, Error> {
        let sdk = self.sdk_dir().ok_or_else(|| Error::new("the ZMK workspace is not set up"))?;
        let mut cmd = Command::new(self.venv_bin().join("west"));
        cmd.current_dir(self.workspace());
        cmd.env("PATH", path_for_west(Some(self.venv_bin()))?);
        cmd.env("ZEPHYR_SDK_INSTALL_DIR", sdk);
        cmd.env("ZEPHYR_TOOLCHAIN_VARIANT", "zephyr");
        cmd.env("ZEPHYR_BASE", self.workspace().join("zephyr"));
        cmd.args(["build", "-s", "zmk/app", "-d"]).arg(self.build_dir(repo, target));
        cmd.args(["-b", &target.board]);
        if let Some(snippet) = &target.snippet {
            cmd.args(["-S", snippet]);
        }
        cmd.arg("--");
        // Point CMake at Zephyr directly, instead of the per-user package
        // registry that `west zephyr-export` would write to (~/.cmake).
        cmd.arg(format!(
            "-DZephyr_DIR={}",
            self.workspace().join("zephyr/share/zephyr-package/cmake").display()
        ));
        cmd.arg(format!("-DZMK_CONFIG={}", repo.config_dir.display()));
        if let Some(shield) = &target.shield {
            cmd.arg(format!("-DSHIELD={shield}"));
        }
        // Extra modules: the repo (when it is one), any the target names,
        // and ours. One list, since a later -D would replace an earlier one.
        let mut modules = Vec::new();
        if repo.is_module() {
            modules.push(repo.root.display().to_string());
        }
        for arg in &target.cmake_args {
            match arg.strip_prefix("-DZMK_EXTRA_MODULES=") {
                Some(list) => modules.extend(list.split(';').filter(|m| !m.is_empty()).map(str::to_string)),
                None => {
                    cmd.arg(arg);
                }
            }
        }
        modules.push(self.install_module()?.display().to_string());
        cmd.arg(format!("-DZMK_EXTRA_MODULES={}", modules.join(";")));
        Ok(cmd)
    }

    /// How `target` shows up on USB, from its last build (ZMK's defaults
    /// before the first build).
    pub fn usb_ids(&self, repo: &ConfigRepo, target: &Target) -> crate::usb::UsbIds {
        std::fs::read_to_string(self.build_dir(repo, target).join("zephyr/.config"))
            .map(|t| crate::usb::UsbIds::from_config(&t))
            .unwrap_or_default()
    }

    /// Build `target`. Blocks; reports ninja's progress.
    pub fn build(
        &self,
        repo: &ConfigRepo,
        target: &Target,
        on_event: &mut dyn FnMut(Event),
    ) -> Result<BuildOutput, Error> {
        let start = Instant::now();
        let cmd = self.build_command(repo, target)?;
        run(cmd, on_event).map_err(|tail| Error::new(format!("building {} failed:\n{tail}", target.name())))?;
        let uf2 = self.build_dir(repo, target).join("zephyr/zmk.uf2");
        if !uf2.is_file() {
            return Err(Error::new(format!("the build finished but {} is missing", uf2.display())));
        }
        Ok(BuildOutput { uf2, duration: start.elapsed() })
    }
}

fn path_for_west(venv: Option<PathBuf>) -> Result<std::ffi::OsString, Error> {
    let mut paths: Vec<_> = venv.into_iter().collect();
    #[cfg(target_os = "macos")]
    if let Some(dir) = Path::new(crate::git::command().get_program()).parent().filter(|dir| dir.is_absolute()) {
        paths.push(dir.to_path_buf());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    paths.extend(std::env::split_paths(&path));
    #[cfg(target_os = "macos")]
    paths.extend([PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
    std::env::join_paths(paths).map_err(|e| Error::new(e.to_string()))
}

/// Run `cmd` with stdout and stderr merged, reporting each line. On failure,
/// returns the last lines of output.
fn run(mut cmd: Command, on_event: &mut dyn FnMut(Event)) -> Result<(), String> {
    let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
    let writer2 = writer.try_clone().map_err(|e| e.to_string())?;
    cmd.stdin(Stdio::null()).stdout(writer).stderr(writer2);
    let mut child = cmd.spawn().map_err(|e| format!("cannot run {:?}: {e}", cmd.get_program()))?;
    // The Command still holds the pipe's write ends: drop it so the read
    // below ends when the child exits.
    drop(cmd);
    let mut tail: Vec<String> = Vec::new();
    for line in BufReader::new(reader).lines() {
        let Ok(line) = line else { break };
        tail.push(line.clone());
        if tail.len() > 40 {
            tail.remove(0);
        }
        on_event(parse_line(line));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(tail.join("\n")) }
}

fn parse_line(line: String) -> Event {
    if let Some(step) = line.strip_prefix("==> ") {
        return Event::Step(step.to_string());
    }
    // ninja: "[12/345] Building C object ..."
    if let Some(rest) = line.strip_prefix('[') {
        if let Some((counts, _)) = rest.split_once(']') {
            if let Some((done, total)) = counts.split_once('/') {
                if let (Ok(done), Ok(total)) = (done.trim().parse(), total.trim().parse()) {
                    return Event::Progress { done, total };
                }
            }
        }
    }
    Event::Line(line)
}

fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c9dc5u32, |h, b| (h ^ *b as u32).wrapping_mul(0x01000193))
}

/// Whether `path` lies inside `dir` (both resolved).
pub fn is_inside(path: &Path, dir: &Path) -> bool {
    match (std::fs::canonicalize(path), std::fs::canonicalize(dir)) {
        (Ok(p), Ok(d)) => p.starts_with(d),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        assert_eq!(parse_line("==> West workspace".into()), Event::Step("West workspace".into()));
        assert_eq!(parse_line("[12/345] Building C".into()), Event::Progress { done: 12, total: 345 });
        assert_eq!(parse_line("[warn] x".into()), Event::Line("[warn] x".into()));
    }

    #[test]
    fn run_merges_output_and_reports_failure() {
        let mut lines = Vec::new();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo out; echo err >&2; exit 3"]);
        let err = run(cmd, &mut |e| lines.push(e)).unwrap_err();
        assert_eq!(lines.len(), 2);
        assert!(err.contains("out") && err.contains("err"));
    }
}
