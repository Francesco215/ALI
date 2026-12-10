//! The pieces every screen is built from: titled panes, the mode badge of the
//! status line, and the key hints along the bottom.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{FocusableExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit::base::TestTextExt as _;

use crate::theme::{self, color};

/// Text that appears in ALI's live screen description as well as the window.
pub fn screen_text(text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    text.clone().test_text(text)
}

/// Height of the status line (the window's title bar).
pub const STATUS_HEIGHT: f32 = 34.0;
/// Height of the hint bar and the command line.
pub const HINT_HEIGHT: f32 = 30.0;

/// What the keys do right now, shown top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Edit,
    Command,
    Find,
    Capture,
    Flash,
    Setup,
    Welcome,
}

impl Mode {
    /// "NORMAL"; lower-cased, it is the `mode` of `--debug-state`.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Edit => "EDIT",
            Mode::Command => "COMMAND",
            Mode::Find => "FIND",
            Mode::Capture => "PRESS A KEY",
            Mode::Flash => "FLASH",
            Mode::Setup => "SETUP",
            Mode::Welcome => "OPEN",
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Mode::Normal => theme::BLUE,
            Mode::Edit => theme::GREEN,
            Mode::Command | Mode::Capture => theme::AMBER,
            Mode::Flash => theme::PURPLE,
            Mode::Find | Mode::Setup | Mode::Welcome => theme::CYAN,
        }
    }
}

/// A bordered box with its title set into the top border. Size the returned
/// element; `body` fills the box.
pub fn pane(title: impl Into<SharedString>, accent: u32, body: impl IntoElement) -> Div {
    bordered(title.into(), accent, None, body)
}

pub fn editor_pane(title: impl Into<SharedString>, accent: u32, text: Pixels, body: impl IntoElement) -> Div {
    bordered(title.into(), accent, Some(text), body)
}

fn bordered(title: SharedString, accent: u32, text: Option<Pixels>, body: impl IntoElement) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_auto()
                .min_h_0()
                .w_full()
                .border_1()
                .when(text.is_some(), |d| d.border_2())
                .border_color(color(theme::BORDER))
                .child(body),
        )
        // After the box: GPUI draws a border over what is inside it.
        .child(
            div()
                .absolute()
                .top(px(-9.))
                .left(px(10.))
                .px(px(6.))
                .line_height(px(18.))
                .when_some(text, |d, text| {
                    d.top(-text * 0.6).line_height(text * 1.2).text_size(text)
                })
                .bg(color(theme::BG))
                .text_color(color(accent))
                .when(text.is_none(), |d| d.text_xs())
                .font_weight(FontWeight::BOLD)
                .max_w(relative(0.9))
                .truncate()
            .child(screen_text(title)),
        )
}

/// Scale the editor chrome with the available width. Keycap legends are sized by the drawing.
pub fn editor_text(window: &Window) -> Pixels {
    (window.viewport_size().width * 0.0155).clamp(px(12.), px(22.))
}

pub fn button(id: impl Into<ElementId>) -> Button {
    Button::new(id).focus_ring(false).focus_visible(|style| style.underline())
}

pub fn checkbox(id: impl Into<ElementId>) -> Checkbox {
    Checkbox::new(id).focus_ring(false).focus_visible(|style| style.underline())
}

/// A terminal input with a baseline and the native text caret for focus.
pub fn input(state: &Entity<InputState>) -> Input {
    Input::new(state).appearance(false).border_b_1().border_color(color(theme::BORDER))
}

pub fn text_action(id: &'static str, label: &'static str, text: Pixels, tone: u32) -> Button {
    button(id)
        .text()
        .accessibility_label(label)
        .child(div().text_size(text).text_color(color(tone)).child(label))
}

pub fn mode_badge(mode: Mode) -> Div {
    div()
        .flex_none()
        .h_full()
        .flex()
        .items_center()
        .px(px(14.))
        .bg(color(mode.color()))
        .text_color(color(theme::BG_DARK))
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .child(mode.label())
}

/// A piece of the status line.
pub fn segment(text: impl Into<SharedString>, text_color: u32) -> Div {
    div()
        .flex_none()
        .h_full()
        .flex()
        .items_center()
        .px(px(12.))
        .text_xs()
        .text_color(color(text_color))
        .whitespace_nowrap()
        .child(text.into())
}

/// "enter edit": a key and what it does.
pub fn hint(key: impl Into<SharedString>, label: impl Into<SharedString>) -> Div {
    h_flex()
        .flex_none()
        .gap(px(6.))
        .text_xs()
        .whitespace_nowrap()
        .child(div().text_color(color(theme::BLUE)).child(key.into()))
        .child(div().text_color(color(theme::TEXT_DIM)).child(screen_text(label)))
}

/// A hint that can also be clicked.
pub fn hint_button(
    id: &'static str,
    key: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> gpui_kit::base::test_support::Observed<Stateful<Div>> {
    let label = label.into();
    hint(key, label.clone())
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .test_support()
        .px(px(6.))
        .py(px(2.))
        .cursor_pointer()
        .hover(|s| s.bg(color(theme::BG_HIGHLIGHT)))
}

/// The bar the hints sit in.
pub fn hint_bar() -> Div {
    h_flex()
        .flex_none()
        .h(px(HINT_HEIGHT))
        .w_full()
        .px(px(8.))
        .gap(px(10.))
        .items_center()
        .overflow_hidden()
        .bg(color(theme::BG_DARK))
}

/// A label and its value, as in a key's details.
pub fn row(label: impl Into<SharedString>, value: impl Into<SharedString>, value_color: u32) -> Div {
    h_flex()
        .w_full()
        .gap(px(10.))
        .text_sm()
        .child(div().flex_none().w(px(92.)).text_color(color(theme::TEXT_DIM)).child(screen_text(label)))
        .child(div().flex_1().min_w_0().truncate().text_color(color(value_color)).child(screen_text(value)))
}

/// A progress bar, `fraction` of it filled.
pub fn bar(fraction: f32) -> Div {
    div().w_full().h(px(10.)).bg(color(theme::SURFACE)).child(
        div().h_full().bg(color(theme::AMBER)).w(relative(fraction.clamp(0.0, 1.0))),
    )
}
