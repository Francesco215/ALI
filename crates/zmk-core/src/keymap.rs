//! Parsing and lossless editing of ZMK `.keymap` files.
//!
//! The source text is the single source of truth. Parsing uses tree-sitter
//! with the devicetree grammar; edits splice new text into the byte range of
//! one binding and then re-parse, so spans always refer to the current
//! source. Nothing is ever pretty-printed or regenerated.

use std::fmt;
use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

mod configuration;
pub use configuration::{Definition, DefinitionKind, Field, Value, macro_forwarding};

/// A parsed keymap: the original source plus the layers found in it.
#[derive(Clone, Debug)]
pub struct Keymap {
    source: String,
    layers: Vec<Layer>,
    combos: Vec<Combo>,
    macros: Vec<String>,
    local_behaviors: Vec<(String, usize)>,
    configuration: configuration::Configuration,
}

/// Keys pressed together to do something else (`compatible = "zmk,combos"`).
/// A compact summary. Editable properties are available through `Definition`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub name: String,
    /// The key numbers that are pressed together. Empty when they are written
    /// as something other than plain numbers.
    pub positions: Vec<usize>,
    /// What it does, as written: `&kp ESC`.
    pub binding: String,
}

/// One child node of the `zmk,keymap` node that has a `bindings` property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// The devicetree node name, e.g. `default_layer`.
    pub node_name: String,
    /// From `display-name = "Base";`, or `label = "Base";` when there is no display-name.
    pub display_name: Option<String>,
    pub bindings: Vec<Binding>,
}

impl Layer {
    /// The name to show in a UI: the display name if any, else the node name.
    pub fn title(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.node_name)
    }
}

/// One binding inside `bindings = < ... >`, e.g. `&kp LC(LS(T))`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// The behavior reference with its ampersand: `&kp`, `&mo`, `&bt`, `&trans`.
    pub behavior: String,
    /// Raw parameter text, verbatim from the source: `["LC(LS(T))"]`, `["BT_SEL", "0"]`, `[]`.
    pub params: Vec<String>,
    /// Byte range in [`Keymap::source`], from the `&` to the end of the last parameter.
    /// `0..0` for bindings built by [`Binding::parse`].
    pub span: Range<usize>,
}

impl Binding {
    /// Parse `"&kp LC(LS(T))"`, `"&bt BT_SEL 0"`, `"&trans"`. The span is `0..0`.
    pub fn parse(text: &str) -> Result<Binding, KeymapError> {
        let trimmed = text.trim();
        let fail = |why: &str| Err(KeymapError::new(format!("invalid binding `{trimmed}`: {why}")));
        if trimmed.is_empty() {
            return fail("it is empty");
        }
        if !trimmed.starts_with('&') {
            return fail("a binding must start with a behavior reference such as `&kp`");
        }
        if trimmed.contains(['\n', '\r']) {
            return fail("a binding must fit on one line");
        }
        if trimmed.contains("//") || trimmed.contains("/*") {
            return fail("comments are not allowed in a binding");
        }
        // `{` and `}` are only allowed in a leading path reference such as `&{/behaviors/x}`.
        let path_ref_end = if trimmed.starts_with("&{") {
            match trimmed.find('}') {
                Some(i) => i + 1,
                None => return fail("unterminated `&{...}` reference"),
            }
        } else {
            0
        };
        for (i, c) in trimmed.char_indices() {
            let in_path_ref = i < path_ref_end;
            let bad = match c {
                '<' | '>' | ';' | '"' => true,
                '{' | '}' => !in_path_ref,
                _ => false,
            };
            if bad {
                return fail(&format!("unexpected character `{c}`"));
            }
        }
        // Tokenize with the same grammar and code as a keymap file, by
        // embedding the text in a minimal keymap. Error messages describe
        // the text itself (`Origin::Standalone`), never this wrapper.
        const PREFIX: &str = "/ { keymap { compatible = \"zmk,keymap\"; l { bindings = <";
        let wrapped = format!("{PREFIX}{trimmed}>; }}; }}; }};");
        let origin = Origin::Standalone { offset: PREFIX.len(), len: trimmed.len() };
        let tree = parse_tree(&wrapped)?;
        let root = tree.root_node();
        if root.has_error() {
            let at = first_error(root).map_or(PREFIX.len(), |n| n.start_byte());
            return fail(&format!("invalid syntax{}", origin.at(&wrapped, at)));
        }
        let layer = find_keymap_node(root, &wrapped).and_then(|keymap| {
            check_body(keymap, &wrapped, "").ok()?;
            let mut cursor = keymap.walk();
            let layers: Vec<Node> =
                keymap.named_children(&mut cursor).filter(|n| n.kind() == "node").collect();
            match layers.as_slice() {
                [layer] => Some(*layer),
                _ => None,
            }
        });
        let Some(prop) = layer
            .filter(|l| check_body(*l, &wrapped, "").is_ok())
            .and_then(|l| find_property(l, &wrapped, "bindings"))
        else {
            return fail("it does not parse as a binding");
        };
        let defs = SourceDefs::default();
        let in_binding = |e: KeymapError| KeymapError::new(format!("invalid binding `{trimmed}`: {}", e.message));
        let bindings = collect_bindings(prop, &wrapped, origin, &defs).map_err(in_binding)?;
        if bindings.len() != 1 {
            return fail(&format!("expected exactly one binding, found {}", bindings.len()));
        }
        check_arity(&bindings[0], &wrapped, origin, &defs).map_err(in_binding)?;
        let missing = missing_params(&bindings[0]);
        if !missing.is_empty() {
            return fail(&format!(
                "`{}` needs {} more parameter{}: {}",
                bindings[0].behavior,
                missing.len(),
                if missing.len() == 1 { "" } else { "s" },
                missing.join(", ")
            ));
        }
        let mut binding = bindings[0].clone();
        binding.span = 0..0;
        Ok(binding)
    }

    /// `"&kp LC(LS(T))"`: behavior and params joined by single spaces.
    pub fn to_source(&self) -> String {
        let mut out = self.behavior.clone();
        for p in &self.params {
            out.push(' ');
            out.push_str(p);
        }
        out
    }

    /// True when behavior and params are equal (spans are ignored).
    pub fn same_value(&self, other: &Binding) -> bool {
        self.behavior == other.behavior && self.params == other.params
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_source())
    }
}

/// Any failure to parse or edit a keymap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapError {
    pub message: String,
}

impl KeymapError {
    fn new(message: impl Into<String>) -> Self {
        KeymapError { message: message.into() }
    }
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for KeymapError {}

impl Keymap {
    /// Parse a keymap. `Keymap::parse(s)?.source() == s` always holds.
    pub fn parse(source: &str) -> Result<Keymap, KeymapError> {
        let tree = parse_tree(source)?;
        let root = tree.root_node();
        let Some(keymap) = find_keymap_node(root, source) else {
            if root.has_error() {
                let at = first_error(root).map(|n| n.start_byte()).unwrap_or(0);
                return Err(KeymapError::new(format!(
                    "could not find a keymap node (compatible = \"zmk,keymap\"); the file has a syntax error at {}",
                    position(source, at)
                )));
            }
            return Err(KeymapError::new(
                "no keymap node found: expected a node with compatible = \"zmk,keymap\"",
            ));
        };
        if keymap.has_error() {
            let at = first_error(keymap).map(|n| n.start_byte()).unwrap_or(keymap.start_byte());
            return Err(KeymapError::new(format!(
                "unsupported or invalid syntax inside the keymap node at {} \
                 (preprocessor directives and macros are not supported there)",
                position(source, at)
            )));
        }

        let defs = SourceDefs::collect(root, source);
        let mut layers = Vec::new();
        let mut layer_nodes = Vec::new();
        check_body(keymap, source, "the keymap node")?;
        let mut cursor = keymap.walk();
        for child in keymap.named_children(&mut cursor) {
            if child.kind() != "node" {
                continue;
            }
            check_body(child, source, "a keymap layer")?;
            let Some(bindings_prop) = find_property(child, source, "bindings") else {
                continue;
            };
            let node_name = child
                .child_by_field_name("name")
                .map(|n| text(n, source).to_string())
                .unwrap_or_default();
            let display_name = find_property(child, source, "display-name")
                .or_else(|| find_property(child, source, "label"))
                .and_then(|p| string_value(p, source));
            let origin = Origin::Layer(&node_name);
            let bindings = collect_bindings(bindings_prop, source, origin, &defs)?;
            for binding in &bindings {
                check_arity(binding, source, origin, &defs)?;
            }
            layers.push(Layer { node_name, display_name, bindings });
            layer_nodes.push(child);
        }

        let (combos, macros) = collect_extras(root, source);
        let configuration = configuration::Configuration::read(root, keymap, &layer_nodes, source, &defs);
        Ok(Keymap { source: source.to_string(), layers, combos, macros, local_behaviors: defs.cells, configuration })
    }

    /// The combos, in source order.
    pub fn combos(&self) -> &[Combo] {
        &self.combos
    }

    /// The names of the macros the file defines, in source order.
    pub fn macros(&self) -> &[String] {
        &self.macros
    }

    /// Behavior labels and their declared parameter counts in this file.
    pub fn local_behaviors(&self) -> &[(String, usize)] {
        &self.local_behaviors
    }

