//! One agent program running on a pseudo-terminal: `alacritty_terminal`
//! keeps the screen, its event loop does the reading and writing. No UI here.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use alacritty_terminal::event::{Event, EventListener, OnResize as _, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui_kit::Keystroke;

#[derive(Clone)]
pub struct Proxy(UnboundedSender<Event>);

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let _ = self.0.unbounded_send(event);
    }
}

/// Screen size in character cells.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

fn window_size(size: GridSize, cell: (u16, u16)) -> WindowSize {
    WindowSize { num_lines: size.lines as u16, num_cols: size.columns as u16, cell_width: cell.0, cell_height: cell.1 }
}

pub struct Session {
    pub term: Arc<FairMutex<Term<Proxy>>>,
    sender: EventLoopSender,
    pub size: GridSize,
}

impl Session {
    /// Start `program` with `args` in `directory`. The receiver yields the
    /// terminal's events (new output, the program exiting).
    pub fn spawn(
        program: &Path,
        args: Vec<String>,
        directory: &Path,
    ) -> std::io::Result<(Session, UnboundedReceiver<Event>)> {
        let (events, receiver) = unbounded();
        let proxy = Proxy(events);
        let size = GridSize { columns: 100, lines: 24 };
        let options = tty::Options {
            shell: Some(tty::Shell::new(program.to_string_lossy().into_owned(), args)),
            working_directory: Some(directory.to_path_buf()),
            drain_on_exit: true,
            env: HashMap::from([
                ("TERM".to_string(), "xterm-256color".to_string()),
                ("COLORTERM".to_string(), "truecolor".to_string()),
            ]),
        };
        let mut pty = tty::new(&options, window_size(size, (8, 17)), 0)?;
        pty.on_resize(window_size(size, (8, 17)));
        let config = Config { scrolling_history: 10_000, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));
        let event_loop = EventLoop::new(term.clone(), proxy, pty, true, false)?;
        let sender = event_loop.channel();
        event_loop.spawn();
        Ok((Session { term, sender, size }, receiver))
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.sender.send(Msg::Input(bytes));
        }
    }

    pub fn resize(&mut self, size: GridSize, cell: (u16, u16)) {
        if size != self.size && size.columns > 1 && size.lines > 1 {
            self.size = size;
            self.term.lock().resize(size);
            let _ = self.sender.send(Msg::Resize(window_size(size, cell)));
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Paste text, bracketed when the program asked for that, so a pasted
    /// newline does not submit.
    pub fn paste(&self, text: &str) {
        let bytes = if self.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r")
        };
        self.write(bytes.into_bytes());
    }
}

impl Drop for Session {
    /// Closing the terminal hangs up the program.
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

/// The bytes a terminal sends for a keystroke, as xterm does.
pub fn encode(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = keystroke.modifiers;
    if m.platform {
        return None;
    }
    let key = keystroke.key.as_str();
    // xterm's modifier parameter: 1 + shift(1) + alt(2) + ctrl(4).
    let modifier = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let alt = |bytes: &[u8]| {
        let mut out = if m.alt { vec![0x1b] } else { Vec::new() };
        out.extend_from_slice(bytes);
        out
    };
    let cursor = |letter: char| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{letter}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
        .into_bytes()
    };
    let tilde = |code: u8| {
        if modifier > 1 { format!("\x1b[{code};{modifier}~") } else { format!("\x1b[{code}~") }.into_bytes()
    };
    let function = |letter: char| {
        if modifier > 1 { format!("\x1b[1;{modifier}{letter}") } else { format!("\x1bO{letter}") }.into_bytes()
    };
    Some(match key {
        // Shift+Enter and Alt+Enter insert a new line in both agents.
        "enter" if m.shift || m.alt => b"\x1b\r".to_vec(),
        "enter" => b"\r".to_vec(),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => alt(b"\x1b"),
        "backspace" if m.control => alt(b"\x08"),
        "backspace" => alt(b"\x7f"),
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => function('P'),
        "f2" => function('Q'),
        "f3" => function('R'),
        "f4" => function('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => alt(b"\0"),
        _ if m.control => {
            let byte = match key.as_bytes() {
                [c @ b'a'..=b'z'] => c - b'a' + 1,
                [b'@'] => 0,
                [b'['] => 0x1b,
                [b'\\'] => 0x1c,
                [b']'] => 0x1d,
                [b'/' | b'_'] => 0x1f,
                // AltGr arrives as Ctrl+Alt on some systems: type the character.
                _ => return keystroke.key_char.as_ref().map(|c| c.clone().into_bytes()),
            };
            alt(&[byte])
        }
        "space" => alt(b" "),
        _ => {
            let text = match &keystroke.key_char {
                Some(text) => text.clone(),
                None if key.chars().count() == 1 && m.shift => key.to_uppercase(),
                None if key.chars().count() == 1 => key.to_string(),
                None => return None,
            };
            alt(text.as_bytes())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt as _;

    fn bytes(keystroke: &'static str, mode: TermMode) -> Vec<u8> {
        encode(&Keystroke::parse(keystroke).unwrap(), mode).unwrap_or_default()
    }

    #[test]
    fn keys_are_encoded_like_xterm() {
        let none = TermMode::NONE;
        assert_eq!(bytes("a", none), b"a");
        assert_eq!(bytes("ctrl-c", none), [3]);
        assert_eq!(bytes("alt-b", none), b"\x1bb");
        assert_eq!(bytes("enter", none), b"\r");
        assert_eq!(bytes("shift-enter", none), b"\x1b\r");
        assert_eq!(bytes("shift-tab", none), b"\x1b[Z");
        assert_eq!(bytes("up", none), b"\x1b[A");
        assert_eq!(bytes("up", TermMode::APP_CURSOR), b"\x1bOA");
        assert_eq!(bytes("ctrl-left", none), b"\x1b[1;5D");
        assert_eq!(bytes("delete", none), b"\x1b[3~");
        assert_eq!(bytes("backspace", none), [0x7f]);
    }

    #[test]
    fn a_program_runs_in_its_folder_and_reads_what_is_typed() {
        let script = "pwd; read line; echo got:$line".to_string();
        let (session, mut events) =
            Session::spawn(Path::new("/bin/sh"), vec!["-c".into(), script], Path::new("/usr")).unwrap();
        session.write(b"hello\r".to_vec());
        let exited = futures::executor::block_on(async {
            while let Some(event) = events.next().await {
                if matches!(event, Event::ChildExit(_)) {
                    return true;
                }
            }
            false
        });
        assert!(exited);
        let term = session.term.lock();
        let screen: String = term.renderable_content().display_iter.map(|c| c.c).collect();
        assert!(screen.contains("/usr"), "{screen}");
        assert!(screen.contains("got:hello"), "{screen}");
    }
}
