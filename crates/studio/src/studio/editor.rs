//! What takes the keys besides normal mode: the key editor (`enter`), and the
//! line at the bottom for `:` commands and `/` to find a key. Also the hint
//! bar that line replaces.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::Input;
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::behaviors;
use zmk_core::keymap::Binding;

use super::{AfterPrompt, Studio, StudioEvent, Tour};
use crate::commands::{self, Command, Completion};
use crate::finder::{self, Choice, Context as Finding, Outcome, Step};
use crate::firmware::BuildState;
use crate::keyboard::KeyLabel;
use crate::theme::{self, alpha, color};
use crate::tui::{self, focused_pane};

/// The key editor.
pub(super) struct Editor {
    step: Step,
    choices: Vec<Choice>,
    highlighted: usize,
    /// The highlight was moved with the arrows since the list last changed:
    /// an explicit pick, which Enter takes even with nothing typed.
    moved: bool,
    error: Option<String>,
    scroll: ScrollHandle,
}

/// The line at the bottom, when open.
pub(super) enum Line {
    Command {
        completions: Vec<Completion>,
        highlighted: usize,
        moved: bool,
    },
    Find {
        /// Where the selection was, to go back to on Esc.
        from_layer: usize,
        from_key: Option<usize>,
        /// (layer, key), best first.
        matches: Vec<(usize, usize)>,
        current: usize,
    },
}

impl Studio {
    // --- the key editor ----------------------------------------------------

