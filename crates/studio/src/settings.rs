//! What the app remembers between runs: the keymap it had open and the
//! firmware switches. `$XDG_CONFIG_HOME/zmk-keymap-studio/settings.json`
//! (default `~/.config/...`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LayoutChoice {
    File(PathBuf),
    Bundled { board: String, variant: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The keymap opened last; the app reopens it when started without one.
    pub last_keymap: Option<PathBuf>,
    /// Build in the background after every save.
    pub auto_build: bool,
    /// Commit every save to the config repo's git history.
    pub auto_commit: bool,
    /// Layout files the user picked, by keymap.
    pub layouts: BTreeMap<PathBuf, LayoutChoice>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { last_keymap: None, auto_build: true, auto_commit: true, layouts: BTreeMap::new() }
    }
}

pub(crate) fn config_dir() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    config.join("zmk-keymap-studio")
}

fn path() -> PathBuf {
    config_dir().join("settings.json")
}

impl Settings {
    /// Only the first window starting setup should show the splash, even if
    /// setup is closed before a keymap is chosen.
    pub fn claim_first_launch() -> bool {
        let marker = path().with_file_name("first-launch");
        let Some(dir) = marker.parent() else { return false };
        std::fs::create_dir_all(dir).is_ok() && std::fs::File::create_new(marker).is_ok()
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Best effort: an unwritable config folder only costs the memory.
    pub fn save(&self) {
        let path = path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        if let Err(e) = crate::debug_state::write_atomic(&path, text.as_bytes()) {
            eprintln!("could not save settings {}: {e}", path.display());
        }
    }

    /// Load, change and save.
    pub fn update(change: impl FnOnce(&mut Settings)) {
        let mut settings = Settings::load();
        change(&mut settings);
        settings.save();
    }
}
