//! Edits to settings beside the ordinary key bindings.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefinitionKind {
    Combo,
    ConditionalLayer,
    HoldTap,
    Macro,
}

impl DefinitionKind {
    fn container(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Combo => ("combos", Some("zmk,combos")),
            Self::ConditionalLayer => ("conditional_layers", Some("zmk,conditional-layers")),
            Self::HoldTap => ("behaviors", None),
            Self::Macro => ("macros", None),
        }
    }

    fn labelled(self) -> bool {
        matches!(self, Self::HoldTap | Self::Macro)
    }

    fn fields(self) -> &'static [Field] {
        use Field::*;
        match self {
            Self::Combo => &[Keys, Bindings, Timeout, Layers, SlowRelease],
            Self::ConditionalLayer => &[IfLayers, ThenLayer],
            Self::HoldTap => &[
                Bindings,
                Flavor,
                TappingTerm,
                QuickTap,
                Idle,
                HoldKeys,
                HoldOnRelease,
            ],
            Self::Macro => &[Bindings, Wait, TapTime],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Bindings,
    Keys,
    Timeout,
    Layers,
    SlowRelease,
    IfLayers,
    ThenLayer,
    Flavor,
    TappingTerm,
    QuickTap,
    Idle,
    HoldKeys,
    HoldOnRelease,
    Wait,
    TapTime,
}

impl Field {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bindings => "bindings",
            Self::Keys => "key-positions",
            Self::Timeout => "timeout-ms",
            Self::Layers => "layers",
            Self::SlowRelease => "slow-release",
            Self::IfLayers => "if-layers",
            Self::ThenLayer => "then-layer",
            Self::Flavor => "flavor",
            Self::TappingTerm => "tapping-term-ms",
            Self::QuickTap => "quick-tap-ms",
            Self::Idle => "require-prior-idle-ms",
            Self::HoldKeys => "hold-trigger-key-positions",
            Self::HoldOnRelease => "hold-trigger-on-release",
            Self::Wait => "wait-ms",
            Self::TapTime => "tap-ms",
        }
    }
}

/// A setting as ALI can represent it. Cells retain names like RAISE or KC_ESC.
/// Unsupported values are carried through when another setting changes.
#[derive(Clone, Debug)]
pub enum Value {
    Cells(Vec<String>),
    Bindings(Vec<Binding>),
    Text(String),
    Flag,
    Unsupported,
}

impl Value {
    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Cells(a), Self::Cells(b)) => a == b,
            (Self::Bindings(a), Self::Bindings(b)) => same_values(a, b),
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Flag, Self::Flag) | (Self::Unsupported, Self::Unsupported) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Definition {
    kind: DefinitionKind,
    id: Option<usize>,
    name: String,
    label: Option<String>,
    parameters: usize,
    fields: BTreeMap<Field, Value>,
}

impl Definition {
    pub fn kind(&self) -> DefinitionKind {
        self.kind
    }

