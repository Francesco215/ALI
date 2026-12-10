//! The screens before the editor. On a first run (and `:setup`), a setup
//! that opens a config or connects to a keyboard over USB. For a config,
//! check the shape, get the building tools, then go into the editor with the
//! first steps shown. Otherwise the keyboard chooser (Ctrl+O), with the
//! download offered for a keyboard that needs it.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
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
use crate::agent::PathTarget;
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
use crate::tui::{self, Mode, STATUS_HEIGHT, pane};

mod gallery;
mod device;
use gallery::ShapeGallery;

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
    Plug,
    Device,
    Keymap,
    Shape,
    Gallery,
    Tools,
}

impl Step {
    fn number(self) -> usize {
        match self {
            Step::Plug | Step::Device => 1,
            Step::Gallery | Step::Shape | Step::Keymap => 2,
            Step::Tools => 3,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Step::Plug => "plug",
            Step::Device => "device",
            Step::Keymap => "keymap",
            Step::Shape => "shape",
            Step::Gallery => "gallery",
            Step::Tools => "tools",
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
    fallback_grid: bool,
    manually_chosen: bool,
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
    connection_art: Rc<Art>,
    /// The left half of the keyboard being set up, for the download page.
    setup_half: Option<Rc<Art>>,
    /// The ZMK keyboards on USB, by name.
    connected: Vec<String>,
    source: Source,
    address: Entity<InputState>,
    gallery: ShapeGallery,
    _shape_subscription: Subscription,
    _gallery_keys: Subscription,
    cloning: bool,
    open_after_clone: bool,
    clone_error: Option<String>,
    preview: Option<Preview>,
    /// The tools step's download and the keymap it is for, handed on to the
    /// editor.
    firmware: Option<(PathBuf, Firmware)>,
    catalog: KeycodeCatalog,
    _scan: Option<Task<()>>,
    _device: Option<Task<()>>,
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
        let scan = cx.spawn_in(window, async move |this, cx| {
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
            this.update_in(cx, |this, _, cx| {
                this.pictures = layouts.iter().map(|l| l.as_ref().map(|l| Rc::new(Art::picture(l)))).collect();
                this.keyboards = found;
                this.scanning = false;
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
                    if ticks % 6 == 0 && this.splash_frame.is_none() && matches!(this.page, Page::Step(Step::Device)) {
                        let was_found = !this.connected.is_empty();
                        this.look_for_keyboard(cx);
                        if !was_found && !this.connected.is_empty() && this._device.is_none() {
                            this.open_from_device(window, cx);
                        }
                    }
                });
                ticks = ticks.wrapping_add(1);
                if alive.is_err() {
                    break;
                }
            }
        });
        let gallery = ShapeGallery::new(window, cx);
        let shape_subscription = cx.subscribe_in(&gallery.search, window, |this, _, event, window, cx| {
            if !matches!(this.page, Page::Step(Step::Gallery)) {
                return;
            }
            match event {
                InputEvent::Change => this.refresh_gallery(window, cx),
                InputEvent::PressEnter { .. } => this.confirm_shape(window, cx),
                _ => {}
            }
        });
        // The input handles these keys itself unless the gallery takes them first.
        let view = cx.entity().downgrade();
        let gallery_keys = cx.intercept_keystrokes(move |event, window, cx| {
            let handled = view.update(cx, |this, cx| this.gallery_keystroke(&event.keystroke, window, cx));
            if handled.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("Folder path or GitHub URL"));
        let subscription = cx.subscribe_in(&address, window, |this, _, event, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.submit_address(window, cx),
                InputEvent::Change => {
                    this.open_after_clone = false;
                    this.clone_error = None;
                    cx.notify();
                }
                _ => {}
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
                Start::FirstLaunch | Start::Wizard => Page::Step(Step::Plug),
            },
            splash_frame: (start == Start::FirstLaunch).then_some(0),
            message,
            focus,
            debug_state,
            launch,
            pictures: Vec::new(),
            connection_art: Rc::new(Art::new(
                &PhysicalLayout::from_json(layouts::CORNE, None).expect("the built-in Corne layout is valid"),
                Part::Left,
            )),
            setup_half: None,
            connected: Vec::new(),
            source: Source::Computer,
            address,
            gallery,
            _shape_subscription: shape_subscription,
            _gallery_keys: gallery_keys,
            cloning: false,
            open_after_clone: false,
            clone_error: None,
            preview: None,
            firmware: None,
            catalog: KeycodeCatalog::bundled(),
            _scan: Some(scan),
            _device: None,
            _poll: poll,
            _layout: None,
            _clone: None,
            _subscription: subscription,
        }
    }

