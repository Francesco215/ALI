//! The window's root: the welcome screens or a keymap, and switching
//! between them (Ctrl+O, `:setup`). Each keymap gets a fresh `Studio`, so
//! nothing (undo, jobs, history) carries over from the one before.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::*;
use zmk_core::keymap::Keymap;
use zmk_core::layout::PhysicalLayout;

use crate::agent::{self, AgentEvent, AgentPane};
use crate::debug_state::DebugStateWriter;
use crate::layouts::{self, Cache, Request};
use crate::settings::Settings;
use crate::firmware::Firmware;
use crate::studio::{Studio, StudioEvent, StudioOptions};
use crate::welcome::{self, Welcome, WelcomeEvent};

/// What every keymap opened in this window shares.
#[derive(Clone, Default)]
pub struct Launch {
    /// `--layout`: draw every keyboard with this file instead of its own layout.
    pub layout: Option<PathBuf>,
    pub layout_name: Option<String>,
    pub debug_state: Option<PathBuf>,
}

/// A keymap read from disk, with the layout to draw it with.
pub struct Loaded {
    pub fallback_grid: bool,
    pub keymap: Keymap,
    pub layout: PhysicalLayout,
    /// The first status line.
    pub status: String,
    /// The layout is a stand-in and a real one can be downloaded.
    pub upgrade: Option<Upgrade>,
}

/// What to download to draw a keyboard properly (see `layouts::fetch`).
#[derive(Clone)]
pub struct Upgrade {
    pub request: Request,
    pub wanted: Vec<String>,
}

/// Read and parse `path`, and pick its layout without using the network.
pub fn load(path: &Path, launch: &Launch) -> Result<Loaded, String> {
    load_with_selection(path, launch, None)
}

fn load_with_selection(path: &Path, launch: &Launch, selection: Option<PhysicalLayout>) -> Result<Loaded, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let keymap = Keymap::parse(&source).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    let request = Request::new(path, &keymap);
    let explicit = match selection {
        Some(layout) if layout.keys.len() == request.key_count => Some(layout),
        _ => load_explicit(launch)?.or_else(|| chosen_layout(path, &keymap)),
    };
    let resolved = layouts::resolve(&request, explicit, &Cache::standard());
    let layout = &resolved.layout;
    let mut status = format!("Loaded {} layers, {} keys ({})", keymap.layers().len(), layout.keys.len(), layout.name);
    if let Some(layer) = keymap.layers().iter().find(|l| l.bindings.len() != layout.keys.len()) {
        status = format!(
            "Warning: layer {} has {} bindings but the layout has {} keys",
            layer.title(),
            layer.bindings.len(),
            layout.keys.len(),
        );
    } else if !resolved.is_real() {
        status = format!(
            "Loaded {} layers, {} keys. Shown as a plain grid: this keyboard's own layout isn't known.",
            keymap.layers().len(),
            layout.keys.len()
        );
    }
    if let Some(note) = &resolved.note {
        status = format!("{status} ({note})");
    }
    let upgrade = (!resolved.download.is_empty()).then(|| Upgrade { request, wanted: resolved.download.clone() });
    Ok(Loaded { fallback_grid: !resolved.is_real(), keymap, layout: resolved.layout, status, upgrade })
}

/// The layout file the user picked for this keymap, if it still fits it.
pub(crate) fn chosen_layout(path: &Path, keymap: &Keymap) -> Option<PhysicalLayout> {
    let path = std::fs::canonicalize(path).ok()?;
    let keys = keymap.layers().first()?.bindings.len();
    match Settings::load().layouts.remove(&path)? {
        crate::settings::LayoutChoice::File(file) => layout_from(&file, keys),
        crate::settings::LayoutChoice::Bundled { board, variant } => {
            zmk_core::catalog::Catalog::bundled().shape(&board, &variant)
                .filter(|layout| layout.keys.len() == keys).cloned()
        }
    }
}

/// The layout in `file` with `keys` keys.
pub fn layout_from(file: &Path, keys: usize) -> Option<PhysicalLayout> {
    let json = std::fs::read_to_string(file).ok()?;
    zmk_core::layout::LayoutSet::from_json(&json).ok()?.with_key_count(keys).cloned()
}

/// The layout named on the command line, if any.
pub fn load_explicit(launch: &Launch) -> Result<Option<PhysicalLayout>, String> {
    let Some(path) = &launch.layout else { return Ok(None) };
    let json = std::fs::read_to_string(path).map_err(|e| format!("cannot read layout {}: {e}", path.display()))?;
    PhysicalLayout::from_json(&json, launch.layout_name.as_deref())
        .map(Some)
        .map_err(|e| format!("cannot load layout {}: {e}", path.display()))
}