    /// The position of this declaration in the current revision of the source.
    pub fn id(&self) -> Option<usize> {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    pub fn parameters(&self) -> usize {
        self.parameters
    }

    pub fn value(&self, field: Field) -> Option<&Value> {
        self.fields.get(&field)
    }

    pub fn fields(&self) -> impl Iterator<Item = (Field, &Value)> {
        self.fields.iter().map(|(&field, value)| (field, value))
    }

    pub fn cells(&self, field: Field) -> &[String] {
        match self.value(field) {
            Some(Value::Cells(cells)) => cells,
            _ => &[],
        }
    }

    pub fn bindings(&self) -> &[Binding] {
        match self.value(Field::Bindings) {
            Some(Value::Bindings(bindings)) => bindings,
            _ => &[],
        }
    }

    pub fn set(&mut self, field: Field, value: Option<Value>) {
        if let Some(value) = value {
            self.fields.insert(field, value);
        } else {
            self.fields.remove(&field);
        }
    }

    pub fn set_name(&mut self, name: String) {
        self.name = name;
    }
}

#[derive(Clone, Debug)]
pub(super) struct Configuration {
    definitions: Vec<Definition>,
    // None means there is a property but its entries cannot be read safely.
    encoders: Vec<Option<Vec<Binding>>>,
    encoder_names: Vec<String>,
    rotations: Vec<Rotation>,
    constants: BTreeMap<String, usize>,
    selectable_layers: Vec<bool>,
}

#[derive(Clone, Debug)]
struct Rotation {
    label: String,
    variable: bool,
    actions: Vec<Binding>,
    tap_time: Option<String>,
}

impl Configuration {
    pub(super) fn read(root: Node, keymap: Node, layers: &[Node], source: &str, defs: &SourceDefs) -> Self {
        let bindings = |p, name| collect_bindings(p, source, Origin::Layer(name), defs).ok();
        let encoders = layers
            .iter()
            .map(|&node| {
                find_property(node, source, "sensor-bindings")
                    .map_or_else(|| Some(Vec::new()), |p| bindings(p, "knob bindings"))
            })
            .collect();

        let mut definitions = Vec::new();
        let mut rotations = Vec::new();
        let mut encoder_names = Vec::new();
        let mut constants = BTreeMap::new();
        let mut group_children = BTreeMap::new();
        // A reserved child counts towards layer IDs in ZMK Studio builds
        // and can be skipped in other builds. Only offer IDs common to both.
        let selectable_prefix = layers
            .iter()
            .zip(children(keymap).filter(|n| n.kind() == "node"))
            .take_while(|(layer, child)| {
                **layer == *child
                    && find_property(*child, source, "status")
                        .is_none_or(|p| matches!(string_value(p, source).as_deref(), Some("okay" | "ok")))
            })
            .count();
        let selectable_layers = (0..layers.len()).map(|index| index < selectable_prefix).collect();
        find_preorder(root, |node| {
            if node.kind() == "preproc_def"
                && let Some((name, value)) = node
                    .child_by_field_name("name")
                    .zip(node.child_by_field_name("value"))
                    .and_then(|(name, value)| {
                        let number = text(value, source).split('/').next()?.trim();
                        Some((text(name, source), parse_int(number)?))
                    })
            {
                constants.insert(name.to_string(), value);
            }
            if node.kind().starts_with("preproc_if") {
                return Visit::Skip;
            }
            if node.kind() != "node" {
                return Visit::Descend;
            }
            let compatible = compatible(node, source);
            let name = node
                .child_by_field_name("name")
                .map(|n| text(n, source))
                .unwrap_or_default();
            if name.starts_with('&') {
                return Visit::Descend;
            }
            let label = node.child_by_field_name("label").map(|n| text(n, source));
            let kind = match compatible.as_deref() {
                Some("zmk,combos" | "zmk,conditional-layers") => {
                    let kind = if compatible.as_deref() == Some("zmk,combos") {
                        DefinitionKind::Combo
                    } else {
                        DefinitionKind::ConditionalLayer
                    };
                    group_children.extend(
                        children(node)
                            .filter(|n| n.kind() == "node")
                            .map(|n| (n.start_byte(), kind)),
                    );
                    None
                }
                Some("zmk,behavior-hold-tap") => Some(DefinitionKind::HoldTap),
                Some(
                    "zmk,behavior-macro" | "zmk,behavior-macro-one-param" | "zmk,behavior-macro-two-param",
                ) => Some(DefinitionKind::Macro),
                Some("zmk,behavior-sensor-rotate" | "zmk,behavior-sensor-rotate-var") => {
                    if let Some((label, actions)) =
                        label.zip(find_property(node, source, "bindings").and_then(|p| bindings(p, name)))
                    {
                        rotations.push(Rotation {
                            label: label.to_string(),
                            variable: compatible.as_deref() == Some("zmk,behavior-sensor-rotate-var"),
                            actions,
                            tap_time: find_property(node, source, "tap-ms").map(|p| {
                                let mut cursor = p.walk();
                                p.children_by_field_name("value", &mut cursor)
                                    .map(|v| text(v, source))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            }),
                        });
                    }
                    None
                }
                Some("zmk,keymap-sensors") => {
                    if let Some(sensors) =
                        find_property(node, source, "sensors").and_then(|p| bindings(p, name))
                    {
                        encoder_names = sensors
                            .into_iter()
                            .map(|s| s.behavior.trim_start_matches('&').to_string())
                            .collect();
                    }
                    None
                }
                _ => group_children.remove(&node.start_byte()),
            };
            if let Some(kind) = kind {
                let fields = kind
                    .fields()
                    .iter()
                    .filter_map(|&field| {
                        let p = find_property(node, source, field.name())?;
                        Some((
                            field,
                            read_field(p, field, source, defs, name).unwrap_or(Value::Unsupported),
                        ))
                    })
                    .collect();
                let parameters = find_property(node, source, "#binding-cells")
                    .and_then(|p| cell_items(p))
                    .filter(|cells| cells.len() == 1)
                    .and_then(|cells| parse_int(text(cells[0], source)))
                    .unwrap_or(0);
                definitions.push(Definition {
                    kind,
                    id: Some(node.start_byte()),
                    name: label.filter(|_| kind.labelled()).unwrap_or(name).into(),
                    label: label.map(str::to_string),
                    parameters,
                    fields,
                });
            }
            Visit::Descend
        });
        Self {
            definitions,
            encoders,
            encoder_names,
            rotations,
            constants,
            selectable_layers,
        }
    }
}

fn compatible(node: Node, source: &str) -> Option<String> {
    find_property(node, source, "compatible").and_then(|p| string_value(p, source))
}

fn read_field(p: Node, field: Field, source: &str, defs: &SourceDefs, name: &str) -> Option<Value> {
    if p.has_error() || p.child_by_field_name("bits").is_some() {
        return None;
    }
    match field {
        Field::Bindings => collect_bindings(p, source, Origin::Layer(name), defs)
            .ok()
            .map(Value::Bindings),
        Field::Flavor => string_value(p, source).map(Value::Text),
        Field::SlowRelease | Field::HoldOnRelease => {
            p.child_by_field_name("value").is_none().then_some(Value::Flag)
        }
        _ => Some(Value::Cells(
            cell_items(p)?
                .into_iter()
                .map(|n| text(n, source).to_string())
                .collect(),
        )),
    }
}

/// Numeric cells or named constants. Comments do not belong to an item.
fn cell_items(property: Node<'_>) -> Option<Vec<Node<'_>>> {
    let mut cursor = property.walk();
    let mut values = property.children_by_field_name("value", &mut cursor);
    let list = values.next()?;
    if list.kind() != "integer_cells" || list.has_error() || values.next().is_some() {
        return None;
    }
    let mut cursor = list.walk();
    list.named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .map(|n| matches!(n.kind(), "integer_literal" | "identifier").then_some(n))
        .collect()
}

fn identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn same_values(a: &[Binding], b: &[Binding]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same_value(b))
}

impl Keymap {
    pub fn definitions(&self) -> &[Definition] {
        &self.configuration.definitions
    }

    pub fn cell_number(&self, cell: &str) -> Option<usize> {
        parse_int(cell).or_else(|| self.configuration.constants.get(cell).copied())
    }

    pub fn layer_number_is_selectable(&self, layer: usize) -> bool {
        self.configuration
            .selectable_layers
            .get(layer)
            .copied()
            .unwrap_or(false)
    }