    /// Add a layer called `display_name` after the last one, with every key
    /// `&trans` (the same as the layer below), laid out row by row like the
    /// last layer. No other line changes and existing layers keep their
    /// numbers, so nothing that switches layers is affected.
    pub fn add_layer(&mut self, display_name: &str) -> Result<(), KeymapError> {
        let name = layer_name(display_name)?;
        let tree = parse_tree(&self.source)?;
        let keymap = find_keymap_node(tree.root_node(), &self.source)
            .ok_or_else(|| KeymapError::new("no keymap node found"))?;
        let mut cursor = keymap.walk();
        let nodes: Vec<Node> = keymap.named_children(&mut cursor).filter(|n| n.kind() == "node").collect();
        let last = nodes
            .iter()
            .rev()
            .find(|n| find_property(**n, &self.source, "bindings").is_some())
            .ok_or_else(|| KeymapError::new("the keymap has no layer to copy the shape of"))?;
        let property = find_property(*last, &self.source, "bindings").expect("checked above");
        let shape = self.layers.last().ok_or_else(|| KeymapError::new("the keymap has no layers"))?;

        let taken: Vec<&str> = nodes
            .iter()
            .filter_map(|n| n.child_by_field_name("name"))
            .map(|n| text(n, &self.source))
            .collect();
        let node_name = unique_node_name(&name, &taken);
        let newline = if self.source.contains("\r\n") { "\r\n" } else { "\n" };
        let indent = line_indent(&self.source, last.start_byte());
        let inner = line_indent(&self.source, property.start_byte());

        // One output line per line of the last layer that holds bindings.
        let mut rows: Vec<(usize, &str, usize)> = Vec::new();
        for binding in &shape.bindings {
            let start = self.source[..binding.span.start].rfind('\n').map_or(0, |i| i + 1);
            match rows.last_mut() {
                Some(row) if row.0 == start => row.2 += 1,
                _ => rows.push((start, line_indent(&self.source, binding.span.start), 1)),
            }
        }
        let mut block = format!("{newline}{newline}{indent}{node_name} {{{newline}");
        block.push_str(&format!("{inner}display-name = \"{name}\";{newline}"));
        block.push_str(&format!("{inner}bindings = <{newline}"));
        for (_, row_indent, keys) in rows {
            block.push_str(row_indent);
            block.push_str(&vec!["&trans"; keys].join(" "));
            block.push_str(newline);
        }
        block.push_str(&format!("{inner}>;{newline}{indent}}};"));

        let mut at = last.end_byte();
        if !self.source[..at].trim_end().ends_with(';') {
            at += self.source[at..].find(';').map_or(0, |i| i + 1);
        }
        let candidate = format!("{}{block}{}", &self.source[..at], &self.source[at..]);
        let new = Keymap::parse(&candidate)
            .map_err(|e| KeymapError::new(format!("the keymap with a new layer does not parse: {e}")))?;
        let unchanged = new.layers.len() == self.layers.len() + 1
            && self.layers.iter().zip(&new.layers).all(|(a, b)| same_layer(a, b));
        let added = new.layers.last().is_some_and(|l| {
            l.title() == name
                && l.bindings.len() == shape.bindings.len()
                && l.bindings.iter().all(|b| b.behavior == "&trans" && b.params.is_empty())
        });
        if !unchanged || !added {
            return Err(KeymapError::new("could not add a layer to this keymap without changing the others"));
        }
        *self = new;
        Ok(())
    }

    /// Give layer `layer` a new display name. Only that one line changes (or
    /// one is added, when the layer had no name).
    pub fn rename_layer(&mut self, layer: usize, display_name: &str) -> Result<(), KeymapError> {
        let name = layer_name(display_name)?;
        if layer >= self.layers.len() {
            return Err(KeymapError::new(format!("layer {layer} does not exist")));
        }
        let tree = parse_tree(&self.source)?;
        let keymap = find_keymap_node(tree.root_node(), &self.source)
            .ok_or_else(|| KeymapError::new("no keymap node found"))?;
        let mut cursor = keymap.walk();
        let node = keymap
            .named_children(&mut cursor)
            .filter(|n| n.kind() == "node" && find_property(*n, &self.source, "bindings").is_some())
            .nth(layer)
            .ok_or_else(|| KeymapError::new(format!("layer {layer} does not exist")))?;
        let named = find_property(node, &self.source, "display-name")
            .or_else(|| find_property(node, &self.source, "label"))
            .and_then(|p| p.child_by_field_name("value"))
            .filter(|v| v.kind() == "string_literal");
        let candidate = match named {
            Some(value) => {
                format!("{}\"{name}\"{}", &self.source[..value.start_byte()], &self.source[value.end_byte()..])
            }
            None => {
                let property = find_property(node, &self.source, "bindings").expect("filtered above");
                let newline = if self.source.contains("\r\n") { "\r\n" } else { "\n" };
                let indent = line_indent(&self.source, property.start_byte());
                let at = property.start_byte();
                format!(
                    "{}display-name = \"{name}\";{newline}{indent}{}",
                    &self.source[..at],
                    &self.source[at..]
                )
            }
        };
        let new = Keymap::parse(&candidate)
            .map_err(|e| KeymapError::new(format!("the renamed keymap does not parse: {e}")))?;
        let only_the_name = new.layers.len() == self.layers.len()
            && self.layers.iter().zip(&new.layers).enumerate().all(|(i, (a, b))| {
                if i == layer {
                    b.title() == name && a.node_name == b.node_name && same_bindings(a, b)
                } else {
                    same_layer(a, b)
                }
            });
        if !only_the_name {
            return Err(KeymapError::new("could not rename this layer without changing anything else"));
        }
        *self = new;
        Ok(())
    }

    /// The current source text, including all edits.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The layers, in source order.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// The binding at `layer`, `index`, if it exists.
    pub fn binding(&self, layer: usize, index: usize) -> Option<&Binding> {
        self.layers.get(layer)?.bindings.get(index)
    }

    /// Replace one binding. Only that binding's text changes, on its own
    /// line; following bindings on the line keep their columns when the
    /// whitespace allows. On error the keymap is left unchanged.
    pub fn set_binding(
        &mut self,
        layer: usize,
        index: usize,
        binding: &Binding,
    ) -> Result<(), KeymapError> {
        let layer_ref = self.layers.get(layer).ok_or_else(|| {
            KeymapError::new(format!(
                "layer {layer} does not exist (the keymap has {} layers)",
                self.layers.len()
            ))
        })?;
        let old = layer_ref.bindings.get(index).ok_or_else(|| {
            KeymapError::new(format!(
                "binding {index} does not exist in layer `{}` ({} bindings)",
                layer_ref.title(),
                layer_ref.bindings.len()
            ))
        })?;

        let new_text = binding.to_source();
        let check = Binding::parse(&new_text)?;
        if !check.same_value(binding) {
            return Err(KeymapError::new(format!(
                "binding `{new_text}` does not parse back to the same behavior and parameters"
            )));
        }
        if old.same_value(binding) {
            return Ok(());
        }
        self.validate_local_arity(binding)?;

        let span = old.span.clone();
        let old_text = &self.source[span.clone()];
        if old_text.contains(['\n', '\r']) {
            return Err(KeymapError::new(format!(
                "binding `{old_text}` at {} spans several lines; editing it is not supported",
                position(&self.source, span.start)
            )));
        }
        if old_text.contains("/*") || old_text.contains("//") {
            return Err(KeymapError::new(format!(
                "binding `{old_text}` at {} contains a comment; editing it would remove the comment",
                position(&self.source, span.start)
            )));
        }

        // Padding and whitespace-eating only apply when another binding
        // follows on the same line; comments do not count as bindings.
        let followed_on_line = layer_ref
            .bindings
            .get(index + 1)
            .is_some_and(|next| !self.source[span.end..next.span.start].contains(['\n', '\r']));
        let (replace, replacement) = aligned_splice(&self.source, span, &new_text, followed_on_line);
        let mut candidate = String::with_capacity(self.source.len() + replacement.len());
        candidate.push_str(&self.source[..replace.start]);
        candidate.push_str(&replacement);
        candidate.push_str(&self.source[replace.end..]);

        let reparsed = Keymap::parse(&candidate).map_err(|e| {
            KeymapError::new(format!("the edited keymap no longer parses: {}", e.message))
        })?;
        self.verify_edit(&reparsed, layer, index, binding)?;
        if line_count(&candidate) != line_count(&self.source) {
            return Err(KeymapError::new("internal error: the edit changed the line count"));
        }
        *self = reparsed;
        Ok(())
    }

    fn verify_edit(
        &self,
        new: &Keymap,
        layer: usize,
        index: usize,
        binding: &Binding,
    ) -> Result<(), KeymapError> {
        let bad = || {
            KeymapError::new(format!(
                "internal error: setting binding {index} of layer {layer} to `{binding}` changed other bindings"
            ))
        };
        if new.layers.len() != self.layers.len() {
            return Err(bad());
        }
        for (li, (a, b)) in self.layers.iter().zip(&new.layers).enumerate() {
            if a.bindings.len() != b.bindings.len()
                || a.node_name != b.node_name
                || a.display_name != b.display_name
            {
                return Err(bad());
            }
            for (bi, (x, y)) in a.bindings.iter().zip(&b.bindings).enumerate() {
                let expected = if li == layer && bi == index { binding } else { x };
                if !expected.same_value(y) {
                    return Err(bad());
                }
            }
        }
        Ok(())
    }
}

fn same_bindings(a: &Layer, b: &Layer) -> bool {
    a.bindings.len() == b.bindings.len() && a.bindings.iter().zip(&b.bindings).all(|(x, y)| x.same_value(y))
}

fn same_layer(a: &Layer, b: &Layer) -> bool {
    a.node_name == b.node_name && a.display_name == b.display_name && same_bindings(a, b)
}

/// A name that can be written as a `display-name` string.
fn layer_name(name: &str) -> Result<String, KeymapError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(KeymapError::new("a layer needs a name"));
    }
    if name.chars().any(|c| c == '"' || c == '\\' || c.is_control()) {
        return Err(KeymapError::new("a layer name cannot contain quotes or backslashes"));
    }
    if name.chars().count() > 32 {
        return Err(KeymapError::new("a layer name can be at most 32 characters"));
    }
    Ok(name.to_string())
}

