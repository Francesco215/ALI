//! Which physical layout to draw a keymap with, and getting hold of it.
//!
//! In order of trust:
//! 1. `--layout` on the command line.
//! 2. An `info.json` next to the keymap (or in the config repo's top folder):
//!    the user's own file always wins.
//! 3. The built-in table of keyboards (`zmk_core::catalog`, from keymap-drawer):
//!    layouts that ship inside the app, then QMK layouts downloaded earlier.
//! 4. The built-in Corne, for a Corne the table doesn't know by name.
//! 5. A plain grid. Better than a wrong picture.
//!
//! Resolving never touches the network. When the table knows the keyboard
//! but its layout is not on this computer yet, the result says what to
//! download ([`Resolved::download`]); [`fetch`] does it (off the UI thread)
//! and a second [`resolve`] then finds it. What was downloaded is kept in the
//! cache folder, so each keyboard is only ever downloaded once.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zmk_core::catalog::{Catalog, Found};
use zmk_core::keymap::Keymap;
use zmk_core::layout::{LayoutSet, PhysicalLayout, trim_qmk_api};

use crate::discover;

/// The Corne layouts, built into the binary.
pub(crate) const CORNE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/corne-layout.json"));

/// Where QMK keeps every keyboard's metadata.
const QMK_API: &str = "https://keyboards.qmk.fm/v1/keyboards";
/// A download that takes longer than this is given up on.
const TIMEOUT: Duration = Duration::from_secs(8);
/// No QMK answer is bigger than a few hundred KB; this stops a runaway one.
const MAX_ANSWER: u64 = 4_000_000;
/// QMK keyboards tried per keymap, at most.
const MAX_DOWNLOADS: usize = 4;
/// A keyboard QMK doesn't know is not asked about again for this long.
const FORGET_MISSING_AFTER: Duration = Duration::from_secs(7 * 24 * 3600);
/// Keys per row of the plain grid.
const GRID_COLUMNS: usize = 12;

/// What decides the layout: the keyboard's names and how many keys the keymap binds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// ZMK keyboard names, best first: the shield (`corne`), the keymap's file name.
    pub ids: Vec<String>,
    /// Bindings per layer; 0 when the keymap has no layers.
    pub key_count: usize,
    /// Where an `info.json` may be, best first.
    pub files: Vec<PathBuf>,
}

impl Request {
    pub fn new(path: &Path, keymap: &Keymap) -> Request {
        let mut ids: Vec<String> = Vec::new();
        let mut files: Vec<PathBuf> = Vec::new();
        let mut add_id = |id: String| {
            let id = id.to_ascii_lowercase();
            if !id.is_empty() && !ids.contains(&id) {
                ids.push(id);
            }
        };
        if let Some(dir) = path.parent() {
            files.push(dir.join("info.json"));
        }
        if let Some(k) = discover::keyboard(path) {
            add_id(k.id);
            files.push(k.root.join("config/info.json"));
            files.push(k.root.join("info.json"));
        }
        if let Some(stem) = path.file_stem() {
            add_id(stem.to_string_lossy().into_owned());
        }
        files.dedup();
        let mut seen = Vec::new();
        files.retain(|f| {
            let fresh = !seen.contains(f);
            seen.push(f.clone());
            fresh
        });
        Request { ids, key_count: keymap.layers().first().map_or(0, |l| l.bindings.len()), files }
    }
}

/// Where a layout came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// `--layout`.
    Given,
    /// The user's own `info.json`.
    File,
    /// The built-in table (or a layout downloaded for it).
    Table,
    /// The built-in Corne.
    BuiltIn,
    /// Nothing known: a plain grid.
    Grid,
}

pub struct Resolved {
    pub layout: PhysicalLayout,
    pub origin: Origin,
    /// QMK keyboards worth downloading to do better than `layout`.
    pub download: Vec<String>,
    /// Something the user should hear about (a broken `info.json`).
    pub note: Option<String>,
}