    pub fn new_definition(&self, kind: DefinitionKind) -> Definition {
        let prefix = match kind {
            DefinitionKind::Combo => "combo",
            DefinitionKind::ConditionalLayer => "layer_rule",
            DefinitionKind::HoldTap => "hold_tap",
            DefinitionKind::Macro => "my_macro",
        };
        let name = (1..)
            .map(|n| format!("{prefix}_{n}"))
            .find(|name| !self.definitions().iter().any(|d| d.name == *name))
            .expect("there are finitely many definitions");
        let mut definition = Definition {
            kind,
            id: None,
            name,
            label: None,
            parameters: 0,
            fields: BTreeMap::new(),
        };
        match kind {
            DefinitionKind::HoldTap => {
                let key_press = Binding {
                    behavior: "&kp".into(),
                    params: Vec::new(),
                    span: 0..0,
                };
                definition.set(
                    Field::Bindings,
                    Some(Value::Bindings(vec![key_press.clone(), key_press])),
                );
                definition.set(Field::Flavor, Some(Value::Text("balanced".into())));
                definition.set(Field::TappingTerm, Some(Value::Cells(vec!["200".into()])));
            }
            DefinitionKind::Combo => definition.set(Field::Timeout, Some(Value::Cells(vec!["50".into()]))),
            _ => {}
        }
        definition
    }

    /// Apply one form as a single transaction. Earlier byte positions always
    /// refer to the unmodified source, even when several properties change.
    pub fn set_definition(&mut self, draft: &Definition) -> Result<(), KeymapError> {
        let source = self.source();
        let tree = parse_tree(source)?;
        let root = tree.root_node();
        let mut patch = Patch::default();
        let mut draft = draft.clone();
        let old = match draft.id {
            None => None,
            Some(id) => Some(
                self.definitions()
                    .iter()
                    .find(|d| d.id == Some(id) && d.kind == draft.kind && d.name == draft.name)
                    .ok_or_else(|| KeymapError::new("This setting has changed. Close and reopen it."))?,
            ),
        };
        let node = draft.id.map(|id| node_at(root, id)).transpose()?;
        let bindings_changed = old.is_none_or(|old| !same_values(old.bindings(), draft.bindings()));
        if draft.kind == DefinitionKind::Macro && bindings_changed {
            let parameters = macro_parameters(draft.bindings())?;
            if let Some(old) = old
                && parameters != old.parameters
                && node.is_some_and(|node| referenced(root, source, node))
            {
                return Err(KeymapError::new(
                    "This macro is in use. Remove its assignments before changing how many arguments it takes.",
                ));
            }
            draft.parameters = parameters;
        }
        self.validate_definition(&draft, old)?;
        let details = definition_properties(&draft);
        if let (Some(old), Some(node)) = (old, node) {
            let previous = definition_properties(old);
            let mut add = Vec::new();
            for (name, _) in details.iter().chain(
                previous
                    .iter()
                    .filter(|(name, _)| !details.iter().any(|(new_name, _)| new_name == name)),
            ) {
                let before = previous
                    .iter()
                    .find(|(old_name, _)| old_name == name)
                    .map(|(_, v)| v);
                let after = details
                    .iter()
                    .find(|(new_name, _)| new_name == name)
                    .map(|(_, v)| v);
                if before.zip(after).is_some_and(|(a, b)| a.matches(b)) {
                    continue;
                }
                patch.field(source, node, name, before, after, &mut add)?;
            }
            patch.insert(source, node, &add)?;
        } else {
            if !identifier(&draft.name) {
                return Err(KeymapError::new(
                    "Use letters, numbers, or underscores, starting with a letter or underscore.",
                ));
            }
            if draft.kind.labelled() {
                check_new_label(root, source, &draft.name)?;
            }
            let section = draft.kind.container();
            let header = if draft.kind.labelled() {
                format!("{}: {}", draft.name, draft.name)
            } else {
                draft.name.clone()
            };
            let lines = details
                .iter()
                .map(|(name, value)| property_line(name, value))
                .collect::<Result<Vec<_>, _>>()?;
            insert_definition(&mut patch, root, source, section, &draft.name, &header, &lines)?;
        }
        if patch.edits.is_empty() {
            return Ok(());
        }
        let edited = Self::parse(&patch.apply(source)?)?;
        let actual = edited.definitions().iter().find(|d| {
            d.kind == draft.kind && d.name == draft.name && (draft.id.is_none() || d.id == draft.id)
        });
        if !actual.is_some_and(|d| definition_fields_match(&draft, d)) {
            return Err(KeymapError::new(
                "This setting could not be updated in the source.",
            ));
        }
        *self = edited;
        Ok(())
    }

    pub fn remove_definition(&mut self, id: usize) -> Result<(), KeymapError> {
        let source = self.source();
        let tree = parse_tree(source)?;
        let root = tree.root_node();
        if !self.definitions().iter().any(|d| d.id == Some(id)) {
            return Err(KeymapError::new("This setting has changed. Close and reopen it."));
        }
        let node = node_at(root, id)?;
        if referenced(root, source, node) {
            return Err(KeymapError::new(
                "This setting is in use. Remove its assignments first.",
            ));
        }
        let mut patch = Patch::default();
        // Keep comments outside the removed block, including a trailing comment.
        patch.remove(source, node.byte_range());
        *self = Self::parse(&patch.apply(source)?)?;
        Ok(())
    }

