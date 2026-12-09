//! MCP over standard input and output. Tool calls use the live editor.

use std::io::{self, BufRead, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{SERVER, bridge};

#[derive(Debug, Deserialize, Serialize)]
pub(crate) enum ToolCall {
    Read,
    Preview(ChangeBatch),
    Apply(ChangeBatch),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub(crate) struct ChangeBatch {
    pub revision: String,
    pub changes: Vec<BindingChange>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub(crate) struct BindingChange {
    pub layer: usize,
    pub key: usize,
    pub binding: String,
}

pub(crate) fn run(socket: &Path) -> io::Result<()> {
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let response = match serde_json::from_str::<Value>(&line?) {
            Ok(request) => respond(socket, &request),
            Err(_) => Some(error(Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

fn respond(socket: &Path, request: &Value) -> Option<Value> {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = request["method"].as_str().filter(|_| request["jsonrpc"] == "2.0") else {
        return Some(error(id, -32600, "Invalid Request"));
    };
    if request.get("id").is_none() {
        return None;
    }
    let params = &request["params"];
    let result = match method {
        "initialize" => {
            const VERSION: &str = "2025-11-25";
            let version = match params["protocolVersion"].as_str() {
                Some(version @ ("2024-11-05" | "2025-03-26" | "2025-06-18")) => version,
                _ => VERSION,
            };
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": SERVER, "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Use these tools for the keyboard open in ALI. Read it first, preview changes, then apply the requested changes for the user to review and save in ALI."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let call = match params["name"].as_str() {
                Some("read_keymap") => Ok(ToolCall::Read),
                Some("preview_keymap_changes") => serde_json::from_value(params["arguments"].clone()).map(ToolCall::Preview),
                Some("apply_keymap_changes") => serde_json::from_value(params["arguments"].clone()).map(ToolCall::Apply),
                _ => return Some(error(id, -32602, "Unknown tool")),
            };
            let call = match call {
                Ok(call) => call,
                Err(err) => return Some(error(id, -32602, &err.to_string())),
            };
            match bridge::call(socket, call) {
                Ok(value) => json!({
                    "content": [{ "type": "text", "text": value.to_string() }],
                    "structuredContent": value
                }),
                Err(message) => json!({
                    "isError": true,
                    "content": [{ "type": "text", "text": message }]
                }),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tools() -> [Value; 3] {
    let changes = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["revision", "changes"],
        "properties": {
            "revision": { "type": "string", "description": "Revision from read_keymap." },
            "changes": {
                "type": "array", "minItems": 1,
                "items": {
                    "type": "object", "additionalProperties": false,
                    "required": ["layer", "key", "binding"],
                    "properties": {
                        "layer": { "type": "integer", "minimum": 0 },
                        "key": { "type": "integer", "minimum": 0 },
                        "binding": { "type": "string", "description": "ZMK binding such as &kp ESC." }
                    }
                }
            }
        }
    });
    [
        json!({
            "name": "read_keymap",
            "description": "Read the open keyboard's physical layout and layers, including unsaved edits. Key and layer indices start at zero.",
            "inputSchema": { "type": "object", "additionalProperties": false },
            "annotations": { "readOnlyHint": true }
        }),
        json!({
            "name": "preview_keymap_changes",
            "description": "Validate binding changes against the open keyboard and show the before and after values.",
            "inputSchema": changes,
            "annotations": { "readOnlyHint": true }
        }),
        json!({
            "name": "apply_keymap_changes",
            "description": "Put binding changes into the open editor as one undoable edit for the user to review and save.",
            "inputSchema": changes,
            "annotations": { "destructiveHint": false, "idempotentHint": true }
        }),
    ]
}
