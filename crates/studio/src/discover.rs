//! Finding the user's keyboards: zmk-config repos (a folder with
//! `config/west.yml`) and the keymap inside each.

use std::path::{Path, PathBuf};

use zmk_firmware::config::ConfigRepo;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keyboard {
    /// ZMK's name for it, as in the shield: "corne", "lily58".
    pub id: String,
    /// "Corne"
    pub name: String,
    /// "nice!nano v2"
    pub board: String,
    pub root: PathBuf,
    pub keymap: PathBuf,
}

/// Folders never worth descending into.
const SKIP: &[&str] = &["node_modules", "target", "snap", "venv", "build", "dist", "zephyr", "modules"];
/// How deep below each search root to look.
const MAX_DEPTH: usize = 4;
/// Stop after this many folders, so a huge home folder stays quick.
const MAX_DIRS: usize = 20_000;

/// Use explicit search roots on macOS, where scanning protected folders
/// can prompt for access before the user has chosen a keymap.
pub fn search_roots() -> Vec<PathBuf> {
    match std::env::var_os("ZMK_STUDIO_SEARCH").filter(|v| !v.is_empty()) {
        Some(list) => std::env::split_paths(&list).collect(),
        None if cfg!(target_os = "macos") => Vec::new(),
        None => std::env::var_os("HOME").map(PathBuf::from).into_iter().collect(),
    }
}

/// Every keyboard config under `roots`, by name.
pub fn find_keyboards(roots: &[PathBuf]) -> Vec<Keyboard> {
    let mut found = Vec::new();
    let mut budget = MAX_DIRS;
    for root in roots {
        walk(root, 0, &mut budget, &mut found);
    }
    found.sort_by(|a: &Keyboard, b| a.name.cmp(&b.name).then(a.root.cmp(&b.root)));
    found.dedup_by(|a, b| a.root == b.root);
    found
}

fn walk(dir: &Path, depth: usize, budget: &mut usize, found: &mut Vec<Keyboard>) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    if dir.join("config/west.yml").is_file() {
        if let Some(k) = keyboard(dir) {
            found.push(k);
        }
        return;
    }
    if depth >= MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            !name.starts_with('.') && !SKIP.contains(&name.as_str())
        })
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for d in dirs {
        walk(&d, depth + 1, budget, found);
    }
}

/// The keyboard a config repo (or a folder or file inside one) is for.
pub fn keyboard(path: &Path) -> Option<Keyboard> {
    let path = std::fs::canonicalize(path).ok()?;
    let root = path.ancestors().find(|d| d.join("config/west.yml").is_file())?;
    let repo = ConfigRepo::load(root).ok()?;
    let target = repo.keymap_target();
    let shield = target.and_then(|t| t.shield.clone());
    let base = shield.as_deref().map(shield_base);
    let keymap = find_keymap(&repo.config_dir, base.as_deref())?;
    let id = base
        .clone()
        .unwrap_or_else(|| keymap.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let name = title(&id);
    let board = target.map(|t| board_name(&t.board)).unwrap_or_default();
    Some(Keyboard { id, name, board, root: repo.root, keymap })
}

/// The keymap a path names: the file itself, or the one in the config
/// repo the folder belongs to.
pub fn keymap_for(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return (path.extension().is_some_and(|x| x == "keymap")).then(|| path.to_path_buf());
    }
    keyboard(path).map(|k| k.keymap)
}

/// `config/<shield>.keymap`, else the only (or first) `.keymap` there.
fn find_keymap(config_dir: &Path, shield: Option<&str>) -> Option<PathBuf> {
    if let Some(shield) = shield {
        let path = config_dir.join(format!("{shield}.keymap"));
        if path.is_file() {
            return Some(path);
        }
    }
    let mut keymaps: Vec<PathBuf> = std::fs::read_dir(config_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "keymap"))
        .collect();
    keymaps.sort();
    keymaps.into_iter().next()
}

/// "corne_left" → "corne".
fn shield_base(shield: &str) -> String {
    let s = shield.split_whitespace().next().unwrap_or(shield);
    for suffix in ["_left", "_right", "_central", "_peripheral", "_dongle"] {
        if let Some(base) = s.strip_suffix(suffix) {
            return base.to_string();
        }
    }
    s.to_string()
}

/// "lily58_pro" → "Lily58 Pro".
fn title(s: &str) -> String {
    s.split(['_', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// "nice_nano_v2" → "nice!nano v2".
fn board_name(board: &str) -> String {
    let known: &[(&str, &str)] = &[
        ("nice_nano_v2", "nice!nano v2"),
        ("nice_nano", "nice!nano"),
        ("seeeduino_xiao_ble", "XIAO BLE"),
        ("xiao_ble", "XIAO BLE"),
        ("nrfmicro", "nRFMicro"),
        ("puchi_ble", "Puchi-BLE"),
    ];
    known
        .iter()
        .find(|(id, _)| board.starts_with(id))
        .map(|(_, name)| name.to_string())
        .unwrap_or_else(|| board.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(shield_base("corne_left"), "corne");
        assert_eq!(shield_base("corne_left nice_view_adapter nice_view"), "corne");
        assert_eq!(title("lily58_pro"), "Lily58 Pro");
        assert_eq!(board_name("nice_nano_v2"), "nice!nano v2");
    }

    #[test]
    fn finds_a_config_repo() {
        let home = std::env::temp_dir().join(format!("studio-discover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let repo = home.join("code/my-zmk-config");
        std::fs::create_dir_all(repo.join("config")).unwrap();
        std::fs::create_dir_all(home.join("code/node_modules/x/config")).unwrap();
        std::fs::write(home.join("code/node_modules/x/config/west.yml"), "").unwrap();
        std::fs::write(repo.join("config/west.yml"), "").unwrap();
        std::fs::write(repo.join("config/corne.keymap"), "").unwrap();
        std::fs::write(
            repo.join("build.yaml"),
            "include:\n  - board: nice_nano_v2\n    shield: corne_left\n  - board: nice_nano_v2\n    shield: corne_right\n",
        )
        .unwrap();
        let found = find_keyboards(&[home.clone()]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "corne");
        assert_eq!(found[0].name, "Corne");
        assert_eq!(found[0].board, "nice!nano v2");
        assert!(found[0].keymap.ends_with("config/corne.keymap"));
        assert_eq!(keymap_for(&repo).as_deref(), Some(found[0].keymap.as_path()));
        assert_eq!(keymap_for(&repo.join("config")).as_deref(), Some(found[0].keymap.as_path()));
        std::fs::remove_dir_all(home).unwrap();
    }
}