    fn validate_definition(&self, draft: &Definition, old: Option<&Definition>) -> Result<(), KeymapError> {
        let changed = |field| match (old.and_then(|d| d.value(field)), draft.value(field)) {
            (Some(a), Some(b)) => !a.matches(b),
            (None, None) => false,
            _ => true,
        };
        let invalid = |message| Err(KeymapError::new(message));
        let check_positions = |field, limit| {
            if changed(field) {
                let mut selected = BTreeSet::new();
                for value in draft.cells(field) {
                    let Some(n) = self.cell_number(value).filter(|&n| n < limit) else {
                        return invalid("Choose positions or layers that exist on this keymap.");
                    };
                    if matches!(field, Field::Layers | Field::IfLayers | Field::ThenLayer)
                        && !self.layer_number_is_selectable(n)
                    {
                        return invalid(
                            "This layer's number can change between firmware builds. Edit this setting in the keymap file.",
                        );
                    }
                    if !selected.insert(n) {
                        return invalid("Choose each key or layer only once.");
                    }
                }
            }
            Ok(())
        };
        for field in [
            Field::Timeout,
            Field::TappingTerm,
            Field::QuickTap,
            Field::Idle,
            Field::Wait,
            Field::TapTime,
        ] {
            if changed(field) && draft.value(field).is_some() {
                let [value] = draft.cells(field) else {
                    return invalid("Enter a time in milliseconds.");
                };
                if !identifier(value) && parse_int(value).is_none_or(|n| n > u32::MAX as usize) {
                    return invalid("Enter a whole number of milliseconds.");
                }
            }
        }
        let key_count = self.layers().first().map_or(0, |l| l.bindings.len());
        let layer_count = self.layers().len();
        match draft.kind {
            DefinitionKind::Combo => {
                if (old.is_none() || changed(Field::Keys)) && draft.cells(Field::Keys).len() < 2 {
                    return invalid("Choose at least two keys for the combo.");
                }
                if (old.is_none() || changed(Field::Bindings)) && draft.bindings().len() != 1 {
                    return invalid("Choose what the combo does.");
                }
                check_positions(Field::Keys, key_count)?;
                check_positions(Field::Layers, layer_count)?;
            }
            DefinitionKind::ConditionalLayer => {
                let rule_changed = old.is_none() || changed(Field::IfLayers) || changed(Field::ThenLayer);
                if rule_changed && draft.cells(Field::IfLayers).is_empty() {
                    return invalid("Choose the layers that must be active.");
                }
                if rule_changed && draft.cells(Field::ThenLayer).len() != 1 {
                    return invalid("Choose the layer to turn on.");
                }
                let [target] = draft.cells(Field::ThenLayer) else {
                    return Ok(());
                };
                if changed(Field::IfLayers) || changed(Field::ThenLayer) {
                    let target = self.cell_number(target);
                    if target == Some(0)
                        || draft
                            .cells(Field::IfLayers)
                            .iter()
                            .any(|c| self.cell_number(c) == target)
                    {
                        return invalid(
                            "Choose a target other than the base layer and the layers that turn it on.",
                        );
                    }
                }
                check_positions(Field::IfLayers, layer_count)?;
                check_positions(Field::ThenLayer, layer_count)?;
            }
            DefinitionKind::HoldTap => {
                if changed(Field::Bindings)
                    && (draft.bindings().len() != 2
                        || draft.bindings().iter().any(|b| {
                            !b.params.is_empty()
                                || (!b.behavior.strip_prefix('&').is_some_and(identifier)
                                    && !b.behavior.starts_with("&{/"))
                        }))
                {
                    return invalid("Choose one behavior for holding and one for tapping.");
                }
                if let Some(value) = draft.value(Field::Flavor).filter(|_| changed(Field::Flavor))
                    && !matches!(value, Value::Text(s) if ["balanced", "hold-preferred", "tap-preferred", "tap-unless-interrupted"].contains(&s.as_str()))
                {
                    return invalid("Choose how to decide between a tap and a hold.");
                }
                check_positions(Field::HoldKeys, key_count)?;
            }
            DefinitionKind::Macro => {
                if (old.is_none() || changed(Field::Bindings)) && draft.bindings().is_empty() {
                    return invalid("Add at least one step to the macro.");
                }
                if changed(Field::Bindings) && draft.bindings().len() > 256 {
                    return invalid("A macro can have at most 256 steps.");
                }
                if changed(Field::Bindings)
                    && draft
                        .bindings()
                        .iter()
                        .any(|binding| binding.behavior.strip_prefix('&') == Some(draft.name()))
                {
                    return invalid("A macro cannot call itself.");
                }
            }
        }
        if draft.kind != DefinitionKind::HoldTap && changed(Field::Bindings) {
            for binding in draft.bindings() {
                if !old.is_some_and(|d| d.bindings().iter().any(|b| b.same_value(binding))) {
                    self.validate_action(binding)?;
                }
            }
        }
        Ok(())
    }

    fn validate_action(&self, binding: &Binding) -> Result<(), KeymapError> {
        let parsed = Binding::parse(&binding.to_source())?;
        if !parsed.same_value(binding) {
            return Err(KeymapError::new("This action could not be written."));
        }
        self.validate_local_arity(binding)
    }

