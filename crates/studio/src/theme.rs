//! The look: a terminal-style dark theme (Tokyo Night colours) in JetBrains
//! Mono. The same colours are given to gpui-component's theme, so its inputs,
//! buttons, checkboxes and dialogs match the panes drawn here.

use std::borrow::Cow;

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::*;
use serde_json::json;

pub const BG: u32 = 0x1a1b26;
/// The status line, the hint bar, and other chrome around the panes.
pub const BG_DARK: u32 = 0x16161e;
/// The highlighted row of a list.
pub const BG_HIGHLIGHT: u32 = 0x283457;
/// Key caps and cards.
pub const SURFACE: u32 = 0x24283b;
pub const BORDER: u32 = 0x3b4261;
pub const BORDER_STRONG: u32 = 0x414868;
pub const TEXT: u32 = 0xc0caf5;
pub const TEXT_SOFT: u32 = 0x9aa5ce;
/// Labels and secondary text. Light enough to read on [`BG`] (4.5:1).
pub const TEXT_DIM: u32 = 0x7f87b0;
pub const BLUE: u32 = 0x7aa2f7;
pub const CYAN: u32 = 0x7dcfff;
pub const GREEN: u32 = 0x9ece6a;
pub const AMBER: u32 = 0xe0af68;
pub const PURPLE: u32 = 0xbb9af7;
pub const RED: u32 = 0xf7768e;

/// The family name inside the embedded font files.
pub const FONT: &str = "JetBrains Mono";

const NAME: &str = "Keymap Studio";

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn alpha(hex: u32, a: f32) -> Hsla {
    let mut c = color(hex);
    c.a = a;
    c
}

fn css(hex: u32) -> String {
    format!("#{hex:06x}")
}

pub fn load_font(cx: &App) -> bool {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../../data/fonts/JetBrainsMono-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../../../data/fonts/JetBrainsMono-Bold.ttf").as_slice()),
    ];
    // Without the font the theme keeps the system's: naming a family that
    // isn't there would break text layout.
    match cx.text_system().add_fonts(fonts) {
        Ok(()) => true,
        Err(err) => {
            eprintln!("could not load the {FONT} font: {err}");
            false
        }
    }
}

/// Load the font and make this the app's theme. Call once, after
/// `gpui_kit::init`.
pub fn install(cx: &mut App) {
    let has_font = load_font(cx);
    let colors: [(&str, String); 46] = [
        ("background", css(BG)),
        ("foreground", css(TEXT)),
        ("border", css(BORDER)),
        ("window.border", css(BORDER)),
        ("overlay", "#0b0b12b3".to_string()),
        ("accent.background", css(BG_HIGHLIGHT)),
        ("accent.foreground", css(TEXT)),
        ("muted.background", css(SURFACE)),
        ("muted.foreground", css(TEXT_DIM)),
        ("popover.background", css(BG)),
        ("popover.foreground", css(TEXT)),
        ("primary.background", css(GREEN)),
        ("primary.foreground", css(BG_DARK)),
        ("primary.hover.background", "#b4e384".to_string()),
        ("primary.active.background", "#8bbf58".to_string()),
        ("secondary.background", css(SURFACE)),
        ("secondary.foreground", css(TEXT)),
        ("secondary.hover.background", "#2f344d".to_string()),
        ("secondary.active.background", css(BG_HIGHLIGHT)),
        ("danger.background", css(RED)),
        ("danger.foreground", css(BG_DARK)),
        ("success.background", css(GREEN)),
        ("success.foreground", css(BG_DARK)),
        ("warning.background", css(AMBER)),
        ("warning.foreground", css(BG_DARK)),
        ("info.background", css(CYAN)),
        ("info.foreground", css(BG_DARK)),
        ("input.border", css(BORDER_STRONG)),
        ("ring", css(BLUE)),
        ("caret", css(TEXT)),
        ("selection.background", "#3d59a180".to_string()),
        ("link", css(BLUE)),
        ("link.hover", css(CYAN)),
        ("link.active", css(CYAN)),
        ("list.background", css(BG)),
        ("list.active.background", css(BG_HIGHLIGHT)),
        ("list.active.border", css(BLUE)),
        ("sidebar.background", css(BG_DARK)),
        ("sidebar.foreground", css(TEXT)),
        ("sidebar.border", css(BORDER)),
        ("title_bar.background", css(BG_DARK)),
        ("title_bar.border", css(BG_DARK)),
        ("progress_bar.background", css(AMBER)),
        ("scrollbar.background", "#00000000".to_string()),
        ("scrollbar.thumb.background", "#41486899".to_string()),
        ("scrollbar.thumb.hover.background", css(BORDER_STRONG)),
    ];
    let colors: serde_json::Map<String, serde_json::Value> =
        colors.into_iter().map(|(k, v)| (k.to_string(), v.into())).collect();
    let mut theme = json!({
        "name": NAME,
        "mode": "dark",
        "font.size": 16,
        "mono_font.size": 14,
        "radius": 0,
        "radius.lg": 0,
        "window.radius": 0,
        "shadow": false,
        "colors": colors,
    });
    if has_font {
        theme["font.family"] = json!(FONT);
        theme["mono_font.family"] = json!(FONT);
    }
    let set = json!({ "name": NAME, "themes": [theme] }).to_string();
    ThemeRegistry::global_mut(cx).load_themes_from_str(&set).expect("the built-in theme is valid");
    let config = ThemeRegistry::global(cx).themes()[NAME].clone();
    // The first change creates the theme; the second loads ours into it.
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::global_mut(cx).dark_theme = config;
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::global_mut(cx).focus_ring = false;
}