    pub(super) fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_count() == 0 {
            return;
        }
        if self.selected.is_none() {
            self.select_key(0, cx);
        }
        self.line = None;
        self.capturing = false;
        self.editor = Some(Editor {
            step: Step::Pick,
            choices: Vec::new(),
            highlighted: 0,
            moved: false,
            error: None,
            scroll: ScrollHandle::new(),
        });
        self.start_step(window, cx);
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// A new step: nothing typed, the placeholder saying what is asked.
    fn start_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let placeholder = match &editor.step {
            Step::Pick => "type a key or a behavior: esc, mt, mo …".to_string(),
            Step::Param { behavior, values } => {
                format!("type to narrow down the {}", finder::field_name(behavior, values, values.len()))
            }
        };
        self.search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_placeholder(placeholder, window, cx);
        });
        self.refresh_choices("");
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn refresh_choices(&mut self, query: &str) {
        let catalog = self.catalog.clone();
        let finding = Finding {
            catalog: &catalog,
            layers: self.layer_names(),
            current: self.current_binding().cloned(),
        };
        if let Some(editor) = &mut self.editor {
            editor.choices = finder::choices(&editor.step, query, &finding);
            editor.highlighted = 0;
            editor.moved = false;
            editor.scroll.scroll_to_item(0);
        }
    }

    pub(super) fn editor_query_changed(&mut self, query: &str, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.error = None;
            self.refresh_choices(query);
            cx.notify();
        }
    }

    fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        if editor.choices.is_empty() {
            return;
        }
        let last = editor.choices.len() as isize - 1;
        editor.highlighted = (editor.highlighted as isize + delta).clamp(0, last) as usize;
        editor.moved = true;
        editor.scroll.scroll_to_item(editor.highlighted);
        cx.notify();
    }

    /// Enter: take the highlighted choice. `advance`: after binding, go on to
    /// the next key.
    fn accept(&mut self, advance: bool, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_string();
        let catalog = self.catalog.clone();
        let finding = Finding {
            catalog: &catalog,
            layers: self.layer_names(),
            current: self.current_binding().cloned(),
        };
        let Some(editor) = &mut self.editor else { return };
        if query.is_empty() && !editor.moved && !finder::enter_takes_first(&editor.step, &finding) {
            editor.error = Some("Type to search, or choose with ↑ ↓".into());
            cx.notify();
            return;
        }
        let Some(choice) = editor.choices.get(editor.highlighted).cloned() else {
            editor.error = Some(format!("Nothing matches \"{query}\""));
            cx.notify();
            return;
        };
        self.apply_choice(&choice, advance, window, cx);
    }

    fn apply_choice(&mut self, choice: &Choice, advance: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        match finder::choose(&editor.step, &choice.pick) {
            Outcome::Next(step) => {
                editor.step = step;
                editor.error = None;
                self.start_step(window, cx);
            }
            Outcome::Done(binding) => {
                if self.assign(&binding, cx) {
                    if advance {
                        let next = (self.selected.unwrap_or(0) + 1) % self.key_count().max(1);
                        self.select_key(next, cx);
                        self.open_editor(window, cx);
                    } else {
                        self.close_editor(window, cx);
                    }
                } else if let Some(editor) = &mut self.editor {
                    editor.error = Some(self.status.clone());
                }
            }
            Outcome::Invalid(why) => editor.error = Some(why),
        }
        cx.notify();
    }

    /// Esc: one choice back, then close.
    fn editor_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        match finder::back(&editor.step) {
            Some(step) => {
                editor.step = step;
                editor.error = None;
                self.start_step(window, cx);
                cx.notify();
            }
            None => self.close_editor(window, cx),
        }
    }

    pub(super) fn editor_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        match keystroke.key.as_str() {
            "escape" => self.editor_back(window, cx),
            "up" => self.move_highlight(-1, cx),
            "down" => self.move_highlight(1, cx),
            "enter" => self.accept(m.shift, window, cx),
            "tab" if m.shift => self.editor_back(window, cx),
            "tab" => self.accept(false, window, cx),
            "backspace"
                if self.search.read(cx).value().is_empty()
                    && matches!(&self.editor, Some(Editor { step: Step::Param { .. }, .. })) =>
            {
                self.editor_back(window, cx)
            }
            _ => return false,
        }
        true
    }

    /// The binding the highlighted choice would write, if it finishes one;
    /// and the one it is heading for, keeping the rest of the key as it is.
    fn previewed(&self) -> (Option<Binding>, Option<Binding>) {
        let Some(editor) = &self.editor else { return (None, None) };
        let Some(choice) = editor.choices.get(editor.highlighted) else { return (None, None) };
        match finder::choose(&editor.step, &choice.pick) {
            Outcome::Done(binding) => (Some(binding.clone()), Some(binding)),
            Outcome::Next(_) => {
                let finding = Finding {
                    catalog: &self.catalog,
                    layers: self.layer_names(),
                    current: self.current_binding().cloned(),
                };
                (None, finder::tentative(&editor.step, &choice.name, &finding))
            }
            Outcome::Invalid(_) => (None, None),
        }
    }

    pub(super) fn render_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        let index = self.selected?;
        let layers = self.layer_names();

        let (asking, behavior, values) = match &editor.step {
            Step::Pick => ("behavior".to_string(), None, Vec::new()),
            Step::Param { behavior, values } => {
                (finder::field_name(behavior, values, values.len()), Some(*behavior), values.clone())
            }
        };
        let rows = editor.choices.iter().enumerate().map(|(i, choice)| {
            let current = i == editor.highlighted;
            h_flex()
                .id(("choice", i))
                .w_full()
                .gap_2()
                .px(px(18.))
                .py(px(3.))
                .text_sm()
                .cursor_pointer()
                .when(current, |d| d.bg(color(theme::BG_HIGHLIGHT)))
                .when(!current, |d| d.hover(|s| s.bg(color(theme::SURFACE))))
                .child(div().w(px(10.)).flex_none().child(if current { "▸" } else { "" }))
                .child(
                    div()
                        .flex_none()
                        .min_w(px(96.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(color(if current { theme::AMBER } else { theme::TEXT }))
                        .child(choice.name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(color(if current { theme::TEXT } else { theme::TEXT_DIM }))
                        .child(choice.about.clone()),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    // Only the first click of a double click: the list has
                    // changed under the second.
                    if event.click_count() > 1 {
                        return;
                    }
                    if let Some(choice) = this.editor.as_ref().and_then(|e| e.choices.get(i)).cloned() {
                        this.apply_choice(&choice, false, window, cx);
                    }
                }))
        });

        // The right side: what the key will be.
        let (preview, heading_for) = self.previewed();
        // What the parameters still to come will keep.
        let kept: Vec<String> = heading_for.as_ref().map(|b| b.params.clone()).unwrap_or_default();
        let shown = heading_for.or_else(|| match behavior {
            Some(_) => None,
            None => self.current_binding().cloned(),
        });
        let label = KeyLabel::for_binding(shown.as_ref(), &self.catalog);
        let cap = v_flex()
            .flex_none()
            .size(px(62.))
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .border_2()
            .border_color(color(theme::GREEN))
            .bg(color(0x2b3a36))
            .shadow_lg()
            .overflow_hidden()
            .children(label.hint.clone().map(|h| div().text_xs().text_color(color(theme::GREEN)).child(h)))
            .child(div().font_weight(FontWeight::BOLD).text_color(color(0xc3f08a)).child(label.main.clone()));
        let heading = behavior
            .map(|b| b.code.clone())
            .or_else(|| shown.as_ref().map(|b| b.behavior.clone()))
            .unwrap_or_default();
        let about = behaviors::behavior(&heading).map(finder::about).unwrap_or_default();
        let words = match &shown {
            Some(binding) => finder::describe(binding, &layers, &self.catalog),
            None => format!("Choose the {asking}."),
        };
        let fields = behavior.map(|behavior| {
            let kinds = finder::params(behavior, &values).len();
            v_flex().gap(px(8.)).children((0..kinds).map(|i| {
                let active = i == values.len();
                let value = values.get(i).cloned().or_else(|| {
                    let highlighted = editor.choices.get(editor.highlighted)?;
                    active.then(|| highlighted.name.clone())
                });
                // Not asked yet: show what it will keep, dimmed.
                let later = i > values.len();
                let value = value.or_else(|| kept.get(i).cloned());
                h_flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(80.))
                            .flex_none()
                            .text_sm()
                            .text_color(color(theme::TEXT_DIM))
                            .child(finder::field_name(behavior, &values, i)),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .border_1()
                            .text_sm()
                            .border_color(color(if active { theme::GREEN } else { theme::BORDER }))
                            .text_color(color(if active {
                                theme::GREEN
                            } else if later {
                                theme::TEXT_DIM
                            } else {
                                theme::TEXT
                            }))
                            .child(value.unwrap_or_else(|| "…".into())),
                    )
            }))
        });
        let writes = preview.as_ref().map(|binding| {
            h_flex()
                .gap_1()
                .flex_wrap()
                .child("writes")
                .child(div().text_color(color(theme::AMBER)).child(binding.to_source()))
                .child(format!("to {}", self.file_name))
        });

        let contents = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(8.))
                    .px(px(18.))
                    .pt(px(16.))
                    .pb(px(8.))
                    .child(div().flex_none().text_color(color(theme::BLUE)).child(format!("{asking} ›")))
                    .child(div().flex_1().child(Input::new(&self.search).appearance(false)))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(color(theme::TEXT_DIM))
                            .child(format!("{} choices", editor.choices.len())),
                    ),
            )
            .when_some(editor.error.clone(), |d, error| {
                d.child(div().flex_none().px(px(18.)).pb(px(6.)).text_xs().text_color(color(theme::RED)).child(error))
            })
            .child(div().flex_none().h(px(1.)).w_full().bg(color(theme::BORDER)))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        v_flex()
                            .id("choices")
                            .w(relative(0.52))
                            .h_full()
                            .py(px(8.))
                            .overflow_y_scroll()
                            .track_scroll(&editor.scroll)
                            .border_r_1()
                            .border_color(color(theme::BORDER))
                            .children(rows),
                    )
                    .child(
                        v_flex()
                            .id("preview")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .p(px(22.))
                            .gap(px(16.))
                            .child(
                                h_flex()
                                    .gap(px(16.))
                                    .child(cap)
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(color(theme::AMBER))
                                                    .child(format!("{heading}  {about}")),
                                            )
                                            .child(div().text_sm().text_color(color(theme::TEXT_SOFT)).child(words)),
                                    ),
                            )
                            .children(fields)
                            .child(
                                v_flex()
                                    .text_xs()
                                    .gap(px(2.))
                                    .text_color(color(theme::TEXT_DIM))
                                    .children(writes)
                                    .child("Your comments and formatting stay as they are."),
                            ),
                    ),
            )
