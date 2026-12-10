//! The main window's standing parts: the status line, the layers, combos,
//! macros and keymap panes, the selected key and recent activity.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Selectable as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::Binding;

use super::Studio;
use crate::debug_state::UiSnapshot;
use crate::finder;
use crate::firmware::Side;
use crate::keyboard::{KeyLabel, KeyboardPaint, paint_keyboard};
use crate::theme::{self, color};
use crate::tui::{self, editor_pane};

impl Studio {
    pub(super) fn render_status_line(&self, text: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let file = if self.keyboard_name == self.file_name {
            self.file_name.clone()
        } else {
            format!("{} · {}", self.keyboard_name, self.file_name)
        };
        let content = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr(text * 0.6)
            .gap(text * 0.66)
            .items_center()
            .border_b_2()
            .border_color(color(theme::SURFACE))
            .child(tui::mode_badge(self.mode()).text_size(text).px(text * 0.74))
            .child(
                h_flex()
                    .id("keyboard-name")
                    .h_full()
                    .min_w_0()
                    .gap_2()
                    .px(text * 0.28)
                    .text_size(text)
                    .cursor_pointer()
                    .hover(|s| s.bg(color(theme::BG_HIGHLIGHT)))
                    .child(div().min_w_0().truncate().child(file))
                    .child(div().flex_none().text_color(color(theme::TEXT_SOFT)).child("▾"))
                    .tooltip(|window, cx| Tooltip::new("Choose keyboard (Ctrl+O)").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.choose_keyboard(window, cx))),
            )
            .when(self.dirty(), |d| {
                d.child(
                    tui::segment("● unsaved", theme::AMBER)
                        .id("unsaved")
                        .cursor_pointer()
                        .hover(|s| s.bg(color(theme::BG_HIGHLIGHT)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save(cx);
                            this.focus_editor(window, cx);
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                h_flex()
                    .flex_none()
                    .gap(text * 1.14)
                    .pl(text)
                    .border_l_2()
                    .border_color(color(theme::BORDER))
                    .child(
                        tui::text_action("history", "History", text * 0.91, theme::TEXT_SOFT)
                            .when(self.history_open, |b| b.selected(true))
                            .tooltip("History (Ctrl+H)")
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_history(window, cx))),
                    )
                    .child(
                        tui::text_action("save", "Save", text * 0.91, theme::TEXT_SOFT)
                            .tooltip("Save (Ctrl+S, or :w)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save(cx);
                                this.focus_editor(window, cx);
                            })),
                    )
                    .child(
                        tui::text_action("flash", "Update Keyboard", text * 0.91, theme::GREEN)
                            .tooltip("Put this keymap on the keyboard, saving it first (Ctrl+U, or :flash)")
                            .on_click(cx.listener(|this, _, window, cx| this.flash(window, cx))),
                    ),
            );
        // TitleBar adds the window buttons when the window draws its own
        // decorations, and lets the bar drag and double-click-maximise the window.
        TitleBar::new()
            .h(text * 2.26)
            .pl_0()
            .on_close_window(move |_, window, cx| {
                view.update(cx, |this, cx| this.request_close(window, cx)).ok();
            })
            .child(content)
            .into_any_element()
    }

    pub(super) fn render_left(&self, text: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let layers = self.keymap.layers().iter().enumerate().map(|(i, layer)| {
            let current = i == self.layer;
            h_flex()
                .id(("layer", i))
                .w_full()
                .gap(text * 0.56)
                .px(text * 0.34)
                .h(text * 1.72)
                .cursor_pointer()
                .when(current, |d| d.bg(color(theme::BG_HIGHLIGHT)).text_color(color(theme::TEXT)))
                .when(!current, |d| d.text_color(color(theme::TEXT_SOFT)).hover(|s| s.bg(color(theme::SURFACE))))
                .child(div().w(text * 0.68).flex_none().child(if current { "▸" } else { "" }))
                .child(div().flex_1().min_w_0().truncate().child(format!("{i} {}", layer.title())))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_layer(i, cx);
                    this.focus_editor(window, cx);
                }))
        });
        let body = || v_flex().w_full().pt(text * 0.78).pb(text * 0.47).px(text * 0.41).text_size(text);
        let layers_body = body().children(layers).child(
            div()
                .id("new-layer")
                .px(text * 0.34)
                .pt(text * 0.69)
                .pb(text * 0.18)
                .text_color(color(theme::TEXT_SOFT))
                .cursor_pointer()
                .hover(|s| s.text_color(color(theme::TEXT)))
                .child("+ add a layer")
                .on_click(cx.listener(|this, _, window, cx| this.open_command("layer new ", window, cx))),
        );
        v_flex()
            .id("left")
            .w(relative(0.18))
            .min_w(px(148.))
            .max_w(px(250.))
            .flex_none()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap(text * 1.18)
            // Room for the first pane's title, which sits on its border.
            .pt(text)
            .mt(-text)
            .child(editor_pane("Layers", theme::GREEN, text, layers_body).flex_none())
            .when(!self.keymap.combos().is_empty(), |d| {
                let rows = self.keymap.combos().iter().map(|combo| {
                    // Name the positions using the keys as labelled on the base layer.
                    let keys: Vec<_> = combo.positions.iter()
                        .map(|&i| KeyLabel::for_binding(self.keymap.binding(0, i), &self.catalog).main)
                        .filter(|key| !key.is_empty())
                        .collect();
                    let keys = if keys.len() == combo.positions.len() && !keys.is_empty() {
                        keys.join(" + ")
                    } else {
                        combo.name.clone()
                    };
                    let binding = Binding::parse(&combo.binding).ok();
                    let result = binding.as_ref()
                        .filter(|b| b.behavior == "&kp")
                        .map(|b| KeyLabel::for_binding(Some(b), &self.catalog).text())
                        .map(|label| match label.as_str() {
                            "ESC" => "Esc".into(),
                            "TAB" => "Tab".into(),
                            _ => label,
                        })
                        .unwrap_or_else(|| combo.binding.clone());
                    let tooltip = format!("{keys} → {}", combo.binding);
                    h_flex()
                        .id(SharedString::from(combo.name.clone()))
                        .w_full()
                        .gap(text * 0.56)
                        .px(text * 0.34)
                        .h(text * 1.72)
                        .child(div().max_w(relative(0.52)).min_w_0().truncate().child(keys))
                        .child(div().flex_none().text_color(color(theme::AMBER)).child("→"))
                        .child(div().flex_1().min_w_0().truncate().text_color(color(theme::AMBER)).child(result))
                        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                });
                d.child(editor_pane("Combos", theme::AMBER, text, body().children(rows)).flex_none())
            })
            .when(!self.keymap.macros().is_empty(), |d| {
                let rows = self.keymap.macros().iter().map(|name| {
                    let pretty = name.replace('_', " ");
                    let mut chars = pretty.chars();
                    let pretty: String = chars.next().into_iter().flat_map(char::to_uppercase).chain(chars).collect();
                    let raw = name.clone();
                    h_flex().id(SharedString::from(format!("macro-{name}")))
                        .w_full().px(text * 0.34).h(text * 1.72)
                        .child(div().min_w_0().truncate().child(pretty))
                        .tooltip(move |window, cx| Tooltip::new(raw.clone()).build(window, cx))
                });
                d.child(editor_pane("Macros", theme::PURPLE, text, body().children(rows)).flex_none())
            })
            .into_any_element()
    }

    /// The first steps, while they are being tried.
    fn render_tour(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tour = self.tour.as_ref()?;
        let sends = self.fw.available();
        let (instruction, finished) = if !tour.picked {
            ("Click a key to change what it does.", false)
        } else if !tour.edited {
            ("Choose what the key should do, then apply the change.", false)
        } else if sends && !tour.sent {
            ("Press Ctrl+U to send your change to the keyboard.", false)
        } else if !sends && (self.undo.is_empty() || self.dirty()) {
            ("Press Ctrl+S to save your change.", false)
        } else {
            ("Your first change is complete.", true)
        };
        Some(
            h_flex()
                .flex_none()
                .w_full()
                .justify_center()
                .pt(px(8.))
                .gap(px(8.))
                .child(div().text_sm().child(instruction))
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
                status: self.log.last().map(|(_, message)| message.clone()).unwrap_or_default(),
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
                    // Focus the edit field for this key, not the drawing.
                    window.prevent_default();
                    if let Some(index) = this.key_at(event.position) {
                        if event.click_count == 1 {
                            this.select_key(index, cx);
                            this.open_editor(window, cx);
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
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if let Some(index) = this.key_at(event.position) {
                        window.prevent_default();
                        this.line = None;
                        this.select_key(index, cx);
                        this.open_binding_details(window, cx);
                    }
                }),
            )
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
        let tour = self.render_tour(cx);
        let keyboard = self.render_keyboard(window, cx);
        let text = tui::editor_text(window);
        let editor = self.render_key_editor(text, cx);
        let body = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .children(tour)
            .child(keyboard)
            .children(editor);
        editor_pane("Keymap", theme::BLUE, text, body)
            .flex_1().min_h(px(120.)).w_full().into_any_element()
    }

    fn open_binding_details(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected else { return };
        let binding = self.current_binding().cloned();
        let words = binding.as_ref().map(|b| finder::describe(b, &self.layer_names(), &self.catalog))
            .unwrap_or_else(|| "No binding".into());
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let edit = view.clone();
            let capture = view.clone();
            let close = view.clone();
            let details = v_flex().gap_1().child(div().text_sm().child(words.clone()))
                .when_some(binding.as_ref(), |d, binding| {
                    let spec = zmk_core::behaviors::behavior(&binding.behavior);
                    let parameters = binding.params.iter().enumerate().map(|(i, value)| {
                        let name = spec.map_or_else(|| format!("value {}", i + 1), |spec| finder::field_name(spec, &binding.params, i));
                        tui::row(name, value.clone(), theme::CYAN)
                    });
                    d.child(div().text_sm().child(binding.to_source()))
                        .child(tui::row("behavior", binding.behavior.clone(), theme::AMBER))
                        .children(parameters)
                });
            dialog.title(format!("Key {index} details"))
                .on_close(move |_, window, cx| {
                    close.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                })
                .child(details).footer(
                DialogFooter::new()
                    .child(Button::new("capture").ghost().label("Press a key").tooltip("Press a key (Ctrl+K)")
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            capture.update(cx, |this, cx| {
                                this.editor = None;
                                this.start_capture(window, cx);
                            }).ok();
                        }))
                    .child(Button::new("edit-key").label("Edit")
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            edit.update(cx, |this, cx| this.open_editor(window, cx)).ok();
                        })),
            )
        });
    }

    pub(super) fn open_activity(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let dialog = dialog.title("Activity").w(px(680.));
            let Some(view) = view.upgrade() else { return dialog };
            let entries = view.read(cx).log.iter().rev().map(|(time, text)| {
                h_flex()
                    .flex_none()
                    .items_start()
                    .gap_3()
                    .child(div().flex_none().text_color(color(theme::TEXT_DIM)).child(time.clone()))
                    .child(div().flex_1().min_w_0().child(text.clone()))
            });
            dialog.child(
                v_flex().id("activity-log").max_h(px(320.)).overflow_y_scroll().gap_1().text_sm().children(entries),
            )
        });
    }
}
