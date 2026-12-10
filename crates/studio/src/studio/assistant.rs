use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use gpui_kit::{App, Context, Window};
use serde_json::{Value, json};

use super::{Studio, UndoEntry};
use crate::agent::ToolCall;
use zmk_core::keymap::{Binding, Definition, DefinitionKind, Value as FieldValue};

pub(super) fn definition_context(definition: &Definition) -> Value {
    let fields = definition.fields().map(|(field, value)| {
        let value = match value {
            FieldValue::Cells(cells) => json!(cells),
            FieldValue::Bindings(bindings) => json!(bindings.iter().map(Binding::to_source).collect::<Vec<_>>()),
            FieldValue::Text(text) => json!(text),
            FieldValue::Flag => json!(true),
            FieldValue::Unsupported => json!({ "editable": false }),
        };
        (field.name().into(), value)
    }).collect::<serde_json::Map<_, _>>();
    json!({
        "kind": match definition.kind() {
            DefinitionKind::Combo => "combo",
            DefinitionKind::ConditionalLayer => "layer_rule",
            DefinitionKind::HoldTap => "hold_tap",
            DefinitionKind::Macro => "macro",
        },
        "id": definition.id(), "name": definition.name(), "label": definition.label(),
        "parameters": definition.parameters(), "fields": fields,
    })
}

impl Studio {
    pub(crate) fn assistant_context(&self, window: &Window, cx: &App) -> Value {
        let ui = self.ui_snapshot(window, cx);
        let transform = self.canvas_bounds.get().map(|bounds| {
            crate::keyboard::KeyboardTransform::fit(bounds, self.layout.drawing_bounds())
        });
        let point = |p| transform.as_ref().map(|transform| transform.to_px(p));
        let keys: Vec<_> = self.layout.keys.iter().zip(self.labels()).enumerate().map(|(index, (key, label))| json!({
            "index": index,
            "label": label.text(),
            "binding": self.keymap.binding(self.layer, index).map(Binding::to_source),
            "center": point(key.center()),
        })).collect();
        let knobs: Vec<_> = (0..self.knob_count()).map(|index| json!({
            "index": index, "label": self.knob_name(index),
            "center": self.layout.encoders.get(index).and_then(|encoder| point((encoder.x, encoder.y))),
            "actions": self.keymap.encoder_actions(self.layer, index).map(|actions| actions.map(|action| action.to_source())),
        })).collect();
        let history = self.history_open.then(|| json!({
            "selected": self.history_selected,
            "entries": self.history.iter().map(|row| row.commit()).map(|entry| json!({
                "commit": entry.short, "subject": entry.subject, "time": entry.time,
            })).collect::<Vec<_>>(),
            "diff": self.history_diff.iter().take(12).collect::<Vec<_>>(),
        }));
        json!({
            "screen": "studio", "keyboard": self.keyboard_name, "file": self.path,
            "keymap_revision": self.assistant_revision(),
            "layer": ui.layer, "layer_name": self.layer_name(), "layers": self.layer_names(),
            "selected": ui.selected, "keys": keys, "knobs": knobs,
            "focus": ui.focus, "mode": ui.mode, "capturing": ui.capturing,
            "query": ui.query, "results": ui.results, "highlighted": ui.highlighted,
            "key_draft": self.key_draft_context(cx),
            "settings_draft": self.configuration.as_ref().map(|editor| editor.assistant_context(self, window, cx)),
            "unsaved_changes": ui.dirty, "can_undo": !self.undo.is_empty(),
            "history": history, "history_open": ui.history_open,
            "git_operation": self.git_operation.as_ref().map(|operation| json!({
                "repository": self.repository, "operation": operation.operation(), "conflicted_files": operation.files(),
            })),
            "firmware": ui.firmware, "keyboard_connected": self.plugged,
            "auto_build": self.fw.auto_build, "auto_commit": self.fw.auto_commit,
            "tour_open": self.tour.is_some(), "assistant_setup": ui.assistant, "status": ui.status,
        })
    }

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
                let definitions: Vec<_> = self.keymap.definitions().iter().map(definition_context).collect();
                let encoder_bindings: Vec<_> = self.keymap.layers().iter().enumerate().map(|(index, _)| {
                    self.keymap.encoder_bindings(index).map(|bindings| bindings.iter().map(Binding::to_source).collect::<Vec<_>>())
                }).collect();
                return Ok(json!({
                    "keyboard": self.keyboard_name, "file": self.path.to_string_lossy(), "revision": revision,
                    "layout": self.layout.name, "keys": keys, "layers": layers,
                    "definitions": definitions, "encoder_bindings": encoder_bindings,
                    "unsaved_changes": self.dirty(),
                }));
            }
            ToolCall::Preview(batch) | ToolCall::Apply(batch) => batch,
            ToolCall::ReadApp | ToolCall::Interact(_) | ToolCall::ChoosePath(_) => {
                return Err("Use this tool with the ALI window.".into());
            }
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
            if self.editor.is_some() || self.configuration.is_some() || self.capturing {
                return Err("Finish or cancel the open edit in ALI, then try again.".into());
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
