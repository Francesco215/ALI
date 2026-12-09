//! The main window: top bar, keyboard canvas, inspector and status line.

mod firmware_ui;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::component::Selectable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keycodes::{KeycodeCatalog, Mods, SearchHit, keystroke_to_zmk};
use zmk_core::keymap::{Binding, Keymap};
use zmk_core::layout::PhysicalLayout;

use crate::debug_state::{DebugStateWriter, UiSnapshot};
use crate::firmware::{Firmware, Side};
use zmk_firmware::git::Commit;
use crate::keyboard::{KeyLabel, KeyboardPaint, KeyboardTransform, paint_keyboard};
use crate::save::save_file;

/// How many keycode search results the inspector lists.
const RESULT_LIMIT: usize = 50;
/// Accent colour shared with the keyboard's selection ring.
const ACCENT: Hsla = Hsla { h: 205. / 360., s: 0.95, l: 0.62, a: 1.0 };
/// Width of the inspector panel.
const INSPECTOR_WIDTH: f32 = 360.0;

pub struct StudioOptions {
    pub path: PathBuf,
    pub keymap: Keymap,
    pub layout: PhysicalLayout,
    /// Shared with the welcome screen: one writer per file, so its
    /// "unchanged since the last write" check sees every screen.
    pub debug_state: Option<Rc<DebugStateWriter>>,
    pub initial_status: String,
    /// The layout is a stand-in: download the real one in the background.
    pub upgrade: Option<crate::shell::Upgrade>,
    /// Start the one-time build tools download right away.
    pub start_setup: bool,
}

pub enum StudioEvent {
    /// Ctrl+O (after saving or discarding edits): show the keyboard chooser.
    ChooseKeyboard,
    /// The top bar's Assistant button.
    ToggleAssistant,
}

/// What follows the unsaved-changes prompt once edits are saved or discarded.
#[derive(Clone, Copy, PartialEq)]
enum AfterPrompt {
    Close,
    ChooseKeyboard,
}

