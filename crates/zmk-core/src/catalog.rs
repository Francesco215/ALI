//! Which physical layout belongs to which ZMK keyboard.
//!
//! The table comes from [keymap-drawer](https://github.com/caksoylar/keymap-drawer)
//! (MIT, see `data/keymap-drawer/LICENSE`): for each ZMK keyboard name it
//! lists the QMK keyboard and layout whose key positions match, and it ships
//! the layouts QMK's own data lacks or draws less well (the Corne with its
//! rotated thumb keys, say). Those are built into the binary. Any other
//! layout has to come from QMK's keyboard metadata; this module only says
//! which one ([`Found::Download`]), fetching is left to the caller, so the
//! logic here stays pure and testable.
//!
//! A layout is only accepted when its key count equals the keymap's binding
//! count, which is also how the right variant (5 or 6 columns, say) is chosen.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::layout::{LayoutSet, PhysicalLayout, RawKey};

const CATALOG_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/keymap-drawer/catalog.json"));

#[derive(Deserialize)]
struct Raw {
    source: Source,
    keyboards: HashMap<String, Vec<RawEntry>>,
    qmk_mappings: Vec<(String, String)>,
    layouts: HashMap<String, RawBundled>,
}

#[derive(Deserialize)]
struct RawEntry {
    name: Option<String>,
    qmk: Option<String>,
    layout: Option<String>,
}

#[derive(Deserialize)]
struct RawBundled {
    layouts: Vec<RawNamed>,
    aliases: HashMap<String, String>,
}

#[derive(Deserialize)]
struct RawNamed {
    name: String,
    keys: Vec<RawKey>,
}

/// Where the table came from.
#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    pub repo: String,
    pub commit: String,
}

/// One physical layout a ZMK keyboard can have (most have one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// ZMK's name for it (`default_transform`...); `None` when unnamed.
    pub name: Option<String>,
    /// The QMK keyboard it matches; `None` for kinds not supported yet
    /// (shared ZMK layouts, parametrised grids).
    pub qmk: Option<String>,
    /// The layout inside that keyboard's `info.json`; `None` = any layout
    /// with the right key count.
    pub layout: Option<String>,
}

struct SearchEntry {
    board: String,
    variant: usize,
    fields: Vec<String>,
}

pub struct Catalog {
    search: Vec<SearchEntry>,
    pub source: Source,
    keyboards: HashMap<String, Vec<Entry>>,
    mappings: Vec<(String, String)>,
    bundled: HashMap<String, LayoutSet>,
}

/// The answer of [`Catalog::find`].
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// A layout with the right number of keys.
    Layout(PhysicalLayout),
    /// Not known yet: these QMK keyboards' `info.json` would tell, best
    /// guess first. Fetch them, then ask again.
    Download(Vec<String>),
    /// Nothing known fits.
    Unknown,
}

