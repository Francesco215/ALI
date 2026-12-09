//! Private local connection between the stdio process and the running editor.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use futures::channel::{mpsc, oneshot};
use serde_json::Value;

use super::ToolCall;

const TIMEOUT: Duration = Duration::from_secs(5);
pub(super) type ToolResult = Result<Value, String>;

pub(crate) struct Request {
    pub call: ToolCall,
    pub reply: oneshot::Sender<ToolResult>,
}

pub(crate) struct Bridge {
    socket: PathBuf,
    stopping: Arc<AtomicBool>,
    _lock: File,
}

impl Bridge {
    pub fn start() -> io::Result<(Self, mpsc::UnboundedReceiver<Request>)> {
        let root = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .ok_or_else(|| io::Error::other("Could not find a folder for the local connection."))?;
        fs::create_dir_all(&root)?;
        let dir = root.canonicalize()?.join("ali-keymap-studio");
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let metadata = fs::symlink_metadata(&dir)?;
        if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other("The local connection folder must be private."));
        }

        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock"))?;
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => io::Error::other("Another ALI window is already connected. Close it and reopen this window."),
            std::fs::TryLockError::Error(error) => error,
        })?;
        let socket = dir.join("editor.sock");
        match fs::remove_file(&socket) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(&socket)?;
        let stopping = Arc::new(AtomicBool::new(false));
        let bridge = Self { socket, stopping: stopping.clone(), _lock: lock };
        let (send, receive) = mpsc::unbounded();
        thread::Builder::new().name("ali-assistant".into()).spawn(move || {
            for connection in listener.incoming() {
                let Ok(connection) = connection else { break };
                if stopping.load(Ordering::Acquire) || send.is_closed() { break }
                let _ = handle_connection(connection, &send);
            }
        })?;
        Ok((bridge, receive))
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        // Wake the listener so it can observe the shutdown.
        let _ = UnixStream::connect(&self.socket);
        let _ = fs::remove_file(&self.socket);
    }
}

fn handle_connection(mut connection: UnixStream, send: &mpsc::UnboundedSender<Request>) -> io::Result<()> {
    connection.set_read_timeout(Some(TIMEOUT))?;
    connection.set_write_timeout(Some(TIMEOUT))?;
    let request = serde_json::from_reader(BufReader::new(&connection))?;
    let (reply, result) = oneshot::channel();
    send.unbounded_send(Request { call: request, reply }).map_err(io::Error::other)?;
    let result = futures::executor::block_on(result).map_err(io::Error::other)?;
    serde_json::to_writer(&mut connection, &result)?;
    Ok(())
}

pub(super) fn call(socket: &Path, request: ToolCall) -> ToolResult {
    let connect = || -> io::Result<ToolResult> {
        let mut connection = UnixStream::connect(socket)?;
        connection.set_write_timeout(Some(TIMEOUT))?;
        serde_json::to_writer(&mut connection, &request)?;
        connection.shutdown(Shutdown::Write)?;
        // A queued request must report its actual outcome, especially for edits.
        Ok(serde_json::from_reader(BufReader::new(connection))?)
    };
    connect().unwrap_or_else(|_| Err("Open ALI and a keyboard, then try again.".into()))
}
