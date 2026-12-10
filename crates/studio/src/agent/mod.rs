//! Expose ALI's local tools to the user's assistant.

mod bridge;
mod protocol;
mod surface;
mod view;

use std::path::Path;

pub(crate) use bridge::Bridge;
pub(crate) use protocol::{PathTarget, ToolCall, run};
pub(crate) use surface::AppSurface;
pub(crate) use view::{open_setup, snapshot};

pub const SHORTCUT: &str = "Ctrl+Shift+A";
const SERVER: &str = "ali-keymap-studio";

pub fn is_shortcut(keystroke: &gpui_kit::Keystroke) -> bool {
    let m = keystroke.modifiers;
    crate::tui::has_command_modifier(m) && m.shift && !m.alt && keystroke.key.eq_ignore_ascii_case("a")
}

fn setup_command(executable: &Path, socket: &Path) -> String {
    let quote = |path: &Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\"'\"'"));
    format!("mcp add {SERVER} -- {} --mcp {}", quote(executable), quote(socket))
}
