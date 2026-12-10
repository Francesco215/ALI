//! The `:` command line: what was typed, and the completions listed above
//! it. No UI here.

use zmk_core::keymap::DefinitionKind;

/// Something a command asks the editor to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Save,
    SaveAndQuit,
    Quit,
    Flash,
    /// Open the folder holding the built firmware, to copy it by hand.
    Manual,
    Undo,
    History,
    Open,
    Layer(usize),
    NewLayer(String),
    RenameLayer(String),
    Configure(DefinitionKind, String),
    Knob(usize),
    /// Set the selected key to a binding written out: `:bind &mo 2`.
    Bind(String),
    Setup,
    Tour,
    Doctor,
    UpdateApp,
    Assistant,
    Help,
}

pub struct Spec {
    /// What is typed after the `:` (one or two words).
    pub name: &'static str,
    /// Another name that works, not listed.
    pub alias: &'static str,
    pub args: &'static str,
    pub about: &'static str,
}

const fn spec(name: &'static str, alias: &'static str, args: &'static str, about: &'static str) -> Spec {
    Spec { name, alias, args, about }
}

/// In the order they are listed.
pub const COMMANDS: &[Spec] = &[
    spec("w", "save", "", "save the keymap"),
    spec("flash", "update", "", "put the keymap on your keyboard"),
    spec("layer", "", "<name or number>", "show another layer"),
    spec("layer new", "", "<name>", "add an empty layer"),
    spec("layer rename", "", "<name>", "rename this layer"),
    spec("bind", "", "<&behavior …>", "set the selected key"),
    spec("combo", "", "", "add a combo, or type its name to edit"),
    spec("macro", "", "", "add a macro, or type its name to edit"),
    spec("layer-rule", "", "", "add a layer rule, or type its name to edit"),
    spec("hold-tap", "", "", "add a hold-tap, or type its name to edit"),
    spec("knob", "", "", "set a knob's actions, optionally by number"),
    spec("undo", "u", "", "undo the last change"),
    spec("history", "", "", "earlier versions"),
    spec("open", "o", "", "choose another keyboard"),
    spec("assistant", "ai", "", "show the assistant setup command"),
    spec("update-app", "", "", "check for an ALI update"),
    spec("doctor", "", "", "check what is working"),
    spec("manual", "", "", "copy the firmware by hand"),
    spec("tour", "tutorial", "", "show the first steps again"),
    spec("setup", "", "", "run the setup again"),
    spec("help", "h", "", "list keys and commands"),
    spec("wq", "x", "", "save and quit"),
    spec("q", "quit", "", "quit"),
];

/// The layer a name or number means.
fn find_layer(text: &str, layers: &[String]) -> Option<usize> {
    if let Ok(n) = text.parse::<usize>() {
        return (n < layers.len()).then_some(n);
    }
    let lower = text.to_lowercase();
    layers
        .iter()
        .position(|l| l.to_lowercase() == lower)
        .or_else(|| layers.iter().position(|l| l.to_lowercase().starts_with(&lower)))
}

/// Read a command line (with or without its `:`). `layers` are the layer
/// names, by number. The error is a sentence for the user.
pub fn parse(line: &str, layers: &[String]) -> Result<Command, String> {
    let line = line.trim();
    let line = line.strip_prefix(':').unwrap_or(line).trim();
    let (word, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(a, b)| (a, b.trim()));
    let none = |command: Command| {
        if rest.is_empty() { Ok(command) } else { Err(format!(":{word} takes nothing after it")) }
    };
    match word {
        "" => Err("Type a command, or :help".into()),
        "w" | "save" => none(Command::Save),
        "wq" | "x" => none(Command::SaveAndQuit),
        "q" | "quit" => none(Command::Quit),
        "flash" | "update" => none(Command::Flash),
        "manual" => none(Command::Manual),
        "undo" | "u" => none(Command::Undo),
        "history" => none(Command::History),
        "open" | "o" => none(Command::Open),
        "setup" => none(Command::Setup),
        "tour" | "tutorial" => none(Command::Tour),
        "update-app" => none(Command::UpdateApp),
        "doctor" => none(Command::Doctor),
        "assistant" | "ai" => none(Command::Assistant),
        "help" | "h" => none(Command::Help),
        "bind" if rest.is_empty() => Err("Type the binding after :bind, like :bind &mo 1".into()),
        "bind" => Ok(Command::Bind(rest.to_string())),
        "combo" => Ok(Command::Configure(DefinitionKind::Combo, rest.to_string())),
        "macro" => Ok(Command::Configure(DefinitionKind::Macro, rest.to_string())),
        "layer-rule" => Ok(Command::Configure(DefinitionKind::ConditionalLayer, rest.to_string())),
        "hold-tap" => Ok(Command::Configure(DefinitionKind::HoldTap, rest.to_string())),
        "knob" if rest.is_empty() => Ok(Command::Knob(0)),
        "knob" => rest.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).map(Command::Knob)
            .ok_or_else(|| "Number the knobs from 1, for example :knob 2".into()),
        "layer" => {
            let (sub, name) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
            match sub {
                "" => Err("Which layer? Type its name or number after :layer".into()),
                "new" if name.is_empty() => Err("Type a name after :layer new".into()),
                "new" => Ok(Command::NewLayer(name.to_string())),
                "rename" if name.is_empty() => Err("Type a name after :layer rename".into()),
                "rename" => Ok(Command::RenameLayer(name.to_string())),
                _ => find_layer(rest, layers).map(Command::Layer).ok_or_else(|| format!("There is no layer {rest}")),
            }
        }
        other => Err(format!("There is no command :{other}. Type :help for the list.")),
    }
}

