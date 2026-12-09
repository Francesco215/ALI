//! The assistant pane: Claude Code or Codex, as installed and signed in on
//! this computer, running in a terminal at the bottom of the window. It either
//! changes the open keymap or works on the app's own source code.

mod term;
mod view;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub use view::{AgentEvent, AgentPane, has_focus, snapshot};

/// The shortcut that shows and hides the pane.
pub const SHORTCUT: &str = "Ctrl+Shift+A";

pub fn is_shortcut(keystroke: &gpui_kit::Keystroke) -> bool {
    let m = keystroke.modifiers;
    m.control && m.shift && !m.alt && !m.platform && keystroke.key.eq_ignore_ascii_case("a")
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub const ALL: [Agent; 2] = [Agent::Claude, Agent::Codex];

    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    /// The program to run: `$ZMK_STUDIO_CLAUDE` / `$ZMK_STUDIO_CODEX`, else
    /// the one on `PATH` or where the installers put it (an app started from
    /// the desktop often has a shorter `PATH` than a shell).
    pub fn find(self) -> Option<PathBuf> {
        let name = self.command();
        if let Some(path) = std::env::var_os(format!("ZMK_STUDIO_{}", name.to_uppercase())) {
            return Some(PathBuf::from(path)).filter(|p| p.is_file());
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let extra = home.iter().flat_map(|h| [h.join(".local/bin"), h.join(".npm-global/bin")]);
        std::env::split_paths(&path).chain(extra).map(|dir| dir.join(name)).find(|p| p.is_file())
    }

    /// The command line for a session that starts out knowing `context`.
    fn args(self, context: &str, resume: bool) -> Vec<String> {
        match self {
            Agent::Claude => {
                let mut args = vec!["--append-system-prompt".to_string(), context.to_string()];
                if resume {
                    args.push("--continue".into());
                }
                args
            }
            Agent::Codex => {
                let mut args: Vec<String> =
                    if resume { vec!["resume".into(), "--last".into()] } else { Vec::new() };
                // A JSON string is also a TOML string.
                let value = serde_json::Value::from(context).to_string();
                args.extend(["-c".to_string(), format!("developer_instructions={value}")]);
                args
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Job {
    /// Change the open keymap.
    Keymap,
    /// Fix or improve the app itself.
    App,
}

/// The source checkout this binary was built from, if it is still there.
pub fn app_source() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.parent()?;
    (root.join("Cargo.toml").is_file() && root.join(".git").exists()).then(|| root.to_path_buf())
}

/// The binary as it was started: after a rebuild, `current_exe` on Linux names
/// the deleted file, so it is read once at startup.
static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();

pub fn remember_executable() {
    if let Ok(path) = std::env::current_exe() {
        let _ = EXECUTABLE.set(path);
    }
}

/// Start the (rebuilt) app again with the same arguments.
pub fn relaunch() -> std::io::Result<()> {
    let exe = EXECUTABLE.get().ok_or_else(|| std::io::Error::other("the program's own path is unknown"))?;
    std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn().map(drop)
}

/// The folder a keymap session runs in: the zmk-config repository, else the
/// keymap's own folder.
fn keymap_folder(keymap: &Path) -> PathBuf {
    let dir = keymap.parent().unwrap_or(Path::new("."));
    dir.ancestors().find(|d| d.join("config/west.yml").is_file()).unwrap_or(dir).to_path_buf()
}

fn keymap_context(keymap: &Path) -> String {
    format!(
        "You are running inside ZMK Keymap Studio, in a terminal under the user's keyboard editor. \
         The keymap open in the editor is {}. When the user asks for a change to their keyboard, edit \
         that file directly: change only the lines you need and keep the column alignment. The editor \
         notices the change, shows it, commits it to the config's local git history and builds the \
         firmware itself, so do not commit, push or build. Keys are numbered from 0 in binding order. \
         The user may not know ZMK's jargon: use plain words.",
        keymap.display()
    )
}

fn app_context(source: &Path) -> String {
    let profile = if cfg!(debug_assertions) { "" } else { " --release" };
    format!(
        "You are running inside ZMK Keymap Studio, in a terminal inside the app itself, working on the \
         app's source code in {}. The user is testing an early version and may not be a programmer: \
         use plain words. Read AGENTS.md before changing anything. After a change, run the tests and \
         `cargo build -p studio{profile}`, then ask the user to press \"Restart app\" above this \
         terminal (it ends this session; \"Continue last chat\" brings the conversation back). When the user is \
         happy with a fix, offer to send it as a pull request, and only do so once they agree.",
        source.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_context_is_a_single_config_value() {
        let args = Agent::Codex.args("say \"hi\"\nplease", true);
        assert_eq!(args, ["resume", "--last", "-c", r#"developer_instructions="say \"hi\"\nplease""#]);
    }

    #[test]
    fn the_keymap_session_runs_in_the_config_repository() {
        let root = std::env::temp_dir().join(format!("studio-agent-{}", std::process::id()));
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(root.join("config/west.yml"), "").unwrap();
        assert_eq!(keymap_folder(&root.join("config/corne.keymap")), root);
        assert_eq!(keymap_folder(Path::new("/nowhere/x.keymap")), Path::new("/nowhere"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
