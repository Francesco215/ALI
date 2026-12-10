//! Save what ZMK Studio exposes as a local, editable copy.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::json;
use zmk_firmware::studio::{Binding, Snapshot};

use crate::settings::{self, LayoutChoice, Settings};

pub(super) fn save(snapshot: Snapshot) -> Result<PathBuf, String> {
    let mut source = String::from("// Imported from a keyboard. Device-specific behaviors may need their original config.\n/ {\n    keymap {\n        compatible = \"zmk,keymap\";\n");
    let active_layers: Vec<_> = snapshot.layers.iter().filter(|layer| !layer.bindings.is_empty()).collect();
    let layer_indices: BTreeMap<_, _> = active_layers.iter().enumerate().map(|(index, layer)| (layer.id, index as u32)).collect();
    for (index, layer) in active_layers.into_iter().enumerate() {
        let title = layer.name.chars().filter(|c| !c.is_control() && !matches!(c, '"' | '\\')).take(32).collect::<String>();
        let title = if title.trim().is_empty() { format!("Layer {index}") } else { title };
        let _ = write!(source, "        layer_{index} {{\n            display-name = \"{title}\";\n            bindings = <\n");
        for row in layer.bindings.chunks(8) {
            source.push_str("                ");
            source.push_str(&row.iter().map(|binding| binding_text(binding, &snapshot, &layer_indices)).collect::<Vec<_>>().join("  "));
            source.push('\n');
        }
        source.push_str("            >;\n        };\n");
    }
    source.push_str("    };\n};\n");
    let keymap = zmk_core::keymap::Keymap::parse(&source).map_err(|error| error.message)?;
    let root = settings::config_dir().join("imported-keymaps");
    let save_error = |error| format!("Couldn't save a local copy of the keymap: {error}");
    std::fs::create_dir_all(&root).map_err(save_error)?;
    let folder = tempfile::Builder::new().prefix("keyboard-").tempdir_in(root).map_err(save_error)?;
    let name: String = snapshot.name.chars().take(64).map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let name = name.trim_matches('-');
    let file = if name.is_empty() { "keyboard" } else { name };
    let path = folder.path().join(format!("{file}.keymap"));
    std::fs::write(&path, source).map_err(save_error)?;
    let mut chosen_layout = None;
    if let Some(layout) = snapshot.layout.filter(|layout| layout.keys.len() == keymap.layers()[0].bindings.len()) {
        let unit = |v| v as f64 / 100.0;
        let keys: Vec<_> = layout.keys.iter().map(|k| json!({
            "w": unit(k.width), "h": unit(k.height), "x": unit(k.x), "y": unit(k.y),
            "r": unit(k.rotation), "rx": unit(k.origin_x), "ry": unit(k.origin_y),
        })).collect();
        let file = folder.path().join("layout.json");
        std::fs::write(&file, json!({"layouts": {"Device": {"layout": keys}}}).to_string()).map_err(save_error)?;
        chosen_layout = Some(file);
    }
    let path = path.canonicalize().map_err(save_error)?;
    let _ = folder.keep();
    if let Some(file) = chosen_layout {
        Settings::update(|settings| { settings.layouts.insert(path.clone(), LayoutChoice::File(file)); });
    }
    Ok(path)
}

pub(crate) fn binding_text(binding: &Binding, snapshot: &Snapshot, layer_indices: &BTreeMap<u32, u32>) -> String {
    let behavior = snapshot.behaviors.get(&binding.behavior_id).map(|s| s.to_ascii_lowercase());
    let (label, cells) = match behavior.as_deref() {
        Some("key press") => return format!("&kp {}", keycode(binding.param1)),
        Some("transparent") => ("trans", 0),
        Some("none" | "no operation") => ("none", 0),
        Some("momentary layer") => ("mo", 1),
        Some("toggle layer") => ("tog", 1),
        Some("to layer") => ("to", 1),
        _ if binding.behavior_id < 0 => ("none", 0),
        _ => return format!("&device_behavior_{} {} {}", binding.behavior_id, binding.param1, binding.param2),
    };
    if cells == 0 {
        format!("&{label}")
    } else {
        format!("&{label} {}", layer_indices.get(&binding.param1).copied().unwrap_or(binding.param1))
    }
}

pub(crate) fn keycode(value: u32) -> String {
    let modifiers = value >> 24;
    if modifiers != 0 {
        let usage = value & 0x00ff_ffff;
        if modifiers == 2 || modifiers == 32 {
            let symbol = match usage {
                0x07001e..=0x070027 => Some(["EXCL", "AT", "HASH", "DLLR", "PRCNT", "CARET", "AMPS", "STAR",
                    "LPAR", "RPAR"][(usage - 0x07001e) as usize]),
                0x07002d..=0x070038 => Some(["UNDER", "PLUS", "LBRC", "RBRC", "PIPE", "NUHS", "COLON", "DQT",
                    "TILDE", "LT", "GT", "QMARK"][(usage - 0x07002d) as usize]),
                _ => None,
            };
            if let Some(symbol) = symbol { return symbol.into() }
        }
        return ["LC", "LS", "LA", "LG", "RC", "RS", "RA", "RG"].into_iter().enumerate()
            .filter(|(index, _)| modifiers & (1 << index) != 0)
            .fold(keycode(usage), |key, (_, modifier)| format!("{modifier}({key})"));
    }
    match value {
        0x070004..=0x07001d => char::from(b'A' + (value - 0x070004) as u8).to_string(),
        0x07001e..=0x070026 => format!("N{}", value - 0x07001e + 1),
        0x070027 => "N0".into(),
        0x070028 => "RET".into(),
        0x070029 => "ESC".into(),
        0x07002a => "BSPC".into(),
        0x07002b => "TAB".into(),
        0x07002c => "SPACE".into(),
        0x07002d..=0x070038 => ["MINUS", "EQUAL", "LBKT", "RBKT", "BSLH", "NUHS", "SEMI", "SQT",
            "GRAVE", "COMMA", "DOT", "SLASH"][(value - 0x07002d) as usize].into(),
        0x070039 => "CAPS".into(),
        0x07003a..=0x070045 => format!("F{}", value - 0x07003a + 1),
        0x070049..=0x070052 => ["INS", "HOME", "PG_UP", "DEL", "END", "PG_DN", "RIGHT", "LEFT", "DOWN", "UP"]
            [(value - 0x070049) as usize].into(),
        0x070054..=0x070058 => ["KP_SLASH", "KP_MULTIPLY", "KP_MINUS", "KP_PLUS", "KP_ENTER"]
            [(value - 0x070054) as usize].into(),
        0x070059..=0x070061 => format!("KP_N{}", value - 0x070059 + 1),
        0x070062 => "KP_N0".into(),
        0x070063 => "KP_DOT".into(),
        0x070068..=0x070073 => format!("F{}", value - 0x070068 + 13),
        0x0700e0..=0x0700e7 => ["LCTRL", "LSHFT", "LALT", "LGUI", "RCTRL", "RSHFT", "RALT", "RGUI"]
            [(value - 0x0700e0) as usize].into(),
        _ => format!("0x{value:x}"),
    }
}