/// One line of the completion list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// What the line holds after choosing it (without the `:`).
    pub line: String,
    /// `:layer new <name>`
    pub shown: String,
    pub about: String,
    /// It still needs something typed after it.
    pub needs_more: bool,
}

/// What to list while `line` is being typed.
pub fn complete(line: &str, layers: &[String]) -> Vec<Completion> {
    let typed = line.strip_prefix(':').unwrap_or(line).to_lowercase();
    let typed = typed.trim_start();
    let mut out = Vec::new();
    // After `:layer `, the layers themselves.
    if let Some(rest) = typed.strip_prefix("layer ") {
        for (i, name) in layers.iter().enumerate() {
            let lower = name.to_lowercase();
            if lower.starts_with(rest) || i.to_string() == rest {
                out.push(Completion {
                    line: format!("layer {i}"),
                    shown: format!(":layer {i}"),
                    about: name.clone(),
                    needs_more: false,
                });
            }
        }
    }
    for spec in COMMANDS {
        // The command is listed while its name is being typed, and while its
        // argument is.
        let naming = spec.name.starts_with(typed) || (!typed.is_empty() && spec.alias == typed);
        let filling = !spec.args.is_empty() && typed.starts_with(&format!("{} ", spec.name));
        // `layer new x` is not also `:layer <name>`.
        let longer = filling
            && COMMANDS.iter().any(|c| {
                c.name != spec.name && c.name.starts_with(spec.name) && typed.starts_with(&format!("{} ", c.name))
            });
        if (naming || filling) && !longer && !(spec.name == "layer" && filling) {
            let args = if spec.args.is_empty() { String::new() } else { format!(" {}", spec.args) };
            out.push(Completion {
                line: if spec.args.is_empty() { spec.name.to_string() } else { format!("{} ", spec.name) },
                shown: format!(":{}{args}", spec.name),
                about: spec.about.to_string(),
                needs_more: !spec.args.is_empty(),
            });
        }
    }
    // What was typed exactly comes first.
    let typed = typed.trim_end();
    if !typed.is_empty() {
        out.sort_by_key(|c| {
            let name = c.line.trim_end();
            !(name == typed || COMMANDS.iter().any(|s| s.name == name && s.alias == typed))
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layers() -> Vec<String> {
        vec!["Base".into(), "Lower".into(), "Raise".into()]
    }

    #[test]
    fn commands_and_their_arguments() {
        let p = |s: &str| parse(s, &layers());
        assert_eq!(p(":w"), Ok(Command::Save));
        assert_eq!(p("wq"), Ok(Command::SaveAndQuit));
        assert_eq!(p(" :flash "), Ok(Command::Flash));
        assert_eq!(p("layer 2"), Ok(Command::Layer(2)));
        assert_eq!(p("layer raise"), Ok(Command::Layer(2)));
        assert_eq!(p("layer low"), Ok(Command::Layer(1)));
        assert_eq!(p("layer new Nav keys"), Ok(Command::NewLayer("Nav keys".into())));
        assert_eq!(p("layer rename Numbers"), Ok(Command::RenameLayer("Numbers".into())));
        assert_eq!(p("bind &mo 1"), Ok(Command::Bind("&mo 1".into())));
    }

    #[test]
    fn mistakes_are_explained() {
        let p = |s: &str| parse(s, &layers()).unwrap_err();
        assert_eq!(p("layer 7"), "There is no layer 7");
        assert_eq!(p("layer new"), "Type a name after :layer new");
        assert_eq!(p("w now"), ":w takes nothing after it");
        assert!(p("frobnicate").contains(":help"));
        assert!(!p("").is_empty());
    }

    #[test]
    fn completions_follow_what_is_typed() {
        let c = |s: &str| complete(s, &layers()).into_iter().map(|c| c.shown).collect::<Vec<_>>();
        assert_eq!(c("").len(), COMMANDS.len());
        // In the listed order before anything is typed.
        assert_eq!(c("")[..3], [":w", ":flash", ":layer <name or number>"]);
        assert_eq!(c("fl"), [":flash"]);
        assert_eq!(c("w")[0], ":w");
        assert_eq!(
            c("layer"),
            [":layer <name or number>", ":layer new <name>", ":layer rename <name>", ":layer-rule"]
        );
        assert_eq!(c("layer r"), [":layer 2", ":layer rename <name>"]);
        assert_eq!(c("layer new Nav"), [":layer new <name>"]);
        assert!(c("zzz").is_empty());
    }

    #[test]
    fn every_listed_command_parses() {
        for spec in COMMANDS {
            let line = match spec.name {
                "layer" => "layer 0".to_string(),
                "bind" => "bind &trans".to_string(),
                n if !spec.args.is_empty() => format!("{n} x"),
                n => n.to_string(),
            };
            assert!(parse(&line, &layers()).is_ok(), "{line}");
            if !spec.alias.is_empty() {
                assert_eq!(parse(spec.alias, &layers()), parse(spec.name, &layers()), "{}", spec.alias);
            }
        }
    }
}
