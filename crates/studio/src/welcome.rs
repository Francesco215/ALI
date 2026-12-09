//! The screens before the editor. On a first run (and `:setup`), a setup
//! that goes one step at a time: plug in the keyboard, find its keymap,
//! check the shape, get the building tools, then into the editor with the
//! first steps shown. Otherwise the keyboard chooser (Ctrl+O), with the
//! download offered for a keyboard that needs it.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use zmk_core::keycodes::KeycodeCatalog;
use zmk_core::keymap::Keymap;
use zmk_core::layout::PhysicalLayout;
use zmk_firmware::config::ConfigRepo;
use zmk_firmware::toolchain::{Readiness, Toolchain};
use zmk_firmware::usb::UsbIds;

use crate::debug_state::DebugStateWriter;
use crate::discover::{self, Keyboard};
use crate::firmware::{Firmware, SetupState};
use crate::github;
use crate::illustration::{self, Art, Part, Scene};
use crate::keyboard::{KeyLabel, KeyboardPaint, paint_keyboard};
use crate::layouts;
use crate::settings::Settings;
use crate::shell::{self, Launch};
use crate::splash;
use crate::theme::{self, color};
use crate::tui::{self, Mode, STATUS_HEIGHT, focused_pane, pane};

pub enum WelcomeEvent {
    /// Open this keymap. `setup`: start the one-time download first; `tour`:
    /// show the first steps (after the setup).
    Open { keymap: PathBuf, setup: bool, tour: bool },
    /// Back to the keymap that was open (Ctrl+O or `:setup`, then Cancel).
    Cancel,
}

/// Where the welcome screen starts.
#[derive(Clone, Copy, PartialEq)]
pub enum Start {
    /// The one-time ALI splash before setup.
    FirstLaunch,
    /// The keyboard chooser.
    Choose,
    /// The step by step setup.
    Wizard,
}

#[derive(Clone)]
enum Page {
    Choose,
    /// The chosen keyboard needs the build tools first.
    Setup { keymap: PathBuf, update: bool },
    Step(Step),
}

/// The setup's steps. The last one, the first change, happens in the editor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Intro,
    Plug,
    Keymap,
    Shape,
    Tools,
}

const STEPS: [&str; 6] =
    ["Welcome", "Find your keyboard", "Your key settings", "Check the shape", "Building tools", "First change"];

impl Step {
    const ALL: [Step; 5] = [Step::Intro, Step::Plug, Step::Keymap, Step::Shape, Step::Tools];

    fn index(self) -> usize {
        Step::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    fn name(self) -> &'static str {
        match self {
            Step::Intro => "intro",
            Step::Plug => "plug",
            Step::Keymap => "keymap",
            Step::Shape => "shape",
            Step::Tools => "tools",
        }
    }

    /// The help box: what usually goes wrong here.
    fn help(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Step::Intro => (
                "Never done this before?",
                "Good, this is made for you. You don't need to know what firmware is.",
                "Done it many times? Press s to skip straight to opening a keymap.",
            ),
            Step::Plug => (
                "Not showing up?",
                "Try another cable (many only charge), then another USB port.",
                "A keyboard that doesn't run ZMK yet won't be seen here: just carry on.",
            ),
            Step::Keymap => (
                "How would I know?",
                "If you followed a ZMK guide, it's on GitHub, in a project called zmk-config.",
                "Whoever sold you the keyboard may have sent you the folder or the link.",
            ),
            Step::Shape => (
                "It looks different",
                "Press n to pick a layout file (info.json, from your keyboard's maker or QMK).",
                "Your keymap file isn't touched by this choice.",
            ),
            Step::Tools => (
                "Slow or no internet?",
                "You can edit now: only sending to the keyboard waits for this.",
                "If it stops, trying again carries on where it left off.",
            ),
        }
    }
}

/// The two places a keymap usually is.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Computer,
    GitHub,
}

/// The chosen keymap, drawn for "does this look like your keyboard?".
struct Preview {
    keymap: Keymap,
    layout: PhysicalLayout,
    name: String,
}

