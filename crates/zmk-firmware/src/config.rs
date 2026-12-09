//! A zmk-config repository: where it is and what it builds.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;

/// One firmware the config builds: a row of `build.yaml`'s matrix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub board: String,
    pub shield: Option<String>,
    pub snippet: Option<String>,
    /// Extra CMake arguments, already split like a shell would.
    pub cmake_args: Vec<String>,
    /// File name of the firmware without extension, as GitHub's workflow
    /// names it: `corne_left-nice_nano_v2-zmk`.
    pub artifact_name: String,
}

impl Target {
    /// A short name for the UI: the shield if there is one, else the board.
    pub fn name(&self) -> &str {
        self.shield.as_deref().unwrap_or(&self.board)
    }
}

#[derive(Clone, Debug)]
pub struct ConfigRepo {
    /// The repository root (the folder holding `config/` and `build.yaml`).
    pub root: PathBuf,
    /// `root/config`: passed to the build as `ZMK_CONFIG`.
    pub config_dir: PathBuf,
    pub targets: Vec<Target>,
}

impl ConfigRepo {
    /// The config repo a keymap file belongs to: the nearest ancestor of
    /// the file (symlinks resolved) that holds `config/west.yml`.
    pub fn discover(keymap: &Path) -> Option<ConfigRepo> {
        let file = std::fs::canonicalize(keymap).ok()?;
        file.ancestors()
            .skip(1)
            .find(|dir| dir.join("config/west.yml").is_file())
            .and_then(|root| ConfigRepo::load(root).ok())
    }

    pub fn load(root: &Path) -> Result<ConfigRepo, Error> {
        let root = std::fs::canonicalize(root)
            .map_err(|e| Error::new(format!("cannot open {}: {e}", root.display())))?;
        let config_dir = root.join("config");
        if !config_dir.join("west.yml").is_file() {
            return Err(Error::new(format!("{} has no config/west.yml", root.display())));
        }
        let build_yaml = root.join("build.yaml");
        let text = std::fs::read_to_string(&build_yaml)
            .map_err(|e| Error::new(format!("cannot read {}: {e}", build_yaml.display())))?;
        let targets = parse_build_matrix(&text)?;
        Ok(ConfigRepo { root, config_dir, targets })
    }

    /// The target whose firmware holds the keymap. In a split keyboard
    /// that is the central half: a dongle if there is one, else the left
    /// half (ZMK's default central); otherwise the only target.
    pub fn keymap_target(&self) -> Option<&Target> {
        let shield = |t: &&Target| t.shield.clone().unwrap_or_default().to_ascii_lowercase();
        self.targets
            .iter()
            .find(|t| shield(t).contains("dongle"))
            .or_else(|| self.targets.iter().find(|t| shield(t).ends_with("_left") || shield(t).ends_with("_central")))
            .or_else(|| self.targets.first())
    }

    /// Whether the repo is itself a Zephyr module (it then joins the build
    /// as `ZMK_EXTRA_MODULES`, as GitHub's workflow does).
    pub fn is_module(&self) -> bool {
        self.root.join("zephyr/module.yml").is_file()
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn into_vec(self) -> Vec<String> {
        match self {
            OneOrMany::One(s) => vec![s],
            OneOrMany::Many(v) => v,
        }
    }
}

#[derive(Deserialize, Default)]
struct Matrix {
    board: Option<OneOrMany>,
    shield: Option<OneOrMany>,
    #[serde(default)]
    include: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    board: String,
    shield: Option<String>,
    snippet: Option<String>,
    #[serde(rename = "cmake-args")]
    cmake_args: Option<String>,
    #[serde(rename = "artifact-name")]
    artifact_name: Option<String>,
}

/// `build.yaml` as GitHub's workflow reads it: every board × shield, then
/// each `include` entry.
pub fn parse_build_matrix(text: &str) -> Result<Vec<Target>, Error> {
    let matrix: Option<Matrix> =
        serde_yaml::from_str(text).map_err(|e| Error::new(format!("build.yaml: {e}")))?;
    let matrix = matrix.unwrap_or_default();
    let mut entries = Vec::new();
    let boards = matrix.board.map(OneOrMany::into_vec).unwrap_or_default();
    let shields = matrix.shield.map(OneOrMany::into_vec);
    for board in &boards {
        match &shields {
            Some(shields) => entries.extend(shields.iter().map(|s| Entry {
                board: board.clone(),
                shield: Some(s.clone()),
                snippet: None,
                cmake_args: None,
                artifact_name: None,
            })),
            None => entries.push(Entry {
                board: board.clone(),
                shield: None,
                snippet: None,
                cmake_args: None,
                artifact_name: None,
            }),
        }
    }
    entries.extend(matrix.include);
    entries
        .into_iter()
        .map(|e| {
            let cmake_args = match &e.cmake_args {
                Some(args) => shlex::split(args)
                    .ok_or_else(|| Error::new(format!("build.yaml: cannot split cmake-args {args:?}")))?,
                None => Vec::new(),
            };
            let artifact_name = e.artifact_name.clone().unwrap_or_else(|| match &e.shield {
                Some(shield) => format!("{shield}-{}-zmk", e.board),
                None => format!("{}-zmk", e.board),
            });
            Ok(Target { board: e.board, shield: e.shield, snippet: e.snippet, cmake_args, artifact_name })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CORNE: &str = "---\ninclude:\n  - board: nice_nano_v2\n    shield: corne_left\n    snippet: studio-rpc-usb-uart\n  - board: nice_nano_v2\n    shield: corne_right\n";

    #[test]
    fn include_entries() {
        let t = parse_build_matrix(CORNE).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].shield.as_deref(), Some("corne_left"));
        assert_eq!(t[0].snippet.as_deref(), Some("studio-rpc-usb-uart"));
        assert_eq!(t[0].artifact_name, "corne_left-nice_nano_v2-zmk");
        assert_eq!(t[1].snippet, None);
    }

    #[test]
    fn cross_product_and_args() {
        let yaml = "board: [ \"nice_nano_v2\" ]\nshield: [ \"a_left\", \"a_right\" ]\ninclude:\n  - board: bdn9_rev2\n    cmake-args: -DCONFIG_ZMK_STUDIO=y -DX=\"a b\"\n    artifact-name: bdn9\n";
        let t = parse_build_matrix(yaml).unwrap();
        assert_eq!(t.iter().map(Target::name).collect::<Vec<_>>(), ["a_left", "a_right", "bdn9_rev2"]);
        assert_eq!(t[2].cmake_args, ["-DCONFIG_ZMK_STUDIO=y", "-DX=a b"]);
        assert_eq!(t[2].artifact_name, "bdn9");
    }

    #[test]
    fn empty_file() {
        assert!(parse_build_matrix("# only comments\n").unwrap().is_empty());
    }

    #[test]
    fn central_is_left_or_dongle() {
        let repo = |yaml: &str| ConfigRepo {
            root: PathBuf::new(),
            config_dir: PathBuf::new(),
            targets: parse_build_matrix(yaml).unwrap(),
        };
        assert_eq!(repo(CORNE).keymap_target().unwrap().name(), "corne_left");
        let dongle = "board: [nice_nano_v2]\nshield: [corne_left, corne_right, corne_dongle]\n";
        assert_eq!(repo(dongle).keymap_target().unwrap().name(), "corne_dongle");
    }
}
