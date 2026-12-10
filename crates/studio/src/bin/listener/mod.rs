use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod x11;

pub(super) fn run() -> ExitCode {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(app), Some(directory), Some(autostart), None) =
        (args.next(), args.next(), args.next(), args.next())
    else {
        return ExitCode::from(2);
    };
    if !autostart.is_file() {
        return ExitCode::SUCCESS;
    }
    let problem = directory.join("layout-shortcut-error");
    match listen(&app, &directory, &autostart) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if autostart.is_file() {
                let _ = std::fs::write(
                    problem,
                    format!("Couldn't enable the layout shortcut. {error}"),
                );
            }
            ExitCode::FAILURE
        }
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn listen(app: &Path, directory: &Path, autostart: &Path) -> Result<()> {
    std::fs::create_dir_all(directory)?;
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("layout-shortcut-listener.lock"))?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let socket = directory.join("layout-shortcut.sock");
    let _ = std::fs::remove_file(&socket);
    let stop = UnixListener::bind(&socket)?;
    let _socket = Socket(socket);
    if !autostart.is_file() {
        return Ok(());
    }
    let _ = std::fs::remove_file(directory.join("layout-shortcut-error"));
    let mut request = OverlayProcess {
        app,
        running: Arc::new(AtomicBool::new(false)),
    };
    let wayland = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()));
    if wayland {
        smol::block_on(portal(stop, &mut request))
    } else {
        x11::listen(stop, &mut request)
    }
}

struct Socket(PathBuf);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct OverlayProcess<'a> {
    app: &'a Path,
    running: Arc<AtomicBool>,
}

impl OverlayProcess<'_> {
    fn show(&mut self) {
        if self.running.load(Ordering::Acquire) {
            return;
        }
        match Command::new(self.app).arg("--show-layout").spawn() {
            Ok(mut child) => {
                self.running.store(true, Ordering::Release);
                let running = self.running.clone();
                std::thread::spawn(move || {
                    let _ = child.wait();
                    running.store(false, Ordering::Release);
                });
            }
            Err(error) => eprintln!("Couldn't show the layout: {error}"),
        }
    }
}

async fn portal(stop: UnixListener, overlay: &mut OverlayProcess<'_>) -> Result<()> {
    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
    use futures::{FutureExt as _, StreamExt as _, pin_mut, select};

    stop.set_nonblocking(true)?;
    let stop = smol::Async::new(stop)?;
    let portal = GlobalShortcuts::new()
        .await
        .map_err(|_| "This desktop doesn't provide global shortcuts to ALI.")?;
    let session = portal.create_session(Default::default()).await?;
    let session_path: String = serde_json::from_value(serde_json::to_value(&session)?)?;
    let mut activation = portal.receive_activated().await?;
    let shortcuts =
        [NewShortcut::new("show-layout", "Show the keyboard layout")
            .preferred_trigger("CTRL+ALT+k")];
    // Cancellation must work even while the desktop approval dialog is open.
    let binding = portal
        .bind_shortcuts(&session, &shortcuts, None, Default::default())
        .fuse();
    let stop_request = stop.accept().fuse();
    pin_mut!(binding, stop_request);
    let bound = select! {
        result = binding => result?.response()?,
        _ = stop_request => return Ok(()),
    };
    if !bound
        .shortcuts()
        .iter()
        .any(|shortcut| shortcut.id() == "show-layout")
    {
        return Err("The desktop didn't assign a shortcut.".into());
    }
    let mut activation = activation.by_ref().fuse();
    loop {
        select! {
            event = activation.next() => match event {
                Some(event) if event.session_handle().as_str() == session_path && event.shortcut_id() == "show-layout" => overlay.show(),
                Some(_) => (),
                None => return Err("The desktop stopped sending shortcut events.".into()),
            },
            _ = stop_request => return Ok(()),
        }
    }
}