    pub fn selected_layout(&self) -> Option<PhysicalLayout> {
        self.preview.as_ref().filter(|p| p.manually_chosen).map(|p| p.layout.clone())
    }

    /// The download the tools step started, for the editor to carry on with.
    pub fn take_firmware(&mut self, keymap: &Path) -> Option<Firmware> {
        let same = self.firmware.as_ref().is_some_and(|(of, _)| of == keymap);
        if same { self.firmware.take().map(|(_, firmware)| firmware) } else { None }
    }

    /// Return keyboard input to the current setup or chooser page.
    pub fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Step(Step::Gallery)) {
            self.gallery.search.update(cx, |s, cx| s.focus(window, cx));
        } else if matches!(self.page, Page::Step(Step::Keymap)) && self.source == Source::GitHub {
            self.address.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn chosen_path(&self) -> Option<PathBuf> {
        self.keyboards.get(self.selected).map(|k| k.keymap.clone())
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.message = None;
        self.page = page;
        self.open_after_clone = false;
        self.focus_page(window, cx);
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
        if connected != self.connected {
            self.connected = connected;
            cx.notify();
        }
    }

    fn open_from_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._device.is_some() {
            return;
        }
        self.step(Step::Device, window, cx);
        self.look_for_keyboard(cx);
        self._device = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async { zmk_firmware::studio::read() }).await;
            this.update_in(cx, |this, _, cx| {
                this._device = None;
                if matches!(this.page, Page::Step(Step::Device)) {
                    match result.map_err(|error| error.message).and_then(device::save) {
                        Ok(keymap) => cx.emit(WelcomeEvent::Open { keymap, setup: false, tour: false }),
                        Err(error) => this.message = Some(error),
                    }
                    cx.notify();
                }
            }).ok();
        }));
    }

    /// Enter, or the green button.
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page.clone() {
            Page::Choose => self.continue_selected(window, cx),
            Page::Setup { keymap, .. } => cx.emit(WelcomeEvent::Open { keymap, setup: true, tour: false }),
            Page::Step(Step::Plug) => self.step(Step::Keymap, window, cx),
            Page::Step(Step::Device) => self.open_from_device(window, cx),
            Page::Step(Step::Keymap) => match self.source {
                Source::Computer if self.address.read(cx).value().trim().is_empty() && self.chosen_path().is_some() => {
                    self.continue_selected(window, cx);
                }
                Source::Computer => self.submit_address(window, cx),
                Source::GitHub => self.submit_address(window, cx),
            },
            Page::Step(Step::Gallery) => self.confirm_shape(window, cx),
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
            Page::Step(Step::Plug) | Page::Choose => {
                if self.switching {
                    cx.emit(WelcomeEvent::Cancel);
                }
            }
            Page::Step(Step::Device) => {
                self._device = None;
                self.step(Step::Plug, window, cx);
            }
            Page::Step(Step::Shape | Step::Keymap) => self.step(Step::Plug, window, cx),
            Page::Step(Step::Gallery | Step::Tools) => self.step(Step::Shape, window, cx),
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
        self.preview = Some(Preview { fallback_grid: loaded.fallback_grid, manually_chosen: false, keymap: loaded.keymap, layout: loaded.layout, name });
        self._layout = loaded.upgrade.map(|upgrade| {
            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_executor()
                    .spawn(async move {
                        layouts::fetch(&upgrade.request, &upgrade.wanted, &layouts::Cache::standard())
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if let (Some(layout), Some(preview)) = (found, &mut this.preview) {
                        preview.fallback_grid = false;
                        preview.layout = layout;
                    }
                    this._layout = None;
                    cx.notify();
                }).ok();
            })
        });
        self.step(Step::Shape, window, cx);
    }

    /// "No, that's not my keyboard": pick its layout file.
    fn choose_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keymap) = self.chosen_path().filter(|_| self.preview.is_some()) else { return };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use This Layout".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(file) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| {
                if this.chosen_path().as_ref() != Some(&keymap) {
                    return;
                }
                if let Err(message) = this.use_layout(file, window, cx) {
                    this.message = Some(message);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn use_layout(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let preview = self.preview.as_ref().ok_or("Choose a keymap first.")?;
        let keys = preview.keymap.layers().first().ok_or("The keymap has no layers.")?.bindings.len();
        let keymap = self.chosen_path().and_then(|path| path.canonicalize().ok()).ok_or("The keymap file is unavailable.")?;
        let layout = shell::layout_from(&file, keys)
            .ok_or_else(|| format!("{} has no layout with {keys} keys.", file.display()))?;
        let file = file.canonicalize().unwrap_or(file);
        Settings::update(|s| {
            s.layouts.insert(keymap, crate::settings::LayoutChoice::File(file));
        });
        self._layout = None;
        if let Some(preview) = &mut self.preview {
            preview.layout = layout;
            preview.manually_chosen = true;
            preview.fallback_grid = false;
        }
        self.step(Step::Shape, window, cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn assistant_choose_path(
        &mut self,
        target: PathTarget,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !path.is_absolute() {
            return Err("Supply an absolute path.".into());
        }
        if self.cloning {
            return Err("Wait for the keyboard download to finish.".into());
        }
        match target {
            PathTarget::Keymap if matches!(self.page, Page::Choose | Page::Step(Step::Keymap)) => {
                self.open_path(path, window, cx)
            }
            PathTarget::Layout if matches!(self.page, Page::Step(Step::Gallery)) => {
                self.use_layout(path, window, cx)
            }
            PathTarget::Keymap => Err("Open the keyboard chooser or the keymap step first.".into()),
            PathTarget::Layout => Err("Open the layout gallery first.".into()),
        }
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
            this.update_in(cx, |this, window, cx| {
                if let Err(message) = this.open_path(path, window, cx) {
                    this.message = Some(message);
                    cx.notify();
                }
            }).ok();
        })
        .detach();
    }

    /// A file or folder from the picker.
    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(keymap) = discover::keymap_for(&path) {
            self.choose(keymap, window, cx);
            return Ok(());
        }
        if !path.is_dir() {
            return Err(format!("Couldn't open {}. Choose a folder or a .keymap file.", tilde(&path)));
        }
        self.set_source(Source::Computer, window, cx);
        self.message = None;
        self.scanning = true;
        self._scan = Some(cx.spawn_in(window, async move |this, cx| {
            let folder = path.clone();
            let found = cx.background_executor().spawn(async move { discover::find_keyboards(&[folder]) }).await;
            this.update_in(cx, |this, window, cx| {
                this.scanning = false;
                if matches!(this.page, Page::Choose | Page::Step(Step::Keymap)) {
                    match found.as_slice() {
                        [] => this.message = Some(format!("No keyboard configs found in {}.", tilde(&path))),
                        [keyboard] => this.choose(keyboard.keymap.clone(), window, cx),
                        _ => {
                            this.pictures = vec![None; found.len()];
                            this.keyboards = found;
                            this.selected = 0;
                            this.address.update(cx, |input, cx| input.set_value("", window, cx));
                            window.focus(&this.focus, cx);
                        }
                    }
                    cx.notify();
                }
            }).ok();
        }));
        cx.notify();
        Ok(())
    }

    fn submit_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.address.read(cx).value().to_string();
        let value = value.trim();
        if value.is_empty() {
            self.browse(window, cx);
            return;
        }
        let path = value.strip_prefix("~/")
            .and_then(|rest| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(rest)))
            .unwrap_or_else(|| PathBuf::from(value));
        if path.is_absolute() || value.starts_with('.') || path.exists() {
            self.set_source(Source::Computer, window, cx);
            if let Err(message) = self.open_path(path, window, cx) {
                self.message = Some(message);
                cx.notify();
            }
        } else {
            self.set_source(Source::GitHub, window, cx);
            self.fetch(window, cx);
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
        self.open_after_clone = true;
        self.clone_error = None;
        cx.notify();
        self._clone = Some(cx.spawn_in(window, async move |this, cx| {
            let folder = into.clone();
            let result = cx.background_executor().spawn(async move { github::clone(&url, &folder) }).await;
            this.update_in(cx, |this, window, cx| {
                this.cloning = false;
                if !std::mem::take(&mut this.open_after_clone) {
                    cx.notify();
                    return;
                }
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
        if matches!(self.page, Page::Step(Step::Gallery)) {
            return;
        }
        // The address field takes its own keys; Esc leaves it.
        if self.address.read(cx).focus_handle(cx).contains_focused(window, cx) {
            if key == "escape" {
                window.focus(&self.focus, cx);
                cx.notify();
            }
            return;
        }
        if m.modified() && !(tui::has_command_modifier(m) && key == "o") {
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
            "s" if matches!(self.page, Page::Step(Step::Plug)) => return self.go(Page::Choose, window, cx),
            "n" if matches!(self.page, Page::Step(Step::Shape)) => return self.open_gallery(window, cx),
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
        if self.source != source {
            self.open_after_clone = false;
        }
        self.source = source;
        match source {
            Source::GitHub => self.address.update(cx, |s, cx| s.focus(window, cx)),
            Source::Computer => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    pub(crate) fn assistant_context(&self, cx: &App) -> serde_json::Value {
        if self.splash_frame.is_some() {
            return json!({ "screen": "splash" });
        }
        let page = match &self.page {
            Page::Choose => json!({ "name": "choose" }),
            Page::Setup { keymap, update } => json!({ "name": "setup", "keymap": keymap, "update": update }),
            Page::Step(Step::Gallery) => self.gallery_debug_state(cx),
            Page::Step(step) => json!({ "name": step.name() }),
        };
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
                "source": if self.source == Source::GitHub { "github" } else { "computer" },
                "cloning": self.cloning,
                "clone_error": self.clone_error,
                "looking_up_layout": self._layout.is_some(),
                "preview": self.preview.as_ref().map(|preview| json!({
                    "name": preview.name, "layout": preview.layout.name,
                    "key_count": preview.layout.keys.len(),
                    "fallback_layout": preview.fallback_grid,
                    "manually_chosen": preview.manually_chosen,
                })),
                "firmware": self.firmware.as_ref().map(|(_, firmware)| firmware.debug()),
        })
    }

    fn write_debug_state(&self, window: &Window, cx: &App) {
        if let Some(writer) = &self.debug_state {
            writer.write_value(window.bounds(), self.assistant_context(cx));
        }
    }

    // --- drawing -------------------------------------------------------------

    /// The green button.
    fn primary(&self, label: impl Into<SharedString>, cx: &mut Context<Self>) -> Button {
        tui::button("next")
            .primary()
            .label(label.into())
            .on_click(cx.listener(|this, _, window, cx| this.next(window, cx)))
    }

    fn back_button(&self, cx: &mut Context<Self>) -> Button {
        tui::button("back")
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
                    if cfg!(target_os = "macos") { "No keymap selected." } else { "No keymap found on this computer." },
                )
                .into_any_element();
        }
        let rows = self.keyboards.iter().enumerate().map(|(ix, k)| {
            let selected = ix == self.selected;
            let picture = self.pictures.get(ix).and_then(|p| p.clone());
            h_flex()
                .id(("keyboard", ix))
                .role(Role::Button)
                .aria_label(k.name.clone())
                .aria_selected(selected)
                .test_support()
                .w_full()
                .flex_none()
                .gap(px(12.))
                .px(px(10.))
                .py(px(6.))
                .items_center()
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
                                .child(div().text_xs().text_color(color(theme::TEXT_DIM)).child(k.board.clone())),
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
            .flex_wrap()
            .gap(px(10.))
            .pt(px(8.))
            .child(self.primary("Open ⏎", cx).disabled(self.keyboards.is_empty()))
            .child(
                tui::button("browse")
                    .ghost()
                    .label("o · other folder…")
                    .tooltip("Choose a zmk-config folder or a .keymap file")
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            )
            .child(
                tui::button("setup")
                    .ghost()
                    .label("Set up step by step")
                    .on_click(cx.listener(|this, _, window, cx| this.step(Step::Plug, window, cx))),
            )
            .child(div().flex_1())
            .when(self.switching, |d| {
                d.child(
                    tui::button("cancel")
                        .ghost()
                        .label("esc · cancel")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::Cancel))),
                )
            });
        let body = v_flex()
            .w_full()
            .p_4()
            .gap_2()
            .child(self.keyboard_rows(cx))
            .when_some(self.message.clone(), |d, m| d.child(div().text_sm().text_color(color(theme::RED)).child(m)))
            .child(buttons);
        centered(pane("Open a keymap", theme::GREEN, body).w(rems(45.)).max_w(relative(0.96)))
    }

    fn render_download(&self, keymap: PathBuf, update: bool, cx: &mut Context<Self>) -> AnyElement {
        let (title, text) = if update {
            (
                "Update the build tools",
                "Your keyboard needs updated tools. You can edit while they download.",
            )
        } else {
            (
                "Get ready to update your keyboard",
                "Download the tools once to build firmware for your keyboard. You can edit while they download.",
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
            .gap_4()
            .p_6()
            .children(visual)
            .child(tui::page_heading(title).text_center())
            .child(div().text_sm().text_color(color(theme::TEXT_SOFT)).text_center().child(text))
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(self.back_button(cx))
                    .child(tui::button("not-now").ghost().label("Not now").on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.emit(WelcomeEvent::Open { keymap: later.clone(), setup: false, tour: false })
                        },
                    )))
                    .child(self.primary(if update { "Update ⏎" } else { "Download (3 GB) ⏎" }, cx)),
            );
        centered(pane("Build tools", theme::PURPLE, body).w(rems(37.5)).max_w(relative(0.96)))
    }

    /// One step: its title, a sentence, what it asks, and back / continue.
    fn render_step(&self, step: Step, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (title, (content, buttons)) = match step {
            Step::Plug => ("Do you have your keyboard config?", self.plug_step(cx)),
            Step::Device => ("Connect your keyboard", self.device_step(cx)),
            Step::Keymap => ("Open your keyboard config", self.keymap_step(cx)),
            Step::Shape => ("Does this look like your keyboard?", self.shape_step(cx)),
            Step::Gallery => return self.render_gallery(window, cx),
            Step::Tools => ("Build tools", self.tools_step(cx)),
        };
        let body = v_flex()
            .id("setup-content")
            .w_full()
            .p_6()
            .gap_4()
            .child(tui::page_heading(title))
            .child(div().w_full().when(step == Step::Shape && self.preview.is_some(), |d| d.h(px(240.))).child(content))
            .when_some(self.message.clone(), |d, m| {
                d.child(div().text_sm().text_color(color(theme::RED)).child(m))
            })
            .when(matches!(step, Step::Plug | Step::Keymap), |d| d
                .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(color(theme::BG_HIGHLIGHT)))
                .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let [path] = paths.paths() else {
                    this.message = Some("Drop one folder or keymap at a time.".into());
                    cx.notify();
                    return;
                };
                this.step(Step::Keymap, window, cx);
                this.set_source(Source::Computer, window, cx);
                if let Err(message) = this.open_path(path.clone(), window, cx) {
                    this.message = Some(message);
                    cx.notify();
                }
            })))
            .child(buttons);
        centered(pane(format!("Setup · {} of 3", step.number()), theme::GREEN, body)
            .w(rems(42.5)).max_w(relative(0.96)))
    }

    fn plug_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let content = tui::screen_text("A config can be a folder on your computer, a .keymap file, or a GitHub repository.");
        let buttons = h_flex().flex_wrap().gap_3()
            .when(self.switching, |row| row.child(tui::button("cancel").ghost().label("Cancel")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::Cancel)))))
            .child(div().flex_1())
            .child(tui::button("keyboard-only").label("I just have the keyboard")
                .on_click(cx.listener(|this, _, window, cx| this.open_from_device(window, cx))))
            .child(self.primary("I have a config", cx));
        (content.into_any_element(), buttons)
    }

    fn device_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let found = !self.connected.is_empty();
        let content = v_flex()
            .items_center()
            .gap(px(14.))
            .child(div().w(px(250.)).max_w_full().h(px(134.))
                .child(illustration::connection_picture(self.connection_art.clone(), found)))
            .child(div().w_full().text_color(color(theme::TEXT_SOFT)).child(tui::screen_text(
                "Use a USB data cable. For a split keyboard, connect the main half."
            )))
            .when(self._device.is_some(), |d| d.child(h_flex().gap_2().items_center()
                .child(Spinner::new().xsmall()).child("Connecting…")));
        let buttons = h_flex().flex_wrap().gap(px(8.))
            .child(self.back_button(cx))
            .child(div().flex_1())
            .child(tui::button("device-use-config").ghost().label("Open a config")
                .on_click(cx.listener(|this, _, window, cx| {
                    this._device = None;
                    this.step(Step::Keymap, window, cx);
                })))
            .child(self.primary("Try again", cx).disabled(self._device.is_some()));
        (content.into_any_element(), buttons)
    }

    fn keymap_step(&self, cx: &mut Context<Self>) -> (AnyElement, Div) {
        let choice = |id: &'static str, source: Source, name: &'static str| {
            let on = self.source == source;
            h_flex()
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .aria_selected(on)
                .test_support()
                .flex_1()
                .min_w_0()
                .px(px(16.))
                .py(px(10.))
                .gap(px(10.))
                .border_1()
                .cursor_pointer()
                .border_color(color(theme::BORDER))
                .child(svg()
                    .path(match source {
                        Source::Computer => "icons/folder-open.svg",
                        Source::GitHub => "icons/cloud-download.svg",
                    })
                    .size(px(32.)).flex_none()
                    .text_color(color(if on { theme::GREEN } else { theme::TEXT_SOFT })))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color(if on { theme::GREEN } else { theme::TEXT }))
                        .child(format!("{} {name}", if on { "●" } else { "○" })),
                )
        };
        let choices = h_flex()
            .w_full()
            .max_w(px(760.))
            .gap(px(10.))
            .items_stretch()
            .child(
                choice("computer", Source::Computer, "On this computer")
                    .on_click(cx.listener(|this, _, window, cx| this.set_source(Source::Computer, window, cx))),
            )
            .child(
                choice("github", Source::GitHub, "On GitHub")
                    .on_click(cx.listener(|this, _, window, cx| this.set_source(Source::GitHub, window, cx))),
            );
        let below = match self.source {
            Source::Computer => v_flex()
                .w_full()
                .max_w(px(760.))
                .gap(px(6.))
                .child(tui::input(&self.address).id("config-address").aria_label("Folder path or GitHub URL"))
                .child(div().text_sm().text_color(color(theme::TEXT_DIM)).child("Drop a folder or .keymap file here, or paste its path or GitHub URL."))
                .when(self.scanning || !self.keyboards.is_empty(), |d| d.child(self.keyboard_rows(cx)))
                .child(
                    h_flex().child(
                        tui::button("browse")
                            .ghost()
                            .label("Browse files…")
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    ),
                )
                .into_any_element(),
            Source::GitHub => v_flex()
                .w_full()
                .max_w(px(760.))
                .gap(px(8.))
                .child(tui::input(&self.address).id("github-address").aria_label("GitHub repository"))
                .child(
                    div()
                        .text_sm()
                        .text_color(color(theme::TEXT_DIM))
                        .child("Paste the GitHub address to download a copy to your home folder."),
                )
                .when(self.cloning, |d| {
                    d.child(h_flex().gap_2().text_sm().child(Spinner::new().xsmall()).child("Downloading the repository…"))
                })
                .when_some(self.clone_error.clone(), |d, e| {
                    d.child(div().text_sm().text_color(color(theme::RED)).child(e))
                })
                .into_any_element(),
        };
        let content = v_flex().w_full().gap(px(14.)).child(choices).child(below);
        let (label, disabled) = match self.source {
            Source::Computer => ("Open ⏎", false),
            Source::GitHub => ("Get it ⏎", self.cloning),
        };
        let buttons = h_flex()
            .flex_wrap()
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
                let about = if self._layout.is_some() {
                    format!("Looking up the layout for {}…", preview.name)
                } else if preview.fallback_grid {
                    format!("Showing {keys} keys in a grid. Choose another shape if you know your layout.")
                } else if layout.keys.len() != keys {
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
            None => return (Spinner::new().xsmall().into_any_element(), h_flex().child(self.back_button(cx))),
        };
        let buttons = h_flex()
            .flex_wrap()
            .gap(px(10.))
            .child(self.back_button(cx))
            .child(tui::button("other-keymap").ghost().label("Other key settings…")
                .on_click(cx.listener(|this, _, window, cx| this.step(Step::Keymap, window, cx))))
            .child(div().flex_1())
            .child(
                tui::button("other-layout")
                    .ghost()
                    .label("n · choose another shape…")
                    .on_click(cx.listener(|this, _, window, cx| this.open_gallery(window, cx))),
            )
            .child(self.primary(if self.preview.as_ref().is_some_and(|p| p.fallback_grid) { "Use grid ⏎" } else { "Yes, that's it ⏎" }, cx));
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
        let mut list = v_flex().w_full();
        // The download offer, or trying a failed one again.
        let mut offer: Option<&'static str> = None;
        let continue_label;
        let state = self.firmware.as_ref().map(|(_, f)| (f.setup.clone(), f.readiness.clone()));
        match (readiness, state) {
            (None, _) => {
                list = list.child(line(
                    "○",
                    theme::AMBER,
                    "You can edit and save this keymap. Sending it to a keyboard requires a zmk-config folder."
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
                    .child(
                        div()
                            .pt(px(6.))
                            .text_sm()
                            .text_color(color(theme::TEXT_DIM))
                            .child("The download can finish while you edit."),
                    );
                continue_label = "Open editor ⏎";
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
                    "Update the tools to build firmware for this keyboard."
                } else {
                    "Download the tools once to build firmware for this keyboard, or edit now and download later."
                };
                list = list.child(line("○", theme::AMBER, text.into()));
                offer = Some("Download tools (3 GB)");
                continue_label = "Later ⏎";
            }
        }
        let mut buttons = h_flex().flex_wrap().gap(px(10.)).child(self.back_button(cx)).child(div().flex_1());
        // Downloading 3 GB takes a deliberate click: Enter is "Later".
        buttons = match offer {
            Some(label) => buttons
                .child(
                    tui::button("later")
                        .ghost()
                        .label(continue_label)
                        .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
                )
                .child(
                    tui::button("download")
                        .primary()
                        .label(label)
                        .on_click(cx.listener(|this, _, _, cx| this.download(cx))),
                ),
            None => buttons.child(self.primary(continue_label, cx)),
        };
        let laptop = div().relative().w(px(110.)).h(px(90.))
            .child(svg().path("icons/laptop.svg").size_full().text_color(color(theme::TEXT_SOFT)))
            .child(div().absolute().top(px(27.)).left(px(44.)).child(
                svg().path("icons/arrow-down-to-line.svg").size(px(22.)).text_color(color(theme::CYAN))
            ));
        let content = v_flex().items_center().gap(px(12.)).child(laptop).child(list);
        (content.into_any_element(), buttons)
    }

    fn render_hints(&self) -> Div {
        let hints: &[(&str, &str)] = match &self.page {
            Page::Choose => &[("↑ ↓", "choose"), ("enter", "open"), ("o", "other folder")],
            Page::Setup { .. } => &[("enter", "download"), ("esc", "back")],
            Page::Step(_) => &[],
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
        self.write_debug_state(window, cx);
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
                .child(TitleBar::new().h(STATUS_HEIGHT))
                .child(splash::artwork(if cx.reduce_motion() { 0 } else { frame }))
                .child(h_flex().justify_end().p_2().child(
                    tui::button("skip-splash").ghost().label("Skip intro")
                        .on_click(cx.listener(|this, _, window, cx| this.dismiss_splash(window, cx))),
                ));
        }
        let (mode, note) = match &self.page {
            Page::Choose => (Mode::Welcome, "your keyboards".to_string()),
            Page::Setup { .. } => (Mode::Setup, "build tools".to_string()),
            Page::Step(_) => (Mode::Setup, String::new()),
        };
        let status = h_flex()
            .flex_1()
            .h_full()
            .pr(px(10.))
            .items_center()
            .child(tui::mode_badge(mode))
            .when(!note.is_empty(), |d| d.child(tui::segment(note, theme::TEXT_SOFT)));
        let page = match self.page.clone() {
            Page::Choose => self.render_choose(cx),
            Page::Setup { keymap, update } => self.render_download(keymap, update, cx),
            Page::Step(step) => self.render_step(step, window, cx),
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.on_key(event, window, cx)))
            .bg(color(theme::BG))
            .text_color(color(theme::TEXT))
            .child(TitleBar::new().h(STATUS_HEIGHT).when(!cfg!(target_os = "macos"), |bar| bar.pl_0()).child(status))
            .child(page)
            .when(!matches!(self.page, Page::Step(_)), |d| d.child(self.render_hints()))
    }
}