pub struct Welcome {
    /// Shown over an open keymap: it can be cancelled.
    switching: bool,
    scanning: bool,
    keyboards: Vec<Keyboard>,
    selected: usize,
    page: Page,
    splash_frame: Option<u8>,
    message: Option<String>,
    focus: FocusHandle,
    debug_state: Option<Rc<DebugStateWriter>>,
    /// What the command line asked for (--layout).
    launch: Launch,
    /// A picture of each found keyboard (same order as `keyboards`), drawn
    /// from its own layout when that is known without downloading anything.
    pictures: Vec<Option<Rc<Art>>>,
    /// The left half of the keyboard being set up, for the download page.
    setup_half: Option<Rc<Art>>,
    /// The ZMK keyboards on USB, by name.
    connected: Vec<String>,
    /// A keyboard waiting to be written (in its bootloader) is on USB.
    updating_drive: bool,
    source: Source,
    address: Entity<InputState>,
    cloning: bool,
    clone_error: Option<String>,
    preview: Option<Preview>,
    /// The tools step's download and the keymap it is for, handed on to the
    /// editor.
    firmware: Option<(PathBuf, Firmware)>,
    catalog: KeycodeCatalog,
    _scan: Task<()>,
    _poll: Task<()>,
    _layout: Option<Task<()>>,
    _clone: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<WelcomeEvent> for Welcome {}

impl Welcome {
    pub fn new(
        start: Start,
        switching: bool,
        message: Option<String>,
        debug_state: Option<Rc<DebugStateWriter>>,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scan_launch = launch.clone();
        let scan = cx.spawn(async move |this, cx| {
            let (found, layouts) = cx
                .background_executor()
                .spawn(async move {
                    let explicit = shell::load_explicit(&scan_launch).ok().flatten();
                    let found = discover::find_keyboards(&discover::search_roots());
                    let layouts: Vec<Option<PhysicalLayout>> =
                        found.iter().map(|k| layouts::picture_layout(&k.keymap, explicit.as_ref())).collect();
                    (found, layouts)
                })
                .await;
            this.update(cx, |this, cx| {
                this.pictures = layouts.iter().map(|l| l.as_ref().map(|l| Rc::new(Art::picture(l)))).collect();
                this.keyboards = found;
                this.scanning = false;
                if this.keyboards.is_empty() {
                    this.source = Source::GitHub;
                }
                cx.notify();
            })
            .ok();
        });
        // Watches USB while it is asked for, and the download.
        let poll = cx.spawn_in(window, async move |this, cx| {
            let mut ticks = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if let Some(frame) = &mut this.splash_frame {
                        *frame += 1;
                        if *frame == 16 {
                            this.dismiss_splash(window, cx);
                        } else if !cx.reduce_motion() {
                            cx.notify();
                        }
                    }
                    if let Some((_, fw)) = &mut this.firmware {
                        if fw.poll().0 {
                            cx.notify();
                        }
                    }
                    if ticks % 6 == 0 && matches!(this.page, Page::Step(Step::Plug)) {
                        this.look_for_keyboard(cx);
                    }
                });
                ticks = ticks.wrapping_add(1);
                if alive.is_err() {
                    break;
                }
            }
        });
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("github.com/you/zmk-config"));
        let subscription = cx.subscribe_in(&address, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.fetch(window, cx);
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Welcome {
            switching,
            scanning: true,
            keyboards: Vec::new(),
            selected: 0,
            page: match start {
                Start::Choose => Page::Choose,
                Start::FirstLaunch | Start::Wizard => Page::Step(Step::Intro),
            },
            splash_frame: (start == Start::FirstLaunch).then_some(0),
            message,
            focus,
            debug_state,
            launch,
            pictures: Vec::new(),
            setup_half: None,
            connected: Vec::new(),
            updating_drive: false,
            source: Source::Computer,
            address,
            cloning: false,
            clone_error: None,
            preview: None,
            firmware: None,
            catalog: KeycodeCatalog::bundled(),
            _scan: scan,
            _poll: poll,
            _layout: None,
            _clone: None,
            _subscription: subscription,
        }
    }

    /// The download the tools step started, for the editor to carry on with.
    pub fn take_firmware(&mut self, keymap: &Path) -> Option<Firmware> {
        let same = self.firmware.as_ref().is_some_and(|(of, _)| of == keymap);
        if same { self.firmware.take().map(|(_, firmware)| firmware) } else { None }
    }

    /// Return keyboard input to the current setup or chooser page.
    pub fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Step(Step::Keymap)) && self.source == Source::GitHub {
            self.address.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn chosen_path(&self) -> Option<PathBuf> {
        self.keyboards.get(self.selected).map(|k| k.keymap.clone())
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(page, Page::Step(Step::Plug)) {
            self.look_for_keyboard(cx);
        }
        self.message = None;
        self.page = page;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn dismiss_splash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.splash_frame = None;
        if self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.go(Page::Step(step), window, cx);
    }

    fn look_for_keyboard(&mut self, cx: &mut Context<Self>) {
        let connected = zmk_firmware::usb::connected(&UsbIds::default());
        let drive = zmk_firmware::flash::bootloader_present();
        if connected != self.connected || drive != self.updating_drive {
            self.connected = connected;
            self.updating_drive = drive;
            cx.notify();
        }
    }

    /// Enter, or the green button.
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page.clone() {
            Page::Choose => self.continue_selected(window, cx),
            Page::Setup { keymap, .. } => cx.emit(WelcomeEvent::Open { keymap, setup: true, tour: false }),
            Page::Step(Step::Intro) => self.step(Step::Plug, window, cx),
            Page::Step(Step::Plug) => self.step(Step::Keymap, window, cx),
            Page::Step(Step::Keymap) => match self.source {
                Source::Computer => self.continue_selected(window, cx),
                Source::GitHub => self.fetch(window, cx),
            },
            Page::Step(Step::Shape) => {
                if self.preview.is_some() {
                    self.step(Step::Tools, window, cx);
                }
            }
            Page::Step(Step::Tools) => self.finish(cx),
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Setup { .. } => self.go(Page::Choose, window, cx),
            Page::Step(Step::Intro) | Page::Choose => {
                if self.switching {
                    cx.emit(WelcomeEvent::Cancel);
                }
            }
            Page::Step(step) => self.step(Step::ALL[step.index() - 1], window, cx),
        }
    }

    /// Into the editor, with the first steps shown.
    fn finish(&mut self, cx: &mut Context<Self>) {
        if let Some(keymap) = self.chosen_path() {
            cx.emit(WelcomeEvent::Open { keymap, setup: false, tour: true });
        }
    }

    /// Open `keymap`: in the setup, on to checking its shape; from the
    /// chooser, by way of the download page when this computer cannot build
    /// its firmware yet.
    fn choose(&mut self, keymap: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Step(_)) {
            self.preview_keymap(keymap, window, cx);
            return;
        }
        let repo = ConfigRepo::discover(&keymap);
        let part = repo.as_ref().and_then(|r| r.keymap_target()).map_or(Part::Whole, |t| Part::of_target(t.name()));
        let readiness = repo.map(|repo| Toolchain::default().readiness(&repo));
        match readiness {
            Some(Readiness::Ready) | None => cx.emit(WelcomeEvent::Open { keymap, setup: false, tour: false }),
            Some(r) => {
                let explicit = shell::load_explicit(&self.launch).ok().flatten();
                self.setup_half = layouts::picture_layout(&keymap, explicit.as_ref())
                    .map(|l| Rc::new(Art::new(&l, part)));
                self.go(Page::Setup { keymap, update: r == Readiness::Outdated }, window, cx);
            }
        }
    }

    fn continue_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(keymap) = self.chosen_path() {
            self.choose(keymap, window, cx);
        }
    }

    /// Load `keymap` and show its shape; the real layout is downloaded in the
    /// background when only a stand-in is on this computer.
    fn preview_keymap(&mut self, keymap: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let loaded = match shell::load(&keymap, &self.launch) {
            Ok(loaded) => loaded,
            Err(message) => {
                self.message = Some(message);
                cx.notify();
                return;
            }
        };
        // A keymap that was picked, not found by the scan, joins the list.
        match self.keyboards.iter().position(|k| k.keymap == keymap) {
            Some(i) => self.selected = i,
            None => {
                let file = keymap.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let mut keyboard = discover::keyboard(&keymap).unwrap_or_else(|| Keyboard {
                    id: file.clone(),
                    name: file,
                    board: String::new(),
                    root: keymap.parent().map(Path::to_path_buf).unwrap_or_default(),
                    keymap: keymap.clone(),
                });
                keyboard.keymap = keymap.clone();
                self.keyboards.push(keyboard);
                self.pictures.push(None);
                self.selected = self.keyboards.len() - 1;
            }
        }
        let name = self.keyboards[self.selected].name.clone();
        // The download belongs to the keymap it was started for: stepping
        // back and picking the same one again keeps it.
        self.firmware = self.firmware.take().filter(|(of, _)| *of == keymap);
        self.preview = Some(Preview { keymap: loaded.keymap, layout: loaded.layout, name });
        self._layout = loaded.upgrade.map(|upgrade| {
            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_executor()
                    .spawn(async move {
                        layouts::fetch(&upgrade.request, &upgrade.wanted, &layouts::Cache::standard())
                    })
                    .await;
                if let Some(layout) = found {
                    this.update(cx, |this, cx| {
                        if let Some(preview) = &mut this.preview {
                            preview.layout = layout;
                            cx.notify();
                        }
                    })
                    .ok();
                }
            })
        });
        self.step(Step::Shape, window, cx);
    }

    /// "No, that's not my keyboard": pick its layout file.
    fn choose_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keys) = self.preview.as_ref().and_then(|p| p.keymap.layers().first()).map(|l| l.bindings.len())
        else {
            return;
        };
        let Some(keymap) = self.chosen_path() else { return };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use This Layout".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(file) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                match (shell::layout_from(&file, keys), std::fs::canonicalize(&keymap)) {
                    (Some(layout), Ok(keymap)) => {
                        let file = std::fs::canonicalize(&file).unwrap_or(file);
                        Settings::update(|s| {
                            s.layouts.insert(keymap, file);
                        });
                        if let Some(preview) = &mut this.preview {
                            preview.layout = layout;
                        }
                        this.message = None;
                    }
                    _ => this.message = Some(format!("{} has no layout with {keys} keys.", file.display())),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| this.open_path(path, window, cx)).ok();
        })
        .detach();
    }

    /// A file or folder from the picker.
    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match discover::keymap_for(&path) {
            Some(keymap) => self.choose(keymap, window, cx),
            None => {
                self.message = Some(format!(
                    "No keymap in {}. Choose your zmk-config folder, or a .keymap file.",
                    path.display()
                ));
                cx.notify();
            }
        }
    }

    /// Clone the typed repository into the home folder and open its keymap.
    fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloning {
            return;
        }
        let typed = self.address.read(cx).value().to_string();
        let (url, repo) = match github::address(&typed) {
            Ok(address) => address,
            Err(message) => {
                self.clone_error = Some(message);
                cx.notify();
                return;
            }
        };
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        // Already here from before: use it as it is. Only a copy of this very
        // repository: many people have a folder called zmk-config.
        if let Some(keyboard) = github::existing_clone(&home, &repo, &url).and_then(|d| discover::keyboard(&d)) {
            self.clone_error = None;
            self.choose(keyboard.keymap, window, cx);
            return;
        }
        let into = github::free_folder(&home, &repo);
        self.cloning = true;
        self.clone_error = None;
        cx.notify();
        self._clone = Some(cx.spawn_in(window, async move |this, cx| {
            let folder = into.clone();
            let result = cx.background_executor().spawn(async move { github::clone(&url, &folder) }).await;
            this.update_in(cx, |this, window, cx| {
                this.cloning = false;
                match result.map(|()| discover::keyboard(&into)) {
                    Ok(Some(keyboard)) => {
                        // Only if the user is still waiting for it.
                        if matches!(this.page, Page::Step(Step::Keymap)) {
                            this.choose(keyboard.keymap, window, cx);
                        }
                    }
                    Ok(None) => {
                        this.clone_error = Some(format!(
                            "Got it into {}, but it has no keymap: it needs a config folder with west.yml and a \
                             .keymap file.",
                            tilde(&into)
                        ));
                    }
                    Err(message) => this.clone_error = Some(message),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// "Download them": the tools, then a first build to catch problems now.
    fn download(&mut self, cx: &mut Context<Self>) {
        // Never two downloads into the same folder.
        if self.firmware.as_ref().is_some_and(|(_, f)| f.busy()) {
            return;
        }
        let (Some(keymap), Some(preview)) = (self.chosen_path(), &self.preview) else { return };
        let mut firmware = Firmware::new(&keymap);
        firmware.setup_and_build(preview.keymap.source().to_string(), None);
        self.firmware = Some((keymap, firmware));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if std::env::var_os("STUDIO_TRACE_KEYS").is_some() {
            eprintln!("welcome key {:?}", event.keystroke);
        }
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        // The address field takes its own keys; Esc leaves it.
        if self.address.read(cx).focus_handle(cx).contains_focused(window, cx) {
            if key == "escape" {
                window.focus(&self.focus, cx);
                cx.notify();
            }
            return;
        }
        if m.modified() && !(m.control && key == "o") {
            return;
        }
        // A focused button presses itself on Enter; it must not also move on.
        if key == "enter" && !self.focus.is_focused(window) {
            return;
        }
        let listing = matches!(self.page, Page::Choose)
            || (matches!(self.page, Page::Step(Step::Keymap)) && self.source == Source::Computer);
        match key {
            "up" | "k" if listing => self.selected = self.selected.saturating_sub(1),
            "down" | "j" if listing => {
                if self.selected + 1 < self.keyboards.len() {
                    self.selected += 1;
                }
            }
            "enter" => return self.next(window, cx),
            "escape" => return self.back(window, cx),
            "o" if listing => return self.browse(window, cx),
            "s" if matches!(self.page, Page::Step(Step::Intro)) => return self.go(Page::Choose, window, cx),
            "n" if matches!(self.page, Page::Step(Step::Shape)) => return self.choose_layout(window, cx),
            // Not Tab: the UI kit moves focus between controls with it.
            "left" | "right" | "h" | "l" if matches!(self.page, Page::Step(Step::Keymap)) => {
                let other = match self.source {
                    Source::Computer => Source::GitHub,
                    Source::GitHub => Source::Computer,
                };
                self.set_source(other, window, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    fn set_source(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        self.source = source;
        match source {
            Source::GitHub => self.address.update(cx, |s, cx| s.focus(window, cx)),
            Source::Computer => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    fn write_debug_state(&self, window: &Window) {
        let Some(writer) = &self.debug_state else { return };
        if self.splash_frame.is_some() {
            writer.write_value(window.bounds(), json!({ "screen": "splash" }));
            return;
        }
        let page = match &self.page {
            Page::Choose => json!({ "name": "choose" }),
            Page::Setup { keymap, update } => json!({ "name": "setup", "keymap": keymap, "update": update }),
            Page::Step(step) => json!({ "name": step.name() }),
        };
        writer.write_value(
            window.bounds(),
            json!({
                "screen": "welcome",
                "switching": self.switching,
                "scanning": self.scanning,
                "keyboards": self.keyboards.iter().map(|k| json!({
                    "name": k.name, "board": k.board, "root": k.root, "keymap": k.keymap,
                })).collect::<Vec<_>>(),
                "selected": self.selected,
                "page": page,
                "message": self.message,
                "connected": self.connected,
            }),
        );
    }

    // --- drawing -------------------------------------------------------------

    /// The green button.
    fn primary(&self, label: impl Into<SharedString>, cx: &mut Context<Self>) -> Button {
        Button::new("next")
            .primary()
            .label(label.into())
            .on_click(cx.listener(|this, _, window, cx| this.next(window, cx)))
    }

    fn back_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("back")
            .ghost()
            .label("esc · back")
            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
    }

    /// The found keyboards, one line each; a click selects, a double click
    /// continues.
    fn keyboard_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.scanning {
            return h_flex()
                .gap_2()
                .px(px(10.))
                .py(px(8.))
                .text_sm()
                .text_color(color(theme::TEXT_DIM))
                .child(Spinner::new().xsmall())
                .child("Looking for your keyboards…")
                .into_any_element();
        }
        if self.keyboards.is_empty() {
            return div()
                .px(px(10.))
                .py(px(8.))
                .text_sm()
                .text_color(color(theme::TEXT_DIM))
                .child(
                    "No keymap found on this computer. It's in your zmk-config folder: the one with \
                     config/west.yml in it.",
                )
                .into_any_element();
        }
        let rows = self.keyboards.iter().enumerate().map(|(ix, k)| {
            let selected = ix == self.selected;
            let picture = self.pictures.get(ix).and_then(|p| p.clone());
            h_flex()
                .id(("keyboard", ix))
                .w_full()
                .flex_none()
                .gap(px(12.))
                .px(px(10.))
                .py(px(6.))
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .when(selected, |d| d.bg(color(theme::BG_HIGHLIGHT)))
                .when(!selected, |d| d.hover(|s| s.bg(color(theme::SURFACE))))
                .child(
                    div()
                        .w(px(10.))
                        .flex_none()
                        .text_color(color(theme::GREEN))
                        .child(if selected { "▸" } else { "" }),
                )
                .children(picture.map(|art| div().flex_none().child(illustration::picture(art, 84., 34., selected))))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().font_weight(FontWeight::BOLD).child(k.name.clone()))
                                .child(div().text_sm().text_color(color(theme::TEXT_DIM)).child(k.board.clone())),
                        )
                        .child(div().text_xs().truncate().text_color(color(theme::TEXT_DIM)).child(tilde(&k.root))),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.selected = ix;
                    if event.click_count() > 1 {
                        this.continue_selected(window, cx);
                    }
                    cx.notify();
                }))
        });
        v_flex()
            .id("keyboards")
            .w_full()
            .gap(px(2.))
            .max_h(px(240.))
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    fn render_choose(&self, cx: &mut Context<Self>) -> AnyElement {
        let buttons = h_flex()
            .gap(px(10.))
            .pt(px(8.))
            .child(self.primary("Open ⏎", cx).disabled(self.keyboards.is_empty()))
            .child(
                Button::new("browse")
                    .ghost()
                    .label("o · other folder…")
                    .tooltip("Choose a zmk-config folder or a .keymap file")
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            )
            .child(
                Button::new("setup")
                    .ghost()
                    .label("Set up step by step")
                    .on_click(cx.listener(|this, _, window, cx| this.step(Step::Intro, window, cx))),
            )
            .child(div().flex_1())
            .when(self.switching, |d| {
                d.child(
                    Button::new("cancel")
                        .ghost()
                        .label("esc · cancel")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::Cancel))),
                )
            });
        let body = v_flex()
            .w_full()
            .p(px(14.))
            .pt(px(18.))
            .gap(px(8.))
            .child(self.keyboard_rows(cx))
            .when_some(self.message.clone(), |d, m| d.child(div().text_sm().text_color(color(theme::RED)).child(m)))
            .child(buttons);
        centered(pane("Open a keymap", theme::GREEN, body).w(px(720.)).max_w(relative(0.96)))
    }

    fn render_download(&self, keymap: PathBuf, update: bool, cx: &mut Context<Self>) -> AnyElement {
        let (title, text) = if update {
            (
                "Update the build tools",
                "Your config now asks for a different ZMK version. Keymap Studio downloads what changed; you \
                 can edit your keymap meanwhile.",
            )
        } else {
            (
                "Get ready to update your keyboard",
                "Keymap Studio builds your keyboard's firmware right here. It first needs ZMK and its build \
                 tools: a one-time download of about 3 GB, a few minutes. You can edit your keymap meanwhile. \
                 Your config folder is not changed.",
            )
        };
        let later = keymap.clone();
        let visual = self
            .setup_half
            .as_ref()
            .map(|art| div().w(px(320.)).h(px(190.)).child(illustration::illustration(art.clone(), Scene::Download)));
        let body = v_flex()
            .w_full()
            .items_center()
            .gap(px(14.))
            .p(px(24.))
            .children(visual)
            .child(div().text_xl().font_weight(FontWeight::BOLD).text_center().child(title))
            .child(div().text_sm().text_color(color(theme::TEXT_SOFT)).text_center().child(text))
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(self.back_button(cx))
                    .child(Button::new("not-now").ghost().label("Not now").on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.emit(WelcomeEvent::Open { keymap: later.clone(), setup: false, tour: false })
                        },
                    )))
                    .child(self.primary(if update { "Update ⏎" } else { "Download (3 GB) ⏎" }, cx)),
            );
        centered(pane("Build tools", theme::PURPLE, body).w(px(600.)).max_w(relative(0.96)))
    }

    /// One step: its title, a sentence, what it asks, and back / continue.
    fn render_step(&self, step: Step, cx: &mut Context<Self>) -> AnyElement {
        let (title, lead) = match step {
            Step::Intro => (
                "Let's set up your keyboard",
                "We go one step at a time. About three minutes, and nothing on your keyboard changes until you \
                 say so.",
            ),
            Step::Plug => (
                "Plug in your keyboard",
                "Connect it with a USB cable. If it comes in two halves, the left one.",
            ),
            Step::Keymap => (
                "Where are your key settings?",
                "They live in a small file called a keymap: it says what every key does. Pick the line that \
                 sounds like you.",
            ),
            Step::Shape => (
                "Does this look like your keyboard?",
                "Check the shape and number of keys. You can change the letters later.",
            ),
            Step::Tools => (
                "Getting things ready",
                "Your computer needs a few tools to turn the keymap into something your keyboard understands.",
            ),
        };
        let (content, buttons): (AnyElement, Div) = match step {
            Step::Intro => self.intro_step(cx),
            Step::Plug => self.plug_step(cx),
            Step::Keymap => self.keymap_step(cx),
            Step::Shape => self.shape_step(cx),
            Step::Tools => self.tools_step(cx),
        };
        let shape_step = step == Step::Shape;
        let content = div()
            .when(shape_step, |d| d.flex_1().min_h(px(68.)))
            .when(!shape_step, |d| d.flex_none().pt(px(12.)))
            .child(content);
        let page = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(40.))
            .pt(px(if shape_step { 12. } else { 24. }))
            .pb(px(if shape_step { 8. } else { 14. }))
            .gap(px(10.))
            .child(
                v_flex()
                    .id("step")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(px(8.))
                    .child(div().flex_none().text_2xl().font_weight(FontWeight::BOLD).child(title))
                    .child(div().flex_none().max_w(px(760.)).text_color(color(theme::TEXT_SOFT)).child(lead))
                    .child(content)
                    .when_some(self.message.clone(), |d, m| {
                        d.child(div().flex_none().text_sm().text_color(color(theme::RED)).child(m))
                    }),
            )
            .child(buttons);

        let current = step.index();
        let rail = STEPS.iter().enumerate().map(|(i, name)| {
            let (mark, mark_color) = if i < current {
                ("✓", theme::GREEN)
            } else if i == current {
                ("▸", theme::CYAN)
            } else {
                ("○", theme::TEXT_DIM)
            };
            h_flex()
                .id(("rail", i))
                .w_full()
                .gap(px(10.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(4.))
                .text_sm()
                .when(i == current, |d| d.bg(color(theme::BG_HIGHLIGHT)))
                .when(i > current, |d| d.text_color(color(theme::TEXT_DIM)))
                // Only back: later steps need what the earlier ones find.
                .when(i < current, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(color(theme::SURFACE)))
                        .on_click(cx.listener(move |this, _, window, cx| this.step(Step::ALL[i], window, cx)))
                })
                .child(div().w(px(14.)).flex_none().text_color(color(mark_color)).child(mark))
                .child(*name)
        });
        let rail = v_flex()
            .flex_1()
            .pt(px(14.))
            .pb(px(12.))
            .px(px(6.))
            .gap(px(2.))
            .children(rail)
            .child(div().flex_1())
            .child(
                div()
                    .px(px(10.))
                    .text_xs()
                    .text_color(color(theme::TEXT_DIM))
                    .child("About 3 minutes. Step back any time with esc."),
            );
        let (help_title, help1, help2) = step.help();
        let help = v_flex()
            .w_full()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(10.))
            .gap(px(2.))
            .text_xs()
            .text_color(color(theme::TEXT_SOFT))
            .child(help1)
            .child(help2);

        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_stretch()
            .gap(px(10.))
            .p(px(10.))
            .pt(px(14.))
            .child(pane("Your setup", theme::CYAN, rail).w(px(270.)).flex_none().h_full())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap(px(14.))
                    .child(focused_pane(format!("Step {} of 6", current + 1), theme::CYAN, page).flex_1().min_h_0())
                    .child(pane(format!("? {help_title}"), theme::AMBER, help).flex_none()),
            )
            .into_any_element()
    }

    fn intro_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let plan = [
            ("1", "Find your keyboard", "you plug it in"),
            ("2", "Load your key settings", "you say where they are"),
            ("3", "Get the building tools", "we do this for you"),
            ("4", "Make your first change", "together"),
        ];
        let cards = v_flex().w_full().max_w(px(760.)).gap(px(10.)).children(plan.map(|(n, what, who)| {
            h_flex()
                .w_full()
                .gap(px(16.))
                .px(px(18.))
                .py(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(color(theme::BORDER))
                .child(div().text_color(color(theme::CYAN)).font_weight(FontWeight::BOLD).child(n))
                .child(div().flex_1().child(what))
                .child(div().text_sm().text_color(color(theme::TEXT_DIM)).child(who))
        }));
        let buttons = h_flex()
            .gap(px(10.))
            .child(
                Button::new("skip")
                    .ghost()
                    .label("s · just open a keymap")
                    .on_click(cx.listener(|this, _, window, cx| this.go(Page::Choose, window, cx))),
            )
            .when(self.switching, |d| {
                d.child(
                    Button::new("cancel")
                        .ghost()
                        .label("esc · cancel")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::Cancel))),
                )
            })
            .child(div().flex_1())
            .child(self.primary("Let's start ⏎", cx));
        (cards.into_any_element(), buttons)
    }

    fn plug_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let found = !self.connected.is_empty() || self.updating_drive;
        let tone = if found { theme::GREEN } else { theme::BORDER_STRONG };
        let dots = (0..15).map(|_| div().h(px(20.)).w(px(28.)).rounded(px(5.)).bg(color(theme::SURFACE)));
        let drawing = h_flex()
            .items_center()
            .child(
                h_flex()
                    .w(px(204.))
                    .p(px(14.))
                    .gap(px(8.))
                    .flex_wrap()
                    .rounded(px(16.))
                    .border_2()
                    .border_color(color(tone))
                    .children(dots),
            )
            .child(div().w(px(150.)).h(px(3.)).bg(color(if found { theme::GREEN } else { theme::BORDER })))
            .child(
                div()
                    .px(px(20.))
                    .py(px(28.))
                    .rounded(px(12.))
                    .border_2()
                    .border_color(color(theme::BORDER_STRONG))
                    .text_color(color(theme::TEXT_SOFT))
                    .child("computer"),
            );
        let (title, detail, tone): (String, &str, u32) = if let Some(name) = self.connected.first() {
            (format!("✓ Found it: {name}"), "Noticed by itself. Nothing was changed on it.", theme::GREEN)
        } else if self.updating_drive {
            ("✓ Your keyboard is ready to be written".into(), "It's in update mode: that's fine.", theme::GREEN)
        } else {
            ("○ Looking for your keyboard…".into(), "It appears here by itself once it's plugged in.", theme::AMBER)
        };
        let content = v_flex().gap(px(22.)).child(drawing).child(
            v_flex()
                .w_full()
                .max_w(px(620.))
                .px(px(18.))
                .py(px(12.))
                .gap(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(color(tone))
                .child(div().font_weight(FontWeight::BOLD).text_color(color(tone)).child(title))
                .child(div().text_sm().text_color(color(theme::TEXT_SOFT)).child(detail)),
        );
        let buttons = h_flex()
            .gap(px(10.))
            .child(self.back_button(cx))
            .child(div().flex_1())
            .child(self.primary(if found { "Continue ⏎" } else { "Continue without it ⏎" }, cx));
        (content.into_any_element(), buttons)
    }

    fn keymap_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let choice = |id: &'static str, source: Source, name: &'static str, about: &'static str| {
            let on = self.source == source;
            v_flex()
                .id(id)
                .flex_1()
                .min_w_0()
                .px(px(16.))
                .py(px(10.))
                .gap(px(2.))
                .rounded(px(8.))
                .border_1()
                .cursor_pointer()
                .border_color(color(if on { theme::GREEN } else { theme::BORDER }))
                .when(on, |d| d.bg(color(theme::SURFACE)))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color(if on { theme::GREEN } else { theme::TEXT }))
                        .child(format!("{} {name}", if on { "●" } else { "○" })),
                )
                .child(div().text_xs().text_color(color(theme::TEXT_SOFT)).child(about))
        };
        let choices = h_flex()
            .w_full()
            .max_w(px(760.))
            .gap(px(10.))
            .items_stretch()
            .child(
                choice("computer", Source::Computer, "On this computer", "A folder, or a file ending in .keymap.")
                    .on_click(cx.listener(|this, _, window, cx| this.set_source(Source::Computer, window, cx))),
            )
            .child(
                choice("github", Source::GitHub, "On GitHub", "Paste its address and we get a copy.")
                    .on_click(cx.listener(|this, _, window, cx| this.set_source(Source::GitHub, window, cx))),
            );
        let below = match self.source {
            Source::Computer => v_flex()
                .w_full()
                .max_w(px(760.))
                .gap(px(6.))
                .child(self.keyboard_rows(cx))
                .child(
                    h_flex().child(
                        Button::new("browse")
                            .ghost()
                            .label("o · choose a folder or file…")
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    ),
                )
                .into_any_element(),
            Source::GitHub => v_flex()
                .w_full()
                .max_w(px(760.))
                .gap(px(8.))
                .child(Input::new(&self.address))
                .child(
                    div()
                        .text_xs()
                        .text_color(color(theme::TEXT_DIM))
                        .child("A copy is made in your home folder. Nothing is ever sent back."),
                )
                .when(self.cloning, |d| {
                    d.child(h_flex().gap_2().text_sm().child(Spinner::new().xsmall()).child("Getting it…"))
                })
                .when_some(self.clone_error.clone(), |d, e| {
                    d.child(div().text_sm().text_color(color(theme::RED)).child(e))
                })
                .into_any_element(),
        };
        let content = v_flex().w_full().gap(px(14.)).child(choices).child(below);
        let (label, disabled) = match self.source {
            Source::Computer => ("Use this ⏎", self.keyboards.is_empty()),
            Source::GitHub => ("Get it ⏎", self.cloning),
        };
        let buttons = h_flex()
            .gap(px(10.))
            .child(self.back_button(cx))
            .child(div().flex_1())
            .child(self.primary(label, cx).disabled(disabled));
        (content.into_any_element(), buttons)
    }

    fn shape_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let content = match &self.preview {
            Some(preview) => {
                let layout = preview.layout.clone();
                let labels: Vec<KeyLabel> = (0..layout.keys.len())
                    .map(|i| KeyLabel::for_binding(preview.keymap.binding(0, i), &self.catalog))
                    .collect();
                let keys = preview.keymap.layers().first().map_or(0, |l| l.bindings.len());
                let about = if layout.keys.len() != keys {
                    format!("{}: its keymap has {keys} keys, but this drawing has {}.", preview.name, layout.keys.len())
                } else {
                    format!("{}: {keys} keys", preview.name)
                };
                let paint_data = KeyboardPaint {
                    layout,
                    labels,
                    selected: None,
                    hovered: None,
                    dimmed: Vec::new(),
                    marked: Vec::new(),
                    upper_layer: false,
                    font: font(theme::FONT),
                };
                v_flex()
                    .size_full()
                    .gap(px(4.))
                    .child(
                        div().w_full().flex_1().min_h_0().max_h(px(270.)).child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, cx| {
                                    paint_keyboard(bounds, &paint_data, window, cx);
                                },
                            )
                            .size_full(),
                        ),
                    )
                    .child(div().flex_none().text_sm().text_color(color(theme::TEXT_DIM)).text_center().child(about))
                    .into_any_element()
            }
            None => div().child("No keymap chosen yet.").into_any_element(),
        };
        let buttons = h_flex()
            .gap(px(10.))
            .child(self.back_button(cx))
            .child(div().flex_1())
            .child(
                Button::new("other-layout")
                    .ghost()
                    .label("n · no, pick a layout file…")
                    .on_click(cx.listener(|this, _, window, cx| this.choose_layout(window, cx))),
            )
            .child(self.primary("Yes, that's it ⏎", cx));
        (content, buttons)
    }

    fn tools_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let line = |mark: &'static str, tone: u32, text: String| {
            h_flex()
                .gap(px(10.))
                .items_start()
                .child(div().w(px(14.)).flex_none().text_color(color(tone)).child(mark))
                .child(div().flex_1().min_w_0().child(text))
        };
        let repo = self.chosen_path().and_then(|k| ConfigRepo::discover(&k));
        let readiness = repo.as_ref().map(|r| Toolchain::default().readiness(r));
        let understood = self.preview.as_ref().map(|p| {
            let layers = p.keymap.layers();
            let keys = layers.first().map_or(0, |l| l.bindings.len());
            line("✓", theme::GREEN, format!("Understood your keymap: {keys} keys, {} layers", layers.len()))
        });
        let mut list = v_flex().w_full().max_w(px(760.)).gap(px(10.)).children(understood);
        // The download offer, or trying a failed one again.
        let mut offer: Option<&'static str> = None;
        let continue_label;
        let state = self.firmware.as_ref().map(|(_, f)| (f.setup.clone(), f.readiness.clone()));
        match (readiness, state) {
            (None, _) => {
                list = list.child(line(
                    "○",
                    theme::AMBER,
                    "This keymap isn't part of a zmk-config folder, so it can be edited and saved, but not sent \
                     to a keyboard from here."
                        .into(),
                ));
                continue_label = "Continue ⏎";
            }
            (_, Some((SetupState::Running(step), _))) => {
                list = list
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .child(Spinner::new().xsmall())
                            .child(div().flex_1().min_w_0().text_color(color(theme::AMBER)).child(step)),
                    )
                    .child(line(
                        "○",
                        theme::TEXT_DIM,
                        "Then a test build, so problems show up now and not later".into(),
                    ))
                    .child(
                        div()
                            .pt(px(6.))
                            .text_sm()
                            .text_color(color(theme::TEXT_DIM))
                            .child("You can carry on: this keeps going while you edit."),
                    );
                continue_label = "Continue meanwhile ⏎";
            }
            (_, Some((SetupState::Failed(error), _))) => {
                list = list.child(line("✗", theme::RED, crate::firmware::setup_error_line(&error)));
                offer = Some("Try again");
                continue_label = "Later ⏎";
            }
            (Some(Readiness::Ready), _) | (_, Some((SetupState::Idle, Readiness::Ready))) => {
                list = list.child(line("✓", theme::GREEN, "The building tools are on this computer".into()));
                continue_label = "Continue ⏎";
            }
            (Some(readiness), _) => {
                let text = if readiness == Readiness::Outdated {
                    "Your config asks for a newer ZMK: we fetch what changed."
                } else {
                    "We fetch them once: about 3 GB, a few minutes. Your config folder is not changed."
                };
                list = list.child(line("○", theme::AMBER, text.into()));
                offer = Some("Download them (3 GB)");
                continue_label = "Later ⏎";
            }
        }
        let mut buttons = h_flex().gap(px(10.)).child(self.back_button(cx)).child(div().flex_1());
        // Downloading 3 GB takes a deliberate click: Enter is "Later".
        buttons = match offer {
            Some(label) => buttons
                .child(
                    Button::new("later")
                        .ghost()
                        .label(continue_label)
                        .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
                )
                .child(
                    Button::new("download")
                        .primary()
                        .label(label)
                        .on_click(cx.listener(|this, _, _, cx| this.download(cx))),
                ),
            None => buttons.child(self.primary(continue_label, cx)),
        };
        (list.into_any_element(), buttons)
    }

    fn render_hints(&self) -> Div {
        let hints: &[(&str, &str)] = match &self.page {
            Page::Choose => &[("↑ ↓", "choose"), ("enter", "open"), ("o", "other folder")],
            Page::Setup { .. } => &[("enter", "download"), ("esc", "back")],
            Page::Step(Step::Intro) => &[("enter", "start"), ("s", "skip the setup")],
            Page::Step(Step::Keymap) => {
                &[("↑ ↓", "choose"), ("← →", "computer or GitHub"), ("enter", "continue"), ("esc", "back")]
            }
            Page::Step(Step::Shape) => &[("enter", "yes"), ("n", "pick a layout"), ("esc", "back")],
            Page::Step(_) => &[("enter", "continue"), ("esc", "back")],
        };
        tui::hint_bar().children(hints.iter().map(|(k, l)| tui::hint(*k, *l)))
    }
}