/// "Nav keys" -> `nav_keys_layer`, with a number added when that is taken.
fn unique_node_name(name: &str, taken: &[&str]) -> String {
    let mut slug: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    while slug.contains("__") {
        slug = slug.replace("__", "_");
    }
    let slug = slug.trim_matches('_');
    let base = match slug.chars().next() {
        None => "new_layer".to_string(),
        Some(c) if c.is_ascii_digit() => format!("layer_{slug}"),
        Some(_) => format!("{slug}_layer"),
    };
    let mut candidate = base.clone();
    let mut n = 2;
    while taken.contains(&candidate.as_str()) {
        candidate = format!("{base}_{n}");
        n += 1;
    }
    candidate
}

/// The spaces and tabs that start the line holding byte `at`.
fn line_indent(source: &str, at: usize) -> &str {
    let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = &source[start..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// The combos and macro names defined anywhere in the file. Anything that
/// cannot be read is left out: these are only shown.
fn collect_extras(root: Node, source: &str) -> (Vec<Combo>, Vec<String>) {
    let mut combos = Vec::new();
    let mut macros = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let compatible = (node.kind() == "node")
            .then(|| find_property(node, source, "compatible"))
            .flatten()
            .and_then(|p| string_value(p, source));
        match compatible.as_deref() {
            Some("zmk,combos") => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor).filter(|n| n.kind() == "node") {
                    let Some(bindings) = find_property(child, source, "bindings") else { continue };
                    let name = child.child_by_field_name("name").map(|n| text(n, source)).unwrap_or_default();
                    let binding = bindings
                        .child_by_field_name("value")
                        .map(|v| text(v, source).trim_start_matches('<').trim_end_matches('>'))
                        .unwrap_or_default();
                    let positions = find_property(child, source, "key-positions")
                        .and_then(|p| p.child_by_field_name("value"))
                        .and_then(|v| {
                            let mut c = v.walk();
                            v.named_children(&mut c)
                                .filter(|n| n.kind() != "comment")
                                .map(|n| parse_int(text(n, source)))
                                .collect::<Option<Vec<_>>>()
                        })
                        .unwrap_or_default();
                    combos.push(Combo {
                        name: name.to_string(),
                        positions,
                        binding: binding.split_whitespace().collect::<Vec<_>>().join(" "),
                    });
                }
            }
            Some(c) if c.starts_with("zmk,behavior-macro") => {
                let name = node
                    .child_by_field_name("label")
                    .or_else(|| node.child_by_field_name("name"))
                    .map(|n| text(n, source));
                if let Some(name) = name {
                    macros.push(name.to_string());
                }
            }
            _ => {}
        }
        // Reversed, so nodes come off the stack in the order they are written.
        let mut cursor = node.walk();
        let mut children: Vec<Node> = node.named_children(&mut cursor).collect();
        children.reverse();
        stack.extend(children);
    }
    (combos, macros)
}

/// Decide what to replace for a binding at `span` with `new_text`, following
/// the column-alignment rules. `followed_on_line` says whether another
/// binding starts later on the same line; without one the binding is a
/// trailing binding and is replaced without padding (even when a comment
/// follows it). Returns the byte range to replace and the text to put there.
fn aligned_splice(
    source: &str,
    span: Range<usize>,
    new_text: &str,
    followed_on_line: bool,
) -> (Range<usize>, String) {
    if !followed_on_line {
        return (span, new_text.to_string());
    }
    let line_end = source[span.end..]
        .find(['\n', '\r'])
        .map(|i| span.end + i)
        .unwrap_or(source.len());
    let rest = &source[span.end..line_end];
    let after_ws = rest.trim_start_matches([' ', '\t']);
    let gap = &rest[..rest.len() - after_ws.len()];

    let old_width = source[span.clone()].chars().count();
    let new_width = new_text.chars().count();
    if new_width <= old_width {
        let mut text = new_text.to_string();
        text.extend(std::iter::repeat_n(' ', old_width - new_width));
        return (span, text);
    }

    // Longer: eat literal spaces right after the binding, keeping at least one
    // whitespace character before whatever follows. Tabs are never consumed.
    let extra = new_width - old_width;
    let spaces = gap.len() - gap.trim_start_matches(' ').len();
    let keep = if spaces == gap.len() { 1 } else { 0 };
    let eat = extra.min(spaces.saturating_sub(keep));
    (span.start..span.end + eat, new_text.to_string())
}

fn parse_tree(source: &str) -> Result<Tree, KeymapError> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_devicetree::LANGUAGE.into())
        .map_err(|e| KeymapError::new(format!("could not load the devicetree grammar: {e}")))?;
    parser
        .parse(source, None)
        .ok_or_else(|| KeymapError::new("the devicetree parser returned no tree"))
}

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

/// What [`find_preorder`] should do with a node it visits.
enum Visit {
    /// This is the node being looked for.
    Found,
    /// Look inside this node.
    Descend,
    /// Do not look inside this node.
    Skip,
}

/// The first node of `root`'s subtree, in document (pre-)order, for which
/// `visit` returns [`Visit::Found`]. The walk uses a tree cursor rather than
/// recursion, so arbitrarily deep input cannot overflow the stack.
fn find_preorder<'t>(root: Node<'t>, mut visit: impl FnMut(Node<'t>) -> Visit) -> Option<Node<'t>> {
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        let descend = match visit(node) {
            Visit::Found => return Some(node),
            Visit::Descend => true,
            Visit::Skip => false,
        };
        if descend && cursor.goto_first_child() {
            continue;
        }
        // The cursor cannot leave `root`: at the root both calls return false.
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return None;
            }
        }
    }
}

/// The first node, in document order, whose `compatible` includes "zmk,keymap".
fn find_keymap_node<'t>(root: Node<'t>, source: &str) -> Option<Node<'t>> {
    find_preorder(root, |node| {
        if node.kind() == "node" {
            if let Some(prop) = find_property(node, source, "compatible") {
                let mut c = prop.walk();
                let is_keymap = prop
                    .children_by_field_name("value", &mut c)
                    .any(|v| v.kind() == "string_literal" && text(v, source) == "\"zmk,keymap\"");
                if is_keymap {
                    return Visit::Found;
                }
            }
        }
        Visit::Descend
    })
}

/// A direct `property` child of `node` named `name`.
fn find_property<'t>(node: Node<'t>, source: &str, name: &str) -> Option<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).find(|c| {
        c.kind() == "property"
            && c.child_by_field_name("name").is_some_and(|n| text(n, source) == name)
    })
}