/// What to show first.
pub enum Start {
    /// Already loaded (main checked an explicit path before opening the window).
    Keymap { path: PathBuf, loaded: Loaded },
    /// `first_run`: nothing was ever opened here, so set up step by step.
    Welcome { message: Option<String>, first_run: bool },
}

enum Screen {
    Welcome(Entity<Welcome>),
    Studio(Entity<Studio>),
}

/// How a keymap is opened.
#[derive(Default)]
struct Opening {
    /// Start the one-time build tools download.
    start_setup: bool,
    /// Show the first steps.
    tour: bool,
    /// What the setup already started.
    firmware: Option<Firmware>,
}

pub struct Shell {
    launch: Launch,
    checking_update: bool,
    report_update: bool,
    update_ready: bool,
    debug_state: Option<Rc<DebugStateWriter>>,
    screen: Option<Screen>,
    /// The keymap that was open when Ctrl+O showed the chooser; back to
    /// it on Cancel.
    previous: Option<Entity<Studio>>,
    _subscription: Option<Subscription>,
    /// The assistant pane, under whichever screen is shown, so a session
    /// survives switching keyboards.
    assistant: Entity<AgentPane>,
    _assistant: [Subscription; 2],
}

impl Shell {
    pub fn new(start: Start, launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let assistant = cx.new(|cx| AgentPane::new(window, cx));
        let events = cx.subscribe_in(&assistant, window, |this, _, event, window, cx| match event {
            AgentEvent::Restart => this.restart(cx),
            AgentEvent::Closed => {
                match &this.screen {
                    Some(Screen::Studio(studio)) => studio.update(cx, |s, cx| s.focus_editor(window, cx)),
                    Some(Screen::Welcome(welcome)) => welcome.update(cx, |w, cx| w.focus_page(window, cx)),
                    None => {}
                }
                cx.notify();
            }
        });
        let weak = cx.entity().downgrade();
        let shortcut = cx.intercept_keystrokes(move |event, window, cx| {
            if !agent::is_shortcut(&event.keystroke) {
                return;
            }
            let handled = weak.update(cx, |this, cx| {
                // While a key press is being assigned, it is that key.
                let capturing = matches!(&this.screen, Some(Screen::Studio(s)) if s.read(cx).capturing());
                if !capturing {
                    this.toggle_assistant(window, cx);
                }
                !capturing
            });
            if handled.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        let mut shell = Shell {
            assistant,
            _assistant: [events, shortcut],
            debug_state: launch.debug_state.clone().map(|p| Rc::new(DebugStateWriter::new(p))),
            launch,
            checking_update: false,
            report_update: false,
            update_ready: false,
            screen: None,
            previous: None,
            _subscription: None,
        };
        match start {
            Start::Keymap { path, loaded } => shell.show_studio(path, loaded, Opening::default(), window, cx),
            Start::Welcome { message, first_run } => {
                let start = match first_run {
                    true if Settings::claim_first_launch() => welcome::Start::FirstLaunch,
                    true => welcome::Start::Wizard,
                    false => welcome::Start::Choose,
                };
                shell.show_welcome(start, false, message, window, cx)
            }
        }
        if crate::app_update::managed() {
            shell.check_update(false, cx);
        }
        shell
    }

    fn update_status(&self, message: String, cx: &mut Context<Self>) {
        if let Some(Screen::Studio(studio)) = &self.screen {
            studio.update(cx, |studio, cx| studio.say(message, cx));
        }
    }

    fn check_update(&mut self, manual: bool, cx: &mut Context<Self>) {
        if manual {
            if !crate::app_update::managed() {
                self.update_status("Use the ALI installer to enable in-app updates for this copy.".into(), cx);
                return;
            }
            if self.update_ready {
                self.update_status("Reopen ALI to use the update.".into(), cx);
                return;
            }
            self.report_update = true;
            self.update_status("Checking for an ALI update…".into(), cx);
        }
        if self.checking_update { return; }
        self.checking_update = true;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async { crate::app_update::check() }).await;
            this.update(cx, |this, cx| {
                this.checking_update = false;
                let report = std::mem::take(&mut this.report_update);
                match result {
                    Ok(true) => this.update_ready = true,
                    Ok(false) if report => this.update_status("ALI is up to date.".into(), cx),
                    Err(message) if report => this.update_status(message, cx),
                    _ => {}
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    fn show_welcome(
        &mut self,
        start: welcome::Start,
        switching: bool,
        message: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let debug = self.debug_state.clone();
        let launch = self.launch.clone();
        let welcome = cx.new(|cx| Welcome::new(start, switching, message, debug, launch, window, cx));
        self._subscription = Some(cx.subscribe_in(&welcome, window, |this, welcome, event, window, cx| match event {
            WelcomeEvent::Open { keymap, setup, tour } => {
                let firmware = welcome.update(cx, |w, _| w.take_firmware(keymap));
                let opening = Opening { start_setup: *setup, tour: *tour, firmware };
                let selection = if *tour { welcome.read(cx).selected_layout() } else { None };
                this.open(keymap.clone(), opening, selection, window, cx)
            }
            WelcomeEvent::Cancel => {
                if let Some(studio) = this.previous.take() {
                    studio.update(cx, |s, cx| s.set_active(true, window, cx));
                    this.subscribe_studio(&studio, window, cx);
                    let path = studio.read(cx).path().to_path_buf();
                    this.assistant.update(cx, |a, cx| a.set_keymap(Some(path), cx));
                    this.screen = Some(Screen::Studio(studio));
                    cx.notify();
                }
            }
        }));
        self.screen = Some(Screen::Welcome(welcome));
        self.assistant.update(cx, |a, cx| a.set_keymap(None, cx));
        window.set_window_title("ZMK Keymap Studio");
        cx.notify();
    }

    /// Show a welcome screen over the open keymap, keeping it for Cancel.
    fn leave_studio(
        &mut self,
        studio: &Entity<Studio>,
        start: welcome::Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        studio.update(cx, |s, cx| s.set_active(false, window, cx));
        self.previous = Some(studio.clone());
        self.show_welcome(start, true, None, window, cx);
    }

    fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant.update(cx, |a, cx| a.toggle(window, cx));
        cx.notify();
    }

    /// Run the rebuilt app in place of this one.
    fn restart(&mut self, cx: &mut Context<Self>) {
        let studio = match &self.screen {
            Some(Screen::Studio(s)) => Some(s.clone()),
            _ => self.previous.clone(),
        };
        if let Some(studio) = studio.as_ref().filter(|s| s.read(cx).dirty()) {
            studio.update(cx, |s, cx| s.say("Save your changes first, then press Restart app".into(), cx));
            return;
        }
        match agent::relaunch() {
            Ok(()) => cx.quit(),
            Err(err) => {
                if let Some(studio) = studio {
                    studio.update(cx, |s, cx| s.say(format!("Could not restart: {err}"), cx));
                }
            }
        }
    }

    fn open(&mut self, path: PathBuf, opening: Opening, selection: Option<PhysicalLayout>, window: &mut Window, cx: &mut Context<Self>) {
        match load_with_selection(&path, &self.launch, selection) {
            Ok(loaded) => {
                self.previous = None;
                self.show_studio(path, loaded, opening, window, cx);
            }
            Err(message) => {
                let switching = self.previous.is_some();
                self.show_welcome(welcome::Start::Choose, switching, Some(message), window, cx);
            }
        }
    }

    fn show_studio(
        &mut self,
        path: PathBuf,
        loaded: Loaded,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remembered = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        Settings::update(|s| s.last_keymap = Some(remembered));
        let title = format!(
            "{} - ZMK Keymap Studio",
            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
        );
        self.assistant.update(cx, |a, cx| a.set_keymap(Some(path.clone()), cx));
        let options = StudioOptions {
            path,
            keymap: loaded.keymap,
            layout: loaded.layout,
            debug_state: self.debug_state.clone(),
            initial_status: loaded.status,
            upgrade: loaded.upgrade,
            start_setup: opening.start_setup,
            firmware: opening.firmware,
            tour: opening.tour,
        };
        let studio = cx.new(|cx| Studio::new(options, window, cx));
        self.subscribe_studio(&studio, window, cx);
        self.screen = Some(Screen::Studio(studio));
        window.set_window_title(&title);
        cx.notify();
    }

    fn subscribe_studio(&mut self, studio: &Entity<Studio>, window: &mut Window, cx: &mut Context<Self>) {
        self._subscription = Some(cx.subscribe_in(studio, window, |this, studio, event, window, cx| match event {
            StudioEvent::UpdateApp => this.check_update(true, cx),
            StudioEvent::ToggleAssistant => this.toggle_assistant(window, cx),
            StudioEvent::Setup => this.leave_studio(studio, welcome::Start::Wizard, window, cx),
            StudioEvent::ChooseKeyboard => this.leave_studio(studio, welcome::Start::Choose, window, cx),
        }));
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let child = match &self.screen {
            Some(Screen::Welcome(w)) => Some(w.clone().into_any_element()),
            Some(Screen::Studio(s)) => Some(s.clone().into_any_element()),
            None => None,
        };
        let assistant = self.assistant.read(cx);
        let pane = assistant
            .is_open()
            .then(|| div().flex_none().w_full().h(relative(assistant.height())).child(self.assistant.clone()));
        gpui_kit::component::v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().w_full().children(child))
            .children(pane)
    }
}
