//! `--debug-state <file.json>`: a machine-readable snapshot of the UI,
//! rewritten (tmp + rename) at the end of every frame in which it changed.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use gpui_kit::*;
use serde_json::{Value, json};
use zmk_core::layout::PhysicalLayout;

use crate::keyboard::{KeyLabel, KeyboardTransform};

/// The non-geometric part of the state, captured in `render`.
#[derive(Clone, Debug)]
pub struct UiSnapshot {
    pub layer: usize,
    pub selected: Option<usize>,
    pub focus: Option<&'static str>,
    /// "normal", "edit", "command", "find", "press a key" or "flash".
    pub mode: String,
    pub capturing: bool,
    pub query: String,
    pub results: Vec<String>,
    pub highlighted: usize,
    pub dirty: bool,
    pub status: String,
    pub history_open: bool,
    pub firmware: Value,
    pub assistant: Value,
}

pub struct DebugStateWriter {
    path: PathBuf,
    last: RefCell<String>,
    /// Set after the first failed write, so the error is reported once and
    /// not on every frame.
    failed: Cell<bool>,
}

impl DebugStateWriter {
    pub fn new(path: PathBuf) -> Self {
        DebugStateWriter { path, last: RefCell::new(String::new()), failed: Cell::new(false) }
    }

    /// Build the JSON for this frame and write it if it differs from the last write.
    pub fn update(
        &self,
        window_bounds: Bounds<Pixels>,
        snapshot: &UiSnapshot,
        layout: &PhysicalLayout,
        labels: &[KeyLabel],
        bindings: &[String],
        transform: &KeyboardTransform,
    ) {
        let point = |p: (f32, f32)| {
            let (x, y) = transform.to_px(p);
            json!([round(x), round(y)])
        };
        let keys: Vec<Value> = layout
            .keys
            .iter()
            .enumerate()
            .map(|(i, key)| {
                json!({
                    "index": i,
                    "label": labels.get(i).map(KeyLabel::text).unwrap_or_default(),
                    "binding": bindings.get(i).cloned().unwrap_or_default(),
                    "center": point(key.center()),
                    "corners": key.corners().iter().map(|c| point(*c)).collect::<Vec<_>>(),
                })
            })
            .collect();
        let state = json!({
            "screen": "studio",
            "layer": snapshot.layer,
            "selected": snapshot.selected,
            "focus": snapshot.focus,
            "mode": snapshot.mode,
            "capturing": snapshot.capturing,
            "query": snapshot.query,
            "results": snapshot.results,
            "highlighted": snapshot.highlighted,
            "dirty": snapshot.dirty,
            "status": snapshot.status,
            "history_open": snapshot.history_open,
            "firmware": snapshot.firmware,
            "assistant": snapshot.assistant,
            "keys": keys,
        });
        self.write_value(window_bounds, state);
    }

    /// Write `state` (a JSON object) with the window's bounds added, if it
    /// differs from the last write.
    pub fn write_value(&self, window_bounds: Bounds<Pixels>, mut state: Value) {
        if let Some(map) = state.as_object_mut() {
            map.insert(
                "window".into(),
                json!({
                    "x": round(window_bounds.origin.x.as_f32()),
                    "y": round(window_bounds.origin.y.as_f32()),
                    "width": round(window_bounds.size.width.as_f32()),
                    "height": round(window_bounds.size.height.as_f32()),
                }),
            );
        }
        let text = serde_json::to_string_pretty(&state).unwrap_or_default();
        if *self.last.borrow() == text {
            return;
        }
        match write_atomic(&self.path, text.as_bytes()) {
            Ok(()) => {
                *self.last.borrow_mut() = text;
                if self.failed.replace(false) {
                    eprintln!("debug state {} is written again", self.path.display());
                }
            }
            Err(err) => {
                if !self.failed.replace(true) {
                    eprintln!("could not write debug state {}: {err}", self.path.display());
                }
            }
        }
    }
}

fn round(v: f32) -> f64 {
    (v as f64 * 100.0).round() / 100.0
}

/// Write `<path>.tmp`, then rename it over `path`.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, path)
}
