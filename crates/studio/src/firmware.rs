//! The studio's firmware side: building the keymap's half in the
//! background after each save, and flashing it when asked.
//!
//! Work runs on plain threads (`zmk_firmware` blocks); the UI polls
//! [`Firmware::poll`] on a timer and redraws when it reports a change.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use zmk_firmware::config::{ConfigRepo, Target};
use zmk_firmware::flash::{self, Uf2Drive};
use zmk_firmware::git::{self, Commit};
use zmk_firmware::state::{self, Flashed, State};
use zmk_firmware::toolchain::{BuildOutput, Event, Readiness, Toolchain};
use zmk_firmware::usb::{self, UsbIds};
use zmk_firmware::Error;

use crate::settings::Settings;

/// How long to wait for the bootloader drive after asking the keyboard to
/// restart, before asking for the reset button instead.
const RESTART_TIMEOUT: Duration = Duration::from_secs(6);

/// Held while the build tools download. Every download writes into the same
/// folder and the script has no lock of its own, so a second one (from the
/// setup stepped back and forth, or another keyboard) waits for the first.
static DOWNLOADING: Mutex<()> = Mutex::new(());

/// Take [`DOWNLOADING`], saying so first when that means waiting.
fn one_download_at_a_time(lock: &Mutex<()>, waiting: impl FnOnce()) -> std::sync::MutexGuard<'_, ()> {
    match lock.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => {
            waiting();
            lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BuildState {
    /// Nothing built in this session.
    None,
    Running { done: u32, total: u32 },
    /// `source` is the keymap text the build read from disk.
    Done { uf2: PathBuf, duration: Duration, source: String, commit: Option<String> },
    Failed(String),
}

/// What the flash is waiting for, before the bootloader drive shows up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The keyboard is not plugged in over USB.
    Connect,
    /// It was asked to restart into its bootloader (or its drive is
    /// showing up).
    Restarting,
    /// It needs a double-tap of its reset button.
    PressReset,
}

