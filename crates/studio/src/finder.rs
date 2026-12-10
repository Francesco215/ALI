//! Labels, fields and search results for editing a key. No UI here.

use zmk_core::behaviors::{self, Behavior};
use zmk_core::keycodes::KeycodeCatalog;
use zmk_core::keymap::{Binding, DefinitionKind, Keymap, macro_forwarding};

/// How many keycodes a search lists.
pub const LIMIT: usize = 50;

/// The behaviors in the order they are offered before anything is typed.
const OFFERED: &[&str] = &[
    "&kp",
    "&mt",
    "&lt",
    "&mo",
    "&tog",
    "&sl",
    "&to",
    "&sk",
    "&kt",
    "&trans",
    "&none",
    "&bt",
    "&mkp",
    "&mmv",
    "&msc",
    "&out",
    "&caps_word",
    "&key_repeat",
    "&gresc",
    "&rgb_ug",
    "&bl",
    "&ext_power",
    "&reset",
    "&bootloader",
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Key,
    Modifier,
    Layer,
    Command,
    Number(&'static [i64]),
    Raw,
}

#[derive(Clone)]
pub enum Pick {
    Bind(Binding),
    Behavior(&'static Behavior),
    Named(String),
    Value(String),
    Source,
}

#[derive(Clone)]
pub struct Choice {
    /// `ENTER`, `&mt`, `LSHFT`
    pub name: String,
    /// "Keyboard Return", "hold-tap"
    pub about: String,
    pub pick: Pick,
}

pub fn action_name(behavior: &Behavior) -> &str {
    match behavior.code.as_str() {
        "&kp" => "Key press",
        "&mt" => "Tap and hold",
        "&lt" => "Layer on hold",
        "&mo" => "Layer while held",
        "&tog" => "Toggle layer",
        "&sl" => "Layer for one key",
        "&to" => "Go to layer",
        "&sk" => "Sticky key",
        "&trans" => "Use layer below",
        "&none" => "Do nothing",
        "&out" => "USB or Bluetooth",
        "&key_repeat" => "Repeat last key",
        "&rgb_ug" => "RGB lights",
        "&ext_power" => "External power",
        "&reset" => "Restart keyboard",
        "&bootloader" => "Restart for updating",
        _ => &behavior.name,
    }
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
        ("&mt", 0) | ("&lt", 0) => "hold".into(),
        ("&mt", 1) | ("&lt", 1) => "tap".into(),
        ("&bt", 1) => "slot".into(),
        ("&mkp", 0) => "button".into(),
        ("&mmv" | "&msc", 0) => "direction".into(),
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

/// A known behavior whose values can all be shown in the edit row.
pub fn editable_behavior(binding: &Binding) -> Option<&'static Behavior> {
    let behavior = behaviors::behavior(&binding.behavior)?;
    (binding.params.len() <= params(behavior, &binding.params).len()).then_some(behavior)
}

/// Changing the action keeps values that still mean the same thing, such as a
/// key press becoming the tap of a hold-tap.
pub fn change_action(current: &Binding, behavior: &'static Behavior) -> Binding {
    if current.behavior == behavior.code {
        return current.clone();
    }
    let old = editable_behavior(current).map(|spec| params(spec, &current.params)).unwrap_or_default();
    let values = params(behavior, &[])
        .into_iter()
        .map(|kind| {
            if matches!(kind, ParamKind::Key | ParamKind::Layer | ParamKind::Modifier) {
                if let Some(value) = old.iter().position(|k| *k == kind).and_then(|i| current.params.get(i)) {
                    return value.clone();
                }
            }
            String::new()
        })
        .collect();
    Binding { behavior: behavior.code.clone(), params: values, span: 0..0 }
}

/// Replacing a command replaces the set of fields it takes. In particular
/// switching away from BT_SEL must never leave the old slot in the binding.
pub fn set_parameter(binding: &mut Binding, index: usize, value: String) {
    let Some(behavior) = editable_behavior(binding) else { return };
    let kinds = params(behavior, &binding.params);
    let Some(kind) = kinds.get(index) else { return };
    binding.params.resize(kinds.len(), String::new());
    if binding.params[index] == value {
        return;
    }
    binding.params[index] = value;
    if *kind == ParamKind::Command {
        binding.params.truncate(index + 1);
        binding.params.resize(params(behavior, &binding.params).len(), String::new());
    }
}

fn contains(text: &str, query: &str) -> bool {
    text.to_ascii_lowercase().contains(query)
}

fn written_binding(query: &str) -> Option<Choice> {
    let binding = Binding::parse(query).ok()?;
    Some(Choice { name: binding.to_source(), about: "Use as written".into(), pick: Pick::Bind(binding) })
}

pub fn action_choices(query: &str, keymap: &Keymap, current: &Binding) -> Vec<Choice> {
    let query = query.trim();
    let word = query.trim_start_matches('&').replace('_', " ").to_ascii_lowercase();
    let matches = |name: &str, code: &str| contains(name, &word) || contains(&code.replace('_', " "), &word);
    let mut actions = Vec::new();
    for spec in OFFERED.iter().filter_map(|code| behaviors::behavior(code)) {
        let name = action_name(spec);
        if matches(name, &spec.code) || contains(&spec.name, &word) {
            actions.push((
                spec.code.clone(),
                Choice { name: name.into(), about: spec.code.clone(), pick: Pick::Behavior(spec) },
            ));
        }
    }

    let mut named: Vec<_> = keymap.local_behaviors().iter().map(|(label, _)| format!("&{label}")).collect();
    if !current.behavior.is_empty() && behaviors::behavior(&current.behavior).is_none() {
        named.push(current.behavior.clone());
    }
    named.sort_unstable();
    named.dedup();
    for code in named {
        if behaviors::behavior(&code).is_none() && matches("", &code) {
            let option = Choice { name: code.clone(), about: "Named action".into(), pick: Pick::Named(code.clone()) };
            actions.push((code, option));
        }
    }

    actions.sort_by_key(|(code, _)| {
        if query.is_empty() {
            code != &current.behavior
        } else {
            !code.trim_start_matches('&').replace('_', " ").eq_ignore_ascii_case(&word)
        }
    });

    let mut choices: Vec<Choice> = actions.into_iter().map(|(_, choice)| choice).collect();
    if query.starts_with('&') && (query.contains(char::is_whitespace) || choices.is_empty()) {
        if let Some(choice) = written_binding(query) {
            choices.insert(0, choice);
        }
    }
    if contains("edit binding text zmk source", &word) {
        choices.push(Choice { name: "Edit binding text".into(), about: "ZMK source".into(), pick: Pick::Source });
    }
    choices
}

pub fn key_choices(query: &str, catalog: &KeycodeCatalog) -> Vec<Choice> {
    let query = query.trim();
    if query.starts_with('&') {
        return written_binding(query).into_iter().collect();
    }
    let mut choices: Vec<_> = catalog
        .search(query, LIMIT)
        .into_iter()
        .map(|hit| Choice {
            about: catalog.get(hit.index).description.clone(),
            pick: Pick::Value(hit.name.clone()),
            name: hit.name,
        })
        .collect();
    if query.contains('(') && Binding::parse(&format!("&kp {query}")).is_ok() {
        choices
            .insert(0, Choice { name: query.into(), about: "Use as written".into(), pick: Pick::Value(query.into()) });
    }
    choices
}

const MACRO_CONTROLS: &[(&str, &str, bool)] = &[
    ("&macro_tap", "Tap the following actions", false),
    ("&macro_press", "Press and hold the following actions", false),
    ("&macro_release", "Release the following actions", false),
    ("&macro_pause_for_release", "Wait until the macro key is released", false),
    ("&macro_wait_time", "Set the delay between later actions (ms)", true),
    ("&macro_tap_time", "Set how long later taps are held (ms)", true),
    ("&macro_param_1to1", "Forward argument 1 to the next action's first value", false),
    ("&macro_param_1to2", "Forward argument 1 to the next action's second value", false),
    ("&macro_param_2to1", "Forward argument 2 to the next action's first value", false),
    ("&macro_param_2to2", "Forward argument 2 to the next action's second value", false),
];

pub fn macro_control_label(code: &str) -> Option<&'static str> {
    MACRO_CONTROLS.iter().find(|(control, _, _)| *control == code).map(|(_, label, _)| *label)
}

pub fn definition_choices(
    query: &str,
    keymap: &Keymap,
    catalog: &KeycodeCatalog,
    current: &Binding,
    reference_only: bool,
    macro_step: bool,
) -> Vec<Choice> {
    let query = query.trim();
    let mut choices = action_choices(query, keymap, current);
    if reference_only {
        choices.retain_mut(|choice| {
            let code = match &choice.pick {
                Pick::Behavior(spec) if spec.params.len() <= 1 && spec.commands.is_empty() => &spec.code,
                Pick::Named(code) if !keymap.local_behaviors().iter().any(|(label, count)| {
                    *count > 1 && code.strip_prefix('&') == Some(label)
                }) => code,
                Pick::Bind(binding) if binding.params.is_empty() => &binding.behavior,
                _ => return false,
            };
            choice.pick = Pick::Bind(Binding { behavior: code.clone(), params: Vec::new(), span: 0..0 });
            true
        });
        return choices;
    }

    if macro_step {
        let word = query.trim_start_matches('&').replace('_', " ").to_ascii_lowercase();
        let controls = MACRO_CONTROLS.iter().filter(|(code, title, _)| {
            contains(&code.replace('_', " "), &word) || contains(title, &word)
        }).map(|&(code, title, _)| Choice { name: title.into(), about: code.into(), pick: Pick::Named(code.into()) });
        choices.extend(controls);
        choices.sort_by_key(|choice| match &choice.pick {
            Pick::Named(code) if macro_control_label(code).is_some() && code.trim_start_matches('&') == query.trim_start_matches('&') => 0,
            _ => 1,
        });
    }
    if !query.is_empty() && !query.starts_with('&') {
        let keys = key_choices(query, catalog).into_iter().filter_map(|mut choice| {
            let Pick::Value(value) = choice.pick else { return None };
            choice.pick = Pick::Bind(Binding { behavior: "&kp".into(), params: vec![value], span: 0..0 });
            Some(choice)
        });
        choices.extend(keys);
        choices.sort_by_key(|choice| !choice.name.eq_ignore_ascii_case(query));
    }
    choices
}

pub struct NamedFields {
    pub kinds: Vec<ParamKind>,
    pub hold_tap: bool,
}

pub fn named_fields(keymap: &Keymap, code: &str) -> Option<NamedFields> {
    if let Some((_, _, timed)) = MACRO_CONTROLS.iter().find(|(control, _, _)| *control == code) {
        let kinds = if *timed { vec![ParamKind::Raw] } else { Vec::new() };
        return Some(NamedFields { kinds, hold_tap: false });
    }
    let definition = keymap.definitions().iter().find(|d| d.label().is_some_and(|label| code.strip_prefix('&') == Some(label)))?;
    let count = definition.parameters();
    let type_at = |binding: &Binding, index| {
        behaviors::behavior(&binding.behavior).and_then(|b| params(b, &binding.params).get(index).copied())
            .filter(|kind| *kind != ParamKind::Command).unwrap_or(ParamKind::Raw)
    };
    match definition.kind() {
        DefinitionKind::HoldTap if count <= 2 => {
            let kinds = (0..count).map(|i| definition.bindings().get(i).map_or(ParamKind::Raw, |b| type_at(b, 0))).collect();
            Some(NamedFields { kinds, hold_tap: true })
        }
        DefinitionKind::Macro if count <= 2 => {
            let mut kinds = vec![None; count];
            let mut pending = Vec::new();
            for binding in definition.bindings() {
                if let Some(route) = macro_forwarding(&binding.behavior) {
                    pending.push(route);
                } else if macro_control_label(&binding.behavior).is_none() {
                    for (from, to) in pending.drain(..) {
                        if let Some(kind) = kinds.get_mut(from) {
                            let observed = type_at(binding, to);
                            *kind = Some(match *kind {
                                Some(previous) if previous != observed => ParamKind::Raw,
                                _ => observed,
                            });
                        }
                    }
                }
            }
            Some(NamedFields { kinds: kinds.into_iter().map(|k| k.unwrap_or(ParamKind::Raw)).collect(), hold_tap: false })
        }
        _ => None,
    }
}

fn command_name<'a>(behavior: &'a Behavior, code: &'a str) -> &'a str {
    match (behavior.code.as_str(), code) {
        ("&bt", "BT_SEL") => "Switch device",
        ("&bt", "BT_NXT") => "Next device",
        ("&bt", "BT_PRV") => "Previous device",
        ("&bt", "BT_CLR") => "Forget device",
        ("&mkp", "MB1") => "Left click",
        ("&mkp", "MB2") => "Right click",
        ("&mkp", "MB3") => "Middle click",
        _ => behavior.command(code).map_or(code, |command| command.description.as_str()),
    }
}

pub fn display_value(behavior: &'static Behavior, values: &[String], index: usize, layers: &[String]) -> String {
    let value = values.get(index).map(String::as_str).unwrap_or_default();
    match params(behavior, values).get(index) {
        Some(ParamKind::Layer) => {
            value.parse::<usize>().ok().and_then(|i| layers.get(i)).map(String::as_str).unwrap_or(value)
        }
        Some(ParamKind::Modifier) => {
            MODIFIERS.iter().find(|(code, _)| *code == value).map_or(value, |(_, label)| label)
        }
        Some(ParamKind::Command) => command_name(behavior, value),
        _ => value,
    }
    .into()
}

pub fn parameter_choices(
    behavior: &'static Behavior,
    values: &[String],
    index: usize,
    layers: &[String],
    query: &str,
) -> Vec<Choice> {
    let Some(kind) = params(behavior, values).get(index).copied() else { return Vec::new() };
    let current = values.get(index).map(|value| (value.as_str(), display_value(behavior, values, index, layers)));
    choices_for_kind(kind, Some(behavior), current, layers, query)
}

pub fn choices_for_kind(
    kind: ParamKind,
    behavior: Option<&'static Behavior>,
    current: Option<(&str, String)>,
    layers: &[String],
    query: &str,
) -> Vec<Choice> {
    let raw = query.trim();
    let query = raw.to_ascii_lowercase();
    let choice = |code: &str, label: &str| Choice {
        pick: Pick::Value(code.into()),
        name: label.into(),
        about: if code == label { String::new() } else { code.into() },
    };
    let mut out: Vec<_> = match kind {
        // Key fields use key_choices directly, including bindings written out.
        ParamKind::Key => Vec::new(),
        ParamKind::Modifier => MODIFIERS.iter().map(|(code, name)| choice(code, name)).collect(),
        ParamKind::Layer => layers.iter().enumerate().map(|(i, name)| choice(&i.to_string(), name)).collect(),
        ParamKind::Command => {
            behavior.into_iter().flat_map(|spec| spec.commands.iter().map(|c| choice(&c.code, command_name(spec, &c.code)))).collect()
        }
        ParamKind::Number(allowed) => allowed.iter().map(|n| choice(&n.to_string(), &n.to_string())).collect(),
        ParamKind::Raw => {
            Binding::parse(&format!("&kp {raw}")).ok().filter(|b| b.params.len() == 1)
                .map(|_| choice(raw, raw)).into_iter().collect()
        }
    };
    out.retain(|c| contains(&c.name, &query) || contains(&c.about, &query));
    if let Some((current, shown)) = current.filter(|(v, _)| !v.is_empty() && query.is_empty()) {
        if let Some(i) = out.iter().position(|c| matches!(&c.pick, Pick::Value(value) if value == current)) {
            let selected = out.remove(i);
            out.insert(0, selected);
        } else {
            out.insert(0, choice(current, &shown));
        }
    }
    out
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

    #[test]
    fn tap_fields_use_the_keycode_catalog() {
        let catalog = KeycodeCatalog::bundled();
        for (query, expected) in [("ent", "ENTER"), ("pgdn", "PG_DN"), ("?", "QMARK")] {
            let hits = key_choices(query, &catalog);
            assert!(matches!(&hits[0].pick, Pick::Value(value) if value == expected));
        }
        let raw = key_choices("&mo 2", &catalog);
        assert!(matches!(&raw[0].pick, Pick::Bind(binding) if binding.to_source() == "&mo 2"));
        let chord = key_choices("LC(LS(T))", &catalog);
        assert_eq!(chord[0].name, "LC(LS(T))");
    }

    #[test]
    fn changing_action_keeps_the_tap_or_layer_when_compatible() {
        let current = Binding::parse("&kp F").unwrap();
        let mut draft = change_action(&current, behaviors::behavior("&mt").unwrap());
        assert_eq!(draft.params, ["", "F"]);

        set_parameter(&mut draft, 0, "LSHFT".into());
        set_parameter(&mut draft, 1, "PG_DN".into());
        assert_eq!(draft.to_source(), "&mt LSHFT PG_DN");

        let mut draft = change_action(&draft, behaviors::behavior("&lt").unwrap());
        assert_eq!(draft.params, ["", "PG_DN"]);
        set_parameter(&mut draft, 0, "2".into());
        assert_eq!(change_action(&draft, behaviors::behavior("&mo").unwrap()).to_source(), "&mo 2");
        assert_eq!(change_action(&draft, behaviors::behavior("&kp").unwrap()).to_source(), "&kp PG_DN");
    }

    #[test]
    fn changing_bluetooth_command_updates_the_slot_field() {
        let spec = behaviors::behavior("&bt").unwrap();
        let mut draft = Binding::parse("&bt BT_SEL 2").unwrap();
        set_parameter(&mut draft, 0, "BT_SEL".into());
        assert_eq!(draft.params, ["BT_SEL", "2"]);
        set_parameter(&mut draft, 0, "BT_NXT".into());
        assert_eq!(draft.params, ["BT_NXT"]);
        set_parameter(&mut draft, 0, "BT_SEL".into());
        assert_eq!(draft.params, ["BT_SEL", ""]);
        assert_eq!(field_name(spec, &draft.params, 1), "slot");
    }

    #[test]
    fn action_search_finds_friendly_names_codes_and_local_definitions() {
        let keymap = Keymap::parse(
            r#"
            / {
                behaviors { dance: tap_dance { #binding-cells = <0>; }; };
                keymap { compatible = "zmk,keymap"; base { bindings = <&kp A>; }; };
            };
        "#,
        )
        .unwrap();
        let current = keymap.binding(0, 0).unwrap();
        assert_eq!(action_choices("mt", &keymap, current)[0].name, "Tap and hold");
        assert_eq!(action_choices("mouse click", &keymap, current)[0].name, "Mouse click");
        assert!(matches!(&action_choices("dance", &keymap, current)[0].pick, Pick::Named(code) if code == "&dance"));
        assert!(matches!(&action_choices("binding text", &keymap, current)[0].pick, Pick::Source));
        assert!(matches!(&action_choices("&lt 2 SPACE", &keymap, current)[0].pick, Pick::Bind(_)));
        assert_eq!(
            parameter_choices(behaviors::behavior("&mkp").unwrap(), &[], 0, &[], "right")[0].name,
            "Right click"
        );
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
