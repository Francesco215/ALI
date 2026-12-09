//! ZMK's built-in behaviors and what their parameters are, for the editor's
//! pickers. From `data/zmk-behaviors.json`.

use serde::Deserialize;

const JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/zmk-behaviors.json"));

#[derive(Debug, Deserialize)]
pub struct Behavior {
    /// With the ampersand: `&mt`.
    pub code: String,
    /// "Mod Tap"
    pub name: String,
    /// The kinds of its parameters, in order: `mod`, `code`, `layer`, `command`.
    #[serde(default)]
    pub params: Vec<String>,
    /// For a `command` parameter: what it can be.
    #[serde(default)]
    pub commands: Vec<BehaviorCommand>,
}

#[derive(Debug, Deserialize)]
pub struct BehaviorCommand {
    /// `BT_SEL`
    pub code: String,
    pub description: String,
    /// Parameters that follow the command (`BT_SEL 0`).
    #[serde(default, rename = "additionalParams")]
    pub additional: Vec<CommandParam>,
}

#[derive(Debug, Deserialize)]
pub struct CommandParam {
    pub name: String,
    /// The allowed values.
    #[serde(default, rename = "enum")]
    pub values: Vec<i64>,
}

impl Behavior {
    /// The command called `code`, for behaviors that take one.
    pub fn command(&self, code: &str) -> Option<&BehaviorCommand> {
        self.commands.iter().find(|c| c.code == code)
    }
}

/// Every built-in behavior, in the data file's order.
pub fn behaviors() -> &'static [Behavior] {
    static TABLE: std::sync::OnceLock<Vec<Behavior>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(JSON).expect("the bundled behaviors are valid"))
}

/// The behavior referenced as `code` (`&kp`).
pub fn behavior(code: &str) -> Option<&'static Behavior> {
    behaviors().iter().find(|b| b.code == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_loads_with_commands_and_parameters() {
        assert_eq!(behavior("&mt").unwrap().params, ["mod", "code"]);
        let bt = behavior("&bt").unwrap();
        assert_eq!(bt.command("BT_SEL").unwrap().additional[0].values, [0, 1, 2, 3, 4]);
        assert!(bt.command("BT_CLR").unwrap().additional.is_empty());
        let out = behavior("&out").unwrap();
        assert_eq!(out.command("OUT_USB").unwrap().description, "Prefer sending to USB");
    }
}