/// Whether the app may open the keyboard's USB serial port, which it needs
/// to restart the keyboard without the reset button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// Fine, or not relevant (no port, or a build without the module).
    Ok,
    /// The port is there but belongs to root/dialout.
    Missing,
    /// pkexec is asking for the password.
    Asking,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum FlashState {
    Idle,
    /// Waiting for the bootloader drive.
    Waiting(Wait),
    Copying,
    /// `source`: the keymap text that is now on the keyboard.
    Done { commit: Option<String>, source: String },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SetupState {
    Idle,
    Running(String),
    Failed(String),
}

/// What a worker thread reports back.
#[derive(Default)]
struct Shared {
    step: Option<String>,
    progress: Option<(u32, u32)>,
    copying: bool,
    wait: Option<Wait>,
    /// The keyboard was asked to restart and did not.
    restart_failed: bool,
    access_missing: Option<bool>,
    finished: Option<Outcome>,
}

enum Outcome {
    Setup(Result<(), Error>),
    Build(Result<BuildOutput, Error>),
    Flash(Result<Uf2Drive, Error>),
}

struct Job {
    shared: Arc<Mutex<Shared>>,
    cancel: Arc<AtomicBool>,
    /// For a build: the keymap text it reads, and the commit it is.
    source: String,
    commit: Option<String>,
}

pub struct Firmware {
    pub repo: Option<ConfigRepo>,
    /// Why firmware features are off, when they are.
    pub unavailable: Option<String>,
    pub target: Option<Target>,
    pub toolchain: Toolchain,
    pub readiness: Readiness,
    pub setup: SetupState,
    pub build: BuildState,
    pub flash: FlashState,
    /// The flash panel is open.
    pub flow: bool,
    pub auto_build: bool,
    pub auto_commit: bool,
    /// The repo is a git work tree that holds the keymap.
    pub git: bool,
    /// The firmware enables ZMK Studio (keymap changes saved there override
    /// a flashed keymap until "Restore Stock Settings").
    pub zmk_studio: bool,
    pub on_keyboard: Option<Flashed>,
    /// The keymap's latest commit (short hash), when in git.
    pub head: Option<String>,
    /// The keyboard was asked to restart into its bootloader and did not:
    /// its firmware predates the restart module (see `zmk_firmware::usb`).
    pub restart_failed: bool,
    pub access: Access,
    access_job: Option<Arc<Mutex<Option<Result<(), String>>>>>,
    access_checked: Option<Instant>,
    keymap: PathBuf,
    job: Option<Job>,
    /// A save came in during a build: build again when it ends.
    rebuild_pending: Option<(String, Option<String>)>,
    /// Flash as soon as the running build (or setup + build) succeeds.
    flash_after_build: bool,
    flash_started: Option<Instant>,
}

impl Firmware {
    pub fn new(keymap: &Path) -> Firmware {
        // Git runs inside the repo (`git -C <root>`): give it the real file,
        // not a relative path or a symlink from outside the repo.
        let keymap = &std::fs::canonicalize(keymap).unwrap_or_else(|_| keymap.to_path_buf());
        let toolchain = Toolchain::default();
        let repo = ConfigRepo::discover(keymap);
        let unavailable = match &repo {
            None => Some("This keymap isn't in a keyboard config (a folder with config/west.yml), so it can't be put on a keyboard.".to_string()),
            Some(r) if r.keymap_target().is_none() => Some("build.yaml lists no targets".to_string()),
            Some(_) => None,
        };
        let target = repo.as_ref().and_then(|r| r.keymap_target().cloned());
        let readiness = repo.as_ref().map(|r| toolchain.readiness(r)).unwrap_or(Readiness::NotInstalled);
        let git = repo.as_ref().is_some_and(|r| git::is_repo(&r.root));
        let zmk_studio = repo.as_ref().is_some_and(|r| studio_enabled(&r.config_dir));
        let on_keyboard = repo.as_ref().and_then(|r| State::load(&toolchain.home).flashed(&r.root).cloned());
        let settings = Settings::load();
        let mut fw = Firmware {
            repo,
            unavailable,
            target,
            toolchain,
            readiness,
            setup: SetupState::Idle,
            build: BuildState::None,
            flash: FlashState::Idle,
            flow: false,
            auto_build: settings.auto_build,
            auto_commit: settings.auto_commit,
            git,
            zmk_studio,
            on_keyboard,
            head: None,
            restart_failed: false,
            access: Access::Ok,
            access_job: None,
            access_checked: None,
            keymap: keymap.to_path_buf(),
            job: None,
            rebuild_pending: None,
            flash_after_build: false,
            flash_started: None,
        };
        fw.head = fw.read_head();
        fw
    }

    pub fn available(&self) -> bool {
        self.unavailable.is_none()
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// "the left half", "the right half", else "your keyboard".
    pub fn half_label(&self) -> String {
        let name = self.target_name().split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        if name.ends_with("_left") {
            "the left half".into()
        } else if name.ends_with("_right") {
            "the right half".into()
        } else if name.contains("dongle") {
            "the dongle".into()
        } else {
            "your keyboard".into()
        }
    }

    pub fn target_name(&self) -> &str {
        self.target.as_ref().map(Target::name).unwrap_or("")
    }

    /// The build matches `source` (the keymap as saved on disk).
    pub fn built(&self, source: &str) -> bool {
        matches!(&self.build, BuildState::Done { source: s, .. } if s == source)
    }

    /// Commit the saved keymap. Returns the new commit (None: nothing to
    /// commit, git off, or not a repo).
    pub fn commit(&mut self, message: &str) -> Result<Option<Commit>, Error> {
        if !self.available() || !self.git || !self.auto_commit {
            return Ok(None);
        }
        let repo = self.repo.as_ref().expect("available");
        let commit = git::commit_file(&repo.root, &self.keymap, message)?;
        if let Some(c) = &commit {
            self.head = Some(c.short.clone());
        }
        Ok(commit)
    }

    fn read_head(&self) -> Option<String> {
        let repo = self.repo.as_ref()?;
        if !self.git {
            return None;
        }
        git::log(&repo.root, Some(&self.keymap), 1).ok()?.into_iter().next().map(|c| c.short)
    }

    pub fn history(&self, limit: usize) -> Vec<Commit> {
        match &self.repo {
            Some(repo) if self.git => git::log(&repo.root, Some(&self.keymap), limit).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    pub fn file_at(&self, commit: &str) -> Result<String, Error> {
        let repo = self.repo.as_ref().ok_or_else(|| Error::new("not in a config repo"))?;
        git::show_file(&repo.root, commit, &self.keymap)
    }

    /// The keymap was saved as `source`: build it (now, or after the
    /// running build).
    pub fn saved(&mut self, source: String, commit: Option<String>) {
        // A finished (or failed) flash is about the previous keymap.
        if matches!(self.flash, FlashState::Done { .. } | FlashState::Failed(_)) {
            self.flash = FlashState::Idle;
            self.flow = false;
        }
        if self.available() && self.auto_build && self.readiness == Readiness::Ready {
            self.request_build(source, commit);
        }
    }

    fn request_build(&mut self, source: String, commit: Option<String>) {
        if self.job.is_some() {
            self.rebuild_pending = Some((source, commit));
            return;
        }
        let (Some(repo), Some(target)) = (self.repo.clone(), self.target.clone()) else { return };
        let toolchain = self.toolchain.clone();
        self.build = BuildState::Running { done: 0, total: 0 };
        self.spawn(source, commit, move |shared, _| {
            let out = toolchain.build(&repo, &target, &mut |e| {
                if let Event::Progress { done, total } = e {
                    shared.lock().unwrap().progress = Some((done, total));
                }
            });
            Outcome::Build(out)
        });
    }

    /// Flash `source` (the saved keymap): build first if needed, then wait
    /// for the bootloader drive and copy. Opens the flash panel.
    pub fn request_flash(&mut self, source: String, commit: Option<String>) {
        if !self.available() {
            return;
        }
        self.flow = true;
        if matches!(self.flash, FlashState::Waiting(_) | FlashState::Copying) {
            return;
        }
        self.flash = FlashState::Idle;
        if self.readiness != Readiness::Ready {
            self.flash_after_build = true;
            if !matches!(self.setup, SetupState::Running(_)) {
                self.start_setup();
            }
            // The build follows setup (see `finish`).
            self.rebuild_pending = Some((source, commit));
            return;
        }
        if self.built(&source) && self.job.is_none() {
            self.start_flash();
        } else {
            self.flash_after_build = true;
            let running_same = self.job.as_ref().is_some_and(|j| j.source == source);
            if !running_same {
                self.request_build(source, commit);
            }
        }
    }

    /// Set up the build environment, then build `source`.
    pub fn setup_and_build(&mut self, source: String, commit: Option<String>) {
        if self.job.is_none() {
            self.rebuild_pending = Some((source, commit));
            self.start_setup();
        }
    }

    pub fn diff(&self, commit: &str) -> Result<Vec<String>, Error> {
        let repo = self.repo.as_ref().ok_or_else(|| Error::new("not in a config repo"))?;
        git::diff_lines(&repo.root, commit, &self.keymap)
    }

    pub fn start_setup(&mut self) {
        let Some(repo) = self.repo.clone() else { return };
        if self.job.is_some() {
            return;
        }
        let toolchain = self.toolchain.clone();
        self.setup = SetupState::Running("Starting".into());
        self.spawn(String::new(), None, move |shared, _| {
            let _one = one_download_at_a_time(&DOWNLOADING, || {
                shared.lock().unwrap().step = Some("Waiting for the download already running".into());
            });
            let out = toolchain.setup(&repo, &mut |e| {
                if let Event::Step(s) = e {
                    shared.lock().unwrap().step = Some(s);
                }
            });
            Outcome::Setup(out)
        });
    }

    /// How the keymap's half shows up on USB (from its last build).
    pub fn usb_ids(&self) -> UsbIds {
        match (&self.repo, &self.target) {
            (Some(repo), Some(target)) => self.toolchain.usb_ids(repo, target),
            _ => UsbIds::default(),
        }
    }

    /// Wait for the bootloader drive and copy the build onto it. Asks the
    /// keyboard to restart into its bootloader when it can; otherwise (or
    /// when that does nothing) the sheet asks for a double-tap of reset.
    fn start_flash(&mut self) {
        let BuildState::Done { uf2, .. } = &self.build else { return };
        let (uf2, board) = (uf2.clone(), self.target.as_ref().map(|t| t.board.clone()).unwrap_or_default());
        let ids = self.usb_ids();
        self.restart_failed = false;
        self.flash = FlashState::Waiting(if usb::plugged_in(&ids) { Wait::Restarting } else { Wait::Connect });
        self.flash_started = Some(Instant::now());
        self.spawn(String::new(), None, move |shared, cancel| {
            let mut asked: Option<Instant> = None;
            let drive = loop {
                if cancel.load(Ordering::Relaxed) {
                    return Outcome::Flash(Err(Error::new("cancelled")));
                }
                flash::mount_bootloaders();
                let found = flash::find_drives().into_iter().find(|d| d.matches_board(&board) != Some(false));
                if let Some(d) = found {
                    break d;
                }
                // Only a build with the restart module has a port worth
                // asking (in a split keyboard, the right half has none).
                let port = if ids.restartable { usb::find_port(&ids) } else { None };
                if let Some(p) = port.as_ref().filter(|p| p.accessible) {
                    if asked.is_none() {
                        asked = Some(Instant::now());
                        let _ = usb::restart_to_bootloader(&p.tty);
                    }
                }
                let wait = match asked {
                    Some(t) if t.elapsed() < RESTART_TIMEOUT => Wait::Restarting,
                    _ if flash::bootloader_present() => Wait::Restarting,
                    _ if usb::plugged_in(&ids) => Wait::PressReset,
                    _ => Wait::Connect,
                };
                {
                    let mut sh = shared.lock().unwrap();
                    sh.wait = Some(wait);
                    sh.restart_failed = asked.is_some_and(|t| t.elapsed() >= RESTART_TIMEOUT);
                    if port.is_some() {
                        sh.access_missing = Some(port.as_ref().is_some_and(|p| !p.accessible));
                    }
                }
                std::thread::sleep(Duration::from_millis(300));
            };
            shared.lock().unwrap().copying = true;
            Outcome::Flash(flash::flash(&uf2, &drive).map(|()| drive))
        });
    }

    /// Ask for the password (pkexec) and install the udev rule that lets
    /// the app restart the keyboard over USB.
    pub fn allow_restarts(&mut self) {
        if self.access_job.is_some() {
            return;
        }
        let ids = self.usb_ids();
        let rule_file = self.toolchain.home.join("70-zmk-keymap-studio.rules");
        let result = Arc::new(Mutex::new(None));
        let out = result.clone();
        std::thread::spawn(move || {
            let r = (|| {
                std::fs::create_dir_all(rule_file.parent().expect("has a parent")).map_err(|e| e.to_string())?;
                std::fs::write(&rule_file, usb::access_rule(&ids)).map_err(|e| e.to_string())?;
                let output = usb::install_access_command(&rule_file)
                    .output()
                    .map_err(|e| format!("cannot run pkexec: {e}"))?;
                match output.status.code() {
                    Some(0) => Ok(()),
                    // 126: the password dialog was dismissed; 127: not authorized.
                    Some(126) | Some(127) => Err("Not allowed".to_string()),
                    _ => Err(String::from_utf8_lossy(&output.stderr).trim().to_string()),
                }
            })();
            *out.lock().unwrap() = Some(r);
        });
        self.access = Access::Asking;
        self.access_job = Some(result);
    }

    /// Whether the app can open the keyboard's port (checked at most once a
    /// second, while the sheet is open).
    fn refresh_access(&mut self) -> bool {
        if self.access_job.is_some() || self.access_checked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return false;
        }
        self.access_checked = Some(Instant::now());
        let ids = self.usb_ids();
        let access = match usb::find_port(&ids).filter(|_| ids.restartable) {
            Some(p) if !p.accessible => Access::Missing,
            Some(_) => Access::Ok,
            None => return false,
        };
        if matches!(self.access, Access::Failed(_)) && access == Access::Missing {
            return false;
        }
        let changed = access != self.access;
        self.access = access;
        changed
    }

    /// Close the flash panel; stops waiting for the board, if it was.
    pub fn cancel_flow(&mut self) {
        self.flow = false;
        self.flash_after_build = false;
        if matches!(self.flash, FlashState::Waiting(_)) {
            if let Some(job) = &self.job {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        if !matches!(self.flash, FlashState::Copying) {
            self.flash = FlashState::Idle;
        }
    }

    fn spawn(
        &mut self,
        source: String,
        commit: Option<String>,
        work: impl FnOnce(&Arc<Mutex<Shared>>, &Arc<AtomicBool>) -> Outcome + Send + 'static,
    ) {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (s, c) = (shared.clone(), cancel.clone());
        std::thread::spawn(move || {
            let outcome = work(&s, &c);
            s.lock().unwrap().finished = Some(outcome);
        });
        self.job = Some(Job { shared, cancel, source, commit });
    }

    /// Pick up what the worker reported. Returns a status line when
    /// something happened worth saying, and whether anything changed.
    pub fn poll(&mut self) -> (bool, Option<String>) {
        let mut changed = false;
        if let Some(result) = self.access_job.as_ref().and_then(|j| j.lock().unwrap().take()) {
            self.access_job = None;
            self.access = match result {
                Ok(()) => Access::Ok,
                Err(e) => Access::Failed(e),
            };
            self.access_checked = None;
            changed = true;
        }
        if self.flow && !matches!(self.flash, FlashState::Waiting(_)) {
            changed |= self.refresh_access();
        }
        let Some(job) = &self.job else { return (changed, None) };
        let mut shared = job.shared.lock().unwrap();
        if let Some(step) = shared.step.take() {
            self.setup = SetupState::Running(step);
            changed = true;
        }
        if let Some((done, total)) = shared.progress.take() {
            self.build = BuildState::Running { done, total };
            changed = true;
        }
        if let Some(wait) = shared.wait.take() {
            if matches!(self.flash, FlashState::Waiting(_)) && self.flash != FlashState::Waiting(wait) {
                self.flash = FlashState::Waiting(wait);
                changed = true;
            }
        }
        if shared.restart_failed != self.restart_failed {
            self.restart_failed = shared.restart_failed;
            changed = true;
        }
        if let Some(missing) = shared.access_missing.take() {
            let access = if missing { Access::Missing } else { Access::Ok };
            if self.access_job.is_none() && !matches!(self.access, Access::Failed(_)) && access != self.access {
                self.access = access;
                changed = true;
            }
        }
        if std::mem::take(&mut shared.copying) {
            self.flash = FlashState::Copying;
            changed = true;
        }
        let Some(outcome) = shared.finished.take() else { return (changed, None) };
        drop(shared);
        let job = self.job.take().expect("job");
        let status = self.finish(outcome, job);
        // A save that came in while something else ran.
        if self.job.is_none() && self.readiness == Readiness::Ready {
            if let Some((source, commit)) = self.rebuild_pending.take() {
                self.request_build(source, commit);
            }
        }
        (true, status)
    }

    fn finish(&mut self, outcome: Outcome, job: Job) -> Option<String> {
        match outcome {
            Outcome::Setup(result) => {
                if let Some(repo) = &self.repo {
                    self.readiness = self.toolchain.readiness(repo);
                }
                match result {
                    Ok(()) => {
                        self.setup = SetupState::Idle;
                        if let Some((source, commit)) = self.rebuild_pending.take() {
                            self.request_build(source, commit);
                        }
                        Some("Build tools are ready".into())
                    }
                    Err(e) => {
                        self.flash_after_build = false;
                        self.rebuild_pending = None;
                        let msg = setup_error_line(&e.message);
                        self.setup = SetupState::Failed(e.message);
                        Some(format!("Download failed: {msg}"))
                    }
                }
            }
            Outcome::Build(result) => {
                let status = match result {
                    Ok(out) => {
                        let secs = out.duration.as_secs_f32();
                        self.build = BuildState::Done {
                            uf2: out.uf2,
                            duration: out.duration,
                            source: job.source,
                            commit: job.commit,
                        };
                        format!("Update for {} ready (built in {secs:.1} s)", self.half_label())
                    }
                    Err(e) => {
                        self.flash_after_build = false;
                        let msg = build_error_summary(&e.message);
                        self.build = BuildState::Failed(e.message);
                        format!("The keymap has an error: {msg}")
                    }
                };
                if let Some((source, commit)) = self.rebuild_pending.take() {
                    self.request_build(source, commit);
                } else if self.flash_after_build && matches!(self.build, BuildState::Done { .. }) {
                    self.flash_after_build = false;
                    if self.flow {
                        self.start_flash();
                    }
                }
                Some(status)
            }
            Outcome::Flash(result) => match result {
                Ok(drive) => {
                    let (commit, source) = match &self.build {
                        BuildState::Done { commit, source, .. } => (commit.clone(), source.clone()),
                        _ => (None, String::new()),
                    };
                    let flashed =
                        Flashed { commit: commit.clone(), target: self.target_name().to_string(), at: state::now() };
                    if let Some(repo) = &self.repo {
                        let mut st = State::load(&self.toolchain.home);
                        st.set_flashed(&repo.root, flashed.clone());
                        let _ = st.save(&self.toolchain.home);
                    }
                    self.on_keyboard = Some(flashed);
                    self.flash = FlashState::Done { commit, source };
                    let secs = self.flash_started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
                    Some(format!("Updated {} ({}, {secs} s)", self.half_label(), drive.model))
                }
                Err(e) if e.message == "cancelled" => Some("Update cancelled".into()),
                Err(e) => {
                    let msg = e.message.clone();
                    self.flash = FlashState::Failed(e.message);
                    Some(format!("The update didn't finish: {msg}"))
                }
            },
        }
    }

    /// One line for the top bar's firmware pill, and its kind.
    pub fn pill(&self, saved_source: &str, dirty: bool) -> (PillKind, String) {
        if self.unavailable.is_some() {
            return (PillKind::Off, "Not a keyboard config".into());
        }
        match &self.setup {
            SetupState::Running(step) => return (PillKind::Busy, format!("Getting ready · {step}")),
            SetupState::Failed(_) => return (PillKind::Error, "Download failed".into()),
            SetupState::Idle => {}
        }
        match &self.flash {
            FlashState::Waiting(_) => return (PillKind::Waiting, "Updating keyboard…".into()),
            FlashState::Copying => return (PillKind::Busy, "Installing…".into()),
            _ => {}
        }
        match &self.build {
            BuildState::Running { done, total } => {
                let pct = if *total > 0 { done * 100 / total } else { 0 };
                return (PillKind::Busy, format!("Preparing update · {pct}%"));
            }
            BuildState::Failed(_) => return (PillKind::Error, "Keymap has an error".into()),
            _ => {}
        }
        if self.readiness != Readiness::Ready {
            return (PillKind::Off, "Updates not set up".into());
        }
        if dirty {
            return (PillKind::Stale, "Unsaved changes".into());
        }
        if let FlashState::Done { source, .. } = &self.flash {
            if source == saved_source {
                return (PillKind::Good, "On keyboard".into());
            }
        }
        let on_kb = self.on_keyboard.as_ref().and_then(|f| f.commit.clone());
        if on_kb.is_some() && on_kb == self.head && self.git {
            return (PillKind::Good, "On keyboard".into());
        }
        match &self.build {
            BuildState::Done { source, .. } if source == saved_source => {
                (PillKind::Ready, "Ready to update keyboard".into())
            }
            _ => (PillKind::Stale, "Not on keyboard yet".into()),
        }
    }

    /// The keys to dim while waiting for the bootloader: the other half.
    pub fn other_half(&self) -> Option<Side> {
        if !matches!(self.flash, FlashState::Waiting(_)) {
            return None;
        }
        let shield = self.target.as_ref()?.shield.as_deref()?.to_ascii_lowercase();
        if shield.ends_with("_left") {
            Some(Side::Right)
        } else if shield.ends_with("_right") {
            Some(Side::Left)
        } else {
            None
        }
    }

    /// For `--debug-state`.
    pub fn debug(&self) -> serde_json::Value {
        let build = match &self.build {
            BuildState::None => "none".to_string(),
            BuildState::Running { .. } => "running".into(),
            BuildState::Done { .. } => "done".into(),
            BuildState::Failed(_) => "failed".into(),
        };
        let flash = match &self.flash {
            FlashState::Idle => "idle",
            FlashState::Waiting(Wait::Connect) => "connect",
            FlashState::Waiting(Wait::Restarting) => "restarting",
            FlashState::Waiting(Wait::PressReset) => "press-reset",
            FlashState::Copying => "copying",
            FlashState::Done { .. } => "done",
            FlashState::Failed(_) => "failed",
        };
        let setup = match &self.setup {
            SetupState::Idle => "idle",
            SetupState::Running(_) => "running",
            SetupState::Failed(_) => "failed",
        };
        serde_json::json!({
            "available": self.available(),
            "target": self.target.as_ref().map(|t| t.name().to_string()),
            "ready": self.readiness == Readiness::Ready,
            "setup": setup,
            "build": build,
            "flash": flash,
            "panel": self.flow,
            "on_keyboard": self.on_keyboard.as_ref().and_then(|f| f.commit.clone()),
            "access": match &self.access {
                Access::Ok => "ok",
                Access::Missing => "missing",
                Access::Asking => "asking",
                Access::Failed(_) => "failed",
            },
            "restart_failed": self.restart_failed,
        })
    }
}

impl Drop for Firmware {
    /// A keymap closed while waiting for its keyboard: stop waiting, so
    /// the old build is never copied to a drive that shows up later.
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillKind {
    Off,
    Stale,
    Busy,
    Waiting,
    Ready,
    Good,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// `CONFIG_ZMK_STUDIO=y` in any of the config's `.conf` files.
fn studio_enabled(config_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(config_dir) else { return false };
    entries.flatten().any(|e| {
        e.path().extension().is_some_and(|x| x == "conf")
            && std::fs::read_to_string(e.path())
                .is_ok_and(|t| t.lines().any(|l| l.trim() == "CONFIG_ZMK_STUDIO=y"))
    })
}

/// The cause of a failed setup, for one line of the UI: the script's
/// "error: …" line (without the prefix), else the last line of output.
pub fn setup_error_line(s: &str) -> String {
    if let Some(line) = s.lines().find_map(|l| l.trim().strip_prefix("error: ")) {
        let mut c = line.chars();
        return c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    }
    s.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string()
}

/// The most telling line of a failed build's output: the first
/// "…error: …" (the root cause, such as a devicetree error naming the
/// keymap line), else the last "Error"/"FAILED" line, else the last line.
pub fn last_error_line(s: &str) -> String {
    s.lines()
        .find(|l| l.contains("error:") && !l.starts_with("error: building"))
        .or_else(|| s.lines().rev().find(|l| l.contains("Error") || l.contains("FAILED")))
        .or_else(|| s.lines().last())
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// A failed build's cause in plain words: "Line 23 of corne.keymap: expected
/// number or parenthesized expression" for a devicetree error in the keymap,
/// else [`last_error_line`].
pub fn build_error_summary(output: &str) -> String {
    let line = last_error_line(output);
    let friendly = (|| {
        let at = line.find(".keymap:")?;
        let file_start = line[..at].rfind(['/', ' ']).map(|i| i + 1).unwrap_or(0);
        let file = &line[file_start..at + ".keymap".len()];
        let rest = &line[at + ".keymap:".len()..];
        let number: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let message = rest.rsplit("): ").next()?.trim_start_matches("parse error: ");
        (!number.is_empty()).then(|| format!("Line {number} of {file}: {message}"))
    })();
    friendly.unwrap_or(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_download_waits_for_the_first() {
        let lock = std::sync::Arc::new(Mutex::new(()));
        let first = one_download_at_a_time(&lock, || panic!("nothing to wait for"));
        let (said, heard) = std::sync::mpsc::channel();
        let second = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                drop(one_download_at_a_time(&lock, || said.send(()).unwrap()));
            })
        };
        // It says it is waiting, and only finishes once the first lets go.
        heard.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!second.is_finished());
        drop(first);
        second.join().unwrap();
    }

    #[test]
    fn plain_build_errors() {
        let out = "devicetree error: /home/u/zmk-config/config/corne.keymap:23 (column 8): parse error: expected number or parenthesized expression\nCMake Error";
        assert_eq!(
            build_error_summary(out),
            "Line 23 of corne.keymap: expected number or parenthesized expression"
        );
        assert_eq!(build_error_summary("a\nFAILED: x"), "FAILED: x");
    }

    #[test]
    fn telling_error_line() {
        let out = "-- Found devicetree\ndevicetree error: corne.keymap:23 (column 8): parse error\nCMake Error at dts.cmake:279 (message):\n-- Configuring incomplete, errors occurred!";
        assert_eq!(last_error_line(out), "devicetree error: corne.keymap:23 (column 8): parse error");
        assert_eq!(last_error_line("a\nFAILED: x\nb"), "FAILED: x");
        assert_eq!(last_error_line("a\nb"), "b");
    }

    #[test]
    fn setup_error() {
        assert_eq!(
            setup_error_line("setup failed:\n==> Python environment\nerror: the uv Python installer is needed: see https://docs.astral.sh/uv/"),
            "The uv Python installer is needed: see https://docs.astral.sh/uv/"
        );
        assert_eq!(setup_error_line("setup failed:\ncurl: (6) Could not resolve host\n"), "curl: (6) Could not resolve host");
    }
}

/// "3 min ago", "2 h ago", "yesterday"…
pub fn ago(unix: i64) -> String {
    let secs = (state::now() - unix).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", secs / 86_400),
    }
}