    pub(super) fn validate_local_arity(&self, binding: &Binding) -> Result<(), KeymapError> {
        if let Some(d) = self.definitions().iter().find(|d| {
            d.label()
                .is_some_and(|label| binding.behavior.strip_prefix('&') == Some(label))
        }) && binding.params.len() != d.parameters()
        {
            return Err(KeymapError::new(format!(
                "{} takes {} arguments.",
                binding.behavior,
                d.parameters()
            )));
        }
        Ok(())
    }
}

fn definition_fields_match(a: &Definition, b: &Definition) -> bool {
    a.fields.len() == b.fields.len()
        && a.fields
            .iter()
            .all(|(field, a)| b.fields.get(field).is_some_and(|b| a.matches(b)))
}

fn definition_properties(definition: &Definition) -> Vec<(&'static str, Value)> {
    let mut properties = Vec::new();
    if definition.kind.labelled() && (definition.id.is_none() || definition.kind == DefinitionKind::Macro) {
        let compatible = match definition.kind {
            DefinitionKind::HoldTap => "zmk,behavior-hold-tap",
            _ => match definition.parameters {
                1 => "zmk,behavior-macro-one-param",
                2 => "zmk,behavior-macro-two-param",
                _ => "zmk,behavior-macro",
            },
        };
        let cells = if definition.kind == DefinitionKind::HoldTap {
            2
        } else {
            definition.parameters
        };
        properties.push(("compatible", Value::Text(compatible.into())));
        properties.push(("#binding-cells", Value::Cells(vec![cells.to_string()])));
    }
    properties.extend(
        definition
            .kind
            .fields()
            .iter()
            .filter_map(|&field| definition.value(field).map(|value| (field.name(), value.clone()))),
    );
    properties
}

/// Argument forwarding controls apply to the next action, even across a
/// timing or activation control. The referenced parameter must exist there.
fn macro_parameters(bindings: &[Binding]) -> Result<usize, KeymapError> {
    let mut parameters = 0;
    let mut pending = BTreeSet::new();
    let mut has_action = false;
    for binding in bindings {
        let code = binding.behavior.as_str();
        if let Some((from, to)) = macro_forwarding(code) {
            if !binding.params.is_empty() {
                return Err(KeymapError::new(
                    "A macro's argument forwarding step takes no values.",
                ));
            }
            if !pending.insert(to) {
                return Err(KeymapError::new(
                    "Forward only one argument to each slot in the next action.",
                ));
            }
            parameters = parameters.max(from + 1);
        } else if matches!(code, "&macro_wait_time" | "&macro_tap_time") {
            if !matches!(binding.params.as_slice(), [value] if identifier(value) || parse_int(value).is_some_and(|n| n <= u32::MAX as usize))
            {
                return Err(KeymapError::new(
                    "Enter a whole number of milliseconds for the macro timing step.",
                ));
            }
        } else if matches!(
            code,
            "&macro_tap" | "&macro_press" | "&macro_release" | "&macro_pause_for_release"
        ) {
            if !binding.params.is_empty() {
                return Err(KeymapError::new("This macro control takes no values."));
            }
        } else {
            if pending.last().is_some_and(|to| *to >= binding.params.len()) {
                return Err(KeymapError::new(
                    "The next action needs a value in the slot that receives the macro argument.",
                ));
            }
            has_action = true;
            pending.clear();
        }
    }
    if !pending.is_empty() || !has_action {
        return Err(KeymapError::new("Add an action after the macro controls."));
    }
    Ok(parameters)
}

/// Zero-based source and destination arguments of a ZMK macro control.
pub fn macro_forwarding(code: &str) -> Option<(usize, usize)> {
    match code {
        "&macro_param_1to1" => Some((0, 0)),
        "&macro_param_1to2" => Some((0, 1)),
        "&macro_param_2to1" => Some((1, 0)),
        "&macro_param_2to2" => Some((1, 1)),
        _ => None,
    }
}

fn node_at(root: Node, start: usize) -> Result<Node, KeymapError> {
    find_preorder(root, |n| {
        if n.start_byte() == start && n.kind() == "node" {
            Visit::Found
        } else if n.start_byte() > start || n.end_byte() <= start {
            Visit::Skip
        } else {
            Visit::Descend
        }
    })
    .filter(|n| !n.has_error())
    .ok_or_else(|| KeymapError::new("Open the keymap in a text editor to change this definition."))
}

fn referenced(root: Node, source: &str, definition: Node) -> bool {
    let mut cursor = definition.walk();
    let mut references: Vec<_> = definition
        .children_by_field_name("label", &mut cursor)
        .map(|n| format!("&{}", text(n, source)))
        .collect();
    let mut path = Vec::new();
    let mut parent = Some(definition);
    while let Some(node) = parent {
        let Some(name) = node.child_by_field_name("name").map(|n| text(n, source)) else {
            break;
        };
        if name == "/" {
            path.reverse();
            references.push(format!("&{{/{}}}", path.join("/")));
            break;
        }
        if name.starts_with('&') {
            break;
        }
        let address = node.child_by_field_name("address").map(|n| text(n, source));
        path.push(address.map_or_else(|| name.to_string(), |address| format!("{name}@{address}")));
        parent = node.parent();
    }
    find_preorder(root, |node| {
        let used = match node.kind() {
            "reference" => references.iter().any(|r| r == text(node, source)),
            "preproc_arg" => text(node, source)
                .split(|c: char| {
                    !c.is_ascii_alphanumeric() && !matches!(c, '&' | '_' | '/' | '{' | '}' | '@' | '-')
                })
                .any(|s| references.iter().any(|r| r == s)),
            _ => false,
        };
        if used { Visit::Found } else { Visit::Descend }
    })
    .is_some()
}

fn check_new_label(root: Node, source: &str, label: &str) -> Result<(), KeymapError> {
    let taken = find_preorder(root, |n| {
        if matches!(n.kind(), "node" | "property") {
            let mut cursor = n.walk();
            if n.children_by_field_name("label", &mut cursor)
                .any(|l| text(l, source) == label)
            {
                return Visit::Found;
            }
        }
        Visit::Descend
    })
    .is_some();
    if taken
        || super::super::behaviors::behavior(&format!("&{label}")).is_some()
        || matches!(label, "inc_dec_kp" | "inc_dec_cp")
        || label.starts_with("macro_param_")
    {
        return Err(KeymapError::new(format!("The name {label} is already in use.")));
    }
    Ok(())
}

fn property_line(name: &str, value: &Value) -> Result<String, KeymapError> {
    match value {
        Value::Flag => Ok(format!("{name};")),
        Value::Unsupported => Err(KeymapError::new(
            "Open the keymap in a text editor to change this setting.",
        )),
        _ => Ok(format!("{name} = {};", source_value(value))),
    }
}

fn source_value(value: &Value) -> String {
    match value {
        Value::Cells(cells) => format!("<{}>", cells.join(" ")),
        Value::Bindings(bindings) => format!(
            "<{}>",
            bindings
                .iter()
                .map(Binding::to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        Value::Text(text) => format!("\"{text}\""),
        _ => unreachable!("only properties with a value"),
    }
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    let mut has_child = cursor.goto_first_child();
    std::iter::from_fn(move || {
        while has_child {
            let child = cursor.node();
            has_child = cursor.goto_next_sibling();
            if child.is_named() {
                return Some(child);
            }
        }
        None
    })
}

fn named_node<'tree>(parent: Node<'tree>, source: &str, name: &str) -> Option<Node<'tree>> {
    children(parent).find(|n| {
        n.kind() == "node"
            && n.child_by_field_name("name")
                .is_some_and(|v| text(v, source) == name)
    })
}

fn insert_definition(
    patch: &mut Patch,
    root: Node,
    source: &str,
    (container, compat): (&str, Option<&str>),
    name: &str,
    header: &str,
    properties: &[String],
) -> Result<(), KeymapError> {
    let roots = || {
        children(root).filter(|n| {
            n.kind() == "node"
                && n.child_by_field_name("name")
                    .is_some_and(|v| text(v, source) == "/")
        })
    };
    let parent = roots().find_map(|r| {
        children(r).find(|n| {
            n.kind() == "node"
                && match compat {
                    Some(compat) => compatible(*n, source).as_deref() == Some(compat),
                    None => n
                        .child_by_field_name("name")
                        .is_some_and(|v| text(v, source) == container),
                }
        })
    });
    let outer = parent.or_else(|| roots().find(|r| !r.has_error()));
    let step = outer.map_or("    ", |n| indent_step(source, n));
    let mut block = vec![format!("{header} {{")];
    block.extend(properties.iter().map(|property| format!("{step}{property}")));
    block.push("};".into());
    if let Some(parent) = parent {
        let group = parent
            .child_by_field_name("name")
            .map_or(container, |n| text(n, source));
        if roots()
            .filter_map(|root| named_node(root, source, group))
            .any(|group| named_node(group, source, name).is_some())
        {
            return Err(KeymapError::new(format!("The name {name} is already in use.")));
        }
        return patch.insert(source, parent, &block);
    }
    let mut container_block = vec![format!("{container} {{")];
    if let Some(compat) = compat {
        container_block.push(format!("{step}compatible = \"{compat}\";"));
    }
    container_block.extend(block.iter().map(|line| format!("{step}{line}")));
    container_block.push("};".into());
    if let Some(top) = outer {
        if named_node(top, source, container).is_some() {
            return Err(KeymapError::new(format!(
                "A {container} section is already present in the file. Open it in a text editor to make this change."
            )));
        }
        patch.insert(source, top, &container_block)?;
    } else {
        let newline = newline(source);
        let body = container_block
            .iter()
            .map(|line| format!("{step}{line}{newline}"))
            .collect::<String>();
        patch.replace(
            source.len()..source.len(),
            format!("{newline}/ {{{newline}{body}}};{newline}"),
        );
    }
    Ok(())
}

fn newline(source: &str) -> &str {
    if source.contains("\r\n") { "\r\n" } else { "\n" }
}

fn indent_step<'a>(source: &'a str, node: Node) -> &'a str {
    let base = line_indent(source, node.start_byte());
    let child_indent = |child: Node| {
        line_indent(source, child.start_byte())
            .strip_prefix(base)
            .filter(|rest| !rest.is_empty())
    };
    children(node)
        .find_map(child_indent)
        .unwrap_or_else(|| if base.contains('\t') { "\t" } else { "    " })
}