/// One undo step: the source before an edit, and which key the edit changed.
struct UndoEntry {
    source: String,
    layer: usize,
    /// None: the step replaced the whole keymap (the file changed on disk).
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

pub struct Studio {
    path: PathBuf,
    file_name: String,
    /// "Corne", from the config repo; else the file name.
    keyboard_name: String,
    /// False while the keyboard chooser is shown over this keymap: its
    /// shortcuts must not fire then.
    active: bool,
    after_prompt: AfterPrompt,
    /// The drawing of the half that holds the keymap, for the update card.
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
    query: String,
    results: Vec<SearchHit>,
    highlighted: usize,
    /// The highlight was moved with Up/Down since the list last changed: an
    /// explicit pick, which Enter assigns even with an empty query.
    highlight_moved: bool,
    status: String,
    search: Entity<InputState>,
    raw: Entity<InputState>,
    focus: FocusHandle,
    results_scroll: ScrollHandle,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    debug_state: Option<Rc<DebugStateWriter>>,
    fw: Firmware,
    history_open: bool,
    history: Vec<Commit>,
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
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search keycodes (ENT, vol, !)…")
        });
        let raw = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. &mo 2"));
        let focus = cx.focus_handle();

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(&search, window, |this, state, event, window, cx| {
            match event {
                InputEvent::Change => {
                    let query = state.read(cx).value().to_string();
                    this.set_query(query);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.commit_highlighted(window, cx),
                _ => {}
            }
        }));
        subscriptions.push(cx.subscribe_in(&raw, window, |this, state, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let text = state.read(cx).value().to_string();
                this.commit_raw(&text, window, cx);
            }
        }));
        // Global shortcuts and press-to-assign. Interceptors run before key
        // bindings, so this works even while an Input (which binds ctrl-z,
        // up, down, escape itself) has focus.
        let weak = cx.entity().downgrade();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let Some(view) = weak.upgrade() else { return };
            let handled =
                view.update(cx, |this, cx| this.handle_keystroke(&event.keystroke, window, cx));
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
        let results = catalog.search("", RESULT_LIMIT);
        let file_name = options
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| options.path.display().to_string());
        let saved_source = options.keymap.source().to_string();
        window.focus(&focus, cx);
        let mut fw = Firmware::new(&options.path);
        if options.start_setup && fw.available() && fw.readiness != zmk_firmware::toolchain::Readiness::Ready {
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
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let poll = this.update(cx, |this, cx| {
                    this.poll_disk(cx);
                    this.poll_firmware(cx);
                });
                if poll.is_err() {
                    break;
                }
            }
        });

        Studio {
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
            query: String::new(),
            results,
            highlighted: 0,
            highlight_moved: false,
            status: options.initial_status,
            search,
            raw,
            focus,
            results_scroll: ScrollHandle::new(),
            canvas_bounds: Rc::new(Cell::new(None)),
            debug_state: options.debug_state,
            fw,
            history_open: false,
            history: Vec::new(),
            history_selected: 0,
            history_diff: Vec::new(),
            _poll: poll,
            _layout_task: layout_task,
            _subscriptions: subscriptions,
        }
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
        cx.notify();
    }

    /// See `active`. Back from the chooser, focus returns to the keymap.
    pub fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        if active {
            window.focus(&self.focus, cx);
            self.refocus_search(window, cx);
        }
        cx.notify();
    }

    /// Ctrl+O: switch to another keyboard (asking about unsaved edits first).
    fn choose_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty() {
            if !window.has_active_dialog(cx) {
                self.after_prompt = AfterPrompt::ChooseKeyboard;
                self.open_close_prompt(window, cx);
            }
            return;
        }
        cx.emit(StudioEvent::ChooseKeyboard);
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn capturing(&self) -> bool {
        self.capturing
    }

    pub fn say(&mut self, status: String, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.refocus_search(window, cx);
    }

    /// Show what something else (the assistant, a text editor) wrote to the
    /// keymap. It is acted on once two polls read the same text, so a file
    /// caught half written is left alone.
    fn poll_disk(&mut self, cx: &mut Context<Self>) {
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

    pub fn dirty(&self) -> bool {
        self.keymap.source() != self.saved_source
    }

    fn key_count(&self) -> usize {
        self.layout.keys.len()
    }

    fn current_binding(&self) -> Option<&Binding> {
        self.keymap.binding(self.layer, self.selected?)
    }

    fn set_query(&mut self, query: String) {
        self.results = self.catalog.search(&query, RESULT_LIMIT);
        self.query = query;
        self.highlighted = 0;
        self.highlight_moved = false;
        self.results_scroll.scroll_to_item(0);
    }

    /// Select key `index`, clear the query and focus the search box.
    fn select_key(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(index);
        self.capturing = false;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.set_query(String::new());
        self.sync_raw(window, cx);
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Show the selected key's binding in the raw field.
    fn sync_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.current_binding().map(Binding::to_source).unwrap_or_default();
        self.raw.update(cx, |s, cx| s.set_value(text, window, cx));
    }

    /// Replace the selected key's binding. Returns whether it was applied.
    fn assign(&mut self, binding: &Binding, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.selected else {
            self.status = "Select a key first".into();
            cx.notify();
            return false;
        };
        // Any edit ends an Up/Down pick: a later Enter on the empty list must
        // not overwrite this key with the row highlighted before it.
        self.highlight_moved = false;
        let before = self.keymap.source().to_string();
        let result = self.keymap.set_binding(self.layer, index, binding);
        let applied = match result {
            Ok(()) => {
                if self.keymap.source() != before {
                    self.undo.push(UndoEntry { source: before, layer: self.layer, key: Some(index) });
                    self.status = format!("Key {index}: {}", binding.to_source());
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

    /// Assign result `ix` as `&kp NAME` and move to the next key.
    fn commit_result(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(ix).cloned() else {
            self.status = if self.query.is_empty() {
                "No keycodes".into()
            } else {
                format!("No keycode matches \"{}\"", self.query)
            };
            cx.notify();
            return;
        };
        if self.assign_kp(&hit.name, cx) {
            let next = (self.selected.unwrap_or(0) + 1) % self.key_count().max(1);
            self.select_key(next, window, cx);
        }
    }

    /// A click on result row `ix`. Only the first click of a double (or
    /// triple) click assigns: that click already moved the selection to the
    /// next key and reset the list, so the later clicks of the same gesture
    /// land on a row the user never saw, and would silently overwrite the
    /// next key with it. GPUI counts a click as part of a multi-click when it
    /// follows the previous one within 400 ms and 5 px.
    fn click_result(
        &mut self,
        ix: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count() > 1 {
            return;
        }
        self.commit_result(ix, window, cx);
    }

    /// Enter in the search box. With an empty query and no Up/Down pick
    /// there is nothing to commit: the list then only shows every keycode in
    /// file order, and assigning its first entry would silently overwrite the
    /// key that the previous Enter just moved to (a double-tap or key repeat
    /// would flatten the layer). Clicking a row, or moving the highlight with
    /// Up/Down first, still assigns it.
    fn commit_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.trim().is_empty() && !self.highlight_moved {
            if self.selected.is_some() {
                self.status = "Type to search for a keycode, then press Enter".into();
                cx.notify();
            }
            return;
        }
        self.commit_result(self.highlighted, window, cx);
    }

    fn commit_raw(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match Binding::parse(text) {
            Ok(binding) => {
                if self.assign(&binding, cx) {
                    self.sync_raw(window, cx);
                }
            }
            Err(err) => {
                self.status = err.message;
                cx.notify();
            }
        }
    }

    fn start_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            self.status = "Select a key first".into();
        } else {
            self.capturing = true;
            self.status = "Press a key to assign it (Esc cancels)".into();
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn end_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing = false;
        self.search.update(cx, |s, cx| s.focus(window, cx));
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
                if entry.layer < self.keymap.layers().len() {
                    self.layer = entry.layer;
                }
                if let Some(key) = entry.key {
                    self.select_key(key, window, cx);
                    let binding = self.current_binding().map(Binding::to_source).unwrap_or_default();
                    let layer = self.keymap.layers().get(self.layer).map(|l| l.title()).unwrap_or("");
                    self.status = format!("Undid key {key} on {layer}: back to {binding}");
                } else {
                    self.sync_raw(window, cx);
                    self.status = "Undid the changes from the file: save to keep this".into();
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
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_close(window, cx) {
            self.closing = true;
            window.remove_window();
        }
    }

    fn open_close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capturing = false;
        self.status = format!("{} has unsaved changes", self.file_name);
        let title = format!("Save changes to {}?", self.file_name);
        let body = match self.after_prompt {
            AfterPrompt::Close => "Your changes will be lost if you close without saving them.",
            AfterPrompt::ChooseKeyboard => "Your changes will be lost if you switch without saving them.",
        };
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let choose = |id: &'static str, choice: CloseChoice| {
                let view = view.clone();
                Button::new(id).on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.close_choice(choice, window, cx)).ok();
                })
            };
            let on_close = view.clone();
            dialog
                .title(title.clone())
                .child(body)
                .on_close(move |_, window, cx| {
                    on_close.update(cx, |this, cx| this.refocus_search(window, cx)).ok();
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
    /// keyboard chooser.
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
                self.refocus_search(window, cx);
            }
        }
        cx.notify();
    }

    fn select_layer(&mut self, layer: usize, window: &mut Window, cx: &mut Context<Self>) {
        if layer < self.keymap.layers().len() {
            self.layer = layer;
            self.highlight_moved = false;
            self.sync_raw(window, cx);
            self.refocus_search(window, cx);
            cx.notify();
        }
    }

    /// Put focus back in the search box when a key is selected.
    fn refocus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_some() && !self.capturing {
            self.search.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.results.is_empty() {
            return;
        }
        let n = self.results.len() as isize;
        self.highlighted = (self.highlighted as isize + delta).clamp(0, n - 1) as usize;
        self.highlight_moved = true;
        self.results_scroll.scroll_to_item(self.highlighted);
        cx.notify();
    }

    /// Keystrokes seen before any binding or input handler. Returns true when consumed.
    fn handle_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = keystroke.modifiers;
        let key = keystroke.key.as_str();
        if std::env::var_os("STUDIO_TRACE_KEYS").is_some() {
            eprintln!("keystroke {keystroke:?} capturing={}", self.capturing);
        }
        // While a dialog (the unsaved-changes prompt) is open, it gets the
        // keys; while the keyboard chooser is shown, it does.
        if !self.active || window.has_active_dialog(cx) || crate::agent::has_focus(window, cx) {
            return false;
        }
        // The update card is up: it takes the keys (closing the window
        // still works).
        if self.fw.flow {
            let ctrl_only = m.control && !m.alt && !m.shift && !m.platform && !m.function;
            if ctrl_only && (key == "w" || key == "q") {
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
                    if self.assign_kp(&param, cx) {
                        self.sync_raw(window, cx);
                    }
                    self.end_capture(window, cx);
                }
                None => {
                    self.status = format!("No ZMK keycode for \"{}\"; press another key", keystroke.key);
                    cx.notify();
                }
            }
            return true;
        }

        let ctrl_only = m.control && !m.alt && !m.shift && !m.platform && !m.function;
        if ctrl_only {
            match key {
                "s" => {
                    self.save(cx);
                }
                "u" => self.flash(window, cx),
                "h" => self.toggle_history(window, cx),
                "o" => self.choose_keyboard(window, cx),
                "z" => self.undo(window, cx),
                "k" => self.start_capture(window, cx),
                "w" | "q" => self.request_close(window, cx),
                _ => return false,
            }
            return true;
        }

        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        if search_focused && !m.modified() {
            match key {
                "up" => self.move_highlight(-1, cx),
                "down" => self.move_highlight(1, cx),
                "escape" => {
                    self.search.update(cx, |s, cx| s.set_value("", window, cx));
                    self.set_query(String::new());
                    cx.notify();
                }
                _ => return false,
            }
            return true;
        }
        false
    }

    fn focus_name(&self, window: &Window, cx: &App) -> Option<&'static str> {
        if self.capturing {
            Some("capture")
        } else if self.search.read(cx).focus_handle(cx).contains_focused(window, cx) {
            Some("search")
        } else if self.raw.read(cx).focus_handle(cx).contains_focused(window, cx) {
            Some("raw")
        } else if self.focus.is_focused(window) {
            Some("keyboard")
        } else {
            None
        }
    }

    fn key_at(&self, position: Point<Pixels>) -> Option<usize> {
        let bounds = self.canvas_bounds.get()?;
        let t = KeyboardTransform::fit(bounds, self.layout.bounds());
        self.layout.hit_test(t.to_units((position.x.as_f32(), position.y.as_f32())))
    }

    fn labels(&self) -> Vec<KeyLabel> {
        (0..self.key_count())
            .map(|i| KeyLabel::for_binding(self.keymap.binding(self.layer, i), &self.catalog))
            .collect()
    }

    fn render_top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = TabBar::new("layers")
            .underline()
            .small()
            .selected_index(self.layer)
            .children(self.keymap.layers().iter().map(|l| Tab::new().label(l.title().to_string())))
            .on_click(cx.listener(|this, ix: &usize, window, cx| this.select_layer(*ix, window, cx)));
        let view = cx.entity().downgrade();
        let content = h_flex()
            .flex_1()
            .h_full()
            .pr_4()
            .gap_4()
            .items_center()
            .child(
                h_flex()
                    .id("keyboard-name")
                    .gap_2()
                    .px_2()
                    .py_1()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().secondary))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Choose keyboard (Ctrl+O)").build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.choose_keyboard(window, cx)))
                    .child(Icon::new(gpui_kit::assets::IconName::Keyboard).small().text_color(cx.theme().muted_foreground))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(self.keyboard_name.clone()))
                    .when(self.keyboard_name != self.file_name, |d| {
                        d.child(div().text_sm().text_color(cx.theme().muted_foreground).child(self.file_name.clone()))
                    })
                    .child(Icon::new(IconName::ChevronsUpDown).xsmall().text_color(cx.theme().muted_foreground))
                    .child(
                        div()
                            .size(px(8.))
                            .rounded_full()
                            .when(self.dirty(), |d| d.bg(hsla(38. / 360., 0.95, 0.58, 1.0)))
                            .when(!self.dirty(), |d| d.invisible()),
                    ),
            )
            .child(tabs)
            .child(div().flex_1())
            .child(self.render_firmware_pill(cx))
            .child(
                Button::new("assistant")
                    .small()
                    .label("Assistant")
                    .tooltip(format!("Claude or Codex ({})", crate::agent::SHORTCUT))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(StudioEvent::ToggleAssistant))),
            )
            .child(
                Button::new("history")
                    .small()
                    .when(self.history_open, |b| b.selected(true))
                    .label("History")
                    .tooltip("History (Ctrl+H)")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_history(window, cx))),
            )
            .child(
                Button::new("save")
                    .small()
                    .label("Save")
                    .tooltip("Save (Ctrl+S)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save(cx);
                        this.refocus_search(window, cx);
                    })),
            )
            .child(
                Button::new("flash")
                    .primary()
                    .small()
                    .icon(Icon::new(gpui_kit::assets::IconName::Usb))
                    .label("Update Keyboard")
                    .tooltip("Put this keymap on the keyboard, saving it first (Ctrl+U)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.flash(window, cx);
                        this.refocus_search(window, cx);
                    })),
            );
        // TitleBar adds the window buttons when the window draws its own
        // decorations, and lets the bar drag and double-click-maximise the window.
        TitleBar::new()
            .h(px(44.))
            .on_close_window(move |_, window, cx| {
                view.update(cx, |this, cx| this.request_close(window, cx)).ok();
            })
            .child(content)
            .into_any_element()
    }

    fn render_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // While waiting for the bootloader, fade the half that is not flashed.
        let dimmed = match self.fw.other_half() {
            Some(side) => {
                let (min_x, _, max_x, _) = self.layout.bounds();
                let mid = (min_x + max_x) / 2.0;
                self.layout.keys.iter().map(|k| (k.center().0 < mid) == (side == Side::Left)).collect()
            }
            None => Vec::new(),
        };
        let paint_data = KeyboardPaint {
            layout: self.layout.clone(),
            labels: self.labels(),
            selected: self.selected,
            hovered: self.hovered,
            dimmed,
            font: font(cx.theme().font_family.clone()),
            mono_font: font(cx.theme().mono_font_family.clone()),
        };
        let bounds_cell = self.canvas_bounds.clone();
        let debug = self.debug_state.clone().map(|writer| {
            let snapshot = UiSnapshot {
                layer: self.layer,
                selected: self.selected,
                focus: self.focus_name(window, cx),
                capturing: self.capturing,
                query: self.query.clone(),
                results: self.results.iter().take(10).map(|h| h.name.clone()).collect(),
                highlighted: self.highlighted,
                dirty: self.dirty(),
                status: self.status.clone(),
                history_open: self.history_open,
                firmware: self.fw.debug(),
                assistant: crate::agent::snapshot(cx),
            };
            let bindings: Vec<String> = (0..self.key_count())
                .map(|i| {
                    self.keymap.binding(self.layer, i).map(Binding::to_source).unwrap_or_default()
                })
                .collect();
            (writer, snapshot, bindings)
        });

        div()
            .id("keyboard")
            .flex_1()
            .min_h_0()
            .w_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    // Keep the root's focus-on-click from taking focus away
                    // from the search box: clicks on the keyboard never steal it.
                    window.prevent_default();
                    if let Some(index) = this.key_at(event.position) {
                        this.select_key(index, window, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let hovered = this.key_at(event.position);
                if hovered != this.hovered {
                    this.hovered = hovered;
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        bounds_cell.set(Some(bounds));
                        let t = paint_keyboard(bounds, &paint_data, window, cx);
                        if let Some((writer, snapshot, bindings)) = debug {
                            writer.update(
                                window.bounds(),
                                &snapshot,
                                &paint_data.layout,
                                &paint_data.labels,
                                &bindings,
                                &t,
                            );
                        }
                    },
                )
                .size_full(),
            )            .into_any_element()
    }

    fn render_inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let header = match self.selected {
            Some(i) => format!(
                "Key {i} · {}",
                self.keymap.layers().get(self.layer).map(|l| l.title()).unwrap_or("")
            ),
            None => "No key selected".to_string(),
        };
        let binding = match self.selected {
            Some(_) => self
                .current_binding()
                .map(Binding::to_source)
                .unwrap_or_else(|| "(no binding)".into()),
            None => "Click a key on the keyboard".into(),
        };

        let rows = self.results.iter().enumerate().map(|(ix, hit)| {
            let keycode = self.catalog.get(hit.index);
            let highlighted = ix == self.highlighted;
            h_flex()
                .id(SharedString::from(format!("keycode-{}", hit.name)))
                .w_full()
                .gap_3()
                .px_2()
                .py(px(3.))
                .rounded(px(4.))
                .cursor_pointer()
                .when(highlighted, |d| d.bg(ACCENT.opacity(0.35)))
                .when(!highlighted, |d| d.hover(|s| s.bg(theme.secondary)))
                .child(
                    div()
                        .flex_none()
                        .font_family(mono.clone())
                        .text_sm()
                        .child(hit.name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(keycode.description.clone()),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.click_result(ix, event, window, cx)
                }))
        });

        v_flex()
            .w(px(INSPECTOR_WIDTH))
            .flex_none()
            .h_full()
            .p_4()
            .gap_3()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_xs().text_color(theme.muted_foreground).child(header))
                    .child(
                        div()
                            .when(self.selected.is_some(), |d| {
                                d.font_family(mono.clone()).font_weight(FontWeight::SEMIBOLD)
                            })
                            .when(self.selected.is_none(), |d| d.text_color(theme.muted_foreground))
                            .text_lg()
                            .child(binding),
                    ),
            )
            .child(Input::new(&self.search).small())
            .child(
                div()
                    .id("results")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.results_scroll)
                    .children(rows)
                    .when(self.results.is_empty() && !self.query.trim().is_empty(), |d| {
                        d.child(
                            div()
                                .px_2()
                                .py(px(3.))
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(format!("No keycode matches \"{}\"", self.query.trim())),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Raw binding (Enter to assign)"),
                    )
                    .child(Input::new(&self.raw).small()),
            )
            .child(
                Button::new("capture")
                    .w_full()
                    .small()
                    .when(self.capturing, |b| b.primary())
                    .label(if self.capturing { "Press a key… (Esc cancels)" } else { "Press a key  (Ctrl+K)" })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.capturing {
                            this.status = "Capture cancelled".into();
                            this.end_capture(window, cx);
                        } else {
                            this.start_capture(window, cx);
                        }
                    })),
            )
            .child(self.render_firmware_section(cx))
            .into_any_element()
    }
}

