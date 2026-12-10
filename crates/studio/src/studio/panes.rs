//! The main window's standing parts: the status line, the layers, combos,
//! macros and keymap panes, the selected key and recent activity.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zmk_core::keymap::{Binding, Definition, DefinitionKind, Field};

use super::Studio;
use crate::debug_state::UiSnapshot;
use crate::finder;
use crate::firmware::Side;
use crate::keyboard::{KeyLabel, KeyboardPaint, paint_keyboard};
use crate::theme::{self, color};
use crate::tui::{self, Mode, editor_pane};

impl Studio {
    pub(super) fn render_status_line(&self, mode: Mode, cx: &mut Context<Self>) -> AnyElement {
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
            .pr_3()
            .gap_3()
            .items_center()
            .border_b_2()
            .border_color(color(theme::SURFACE))
            .child(tui::mode_badge(mode))
            .child(
                h_flex()
                    .id("keyboard-name")
                    .role(Role::Button)
                    .aria_label("Choose keyboard")
                    .test_support()
                    .h_full()
                    .min_w_0()
                    .gap_2()
                    .px_1()
                    .text_base()
                    .cursor_pointer()
                    .hover(|s| s.bg(color(theme::BG_HIGHLIGHT)))
                    .child(div().min_w_0().truncate().child(file))
                    .child(div().flex_none().text_color(color(theme::TEXT_SOFT)).child("▾"))
                    .tooltip(|window, cx| Tooltip::new(tui::shortcut_label("Choose keyboard (Ctrl+O)")).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.configuration.is_none() {
                            this.choose_keyboard(window, cx);
                        }
                    })),
            )
            .when(self.dirty(), |d| {
                d.child(
                    tui::segment("● unsaved", theme::AMBER)
                        .id("unsaved")
                        .role(Role::Button)
                        .aria_label("Save unsaved changes")
                        .test_support()
                        .cursor_pointer()
                        .hover(|s| s.bg(color(theme::BG_HIGHLIGHT)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.configuration.is_none() {
                                this.save(cx);
                                this.focus_editor(window, cx);
                            }
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                h_flex()
                    .flex_none()
                    .gap_4()
                    .pl_3()
                    .border_l_2()
                    .border_color(color(theme::BORDER))
                    .child(
                        tui::text_action("history", "History", theme::TEXT_SOFT)
                            .disabled(self.configuration.is_some())
                            .when(self.history_open, |b| b.selected(true))
                            .tooltip(tui::shortcut_label("History (Ctrl+H)"))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_history(window, cx))),
                    )
                    .child(
                        tui::text_action(
                            "save", "Save",
                            if self.git_operation.is_some() { theme::TEXT_DIM } else { theme::TEXT_SOFT },
                        )
                            .disabled(self.git_operation.is_some() || self.configuration.is_some())
                            .tooltip(tui::shortcut_label("Save (Ctrl+S, or :w)"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save(cx);
                                this.focus_editor(window, cx);
                            })),
                    )
                    .child(
                        tui::text_action(
                            "flash", "Update Keyboard",
                            if self.git_operation.is_some() { theme::TEXT_DIM } else { theme::GREEN },
                        )
                            .disabled(self.git_operation.is_some() || self.configuration.is_some())
                            .tooltip(tui::shortcut_label("Put this keymap on the keyboard, saving it first (Ctrl+U, or :flash)"))
                            .on_click(cx.listener(|this, _, window, cx| this.flash(window, cx))),
                    ),
            );
        // TitleBar adds the window buttons when the window draws its own
        // decorations, and lets the bar drag and double-click-maximise the window.
        TitleBar::new()
            .h(tui::STATUS_HEIGHT)
            .when(!cfg!(target_os = "macos"), |bar| bar.pl_0())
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
                .role(Role::Button)
                .aria_label(layer.title().to_string())
                .aria_selected(current)
                .test_support()
                .w_full()
                .gap_2()
                .px_1p5()
                .h_7()
                .cursor_pointer()
                .when(current, |d| d.bg(color(theme::BG_HIGHLIGHT)).text_color(color(theme::TEXT)))
                .when(!current, |d| d.text_color(color(theme::TEXT_SOFT)).hover(|s| s.bg(color(theme::SURFACE))))
                .child(div().w_3().flex_none().child(if current { "▸" } else { "" }))
                .child(div().flex_1().min_w_0().truncate().child(format!("{i} {}", layer.title())))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_layer(i, cx);
                    this.focus_editor(window, cx);
                }))
        });
        let body = || v_flex().w_full().pt_3().pb_2().px_2().text_sm();
        let layers_body = body().children(layers).child(
            div()
                .id("new-layer")
                .role(Role::Button)
                .aria_label("Add a layer")
                .test_support()
                .px_1p5()
                .pt_2()
                .pb_1()
                .text_color(color(theme::TEXT_SOFT))
                .cursor_pointer()
                .hover(|s| s.text_color(color(theme::TEXT)))
                .child("+ add a layer")
                .on_click(cx.listener(|this, _, window, cx| this.open_command("layer new ", window, cx))),
        );
        v_flex()
            .id("left")
            .role(Role::Region)
            .aria_label("Layers and settings")
            .test_support()
            .w(relative(0.18))
            .min_w(rems(9.25))
            .max_w(rems(15.625))
            .flex_none()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_4()
            // Room for the first pane's title, which sits on its border.
            .pt_3()
            .mt(rems(-0.75))
            .child(editor_pane("Layers", theme::GREEN, layers_body).flex_none())
            .children([
                (DefinitionKind::Combo, "Combos", "Add combo", theme::AMBER),
                (DefinitionKind::Macro, "Macros", "Add macro", theme::PURPLE),
                (DefinitionKind::ConditionalLayer, "Layer rules", "Add layer rule", theme::GREEN),
                (DefinitionKind::HoldTap, "Hold-taps", "Add hold-tap", theme::CYAN),
            ].into_iter().map(|(kind, title, add, accent)| {
                let rows = self.keymap.definitions().iter().filter(|definition| definition.kind() == kind)
                    .filter_map(|definition| {
                        let id = definition.id()?;
                        let label = self.definition_summary(definition);
                        let tooltip = if label == definition.name() {
                            label.clone()
                        } else {
                            format!("{} · {label}", definition.name())
                        };
                        Some(tui::button((title, id)).ghost().w_full().justify_start()
                            .accessibility_label(tooltip.clone())
                            .child(div().min_w_0().truncate().child(label))
                            .tooltip(tooltip)
                            .on_click(cx.listener(move |this, _, window, cx| this.edit_definition(kind, Some(id), window, cx))))
                    });
                let section = body().children(rows).child(
                    tui::button(add).ghost().justify_start().accessibility_label(add)
                        .child(div().text_color(color(theme::TEXT_SOFT)).child(add))
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_definition(kind, None, window, cx))),
                );
                editor_pane(title, accent, section).flex_none()
            }))
            .into_any_element()
    }

    fn definition_summary(&self, definition: &Definition) -> String {
        if definition.kind() == DefinitionKind::Combo {
            let keys: Option<Vec<_>> = definition.cells(Field::Keys).iter().map(|position| {
                let index = self.keymap.cell_number(position)?;
                let key = self.keymap.binding(0, index)?;
                Some(KeyLabel::for_binding(Some(key), &self.catalog).main)
            }).collect();
            if let (Some(keys), [action]) = (keys, definition.bindings()) && !keys.is_empty() {
                let result = if action.behavior == "&kp" {
                    KeyLabel::for_binding(Some(action), &self.catalog).text()
                } else {
                    action.to_source()
                };
                return format!("{} → {result}", keys.join(" + "));
            }
        }
        definition.name().replace('_', " ")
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
                .child(div().text_sm().child(tui::shortcut_label(instruction)))
                .child(
                    tui::button("tour-end")
                        .small()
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

    pub(super) fn ui_snapshot(&self, window: &Window, cx: &App) -> UiSnapshot {
        let (query, results, highlighted) = self.search_state(cx);
        UiSnapshot {
            layer: self.layer,
            selected: self.selected,
            focus: self.focus_name(window, cx),
            mode: self.mode(window, cx).label().to_lowercase(),
            capturing: self.capturing,
            query,
            results,
            highlighted,
            dirty: self.dirty(),
            status: self.log.last().map(|(_, message)| message.clone()).unwrap_or_default(),
            history_open: self.history_open,
            firmware: self.fw.debug(),
            assistant: crate::agent::snapshot(cx),
        }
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
            let snapshot = self.ui_snapshot(window, cx);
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
                    if event.click_count == 1 {
                        let encoder = this.layout_position(event.position).and_then(|xy| this.layout.hit_encoder(xy));
                        if let Some(index) = encoder {
                            this.edit_knob(index, window, cx);
                        } else if let Some(index) = this.key_at(event.position) {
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
        let editor = self.configuration.is_none().then(|| self.render_key_editor(cx)).flatten();
        let body = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .children(tour)
            .child(keyboard)
            .children(editor)
            .when(self.knob_count() > 0, |d| {
                d.child(h_flex().flex_none().flex_wrap().gap_1().px_2().pb_2().children((0..self.knob_count()).map(|index| {
                    let name = self.knob_name(index);
                    let description = self.keymap.encoder_actions(self.layer, index).map(|[cw, ccw]| {
                        format!("Clockwise {} · Counterclockwise {}", cw.to_source(), ccw.to_source())
                    }).unwrap_or_else(|| format!("Edit {name} on {}", self.layer_name()));
                    tui::button(("knob", index)).small().outline().label(name).tooltip(description)
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_knob(index, window, cx)))
                })))
            });
        editor_pane("Keymap", theme::BLUE, body)
            .flex_1().min_h(px(120.)).w_full().into_any_element()
    }

    pub(super) fn render_test_pane(&self, mode: Mode) -> Div {
        let accent = if mode == Mode::Test { mode.color() } else { theme::TEXT_SOFT };
        let input = Textarea::new(&self.typing_test)
            .accessibility_id("typing-test")
            .aria_label("Keyboard typing test")
            .disabled(self.configuration.is_some() || matches!(mode, Mode::Capture | Mode::Flash))
            .appearance(false)
            .w_full()
            .h(rems(4.25))
            .p_2();
        tui::pane("Test", accent, input).flex_none()
    }

    fn open_binding_details(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.selected else { return };
        let binding = self.current_binding().cloned();
        let words = binding.as_ref().map(|b| finder::describe(b, &self.layer_names(), &self.catalog))
            .unwrap_or_else(|| "No binding".into());
        let view = cx.entity().downgrade();
        tui::open_dialog(window, cx, move |dialog, _, _| {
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
            dialog.title(tui::screen_text(format!("Key {index} details")))
                .on_close(move |_, window, cx| {
                    close.update(cx, |this, cx| this.focus_editor(window, cx)).ok();
                })
                .child(details).footer(
                DialogFooter::new()
                    .child(tui::button("capture").ghost().label("Press a key").tooltip(tui::shortcut_label("Press a key (Ctrl+K)"))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            capture.update(cx, |this, cx| {
                                this.editor = None;
                                this.start_capture(window, cx);
                            }).ok();
                        }))
                    .child(tui::button("edit-key").label("Edit")
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            edit.update(cx, |this, cx| this.open_editor(window, cx)).ok();
                        })),
            )
        });
    }

    pub(super) fn open_activity(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        tui::open_dialog(window, cx, move |dialog, window, cx| {
            let dialog = dialog.title(tui::screen_text("Activity")).w(rems(42.5).to_pixels(window.rem_size()));
            let Some(view) = view.upgrade() else { return dialog };
            let entries = view.read(cx).log.iter().rev().map(|(time, text)| {
                h_flex()
                    .flex_none()
                    .items_start()
                    .gap_3()
                    .child(div().flex_none().text_xs().text_color(color(theme::TEXT_DIM)).child(tui::screen_text(time.clone())))
                    .child(div().flex_1().min_w_0().child(tui::screen_text(text.clone())))
            });
            dialog.child(
                v_flex().id("activity-log").role(Role::Region).aria_label("Activity log").test_support()
                    .max_h(rems(20.)).overflow_y_scroll().gap_1().children(entries),
            )
        });
    }
}