#[derive(Default)]
struct Patch {
    edits: Vec<(Range<usize>, String)>,
}

impl Patch {
    fn replace(&mut self, span: Range<usize>, replacement: String) {
        self.edits.push((span, replacement));
    }

    fn apply(mut self, source: &str) -> Result<String, KeymapError> {
        // Earlier insertions at the same place stay earlier in the file.
        self.edits.sort_by_key(|(span, _)| (span.start, span.end));
        let mut edited = source.to_string();
        let mut limit = source.len();
        for (span, value) in self.edits.into_iter().rev() {
            if span.end > limit {
                return Err(KeymapError::new("These edits overlap in the source."));
            }
            limit = span.start;
            edited.replace_range(span, &value);
        }
        Ok(edited)
    }

    fn insert(&mut self, source: &str, node: Node, lines: &[String]) -> Result<(), KeymapError> {
        if lines.is_empty() {
            return Ok(());
        }
        if node.has_error() {
            return Err(KeymapError::new(
                "Open the keymap in a text editor to add a setting in this section.",
            ));
        }
        let brace = (0..node.child_count())
            .filter_map(|i| node.child(i))
            .find(|n| n.kind() == "}")
            .ok_or_else(|| KeymapError::new("The settings section is missing its closing brace."))?;
        let newline = newline(source);
        let base = line_indent(source, node.start_byte());
        let step = indent_step(source, node);
        let at = brace.start_byte();
        let start = at - line_indent(source, at).len();
        let own_line = start == 0 || source.as_bytes()[start - 1] == b'\n';
        let mut block = String::new();
        if !own_line {
            block.push_str(newline);
        }
        for line in lines {
            block.push_str(base);
            block.push_str(step);
            block.push_str(line);
            block.push_str(newline);
        }
        if !own_line {
            block.push_str(base);
        }
        let at = if own_line { start } else { at };
        self.replace(at..at, block);
        Ok(())
    }

    fn remove(&mut self, source: &str, span: Range<usize>) {
        let start = source[..span.start].rfind('\n').map_or(0, |n| n + 1);
        let end = source[span.end..]
            .find('\n')
            .map_or(source.len(), |n| span.end + n + 1);
        let alone = source[start..span.start].trim().is_empty() && source[span.end..end].trim().is_empty();
        self.replace(if alone { start..end } else { span }, String::new());
    }

