use std::os::unix::{net::UnixStream, process::CommandExt as _};
use std::path::PathBuf;
use std::process::Command;

use super::Status;

fn autostart() -> PathBuf {
    crate::settings::config_dir()
        .with_file_name("autostart")
        .join("ali-layout-shortcut.desktop")
}

fn programs() -> Option<(PathBuf, PathBuf, bool)> {
    if let Some(image) = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    {
        return Some((image.clone(), image, true));
    }
    let app = std::env::current_exe().ok()?;
    let helper = app.with_file_name("ali-layout-shortcut");
    helper.is_file().then_some((helper, app, false))
}

pub(super) fn status() -> Status {
    if autostart().is_file() {
        return Status::Enabled;
    }
    if programs().is_some() {
        Status::Off
    } else {
        Status::Unavailable
    }
}

pub(super) fn hint() -> &'static str {
    "Ctrl + Alt + K by default"
}

pub(super) fn error() -> Option<String> {
    std::fs::read_to_string(crate::settings::config_dir().join("layout-shortcut-error"))
        .ok()
        .filter(|message| !message.is_empty())
}

fn desktop_arg(value: &str) -> Option<String> {
    if value.contains(['\n', '\r']) {
        return None;
    }
    let mut args = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => args.push_str("\\\\\\\\"),
            '"' | '$' | '`' => {
                args.push_str("\\\\");
                args.push(c);
            }
            '%' => args.push_str("%%"),
            _ => args.push(c),
        }
    }
    args.push('"');
    Some(args)
}

pub(super) fn set_enabled(enabled: bool) -> Result<(), String> {
    let directory = crate::settings::config_dir();
    let entry = autostart();
    let error = |e| format!("Couldn't change the layout shortcut: {e}");
    if enabled {
        let (helper, app, is_image) =
            programs().ok_or("Install ALI to enable the layout shortcut.")?;
        let mut command = Command::new(&helper);
        let mut args = vec![helper.as_os_str()];
        if is_image {
            command.arg("--layout-listen");
            args.push(std::ffi::OsStr::new("--layout-listen"));
        }
        command.args([&app, &directory, &entry]);
        args.extend([app.as_os_str(), directory.as_os_str(), entry.as_os_str()]);
        let exec = args
            .iter()
            .map(|arg| arg.to_str().and_then(desktop_arg))
            .collect::<Option<Vec<_>>>()
            .ok_or("The app path can't be used for a login item.")?
            .join(" ");
        let desktop =
            format!("[Desktop Entry]\nType=Application\nName=ALI Layout Shortcut\nExec={exec}\n");
        std::fs::create_dir_all(entry.parent().unwrap()).map_err(error)?;
        crate::debug_state::write_atomic(&entry, desktop.as_bytes()).map_err(error)?;
        let _ = std::fs::remove_file(directory.join("layout-shortcut-error"));
        match command.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(entry);
                Err(error(e))
            }
        }
    } else {
        match std::fs::remove_file(entry) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(error(e)),
        }
        let _ = UnixStream::connect(directory.join("layout-shortcut.sock"));
        let _ = std::fs::remove_file(directory.join("layout-shortcut-error"));
        Ok(())
    }
}

pub(crate) fn exec_helper() -> std::io::Error {
    let program = std::env::current_exe();
    match program {
        Ok(app) => Command::new(app.with_file_name("ali-layout-shortcut"))
            .args(std::env::args_os().skip(2))
            .exec(),
        Err(error) => error,
    }
}