/// The unquoted value of a property whose (first) value is a string literal.
fn string_value(prop: Node, source: &str) -> Option<String> {
    let value = prop.child_by_field_name("value")?;
    if value.kind() != "string_literal" {
        return None;
    }
    let raw = text(value, source);
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Walk every `< ... >` group of a `bindings` property. A `reference` starts
/// a new binding; the items after it (up to the next reference) are its
/// parameters. Comments are skipped; parenthesised groups that the grammar
/// returns as loose tokens are joined into one parameter.
fn collect_bindings(
    prop: Node,
    source: &str,
    origin: Origin,
    defs: &SourceDefs,
) -> Result<Vec<Binding>, KeymapError> {
    let pre = origin.prefix();
    let mut bindings: Vec<Binding> = Vec::new();
    let mut cursor = prop.walk();
    let values: Vec<Node> = prop.children_by_field_name("value", &mut cursor).collect();
    if values.is_empty() {
        return Err(KeymapError::new(format!(
            "{pre}the bindings property has no value"
        )));
    }

    for cells in values {
        if !cells.is_named() && cells.kind() == "," {
            continue;
        }
        if cells.kind() != "integer_cells" {
            return Err(KeymapError::new(format!(
                "{pre}bindings{} must be a `< ... >` list, found `{}`",
                origin.at(source, cells.start_byte()),
                text(cells, source)
            )));
        }
        let count = cells.child_count();
        let mut param: Option<Range<usize>> = None;
        let mut depth: i32 = 0;

        let flush = |param: &mut Option<Range<usize>>, bindings: &mut Vec<Binding>| {
            if let Some(r) = param.take() {
                let b = bindings.last_mut().expect("a parameter always follows a binding");
                b.params.push(source[r.clone()].to_string());
                b.span.end = r.end;
            }
        };

        for i in 0..count {
            let child = cells.child(i).expect("child index in range");
            let kind = child.kind();
            let range = child.byte_range();
            if child.is_error() || child.is_missing() {
                return Err(KeymapError::new(format!(
                    "{pre}unsupported syntax{}",
                    origin.at(source, range.start)
                )));
            }
            if (i == 0 && kind == "<") || (i + 1 == count && kind == ">") {
                continue;
            }
            if kind == "comment" {
                continue;
            }
            if kind == "reference" && depth == 0 {
                flush(&mut param, &mut bindings);
                bindings.push(Binding {
                    behavior: text(child, source).to_string(),
                    params: Vec::new(),
                    span: range,
                });
                continue;
            }
            if depth == 0 {
                let macro_name = match kind {
                    "identifier" => Some(text(child, source)),
                    "call_expression" => child.child_by_field_name("function").map(|f| text(f, source)),
                    _ => None,
                };
                if let Some(name) = macro_name.filter(|n| defs.binding_macros.iter().any(|m| m == n)) {
                    return Err(KeymapError::new(format!(
                        "{pre}`{}`{} uses the preprocessor macro `{name}`, which \
                         expands to bindings; bindings built from preprocessor macros are not supported",
                        text(child, source),
                        origin.at(source, range.start)
                    )));
                }
            }
            if bindings.is_empty() {
                return Err(KeymapError::new(format!(
                    "{pre}`{}`{} comes before the first `&behavior`{}",
                    text(child, source),
                    origin.at(source, range.start),
                    origin.macro_hint()
                )));
            }
            match &mut param {
                Some(p) if depth > 0 || p.end == range.start => p.end = range.end,
                _ => {
                    flush(&mut param, &mut bindings);
                    param = Some(range);
                }
            }
            match kind {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            if depth < 0 {
                return Err(KeymapError::new(format!(
                    "{pre}unbalanced `)`{}",
                    origin.at(source, child.start_byte())
                )));
            }
        }
        if depth != 0 {
            return Err(KeymapError::new(format!(
                "{pre}unbalanced `(`{}",
                origin.at(source, cells.start_byte())
            )));
        }
        flush(&mut param, &mut bindings);
    }
    Ok(bindings)
}

/// Inside the keymap node and its layer nodes only nodes, properties and
/// comments are understood. Anything else (`#ifdef`, `#if`, `#include`,
/// `#define`, `/delete-node/`, ...) could add, remove or reorder layers or
/// bindings, so it is an error rather than being skipped silently.
fn check_body(node: Node, source: &str, place: &str) -> Result<(), KeymapError> {
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return Ok(());
    }
    loop {
        let child = cursor.node();
        // The node's own `label:`, `name` and `@address` are fields, not body items.
        let is_header = cursor.field_name().is_some();
        if child.is_named() && !is_header {
            check_plain_child(child, source, place)?;
        }
        if !cursor.goto_next_sibling() {
            return Ok(());
        }
    }
}

fn check_plain_child(node: Node, source: &str, place: &str) -> Result<(), KeymapError> {
    match node.kind() {
        "node" | "property" | "comment" => Ok(()),
        kind => {
            let first_line = text(node, source).lines().next().unwrap_or("").trim();
            let what = if kind.starts_with("preproc") {
                "preprocessor directives (#if, #ifdef, #include, #define, ...)"
            } else {
                "this construct"
            };
            Err(KeymapError::new(format!(
                "`{first_line}` at {} inside {place} is not supported: {what} could change \
                 which layers or bindings exist",
                position(source, node.start_byte())
            )))
        }
    }
}

/// Facts gathered from the whole source that help to recognise bindings the
/// editor cannot represent.
#[derive(Default)]
struct SourceDefs {
    /// Names of `#define`d macros whose body contains a `&reference`, i.e.
    /// macros that expand to (part of) a binding.
    binding_macros: Vec<String>,
    /// `#binding-cells` of behaviors defined in this file, by label (`hm`).
    cells: Vec<(String, usize)>,
}

impl SourceDefs {
    fn collect(root: Node, source: &str) -> SourceDefs {
        let mut defs = SourceDefs::default();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            match node.kind() {
                "preproc_def" | "preproc_function_def" => {
                    let name = node.child_by_field_name("name").map(|n| text(n, source));
                    let value = node.child_by_field_name("value").map(|v| text(v, source));
                    if let (Some(name), Some(value)) = (name, value) {
                        if value.contains('&') {
                            defs.binding_macros.push(name.to_string());
                        }
                    }
                }
                "node" => {
                    let label = node.child_by_field_name("label").map(|l| text(l, source));
                    let cells = find_property(node, source, "#binding-cells").and_then(|p| {
                        let value = p.child_by_field_name("value")?;
                        let mut c = value.walk();
                        let items: Vec<Node> = value.named_children(&mut c).collect();
                        match items.as_slice() {
                            [n] if n.kind() == "integer_literal" => parse_int(text(*n, source)),
                            _ => None,
                        }
                    });
                    if let (Some(label), Some(cells)) = (label, cells) {
                        defs.cells.push((label.to_string(), cells));
                    }
                }
                _ => {}
            }
            let mut cursor = node.walk();
            stack.extend(node.named_children(&mut cursor));
        }
        defs
    }
}

fn parse_int(s: &str) -> Option<usize> {
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => usize::from_str_radix(hex, 16).ok(),
        None if s.starts_with('0') => usize::from_str_radix(s, 8).ok(),
        None => s.parse().ok(),
    }
}

/// A ZMK built-in behavior from `data/zmk-behaviors.json`.
struct BuiltinBehavior {
    code: String,
    /// The names of its parameters: `["mod", "code"]` for `&mt`.
    params: Vec<String>,
    /// Commands (the first parameter of `&bt`, `&out`, ...) and the names of
    /// the additional parameters each takes: `("BT_SEL", ["index"])`.
    commands: Vec<(String, Vec<String>)>,
}

impl BuiltinBehavior {
    /// The most additional parameters any of its commands takes (`BT_SEL 0`).
    fn max_additional(&self) -> usize {
        self.commands.iter().map(|(_, extra)| extra.len()).max().unwrap_or(0)
    }
}

const BEHAVIORS_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/zmk-behaviors.json"));

