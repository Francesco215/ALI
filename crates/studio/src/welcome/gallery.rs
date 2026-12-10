//! The bundled shape gallery shown during keyboard setup.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use zmk_core::catalog::Catalog;
use zmk_core::layout::PhysicalLayout;

use super::{Page, Step, Welcome, centered};
use crate::keyboard::{KEY_GAP, KeyboardTransform, fill_polygon, key_outline};
use crate::settings::{LayoutChoice, Settings};
use crate::theme::{self, color};
use crate::tui::{self, focused_pane, pane};

#[derive(Clone, Copy, PartialEq)]
struct Shape {
    board: &'static str,
    layout: &'static PhysicalLayout,
}

impl Shape {
    fn title(self) -> String {
        let board = self.board
            .split_once('/')
            .map_or(self.board, |(_, board)| board)
            .trim_end_matches("_rotated");
        let words = |name: &str| {
            name.split('_')
                .filter_map(|word| {
                    let mut chars = word.chars();
                    Some(chars.next()?.to_uppercase().chain(chars).collect::<String>())
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let name = match board {
            "klor" => "KLOR".into(),
            "tbkmini" => "TBK Mini".into(),
            _ => board.split('/').map(words).collect::<Vec<_>>().join(" · "),
        };
        let variant = match (board, self.layout.name.as_str()) {
            ("corne", "LAYOUT_split_3x5_3") => "5 columns".into(),
            ("corne", "LAYOUT_split_3x5_3_ex2") => "5 columns + 2".into(),
            ("corne", "LAYOUT_split_3x6_3_ex2") => "6 columns + 2".into(),
            ("klor", layout) => words(layout.trim_start_matches("LAYOUT_")),
            ("menura", layout) => layout.trim_start_matches("menura_").trim_end_matches("_layout").replace('_', " "),
            _ => String::new(),
        };
        if variant.is_empty() {
            name
        } else {
            format!("{name} · {variant}")
        }
    }

    fn preview(self, selected: bool, compatible: bool) -> impl IntoElement {
        let layout = self.layout;
        let bounds = layout.bounds();
        let face = color(if selected { theme::GREEN } else { theme::BORDER_STRONG });
        let face = if compatible { face } else { face.opacity(0.65) };
        canvas(|_, _, _| {}, move |area, _, window, _| {
            let transform = KeyboardTransform::fit_padded(area, bounds, 4.0);
            for key in &layout.keys {
                fill_polygon(&key_outline(key, KEY_GAP, &transform), face, window);
            }
        })
        .w_full()
        .h(px(76.))
    }
}

pub(super) struct ShapeGallery {
    pub(super) search: Entity<InputState>,
    highlighted: Option<Shape>,
    scroll: ScrollHandle,
}

impl ShapeGallery {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Welcome>) -> Self {
        Self {
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search keyboards…")),
            highlighted: None,
            scroll: ScrollHandle::new(),
        }
    }
}

fn columns(window: &Window) -> usize {
    let width = window.viewport_size().width.as_f32();
    if width >= 640.0 { 3 } else if width >= 420.0 { 2 } else { 1 }
}

impl Welcome {
    pub(super) fn open_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview.is_none() {
            return;
        }
        self.gallery.highlighted = None;
        self.gallery.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.step(Step::Gallery, window, cx);
        self.refresh_gallery(window, cx);
    }

    fn preview_keys(&self) -> usize {
        self.preview.as_ref().and_then(|p| p.keymap.layers().first()).map_or(0, |l| l.bindings.len())
    }

    /// Browsing includes other key counts for reference. Searching only shows
    /// shapes that can be used with this keymap.
    fn gallery_results(&self, cx: &App) -> (Vec<Shape>, Vec<Shape>) {
        let query = self.gallery.search.read(cx).value();
        let browsing = query.trim().is_empty();
        let keys = self.preview_keys();
        let (mut matches, others): (Vec<_>, Vec<_>) = Catalog::bundled().search_shapes(&query, keys)
            .into_iter()
            .map(|(board, layout)| Shape { board, layout })
            .filter(|shape| browsing || shape.layout.keys.len() == keys)
            .partition(|shape| shape.layout.keys.len() == keys);
        if browsing
            && let Some(preview) = &self.preview
            && let Some(index) = matches.iter().position(|shape| *shape.layout == preview.layout)
        {
            matches[..=index].rotate_right(1);
        }
        (matches, others)
    }

    pub(super) fn refresh_gallery(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (matches, _) = self.gallery_results(cx);
        let index = matches.iter().position(|shape| Some(*shape) == self.gallery.highlighted).unwrap_or(0);
        self.gallery.scroll.set_offset(point(px(0.), px(0.)));
        self.highlight_shape(&matches, index, window, cx);
    }

    fn highlight_shape(&mut self, matches: &[Shape], index: usize, window: &Window, cx: &mut Context<Self>) {
        self.gallery.highlighted = matches.get(index).copied();
        if self.gallery.highlighted.is_some() {
            // The first item in the scroll view is the result count.
            self.gallery.scroll.scroll_to_item(1 + index / columns(window));
        }
        cx.notify();
    }

    pub(super) fn confirm_shape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shape) = self.gallery.highlighted else { return };
        if self.preview_keys() != shape.layout.keys.len() {
            return;
        }
        let Some(path) = self.chosen_path().and_then(|p| p.canonicalize().ok()) else { return };
        let Some(preview) = &mut self.preview else { return };
        Settings::update(|settings| {
            settings.layouts.insert(path, LayoutChoice::Bundled {
                board: shape.board.to_string(),
                variant: shape.layout.name.clone(),
            });
        });
        self._layout = None;
        preview.layout = shape.layout.clone();
        preview.fallback_grid = false;
        preview.manually_chosen = true;
        self.step(Step::Shape, window, cx);
    }

    pub(super) fn gallery_keystroke(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !matches!(self.page, Page::Step(Step::Gallery))
            || !self.focus.contains_focused(window, cx)
            || key.modifiers.modified()
        {
            return false;
        }
        if key.key == "escape" {
            self.back(window, cx);
            return true;
        }
        if !self.gallery.search.read(cx).focus_handle(cx).contains_focused(window, cx) {
            return false;
        }
        let delta = match key.key.as_str() {
            "up" => -1,
            "down" => 1,
            _ => return false,
        };
        let (matches, _) = self.gallery_results(cx);
        if let Some(index) = matches.iter().position(|shape| Some(*shape) == self.gallery.highlighted) {
            let next = (index as isize + delta).rem_euclid(matches.len() as isize) as usize;
            self.highlight_shape(&matches, next, window, cx);
        }
        true
    }

    pub(super) fn gallery_debug_state(&self, cx: &App) -> Value {
        let (matches, others) = self.gallery_results(cx);
        json!({
            "name": "gallery",
            "query": self.gallery.search.read(cx).value().to_string(),
            "matches": matches.iter().map(|shape| shape.title()).collect::<Vec<_>>(),
            "highlighted": self.gallery.highlighted.map(Shape::title),
            "other_count": others.len(),
        })
    }

    pub(super) fn render_gallery(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (matches, others) = self.gallery_results(cx);
        let columns = columns(window);
        let outside_results = if columns == 3 { 178. } else { 198. };
        let height = (window.viewport_size().height - px(outside_results)).clamp(px(112.), px(498.));
        let count = match matches.len() {
            0 => format!("No matching shapes for {} keys.", self.preview_keys()),
            1 => "1 matching shape".into(),
            n => format!("{n} matching shapes"),
        };
        let heading = |label: String| div().flex_none().text_xs().text_color(color(theme::TEXT_SOFT)).child(label);
        let results = v_flex()
            .id("shape-results")
            .w_full()
            .h(height)
            .flex_none()
            .overflow_y_scroll()
            .track_scroll(&self.gallery.scroll)
            .gap_2()
            .pr_2()
            .child(heading(count))
            .children(self.gallery_rows(&matches, columns, true, cx))
            .when(!others.is_empty(), |d| {
                d.child(heading("Other key counts".into()).pt_2())
                    .children(self.gallery_rows(&others, columns, false, cx))
            })
            .vertical_scrollbar(&self.gallery.scroll);
        let confirm = self.gallery.highlighted.map_or_else(
            || "Use this shape".into(),
            |shape| format!("Use {} · enter", shape.title()),
        );
        let shortcuts = h_flex()
            .flex_none()
            .gap_2()
            .child(self.back_button(cx).small())
            .child(tui::hint("↑ ↓", "move"));
        let actions = h_flex()
            .min_w_0()
            .justify_end()
            .gap_2()
            .child(
                Button::new("layout-file")
                    .ghost()
                    .small()
                    .label("Open a layout file…")
                    .on_click(cx.listener(|this, _, window, cx| this.choose_layout(window, cx))),
            )
            .child(self.primary(confirm, cx).small().min_w_0().flex_shrink_1().disabled(self.gallery.highlighted.is_none()));
        let buttons = if columns == 3 {
            h_flex().justify_between().gap_2().child(shortcuts).child(actions)
        } else {
            v_flex().gap_1().child(shortcuts).child(actions)
        };
        let body = v_flex()
            .w_full()
            .px_5()
            .py_4()
            .gap_3()
            .child(Input::new(&self.gallery.search))
            .child(results)
            .when_some(self.message.clone(), |d, message| {
                d.child(div().text_sm().text_color(color(theme::RED)).child(message))
            })
            .child(buttons);
        centered(focused_pane(format!("Setup · {} of 3", Step::Gallery.number()), theme::GREEN, body)
            .w(px(806.)).max_w(relative(0.96)))
    }

    fn gallery_rows(&self, shapes: &[Shape], columns: usize, compatible: bool, cx: &mut Context<Self>) -> Vec<Div> {
        shapes.chunks(columns)
            .map(|row| {
                let mut cards = h_flex().w_full().gap_3().flex_none();
                for &shape in row {
                    let selected = compatible && self.gallery.highlighted == Some(shape);
                    let name = shape.title();
                    let tone = if selected {
                        theme::GREEN
                    } else if compatible {
                        theme::TEXT
                    } else {
                        theme::TEXT_SOFT
                    };
                    let content = v_flex()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .child(shape.preview(selected, compatible))
                        .when(!compatible, |d| {
                            d.child(div().text_xs().text_right().text_color(color(theme::TEXT_DIM))
                                .child(format!("{} keys", shape.layout.keys.len())))
                        });
                    let card = div().w_full().pt(px(9.)).child(pane(name.clone(), tone, content));
                    let cell = div().flex_1().min_w_0();
                    cards = if compatible {
                        let id = SharedString::from(format!("{}:{}", shape.board, shape.layout.name));
                        cards.child(cell.child(
                            Button::new(id)
                                .text()
                                .w_full()
                                .tab_stop(false)
                                .toggled(selected)
                                .accessibility_label(name)
                                .child(card)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.gallery.highlighted = Some(shape);
                                    this.focus_page(window, cx);
                                    cx.notify();
                                })),
                        ))
                    } else {
                        cards.child(cell.child(card))
                    };
                }
                cards.children((row.len()..columns).map(|_| div().flex_1()))
            })
            .collect()
    }
}
