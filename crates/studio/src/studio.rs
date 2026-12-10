//! The main window: the status line, the panes around the keyboard and the
//! hint bar. Keys work like vim: in normal mode they move and run, `enter`
//! edits the selected key and `:` types a command.

mod assistant;
mod configuration;
mod editor;
mod firmware_ui;
mod history;
mod key_editor;
mod panes;
mod repository;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keycodes::{KeycodeCatalog, Mods, keystroke_to_zmk};
use zmk_core::keymap::{Binding, Keymap};
use zmk_core::layout::PhysicalLayout;
use zmk_firmware::git::{self, InterruptedOperation};

use crate::debug_state::DebugStateWriter;
use crate::firmware::Firmware;
use crate::keyboard::{KeyLabel, KeyboardTransform, neighbor};
use crate::save::save_file;
use crate::theme::{self, color};
use crate::tui::{self, Mode};
use configuration::ConfigurationEditor;
use editor::Line;
use key_editor::Editor;

/// How many status lines the log keeps.
const LOG_LIMIT: usize = 200;

pub struct StudioOptions {
    pub path: PathBuf,
    pub keymap: Keymap,
    pub layout: PhysicalLayout,
    /// Shared with the welcome screen: one writer per file, so its
    /// "unchanged since the last write" check sees every screen.
    pub debug_state: Option<Rc<DebugStateWriter>>,
    pub initial_status: String,
    pub show_initial_status: bool,
    /// The layout is a stand-in: download the real one in the background.
    pub upgrade: Option<crate::shell::Upgrade>,
    /// Start the one-time build tools download right away.
    pub start_setup: bool,
    /// What the setup already made (its download may be running).
    pub firmware: Option<Firmware>,
    /// Show the first steps (after the setup).
    pub tour: bool,
}

pub enum StudioEvent {
    /// Ctrl+O (after saving or discarding edits): show the keyboard chooser.
    ChooseKeyboard,
    /// `:setup`: run the first-run setup again.
    Setup,
    /// Show the Assistant setup command.
    OpenAssistant,
    UpdateApp,
}

/// What follows the unsaved-changes prompt once edits are saved or discarded.
#[derive(Clone, Copy, PartialEq)]
enum AfterPrompt {
    Close,
    ChooseKeyboard,
    Setup,
}

/// One undo step: the source before an edit, and which key the edit changed.
struct UndoEntry {
    source: String,
    layer: usize,
    /// None: the step changed more than one key (a new layer, or the file
    /// changed on disk).
    key: Option<usize>,
}

/// What something else wrote to the file, and why it was not simply loaded.
struct Conflict {
    disk: String,
    /// It parses; otherwise the only choice is to keep the editor's version.
    readable: bool,
}

/// The answers of the unsaved-changes prompt shown when the window is closed.
#[derive(Clone, Copy)]
enum CloseChoice {
    Save,
    Discard,
    Cancel,
}

/// The first steps shown after the setup: what has been tried.
#[derive(Default)]
struct Tour {
    picked: bool,
    edited: bool,
    sent: bool,
}

