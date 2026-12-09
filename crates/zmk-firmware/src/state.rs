//! What is on the keyboard, remembered between runs, per config repo, in
//! `<toolchain home>/state.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flashed {
    /// The commit the firmware was built from (None: not in git).
    pub commit: Option<String>,
    pub target: String,
    /// Unix seconds.
    pub at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    /// Keyed by the repo's root path.
    #[serde(default)]
    pub flashed: BTreeMap<String, Flashed>,
}

impl State {
    fn path(home: &Path) -> PathBuf {
        home.join("state.json")
    }

    pub fn load(home: &Path) -> State {
        std::fs::read_to_string(State::path(home))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, home: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(home)?;
        let tmp = home.join("state.json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, State::path(home))
    }

    pub fn flashed(&self, repo: &Path) -> Option<&Flashed> {
        self.flashed.get(&repo.to_string_lossy().into_owned())
    }

    pub fn set_flashed(&mut self, repo: &Path, flashed: Flashed) {
        self.flashed.insert(repo.to_string_lossy().into_owned(), flashed);
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let home = std::env::temp_dir().join(format!("zmk-fw-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert!(State::load(&home).flashed.is_empty());
        let mut s = State::default();
        let f = Flashed { commit: Some("abc".into()), target: "corne_left".into(), at: 5 };
        s.set_flashed(Path::new("/r"), f.clone());
        s.save(&home).unwrap();
        assert_eq!(State::load(&home).flashed(Path::new("/r")), Some(&f));
        std::fs::remove_dir_all(home).unwrap();
    }
}
