//! `ali [<file.keymap>] [--layout <info.json>] [--layout-name <name>] [--debug-state <file.json>]`
//!
//! Without a keymap it reopens the last one; on a first run it sets up step
//! by step.

mod agent;
mod app_update;
mod commands;
mod debug_state;
mod discover;
mod finder;
mod firmware;
mod github;
mod illustration;
mod keyboard;
mod layout_reference;
mod layout_shortcut;
mod layouts;
mod save;
mod settings;
mod shell;
mod splash;
mod studio;
mod theme;
mod tui;
mod welcome;

use std::path::PathBuf;
use std::process::ExitCode;

use gpui_kit::*;

use crate::settings::Settings;
use crate::shell::{Launch, Shell, Start};

const APP_NAME: &str = "ALI";
const USAGE: &str =
    "usage: ali [<file.keymap>] [--layout <info.json>] [--layout-name <name>] [--debug-state <file.json>]";

// The icons the app uses beyond gpui-kit's default set.
gpui_kit::assets::icon_assets!(ExtraIcons, [Keyboard, Usb, Cable, Download, CircleCheckBig, RotateCw, PlugZap, CloudDownload]);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

struct Args {
    keymap: Option<PathBuf>,
    launch: Launch,
}

fn parse_args() -> std::result::Result<Args, String> {
    let mut keymap = None;
    let mut launch = Launch::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            "--layout" => launch.layout = Some(PathBuf::from(value("--layout")?)),
            "--layout-name" => launch.layout_name = Some(value("--layout-name")?),
            "--debug-state" => launch.debug_state = Some(PathBuf::from(value("--debug-state")?)),
            "-h" | "--help" => return Err(String::new()),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other if keymap.is_none() => keymap = Some(PathBuf::from(other)),
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    Ok(Args { keymap, launch })
}

/// Whether an X11 or Wayland display server is named in the environment.
fn has_display() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
}

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--layout-listen")) {
        eprintln!("Couldn't start the layout shortcut: {}", layout_shortcut::exec_helper());
        return ExitCode::FAILURE;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--show-layout")) {
        if cfg!(target_os = "linux") && !has_display() {
            eprintln!("Couldn't show the layout without a display.");
            return ExitCode::FAILURE;
        }
        layout_reference::show();
        return ExitCode::SUCCESS;
    }
    let mut command = std::env::args_os().skip(1);
    if command.next().as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
        let Some(socket) = command.next().filter(|_| command.next().is_none()) else {
            eprintln!("usage: ali --mcp <socket>");
            return ExitCode::from(2);
        };
        return match agent::run(std::path::Path::new(&socket)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ALI assistant connection: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let args = match parse_args() {
        Ok(args) => args,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("error: {msg}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    // An explicit keymap must load (an error is reported, as before);
    // the remembered one falls back to the welcome screen.
    let start = match &args.keymap {
        Some(path) => match shell::load(path, &args.launch) {
            Ok(loaded) => Start::Keymap { path: path.clone(), loaded },
            Err(msg) => {
                eprintln!("error: {msg}");
                return ExitCode::FAILURE;
            }
        },
        None => match Settings::load().last_keymap {
            Some(path) => match shell::load(&path, &args.launch) {
                Ok(loaded) => Start::Keymap { path, loaded },
                Err(msg) => Start::Welcome { message: Some(msg), first_run: false },
            },
            None => Start::Welcome { message: None, first_run: true },
        },
    };
    // Without any display server GPUI would start headless and wait forever
    // for a window that never opens.
    if cfg!(target_os = "linux") && !has_display() {
        eprintln!("error: no display found (neither DISPLAY nor WAYLAND_DISPLAY is set)");
        return ExitCode::FAILURE;
    }

    let launch = args.launch;
    gpui_kit::application().with_assets(AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        #[cfg(target_os = "macos")]
        Shell::install_menu(cx);
        theme::install(cx);
        let options = WindowOptions {
            // Match the existing desktop entry so launchers still group this window.
            app_id: Some("zmk-keymap-studio".into()),
            #[cfg(target_os = "linux")]
            icon: image::load_from_memory_with_format(
                include_bytes!("../../../packaging/linux/ali.png"),
                image::ImageFormat::Png,
            )
            .ok()
            .map(|icon| {
                // Keep this small enough for a single X11 property request.
                std::sync::Arc::new(icon.thumbnail(128, 128).into_rgba8())
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1400.), px(900.)),
                cx,
            ))),
            // GNOME on Wayland needs client-drawn window buttons. The title
            // bar also leaves room for the native buttons on macOS.
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                ..component::TitleBar::title_bar_options()
            }),
            window_decorations: Some(WindowDecorations::Client),
            ..component::TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Shell::new(start, launch, window, cx)))
            .expect("failed to open window");
        cx.activate(true);
    });
    ExitCode::SUCCESS
}