pub struct Studio {
    path: PathBuf,
    file_name: String,
    /// "Corne", from the config repo; else the file name.
    keyboard_name: String,
    /// False while the keyboard chooser is shown over this keymap: its
    /// shortcuts must not fire then.
    active: bool,
    after_prompt: AfterPrompt,
    /// The drawing of the half that holds the keymap, for the update screen.
    art: Rc<crate::illustration::Art>,
    keymap: Keymap,
    saved_source: String,
    /// What the file was last seen to hold, when it differs from `saved_source`
    /// (something else wrote it) and has not been acted on yet.
    pending_disk: Option<String>,
    /// A version on disk that was not taken over: the user picks.
    conflict: Option<Conflict>,
    undo: Vec<UndoEntry>,
    /// Set once the user chose to close (after saving or discarding), so the
    /// close request that follows is not stopped again.
    closing: bool,
    layout: PhysicalLayout,
    catalog: Rc<KeycodeCatalog>,
    layer: usize,
    selected: Option<usize>,
    hovered: Option<usize>,
    capturing: bool,
    /// The key editor, when open.
    editor: Option<Editor>,
    configuration: Option<ConfigurationEditor>,
    search: Entity<InputState>,
    /// The `:` or `/` line, when open.
    line: Option<Line>,
    command: Entity<InputState>,
    typing_test: Entity<TextareaState>,
    status: String,
    /// Past status lines, with the time of each.
    log: Vec<(String, String)>,
    tour: Option<Tour>,
    /// A keyboard is on USB (checked every few seconds).
    plugged: bool,
    focus: FocusHandle,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    debug_state: Option<Rc<DebugStateWriter>>,
    fw: Firmware,
    repository: Option<PathBuf>,
    history_github: Option<(String, String)>,
    git_operation: Option<InterruptedOperation>,
    git_details_copied: bool,
    history_open: bool,
    history_focus: FocusHandle,
    history_scroll: ScrollHandle,
    history: Vec<history::HistoryRow>,
    history_selected: usize,
    history_diff: Vec<String>,
    _poll: Task<()>,
    _layout_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Which part of the keyboard the build target is, for the drawings.
fn art_part(fw: &Firmware) -> crate::illustration::Part {
    crate::illustration::Part::of_target(fw.target_name())
}

impl Studio {
    pub fn new(options: StudioOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let command = cx.new(|cx| InputState::new(window, cx));
        let typing_test = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("here you can try typing :3")
        });
        let focus = cx.focus_handle();
        let history_focus = cx.focus_handle();

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(&search, window, |this, state, event, _, cx| {
            if let InputEvent::Change = event {
                let query = state.read(cx).value().to_string();
                this.editor_query_changed(&query, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&command, window, |this, state, event, _, cx| {
            if let InputEvent::Change = event {
                let text = state.read(cx).value().to_string();
                this.line_changed(&text, cx);
            }
        }));
        subscriptions.push(cx.subscribe(&typing_test, |_, _, event, cx| {
            if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                cx.notify();
            }
        }));
        // Global shortcuts, the vim keys and press-to-assign. Interceptors run
        // before key bindings, so this works even while an Input (which binds
        // ctrl-z, up, down, escape itself) has focus.
        let weak = cx.entity().downgrade();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let Some(view) = weak.upgrade() else { return };
            let handled = view.update(cx, |this, cx| this.handle_keystroke(&event.keystroke, window, cx));
            if handled {
                cx.stop_propagation();
            }
        }));
        // Window moves do not re-render by themselves; the debug state reports the bounds.
        subscriptions.push(cx.observe_window_bounds(window, |_, _, cx| cx.notify()));
        // Closing the window (window manager close button, Alt+F4) with
        // unsaved edits asks first instead of losing them.
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.should_close(window, cx)).unwrap_or(true)
        });

        let catalog = Rc::new(KeycodeCatalog::bundled());
        let file_name = options
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| options.path.display().to_string());
        let saved_source = options.keymap.source().to_string();
        window.focus(&focus, cx);
        let mut fw = options.firmware.unwrap_or_else(|| Firmware::new(&options.path));
        let repository = git::work_tree(&options.path);
        let git_operation = repository.as_deref().and_then(|repo| git::interrupted_operation(repo).ok().flatten());
        if git_operation.is_none() && options.start_setup && fw.available() && fw.readiness != zmk_firmware::toolchain::Readiness::Ready {
            fw.setup_and_build(saved_source.clone(), None);
        }
        let art = Rc::new(crate::illustration::Art::new(&options.layout, art_part(&fw)));
        // A stand-in layout is replaced by the real one once it is downloaded.
        let layout_task = options.upgrade.map(|upgrade| {
            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_executor()
                    .spawn(async move {
                        crate::layouts::fetch(&upgrade.request, &upgrade.wanted, &crate::layouts::Cache::standard())
                    })
                    .await;
                if let Some(layout) = found {
                    this.update(cx, |this, cx| this.set_layout(layout, cx)).ok();
                }
            })
        });
        let keyboard_name =
            crate::discover::keyboard(&options.path).map(|k| k.name).unwrap_or_else(|| file_name.clone());
        // Background builds and flashes report through `Firmware::poll`.
        let poll = cx.spawn(async move |this, cx| {
            let mut ticks = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let poll = this.update(cx, |this, cx| {
                    if ticks % 14 == 0 {
                        this.refresh_git_operation(cx);
                        this.poll_usb(cx);
                    }
                    this.poll_disk(cx);
                    this.poll_firmware(cx);
                });
                ticks = ticks.wrapping_add(1);
                if poll.is_err() {
                    break;
                }
            }
        });

        let mut studio = Studio {
            path: options.path,
            file_name,
            keyboard_name,
            active: true,
            after_prompt: AfterPrompt::Close,
            art,
            keymap: options.keymap,
            saved_source,
            pending_disk: None,
            conflict: None,
            undo: Vec::new(),
            closing: false,
            layout: options.layout,
            catalog,
            layer: 0,
            selected: None,
            hovered: None,
            capturing: false,
            editor: None,
            configuration: None,
            search,
            line: None,
            command,
            typing_test,
            status: if options.show_initial_status { options.initial_status.clone() } else { String::new() },
            log: vec![(activity_time(), options.initial_status)],
            tour: options.tour.then(Tour::default),
            plugged: false,
            focus,
            canvas_bounds: Rc::new(Cell::new(None)),
            debug_state: options.debug_state,
            fw,
            repository,
            history_github: None,
            git_operation,
            git_details_copied: false,
            history_open: false,
            history_focus,
            history_scroll: ScrollHandle::new(),
            history: Vec::new(),
            history_selected: 0,
            history_diff: Vec::new(),
            _poll: poll,
            _layout_task: layout_task,
            _subscriptions: subscriptions,
        };
        if studio.git_operation.is_some() {
            studio.open_history();
        }
        studio
    }

    /// The keyboard's real layout arrived (downloaded in the background):
    /// draw it instead of the stand-in. Key numbers mean something else now,
    /// so the selection is dropped.
    fn set_layout(&mut self, layout: PhysicalLayout, cx: &mut Context<Self>) {
        self.art = Rc::new(crate::illustration::Art::new(&layout, art_part(&self.fw)));
        self.status = format!("Loaded the keyboard's layout ({})", layout.name);
        self.layout = layout;
        self.selected = None;
        self.hovered = None;
        if self.configuration.is_none() {
            self.editor = None;
        }
        cx.notify();
    }

    /// See `active`. Back from the chooser, focus returns to the keymap.
    pub fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        if active {
            self.focus_editor(window, cx);
        } else {
            self.editor = None;
            self.configuration = None;
            self.line = None;
            self.capturing = false;
        }
        cx.notify();
    }

    /// Ctrl+O: switch to another keyboard (asking about unsaved edits first).
    fn choose_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_for(AfterPrompt::ChooseKeyboard, window, cx);
    }

    /// Go to another screen, once unsaved edits are dealt with.
    fn leave_for(&mut self, after: AfterPrompt, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty() {
            if !window.has_active_dialog(cx) {
                self.after_prompt = after;
                self.open_close_prompt(window, cx);
            }
            return;
        }
        match after {
            AfterPrompt::ChooseKeyboard => cx.emit(StudioEvent::ChooseKeyboard),
            AfterPrompt::Setup => cx.emit(StudioEvent::Setup),
            AfterPrompt::Close => self.request_close(window, cx),
        }
    }

    pub fn reserves_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.capturing || self.typing_test_focused(window, cx)
    }

    pub fn say(&mut self, status: String, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    /// Give the keys back to whatever is open: the key editor, the command
    /// line, else the keyboard.
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.capturing {
            window.focus(&self.focus, cx);
        } else if self.editor.is_some() {
            self.focus_key_editor(window, cx);
        } else if let Some(editor) = &self.configuration {
            editor.focus(window, cx);
        } else if self.line.is_some() {
            self.command.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn typing_test_focused(&self, window: &Window, cx: &App) -> bool {
        self.typing_test.read(cx).focus_handle(cx).is_focused(window)
    }

    fn mode(&self, window: &Window, cx: &App) -> Mode {
        if self.fw.flow {
            Mode::Flash
        } else if self.capturing {
            Mode::Capture
        } else if self.typing_test_focused(window, cx) {
            Mode::Test
        } else if self.editor.is_some() || self.configuration.is_some() {
            Mode::Edit
        } else {
            match self.line {
                Some(Line::Command { .. }) => Mode::Command,
                Some(Line::Find { .. }) => Mode::Find,
                None => Mode::Normal,
            }
        }
    }

    /// Show what something else (the assistant, a text editor) wrote to the
    /// keymap. It is acted on once two polls read the same text, so a file
    /// caught half written is left alone.
    fn poll_disk(&mut self, cx: &mut Context<Self>) {
        if self.git_operation.is_some() {
            return;
        }
        let Ok(disk) = std::fs::read_to_string(&self.path) else { return };
        if disk == self.saved_source {
            self.pending_disk = None;
            if self.conflict.take().is_some() {
                cx.notify();
            }
            return;
        }
        if self.conflict.as_ref().is_some_and(|c| c.disk == disk) {
            return;
        }
        if self.pending_disk.as_ref() != Some(&disk) {
            self.pending_disk = Some(disk);
            return;
        }
        if !self.repository_ready(cx) {
            return;
        }
        self.pending_disk = None;
        match Keymap::parse(&disk) {
            Err(err) => {
                self.status = format!("{} changed on disk but can't be read: {}", self.file_name, err.message);
                self.conflict = Some(Conflict { disk, readable: false });
            }
            Ok(_) if self.dirty() && self.keymap.source() != disk => {
                self.status = format!("{} changed on disk while you have unsaved changes", self.file_name);
                self.conflict = Some(Conflict { disk, readable: true });
            }
            Ok(keymap) => self.load_from_disk(keymap),
        }
        cx.notify();
    }

    /// Take the file's version. It counts as a save: committed, built, and
    /// undone with Ctrl+Z like any edit.
    fn load_from_disk(&mut self, keymap: Keymap) {
        let source = keymap.source().to_string();
        let message = firmware_ui::change_summary(&self.saved_source, &keymap);
        let before = self.keymap.source().to_string();
        if before != source {
            self.undo.push(UndoEntry { source: before, layer: self.layer, key: None });
        }
        self.keymap = keymap;
        self.layer = self.layer.min(self.keymap.layers().len().saturating_sub(1));
        self.conflict = None;
        self.record_saved(source, message, "Reloaded");
    }

    /// The banner's answer: `theirs` loads the file's version; otherwise the
    /// edits here are kept, to be saved over it.
    fn resolve_conflict(&mut self, theirs: bool, cx: &mut Context<Self>) {
        let Some(Conflict { disk, .. }) = self.conflict.take() else { return };
        if theirs {
            if let Ok(keymap) = Keymap::parse(&disk) {
                self.load_from_disk(keymap);
            }
        } else {
            self.saved_source = disk;
            self.status = "Keeping your changes: Save writes them over the file".into();
        }
        cx.notify();
    }

    fn poll_usb(&mut self, cx: &mut Context<Self>) {
        let plugged = zmk_firmware::usb::plugged_in(&self.fw.usb_ids());
        if plugged != self.plugged {
            self.plugged = plugged;
            cx.notify();
        }
    }

    pub fn dirty(&self) -> bool {
        self.keymap.source() != self.saved_source
    }

    fn key_count(&self) -> usize {
        self.layout.keys.len()
    }

    fn current_binding(&self) -> Option<&Binding> {
        self.keymap.binding(self.layer, self.selected?)
    }

    fn layer_names(&self) -> Vec<String> {
        self.keymap.layers().iter().map(|l| l.title().to_string()).collect()
    }

    fn layer_name(&self) -> String {
        self.keymap.layers().get(self.layer).map(|l| l.title().to_string()).unwrap_or_default()
    }

    fn select_key(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        self.editor = None;
        self.capturing = false;
        if let Some(tour) = &mut self.tour {
            tour.picked = true;
        }
        cx.notify();
    }

    /// `h j k l`: to the next key in `direction`; from nowhere, to the first.
    fn move_selection(&mut self, direction: (f32, f32), cx: &mut Context<Self>) {
        match self.selected {
            Some(from) => {
                if let Some(to) = neighbor(&self.layout, from, direction) {
                    self.select_key(to, cx);
                }
            }
            None if self.key_count() > 0 => self.select_key(0, cx),
            None => {}
        }
    }

    /// Replace the selected key's binding. Returns whether it was applied.
    fn assign(&mut self, binding: &Binding, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.selected else {
            self.status = "Select a key first".into();
            cx.notify();
            return false;
        };
        let before = self.keymap.source().to_string();
        let result = self.keymap.set_binding(self.layer, index, binding);
        let applied = match result {
            Ok(()) => {
                if self.keymap.source() != before {
                    self.undo.push(UndoEntry { source: before, layer: self.layer, key: Some(index) });
                    self.status = format!("Key {index}: {}", binding.to_source());
                    if let Some(tour) = &mut self.tour {
                        tour.edited = true;
                    }
                } else {
                    self.status = format!("Key {index} is already {}", binding.to_source());
                }
                true
            }
            Err(err) => {
                self.status = err.message;
                false
            }
        };
        cx.notify();
        applied
    }

    fn assign_kp(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        match Binding::parse(&format!("&kp {name}")) {
            Ok(binding) => self.assign(&binding, cx),
            Err(err) => {
                self.status = err.message;
                cx.notify();
                false
            }
        }
    }

    /// `:layer new` and `:layer rename`: change the keymap's layers, as one
    /// undo step.
    fn change_layers(
        &mut self,
        change: impl FnOnce(&mut Keymap) -> Result<(), zmk_core::keymap::KeymapError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.keymap.source().to_string();
        let changed = match change(&mut self.keymap) {
            Ok(()) => {
                if self.keymap.source() != before {
                    self.undo.push(UndoEntry { source: before, layer: self.layer, key: None });
                }
                true
            }
            Err(err) => {
                self.status = err.message;
                false
            }
        };
        cx.notify();
        changed
    }

    fn start_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            self.status = "Select a key first".into();
        } else {
            self.capturing = true;
            self.line = None;
            self.status = "Press a key to assign it (Esc cancels)".into();
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn end_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing = false;
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// Restore the source before the last edit and show the key it changed.
    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.undo.pop() else {
            self.status = "Nothing to undo".into();
            cx.notify();
            return;
        };
        match Keymap::parse(&entry.source) {
            Ok(keymap) => {
                self.keymap = keymap;
                self.layer = entry.layer.min(self.keymap.layers().len().saturating_sub(1));
                self.editor = None;
                self.focus_editor(window, cx);
                if let Some(key) = entry.key {
                    self.select_key(key, cx);
                    let binding = self.current_binding().map(Binding::to_source).unwrap_or_default();
                    self.status = format!("Undid key {key} on {}: back to {binding}", self.layer_name());
                } else {
                    self.status = "Undone: save to keep this".into();
                }
            }
            Err(err) => self.status = format!("Undo failed: {}", err.message),
        }
        cx.notify();
    }

    /// Write the source back to the file (through a symlink, if it is one).
    /// Returns whether it was saved.
    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        self.save_with_message(None, cx)
    }

    /// Save, commit (with `message`, else a summary of the changed keys)
    /// and start a background build.
    fn save_with_message(&mut self, message: Option<String>, cx: &mut Context<Self>) -> bool {
        if !self.repository_ready(cx) {
            return false;
        }
        let source = self.keymap.source().to_string();
        let message = message.unwrap_or_else(|| firmware_ui::change_summary(&self.saved_source, &self.keymap));
        // Never write over a change made by something else without asking.
        if let Ok(disk) = std::fs::read_to_string(&self.path) {
            if disk != self.saved_source && disk != source {
                self.status = format!("Not saved: {} changed on disk", self.file_name);
                let readable = Keymap::parse(&disk).is_ok();
                self.conflict = Some(Conflict { disk, readable });
                cx.notify();
                return false;
            }
        }
        let saved = match save_file(&self.path, source.as_bytes()) {
            Ok(_) => {
                self.record_saved(source, message, "Saved");
                true
            }
            Err(err) => {
                self.status = format!("Could not save {}: {err}", self.path.display());
                false
            }
        };
        cx.notify();
        saved
    }

    /// The file now holds `source`: commit it and start a background build.
    fn record_saved(&mut self, source: String, message: String, verb: &str) {
        self.saved_source = source.clone();
        self.status = format!("{verb} {}", self.file_name);
        let commit = match self.fw.commit(&message) {
            Ok(Some(c)) => {
                self.history_selected = 0;
                self.status = format!("{verb} {} · committed {} \"{message}\"", self.file_name, c.short);
                Some(c.short)
            }
            Ok(None) => self.saved_commit(),
            Err(e) => {
                self.status = format!("{verb} {}, but committing it failed: {e}", self.file_name);
                None
            }
        };
        self.fw.saved(source, commit);
        if self.history_open {
            self.reload_history();
        }
    }

    /// The window is about to close. With unsaved edits, ask what to do
    /// instead (once: a second close request while asking changes nothing).
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.finish_configuration_first(cx) {
            return false;
        }
        if self.closing || !self.dirty() {
            return true;
        }
        if !window.has_active_dialog(cx) {
            self.after_prompt = AfterPrompt::Close;
            self.open_close_prompt(window, cx);
        }
        false
    }

    /// Close the window as the title bar's close button, Ctrl+W and Ctrl+Q
    /// do: through `should_close`, so unsaved edits are asked about first.
    pub(crate) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_close(window, cx) {
            self.closing = true;
            window.remove_window();
        }
    }

    fn open_close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing = false;
        self.line = None;
        self.status = format!("{} has unsaved changes", self.file_name);
        let title = format!("Save changes to {}?", self.file_name);
        let body = match self.after_prompt {
            AfterPrompt::Close => "Your changes will be lost if you close without saving them.",
            AfterPrompt::ChooseKeyboard | AfterPrompt::Setup => {
                "Your changes will be lost if you switch without saving them."
            }
        };
        let view = cx.entity().downgrade();
        tui::open_dialog(window, cx, move |dialog, _, _| {
            let choose = |id: &'static str, choice: CloseChoice| {
                let view = view.clone();
                tui::button(id).on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.close_choice(choice, window, cx)).ok();
                })
            };
            let on_close = view.clone();
            dialog
                .title(tui::screen_text(title.clone()))
                .child(tui::screen_text(body))
                .on_close(move |_, window, cx| {
                    on_close.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                })
                .footer(
                    DialogFooter::new()
                        .child(choose("close-cancel", CloseChoice::Cancel).label("Cancel"))
                        .child(choose("close-discard", CloseChoice::Discard).danger().label("Don't Save"))
                        .child(choose("close-save", CloseChoice::Save).primary().label("Save")),
                )
        });
        cx.notify();
    }

    /// Leave this keymap, after the prompt: close the window, or show the
    /// keyboard chooser or the setup.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.after_prompt {
            AfterPrompt::Close => {
                self.closing = true;
                window.remove_window();
            }
            AfterPrompt::ChooseKeyboard => {
                window.close_dialog(cx);
                cx.emit(StudioEvent::ChooseKeyboard);
            }
            AfterPrompt::Setup => {
                window.close_dialog(cx);
                cx.emit(StudioEvent::Setup);
            }
        }
    }

    fn close_choice(&mut self, choice: CloseChoice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            CloseChoice::Save if self.save(cx) => self.leave(window, cx),
            // The save failed; its error is in the status line.
            CloseChoice::Save => window.close_dialog(cx),
            CloseChoice::Discard => self.leave(window, cx),
            CloseChoice::Cancel => {
                self.status = "Close cancelled".into();
                window.close_dialog(cx);
                self.focus_editor(window, cx);
            }
        }
        cx.notify();
    }

    fn select_layer(&mut self, layer: usize, cx: &mut Context<Self>) {
        if layer != self.layer && layer < self.keymap.layers().len() {
            self.layer = layer;
            self.editor = None;
            cx.notify();
        }
    }

    /// Keystrokes seen before any binding or input handler. Returns true when consumed.
    fn handle_keystroke(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = keystroke.modifiers;
        let key = keystroke.key.as_str();
        if std::env::var_os("STUDIO_TRACE_KEYS").is_some() {
            eprintln!("keystroke {keystroke:?} capturing={}", self.capturing);
        }
        // While a dialog (the unsaved-changes prompt) is open, it gets the
        // keys; while the keyboard chooser is shown, it does.
        if !self.active || window.has_active_dialog(cx) {
            return false;
        }
        if self.configuration.is_some() {
            return self.configuration_keystroke(keystroke, window, cx);
        }
        let command_only = tui::has_command_modifier(m) && !m.alt && !m.shift && !m.function;
        // The update screen is up: it takes the keys (closing the window
        // still works).
        if self.fw.flow {
            if command_only && (key == "w" || key == "q") {
                self.request_close(window, cx);
            } else if !m.modified() {
                self.sheet_keystroke(key, window, cx);
            }
            return true;
        }
        if self.capturing {
            if key == "escape" && !m.modified() {
                self.status = "Capture cancelled".into();
                self.end_capture(window, cx);
                return true;
            }
            let mods = Mods { ctrl: m.control, shift: m.shift, alt: m.alt, gui: m.platform };
            match keystroke_to_zmk(key, mods) {
                Some(param) => {
                    self.assign_kp(&param, cx);
                    self.end_capture(window, cx);
                }
                None => {
                    self.status = format!("No ZMK keycode for \"{}\"; press another key", keystroke.key);
                    cx.notify();
                }
            }
            return true;
        }

        if self.typing_test_focused(window, cx) {
            if key == "escape" && !m.modified() {
                self.focus_editor(window, cx);
                return true;
            }
            return false;
        }

        if command_only {
            match key {
                "s" => {
                    self.save(cx);
                }
                "u" => self.flash(window, cx),
                "h" => self.toggle_history(window, cx),
                "o" => self.choose_keyboard(window, cx),
                "z" => self.undo(window, cx),
                "k" => {
                    self.editor = None;
                    self.start_capture(window, cx);
                }
                "w" | "q" => self.request_close(window, cx),
                _ => return false,
            }
            return true;
        }

        if self.history_open && self.history_focus.is_focused(window) && !m.modified() {
            match key {
                "up" | "k" => self.move_history_selection(-1, cx),
                "down" | "j" => self.move_history_selection(1, cx),
                "escape" => self.toggle_history(window, cx),
                _ => return false,
            }
            return true;
        }
        if self.editor.is_some() {
            return self.editor_keystroke(keystroke, window, cx);
        }
        if self.line.is_some() {
            return self.line_keystroke(keystroke, window, cx);
        }
        // A tab-focused control uses Enter to activate itself.
        if key == "enter" && self.focus.contains_focused(window, cx) && !self.focus.is_focused(window) {
            return false;
        }
        self.normal_keystroke(keystroke, window, cx)
    }

    /// Normal mode: a bare key is a command.
    fn normal_keystroke(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let key = keystroke.key.as_str();
        let typed = keystroke.key_char.as_deref();
        if typed == Some(":") || key == ":" || (key == ";" && m.shift) {
            self.open_command("", window, cx);
        } else if typed == Some("?") || key == "?" || (key == "/" && m.shift) {
            self.open_help(window, cx);
        } else if m.shift {
            return false;
        } else {
            match key {
                "/" => self.open_find(window, cx),
                "enter" | "i" => self.open_editor(window, cx),
                "u" => self.undo(window, cx),
                "h" | "left" => self.move_selection((-1.0, 0.0), cx),
                "j" | "down" => self.move_selection((0.0, 1.0), cx),
                "k" | "up" => self.move_selection((0.0, -1.0), cx),
                "l" | "right" => self.move_selection((1.0, 0.0), cx),
                "escape" => {
                    if self.history_open {
                        self.toggle_history(window, cx);
                    } else if self.tour.is_some() {
                        self.tour = None;
                    } else {
                        self.selected = None;
                    }
                    cx.notify();
                }
                digit => match digit.parse::<usize>() {
                    Ok(layer) if digit.len() == 1 => self.select_layer(layer, cx),
                    _ => return false,
                },
            }
        }
        true
    }

    /// The name of what has the keys, for `--debug-state`.
    fn focus_name(&self, window: &Window, cx: &App) -> Option<&'static str> {
        if self.capturing {
            Some("capture")
        } else if self.typing_test_focused(window, cx) {
            Some("test")
        } else if self.search.read(cx).focus_handle(cx).contains_focused(window, cx) {
            Some("search")
        } else if self.command.read(cx).focus_handle(cx).contains_focused(window, cx) {
            Some("command")
        } else if self.history_focus.contains_focused(window, cx) {
            Some("history")
        } else if self.focus.is_focused(window) {
            Some("keyboard")
        } else {
            None
        }
    }

    fn key_at(&self, position: Point<Pixels>) -> Option<usize> {
        self.layout.hit_test(self.layout_position(position)?)
    }

    fn layout_position(&self, position: Point<Pixels>) -> Option<(f32, f32)> {
        let bounds = self.canvas_bounds.get()?;
        let t = KeyboardTransform::fit(bounds, self.layout.drawing_bounds());
        Some(t.to_units((position.x.as_f32(), position.y.as_f32())))
    }

    fn labels(&self) -> Vec<KeyLabel> {
        (0..self.key_count())
            .map(|i| KeyLabel::for_binding(self.keymap.binding(self.layer, i), &self.catalog))
            .collect()
    }

    /// Add the status line to the log, when it is a new one.
    fn record_status(&mut self) {
        if self.status.is_empty() || self.log.last().is_some_and(|(_, last)| *last == self.status) {
            return;
        }
        self.log.push((activity_time(), self.status.clone()));
        if self.log.len() > LOG_LIMIT {
            self.log.remove(0);
        }
    }

    fn render_conflict(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let readable = self.conflict.as_ref()?.readable;
        let message = if readable {
            "The file was changed outside this editor, and you have unsaved changes."
        } else {
            "The file was changed outside this editor into something it can't read."
        };
        let bar = h_flex()
            .flex_none()
            .w_full()
            .px(px(14.))
            .py(px(6.))
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(color(theme::AMBER))
            .bg(color(theme::SURFACE))
            .child(div().flex_1().text_sm().text_color(color(theme::AMBER)).child(message))
            .when(readable, |bar| {
                bar.child(
                    tui::button("conflict-theirs")
                        .compact()
                        .label("Load the file's version")
                        .on_click(cx.listener(|this, _, _, cx| this.resolve_conflict(true, cx))),
                )
            })
            .child(
                tui::button("conflict-mine")
                    .compact()
                    .label("Keep the editor's version")
                    .on_click(cx.listener(|this, _, _, cx| this.resolve_conflict(false, cx))),
            );
        Some(bar.into_any_element())
    }
}

impl EventEmitter<StudioEvent> for Studio {}

fn activity_time() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.record_status();
        let mode = self.mode(window, cx);
        let status_line = self.render_status_line(mode, cx);
        let conflict = if self.git_operation.is_none() { self.render_conflict(cx) } else { None };
        let left = self.render_left(cx);
        let keymap = self.render_keymap_pane(window, cx);
        let history = self.history_open.then(|| self.render_history(cx));
        let configuration = self.render_configuration(window, cx);
        let completions = if mode == Mode::Test { None } else { self.render_completions(cx) };
        let hints = self.render_hint_bar(mode, cx);
        let update = self.render_update_screen(cx);
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .key_context("KeymapStudio")
            .bg(color(theme::BG))
            .text_color(color(theme::TEXT))
            .child(status_line)
            .children(conflict)
            .child(
                // The update screen covers the workspace below the title bar.
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_stretch()
                    .gap_3()
                    .px_3()
                    .pb_2()
                    .pt_4()
                    .child(left)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_3()
                            .child(keymap)
                            .child(self.render_test_pane(mode)),
                    )
                    .children(history)
                    .children(completions)
                    .children(configuration)
                    .children(update),
            )
            .child(hints)
    }
}

