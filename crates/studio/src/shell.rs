//! The window's root: the welcome screen or a keymap, and switching
//! between them (Ctrl+O). Each keymap gets a fresh `Studio`, so nothing
//! (undo, jobs, history) carries over from the one before.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::*;
use zmk_core::keymap::Keymap;
use zmk_core::layout::PhysicalLayout;

use crate::debug_state::DebugStateWriter;
use crate::layouts::{self, Cache, Request};
use crate::settings::Settings;
use crate::studio::{Studio, StudioEvent, StudioOptions};
use crate::welcome::{Welcome, WelcomeEvent};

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
    let source = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let keymap = Keymap::parse(&source).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    let request = Request::new(path, &keymap);
    let resolved = layouts::resolve(&request, load_explicit(launch)?, &Cache::standard());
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
    Ok(Loaded { keymap, layout: resolved.layout, status, upgrade })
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
    Welcome { message: Option<String> },
}

enum Screen {
    Welcome(Entity<Welcome>),
    Studio(Entity<Studio>),
}

pub struct Shell {
    launch: Launch,
    debug_state: Option<Rc<DebugStateWriter>>,
    screen: Option<Screen>,
    /// The keymap that was open when Ctrl+O showed the chooser; back to
    /// it on Cancel.
    previous: Option<Entity<Studio>>,
    _subscription: Option<Subscription>,
}

impl Shell {
    pub fn new(start: Start, launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut shell = Shell {
            debug_state: launch.debug_state.clone().map(|p| Rc::new(DebugStateWriter::new(p))),
            launch,
            screen: None,
            previous: None,
            _subscription: None,
        };
        match start {
            Start::Keymap { path, loaded } => shell.show_studio(path, loaded, false, window, cx),
            Start::Welcome { message } => shell.show_welcome(false, message, window, cx),
        }
        shell
    }

    fn show_welcome(&mut self, switching: bool, message: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let debug = self.debug_state.clone();
        let launch = self.launch.clone();
        let welcome = cx.new(|cx| Welcome::new(switching, message, debug, launch, window, cx));
        self._subscription = Some(cx.subscribe_in(&welcome, window, |this, _, event, window, cx| match event {
            WelcomeEvent::Open { keymap, setup } => this.open(keymap.clone(), *setup, window, cx),
            WelcomeEvent::Cancel => {
                if let Some(studio) = this.previous.take() {
                    studio.update(cx, |s, cx| s.set_active(true, window, cx));
                    this.subscribe_studio(&studio, window, cx);
                    this.screen = Some(Screen::Studio(studio));
                    cx.notify();
                }
            }
        }));
        self.screen = Some(Screen::Welcome(welcome));
        window.set_window_title("ZMK Keymap Studio");
        cx.notify();
    }

    fn open(&mut self, path: PathBuf, setup: bool, window: &mut Window, cx: &mut Context<Self>) {
        match load(&path, &self.launch) {
            Ok(loaded) => {
                self.previous = None;
                self.show_studio(path, loaded, setup, window, cx);
            }
            Err(message) => {
                let switching = self.previous.is_some();
                self.show_welcome(switching, Some(message), window, cx);
            }
        }
    }

    fn show_studio(
        &mut self,
        path: PathBuf,
        loaded: Loaded,
        start_setup: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remembered = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        Settings::update(|s| s.last_keymap = Some(remembered));
        let title = format!(
            "{} - ZMK Keymap Studio",
            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
        );
        let options = StudioOptions {
            path,
            keymap: loaded.keymap,
            layout: loaded.layout,
            debug_state: self.debug_state.clone(),
            initial_status: loaded.status,
            upgrade: loaded.upgrade,
            start_setup,
        };
        let studio = cx.new(|cx| Studio::new(options, window, cx));
        self.subscribe_studio(&studio, window, cx);
        self.screen = Some(Screen::Studio(studio));
        window.set_window_title(&title);
        cx.notify();
    }

    fn subscribe_studio(&mut self, studio: &Entity<Studio>, window: &mut Window, cx: &mut Context<Self>) {
        self._subscription = Some(cx.subscribe_in(studio, window, |this, studio, event, window, cx| match event {
            StudioEvent::ChooseKeyboard => {
                studio.update(cx, |s, cx| s.set_active(false, window, cx));
                this.previous = Some(studio.clone());
                this.show_welcome(true, None, window, cx);
            }
        }));
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let child = match &self.screen {
            Some(Screen::Welcome(w)) => Some(w.clone().into_any_element()),
            Some(Screen::Studio(s)) => Some(s.clone().into_any_element()),
            None => None,
        };
        div().size_full().children(child)
    }
}
