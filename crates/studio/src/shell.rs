//! The window's root: the welcome screen or a keymap, and switching
//! between them (Ctrl+O). Each keymap gets a fresh `Studio`, so nothing
//! (undo, jobs, history) carries over from the one before.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::*;
use zmk_core::keymap::Keymap;
use zmk_core::layout::PhysicalLayout;

use crate::debug_state::DebugStateWriter;
use crate::settings::Settings;
use crate::studio::{Studio, StudioEvent, StudioOptions};
use crate::welcome::{Welcome, WelcomeEvent};

/// The Corne layout, built into the binary so it works wherever the binary is.
const DEFAULT_LAYOUT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/corne-layout.json"));

/// What every keymap opened in this window shares.
#[derive(Clone, Default)]
pub struct Launch {
    /// None = the built-in Corne layout.
    pub layout: Option<PathBuf>,
    pub layout_name: Option<String>,
    pub debug_state: Option<PathBuf>,
}

/// Read and parse `path` with the layout. Returns the keymap, the layout
/// and the first status line.
pub fn load(path: &Path, launch: &Launch) -> Result<(Keymap, PhysicalLayout, String), String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let keymap = Keymap::parse(&source).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    let layout = load_layout(launch)?;
    let mut status =
        format!("Loaded {} layers, {} keys ({})", keymap.layers().len(), layout.keys.len(), layout.name);
    if let Some(layer) = keymap.layers().iter().find(|l| l.bindings.len() != layout.keys.len()) {
        status = format!(
            "Warning: layer {} has {} bindings but the layout has {} keys",
            layer.title(),
            layer.bindings.len(),
            layout.keys.len()
        );
    }
    Ok((keymap, layout, status))
}

/// The physical layout: `--layout`, else the built-in Corne.
pub fn load_layout(launch: &Launch) -> Result<PhysicalLayout, String> {
    let (layout_json, layout_source) = match &launch.layout {
        Some(path) => (
            std::fs::read_to_string(path).map_err(|e| format!("cannot read layout {}: {e}", path.display()))?,
            path.display().to_string(),
        ),
        None => (DEFAULT_LAYOUT.to_string(), "built-in corne-layout.json".to_string()),
    };
    PhysicalLayout::from_json(&layout_json, launch.layout_name.as_deref())
        .map_err(|e| format!("cannot load layout {layout_source}: {e}"))
}

/// What to show first.
pub enum Start {
    /// Already loaded (main checked an explicit path before opening the window).
    Keymap { path: PathBuf, loaded: (Keymap, PhysicalLayout, String) },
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
        let layout = load_layout(&self.launch).ok().map(|l| (Rc::new(l), self.launch.layout.is_some()));
        let welcome = cx.new(|cx| Welcome::new(switching, message, debug, layout, window, cx));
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
        (keymap, layout, initial_status): (Keymap, PhysicalLayout, String),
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
            keymap,
            layout,
            debug_state: self.debug_state.clone(),
            initial_status,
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
