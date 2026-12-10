//! The pieces every screen is built from: titled panes, the mode badge of the
//! status line, and the key hints along the bottom.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{FocusableExt as _, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit::base::TestTextExt as _;

use crate::theme::{self, color};

/// Keep Control shortcuts working on macOS, including those sent by assistants.
pub fn has_command_modifier(modifiers: Modifiers) -> bool {
    (modifiers.control && !modifiers.platform)
        || (cfg!(target_os = "macos") && modifiers.platform && !modifiers.control)
}

pub fn shortcut_label(text: &str) -> String {
    if cfg!(target_os = "macos") {
        text.replace("Ctrl+", "Cmd+").replace("ctrl-", "cmd-")
    } else {
        text.to_owned()
    }
}

/// Text that appears in ALI's live screen description as well as the window.
pub fn screen_text(text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    text.clone().test_text(text)
}

pub fn page_heading(text: impl Into<SharedString>) -> Div {
    div().text_xl().font_weight(FontWeight::BOLD).child(screen_text(text))
}

/// Dialog overlays render beside the shell, so give them the same body size here.
pub fn open_dialog(
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let width = rems(28.).to_pixels(window.rem_size());
        build(dialog.text_sm().p_4().w(width), window, cx)
    });
}

/// Height of the status line (the window's title bar).
pub const STATUS_HEIGHT: Rems = rems(2.25);

/// What the keys do right now, shown top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Test,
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
            Mode::Test => "TEST",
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
            Mode::Test | Mode::Find | Mode::Setup | Mode::Welcome => theme::CYAN,
        }
    }
}

/// A bordered box with its title set into the top border. Size the returned
/// element; `body` fills the box.
pub fn pane(title: impl Into<SharedString>, accent: u32, body: impl IntoElement) -> Div {
    bordered(title.into(), accent, false, body)
}

pub fn editor_pane(title: impl Into<SharedString>, accent: u32, body: impl IntoElement) -> Div {
    bordered(title.into(), accent, true, body)
}

fn bordered(title: SharedString, accent: u32, strong_border: bool, body: impl IntoElement) -> Div {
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
                .when(strong_border, |d| d.border_2())
                .border_color(color(theme::BORDER))
                .child(body),
        )
        // After the box: GPUI draws a border over what is inside it.
        .child(
            div()
                .absolute()
                .top(rems(-0.625))
                .left_2()
                .px_1p5()
                .line_height(rems(1.25))
                .bg(color(theme::BG))
                .text_color(color(accent))
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .max_w(relative(0.9))
                .truncate()
            .child(screen_text(title)),
        )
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

pub fn text_action(id: &'static str, label: &'static str, tone: u32) -> Button {
    button(id)
        .text()
        .small()
        .text_color(color(tone))
        .label(label)
}

pub fn mode_badge(mode: Mode) -> Div {
    div()
        .flex_none()
        .h_full()
        .flex()
        .items_center()
        .px_3()
        .bg(color(mode.color()))
        .text_color(color(theme::BG_DARK))
        .text_sm()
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
        .px_3()
        .text_xs()
        .text_color(color(text_color))
        .whitespace_nowrap()
        .child(text.into())
}

/// "enter edit": a key and what it does.
pub fn hint(key: impl Into<SharedString>, label: impl Into<SharedString>) -> Div {
    h_flex()
        .flex_none()
        .gap_1p5()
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
        .px_1p5()
        .py_0p5()
        .cursor_pointer()
        .hover(|s| s.bg(color(theme::BG_HIGHLIGHT)))
}

/// The bar the hints sit in.
pub fn hint_bar() -> Div {
    h_flex()
        .flex_none()
        .h_8()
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