fn builtin_behaviors() -> &'static [BuiltinBehavior] {
    static TABLE: std::sync::OnceLock<Vec<BuiltinBehavior>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let Ok(serde_json::Value::Array(items)) = serde_json::from_str(BEHAVIORS_JSON) else {
            return Vec::new();
        };
        // Parameters are names (`"code"`) or objects with a `name`.
        let names = |v: Option<&serde_json::Value>| -> Vec<String> {
            v.and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .map(|p| {
                            p.as_str()
                                .or_else(|| p.get("name").and_then(|n| n.as_str()))
                                .unwrap_or("param")
                                .to_string()
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        items
            .iter()
            .filter_map(|item| {
                let code = item.get("code")?.as_str()?.to_string();
                let commands = item
                    .get("commands")
                    .and_then(|c| c.as_array())
                    .map(|cmds| {
                        cmds.iter()
                            .filter_map(|c| {
                                let code = c.get("code")?.as_str()?.to_string();
                                Some((code, names(c.get("additionalParams"))))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Some(BuiltinBehavior { code, params: names(item.get("params")), commands })
            })
            .collect()
    })
}

/// The most parameters `binding`'s behavior can take, if known: from a
/// `#binding-cells` in this file, else from ZMK's built-in behaviors.
fn max_params(binding: &Binding, defs: &SourceDefs) -> Option<usize> {
    let name = binding.behavior.strip_prefix('&')?;
    if let Some((_, cells)) = defs.cells.iter().find(|(label, _)| label == name) {
        return Some(*cells);
    }
    // Use the behavior-wide maximum rather than the matched command's count:
    // the command list is not exhaustive, and leniency here only risks
    // missing a macro, never rejecting a valid keymap.
    let from_json = builtin_behaviors()
        .iter()
        .find(|b| b.code == binding.behavior)
        .map(|b| b.params.len() + b.max_additional());
    let from_cells = BUILTIN_BINDING_CELLS
        .iter()
        .find(|(code, _)| *code == binding.behavior)
        .map(|(_, cells)| *cells);
    from_json.max(from_cells)
}

/// ZMK's `#binding-cells` for built-in behaviors that `data/zmk-behaviors.json`
/// under-counts. The JSON describes the parameters a UI offers, where a
/// command such as `RGB_TOG` is one parameter; in ZMK's `rgb.h` it is a macro
/// for two cells (`RGB_TOG_CMD 0`), so `&rgb_ug RGB_TOG_CMD 0` is one valid
/// binding. (`&bt` and `&bl` also take two cells, but the JSON already allows
/// two through their commands' `additionalParams`.)
const BUILTIN_BINDING_CELLS: &[(&str, usize)] = &[("&rgb_ug", 2)];

/// The parameters a built-in behavior needs and `binding` lacks, by name:
/// `["code"]` for a bare `&kp`, `["index"]` for `&bt BT_SEL`. Empty when
/// nothing is missing or the behavior is not a known built-in.
///
/// Only checked for standalone bindings (what the user types): in a keymap
/// file, parameters can come from macros that this parser does not expand.
fn missing_params(binding: &Binding) -> Vec<String> {
    let Some(builtin) = builtin_behaviors().iter().find(|b| b.code == binding.behavior) else {
        return Vec::new();
    };
    let mut needed = builtin.params.clone();
    if let Some((_, extra)) = binding
        .params
        .first()
        .and_then(|command| builtin.commands.iter().find(|(code, _)| code == command))
    {
        needed.extend(extra.iter().cloned());
    }
    needed.into_iter().skip(binding.params.len()).collect()
}

/// A known behavior followed by more items than it takes parameters means
/// some of those items are macros that expand to further bindings (for
/// example `&kp A ROW` with `#define ROW &kp B &kp C` from a header). The
/// binding count would then be wrong, so this is an error.
fn check_arity(binding: &Binding, source: &str, origin: Origin, defs: &SourceDefs) -> Result<(), KeymapError> {
    let Some(max) = max_params(binding, defs) else {
        return Ok(());
    };
    if binding.params.len() <= max {
        return Ok(());
    }
    let extra = &binding.params[max..];
    let hint = match origin {
        Origin::Layer(_) => {
            "; this looks like a preprocessor macro, and bindings built from preprocessor \
             macros are not supported"
        }
        Origin::Standalone { .. } => "",
    };
    Err(KeymapError::new(format!(
        "{}`{}`{} takes at most {max} parameter{}, but `{}` follows it{hint}",
        origin.prefix(),
        binding.behavior,
        origin.at(source, binding.span.start),
        if max == 1 { "" } else { "s" },
        extra.join(" ")
    )))
}

/// Where bindings come from, so that error messages point at what the user
/// actually wrote.
#[derive(Clone, Copy)]
enum Origin<'a> {
    /// A layer (by node name) of a keymap file: messages name the layer and
    /// give a line and column in the file.
    Layer(&'a str),
    /// The text given to [`Binding::parse`], embedded at byte `offset` of a
    /// synthetic keymap: messages give a column within that text only.
    Standalone { offset: usize, len: usize },
}

impl Origin<'_> {
    /// "layer `x`: " for a keymap layer, nothing for a standalone binding.
    fn prefix(self) -> String {
        match self {
            Origin::Layer(layer) => format!("layer `{layer}`: "),
            Origin::Standalone { .. } => String::new(),
        }
    }

    /// " at line L, column C" in a keymap file; " at column C" (or " at the
    /// end") of a standalone binding.
    fn at(self, source: &str, byte: usize) -> String {
        match self {
            Origin::Layer(_) => format!(" at {}", position(source, byte)),
            Origin::Standalone { offset, len } => {
                if byte >= offset + len {
                    " at the end".to_string()
                } else {
                    let byte = byte.max(offset);
                    let column = source.get(offset..byte).map_or(0, |s| s.chars().count()) + 1;
                    format!(" at column {column}")
                }
            }
        }
    }

    /// Why stray items in a layer are an error.
    fn macro_hint(self) -> &'static str {
        match self {
            Origin::Layer(_) => "; bindings built from preprocessor macros are not supported",
            Origin::Standalone { .. } => "",
        }
    }
}

/// The first ERROR or MISSING node in `node`'s subtree, in document order.
fn first_error(node: Node) -> Option<Node> {
    find_preorder(node, |n| {
        if n.is_error() || n.is_missing() {
            Visit::Found
        } else if n.has_error() {
            Visit::Descend
        } else {
            Visit::Skip
        }
    })
}

/// "line L, column C" (1-based) for a byte offset.
fn position(source: &str, byte: usize) -> String {
    let byte = byte.min(source.len());
    let before = &source[..byte];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    format!("line {line}, column {col}")
}

fn line_count(s: &str) -> usize {
    s.matches('\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/corne.keymap"));

    fn fixture() -> Keymap {
        Keymap::parse(FIXTURE).expect("fixture parses")
    }

    fn b(text: &str) -> Binding {
        Binding::parse(text).unwrap()
    }

    /// Indices of lines that differ; panics if the line counts differ.
    fn changed_lines(a: &str, b: &str) -> Vec<usize> {
        let la: Vec<&str> = a.split('\n').collect();
        let lb: Vec<&str> = b.split('\n').collect();
        assert_eq!(la.len(), lb.len(), "line count changed");
        (0..la.len()).filter(|&i| la[i] != lb[i]).collect()
    }

    fn line_of(source: &str, byte: usize) -> usize {
        source[..byte].matches('\n').count()
    }

    fn column(source: &str, byte: usize) -> usize {
        byte - source[..byte].rfind('\n').map_or(0, |i| i + 1)
    }

    fn values(km: &Keymap) -> Vec<Vec<String>> {
        km.layers()
            .iter()
            .map(|l| l.bindings.iter().map(Binding::to_source).collect())
            .collect()
    }

    /// Every line of `before`, in order, is still in `after`.
    fn only_adds_lines(before: &str, after: &str) -> bool {
        let mut rest = after.lines();
        before.lines().all(|line| rest.by_ref().any(|l| l == line))
    }

    #[test]
    fn adding_a_layer_only_adds_lines_and_keeps_the_others() {
        let mut km = fixture();
        let before = km.source().to_string();
        km.add_layer("Nav keys").unwrap();
        assert!(only_adds_lines(&before, km.source()));
        assert_eq!(km.layers().len(), 4);
        let new = &km.layers()[3];
        assert_eq!((new.title(), new.node_name.as_str()), ("Nav keys", "nav_keys_layer"));
        assert_eq!(new.bindings.len(), 42);
        assert!(new.bindings.iter().all(|b| b.behavior == "&trans"));
        // The reserved layers stay after it.
        let source = km.source();
        assert!(source.find("nav_keys_layer").unwrap() < source.find("extra_1").unwrap());
        // Rows follow the layer above: 12 + 12 + 12 + 6.
        let rows: Vec<usize> = source
            .lines()
            .filter(|l| l.trim_start().starts_with("&trans &trans"))
            .map(|l| l.matches("&trans").count())
            .collect();
        assert_eq!(&rows[rows.len() - 4..], [12, 12, 12, 6]);
        // The same name again gets its own node name.
        km.add_layer("Nav keys").unwrap();
        assert_eq!(km.layers()[4].node_name, "nav_keys_layer_2");
    }

    #[test]
    fn renaming_a_layer_changes_one_line() {
        let mut km = fixture();
        let before = km.source().to_string();
        km.rename_layer(1, "Numbers").unwrap();
        assert_eq!(changed_lines(&before, km.source()).len(), 1);
        assert_eq!(km.layers()[1].title(), "Numbers");

        // A layer without a name gets one, on a line of its own.
        let source = wrap("&kp A &kp B");
        let mut km = Keymap::parse(&source).unwrap();
        km.rename_layer(0, "Base").unwrap();
        assert_eq!(km.layers()[0].title(), "Base");
        assert!(only_adds_lines(&source, km.source()));
        assert_eq!(km.source().lines().count(), source.lines().count() + 1);
    }

    #[test]
    fn layer_names_that_would_break_the_file_are_refused() {
        let mut km = fixture();
        let before = km.source().to_string();
        for name in ["", "   ", "a\"b", "a\\b", "a\nb"] {
            assert!(km.add_layer(name).is_err(), "{name:?}");
            assert!(km.rename_layer(0, name).is_err(), "{name:?}");
        }
        assert!(km.rename_layer(9, "x").is_err());
        assert_eq!(km.source(), before);
    }

    #[test]
    fn combos_and_macros_are_listed() {
        let source = r#"/ {
    macros {
        email: email_macro {
            compatible = "zmk,behavior-macro";
            #binding-cells = <0>;
            bindings = <&kp A &kp B>;
        };
    };
    combos {
        compatible = "zmk,combos";
        esc {
            timeout-ms = <50>;
            key-positions = <0 1>;
            bindings = <&kp ESC>;
        };
        named {
            key-positions = <POS_A 3>;
            bindings = <&email>;
        };
    };
    keymap {
        compatible = "zmk,keymap";
        base { bindings = <&kp A &kp B &kp C &kp D>; };
    };
};
"#;
        let km = Keymap::parse(source).unwrap();
        assert_eq!(km.macros(), ["email"]);
        assert_eq!(km.combos().len(), 2);
        assert_eq!(km.combos()[0], Combo { name: "esc".into(), positions: vec![0, 1], binding: "&kp ESC".into() });
        assert!(km.combos()[1].positions.is_empty());
        assert_eq!(km.combos()[1].binding, "&email");
        assert!(fixture().combos().is_empty() && fixture().macros().is_empty());
    }

    #[test]
    fn fixture_layers() {
        let km = fixture();
        assert_eq!(km.source(), FIXTURE);
        let names: Vec<_> = km.layers().iter().map(|l| l.node_name.as_str()).collect();
        assert_eq!(names, ["default_layer", "lower_layer", "raise_layer"]);
        let titles: Vec<_> = km.layers().iter().map(|l| l.display_name.as_deref()).collect();
        assert_eq!(titles, [Some("Base"), Some("Lower"), Some("Raise")]);
        for l in km.layers() {
            assert_eq!(l.bindings.len(), 42, "layer {}", l.node_name);
        }
    }

    #[test]
    fn fixture_binding_contents_and_spans() {
        let km = fixture();
        let base = &km.layers()[0].bindings;
        assert_eq!(base[0].behavior, "&kp");
        assert_eq!(base[0].params, ["TAB"]);
        assert_eq!(base[1].to_source(), "&kp Q");
        assert_eq!(base[37].to_source(), "&mo 1");
        assert_eq!(base[41].to_source(), "&kp RALT");
        let lower = &km.layers()[1].bindings;
        assert_eq!(lower[13].to_source(), "&bt BT_SEL 0");
        assert_eq!(lower[12].params, ["BT_CLR"]);
        assert_eq!(lower[22].behavior, "&trans");
        assert!(lower[22].params.is_empty());
        let raise = &km.layers()[2].bindings;
        assert_eq!(raise[0].to_source(), "&kp TAB");
        assert_eq!(&FIXTURE[raise[0].span.clone()], "&kp  TAB");
        assert_eq!(raise[8].to_source(), "&kp KP_MULTIPLY");
        for l in km.layers() {
            for bnd in &l.bindings {
                let t = &FIXTURE[bnd.span.clone()];
                assert!(t.starts_with(&bnd.behavior));
                assert!(t.ends_with(bnd.params.last().unwrap_or(&bnd.behavior)));
            }
        }
    }

    #[test]
    fn every_binding_every_layer_edits_exactly_one_line() {
        let original = fixture();
        let base_values = values(&original);
        let replacements = [b("&kp A"), b("&kp LC(LS(KP_MULTIPLY))")];
        for (li, layer) in original.layers().iter().enumerate() {
            for (bi, old) in layer.bindings.iter().enumerate() {
                let mut candidates: Vec<Binding> = replacements.to_vec();
                candidates.push(old.clone()); // identical value
                for new in &candidates {
                    let mut km = original.clone();
                    km.set_binding(li, bi, new)
                        .unwrap_or_else(|e| panic!("layer {li} binding {bi} -> {new}: {e}"));
                    let changed = changed_lines(FIXTURE, km.source());
                    if old.same_value(new) {
                        assert!(changed.is_empty(), "identical value changed the source");
                    } else {
                        assert_eq!(
                            changed,
                            [line_of(FIXTURE, old.span.start)],
                            "layer {li} binding {bi} -> {new}"
                        );
                    }
                    // Re-parsing the result gives the new binding and nothing else changed.
                    let reparsed = Keymap::parse(km.source()).unwrap();
                    let mut expected = base_values.clone();
                    expected[li][bi] = new.to_source();
                    assert_eq!(values(&reparsed), expected);
                    assert_eq!(values(&km), expected);
                    let span = km.layers()[li].bindings[bi].span.clone();
                    if !old.same_value(new) {
                        assert_eq!(&km.source()[span], new.to_source());
                    }
                }
            }
        }
    }

    #[test]
    fn same_length_edit_changes_only_the_token() {
        let mut km = fixture();
        let q = km.layers()[0].bindings.iter().position(|x| x.to_source() == "&kp Q").unwrap();
        let span = km.layers()[0].bindings[q].span.clone();
        km.set_binding(0, q, &b("&kp A")).unwrap();
        let mut expected = FIXTURE.to_string();
        expected.replace_range(span, "&kp A");
        assert_eq!(km.source(), expected);
    }

    fn following_columns(km: &Keymap, layer: usize, index: usize) -> Vec<usize> {
        let src = km.source();
        let bindings = &km.layers()[layer].bindings;
        let line = line_of(src, bindings[index].span.start);
        bindings[index + 1..]
            .iter()
            .filter(|x| line_of(src, x.span.start) == line)
            .map(|x| column(src, x.span.start))
            .collect()
    }

    #[test]
    fn longer_binding_keeps_following_columns_when_whitespace_allows() {
        let original = fixture();
        // `&kp TAB   &kp Q`: three spaces after TAB, two of them can be taken.
        let before = following_columns(&original, 0, 0);
        let mut km = original.clone();
        km.set_binding(0, 0, &b("&kp LC(T)")).unwrap();
        assert_eq!(following_columns(&km, 0, 0), before);
        let line = km.source().lines().find(|l| l.contains("LC(T)")).unwrap();
        assert!(line.starts_with("   &kp LC(T) &kp Q &kp W"), "{line:?}");

        // `&kp L   &kp SEMI`: `&kp L` -> `&kp F12` eats two of three spaces.
        let l = original.layers()[0].bindings.iter().position(|x| x.to_source() == "&kp L").unwrap();
        let before = following_columns(&original, 0, l);
        let mut km = original.clone();
        km.set_binding(0, l, &b("&kp F12")).unwrap();
        assert_eq!(following_columns(&km, 0, l), before);
        assert!(km.source().contains("&kp K     &kp F12 &kp SEMI &kp SQT\n"));

        // Lower layer `&bt BT_SEL 0 &bt BT_SEL 1`: only one space, so the rest shifts right.
        let mut km = original.clone();
        let before = following_columns(&original, 1, 13);
        km.set_binding(1, 13, &b("&bt BT_SEL 10")).unwrap();
        let after = following_columns(&km, 1, 13);
        assert_eq!(after[0], before[0] + 1);
        assert_eq!(changed_lines(FIXTURE, km.source()).len(), 1);
    }

    #[test]
    fn shorter_binding_is_padded() {
        let original = fixture();
        let before = following_columns(&original, 0, 12); // &kp LCTRL
        let mut km = original.clone();
        km.set_binding(0, 12, &b("&kp A")).unwrap();
        assert_eq!(following_columns(&km, 0, 12), before);
        assert!(km.source().contains("\n   &kp A     &kp A &kp S"));
    }

    #[test]
    fn trailing_binding_is_not_padded() {
        let mut km = fixture();
        // &kp BSPC ends the first row of the base layer.
        km.set_binding(0, 11, &b("&kp A")).unwrap();
        let line = km.source().lines().find(|l| l.contains("&kp P")).unwrap();
        assert!(line.ends_with("&kp P    &kp A"), "{line:?}");
        km.set_binding(0, 11, &b("&kp LC(LS(KP_MULTIPLY))")).unwrap();
        let line = km.source().lines().find(|l| l.contains("&kp P")).unwrap();
        assert!(line.ends_with("&kp P    &kp LC(LS(KP_MULTIPLY))"), "{line:?}");
    }

    #[test]
    fn tabs_are_preserved() {
        let mut km = fixture();
        // lower layer thumb row starts with a tab before &kp LGUI (index 36).
        assert_eq!(km.layers()[1].bindings[36].to_source(), "&kp LGUI");
        km.set_binding(1, 36, &b("&kp LC(LS(KP_MULTIPLY))")).unwrap();
        assert_eq!(km.source().matches('\t').count(), FIXTURE.matches('\t').count());
        assert_eq!(changed_lines(FIXTURE, km.source()).len(), 1);
    }

    #[test]
    fn sequential_edits_keep_spans_valid() {
        let mut km = fixture();
        for i in 0..42 {
            let new = if i % 2 == 0 { b("&kp LC(LS(T))") } else { b("&none") };
            km.set_binding(2, i, &new).unwrap();
        }
        for (i, x) in km.layers()[2].bindings.iter().enumerate() {
            let want = if i % 2 == 0 { "&kp LC(LS(T))" } else { "&none" };
            assert_eq!(&km.source()[x.span.clone()], want);
        }
        assert_eq!(km.source().lines().count(), FIXTURE.lines().count());
        assert_eq!(values(&km)[..2], values(&fixture())[..2]);
    }

    #[test]
    fn binding_parse_round_trips() {
        for text in [
            "&bt BT_SEL 0",
            "&trans",
            "&kp LC(LS(T))",
            "&kp A",
            "&mt LSHFT A",
            "&kp LC(LS(KP_MULTIPLY))",
            "&kp 0x1F",
            "&none",
            "&{/behaviors/foo} 1",
        ] {
            let bnd = Binding::parse(text).unwrap();
            assert_eq!(bnd.to_source(), text);
            assert_eq!(bnd.span, 0..0);
        }
        let bt = b("&bt BT_SEL 0");
        assert_eq!(bt.behavior, "&bt");
        assert_eq!(bt.params, ["BT_SEL", "0"]);
        let kp = b("  &kp LC(LS(T))  ");
        assert_eq!(kp.params, ["LC(LS(T))"]);
        assert_eq!(b("&kp   A").to_source(), "&kp A");
        assert_eq!(b("&kp (1)").params, ["(1)"]);
        assert!(b("&trans").params.is_empty());
    }

    #[test]
    fn binding_parse_errors() {
        for text in [
            "", "   ", "kp A", "&kp A>", "&kp A; &kp B", "&kp LC(", "&kp A\n&kp B", "&kp A /* x */",
            "&kp A // x", "&kp A &kp B", "&", "A &kp B",
            "&{/a}>; }; m { status = \"x\"; }; n { z = <1", "&{/a} }", "&{/a", "&kp {A}",
            // Built-in behaviors with too few parameters do not build.
            "&kp", "&mt", "&mt LSHFT", "&lt 1", "&mo", "&bt", "&bt BT_SEL", "&out", "&bl BL_SET",
        ] {
            assert!(Binding::parse(text).is_err(), "{text:?} should fail");
        }
    }

    #[test]
    fn binding_parse_names_missing_params() {
        let err = Binding::parse("&kp").unwrap_err().message;
        assert!(err.contains("`&kp` needs 1 more parameter: code"), "{err}");
        let err = Binding::parse("&mt LSHFT").unwrap_err().message;
        assert!(err.contains("needs 1 more parameter: code"), "{err}");
        let err = Binding::parse("&bt BT_SEL").unwrap_err().message;
        assert!(err.contains("needs 1 more parameter: index"), "{err}");
        // Commands without additional parameters, unknown commands and
        // unknown behaviors are not second-guessed.
        for text in [
            "&bt BT_CLR", "&bt BT_SEL 0", "&rgb_ug RGB_TOG", "&rgb_ug RGB_TOG_CMD 0", "&caps_word",
            "&hm LGUI A", "&foo",
        ] {
            assert!(Binding::parse(text).is_ok(), "{text:?} should parse");
        }
    }

    #[test]
    fn keymap_files_are_not_checked_for_missing_params() {
        // In a file, a parameter can come from a macro this parser does not
        // expand, so a short binding there still loads.
        let km = Keymap::parse(&wrap("&kp &bt BT_SEL &mt LSHFT")).unwrap();
        assert_eq!(km.layers()[0].bindings.len(), 3);
    }

    #[test]
    fn set_binding_errors_leave_source_unchanged() {
        let mut km = fixture();
        assert!(km.set_binding(3, 0, &b("&kp A")).is_err());
        assert!(km.set_binding(0, 42, &b("&kp A")).is_err());
        let bad = Binding { behavior: "&kp".into(), params: vec!["A B".into()], span: 0..0 };
        assert!(km.set_binding(0, 0, &bad).is_err());
        let bad = Binding { behavior: "kp".into(), params: vec!["A".into()], span: 0..0 };
        assert!(km.set_binding(0, 0, &bad).is_err());
        let bad = Binding { behavior: "&kp".into(), params: vec!["A>; };".into()], span: 0..0 };
        assert!(km.set_binding(0, 0, &bad).is_err());
        assert_eq!(km.source(), FIXTURE);
        assert_eq!(values(&km), values(&fixture()));
    }

    #[test]
    fn label_and_comments_between_bindings() {
        let src = "#include <behaviors.dtsi>\n\
/ {\n\
\tkeymap {\n\
\t\tcompatible = \"zmk,keymap\";\n\
\t\tlayer_a {\n\
\t\t\tlabel = \"Alpha\";\n\
\t\t\tbindings = <\n\
\t\t\t\t&kp LC(LS(T)) /* first */ &bt BT_SEL 0 // trailing\n\
\t\t\t\t/* own line */\n\
\t\t\t\t&kp /* inside */ B &trans\n\
\t\t\t\t&mt LSHFT A\n\
\t\t\t>;\n\
\t\t};\n\
\t\tnot_a_layer { status = \"reserved\"; };\n\
\t\tlayer_b { display-name = \"Shown\"; label = \"Hidden\"; bindings = <&kp A>, <&kp B &mo 1>; };\n\
\t\tlayer_c { bindings = <&none>; };\n\
\t};\n\
};\n";
        let mut km = Keymap::parse(src).unwrap();
        assert_eq!(km.source(), src);
        assert_eq!(km.layers().len(), 3);
        let a = &km.layers()[0];
        assert_eq!(a.node_name, "layer_a");
        assert_eq!(a.display_name.as_deref(), Some("Alpha"));
        let got: Vec<String> = a.bindings.iter().map(Binding::to_source).collect();
        assert_eq!(got, ["&kp LC(LS(T))", "&bt BT_SEL 0", "&kp B", "&trans", "&mt LSHFT A"]);
        assert_eq!(a.bindings[2].params, ["B"]);
        assert_eq!(km.layers()[1].display_name.as_deref(), Some("Shown"));
        assert_eq!(values(&km)[1], ["&kp A", "&kp B", "&mo 1"]);
        assert_eq!(km.layers()[2].display_name, None);
        assert_eq!(km.layers()[2].title(), "layer_c");

        // A comment after the binding keeps its column when the binding shrinks.
        km.set_binding(0, 0, &b("&kp T")).unwrap();
        assert!(km.source().contains("\t\t\t\t&kp T         /* first */ &bt BT_SEL 0 // trailing\n"));
        km.set_binding(0, 1, &b("&bt BT_CLR")).unwrap();
        // `&bt BT_SEL 0` is the last binding on its line: a comment is not a binding, so no padding.
        assert!(km.source().contains("/* first */ &bt BT_CLR // trailing\n"));
        // Editing a binding that has a comment inside it is refused.
        let before = km.source().to_string();
        assert!(km.set_binding(0, 2, &b("&kp C")).is_err());
        assert_eq!(km.source(), before);
        km.set_binding(1, 2, &b("&mo 2")).unwrap();
        assert!(km.source().contains("<&kp B &mo 2>;"));
        assert_eq!(changed_lines(src, km.source()).len(), 2); // two edits share a line
    }

    #[test]
    fn parse_errors() {
        let no_keymap = "/ { combos { compatible = \"zmk,combos\"; }; };";
        assert!(Keymap::parse(no_keymap).unwrap_err().message.contains("no keymap node"));
        for garbage in ["", "hello world }{ <<< &&&", "\u{0}\u{1}", "/ { keymap { compatible = \"zmk,keymap\";"] {
            assert!(Keymap::parse(garbage).is_err(), "{garbage:?}");
        }
        // Bindings made of preprocessor macros.
        let macro_bindings = "/ { keymap { compatible = \"zmk,keymap\"; l { bindings = <MAC &kp A>; }; }; };";
        let err = Keymap::parse(macro_bindings).unwrap_err();
        assert!(err.message.contains("preprocessor"), "{err}");
        let ifdef = "/ { keymap { compatible = \"zmk,keymap\"; l { bindings = <&kp A\n#ifdef X\n&kp B\n#endif\n>; }; }; };";
        assert!(Keymap::parse(ifdef).is_err());
        let string_bindings = "/ { keymap { compatible = \"zmk,keymap\"; l { bindings = \"x\"; }; }; };";
        assert!(Keymap::parse(string_bindings).is_err());
        // Errors outside the keymap node are tolerated.
        let outside = "ZMK_COMBO(esc, &kp ESC, 0 1)\n/ { keymap { compatible = \"zmk,keymap\"; l { bindings = <&kp A>; }; }; };";
        let km = Keymap::parse(outside).unwrap();
        assert_eq!(km.source(), outside);
        assert_eq!(values(&km), [["&kp A"]]);
    }

    #[test]
    fn errors_are_displayable() {
        let e = Keymap::parse("").unwrap_err();
        let boxed: Box<dyn std::error::Error> = Box::new(e.clone());
        assert_eq!(boxed.to_string(), e.message);
    }

    // ---- Regression tests for issues found by an independent tester ----

    /// A single-layer keymap whose bindings are the given lines.
    fn wrap(bindings: &str) -> String {
        format!(
            "/ {{\n    keymap {{\n        compatible = \"zmk,keymap\";\n        l0 {{\n            bindings = <\n{bindings}\n            >;\n        }};\n    }};\n}};\n"
        )
    }

    #[test]
    fn preproc_conditional_layer_is_an_error() {
        // Tester repro: `gaming` inside #ifdef used to vanish, shifting `nav` to index 1.
        let src = "/ {\n  keymap {\n    compatible = \"zmk,keymap\";\n    base { bindings = <&kp A &mo 2>; };\n#ifdef GAMING\n    gaming { bindings = <&kp W>; };\n#endif\n    nav { bindings = <&kp LEFT>; };\n  };\n};\n";
        let r = Keymap::parse(src);
        if let Ok(k) = &r {
            assert_eq!(k.layers().len(), 3, "layer inside #ifdef silently dropped");
        }
        let err = r.unwrap_err();
        assert!(err.message.contains("#ifdef GAMING"), "{err}");
        assert!(err.message.contains("line 5"), "{err}");

        let if_one = "/ { keymap { compatible = \"zmk,keymap\";\n#if 1\n l { bindings = <&kp A>; };\n#endif\n }; };";
        assert!(Keymap::parse(if_one).unwrap_err().message.contains("preprocessor"));
        let include = "/ { keymap { compatible = \"zmk,keymap\";\n l { bindings = <&kp A>; };\n#include \"extra_layers.dtsi\"\n }; };";
        assert!(Keymap::parse(include).is_err());
        let define = "/ { keymap { compatible = \"zmk,keymap\";\n#define X 1\n l { bindings = <&kp A>; };\n }; };";
        assert!(Keymap::parse(define).is_err());
        let delete = "/ { keymap { compatible = \"zmk,keymap\";\n l { bindings = <&kp A>; };\n /delete-node/ l;\n }; };";
        assert!(Keymap::parse(delete).is_err());
        // Inside a layer: #ifdef around `bindings` must not turn the layer into a non-layer.
        let in_layer = "/ { keymap { compatible = \"zmk,keymap\";\n a { bindings = <&kp A>; };\n b {\n#ifdef X\n bindings = <&kp B>;\n#endif\n };\n }; };";
        assert!(Keymap::parse(in_layer).is_err());
        // Preprocessor directives outside the keymap node stay fine, and so do labels.
        let ok = "#include <behaviors.dtsi>\n#define BASE 0\n/ {\n#ifdef X\n  foo { };\n#endif\n  keymap { compatible = \"zmk,keymap\";\n    base: base_layer { bindings = <&kp A &mo BASE>; };\n  };\n};\n";
        let km = Keymap::parse(ok).unwrap();
        assert_eq!(km.layers()[0].node_name, "base_layer");
        // Unit addresses are part of the node header, not its body.
        let addressed = "/ { keymap { compatible = \"zmk,keymap\"; l@0 { bindings = <&kp A>; }; }; };";
        assert_eq!(Keymap::parse(addressed).unwrap().layers()[0].node_name, "l");
        assert_eq!(values(&km), [["&kp A", "&mo BASE"]]);
    }

    #[test]
    fn macro_param_after_first_binding() {
        let src = format!("#define HM(k, h) &mt h k\n{}", wrap("   &kp A HM(B, LSHFT) &kp C"));
        let r = Keymap::parse(&src);
        assert!(r.is_err(), "{:?}", r.map(|k| k.layers()[0].bindings.iter().map(|b| b.to_source()).collect::<Vec<_>>()));
        assert!(r.unwrap_err().message.contains("HM"));
    }

    #[test]
    fn macro_row_after_first_binding() {
        let src = format!("#define ROW &kp B &kp C\n{}", wrap("   &kp A ROW &kp D"));
        let r = Keymap::parse(&src);
        assert!(r.is_err(), "{:?}", r.map(|k| k.layers()[0].bindings.iter().map(|b| b.to_source()).collect::<Vec<_>>()));
        assert!(r.unwrap_err().message.contains("ROW"));
    }

    #[test]
    fn macros_without_a_local_define_are_caught_by_arity() {
        // Macros from a header (no #define in this file): a built-in behavior
        // followed by more items than it takes.
        for row in ["   &kp A ROW &kp D", "   &kp A HM(B, LSHFT) &kp C", "   &trans XXX", "   &mo 1 2"] {
            let err = Keymap::parse(&wrap(row)).unwrap_err();
            assert!(err.message.contains("preprocessor macro"), "{row}: {err}");
        }
        // Behaviors defined in this file: their #binding-cells is used.
        let custom = "/ { behaviors { hm: homerow_mods { compatible = \"zmk,behavior-hold-tap\"; #binding-cells = <2>; }; };\n\
            keymap { compatible = \"zmk,keymap\"; l { bindings = <&hm LSHFT A EXTRA &kp B>; }; }; };";
        assert!(Keymap::parse(custom).is_err());
        let custom_ok = custom.replace(" EXTRA", "");
        assert_eq!(values(&Keymap::parse(&custom_ok).unwrap()), [["&hm LSHFT A", "&kp B"]]);
        // `#define ___ &trans` used after a custom behavior is caught by name.
        let underscores = "#define ___ &trans\n/ { keymap { compatible = \"zmk,keymap\"; l { bindings = <&custom X ___>; }; }; };";
        assert!(Keymap::parse(underscores).is_err());
        // Legitimate parameter shapes are still accepted.
        let ok = wrap("   &bt BT_SEL 0 &bt BT_DISC 1 &bt BT_CLR &rgb_ug RGB_COLOR_HSB(128,100,50) &mt LSHFT A &lt 1 SPACE\n   &custom 1 2 3 &kp LC(LS(T)) &out OUT_USB &trans &none");
        let km = Keymap::parse(&ok).unwrap();
        assert_eq!(km.layers()[0].bindings.len(), 11);
        assert_eq!(km.layers()[0].bindings[3].params, ["RGB_COLOR_HSB(128,100,50)"]);
        // A macro that does not expand to a binding is a fine parameter.
        let param_macro = format!("#define MEH LC(LS(LALT))\n{}", wrap("   &kp MEH &kp A"));
        assert_eq!(values(&Keymap::parse(&param_macro).unwrap()), [["&kp MEH", "&kp A"]]);
        // set_binding refuses to introduce such a binding and leaves the source unchanged.
        let mut km = Keymap::parse(&wrap("   &kp A &kp B")).unwrap();
        let bad = Binding { behavior: "&kp".into(), params: vec!["A".into(), "B".into()], span: 0..0 };
        assert!(km.set_binding(0, 0, &bad).is_err());
        assert_eq!(km.source(), wrap("   &kp A &kp B"));
    }

    #[test]
    fn trailing_binding_before_line_comment_not_padded() {
        let src = wrap("   &kp A &kp LCTRL // ctrl\n   &kp C");
        let mut km = Keymap::parse(&src).unwrap();
        km.set_binding(0, 1, &Binding::parse("&kp X").unwrap()).unwrap();
        let line = km.source().lines().find(|l| l.contains("// ctrl")).unwrap();
        assert_eq!(line, "   &kp A &kp X // ctrl");
        // Longer: no whitespace is eaten either; the comment moves right.
        km.set_binding(0, 1, &b("&kp LC(LS(KP_MULTIPLY))")).unwrap();
        let line = km.source().lines().find(|l| l.contains("// ctrl")).unwrap();
        assert_eq!(line, "   &kp A &kp LC(LS(KP_MULTIPLY)) // ctrl");
        assert_eq!(changed_lines(&src, km.source()).len(), 1);
        // A binding followed by a comment and then another binding is still padded.
        let src = wrap("   &kp LCTRL /* c */ &kp B");
        let mut km = Keymap::parse(&src).unwrap();
        km.set_binding(0, 0, &b("&kp X")).unwrap();
        assert!(km.source().contains("   &kp X     /* c */ &kp B\n"));
    }
    // ---- Regression tests for the second round of tester findings ----

    fn nested(n: usize) -> String {
        let mut s = String::from("/ { ");
        for i in 0..n {
            s.push_str(&format!("n{i} {{ "));
        }
        for _ in 0..n {
            s.push_str("}; ");
        }
        s.push_str("};");
        s
    }

    #[test]
    fn deep_nesting_keymap_parse() {
        // Tester repro: the recursive keymap search overflowed the stack and aborted.
        let s = nested(20000);
        let ok = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(move || {
                assert!(Keymap::parse(&s).is_err());
            })
            .unwrap()
            .join()
            .is_ok();
        assert!(ok);
    }

    #[test]
    fn deep_nesting_on_the_default_test_stack() {
        const N: usize = 100_000;
        // No keymap node at all.
        let err = Keymap::parse(&nested(N)).unwrap_err();
        assert!(err.message.contains("no keymap node"), "{err}");
        // Unclosed nesting: the syntax error search starts at the root.
        let mut unclosed = String::from("/ { ");
        for i in 0..N {
            unclosed.push_str(&format!("n{i} {{ "));
        }
        assert!(Keymap::parse(&unclosed).is_err());
        // A keymap at the bottom of deep nesting is still found.
        let mut deep_keymap = String::from("/ { ");
        for i in 0..N {
            deep_keymap.push_str(&format!("n{i} {{ "));
        }
        deep_keymap.push_str("keymap { compatible = \"zmk,keymap\"; l { bindings = <&kp A>; }; }; ");
        for _ in 0..N {
            deep_keymap.push_str("}; ");
        }
        deep_keymap.push_str("};");
        let km = Keymap::parse(&deep_keymap).unwrap();
        assert_eq!(values(&km), [["&kp A"]]);
        // A deep syntax error inside the keymap node.
        let mut deep_error = String::from("/ { keymap { compatible = \"zmk,keymap\"; l { bindings = <&kp A>; }; ");
        for i in 0..N {
            deep_error.push_str(&format!("n{i} {{ "));
        }
        deep_error.push_str("}; }; };");
        assert!(Keymap::parse(&deep_error).is_err());
    }

    #[test]
    fn deeply_nested_parameters_do_not_overflow() {
        const N: usize = 20_000;
        let balanced = format!("&kp {}A{}", "LC(".repeat(N), ")".repeat(N));
        let bnd = Binding::parse(&balanced).unwrap();
        assert_eq!(bnd.to_source(), balanced);
        let km = Keymap::parse(&wrap(&format!("   {balanced} &kp B"))).unwrap();
        assert_eq!(km.layers()[0].bindings.len(), 2);
        let unbalanced = format!("&kp {}A{}", "LC(".repeat(N), ")".repeat(N - 1));
        assert!(Binding::parse(&unbalanced).is_err());
        assert!(Keymap::parse(&wrap(&format!("   {unbalanced} &kp B"))).is_err());
    }

    #[test]
    fn rgb_ug_explicit_cmd_form() {
        let src = "/ { keymap { compatible = \"zmk,keymap\"; l { bindings = <&rgb_ug RGB_TOG_CMD 0 &rgb_ug RGB_COLOR_HSB_CMD RGB_COLOR_HSB_VAL(128,100,100) &kp A>; }; }; };";
        let r = Keymap::parse(src);
        assert!(r.is_ok(), "{}", r.unwrap_err());
        assert_eq!(
            values(&r.unwrap()),
            [["&rgb_ug RGB_TOG_CMD 0", "&rgb_ug RGB_COLOR_HSB_CMD RGB_COLOR_HSB_VAL(128,100,100)", "&kp A"]]
        );
        // The common one-parameter forms still work, and a third item is still caught.
        let common = wrap("   &rgb_ug RGB_TOG &rgb_ug RGB_COLOR_HSB(128,100,100) &kp A");
        assert_eq!(Keymap::parse(&common).unwrap().layers()[0].bindings.len(), 3);
        let err = Keymap::parse(&wrap("   &rgb_ug RGB_TOG_CMD 0 EXTRA")).unwrap_err();
        assert!(err.message.contains("preprocessor macro"), "{err}");
    }

    #[test]
    fn rgb_ug_binding_parse_cmd_form() {
        let r = Binding::parse("&rgb_ug RGB_TOG_CMD 0");
        assert!(r.is_ok(), "{}", r.unwrap_err());
        assert_eq!(r.unwrap().params, ["RGB_TOG_CMD", "0"]);
        // set_binding accepts it too.
        let mut km = Keymap::parse(&wrap("   &kp A &kp B")).unwrap();
        km.set_binding(0, 0, &b("&rgb_ug RGB_TOG_CMD 0")).unwrap();
        assert_eq!(values(&km), [["&rgb_ug RGB_TOG_CMD 0", "&kp B"]]);
    }

    #[test]
    fn binding_parse_error_message_refers_to_user_input() {
        let e = Binding::parse("&kp A B").unwrap_err();
        assert!(!e.message.contains("column 57") && !e.message.contains("layer `l`"), "{}", e.message);
        assert!(e.message.contains("`&kp` at column 1 takes at most 1 parameter, but `B` follows it"), "{}", e.message);
        assert!(!e.message.contains("preprocessor"), "{}", e.message);

        // No message mentions the wrapper document, and any column lies inside the input.
        for text in [
            "&kp A B", "&kp A>", "&kp A; &kp B", "&kp LC(", "&kp A)", "&kp A\n&kp B", "&kp A /* x */",
            "&kp A // x", "&kp A &kp B", "&", "A &kp B", "&{/a}>; }; m { status = \"x\"; }; n { z = <1",
            "&{/a} }", "&{/a", "&kp {A}", "&trans X", "&mo 1 2", "&kp A,", "&kp \"x\"", "&kp A @",
        ] {
            let m = Binding::parse(text).unwrap_err().message;
            for leak in ["layer `", "keymap node", "line ", "zmk,keymap", "bindings ="] {
                assert!(!m.contains(leak), "{text:?}: {m}");
            }
            if let Some(i) = m.find(" at column ") {
                let col: usize = m[i + 11..].split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
                assert!(col >= 1 && col <= text.trim().chars().count(), "{text:?}: {m}");
            }
        }
        // In a keymap file the location and the macro hint are still given.
        let err = Keymap::parse(&wrap("   &kp A B")).unwrap_err();
        assert!(err.message.contains("layer `l0`") && err.message.contains("line 6, column 4"), "{err}");
        assert!(err.message.contains("preprocessor macro"), "{err}");
    }
}

#[cfg(test)]
mod configuration_tests;
