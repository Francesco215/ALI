//! The key editor's search: what can go on a key, then the parameters a
//! behavior asks for, one at a time. Also says in plain words what a binding
//! does. No UI here.

use zmk_core::behaviors::{self, Behavior};
use zmk_core::keycodes::KeycodeCatalog;
use zmk_core::keymap::Binding;

/// How many keycodes a search lists.
pub const LIMIT: usize = 50;

/// The behaviors in the order they are offered before anything is typed.
const OFFERED: &[&str] = &[
    "&kp", "&mt", "&lt", "&mo", "&tog", "&sl", "&to", "&sk", "&trans", "&none", "&bt", "&out", "&caps_word",
    "&key_repeat", "&rgb_ug", "&bl", "&ext_power", "&reset", "&bootloader",
];

const MODIFIERS: &[(&str, &str)] = &[
    ("LSHFT", "Left Shift"),
    ("LCTRL", "Left Control"),
    ("LALT", "Left Alt"),
    ("LGUI", "Left Super / Command"),
    ("RSHFT", "Right Shift"),
    ("RCTRL", "Right Control"),
    ("RALT", "Right Alt"),
    ("RGUI", "Right Super / Command"),
];

/// What is being picked.
#[derive(Clone, Default)]
pub enum Step {
    /// What the key does.
    #[default]
    Pick,
    /// The next parameter of `behavior`; `values` are the ones chosen so far.
    Param { behavior: &'static Behavior, values: Vec<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Key,
    Modifier,
    Layer,
    Command,
    Number(&'static [i64]),
}

/// What the choices depend on, besides what is typed.
pub struct Context<'a> {
    pub catalog: &'a KeycodeCatalog,
    /// Layer names, by number.
    pub layers: Vec<String>,
    /// What the key does now.
    pub current: Option<Binding>,
}

#[derive(Clone)]
pub enum Pick {
    Bind(Binding),
    Behavior(&'static Behavior),
    Value(String),
}

#[derive(Clone)]
pub struct Choice {
    /// `ENTER`, `&mt`, `LSHFT`
    pub name: String,
    /// "Keyboard Return", "hold-tap"
    pub about: String,
    pub pick: Pick,
}

pub enum Outcome {
    Next(Step),
    Done(Binding),
    Invalid(String),
}

/// One line saying what a behavior is for.
pub fn about(behavior: &Behavior) -> String {
    match behavior.code.as_str() {
        "&kp" => "press a key",
        "&mt" => "hold-tap: modifier if held",
        "&lt" => "layer-tap: layer if held",
        "&mo" => "layer while held",
        "&tog" => "layer on or off",
        "&sl" => "layer for one key",
        "&to" => "go to a layer",
        "&sk" => "modifier for one key",
        "&trans" => "same as layer below",
        "&none" => "do nothing",
        "&bt" => "Bluetooth",
        "&out" => "USB or Bluetooth",
        "&caps_word" => "caps until you pause",
        "&key_repeat" => "repeat the last key",
        "&rgb_ug" => "RGB lights",
        "&bl" => "backlight",
        "&ext_power" => "power to lights",
        "&reset" => "restart the keyboard",
        "&bootloader" => "restart for updating",
        _ => return behavior.name.clone(),
    }
    .to_string()
}

/// The parameters `behavior` takes, given the ones chosen so far (a command
/// may need a number after it).
pub fn params(behavior: &'static Behavior, values: &[String]) -> Vec<ParamKind> {
    let mut kinds: Vec<ParamKind> = behavior
        .params
        .iter()
        .map(|p| match p.as_str() {
            "mod" => ParamKind::Modifier,
            "layer" => ParamKind::Layer,
            "command" => ParamKind::Command,
            _ => ParamKind::Key,
        })
        .collect();
    if kinds.first() == Some(&ParamKind::Command) {
        if let Some(command) = values.first().and_then(|v| behavior.command(v)) {
            kinds.extend(command.additional.iter().map(|p| ParamKind::Number(&p.values)));
        }
    }
    kinds
}

/// "hold", "tap", "layer": the name of parameter `index`.
pub fn field_name(behavior: &'static Behavior, values: &[String], index: usize) -> String {
    match (behavior.code.as_str(), index) {
        ("&mt", 0) => "hold".into(),
        ("&mt", 1) | ("&lt", 1) => "tap".into(),
        _ => match params(behavior, values).get(index) {
            Some(ParamKind::Layer) => "layer".into(),
            Some(ParamKind::Modifier) => "modifier".into(),
            Some(ParamKind::Command) => "command".into(),
            Some(ParamKind::Number(_)) => values
                .first()
                .and_then(|v| behavior.command(v))
                .and_then(|c| c.additional.get(index - 1))
                .map_or_else(|| "number".into(), |p| p.name.clone()),
            _ => "key".into(),
        },
    }
}

/// What the key has now for parameter `index` of `behavior`, to offer first.
fn current_value(behavior: &Behavior, index: usize, context: &Context) -> Option<String> {
    let current = context.current.as_ref()?;
    if current.behavior == behavior.code {
        return current.params.get(index).cloned();
    }
    // Turning a plain key into a hold-tap keeps its letter on the tap.
    let tap = matches!((behavior.code.as_str(), index), ("&mt", 1) | ("&lt", 1));
    (tap && current.behavior == "&kp").then(|| current.params.first().cloned()).flatten()
}

fn behavior_choice(behavior: &'static Behavior) -> Choice {
    Choice { name: behavior.code.clone(), about: about(behavior), pick: Pick::Behavior(behavior) }
}

fn starts_with(text: &str, query: &str) -> bool {
    text.to_ascii_lowercase().starts_with(query)
}

fn contains(text: &str, query: &str) -> bool {
    text.to_ascii_lowercase().contains(query)
}

/// What to list for `query` at `step`.
pub fn choices(step: &Step, query: &str, context: &Context) -> Vec<Choice> {
    match step {
        Step::Pick => pick_choices(query.trim(), context),
        Step::Param { behavior, values } => param_choices(behavior, values, query.trim(), context),
    }
}

fn pick_choices(query: &str, context: &Context) -> Vec<Choice> {
    // A whole binding, written out.
    if query.starts_with('&') {
        let mut out = Vec::new();
        if let Ok(binding) = Binding::parse(query) {
            out.push(Choice { name: binding.to_source(), about: "use exactly this".into(), pick: Pick::Bind(binding) });
        }
        if !query.contains(char::is_whitespace) {
            let word = query.to_ascii_lowercase();
            out.extend(behaviors::behaviors().iter().filter(|b| b.code.starts_with(&word)).map(behavior_choice));
        }
        return out;
    }
    if query.is_empty() {
        let mut offered: Vec<&'static Behavior> = OFFERED.iter().filter_map(|c| behaviors::behavior(c)).collect();
        if let Some(current) = &context.current {
            offered.sort_by_key(|b| b.code != current.behavior);
        }
        return offered.into_iter().map(behavior_choice).collect();
    }

    let word = query.to_ascii_lowercase();
    let exact: Vec<&'static Behavior> =
        behaviors::behaviors().iter().filter(|b| b.code[1..] == word).collect();
    let by_code: Vec<&'static Behavior> = behaviors::behaviors()
        .iter()
        .filter(|b| word.len() >= 2 && b.code[1..] != word && b.code[1..].starts_with(&word))
        .collect();
    let by_word: Vec<&'static Behavior> = behaviors::behaviors()
        .iter()
        .filter(|b| {
            word.len() >= 3
                && !exact.iter().chain(&by_code).any(|a| a.code == b.code)
                && format!("{} {}", b.name, about(b)).split([' ', '-', ':']).any(|w| starts_with(w, &word))
        })
        .collect();
    let (starting, other): (Vec<Choice>, Vec<Choice>) = context
        .catalog
        .search(query, LIMIT)
        .into_iter()
        .map(|hit| Choice {
            about: context.catalog.get(hit.index).description.clone(),
            pick: Pick::Bind(Binding { behavior: "&kp".into(), params: vec![hit.name.clone()], span: 0..0 }),
            name: hit.name,
        })
        .partition(|c| starts_with(&c.name, &word));

    let mut out: Vec<Choice> = exact.into_iter().map(behavior_choice).collect();
    // `LC(LS(T))`: a key with modifiers, which no search would find.
    if query.contains('(') {
        if let Ok(binding) = Binding::parse(&format!("&kp {query}")) {
            out.push(Choice { name: query.to_string(), about: "use exactly this".into(), pick: Pick::Bind(binding) });
        }
    }
    out.extend(starting);
    out.extend(by_code.into_iter().map(behavior_choice));
    out.extend(other);
    out.extend(by_word.into_iter().map(behavior_choice));
    out
}

fn param_choices(behavior: &'static Behavior, values: &[String], query: &str, context: &Context) -> Vec<Choice> {
    let index = values.len();
    let Some(kind) = params(behavior, values).get(index).copied() else { return Vec::new() };
    let word = query.to_ascii_lowercase();
    let current = current_value(behavior, index, context);
    let value = |name: String, about: String| Choice { pick: Pick::Value(name.clone()), name, about };
    let mut out: Vec<Choice> = match kind {
        ParamKind::Key => {
            let mut out: Vec<Choice> = context
                .catalog
                .search(query, LIMIT)
                .into_iter()
                .map(|hit| value(hit.name.clone(), context.catalog.get(hit.index).description.clone()))
                .collect();
            if query.contains('(') && Binding::parse(&format!("&kp {query}")).is_ok() {
                out.insert(0, value(query.to_string(), "use exactly this".into()));
            }
            out
        }
        ParamKind::Modifier => MODIFIERS
            .iter()
            .filter(|(code, name)| contains(code, &word) || contains(name, &word))
            .map(|(code, name)| value(code.to_string(), name.to_string()))
            .collect(),
        ParamKind::Layer => context
            .layers
            .iter()
            .enumerate()
            .filter(|(i, name)| i.to_string().starts_with(&word) || contains(name, &word))
            .map(|(i, name)| value(i.to_string(), name.clone()))
            .collect(),
        ParamKind::Command => behavior
            .commands
            .iter()
            .filter(|c| contains(&c.code, &word) || contains(&c.description, &word))
            .map(|c| value(c.code.clone(), c.description.clone()))
            .collect(),
        ParamKind::Number(allowed) => allowed
            .iter()
            .map(|n| n.to_string())
            .filter(|n| n.starts_with(&word))
            .map(|n| value(n, String::new()))
            .collect(),
    };
    // Before anything is typed, what the key has now comes first.
    if let Some(current) = current.filter(|_| query.is_empty()) {
        match out.iter().position(|c| c.name == current) {
            Some(i) => {
                let choice = out.remove(i);
                out.insert(0, choice);
            }
            None => out.insert(0, value(current, "what it is now".into())),
        }
    }
    out
}

/// Whether Enter with nothing typed may take the first choice. It may when
/// that choice is safe: what the key has now, or the top of a short list the
/// user was just asked to pick from. Never the first of every key there is
/// (a repeated Enter would then overwrite keys).
pub fn enter_takes_first(step: &Step, context: &Context) -> bool {
    match step {
        Step::Pick => false,
        Step::Param { behavior, values } => match params(behavior, values).get(values.len()) {
            Some(ParamKind::Key) => current_value(behavior, values.len(), context).is_some(),
            Some(_) => true,
            None => false,
        },
    }
}

/// What the key would become if `value` were picked at this step and every
/// parameter still to come kept what the key has now, for the preview. None
/// when some parameter has nothing to keep.
pub fn tentative(step: &Step, value: &str, context: &Context) -> Option<Binding> {
    let Step::Param { behavior, values } = step else { return None };
    let mut values = values.clone();
    values.push(value.to_string());
    while values.len() < params(behavior, &values).len() {
        values.push(current_value(behavior, values.len(), context)?);
    }
    match choose(&Step::Param { behavior, values: values[..values.len() - 1].to_vec() }, &Pick::Value(values.last()?.clone())) {
        Outcome::Done(binding) => Some(binding),
        _ => None,
    }
}

/// Take `pick` at `step`.
pub fn choose(step: &Step, pick: &Pick) -> Outcome {
    let assemble = |behavior: &Behavior, values: &[String]| {
        let text = std::iter::once(behavior.code.clone()).chain(values.iter().cloned()).collect::<Vec<_>>();
        match Binding::parse(&text.join(" ")) {
            Ok(binding) => Outcome::Done(binding),
            Err(err) => Outcome::Invalid(err.message),
        }
    };
    match (step, pick) {
        (_, Pick::Bind(binding)) => Outcome::Done(binding.clone()),
        (_, Pick::Behavior(behavior)) => {
            if params(behavior, &[]).is_empty() {
                assemble(behavior, &[])
            } else {
                Outcome::Next(Step::Param { behavior, values: Vec::new() })
            }
        }
        (Step::Param { behavior, values }, Pick::Value(value)) => {
            let mut values = values.clone();
            values.push(value.clone());
            if values.len() >= params(behavior, &values).len() {
                assemble(behavior, &values)
            } else {
                Outcome::Next(Step::Param { behavior, values })
            }
        }
        (Step::Pick, Pick::Value(value)) => Outcome::Invalid(format!("`{value}` is not a binding")),
    }
}

/// One step back; `None` from the first step (close the editor).
pub fn back(step: &Step) -> Option<Step> {
    match step {
        Step::Pick => None,
        Step::Param { behavior, values } => Some(match values.split_last() {
            Some((_, rest)) => Step::Param { behavior, values: rest.to_vec() },
            None => Step::Pick,
        }),
    }
}

/// "LC(LS(T))" -> "Ctrl+Shift+T"; a symbol keycode -> its character.
pub fn key_name(param: &str, catalog: &KeycodeCatalog) -> String {
    for (wrapper, name) in [("LC(", "Ctrl+"), ("LS(", "Shift+"), ("LA(", "Alt+"), ("LG(", "Super+")] {
        if let Some(inner) = param.strip_prefix(wrapper).and_then(|p| p.strip_suffix(')')) {
            return format!("{name}{}", key_name(inner, catalog));
        }
    }
    if let Some((_, name)) = MODIFIERS.iter().find(|(code, _)| *code == param) {
        return name.to_string();
    }
    let symbol = catalog.find(param).and_then(|i| catalog.get(i).symbol.as_deref());
    match symbol {
        Some(s) if s.chars().count() == 1 && s.chars().all(|c| c.is_ascii_graphic()) => s.to_string(),
        _ => param.to_string(),
    }
}

/// What a binding does, in plain words.
pub fn describe(binding: &Binding, layers: &[String], catalog: &KeycodeCatalog) -> String {
    let p = |i: usize| binding.params.get(i).map(String::as_str).unwrap_or("?");
    let key = |i: usize| key_name(p(i), catalog);
    let layer = |i: usize| match p(i).parse::<usize>().ok().and_then(|n| layers.get(n)) {
        Some(name) => format!("layer {} ({name})", p(i)),
        None => format!("layer {}", p(i)),
    };
    match binding.behavior.as_str() {
        "&kp" => format!("Types {}", key(0)),
        "&mt" => format!("Tap for {}, hold for {}", key(1), key(0)),
        "&lt" => format!("Tap for {}, hold for {}", key(1), layer(0)),
        "&mo" => format!("Uses {} while held", layer(0)),
        "&tog" => format!("Switches {} on or off", layer(0)),
        "&to" => format!("Goes to {}", layer(0)),
        "&sl" => format!("Uses {} for the next key", layer(0)),
        "&sk" => format!("Holds {} for the next key", key(0)),
        "&trans" => "Does what the layer below does".into(),
        "&none" => "Does nothing".into(),
        code => match behaviors::behavior(code) {
            Some(behavior) => match behavior.command(p(0)) {
                Some(command) => {
                    let number = binding.params.get(1).map(|n| format!(" {n}")).unwrap_or_default();
                    format!("{}: {}{number}", behavior.name, command.code)
                }
                None => behavior.name.clone(),
            },
            None => format!("Your own behavior, {code}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context<'a>(catalog: &'a KeycodeCatalog, current: Option<&str>) -> Context<'a> {
        Context {
            catalog,
            layers: vec!["Base".into(), "Lower".into(), "Raise".into()],
            current: current.map(|c| Binding::parse(c).unwrap()),
        }
    }

    fn names(step: &Step, query: &str, context: &Context) -> Vec<String> {
        choices(step, query, context).into_iter().map(|c| c.name).collect()
    }

    /// Choose the first match for each query in turn; the binding at the end.
    fn walk(queries: &[&str], context: &Context) -> String {
        let mut step = Step::Pick;
        for (i, query) in queries.iter().enumerate() {
            let list = choices(&step, query, context);
            let first = list.first().unwrap_or_else(|| panic!("nothing for {query:?}"));
            match choose(&step, &first.pick) {
                Outcome::Next(next) => step = next,
                Outcome::Done(binding) => {
                    assert_eq!(i, queries.len() - 1, "finished early at {query:?}");
                    return binding.to_source();
                }
                Outcome::Invalid(why) => panic!("{why}"),
            }
        }
        panic!("not finished");
    }

    #[test]
    fn typing_a_key_name_binds_it() {
        let catalog = KeycodeCatalog::bundled();
        let context = context(&catalog, None);
        assert_eq!(walk(&["ent"], &context), "&kp ENTER");
        assert_eq!(walk(&["tab"], &context), "&kp TAB");
        assert_eq!(walk(&["LC(LS(T))"], &context), "&kp LC(LS(T))");
        assert_eq!(walk(&["&mo 2"], &context), "&mo 2");
        assert!(names(&Step::Pick, "&nonsense thing", &context).is_empty() || !names(&Step::Pick, "&nonsense", &context).contains(&"&kp".to_string()));
    }

    #[test]
    fn behaviors_ask_for_their_parameters() {
        let catalog = KeycodeCatalog::bundled();
        let plain = context(&catalog, Some("&kp F"));
        // The tap is the key's letter, offered first, so Enter keeps it.
        assert_eq!(walk(&["mt", "lshft", ""], &plain), "&mt LSHFT F");
        assert_eq!(walk(&["mo", "low"], &plain), "&mo 1");
        assert_eq!(walk(&["lt", "2", "spa"], &plain), "&lt 2 SPACE");
        assert_eq!(walk(&["bt", "BT_SEL", "3"], &plain), "&bt BT_SEL 3");
        assert_eq!(walk(&["bt", "BT_CLR"], &plain), "&bt BT_CLR");
        assert_eq!(walk(&["trans"], &plain), "&trans");
    }

    #[test]
    fn every_behavior_and_command_assembles_into_a_valid_binding() {
        let catalog = KeycodeCatalog::bundled();
        let context = context(&catalog, None);
        for behavior in behaviors::behaviors() {
            let commands: Vec<Option<&str>> = match behavior.commands.is_empty() {
                true => vec![None],
                false => behavior.commands.iter().map(|c| Some(c.code.as_str())).collect(),
            };
            for command in commands {
                let mut step = Step::Pick;
                let mut pick = Pick::Behavior(behavior);
                let mut tries = 0;
                loop {
                    match choose(&step, &pick) {
                        Outcome::Done(_) => break,
                        Outcome::Invalid(why) => panic!("{} {command:?}: {why}", behavior.code),
                        Outcome::Next(next) => step = next,
                    }
                    let list = choices(&step, "", &context);
                    let wanted = match &step {
                        Step::Param { values, .. } if values.is_empty() => command,
                        _ => None,
                    };
                    pick = match wanted {
                        Some(code) => Pick::Value(code.to_string()),
                        None => list.first().expect("a choice").pick.clone(),
                    };
                    tries += 1;
                    assert!(tries < 5);
                }
            }
        }
    }

    #[test]
    fn before_typing_the_key_s_own_behavior_comes_first() {
        let catalog = KeycodeCatalog::bundled();
        let context = context(&catalog, Some("&mt LCTRL A"));
        assert_eq!(names(&Step::Pick, "", &context)[0], "&mt");
        let mt = Step::Param { behavior: behaviors::behavior("&mt").unwrap(), values: vec![] };
        assert_eq!(names(&mt, "", &context)[0], "LCTRL");
    }

    #[test]
    fn enter_with_nothing_typed_only_takes_a_safe_choice() {
        let catalog = KeycodeCatalog::bundled();
        let letter = context(&catalog, Some("&kp F"));
        let layer = context(&catalog, Some("&mo 1"));
        let step = |code: &str, values: &[&str]| Step::Param {
            behavior: behaviors::behavior(code).unwrap(),
            values: values.iter().map(|v| v.to_string()).collect(),
        };
        assert!(!enter_takes_first(&Step::Pick, &letter));
        // The key's letter is offered first as the tap.
        assert!(enter_takes_first(&step("&mt", &["LSHFT"]), &letter));
        // With no key to keep, the first of all keycodes is not taken.
        assert!(!enter_takes_first(&step("&mt", &["LSHFT"]), &layer));
        assert!(enter_takes_first(&step("&mt", &[]), &layer));
    }

    #[test]
    fn the_preview_keeps_what_the_key_has_for_the_rest() {
        let catalog = KeycodeCatalog::bundled();
        let letter = context(&catalog, Some("&kp F"));
        let hold = Step::Param { behavior: behaviors::behavior("&mt").unwrap(), values: vec![] };
        assert_eq!(tentative(&hold, "LSHFT", &letter).map(|b| b.to_source()), Some("&mt LSHFT F".into()));
        assert!(tentative(&hold, "LSHFT", &context(&catalog, Some("&mo 1"))).is_none());
        assert!(tentative(&Step::Pick, "A", &letter).is_none());
    }

    #[test]
    fn going_back_undoes_one_choice() {
        let mt = behaviors::behavior("&mt").unwrap();
        let second = Step::Param { behavior: mt, values: vec!["LSHFT".into()] };
        let first = back(&second).unwrap();
        assert!(matches!(&first, Step::Param { values, .. } if values.is_empty()));
        assert!(matches!(back(&first), Some(Step::Pick)));
        assert!(back(&Step::Pick).is_none());
    }

    #[test]
    fn plain_words() {
        let catalog = KeycodeCatalog::bundled();
        let layers: Vec<String> = vec!["Base".into(), "Lower".into()];
        let d = |s: &str| describe(&Binding::parse(s).unwrap(), &layers, &catalog);
        assert_eq!(d("&kp SEMI"), "Types ;");
        assert_eq!(d("&kp LC(LS(T))"), "Types Ctrl+Shift+T");
        assert_eq!(d("&mt LSHFT F"), "Tap for F, hold for Left Shift");
        assert_eq!(d("&mo 1"), "Uses layer 1 (Lower) while held");
        assert_eq!(d("&trans"), "Does what the layer below does");
        assert_eq!(d("&bt BT_SEL 2"), "Bluetooth: BT_SEL 2");
        assert_eq!(d("&caps_word"), "Caps Word");
    }
}