impl Studio {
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
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(div().flex_1().child(message))
            .when(readable, |bar| {
                bar.child(
                    Button::new("conflict-theirs")
                        .small()
                        .label("Load the file's version")
                        .on_click(cx.listener(|this, _, _, cx| this.resolve_conflict(true, cx))),
                )
            })
            .child(
                Button::new("conflict-mine")
                    .small()
                    .label("Keep the editor's version")
                    .on_click(cx.listener(|this, _, _, cx| this.resolve_conflict(false, cx))),
            );
        Some(bar.into_any_element())
    }
}

impl EventEmitter<StudioEvent> for Studio {}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let top_bar = self.render_top_bar(cx);
        let keyboard = self.render_keyboard(window, cx);
        let inspector = if self.history_open { self.render_history(cx) } else { self.render_inspector(cx) };
        let flash_panel = self.render_update_sheet(cx);
        let conflict = self.render_conflict(cx);
        let theme = cx.theme();
        let banner = self.capturing.then(|| {
            h_flex()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .justify_center()
                .py_2()
                .bg(ACCENT)
                .text_color(hsla(220. / 360., 0.3, 0.08, 1.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!(
                    "Press a key… it will be assigned to key {} (Esc cancels)",
                    self.selected.map(|i| i.to_string()).unwrap_or_default()
                ))
        });
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .key_context("KeymapStudio")
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(top_bar)
            .child(
                // The update card dims this area, not the top bar: the
                // window can still be moved and closed while it is up.
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        // The banner floats over the keyboard so keys never move while capturing.
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .children(conflict)
                            .child(keyboard)
                            .children(banner),
                    )
                    .child(inspector)
                    .children(flash_panel),
            )
            .child(
                h_flex()
                    .flex_none()
                    .h(px(28.))
                    .px_4()
                    .items_center()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(self.status.clone()),
            )
    }
}
