//! The window's root: the welcome screens or a keymap, and switching
//! between them (Ctrl+O, `:setup`). Each keymap gets a fresh `Studio`, so
//! nothing (undo, jobs, history) carries over from the one before.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::StreamExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder;
use zmk_core::keymap::Keymap;
use zmk_core::layout::PhysicalLayout;

use crate::agent::{self, AppSurface, Bridge, ToolCall};
use crate::debug_state::DebugStateWriter;
use crate::layouts::{self, Cache, Request};
use crate::settings::Settings;
use crate::firmware::Firmware;
use crate::studio::{Studio, StudioEvent, StudioOptions};
use crate::welcome::{self, Welcome, WelcomeEvent};

#[cfg(target_os = "macos")]
gpui_kit::actions!(ali, [CheckForUpdates, OpenReleases, QuitAli]);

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
    pub show_status: bool,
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
    let git = zmk_firmware::git::work_tree(path);
    let interrupted = git.as_deref().is_some_and(|repo| {
        zmk_firmware::git::interrupted_operation(repo).ok().flatten().is_some()
    });
    // Keep an openable editor for a conflicted file by showing its last committed version.
    let committed = git.filter(|_| interrupted).and_then(|repo| {
        zmk_firmware::git::show_file(&repo, "HEAD", path).ok()
    });
    let source = committed.map(Ok).unwrap_or_else(|| std::fs::read_to_string(path))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let keymap = Keymap::parse(&source).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    let request = Request::new(path, &keymap);
    let explicit = match selection {
        Some(layout) if layout.keys.len() == request.key_count => Some(layout),
        _ => load_explicit(launch)?.or_else(|| chosen_layout(path, &keymap)),
    };
    let resolved = layouts::resolve(&request, explicit, &Cache::standard());
    let layout = &resolved.layout;
    let mut status = format!("Loaded {} layers, {} keys ({})", keymap.layers().len(), layout.keys.len(), layout.name);
    let mismatched = keymap.layers().iter().find(|l| l.bindings.len() != layout.keys.len());
    let imported = path.starts_with(crate::settings::config_dir().join("imported-keymaps"));
    let show_status = imported || mismatched.is_some() || !resolved.is_real() || resolved.note.is_some();
    if let Some(layer) = mismatched {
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
    if imported {
        status = format!("Local copy of your keyboard's keymap. {status}");
    }
    let upgrade = (!resolved.download.is_empty()).then(|| Upgrade { request, wanted: resolved.download.clone() });
    Ok(Loaded { fallback_grid: !resolved.is_real(), keymap, layout: resolved.layout, status, show_status, upgrade })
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
    #[cfg(target_os = "macos")]
    update_message: Option<String>,
    debug_state: Option<Rc<DebugStateWriter>>,
    screen: Option<Screen>,
    /// The keymap that was open when Ctrl+O showed the chooser; back to
    /// it on Cancel.
    previous: Option<Entity<Studio>>,
    _subscription: Option<Subscription>,
    assistant: Result<Bridge, String>,
    _assistant_requests: Option<Task<()>>,
    _assistant_shortcut: Subscription,
}

impl Shell {
    #[cfg(target_os = "macos")]
    pub fn install_menu(cx: &mut App) {
        // ALI has one window. Closing it must fully exit so reopening can run
        // the newly installed bundle.
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        cx.bind_keys([KeyBinding::new("cmd-q", QuitAli, None)]);
        cx.on_action(|_: &OpenReleases, cx| cx.open_url(crate::app_update::RELEASES));
        cx.set_menus([Menu::new("ALI").items([
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::action("Releases on GitHub", OpenReleases),
            MenuItem::separator(),
            MenuItem::action("Quit ALI", QuitAli),
        ])]);
    }

