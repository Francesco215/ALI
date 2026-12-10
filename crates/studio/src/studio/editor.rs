//! The command and find line, help, and the shortcut bar.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::Binding;

use super::{AfterPrompt, Studio, StudioEvent, Tour};
use crate::commands::{self, Command, Completion};
use crate::firmware::BuildState;
use crate::keyboard::KeyLabel;
use crate::theme::{self, color};
use crate::tui::{self, Mode};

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
            Command::Configure(kind, name) if name.is_empty() => self.edit_definition(kind, None, window, cx),
            Command::Configure(kind, name) => {
                let id = self.keymap.definitions().iter()
                    .find(|d| d.kind() == kind && d.name() == name.replace(' ', "_"))
                    .and_then(|d| d.id());
                if let Some(id) = id {
                    self.edit_definition(kind, Some(id), window, cx);
                } else {
                    self.say(format!("No {} named {name}", super::configuration::definition_title(kind).to_lowercase()), cx);
                }
            }
            Command::Knob(index) => self.edit_knob(index, window, cx),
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
        let opener = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
        let status = match folder {
            Some((folder, uf2)) => match std::process::Command::new(opener).arg(&folder).spawn() {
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
        tui::open_dialog(window, cx, move |dialog, window, _| {
            let view = view.clone();
            dialog
                .title(tui::screen_text(":doctor"))
                .w(rems(40.).to_pixels(window.rem_size()))
                .on_close(move |_, window, cx| {
                    view.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                })
                .child(v_flex().gap_1().children(lines.iter().map(|(label, value)| {
                    h_flex()
                        .gap_2()
                        .child(div().w(rems(6.25)).flex_none().text_color(color(theme::TEXT_DIM)).child(tui::screen_text(*label)))
                        .child(div().flex_1().min_w_0().child(tui::screen_text(value.clone())))
                })))
        });
    }

    pub(super) fn open_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const KEYS: &[(&str, &str)] = &[
            ("h j k l, arrows", "select a key"),
            ("click, enter", "edit the key"),
            ("alt+a", "change the action while editing"),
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
        tui::open_dialog(window, cx, move |dialog, window, _| {
            let view = view.clone();
            let assistant = view.clone();
            let open_assistant = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                assistant.update(cx, |_, cx| cx.emit(StudioEvent::OpenAssistant)).ok();
            };
            let confirm = open_assistant.clone();
            let rem = window.rem_size();
            let columns = window.viewport_size().width >= rem * 50.;
            let line = |key: String, about: &'static str| {
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(div().w(rems(10.5)).max_w(relative(0.5)).flex_none()
                        .text_xs().text_color(color(theme::BLUE)).child(tui::screen_text(key)))
                    .child(div().flex_1().min_w_0().child(tui::screen_text(about)))
            };
            let section = |label| {
                v_flex()
                    .min_w_0()
                    .when(columns, |section| section.flex_1())
                    .when(!columns, |section| section.w_full())
                    .gap_1()
                    .child(div().pb_1().font_weight(FontWeight::SEMIBOLD).child(tui::screen_text(label)))
            };
            dialog
                .title(tui::screen_text("Keys and commands"))
                .w(rems(54.).to_pixels(rem))
                .on_close(move |_, window, cx| {
                    view.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                })
                .on_ok(move |event, window, cx| {
                    confirm(event, window, cx);
                    false
                })
                .child(
                    div().id("help").max_h(rems(28.75)).overflow_y_scroll().child(
                        h_flex()
                            .items_start()
                            .when(!columns, |lists| lists.flex_col())
                            .gap_4()
                            .child(section("Shortcuts").children(KEYS.iter().map(|(k, about)| line(tui::shortcut_label(k), about))))
                            .child(section("Commands").children(commands::COMMANDS.iter().map(|c| {
                                let args = if c.args.is_empty() { String::new() } else { format!(" {}", c.args) };
                                line(format!(":{}{args}", c.name), c.about)
                            }))),
                    ),
                )
                .footer(DialogFooter::new().child(
                    tui::button("assistant").ghost().label("Assistant setup").on_click(open_assistant),
                ))
        });
    }

    // --- the bottom of the window --------------------------------------------

    /// What is typed and listed, for `--debug-state`.
    pub(super) fn search_state(&self, cx: &App) -> (String, Vec<String>, usize) {
        if let Some(state) = self.key_editor_search_state(cx) {
            return state;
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
                .role(Role::Button)
                .aria_label(completion.shown.clone())
                .aria_selected(current)
                .test_support()
                .w_full()
                .gap_4()
                .px_3()
                .py_1()
                .text_sm()
                .cursor_pointer()
                .when(current, |d| d.bg(color(theme::BG_HIGHLIGHT)))
                .child(
                    div()
                        .w(rems(15.625))
                        .max_w(relative(0.55))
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
                .left_2()
                .w(rems(41.25))
                .max_w(relative(0.96))
                .py_1p5()
                .bg(color(theme::BG_DARK))
                .border_1()
                .border_color(color(theme::BORDER))
                .children(rows)
                .into_any_element(),
        )
    }

    pub(super) fn render_hint_bar(&self, mode: Mode, cx: &mut Context<Self>) -> AnyElement {
        let bar = tui::hint_bar();
        if mode == Mode::Test {
            return bar.child(tui::hint("esc", "back to editor")).into_any_element();
        }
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
                .child(div().flex_1().min_w_0().child(tui::input(&self.command)))
                .child(h_flex().gap(px(14.)).children(hints.map(|(k, l)| tui::hint(k, l))))
                .into_any_element();
        }
        if self.fw.show_update_screen() {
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
            return self.render_key_editor_hints(bar);
        }
        if self.configuration.is_some() {
            return bar.child(tui::hint(tui::shortcut_label("ctrl-enter"), "apply")).child(tui::hint("esc", "cancel")).into_any_element();
        }
        let hint = |id, key, label| tui::hint_button(id, key, label).px_0();
        bar.px_3()
            .gap_3()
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
            .when(self.fw.repo.is_some() || self.repository.is_some(), |d| {
                d.child(
                    tui::text_action("keyboard-details", "Keyboard", theme::TEXT_SOFT)
                        .tooltip("Keyboard details and settings")
                        .on_click(cx.listener(|this, _, window, cx| this.open_keyboard_details(window, cx))),
                )
            })
            .children(self.render_firmware_status(cx))
            .child(
                tui::text_action("activity", "activity ▾", theme::TEXT_SOFT)
                    .tooltip("Activity")
                    .on_click(cx.listener(|this, _, window, cx| this.open_activity(window, cx))),
            )
            .into_any_element()
    }
}