    fn field(
        &mut self,
        source: &str,
        node: Node,
        name: &str,
        before: Option<&Value>,
        after: Option<&Value>,
        add: &mut Vec<String>,
    ) -> Result<(), KeymapError> {
        let manual = || {
            KeymapError::new(format!(
                "Open the keymap in a text editor to change {name}; it uses syntax or formatting ALI cannot edit."
            ))
        };
        if matches!(before, Some(Value::Unsupported)) {
            return Err(manual());
        }
        let Some(property) = find_property(node, source, name) else {
            if let Some(after) = after {
                add.push(property_line(name, after)?);
            }
            return Ok(());
        };
        match (before, after) {
            (Some(Value::Cells(old)), Some(Value::Cells(new))) => {
                let cells = cell_items(property).ok_or_else(manual)?;
                let spans: Vec<_> = cells.iter().map(Node::byte_range).collect();
                self.items(source, property, &spans, old, new, |a, b| a == b, Clone::clone)?;
            }
            (Some(Value::Bindings(old)), Some(Value::Bindings(new))) => {
                let spans: Vec<_> = old.iter().map(|b| b.span.clone()).collect();
                self.items(
                    source,
                    property,
                    &spans,
                    old,
                    new,
                    Binding::same_value,
                    Binding::to_source,
                )?;
            }
            (_, Some(Value::Text(_))) => {
                let value = property
                    .child_by_field_name("value")
                    .filter(|n| n.kind() == "string_literal")
                    .ok_or_else(manual)?;
                self.replace(value.byte_range(), source_value(after.expect("matched a value")));
            }
            (_, None) if !has_comment(text(property, source)) => self.remove(source, property.byte_range()),
            _ => return Err(manual()),
        }
        Ok(())
    }

    /// Keep the common prefix and suffix, patching individual items between
    /// them. Comments and the whitespace of other items stay where they were.
    #[allow(clippy::too_many_arguments)]
    fn items<T>(
        &mut self,
        source: &str,
        property: Node,
        spans: &[Range<usize>],
        old: &[T],
        new: &[T],
        same: impl Fn(&T, &T) -> bool,
        render: impl Fn(&T) -> String,
    ) -> Result<(), KeymapError> {
        let first = old.iter().zip(new).take_while(|(a, b)| same(a, b)).count();
        let tail = old[first..]
            .iter()
            .rev()
            .zip(new[first..].iter().rev())
            .take_while(|(a, b)| same(a, b))
            .count();
        let old_end = old.len() - tail;
        let new_end = new.len() - tail;
        let pairs = (old_end - first).min(new_end - first);
        for i in first..first + pairs {
            let span = spans[i].clone();
            if same(&old[i], &new[i]) {
                continue;
            }
            let old_text = &source[span.clone()];
            if has_comment(old_text) || old_text.contains(['\n', '\r']) {
                return Err(KeymapError::new(
                    "Open the keymap in a text editor to change a step that spans lines or contains a comment.",
                ));
            }
            let same_line = spans.get(i + 1).is_some_and(|next| {
                source[span.end..next.start]
                    .bytes()
                    .all(|c| matches!(c, b' ' | b'\t'))
            });
            let (span, replacement) = aligned_splice(source, span, &render(&new[i]), same_line);
            // Keep the length of the existing gap on deletions below, so
            // the alignment splice never overlaps another edit.
            self.replace(span, replacement);
        }
        for span in &spans[first + pairs..old_end] {
            if has_comment(&source[span.clone()]) {
                return Err(KeymapError::new(
                    "Open the keymap in a text editor to remove a step that contains a comment.",
                ));
            }
            self.remove(source, span.clone());
        }
        if first + pairs < new_end {
            let added = new[first + pairs..new_end]
                .iter()
                .map(render)
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(next) = spans.get(old_end) {
                self.replace(next.start..next.start, format!("{added} "));
            } else if let Some(last) = spans.last() {
                self.replace(last.end..last.end, format!(" {added}"));
            } else {
                let value = property
                    .child_by_field_name("value")
                    .filter(|v| v.kind() == "integer_cells")
                    .ok_or_else(|| KeymapError::new("Expected a list in the source."))?;
                let at = value.start_byte() + 1;
                self.replace(at..at, added);
            }
        }
        Ok(())
    }
}

fn has_comment(text: &str) -> bool {
    text.contains("/*") || text.contains("//")
}

impl Keymap {
    /// Knobs known from a local sensor declaration or assigned on any layer.
    pub fn encoder_count(&self) -> usize {
        self.configuration
            .encoders
            .iter()
            .flatten()
            .map(Vec::len)
            .chain([self.configuration.encoder_names.len()])
            .max()
            .unwrap_or(0)
    }

    pub fn encoder_name(&self, index: usize) -> Option<&str> {
        self.configuration.encoder_names.get(index).map(String::as_str)
    }

    /// The assignments written on this layer, excluding inherited actions.
    pub fn encoder_bindings(&self, layer: usize) -> Option<&[Binding]> {
        self.configuration.encoders.get(layer)?.as_deref()
    }

    pub fn encoder_actions(&self, layer: usize, index: usize) -> Option<[Binding; 2]> {
        let binding = self.encoder_bindings(layer)?.get(index)?;
        let label = binding.behavior.strip_prefix('&')?;
        if matches!(label, "inc_dec_kp" | "inc_dec_cp") {
            let [cw, ccw] = binding.params.as_slice() else {
                return None;
            };
            let press = |code: &str| Binding {
                behavior: "&kp".into(),
                params: vec![code.into()],
                span: 0..0,
            };
            return Some([press(cw), press(ccw)]);
        }
        let rotation = self.configuration.rotations.iter().find(|r| r.label == label)?;
        let mut actions: [Binding; 2] = rotation.actions.clone().try_into().ok()?;
        if rotation.variable {
            let [cw, ccw] = binding.params.as_slice() else {
                return None;
            };
            actions[0].params.push(cw.clone());
            actions[1].params.push(ccw.clone());
        }
        Some(actions)
    }

