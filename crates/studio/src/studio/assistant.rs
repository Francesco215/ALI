use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use gpui_kit::Context;
use serde_json::{Value, json};

use super::{Studio, UndoEntry};
use crate::agent::ToolCall;
use zmk_core::keymap::Binding;

impl Studio {
    fn assistant_revision(&self) -> String {
        let mut hash = DefaultHasher::new();
        self.path.hash(&mut hash);
        self.keymap.source().hash(&mut hash);
        self.layout.name.hash(&mut hash);
        for key in &self.layout.keys {
            key.label.hash(&mut hash);
            [key.x, key.y, key.w, key.h, key.r, key.rx, key.ry].map(f32::to_bits).hash(&mut hash);
        }
        format!("{:016x}", hash.finish())
    }

    pub(crate) fn assistant_tool(&mut self, call: ToolCall, cx: &mut Context<Self>) -> Result<Value, String> {
        let revision = self.assistant_revision();
        let apply = matches!(call, ToolCall::Apply(_));
        let batch = match call {
            ToolCall::Read => {
                let layers: Vec<_> = self.keymap.layers().iter().enumerate().map(|(index, layer)| {
                    json!({
                        "index": index,
                        "name": layer.title(),
                        "bindings": layer.bindings.iter().map(Binding::to_source).collect::<Vec<_>>(),
                    })
                }).collect();
                let keys: Vec<_> = self.layout.keys.iter().enumerate().map(|(index, key)| {
                    json!({
                        "index": index, "label": key.label,
                        "x": key.x, "y": key.y, "width": key.w, "height": key.h,
                        "rotation": key.r, "rotation_x": key.rx, "rotation_y": key.ry,
                    })
                }).collect();
                return Ok(json!({
                    "keyboard": self.keyboard_name, "file": self.path.to_string_lossy(), "revision": revision,
                    "layout": self.layout.name, "keys": keys, "layers": layers,
                    "unsaved_changes": self.dirty(),
                }));
            }
            ToolCall::Preview(batch) | ToolCall::Apply(batch) => batch,
        };
        if batch.revision != revision {
            return Err("The open keyboard changed. Read the keymap again before editing.".into());
        }
        if batch.changes.is_empty() {
            return Err("Supply at least one key change.".into());
        }

        let mut draft = self.keymap.clone();
        let mut changes = BTreeMap::new();
        for change in batch.changes {
            let position = (change.layer, change.key);
            if changes.contains_key(&position) {
                return Err(format!("Layer {} key {} appears more than once.", change.layer, change.key));
            }
            let binding = Binding::parse(&change.binding).map_err(|error| error.message)?;
            let previous = self.keymap.binding(change.layer, change.key).ok_or_else(|| {
                format!("Layer {} key {} does not exist.", change.layer, change.key)
            })?;
            draft.set_binding(change.layer, change.key, &binding).map_err(|error| error.message)?;
            changes.insert(position, json!({
                "layer": change.layer, "key": change.key,
                "before": previous.to_source(), "after": binding.to_source(),
            }));
        }
        let changed = draft.source() != self.keymap.source();
        if apply && changed {
            if self.editor.is_some() || self.capturing {
                return Err("Finish editing the selected key in ALI, then try again.".into());
            }
            self.undo.push(UndoEntry { source: self.keymap.source().to_owned(), layer: self.layer, key: None });
            self.keymap = draft;
            if let Some(tour) = &mut self.tour {
                tour.edited = true;
            }
            self.say("Assistant changed the keymap. Review it and save when ready.".into(), cx);
        }
        Ok(json!({
            "applied": apply && changed,
            "changes": changes.into_values().collect::<Vec<_>>(),
            "revision": if apply && changed { self.assistant_revision() } else { revision },
            "unsaved_changes": self.dirty()
        }))
    }
}
