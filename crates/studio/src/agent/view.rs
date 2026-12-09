use std::path::PathBuf;

use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::*;
use serde_json::{Value, json};

use super::setup_command;

struct ActiveSetup(WeakEntity<Setup>);

impl Global for ActiveSetup {}

pub(crate) fn snapshot(cx: &App) -> Value {
    let setup = cx.try_global::<ActiveSetup>().and_then(|state| state.0.upgrade());
    json!({ "open": setup.is_some() })
}

pub(crate) fn open_setup(socket: Result<PathBuf, String>, window: &mut Window, cx: &mut App) {
    let command = socket.and_then(|socket| {
        let executable = appimage()
            .or_else(|| std::env::current_exe().ok())
            .ok_or_else(|| "Could not find the ALI executable.".to_owned())?;
        Ok(setup_command(&executable, &socket).into())
    });
    let view = cx.new(|_| Setup { command });
    cx.set_global(ActiveSetup(view.downgrade()));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.title("Assistant setup").child(view.clone())
    });
}

struct Setup {
    command: Result<SharedString, String>,
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let command = match &self.command {
            Ok(command) => command.clone(),
            Err(message) => return v_flex().child(message.clone()),
        };

        v_flex()
            .gap_2()
            .child(
                div()
                    .id("mcp-command")
                    .min_w_0()
                    .overflow_x_scroll()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .p_3()
                    .text_sm()
                    .whitespace_normal()
                    .child(command.clone()),
            )
            .child(
                div().flex().justify_end().child(
                    Clipboard::new("copy-mcp-command")
                        .small()
                        .label("Copy")
                        .accessibility_label("Copy MCP setup command")
                        .value(command),
                ),
            )
    }
}

/// The outer AppImage, including when started through the `ali` symlink.
/// Desktop apps can inherit APPIMAGE from the terminal that launched them.
fn appimage() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDIR")?);
    if std::env::current_exe().ok()? != dir.join("usr/bin/zmk-keymap-studio").canonicalize().ok()? {
        return None;
    }
    PathBuf::from(std::env::var_os("APPIMAGE")?).canonicalize().ok()
}
