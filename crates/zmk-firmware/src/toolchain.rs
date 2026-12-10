//! The local build environment (west, Zephyr SDK, ZMK workspace) and builds.

use std::fs::{File, OpenOptions};
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::config::{ConfigRepo, Target};
use crate::Error;

/// The setup script, built into the binary.
const SETUP_SCRIPT: &str = include_str!("../../../scripts/zmk-setup.sh");

/// The Zephyr module for USB restart and Studio layer reporting.
const MODULE_FILES: &[(&str, &str)] = &[
    ("zephyr/module.yml", include_str!("../module/zephyr/module.yml")),
    ("CMakeLists.txt", include_str!("../module/CMakeLists.txt")),
    ("Kconfig", include_str!("../module/Kconfig")),
    ("src/usb_restart.c", include_str!("../module/src/usb_restart.c")),
    ("src/active_layer.c", include_str!("../module/src/active_layer.c")),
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
        let sdk = PathBuf::from(dir.strip_suffix('\n').unwrap_or(&dir));
        let bin = if sdk.join("cmake/zephyr/gnu/generic.cmake").is_file() {
            sdk.join("gnu/arm-zephyr-eabi/bin")
        } else {
            sdk.join("arm-zephyr-eabi/bin")
        };
        (sdk.is_absolute()
            && sdk.join("cmake/Zephyr-sdkConfig.cmake").is_file()
            && is_executable(&bin.join("arm-zephyr-eabi-gcc"))
            && is_executable(&bin.join("arm-zephyr-eabi-objcopy")))
        .then_some(sdk)
    }

    pub fn readiness(&self, repo: &ConfigRepo) -> Readiness {
        let installed = is_executable(&self.venv_bin().join("west"))
            && self.workspace().join("zmk/app/CMakeLists.txt").is_file()
            && self.sdk_dir().is_some();
        if !installed {
            return Readiness::NotInstalled;
        }
        let ours = std::fs::read(self.workspace().join("config/west.yml")).ok();
        let theirs = std::fs::read(repo.config_dir.join("west.yml")).ok();
        if ours.is_some() && ours == theirs { Readiness::Ready } else { Readiness::Outdated }
    }

    // A setup can change the manifest and checkout in the shared workspace.
    // Keep that operation exclusive with builds, even across app and CLI processes.
    fn lock_workspace(&self, on_wait: impl FnOnce()) -> Result<File, Error> {
        let lock = (|| {
            std::fs::create_dir_all(&self.home)?;
            let lock = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.home.join("workspace.lock"))?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => {
                    on_wait();
                    lock.lock()?;
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
            Ok::<_, std::io::Error>(lock)
        })();
        lock.map_err(|e| Error::new(format!("cannot lock the local build workspace: {e}")))
    }

    /// Install (or update) everything for `repo`. Blocks; reports each step.
    pub fn setup(&self, repo: &ConfigRepo, on_event: &mut dyn FnMut(Event)) -> Result<(), Error> {
        let _lock = self.lock_workspace(|| on_event(Event::Step("Waiting for another build or setup".into())))?;
        let mut cmd = Command::new("bash");
        cmd.arg("-c").arg(SETUP_SCRIPT).arg("zmk-setup.sh").arg(&repo.root);
        cmd.env("ZMK_STUDIO_HOME", &self.home);
        #[cfg(target_os = "macos")]
        cmd.env("PATH", path_for_west(None)?);
        run(cmd, on_event).map_err(|tail| Error::new(format!("setup failed:\n{tail}")))?;
        if self.readiness(repo) != Readiness::Ready {
            return Err(Error::new("Build setup changed before it finished. Try again."));
        }
        Ok(())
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
        if self.readiness(repo) != Readiness::Ready {
            return Err(Error::new("The local build tools need to be set up for this keyboard. Try Update Keyboard again."));
        }
        let sdk = self.sdk_dir().ok_or_else(|| Error::new("The selected build tools are missing."))?;
        let build_dir = self.build_dir(repo, target);
        let sdk_marker = build_dir.join(".ali-sdk");
        let mut cmd = Command::new(self.venv_bin().join("west"));
        cmd.current_dir(self.workspace());
        cmd.env("PATH", path_for_west(Some(self.venv_bin()))?);
        cmd.env("ZEPHYR_SDK_INSTALL_DIR", &sdk);
        cmd.env("ZEPHYR_TOOLCHAIN_VARIANT", "zephyr");
        cmd.env("ZEPHYR_BASE", self.workspace().join("zephyr"));
        cmd.args(["build", "-s", "zmk/app", "-d"]).arg(&build_dir);
        // CMake caches absolute paths to the compiler, linker and runtime.
        if build_dir.join("CMakeCache.txt").exists()
            && std::fs::read(&sdk_marker).ok().as_deref() != Some(sdk.as_os_str().as_encoded_bytes())
        {
            cmd.args(["--pristine", "always"]);
        }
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
        cmd.arg(format!("-DZephyr-sdk_DIR={}", sdk.join("cmake").display()));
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
        // The extra module shadows only the message schema for this build.
        // Keep the upstream workspace and the keyboard's config untouched.
        if let Some(messages) = self.studio_messages(repo, target)? {
            modules.push(messages.display().to_string());
            cmd.arg("-DALI_STUDIO_ACTIVE_LAYER=ON");
        } else {
            cmd.arg("-DALI_STUDIO_ACTIVE_LAYER=OFF");
        }
        cmd.arg(format!("-DZMK_EXTRA_MODULES={}", modules.join(";")));
        Ok(cmd)
    }

    fn studio_messages(&self, repo: &ConfigRepo, target: &Target) -> Result<Option<PathBuf>, Error> {
        let workspace = self.workspace();
        let original = workspace.join("modules/msgs/zmk-studio-messages");
        let schema = original.join("proto/zmk/keymap.proto");
        let Ok(source) = std::fs::read_to_string(&schema) else { return Ok(None) };
        let header = workspace.join("zmk/app/include/zmk/keymap.h");
        if !std::fs::read_to_string(header).is_ok_and(|text| text.contains("zmk_keymap_layer_index_to_id(")) {
            return Ok(None);
        }
        let markers = [
            ("oneof request_type {", "bool ali_get_active_layer = 100;\n        bool ali_get_layer_chords = 101;"),
            ("oneof response_type {", "uint32 ali_get_active_layer = 100;\n        AliLayerChords ali_get_layer_chords = 101;"),
            ("oneof notification_type {", "uint32 ali_active_layer = 100;"),
        ];
        if source.contains("= 100;") || source.contains("= 101;")
            || markers.iter().any(|(marker, _)| !source.contains(marker)) {
            return Ok(None);
        }
        let mut patched = markers.iter().fold(source, |source, (marker, field)| {
            source.replacen(marker, &format!("{marker}\n        {field}"), 1)
        });
        patched.push_str("\nmessage AliLayerChord { uint32 layer = 1; repeated uint32 positions = 2; }\nmessage AliLayerChords { repeated AliLayerChord chords = 1; }\n");
        let dir = self.build_dir(repo, target).with_file_name(format!("{}.studio-messages", target.artifact_name));
        let stage = || -> std::io::Result<()> {
            let protocol = dir.join("proto/zmk");
            std::fs::create_dir_all(&protocol)?;
            std::fs::create_dir_all(dir.join("zephyr"))?;
            for entry in std::fs::read_dir(original.join("proto/zmk"))? {
                let entry = entry?;
                if entry.file_type()?.is_file() {
                    let path = entry.path();
                    let content = if path == schema { patched.as_bytes().to_vec() } else { std::fs::read(path)? };
                    let output = protocol.join(entry.file_name());
                    if !std::fs::read(&output).is_ok_and(|old| old == content) {
                        std::fs::write(output, content)?;
                    }
                }
            }
            let module = dir.join("zephyr/module.yml");
            let declaration = b"name: zmk-studio-messages\n";
            if !std::fs::read(&module).is_ok_and(|old| old == declaration) {
                std::fs::write(module, declaration)?;
            }
            Ok(())
        };
        stage().map_err(|error| Error::new(format!("Couldn't prepare Studio layer reporting: {error}")))?;
        Ok(Some(dir))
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
        let _lock = self.lock_workspace(|| on_event(Event::Step("Waiting for another build or setup".into())))?;
        let cmd = self.build_command(repo, target)?;
        run(cmd, on_event).map_err(|tail| Error::new(format!("building {} failed:\n{tail}", target.name())))?;
        let build_dir = self.build_dir(repo, target);
        let uf2 = build_dir.join("zephyr/zmk.uf2");
        if !uf2.is_file() {
            return Err(Error::new(format!("the build finished but {} is missing", uf2.display())));
        }
        if let Some(sdk) = self.sdk_dir() {
            let _ = std::fs::write(build_dir.join(".ali-sdk"), sdk.as_os_str().as_encoded_bytes());
        }
        Ok(BuildOutput { uf2, duration: start.elapsed() })
    }
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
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

    #[test]
    fn setup_reuses_a_working_sdk_and_recovers_from_a_failed_update() {
        // The script's SDK probe and fallback are exercised without the network.
        // Use the real platform's Bash and tar plus small stand-ins for downloaded tools.
        let output = Command::new("bash")
            .args(["-c", r#"
set -euo pipefail
root=$(mktemp -d)
root=$(CDPATH= cd -- "$root" && pwd -P)
trap 'rm -rf -- "$root"' EXIT
export HOME="$root/user"
export ZMK_STUDIO_HOME="$root/cache"
export PATH="$root/bin:/usr/bin:/bin"
export ZMK_STUDIO_SDK_VERSION=987.65.43
export ZEPHYR_SDK_INSTALL_DIR="$root/existing SDK"
export TEST_ROOT="$root"

repo=$root/repo
workspace=$ZMK_STUDIO_HOME/workspace
venv=$ZMK_STUDIO_HOME/venv/bin
selected=$ZMK_STUDIO_HOME/sdk/selected
name=zephyr-sdk-$ZMK_STUDIO_SDK_VERSION
managed=$ZMK_STUDIO_HOME/sdk/$name
mkdir -p "$HOME" "$repo/config" "$workspace/zephyr/scripts" "$workspace/zmk/app" "$venv" "$root/bin"
printf 'original manifest\n' > "$repo/config/west.yml"
touch "$workspace/zephyr/scripts/requirements-base.txt" "$workspace/zmk/app/CMakeLists.txt"

executable() {
    printf '#!/bin/sh\n%s\n' "$2" > "$1"
    chmod +x "$1"
}
executable "$venv/python" 'exit 0'
executable "$venv/west" 'test ! -f "$TEST_ROOT/fail-west"'
executable "$root/bin/uv" 'exit 0'
executable "$root/bin/curl" '
while [ "$1" != -o ]; do shift; done
printf "%s\n" "$3" >> "$TEST_ROOT/downloads"
cp "$TEST_ROOT/sdk.tar" "$2"'

sdk() {
    local dir=$1
    local bin=$dir/arm-zephyr-eabi/bin
    mkdir -p "$bin" "$dir/cmake"
    printf '%s\n' "$ZMK_STUDIO_SDK_VERSION" > "$dir/sdk_version"
    touch "$dir/cmake/Zephyr-sdkConfig.cmake"
    executable "$dir/setup.sh" 'exit 0'
    executable "$bin/arm-zephyr-eabi-gcc" 'while [ "$1" != -o ]; do shift; done
printf "ELF" > "$2"'
    executable "$bin/arm-zephyr-eabi-objcopy" 'cp "$3" "$4"'
}

setup() { bash -c "$1" zmk-setup.sh "$repo"; }
sdk "$ZEPHYR_SDK_INSTALL_DIR"
setup "$1"
test "$(cat "$selected")" = "$ZEPHYR_SDK_INSTALL_DIR"
test ! -e "$root/downloads"
source "$ZMK_STUDIO_HOME/env.sh"
test "$ZEPHYR_SDK_INSTALL_DIR" = "$root/existing SDK"

# A failed workspace update must withdraw the old readiness marker, even
# though copying the new manifest succeeded before west failed.
printf 'changed manifest\n' > "$repo/config/west.yml"
touch "$root/fail-west"
if setup "$1"; then exit 1; fi
test ! -e "$selected"
cmp "$repo/config/west.yml" "$workspace/config/west.yml"
rm "$root/fail-west"

# A compiler can exist and still fail at link time. Discard that candidate,
# install the managed SDK, then reuse it on a second setup.
executable "$ZEPHYR_SDK_INSTALL_DIR/arm-zephyr-eabi/bin/arm-zephyr-eabi-gcc" 'exit 1'
sdk "$root/$name"
mkdir -p "$root/$name/gnu" "$root/$name/cmake/zephyr/gnu"
mv "$root/$name/arm-zephyr-eabi" "$root/$name/gnu/"
touch "$root/$name/cmake/zephyr/gnu/generic.cmake"
tar -cf "$root/sdk.tar" -C "$root" "$name"
setup "$1"
test "$(cat "$selected")" = "$managed"
setup "$1"
test "$(wc -l < "$root/downloads")" -eq 1
            "#, "test-setup", SETUP_SCRIPT])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