/// A card in the middle of the window, scrolling when the window is short.
fn centered(card: Div) -> AnyElement {
    div()
        .id("centered")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .child(v_flex().min_h_full().w_full().items_center().justify_center().py(px(16.)).child(card))
        .into_any_element()
}

pub fn tilde(path: &std::path::Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let s = path.display().to_string();
    match s.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => s,
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.write_debug_state(window);
        if let Some(frame) = self.splash_frame {
            return v_flex()
                .size_full()
                .track_focus(&self.focus)
                .bg(color(theme::BG_DARK))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if !event.keystroke.modifiers.modified()
                        && matches!(event.keystroke.key.as_str(), "escape" | "enter")
                    {
                        cx.stop_propagation();
                        this.dismiss_splash(window, cx);
                    }
                }))
                .child(TitleBar::new().h(px(STATUS_HEIGHT)))
                .child(splash::artwork(if cx.reduce_motion() { 0 } else { frame }))
                .child(h_flex().justify_end().p_2().child(
                    Button::new("skip-splash").ghost().label("Skip intro")
                        .on_click(cx.listener(|this, _, window, cx| this.dismiss_splash(window, cx))),
                ));
        }
        let (mode, note) = match &self.page {
            Page::Choose => (Mode::Welcome, "your keyboards".to_string()),
            Page::Setup { .. } => (Mode::Setup, "build tools".to_string()),
            Page::Step(step) => (Mode::Setup, format!("step {} of 6", step.index() + 1)),
        };
        let status = h_flex()
            .flex_1()
            .h_full()
            .pr(px(10.))
            .items_center()
            .child(tui::mode_badge(mode))
            .child(tui::segment(note, theme::TEXT_SOFT))
            .child(div().flex_1())
            .when(matches!(self.page, Page::Step(_)), |d| {
                d.child(tui::segment("✓ nothing on your keyboard changes until you say so", theme::GREEN))
            });
        let page = match self.page.clone() {
            Page::Choose => self.render_choose(cx),
            Page::Setup { keymap, update } => self.render_download(keymap, update, cx),
            Page::Step(step) => self.render_step(step, cx),
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.on_key(event, window, cx)))
            .bg(color(theme::BG))
            .text_color(color(theme::TEXT))
            .child(TitleBar::new().h(px(STATUS_HEIGHT)).pl_0().child(status))
            .child(page)
            .child(self.render_hints())
    }
}