impl Catalog {
    /// The table built into the binary.
    pub fn bundled() -> &'static Catalog {
        static CATALOG: OnceLock<Catalog> = OnceLock::new();
        CATALOG.get_or_init(|| Catalog::parse(CATALOG_JSON).expect("data/keymap-drawer/catalog.json is valid"))
    }

    fn parse(json: &str) -> Result<Catalog, serde_json::Error> {
        let raw: Raw = serde_json::from_str(json)?;
        let keyboards = raw
            .keyboards
            .into_iter()
            .map(|(name, entries)| {
                let entries = entries
                    .into_iter()
                    .map(|e| Entry { name: e.name, qmk: e.qmk, layout: e.layout })
                    .collect();
                (name, entries)
            })
            .collect();
        let bundled: HashMap<String, LayoutSet> = raw
            .layouts
            .into_iter()
            .map(|(name, set)| {
                let layouts = set
                    .layouts
                    .into_iter()
                    .map(|l| PhysicalLayout {
                        name: l.name,
                        keys: l.keys.into_iter().map(RawKey::into_geometry).collect(),
                        encoders: Vec::new(),
                    })
                    .collect();
                (name, LayoutSet { layouts, aliases: set.aliases.into_iter().collect() })
            })
            .collect();
        let mut search = Vec::new();
        for (board, set) in &bundled {
            for (variant, layout) in set.layouts.iter().enumerate() {
                let name = board.trim_end_matches("_rotated");
                let mut fields = vec![name.to_ascii_uppercase(), layout.keys.len().to_string()];
                for word in name.split(['/', '_', '-']).chain(layout.name.split('_')) {
                    if !word.is_empty() {
                        fields.push(word.to_ascii_uppercase());
                    }
                }
                search.push(SearchEntry { board: board.clone(), variant, fields });
            }
        }
        Ok(Catalog { search, source: raw.source, keyboards, mappings: raw.qmk_mappings, bundled })
    }

    pub fn shape(&self, board: &str, variant: &str) -> Option<&PhysicalLayout> {
        self.bundled.get(board)?.named(variant)
    }

    /// Filter bundled shapes locally, ranking compatible layouts first.
    pub fn search_shapes(&self, query: &str, keys: usize) -> Vec<(&str, &PhysicalLayout)> {
        let terms: Vec<_> = query.split_whitespace().map(|word| {
            let word = word.to_ascii_uppercase();
            let fuzzy = word.chars().filter(|&c| c != '_').collect::<Vec<_>>();
            (word, fuzzy)
        }).collect();
        let mut hits = Vec::new();
        for entry in &self.search {
            let score: Option<i32> = terms.iter().map(|(word, fuzzy)| {
                entry.fields.iter().filter_map(|field| {
                    let matched = crate::search::name_score(field, word, fuzzy);
                    if !word.bytes().all(|c| c.is_ascii_digit()) && crate::search::one_typo(word, field) {
                        Some(matched.unwrap_or(0).max(1500))
                    } else {
                        matched
                    }
                }).max()
            }).sum();
            if let Some(score) = score {
                let layout = &self.bundled[&entry.board].layouts[entry.variant];
                hits.push((layout.keys.len() != keys, std::cmp::Reverse(score), entry.board.as_str(), layout));
            }
        }
        hits.sort_by(|a,b| (a.0,a.1,a.2,&a.3.name).cmp(&(b.0,b.1,b.2,&b.3.name)));
        hits.into_iter().map(|(_,_,board,layout)| (board,layout)).collect()
    }

    /// The entries for a ZMK keyboard name (`corne`, `lily58`...), tried as
    /// written and with `-` for `_`.
    pub fn entries(&self, keyboard: &str) -> Option<&[Entry]> {
        let lower = keyboard.to_ascii_lowercase();
        self.keyboards
            .get(&lower)
            .or_else(|| self.keyboards.get(&lower.replace('-', "_")))
            .map(Vec::as_slice)
    }

    /// The QMK keyboard whose layout is used instead of `qmk`: keymap-drawer
    /// prefers its own better layouts (`crkbd/rev1` -> `corne_rotated`).
    /// An exact match wins over a prefix (a name ending in `/`).
    pub fn qmk_name(&self, qmk: &str) -> String {
        if let Some((_, to)) = self.mappings.iter().find(|(from, _)| from == qmk) {
            return to.clone();
        }
        match self.mappings.iter().find(|(from, _)| from.ends_with('/') && qmk.starts_with(from.as_str())) {
            Some((_, to)) => to.clone(),
            None => qmk.to_string(),
        }
    }

    /// The layout of the first of `keyboards` (ZMK names, best first) the
    /// table knows, with exactly `key_count` keys (0 = any). `cached` returns
    /// the `info.json` text of a QMK keyboard already downloaded.
    pub fn find(&self, keyboards: &[&str], key_count: usize, cached: &dyn Fn(&str) -> Option<String>) -> Found {
        let Some(entries) = keyboards.iter().find_map(|k| self.entries(k)) else {
            return Found::Unknown;
        };
        let fits = |l: &&PhysicalLayout| key_count == 0 || l.keys.len() == key_count;
        let mut download: Vec<String> = Vec::new();
        for entry in entries {
            let Some(qmk) = &entry.qmk else { continue };
            let qmk = self.qmk_name(qmk);
            let downloaded;
            let set = match self.bundled.get(&qmk) {
                Some(set) => set,
                None => match cached(&qmk).and_then(|text| LayoutSet::from_json(&text).ok()) {
                    Some(set) => {
                        downloaded = set;
                        &downloaded
                    }
                    None => {
                        if !download.contains(&qmk) {
                            download.push(qmk);
                        }
                        continue;
                    }
                },
            };
            let layout = match &entry.layout {
                Some(name) => set.named(name).filter(fits),
                None => set.layouts.iter().find(fits),
            };
            if let Some(layout) = layout {
                return Found::Layout(layout.clone());
            }
        }
        if download.is_empty() { Found::Unknown } else { Found::Download(download) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nothing_cached(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn gallery_search_matches_skipped_letters_typos_and_key_counts() {
        let catalog = Catalog::bundled();
        for query in ["crn 42", "coren", "CORNE"] {
            let (board, layout) = catalog.search_shapes(query, 42)[0];
            assert_eq!((board, layout.keys.len()), ("corne_rotated", 42));
        }
        assert!(catalog.search_shapes("xxzzqq", 42).is_empty());
    }

    #[test]
    fn the_table_loads() {
        let c = Catalog::bundled();
        assert!(c.entries("corne").is_some());
        assert!(c.entries("lily58").is_some());
        assert_eq!(c.source.commit.len(), 40);
    }

    #[test]
    fn corne_variants_are_told_apart_by_key_count() {
        let c = Catalog::bundled();
        let six = c.find(&["corne"], 42, &nothing_cached);
        let five = c.find(&["corne"], 36, &nothing_cached);
        let (Found::Layout(six), Found::Layout(five)) = (six, five) else { panic!("both are bundled") };
        assert_eq!((six.keys.len(), five.keys.len()), (42, 36));
        // The rotated thumb keys are in there.
        assert!(six.keys.iter().any(|k| k.r != 0.0));
    }

    #[test]
    fn names_are_looked_up_loosely() {
        let c = Catalog::bundled();
        assert!(c.entries("Corne").is_some());
        assert!(c.entries("CORNE-ISH_ZEN").is_some());
        assert!(c.entries("no_such_board").is_none());
    }

    #[test]
    fn wrong_key_count_is_never_accepted() {
        let c = Catalog::bundled();
        assert_eq!(c.find(&["corne"], 7, &nothing_cached), Found::Unknown);
    }

    #[test]
    fn unknown_keyboards_are_unknown() {
        assert_eq!(Catalog::bundled().find(&["my_hand_wired_thing"], 40, &nothing_cached), Found::Unknown);
    }

    #[test]
    fn remapping_prefers_exact_then_prefix() {
        let c = Catalog::bundled();
        assert_eq!(c.qmk_name("crkbd/rev1"), "corne_rotated");
        assert_eq!(c.qmk_name("boardsource/unicorne"), "corne_rotated");
        assert_eq!(c.qmk_name("planck/rev6"), "planck/rev6");
    }

    #[test]
    fn a_board_that_is_not_bundled_asks_for_a_download_then_uses_it() {
        let c = Catalog::parse(
            r#"{
                "source": {"repo": "test", "commit": ""},
                "keyboards": {"test_board": [{"qmk": "test/board", "layout": "LAYOUT_a"}]},
                "qmk_mappings": [],
                "layouts": {}
            }"#,
        )
        .unwrap();
        let name = "test_board";
        let qmk = "test/board";
        assert_eq!(c.find(&[name], 0, &nothing_cached), Found::Download(vec![qmk.to_string()]));

        let info = r#"{"layouts": {"LAYOUT_a": {"layout": [{"x":0,"y":0},{"x":1,"y":0},{"x":2,"y":0.5}]}}}"#;
        let cached = |k: &str| (k == qmk).then(|| info.to_string());
        match c.find(&[name], 3, &cached) {
            Found::Layout(l) => assert_eq!(l.keys.len(), 3),
            other => panic!("expected a layout, got {other:?}"),
        }
        // Downloaded, but for another number of keys: not accepted.
        assert_eq!(c.find(&[name], 4, &cached), Found::Unknown);
    }
}