impl Resolved {
    /// The layout is the keyboard's own, not a stand-in.
    pub fn is_real(&self) -> bool {
        !matches!(self.origin, Origin::Grid)
    }
}

/// The layout for `request`, from what is on this computer.
pub fn resolve(request: &Request, explicit: Option<PhysicalLayout>, cache: &Cache) -> Resolved {
    let done = |layout, origin| Resolved { layout, origin, download: Vec::new(), note: None };
    if let Some(layout) = explicit {
        return done(layout, Origin::Given);
    }
    let n = request.key_count;
    let mut note = None;
    for file in request.files.iter().filter(|f| f.is_file()) {
        match std::fs::read_to_string(file).map_err(|e| e.to_string()).and_then(|t| {
            LayoutSet::from_json(&t).map_err(|e| e.to_string())
        }) {
            Ok(set) => {
                if let Some(layout) = set.with_key_count(n).or(set.layouts.first()) {
                    return done(layout.clone(), Origin::File);
                }
                note = Some(format!("{} has no layouts", file.display()));
            }
            Err(e) => note = Some(format!("cannot use {}: {e}", file.display())),
        }
    }
    let ids: Vec<&str> = request.ids.iter().map(String::as_str).collect();
    let mut download = Vec::new();
    match Catalog::bundled().find(&ids, n, &|qmk| cache.get(qmk)) {
        Found::Layout(layout) => return Resolved { layout, origin: Origin::Table, download, note },
        Found::Download(wanted) => {
            download = wanted.into_iter().filter(|q| !cache.recently_missing(q)).take(MAX_DOWNLOADS).collect();
        }
        Found::Unknown => {}
    }
    let corne = LayoutSet::from_json(CORNE).expect("the built-in Corne layout is valid");
    let looks_like_a_corne = n == 0 || request.ids.iter().any(|id| id.contains("corne") || id.contains("crkbd"));
    if looks_like_a_corne {
        let layout = if n == 0 { corne.layouts.first() } else { corne.with_key_count(n) };
        if let Some(layout) = layout {
            return Resolved { layout: layout.clone(), origin: Origin::BuiltIn, download, note };
        }
    }
    Resolved { layout: PhysicalLayout::grid(n, GRID_COLUMNS), origin: Origin::Grid, download, note }
}

/// The keyboard's own layout, for a picture of it: from what is on this
/// computer, and `None` rather than a stand-in. Reads the keymap.
pub fn picture_layout(path: &Path, explicit: Option<&PhysicalLayout>) -> Option<PhysicalLayout> {
    let keymap = Keymap::parse(&std::fs::read_to_string(path).ok()?).ok()?;
    let chosen = explicit.cloned().or_else(|| crate::shell::chosen_layout(path, &keymap));
    let resolved = resolve(&Request::new(path, &keymap), chosen, &Cache::standard());
    resolved.is_real().then_some(resolved.layout)
}

