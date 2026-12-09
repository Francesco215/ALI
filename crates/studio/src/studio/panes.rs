//! The main window's standing parts: the status line, the layers, combos,
//! macros and keyboard panes, the keyboard itself, the selected key and the
//! log.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Selectable as _, Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::Binding;

use super::{Studio, StudioEvent};
use crate::debug_state::UiSnapshot;
use crate::finder;
use crate::firmware::Side;
use crate::keyboard::{KeyLabel, KeyboardPaint, paint_keyboard};
use crate::theme::{self, color};
use crate::tui::{self, STATUS_HEIGHT, pane};

/// Width of the left column.
const LEFT_WIDTH: f32 = 250.0;
/// Rows of combos or macros listed before "and more".
const LISTED: usize = 6;

impl Studio {
    pub(super) fn render_status_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let clickable = |id: &'static str, text: String, text_color: u32| {
            tui::segment(text, text_color).id(id).cursor_pointer().hover(|s| s.bg(color(theme::BG_HIGHLIGHT)))
        };
        let file = if self.keyboard_name == self.file_name {
            self.file_name.clone()
        } else {
            format!("{} · {}", self.keyboard_name, self.file_name)
        };
        let content = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr(px(10.))
            .gap(px(6.))
            .items_center()
            .child(tui::mode_badge(self.mode()))
            .child(
                clickable("keyboard-name", file, theme::TEXT)
                    .bg(color(theme::SURFACE))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Choose keyboard (Ctrl+O)").build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.choose_keyboard(window, cx))),
            )
            .child(tui::segment(format!("layer {}: {}", self.layer, self.layer_name()), theme::PURPLE))
            .child(div().flex_1())
            .when(self.dirty(), |d| {
                d.child(clickable("unsaved", "● unsaved".into(), theme::AMBER).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.save(cx);
                        this.focus_editor(window, cx);
                    },
                )))
            })
            .when(self.plugged, |d| d.child(tui::segment("● keyboard connected", theme::GREEN)))
            .child(self.render_firmware_pill(cx))
            .child(
                Button::new("assistant")
                    .ghost()
                    .xsmall()
                    .label("Assistant")
                    .tooltip(format!("Claude or Codex ({})", crate::agent::SHORTCUT))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(StudioEvent::ToggleAssistant))),
            )
            .child(
                Button::new("history")
                    .ghost()
                    .xsmall()
                    .when(self.history_open, |b| b.selected(true))
                    .label("History")
                    .tooltip("History (Ctrl+H)")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_history(window, cx))),
            )
            .child(
                Button::new("save")
                    .ghost()
                    .xsmall()
                    .label("Save")
                    .tooltip("Save (Ctrl+S, or :w)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save(cx);
                        this.focus_editor(window, cx);
                    })),
            )
            .child(
                Button::new("flash")
                    .primary()
                    .xsmall()
                    .label("Update Keyboard")
                    .tooltip("Put this keymap on the keyboard, saving it first (Ctrl+U, or :flash)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.flash(window, cx);
                        this.focus_editor(window, cx);
                    })),
            );
        // TitleBar adds the window buttons when the window draws its own
        // decorations, and lets the bar drag and double-click-maximise the window.
        TitleBar::new()
            .h(px(STATUS_HEIGHT))
            .pl_0()
            .on_close_window(move |_, window, cx| {
                view.update(cx, |this, cx| this.request_close(window, cx)).ok();
            })
            .child(content)
            .into_any_element()
    }

    pub(super) fn render_left(&self, cx: &mut Context<Self>) -> AnyElement {
        let layers = self.keymap.layers().iter().enumerate().map(|(i, layer)| {
            let current = i == self.layer;
            h_flex()
                .id(("layer", i))
                .w_full()
                .gap_2()
                .px(px(8.))
                .py(px(2.))
                .rounded(px(4.))
                .text_sm()
                .cursor_pointer()
                .when(current, |d| d.bg(color(theme::BG_HIGHLIGHT)).text_color(color(theme::TEXT)))
                .when(!current, |d| d.text_color(color(theme::TEXT_SOFT)).hover(|s| s.bg(color(theme::SURFACE))))
                .child(div().w(px(10.)).flex_none().child(if current { "▸" } else { "" }))
                .child(div().flex_none().child(i.to_string()))
                .child(div().flex_1().min_w_0().truncate().child(layer.title().to_string()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_layer(i, cx);
                    this.focus_editor(window, cx);
                }))
        });
        let body = || v_flex().w_full().pt(px(12.)).pb(px(8.)).px(px(6.)).gap(px(1.));
        let none = |text: &'static str| div().px(px(8.)).text_sm().text_color(color(theme::TEXT_DIM)).child(text);
        let more = |n: usize| {
            div().px(px(8.)).text_xs().text_color(color(theme::TEXT_DIM)).child(format!("and {n} more"))
        };

        let combos = self.keymap.combos();
        let base: Vec<KeyLabel> = (0..self.key_count())
            .map(|i| KeyLabel::for_binding(self.keymap.binding(0, i), &self.catalog))
            .collect();
        let combo_rows = combos.iter().take(LISTED).map(|combo| {
            // The keys pressed together, as the first layer names them.
            let keys: Vec<String> =
                combo.positions.iter().filter_map(|p| base.get(*p)).map(|l| l.main.clone()).collect();
            let keys = if keys.is_empty() { combo.name.clone() } else { keys.join(" ") };
            h_flex()
                .w_full()
                .gap_2()
                .px(px(8.))
                .text_sm()
                .child(div().flex_none().child(keys))
                .child(div().flex_none().text_color(color(theme::TEXT_DIM)).child("→"))
                .child(div().flex_1().min_w_0().truncate().text_color(color(theme::AMBER)).child(combo.binding.clone()))
        });
        let macros = self.keymap.macros();
        let macro_rows = macros
            .iter()
            .take(LISTED)
            .map(|name| div().w_full().px(px(8.)).text_sm().truncate().child(name.clone()));

        let layers_body = body().children(layers).child(
            div()
                .id("new-layer")
                .px(px(8.))
                .pt(px(4.))
                .text_xs()
                .text_color(color(theme::TEXT_DIM))
                .cursor_pointer()
                .hover(|s| s.text_color(color(theme::TEXT)))
                .child("+ add a layer")
                .on_click(cx.listener(|this, _, window, cx| this.open_command("layer new ", window, cx))),
        );
        let combos_body = body()
            .children(combo_rows)
            .when(combos.is_empty(), |d| d.child(none("none in this keymap")))
            .when(combos.len() > LISTED, |d| d.child(more(combos.len() - LISTED)));
        let macros_body = body()
            .children(macro_rows)
            .when(macros.is_empty(), |d| d.child(none("none in this keymap")))
            .when(macros.len() > LISTED, |d| d.child(more(macros.len() - LISTED)));

        v_flex()
            .id("left")
            .w(px(LEFT_WIDTH))
            .flex_none()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(16.))
            // Room for the first pane's title, which sits on its border.
            .pt(px(10.))
            .mt(px(-10.))
            .child(pane("[1] Layers", theme::GREEN, layers_body).flex_none())
            .child(pane("[2] Combos", theme::TEXT_DIM, combos_body).flex_none())
            .child(pane("[3] Macros", theme::TEXT_DIM, macros_body).flex_none())
            .child(pane("Keyboard", theme::TEXT_DIM, self.render_firmware_section(cx)).flex_none())
            .into_any_element()
    }

    /// The first steps, while they are being tried.
    fn render_tour(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tour = self.tour.as_ref()?;
        let sends = self.fw.available();
        let steps = [
            (tour.picked, "1 · click a key", "or move with h j k l"),
            (tour.edited, "2 · press enter", "pick what it does"),
            if sends {
                (tour.sent, "3 · type :flash", "to send it to your keyboard")
            } else {
                (self.undo.len() > 0 && !self.dirty(), "3 · type :w", "to save it")
            },
        ];
        let next = steps.iter().position(|s| !s.0);
        let cards = steps.into_iter().enumerate().map(|(i, (done, title, text))| {
            let current = next == Some(i);
            let accent = if done { theme::GREEN } else if current { theme::CYAN } else { theme::TEXT_DIM };
            v_flex()
                .flex_1()
                .min_w_0()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(color(if current { theme::CYAN } else { theme::BORDER }))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color(accent))
                        .child(if done { format!("✓ {title}") } else { title.to_string() }),
                )
                .child(div().text_xs().truncate().text_color(color(theme::TEXT_SOFT)).child(text))
        });
        let finished = next.is_none();
        Some(
            h_flex()
                .flex_none()
                .w_full()
                .px(px(10.))
                .pt(px(8.))
                .gap(px(8.))
                .items_center()
                .children(cards)
                .child(
                    Button::new("tour-end")
                        .xsmall()
                        .ghost()
                        .when(finished, |b| b.primary())
                        .label(if finished { "Done" } else { "Skip" })
                        .tooltip("Replay any time with :tour")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.tour = None;
                            this.focus_editor(window, cx);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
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
            marked: self.marked_keys(),
            upper_layer: self.layer > 0,
            font: font(theme::FONT),
        };
        let bounds_cell = self.canvas_bounds.clone();
        let debug = self.debug_state.clone().map(|writer| {
            let (query, results, highlighted) = self.search_state(cx);
            let snapshot = UiSnapshot {
                layer: self.layer,
                selected: self.selected,
                focus: self.focus_name(window, cx),
                mode: self.mode().label().to_lowercase(),
                capturing: self.capturing,
                query,
                results,
                highlighted,
                dirty: self.dirty(),
                status: self.status.clone(),
                history_open: self.history_open,
                firmware: self.fw.debug(),
                assistant: crate::agent::snapshot(cx),
            };
            let bindings: Vec<String> = (0..self.key_count())
                .map(|i| self.keymap.binding(self.layer, i).map(Binding::to_source).unwrap_or_default())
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
                    // Clicks on the keyboard never take the keys away from it.
                    window.prevent_default();
                    if let Some(index) = this.key_at(event.position) {
                        this.line = None;
                        this.select_key(index, cx);
                        if event.click_count > 1 {
                            this.open_editor(window, cx);
                        } else {
                            this.focus_editor(window, cx);
                        }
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
            )
            .into_any_element()
    }

    pub(super) fn render_keymap_pane(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let title = format!("[4] Keymap · {}", self.layer_name());
        let tour = self.render_tour(cx);
        let keyboard = self.render_keyboard(window, cx);
        let body = v_flex().flex_1().min_h_0().w_full().pt(px(8.)).children(tour).child(keyboard);
        pane(title, theme::BLUE, body).flex_1().min_h(px(180.)).w_full().into_any_element()
    }

    /// The selected key's pane: what it is, in ZMK's terms and in plain words.
    fn render_key_pane(&self, cx: &mut Context<Self>) -> Div {
        let body = v_flex().flex_1().min_h_0().overflow_hidden().px(px(14.)).pt(px(14.)).pb(px(8.)).gap(px(3.));
        let Some(index) = self.selected else {
            let empty = body
                .child(div().text_sm().text_color(color(theme::TEXT_SOFT)).child("No key selected."))
                .child(div().text_sm().text_color(color(theme::TEXT_DIM)).child("Click one, or move with h j k l."));
            return pane("[5] Key", theme::AMBER, empty);
        };
        let layers = self.layer_names();
        let binding = self.current_binding();
        let behavior = binding.map(|b| b.behavior.clone()).unwrap_or_else(|| "(no binding)".into());
        let parameters = binding.into_iter().flat_map(|b| {
            let spec = zmk_core::behaviors::behavior(&b.behavior);
            b.params.iter().enumerate().map(move |(i, value)| {
                let name = match spec {
                    Some(spec) => finder::field_name(spec, &b.params, i),
                    None => format!("value {}", i + 1),
                };
                tui::row(name, value.clone(), theme::CYAN)
            })
        });
        let words = binding.map(|b| finder::describe(b, &layers, &self.catalog)).unwrap_or_default();
        let details = body
            .child(tui::row("behavior", behavior, theme::AMBER))
                .children(parameters)
                .child(div().pt(px(3.)).text_sm().text_color(color(theme::TEXT)).child(words))
                .child(
                    h_flex()
                        .pt(px(4.))
                        .gap(px(8.))
                        .child(
                            Button::new("edit-key")
                                .xsmall()
                                .label("enter · edit")
                                .on_click(cx.listener(|this, _, window, cx| this.open_editor(window, cx))),
                        )
                        .child(
                            Button::new("capture")
                                .xsmall()
                                .ghost()
                                .label("ctrl-k · press a key")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.editor = None;
                                    this.start_capture(window, cx);
                                })),
                        ),
                );
        pane(format!("[5] Key {index}"), theme::AMBER, details)
    }

    pub(super) fn render_bottom(&self, cx: &mut Context<Self>) -> AnyElement {
        let entries = self.log.iter().rev().take(6).rev().map(|(time, text)| {
            h_flex()
                .flex_none()
                .w_full()
                .gap(px(10.))
                .text_xs()
                .line_height(px(20.))
                .child(div().flex_none().text_color(color(theme::TEXT_DIM)).child(time.clone()))
                .child(div().flex_1().min_w_0().truncate().child(text.clone()))
        });
        h_flex()
            .w_full()
            .flex_basis(px(176.))
            .flex_shrink_1()
            .min_h_0()
            .gap(px(10.))
            .items_stretch()
            .child(self.render_key_pane(cx).w(relative(0.44)).h_full().min_w_0())
            .child(
                pane(
                    "[6] Log",
                    theme::TEXT_DIM,
                    // The newest line stays in sight.
                    v_flex().flex_1().min_h_0().overflow_hidden().justify_end().px(px(14.)).pt(px(12.)).pb(px(6.)).children(entries),
                )
                .flex_1()
                .min_w_0()
                .h_full(),
            )
            .into_any_element()
    }
}