    /// Set the clockwise and counterclockwise actions of one knob on a
    /// layer, or remove the final assignment so the knob inherits again.
    pub fn set_encoder(
        &mut self,
        layer: usize,
        index: usize,
        actions: Option<&[Binding; 2]>,
    ) -> Result<(), KeymapError> {
        let current = self.encoder_bindings(layer).ok_or_else(|| {
            KeymapError::new("Open the keymap in a text editor to edit this layer's knob assignments.")
        })?;
        if index > current.len() {
            return Err(KeymapError::new("Assign the earlier knobs on this layer first."));
        }
        if actions.is_none() && index >= current.len() {
            return Ok(());
        }
        if actions.is_none() && index + 1 != current.len() {
            return Err(KeymapError::new(
                "Clear the later knobs on this layer first so their positions stay the same.",
            ));
        }
        if let Some(actions) = actions {
            if self
                .encoder_actions(layer, index)
                .is_some_and(|old| same_values(&old, actions))
            {
                return Ok(());
            }
            for action in actions {
                self.validate_action(action)?;
            }
        }

        let source = self.source();
        let tree = parse_tree(source)?;
        let root = tree.root_node();
        let keymap =
            find_keymap_node(root, source).ok_or_else(|| KeymapError::new("The keymap has no layers."))?;
        let layer_node = children(keymap)
            .filter(|n| n.kind() == "node" && find_property(*n, source, "bindings").is_some())
            .nth(layer)
            .ok_or_else(|| KeymapError::new("This layer no longer exists."))?;
        let rotation = current
            .get(index)
            .and_then(|b| b.behavior.strip_prefix('&'))
            .and_then(|label| self.configuration.rotations.iter().find(|r| r.label == label));

        let mut patch = Patch::default();
        let mut expected = current.to_vec();
        if let Some(actions) = actions {
            let (behavior, params) =
                if rotation.is_none() && actions.iter().all(|b| b.behavior == "&kp" && b.params.len() == 1) {
                    (
                        "&inc_dec_kp".into(),
                        actions.iter().map(|b| b.params[0].clone()).collect(),
                    )
                } else {
                    let base = format!("ali_knob_{}_{}", layer + 1, index + 1);
                    let editable = rotation
                        .filter(|r| !r.variable && r.label.starts_with(&base))
                        .and_then(|r| exclusively_bound_rotation(root, layer_node, source, &r.label));
                    if let (Some(node), Some(rotation)) = (editable, rotation) {
                        let before = Value::Bindings(rotation.actions.clone());
                        let after = Value::Bindings(actions.to_vec());
                        patch.field(
                            source,
                            node,
                            "bindings",
                            Some(&before),
                            Some(&after),
                            &mut Vec::new(),
                        )?;
                        (format!("&{}", rotation.label), Vec::new())
                    } else {
                        let label = (1..)
                            .map(|n| {
                                if n == 1 {
                                    base.clone()
                                } else {
                                    format!("{base}_{n}")
                                }
                            })
                            .find(|label| check_new_label(root, source, label).is_ok())
                            .expect("there are finitely many labels");
                        let action = |index: usize| actions[index].to_source();
                        let mut lines = vec![
                            "compatible = \"zmk,behavior-sensor-rotate\";".into(),
                            "#sensor-binding-cells = <0>;".into(),
                            format!("bindings = <{}>, <{}>;", action(0), action(1)),
                        ];
                        if let Some(tap_time) = rotation.and_then(|r| r.tap_time.as_ref()) {
                            lines.push(format!("tap-ms = {tap_time};"));
                        }
                        insert_definition(
                            &mut patch,
                            root,
                            source,
                            ("behaviors", None),
                            &label,
                            &format!("{label}: {label}"),
                            &lines,
                        )?;
                        (format!("&{label}"), Vec::new())
                    }
                };
            let assignment = Binding {
                behavior,
                params,
                span: 0..0,
            };
            if index == current.len() {
                expected.push(assignment);
            } else {
                expected[index] = assignment;
            }
        } else {
            expected.pop();
        }
        if !same_values(&expected, current) {
            let before = Value::Bindings(current.to_vec());
            let after = (!expected.is_empty()).then(|| Value::Bindings(expected.clone()));
            let mut add = Vec::new();
            patch.field(
                source,
                layer_node,
                "sensor-bindings",
                Some(&before),
                after.as_ref(),
                &mut add,
            )?;
            patch.insert(source, layer_node, &add)?;
        }
        let candidate = Self::parse(&patch.apply(source)?)?;
        let correct = candidate
            .encoder_bindings(layer)
            .is_some_and(|bindings| same_values(bindings, &expected))
            && actions.is_none_or(|actions| {
                candidate
                    .encoder_actions(layer, index)
                    .is_some_and(|parsed| same_values(&parsed, actions))
            });
        if !correct {
            return Err(KeymapError::new(
                "The knob assignment could not be updated in the source.",
            ));
        }
        *self = candidate;
        Ok(())
    }
}

fn exclusively_bound_rotation<'tree>(
    root: Node<'tree>,
    layer: Node,
    source: &str,
    label: &str,
) -> Option<Node<'tree>> {
    let binding = format!("&{label}");
    let property = find_property(layer, source, "sensor-bindings")?;
    let mut definition = None;
    let mut uses = 0;
    let other_use = find_preorder(root, |node| {
        if node.kind() == "reference" && text(node, source) == binding {
            if property.start_byte() <= node.start_byte() && node.end_byte() <= property.end_byte() {
                uses += 1;
            } else {
                return Visit::Found;
            }
        }
        if node.kind() == "node"
            && node
                .child_by_field_name("label")
                .is_some_and(|l| text(l, source) == label)
        {
            definition = Some(node);
        }
        Visit::Descend
    });
    if other_use.is_none() && uses == 1 {
        definition
    } else {
        None
    }
}