/// Download what [`resolve`] asked for, then resolve again. `None` when
/// that did not find a better layout (offline, or QMK has no such keyboard).
/// Blocks: run it off the UI thread.
pub fn fetch(request: &Request, wanted: &[String], cache: &Cache) -> Option<PhysicalLayout> {
    for qmk in wanted {
        if cache.get(qmk).is_some() {
            continue;
        }
        if cache.download(qmk) == Download::Offline {
            break;
        }
    }
    let resolved = resolve(request, None, cache);
    (resolved.origin == Origin::Table).then_some(resolved.layout)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Download {
    Saved,
    /// QMK has no such keyboard (remembered for a while).
    Missing,
    /// No network, or QMK did not answer.
    Offline,
}

/// Downloaded layouts, kept so each is only fetched once:
/// `$XDG_CACHE_HOME/zmk-keymap-studio/qmk-layouts` (default `~/.cache/...`).
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn standard() -> Cache {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"));
        Cache::at(base.join("zmk-keymap-studio/qmk-layouts"))
    }

    pub fn at(dir: PathBuf) -> Cache {
        Cache { dir }
    }

    /// `corne/rev1` -> `<dir>/corne@rev1.json`; `None` for a name that is
    /// not a plain keyboard name.
    fn file(&self, qmk: &str, extension: &str) -> Option<PathBuf> {
        let plain = !qmk.is_empty()
            && !qmk.contains("..")
            && !qmk.starts_with('/')
            && qmk.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'));
        plain.then(|| self.dir.join(format!("{}.{extension}", qmk.replace('/', "@"))))
    }

    /// The downloaded `info.json` of a QMK keyboard.
    pub fn get(&self, qmk: &str) -> Option<String> {
        std::fs::read_to_string(self.file(qmk, "json")?).ok()
    }

    fn recently_missing(&self, qmk: &str) -> bool {
        self.file(qmk, "missing")
            .and_then(|f| std::fs::metadata(f).ok())
            .and_then(|m| m.modified().ok())
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age < FORGET_MISSING_AFTER)
    }

    fn store(&self, path: PathBuf, text: &[u8]) {
        let _ = std::fs::create_dir_all(&self.dir);
        if let Err(e) = crate::debug_state::write_atomic(&path, text) {
            eprintln!("could not save {}: {e}", path.display());
        }
    }

    /// Ask QMK for a keyboard's layouts and keep the answer.
    pub fn download(&self, qmk: &str) -> Download {
        let (Some(json), Some(missing)) = (self.file(qmk, "json"), self.file(qmk, "missing")) else {
            return Download::Missing;
        };
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).build().into();
        let answer = agent
            .get(&format!("{QMK_API}/{qmk}/info.json"))
            .call()
            .and_then(|mut response| response.body_mut().with_config().limit(MAX_ANSWER).read_to_string());
        match answer {
            Ok(body) => match trim_qmk_api(&body) {
                Ok(trimmed) => {
                    self.store(json, trimmed.as_bytes());
                    Download::Saved
                }
                Err(_) => {
                    self.store(missing, b"");
                    Download::Missing
                }
            },
            Err(ureq::Error::StatusCode(404)) => {
                self.store(missing, b"");
                Download::Missing
            }
            Err(_) => Download::Offline,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("studio-layouts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn request(ids: &[&str], key_count: usize, files: &[PathBuf]) -> Request {
        Request { ids: ids.iter().map(|s| s.to_string()).collect(), key_count, files: files.to_vec() }
    }

    #[test]
    fn a_users_info_json_wins_over_everything() {
        let dir = temp("file");
        let file = dir.join("info.json");
        std::fs::write(&file, r#"{"layouts": {"x": {"layout": [{"x":0,"y":0},{"x":1,"y":0}]}}}"#).unwrap();
        let cache = Cache::at(dir.join("cache"));
        // `corne` is in the table, but the user's own file is used.
        let r = resolve(&request(&["corne"], 2, &[file]), None, &cache);
        assert_eq!((r.origin, r.layout.keys.len()), (Origin::File, 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_info_json_is_reported_and_skipped() {
        let dir = temp("broken");
        let file = dir.join("info.json");
        std::fs::write(&file, "not json").unwrap();
        let r = resolve(&request(&["corne"], 42, &[file]), None, &Cache::at(dir.join("cache")));
        assert_eq!(r.origin, Origin::Table);
        assert!(r.note.unwrap().contains("info.json"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn known_keyboards_come_from_the_table() {
        let dir = temp("table");
        let cache = Cache::at(dir.clone());
        let six = resolve(&request(&["corne"], 42, &[]), None, &cache);
        let five = resolve(&request(&["corne"], 36, &[]), None, &cache);
        assert_eq!((six.origin, six.layout.keys.len()), (Origin::Table, 42));
        assert_eq!((five.origin, five.layout.keys.len()), (Origin::Table, 36));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unknown_corne_gets_the_built_in_one_and_anything_else_a_grid() {
        let dir = temp("fallback");
        let cache = Cache::at(dir.clone());
        let corne = resolve(&request(&["my-corne"], 42, &[]), None, &cache);
        assert_eq!((corne.origin, corne.layout.keys.len()), (Origin::BuiltIn, 42));
        let other = resolve(&request(&["my_board"], 58, &[]), None, &cache);
        assert_eq!((other.origin, other.layout.keys.len(), other.is_real()), (Origin::Grid, 58, false));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_explicit_layout_is_used_as_is() {
        let layout = PhysicalLayout::grid(5, 5);
        let r = resolve(&request(&["corne"], 42, &[]), Some(layout.clone()), &Cache::at(temp("given")));
        assert_eq!((r.origin, r.layout), (Origin::Given, layout));
    }

    #[test]
    fn downloaded_layouts_are_found_in_the_cache_without_the_network() {
        let dir = temp("cached");
        let cache = Cache::at(dir.clone());
        let catalog = Catalog::bundled();
        let (id, qmk) = ["lily58", "kyria", "sofle", "iris", "redox", "ergodash", "helix", "planck", "jorne", "totem"]
            .into_iter()
            .filter_map(|id| {
                let e = catalog.entries(id)?;
                let qmk = catalog.qmk_name(e.first()?.qmk.as_deref()?);
                // Needs a keyboard that the app doesn't ship the layout of.
                matches!(catalog.find(&[id], 0, &|_| None), Found::Download(_)).then_some((id, qmk))
            })
            .next()
            .expect("a keyboard that needs a download");
        let wanted = resolve(&request(&[id], 3, &[]), None, &cache);
        assert_eq!(wanted.origin, Origin::Grid);
        assert_eq!(wanted.download, vec![qmk.clone()]);

        let info = r#"{"layouts": {"LAYOUT": {"layout": [{"x":0,"y":0},{"x":1,"y":0},{"x":2,"y":0}]}}}"#;
        cache.store(cache.file(&qmk, "json").unwrap(), info.as_bytes());
        let found = fetch(&request(&[id], 3, &[]), &wanted.download, &cache).expect("found in the cache");
        assert_eq!(found.keys.len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_keyboards_are_remembered_and_odd_names_refused() {
        let dir = temp("missing");
        let cache = Cache::at(dir.clone());
        assert!(!cache.recently_missing("a/b"));
        cache.store(cache.file("a/b", "missing").unwrap(), b"");
        assert!(cache.recently_missing("a/b"));
        assert!(cache.file("../etc/passwd", "json").is_none());
        assert!(cache.file("/abs", "json").is_none());
        assert!(cache.file("a b", "json").is_none());
        assert_eq!(cache.download("../x"), Download::Missing);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Talks to keyboards.qmk.fm: `cargo test -p studio -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn a_real_keyboard_downloads_and_is_found() {
        let dir = temp("network");
        let cache = Cache::at(dir.clone());
        let request = request(&["iris"], 56, &[]);
        let wanted = resolve(&request, None, &cache);
        assert_eq!((wanted.origin, wanted.download.clone()), (Origin::Grid, vec!["keebio/iris/rev2".to_string()]));
        let layout = fetch(&request, &wanted.download, &cache).expect("QMK has the Iris");
        assert_eq!(layout.keys.len(), 56);
        // Second time: straight from the cache, no download wanted.
        let again = resolve(&request, None, &cache);
        assert_eq!((again.origin, again.download.is_empty()), (Origin::Table, true));
        // A keyboard QMK does not have is remembered as missing.
        assert_eq!(cache.download("no/such_keyboard_at_all"), Download::Missing);
        assert!(cache.recently_missing("no/such_keyboard_at_all"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