    pub fn new(start: Start, launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (assistant, requests) = match Bridge::start() {
            Ok((bridge, mut requests)) => {
                let task = cx.spawn_in(window, async move |this, cx| {
                    while let Some(request) = requests.next().await {
                        let outcome = cx.update(|window, cx| {
                            let Some(shell) = this.upgrade() else {
                                return Err("The ALI window closed.".into());
                            };
                            // Dispatch outside a Shell entity update: input can
                            // emit events that switch the active screen.
                            match request.call {
                                call @ (ToolCall::Read | ToolCall::Preview(_) | ToolCall::Apply(_)) => {
                                    if matches!(call, ToolCall::Apply(_)) && window.has_active_dialog(cx) {
                                        return Err("Finish the open ALI dialog first.".into());
                                    }
                                    let studio = match &shell.read(cx).screen {
                                        Some(Screen::Studio(studio)) => studio.clone(),
                                        _ => return Err("Open a keyboard in ALI, then try again.".into()),
                                    };
                                    studio.update(cx, |studio, cx| studio.assistant_tool(call, cx))
                                }
                                call => {
                                    AppSurface::update_frame(window, cx);
                                    let dialog_open = window.has_active_dialog(cx);
                                    let mut state = shell.read(cx).assistant_context(window, cx);
                                    state["dialog_open"] = serde_json::json!(dialog_open);
                                    let surface = AppSurface::read(window, state);
                                    match call {
                                        ToolCall::ReadApp => Ok(surface.into_context()),
                                        ToolCall::Interact(input) => {
                                            surface.interact(input, window, cx)
                                        }
                                        ToolCall::ChoosePath(choice) => {
                                            surface.check_revision(&choice.revision, false)?;
                                            if dialog_open {
                                                return Err("Finish the open ALI dialog first.".into());
                                            }
                                            let welcome = match &shell.read(cx).screen {
                                                Some(Screen::Welcome(welcome)) => welcome.clone(),
                                                _ => return Err("Open the keyboard chooser first.".into()),
                                            };
                                            welcome.update(cx, |welcome, cx| {
                                                welcome.assistant_choose_path(choice.target, choice.path, window, cx)
                                            })?;
                                            Ok(serde_json::json!({ "dispatched": true }))
                                        }
                                        _ => unreachable!("keymap tools handled above"),
                                    }
                                }
                            }
                        });
                        let Ok(outcome) = outcome else { break };
                        request.reply.send(outcome).ok();
                    }
                });
                (Ok(bridge), Some(task))
            }
            Err(error) => (Err(format!("Could not open the assistant connection. {error}")), None),
        };
        let weak = cx.entity().downgrade();
        let shortcut = cx.intercept_keystrokes(move |event, window, cx| {
            if !agent::is_shortcut(&event.keystroke) || window.has_active_dialog(cx) {
                return;
            }
            let handled = weak.update(cx, |this, cx| {
                if matches!(&this.screen, Some(Screen::Studio(s)) if s.read(cx).reserves_keyboard(window, cx)) {
                    return false;
                }
                this.open_assistant(window, cx);
                true
            });
            if handled.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        let mut shell = Shell {
            assistant,
            _assistant_requests: requests,
            _assistant_shortcut: shortcut,
            debug_state: launch.debug_state.clone().map(|p| Rc::new(DebugStateWriter::new(p))),
            launch,
            checking_update: false,
            report_update: false,
            update_ready: false,
            #[cfg(target_os = "macos")]
            update_message: None,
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

    fn assistant_context(&self, window: &Window, cx: &App) -> serde_json::Value {
        let mut state = match &self.screen {
            Some(Screen::Studio(studio)) => studio.read(cx).assistant_context(window, cx),
            Some(Screen::Welcome(welcome)) => welcome.read(cx).assistant_context(cx),
            None => serde_json::json!({ "screen": "opening" }),
        };
        state["app_update"] = serde_json::json!({
            "checking": self.checking_update, "ready": self.update_ready,
        });
        state
    }

    #[cfg(not(target_os = "macos"))]
    fn update_status(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(Screen::Studio(studio)) = &self.screen {
            studio.update(cx, |studio, cx| studio.say(message, cx));
        }
    }

    #[cfg(target_os = "macos")]
    fn update_status(&mut self, message: String, cx: &mut Context<Self>) {
        self.update_message = Some(message);
        cx.notify();
    }

    fn check_update(&mut self, manual: bool, cx: &mut Context<Self>) {
        if manual {
            if !crate::app_update::managed() {
                #[cfg(not(target_os = "macos"))]
                self.update_status("Use the ALI installer to enable in-app updates for this copy.".into(), cx);
                #[cfg(target_os = "macos")]
                self.update_status("Move ALI to Applications to get updates in the app, or open Releases on GitHub from the ALI menu.".into(), cx);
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
                    Ok(true) => {
                        this.update_ready = true;
                        #[cfg(target_os = "macos")]
                        {
                            this.update_message = None;
                        }
                    }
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
                    this.screen = Some(Screen::Studio(studio));
                    cx.notify();
                }
            }
        }));
        self.screen = Some(Screen::Welcome(welcome));
        window.set_window_title(crate::APP_NAME);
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

    fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let socket = self.assistant.as_ref().map(|bridge| bridge.socket().to_path_buf()).map_err(Clone::clone);
        agent::open_setup(socket, window, cx);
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
            "{} - {}",
            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
            crate::APP_NAME,
        );
        let options = StudioOptions {
            path,
            keymap: loaded.keymap,
            layout: loaded.layout,
            debug_state: self.debug_state.clone(),
            initial_status: loaded.status,
            show_initial_status: loaded.show_status,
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
            StudioEvent::OpenAssistant => this.open_assistant(window, cx),
            StudioEvent::Setup => this.leave_studio(studio, welcome::Start::Wizard, window, cx),
            StudioEvent::ChooseKeyboard => this.leave_studio(studio, welcome::Start::Choose, window, cx),
        }));
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let child = match &self.screen {
            Some(Screen::Welcome(w)) => Some(w.clone().into_any_element()),
            Some(Screen::Studio(s)) => Some(s.clone().into_any_element()),
            None => None,
        };
        let shell = gpui_kit::component::v_flex()
            .size_full()
            .text_sm()
            .child(div().flex_1().min_h_0().w_full().children(child))
            .when(self.update_ready, |shell| shell.child(div().px_3().py_1()
                .bg(crate::theme::color(crate::theme::BG_DARK))
                .text_color(crate::theme::color(crate::theme::TEXT))
                .child("ALI update ready. Reopen the app when you’re ready.")));
        #[cfg(target_os = "macos")]
        let shell = {
            use gpui_kit::component::button::ButtonVariants as _;

            shell
                .on_action(_cx.listener(|this, _: &CheckForUpdates, _, cx| this.check_update(true, cx)))
                .on_action(_cx.listener(|this, _: &QuitAli, window, cx| {
                    let studio = match &this.screen {
                        Some(Screen::Studio(studio)) => Some(studio),
                        _ => this.previous.as_ref(),
                    };
                    if let Some(studio) = studio {
                        studio.update(cx, |studio, cx| studio.request_close(window, cx));
                    } else {
                        window.remove_window();
                    }
                }))
                .when_some(self.update_message.clone(), |shell, message| shell.child(
                    gpui_kit::component::h_flex().px_3().py_1().gap_3().items_center()
                        .bg(crate::theme::color(crate::theme::BG_DARK))
                        .text_color(crate::theme::color(crate::theme::TEXT))
                        .child(div().flex_1().child(message))
                        .child(crate::tui::button("dismiss-update").ghost().label("Dismiss")
                            .on_click(_cx.listener(|this, _, _, cx| {
                                this.update_message = None;
                                cx.notify();
                            }))),
                ))
        };
        shell
    }
}