;
        let card = focused_pane(format!("Edit key {index} · {}", self.layer_name()), theme::GREEN, contents)
            .id("editor")
            .bg(color(theme::BG))
            .rounded(px(6.))
            .shadow_lg()
            .w(px(900.))
            .max_w(relative(0.96))
            .h(px(500.))
            .max_h(relative(0.98))
            // Clicks in the card stay in it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        Some(
            div()
                .id("editor-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(8.))
                .bg(alpha(theme::BG_DARK, 0.78))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        this.close_editor(window, cx);
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    // --- the line at the bottom ----------------------------------------------

    /// `:`, with `prefill` already typed.
    pub(super) fn open_command(&mut self, prefill: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.capturing = false;
        self.line = Some(Line::Command {
            completions: commands::complete(prefill, &self.layer_names()),
            highlighted: 0,
            moved: false,
        });
        self.set_command(prefill, window, cx);
        cx.notify();
    }

    /// `/`: find a key by what it does.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.line = Some(Line::Find {
            from_layer: self.layer,
            from_key: self.selected,
            matches: Vec::new(),
            current: 0,
        });
        self.set_command("", window, cx);
        cx.notify();
    }

    fn set_command(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.command.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
    }

    fn close_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.line = None;
        self.command.update(cx, |s, cx| s.set_value("", window, cx));
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// The keys that match what `/` is looking for, in every layer: this
    /// layer's first, closest matches first.
    fn find_keys(&self, text: &str) -> Vec<(usize, usize)> {
        let wanted = text.trim().to_lowercase();
        if wanted.is_empty() {
            return Vec::new();
        }
        let count = self.keymap.layers().len();
        let mut found: Vec<((usize, u8, usize), (usize, usize))> = Vec::new();
        for step in 0..count {
            let layer = (self.layer + step) % count;
            for key in 0..self.key_count() {
                let Some(binding) = self.keymap.binding(layer, key) else { continue };
                let label = KeyLabel::for_binding(Some(binding), &self.catalog);
                let main = label.main.to_lowercase();
                let closeness = if main == wanted {
                    0
                } else if main.starts_with(&wanted) {
                    1
                } else if label.text().to_lowercase().contains(&wanted)
                    || binding.to_source().to_lowercase().contains(&wanted)
                {
                    2
                } else {
                    continue;
                };
                found.push(((step, closeness, key), (layer, key)));
            }
        }
        found.sort_by_key(|f| f.0);
        found.into_iter().map(|f| f.1).collect()
    }

    pub(super) fn line_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        let layers = self.layer_names();
        match &mut self.line {
            Some(Line::Command { completions, highlighted, moved }) => {
                *completions = commands::complete(text, &layers);
                *highlighted = 0;
                *moved = false;
            }
            Some(Line::Find { .. }) => {
                let found = self.find_keys(text);
                self.show_match(found.first().copied());
                if let Some(Line::Find { matches, current, .. }) = &mut self.line {
                    *matches = found;
                    *current = 0;
                }
            }
            None => return,
        }
        cx.notify();
    }

    /// Select a found key, or go back to where `/` started.
    fn show_match(&mut self, found: Option<(usize, usize)>) {
        if let Some(Line::Find { from_layer, from_key, .. }) = &self.line {
            match found {
                Some((layer, key)) => {
                    self.layer = layer;
                    self.selected = Some(key);
                }
                None => {
                    self.layer = *from_layer;
                    self.selected = *from_key;
                }
            }
        }
    }

    /// The keys ringed on the shown layer.
    pub(super) fn marked_keys(&self) -> Vec<bool> {
        let Some(Line::Find { matches, .. }) = &self.line else { return Vec::new() };
        (0..self.key_count()).map(|key| matches.contains(&(self.layer, key))).collect()
    }

    /// Up, Down or Tab on the line.
    fn move_on_line(&mut self, delta: isize, cx: &mut Context<Self>) {
        match &mut self.line {
            Some(Line::Command { completions, highlighted, moved }) => {
                if !completions.is_empty() {
                    let n = completions.len() as isize;
                    *highlighted = (*highlighted as isize + delta).rem_euclid(n) as usize;
                    *moved = true;
                }
            }
            Some(Line::Find { matches, current, .. }) => {
                if !matches.is_empty() {
                    let n = matches.len() as isize;
                    *current = (*current as isize + delta).rem_euclid(n) as usize;
                    let found = matches[*current];
                    self.show_match(Some(found));
                }
            }
            None => return,
        }
        cx.notify();
    }

    /// Tab: put the highlighted completion on the line.
    fn complete_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Line::Command { completions, highlighted, .. }) = &self.line else { return };
        let Some(completion) = completions.get(*highlighted) else { return };
        let line = completion.line.clone();
        self.set_command(&line, window, cx);
        self.line_changed(&line, cx);
    }

    /// Enter on the `:` line.
    fn run_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.command.read(cx).value().to_string();
        let layers = self.layer_names();
        let Some(Line::Command { completions, highlighted, moved }) = &self.line else { return };
        if text.trim().is_empty() && !moved {
            self.close_line(window, cx);
            return;
        }
        let mut command = commands::parse(&text, &layers);
        // A completion picked with the arrows, or half a command typed.
        if *moved || command.is_err() {
            if let Some(completion) = completions.get(*highlighted).cloned() {
                if completion.needs_more {
                    if text != completion.line {
                        self.set_command(&completion.line, window, cx);
                        self.line_changed(&completion.line, cx);
                        return;
                    }
                } else {
                    command = commands::parse(&completion.line, &layers);
                }
            }
        }
        self.close_line(window, cx);
        match command {
            Ok(command) => self.run_command(command, window, cx),
            Err(why) => self.say(why, cx),
        }
    }

    pub(super) fn line_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let finding = matches!(self.line, Some(Line::Find { .. }));
        match keystroke.key.as_str() {
            "escape" => {
                self.show_match(None);
                self.close_line(window, cx);
            }
            "up" => self.move_on_line(-1, cx),
            "down" => self.move_on_line(1, cx),
            "tab" if finding => self.move_on_line(if m.shift { -1 } else { 1 }, cx),
            "tab" => self.complete_line(window, cx),
            "enter" if finding => {
                if let Some(Line::Find { matches, current, .. }) = &self.line {
                    self.status = match matches.len() {
                        0 => format!("No key matches \"{}\"", self.command.read(cx).value()),
                        n => format!("Found {} of {n}", current + 1),
                    };
                }
                self.close_line(window, cx);
            }
            "enter" => self.run_line(window, cx),
            "backspace" if self.command.read(cx).value().is_empty() => self.close_line(window, cx),
            _ => return false,
        }
        true
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Save => {
                self.save(cx);
            }
            Command::SaveAndQuit => {
                if self.save(cx) {
                    self.request_close(window, cx);
                }
            }
            Command::Quit => self.request_close(window, cx),
            Command::Flash => self.flash(window, cx),
            Command::Manual => self.open_manual(cx),
            Command::Undo => self.undo(window, cx),
            Command::History => self.toggle_history(window, cx),
            Command::Open => self.choose_keyboard(window, cx),
            Command::Layer(layer) => self.select_layer(layer, cx),
            Command::NewLayer(name) => {
                if self.change_layers(|k| k.add_layer(&name), cx) {
                    self.layer = self.keymap.layers().len() - 1;
                    self.status = format!(
                        "Added layer {} ({}). Bind &mo {} to a key to use it.",
                        self.layer,
                        self.layer_name(),
                        self.layer
                    );
                }
            }
            Command::RenameLayer(name) => {
                let layer = self.layer;
                if self.change_layers(|k| k.rename_layer(layer, &name), cx) {
                    self.status = format!("Layer {layer} is now {}", self.layer_name());
                }
            }
            Command::Bind(text) => match Binding::parse(&text) {
                Ok(binding) => {
                    self.assign(&binding, cx);
                }
                Err(err) => self.say(err.message, cx),
            },
            Command::Setup => self.leave_for(AfterPrompt::Setup, window, cx),
            Command::Tour => self.tour = Some(Tour::default()),
            Command::UpdateApp => cx.emit(StudioEvent::UpdateApp),
            Command::Doctor => self.open_doctor(window, cx),
            Command::Assistant => cx.emit(StudioEvent::OpenAssistant),
            Command::Help => self.open_help(window, cx),
        }
        cx.notify();
    }

    /// `:manual`: show the built firmware, to copy onto the keyboard by hand.
    pub(super) fn open_manual(&mut self, cx: &mut Context<Self>) {
        let folder = match &self.fw.build {
            BuildState::Done { uf2, .. } => uf2.parent().map(|p| (p.to_path_buf(), uf2.clone())),
            _ => None,
        };
        let status = match folder {
            Some((folder, uf2)) => match std::process::Command::new("xdg-open").arg(&folder).spawn() {
                Ok(_) => format!(
                    "Opened {}. Press reset twice and drag zmk.uf2 onto the drive that appears.",
                    crate::welcome::tilde(&folder)
                ),
                Err(_) => format!("The firmware file is {}", crate::welcome::tilde(&uf2)),
            },
            None => "Nothing built yet: :flash builds it first".into(),
        };
        self.say(status, cx);
    }

    fn open_doctor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use zmk_firmware::toolchain::Readiness;
        let ids = self.fw.usb_ids();
        let port = zmk_firmware::usb::find_port(&ids);
        let mut lines: Vec<(&'static str, String)> = vec![("keymap", crate::welcome::tilde(&self.path))];
        match &self.fw.repo {
            Some(repo) => {
                lines.push(("config", crate::welcome::tilde(&repo.root)));
                let target = self.fw.target.as_ref().map(|t| format!("{} · {}", t.name(), t.board));
                lines.push(("firmware", target.unwrap_or_else(|| "nothing listed in build.yaml".into())));
                lines.push((
                    "build tools",
                    match self.fw.readiness {
                        Readiness::Ready => "ready".into(),
                        Readiness::Outdated => "out of date: :flash updates them".into(),
                        Readiness::NotInstalled => "not downloaded yet: :flash gets them".into(),
                    },
                ));
                lines.push(("history", if self.fw.git { "on" } else { "off (not a git repository)" }.into()));
            }
            None => lines.push(("config", "none: the keymap can be edited, not sent to a keyboard".into())),
        }
        lines.push(("keyboard", if self.plugged { "plugged in" } else { "not plugged in" }.into()));
        if let Some(port) = port {
            let access = if port.accessible { "allowed" } else { "needs permission (offered while updating)" };
            lines.push(("restart", access.into()));
        }
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            dialog
                .title(":doctor")
                .w(px(640.))
                .on_close(move |_, window, cx| {
                    view.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                })
                .child(v_flex().gap(px(4.)).children(lines.iter().map(|(label, value)| {
                    h_flex()
                        .gap(px(10.))
                        .text_sm()
                        .child(div().w(px(100.)).flex_none().text_color(color(theme::TEXT_DIM)).child(*label))
                        .child(div().flex_1().min_w_0().child(value.clone()))
                })))
        });
    }

    pub(super) fn open_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const KEYS: &[(&str, &str)] = &[
            ("click, h j k l", "select a key"),
            ("enter, double-click", "edit the key"),
            ("right-click a key", "view details or edit"),
            ("0 – 9", "show a layer"),
            ("/", "find a key"),
            (":", "command line"),
            ("u, ctrl-z", "undo"),
            ("ctrl-k", "press the keys to assign"),
            ("ctrl-s", "save"),
            ("ctrl-u", "update the keyboard"),
            ("ctrl-h", "history"),
            ("ctrl-o", "another keyboard"),
            (crate::agent::SHORTCUT, "assistant setup"),
        ];
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            let assistant = view.clone();
            let open_assistant = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                assistant.update(cx, |_, cx| cx.emit(StudioEvent::OpenAssistant)).ok();
            };
            let confirm = open_assistant.clone();
            let line = |key: String, about: &'static str| {
                h_flex()
                    .gap(px(10.))
                    .text_xs()
                    .child(div().w(px(170.)).flex_none().text_color(color(theme::BLUE)).child(key))
                    .child(div().flex_1().min_w_0().child(about))
            };
            dialog
                .title("Keys and commands")
                .w(px(840.))
                .on_close(move |_, window, cx| {
                    view.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                })
                .on_ok(move |event, window, cx| {
                    confirm(event, window, cx);
                    false
                })
                .child(
                    div().id("help").max_h(px(460.)).overflow_y_scroll().child(
                        h_flex()
                            .items_start()
                            .gap(px(24.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(3.))
                                    .children(KEYS.iter().map(|(k, about)| line(k.to_string(), *about))),
                            )
                            .child(v_flex().flex_1().gap(px(3.)).children(commands::COMMANDS.iter().map(|c| {
                                let args = if c.args.is_empty() { String::new() } else { format!(" {}", c.args) };
                                line(format!(":{}{args}", c.name), c.about)
                            }))),
                    ),
                )
                .footer(DialogFooter::new().child(
                    Button::new("assistant").ghost().label("Assistant setup").on_click(open_assistant),
                ))
        });
    }

    // --- the bottom of the window --------------------------------------------

    /// What is typed and listed, for `--debug-state`.
    pub(super) fn search_state(&self, cx: &App) -> (String, Vec<String>, usize) {
        if let Some(editor) = &self.editor {
            let results = editor.choices.iter().take(10).map(|c| c.name.clone()).collect();
            return (self.search.read(cx).value().to_string(), results, editor.highlighted);
        }
        match &self.line {
            Some(Line::Command { completions, highlighted, .. }) => (
                self.command.read(cx).value().to_string(),
                completions.iter().take(10).map(|c| c.shown.clone()).collect(),
                *highlighted,
            ),
            Some(Line::Find { current, .. }) => (self.command.read(cx).value().to_string(), Vec::new(), *current),
            None => (String::new(), Vec::new(), 0),
        }
    }

    pub(super) fn render_completions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Line::Command { completions, highlighted, .. }) = &self.line else { return None };
        if completions.is_empty() {
            return None;
        }
        // A window of the list that keeps the highlighted line in sight.
        const SHOWN: usize = 8;
        let first = highlighted.saturating_sub(SHOWN - 1);
        let rows = completions.iter().enumerate().skip(first).take(SHOWN).map(|(i, completion)| {
            let current = i == *highlighted;
            h_flex()
                .id(("completion", i))
                .w_full()
                .gap_4()
                .px(px(14.))
                .py(px(3.))
                .text_sm()
                .cursor_pointer()
                .when(current, |d| d.bg(color(theme::BG_HIGHLIGHT)))
                .child(
                    div()
                        .w(px(250.))
                        .flex_none()
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color(if current { theme::AMBER } else { theme::TEXT }))
                        .child(completion.shown.clone()),
                )
                .child(div().flex_1().min_w_0().truncate().text_color(color(theme::TEXT_DIM)).child(completion.about.clone()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        if let Some(Line::Command { highlighted, moved, .. }) = &mut this.line {
                            *highlighted = i;
                            *moved = true;
                        }
                        this.run_line(window, cx);
                    }),
                )
        });
        Some(
            v_flex()
                .absolute()
                .bottom_0()
                .left(px(10.))
                .w(px(660.))
                .max_w(relative(0.96))
                .py(px(6.))
                .bg(color(theme::BG_DARK))
                .border_1()
                .border_color(color(theme::AMBER))
                .rounded_t(px(6.))
                .shadow_lg()
                .children(rows)
                .into_any_element(),
        )
    }

    pub(super) fn render_hint_bar(&self, text: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let bar = tui::hint_bar().h((text * 1.94).max(px(30.)));
        if let Some(line) = &self.line {
            let (prefix, accent) = match line {
                Line::Command { .. } => (":", theme::AMBER),
                Line::Find { .. } => ("/", theme::CYAN),
            };
            let hints = match line {
                Line::Command { .. } => [("tab", "complete"), ("enter", "run"), ("esc", "cancel")],
                Line::Find { .. } => [("↑ ↓", "next match"), ("enter", "stay"), ("esc", "go back")],
            };
            return bar
                .border_t_1()
                .border_color(color(accent))
                .gap(px(4.))
                .child(div().flex_none().text_color(color(accent)).child(prefix))
                .child(div().flex_1().min_w_0().child(Input::new(&self.command).appearance(false)))
                .child(h_flex().gap(px(14.)).children(hints.map(|(k, l)| tui::hint(k, l))))
                .into_any_element();
        }
        if self.fw.flow {
            return bar
                .child(tui::hint("enter", "the main button"))
                .child(tui::hint("esc", "close"))
                .when(matches!(self.fw.build, BuildState::Done { .. }), |d| {
                    d.child(tui::hint("m", "copy the firmware by hand"))
                })
                .into_any_element();
        }
        if self.capturing {
            let key = self.selected.map(|i| i.to_string()).unwrap_or_default();
            return bar
                .child(
                    div()
                        .text_xs()
                        .text_color(color(theme::AMBER))
                        .child(format!("Press the keys that key {key} should type")),
                )
                .child(tui::hint("esc", "cancel"))
                .into_any_element();
        }
        if self.editor.is_some() {
            return bar
                .child(tui::hint("↑ ↓", "choose"))
                .child(tui::hint("enter", "apply"))
                .child(tui::hint("shift-enter", "apply, then next key"))
                .child(tui::hint("esc", "back"))
                .into_any_element();
        }
        let size = text * 0.91;
        let hint = |id, key, label| tui::hint_button(id, key, label).px_0().gap(size * 0.6).text_size(size);
        bar.px(text * 0.66)
            .gap(text * 0.94)
            .border_t_2()
            .border_color(color(theme::SURFACE))
            .child(hint("hint-find", "/", "find").on_click(cx.listener(|this, _, window, cx| {
                this.open_find(window, cx);
            })))
            .child(hint("hint-command", ":", "command").on_click(cx.listener(|this, _, window, cx| {
                this.open_command("", window, cx);
            })))
            .child(hint("hint-undo", "u", "undo").on_click(cx.listener(|this, _, window, cx| {
                this.undo(window, cx);
                this.focus_editor(window, cx);
            })))
            .child(hint("hint-help", "?", "help").on_click(cx.listener(|this, _, window, cx| {
                this.open_help(window, cx);
            })))
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(color(theme::TEXT_SOFT)).child(self.status.clone()))
            .when(self.plugged, |d| {
                d.child(
                    div().id("connected").flex_none().text_xs().text_color(color(theme::GREEN)).child("● USB")
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Keyboard connected").build(window, cx)
                        }),
                )
            })
            .when(self.fw.repo.is_some(), |d| {
                d.child(
                    tui::text_action("keyboard-details", "Keyboard", size, theme::TEXT_SOFT)
                        .tooltip("Keyboard details and settings")
                        .on_click(cx.listener(|this, _, window, cx| this.open_keyboard_details(window, cx))),
                )
            })
            .children(self.render_firmware_status(size, cx))
            .child(
                tui::text_action("activity", "activity ▾", size, theme::TEXT_SOFT)
                    .tooltip("Activity")
                    .on_click(cx.listener(|this, _, window, cx| this.open_activity(window, cx))),
            )
            .into_any_element()
    }
}
