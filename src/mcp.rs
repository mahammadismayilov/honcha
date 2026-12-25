use crate::model::{Note, Section, Store};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub(crate) fn sections_json(store: &Store) -> Vec<Value> {
    let mut totals: HashMap<Uuid, (usize, usize)> = HashMap::new();
    for note in &store.data.notes {
        let entry = totals.entry(note.section_id).or_insert((0, 0));
        entry.0 += 1;
        if !note.done {
            entry.1 += 1;
        }
    }
    store
        .data
        .sections
        .iter()
        .map(|s| {
            let (note_count, open_count) = totals.get(&s.id).copied().unwrap_or((0, 0));
            json!({
                "id": s.id.to_string(),
                "name": s.name,
                "active": s.id == store.data.settings.active_section,
                "note_count": note_count,
                "open_count": open_count,
            })
        })
        .collect()
}

pub(crate) fn note_json(store: &Store, note: &Note) -> Value {
    let section_name = store
        .data
        .sections
        .iter()
        .find(|s| s.id == note.section_id)
        .map(|s| s.name.as_str())
        .unwrap_or("");
    let attachments: Vec<Value> = note
        .attachments
        .iter()
        .map(|a| {
            let path = store
                .attachment_path(&a.id)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            json!({
                "id": a.id,
                "name": a.name,
                "size": a.size,
                "path": path,
            })
        })
        .collect();
    json!({
        "id": note.id.to_string(),
        "text": note.text,
        "source": note.source,
        "section_id": note.section_id.to_string(),
        "section_name": section_name,
        "done": note.done,
        "created_at": note.created_at,
        "attachments": attachments,
    })
}

pub(crate) fn note_matches_query(note: &Note, query_lower: &str) -> bool {
    note.text.to_lowercase().contains(query_lower)
        || note.source.to_lowercase().contains(query_lower)
        || note
            .attachments
            .iter()
            .any(|a| a.name.to_lowercase().contains(query_lower))
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "list_sections",
            "description": "List all OpenCopper sections with active flag and note counts.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "list_notes",
            "description": "List notes in OpenCopper, optionally filtered by section.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "section": {
                        "type": "string",
                        "description": "Section name (case-insensitive) or UUID."
                    },
                    "include_done": {
                        "type": "boolean",
                        "description": "Include completed notes (default false)."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 500,
                        "description": "Maximum number of notes to return (default 100, max 500)."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "search_notes",
            "description": "Search notes by text, source, or attachment name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Case-insensitive search text."
                    },
                    "include_done": {
                        "type": "boolean",
                        "description": "Include completed notes (default false)."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_note",
            "description": "Create a new note in OpenCopper.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "Note text content."
                    },
                    "section": {
                        "type": "string",
                        "description": "Target section name or UUID (defaults to active section)."
                    },
                    "source": {
                        "type": "string",
                        "description": "Source label for the note (default \"MCP\")."
                    }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        },
        {
            "name": "complete_note",
            "description": "Mark a note done or reopen it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "Note UUID or unique prefix (at least 6 characters)."
                    },
                    "done": {
                        "type": "boolean",
                        "description": "Target completion state (default true)."
                    }
                },
                "required": ["id"],
                "additionalProperties": false
            }
        },
        {
            "name": "move_note",
            "description": "Move a note to a section and optionally place it before another note.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "Note UUID or unique prefix (at least 6 characters)."
                    },
                    "section": {
                        "type": "string",
                        "description": "Target section name or UUID."
                    },
                    "before_id": {
                        "type": "string",
                        "description": "Optional note UUID or prefix in the target section to insert before."
                    }
                },
                "required": ["id", "section"],
                "additionalProperties": false
            }
        },
        {
            "name": "delete_note",
            "description": "Permanently delete a note.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "Note UUID or unique prefix (at least 6 characters)."
                    }
                },
                "required": ["id"],
                "additionalProperties": false
            }
        },
        {
            "name": "create_section",
            "description": "Create a new section and make it active.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Section name."
                    }
                },
                "required": ["name"],
                "additionalProperties": false
            }
        }
    ])
}

fn jsonrpc_ok(id: Value, result: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
    .to_string()
}

fn jsonrpc_err(id: Value, code: i64, message: impl Into<String>) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
    .to_string()
}

fn tool_ok(value: Value) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": message.into() }],
        "isError": true,
    })
}

fn req_str<'a>(args: &'a serde_json::Map<String, Value>, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing or invalid string argument '{key}'"))
}

fn opt_str<'a>(args: &'a serde_json::Map<String, Value>, key: &str) -> Result<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => bail!("Argument '{key}' must be a string"),
    }
}

fn opt_bool(args: &serde_json::Map<String, Value>, key: &str, default: bool) -> Result<bool> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => bail!("Argument '{key}' must be a boolean"),
    }
}

fn opt_limit(args: &serde_json::Map<String, Value>, key: &str, default: usize) -> Result<usize> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("Argument '{key}' must be a positive integer"))?;
            ensure!(n >= 1, "Argument '{key}' must be a positive integer");
            Ok(n.min(500) as usize)
        }
    }
}

fn resolve_section_in_data(data: &crate::model::Data, name_or_id: &str) -> Option<Uuid> {
    let trimmed = name_or_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(id) = Uuid::parse_str(trimmed) {
        return data.sections.iter().find(|s| s.id == id).map(|s| s.id);
    }
    let needle = trimmed.to_lowercase();
    data.sections
        .iter()
        .find(|s| s.name.to_lowercase() == needle)
        .map(|s| s.id)
}

fn execute_tool(
    store: &mut Store,
    name: &str,
    args: &serde_json::Map<String, Value>,
) -> Result<Value> {
    store.reload_if_changed()?;
    match name {
        "list_sections" => Ok(Value::Array(sections_json(store))),
        "list_notes" => {
            let section_filter = match opt_str(args, "section")? {
                Some(sec) => {
                    let id = store
                        .resolve_section(sec)
                        .ok_or_else(|| anyhow::anyhow!("Section not found: {sec}"))?;
                    Some(id)
                }
                None => None,
            };
            let include_done = opt_bool(args, "include_done", false)?;
            let limit = opt_limit(args, "limit", 100)?;
            let notes: Vec<Value> = store
                .data
                .notes
                .iter()
                .filter(|n| include_done || !n.done)
                .filter(|n| section_filter.is_none_or(|sid| n.section_id == sid))
                .take(limit)
                .map(|n| note_json(store, n))
                .collect();
            Ok(Value::Array(notes))
        }
        "search_notes" => {
            let query = req_str(args, "query")?.trim();
            ensure!(!query.is_empty(), "Search query must not be empty");
            let include_done = opt_bool(args, "include_done", false)?;
            let needle = query.to_lowercase();
            let notes: Vec<Value> = store
                .data
                .notes
                .iter()
                .filter(|n| include_done || !n.done)
                .filter(|n| note_matches_query(n, &needle))
                .map(|n| note_json(store, n))
                .collect();
            Ok(Value::Array(notes))
        }
        "add_note" => {
            let text = req_str(args, "text")?.trim();
            ensure!(!text.is_empty(), "Note text must not be empty");
            let section_arg = opt_str(args, "section")?.map(str::to_owned);
            let source = opt_str(args, "source")?.unwrap_or("MCP").to_owned();
            let id = Uuid::new_v4();
            let mut created_section = Uuid::nil();
            store.change(|d| {
                let target_section = match section_arg.as_deref() {
                    Some(sec) => resolve_section_in_data(d, sec)
                        .ok_or_else(|| anyhow::anyhow!("Section not found: {sec}"))?,
                    None => d.settings.active_section,
                };
                created_section = target_section;
                d.notes.push(Note {
                    id,
                    section_id: target_section,
                    text: text.to_owned(),
                    done: false,
                    source,
                    created_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
                    attachments: vec![],
                });
                Ok(())
            })?;
            Ok(json!({
                "id": id.to_string(),
                "section_id": created_section.to_string(),
            }))
        }
        "complete_note" => {
            let id_str = req_str(args, "id")?;
            let done = opt_bool(args, "done", true)?;
            let id = store.resolve_note(id_str)?;
            store.set_done(id, done)?;
            Ok(json!({
                "id": id.to_string(),
                "done": done,
            }))
        }
        "move_note" => {
            let id_str = req_str(args, "id")?;
            let section_str = req_str(args, "section")?;
            let before_str = opt_str(args, "before_id")?;
            let note_id = store.resolve_note(id_str)?;
            let section_id = store
                .resolve_section(section_str)
                .ok_or_else(|| anyhow::anyhow!("Section not found: {section_str}"))?;
            let before_id = match before_str {
                Some(b) => Some(store.resolve_note(b)?),
                None => None,
            };
            store.move_note(note_id, section_id, before_id)?;
            Ok(json!({
                "id": note_id.to_string(),
                "section_id": section_id.to_string(),
                "before_id": before_id.map(|id| id.to_string()),
            }))
        }
        "delete_note" => {
            let id_str = req_str(args, "id")?;
            let id = store.resolve_note(id_str)?;
            store.delete_note(id)?;
            Ok(json!({
                "id": id.to_string(),
                "deleted": true,
            }))
        }
        "create_section" => {
            let name = req_str(args, "name")?.trim();
            ensure!(!name.is_empty(), "Enter a section name");
            let id = Uuid::new_v4();
            store.change(|d| {
                d.sections.push(Section {
                    id,
                    name: name.to_owned(),
                });
                d.settings.active_section = id;
                Ok(())
            })?;
            Ok(json!({
                "id": id.to_string(),
                "name": name,
            }))
        }
        _ => bail!("Unknown tool: {name}"),
    }
}

fn is_known_tool(name: &str) -> bool {
    matches!(
        name,
        "list_sections"
            | "list_notes"
            | "search_notes"
            | "add_note"
            | "complete_note"
            | "move_note"
            | "delete_note"
            | "create_section"
    )
}

/// Handles a single newline-delimited JSON-RPC 2.0 MCP message.
/// Returns `None` for notifications or blank lines.
pub fn handle_message(store: &mut Store, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let msg: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(err) => {
            return Some(jsonrpc_err(
                Value::Null,
                -32700,
                format!("Parse error: {err}"),
            ));
        }
    };
    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_err(Value::Null, -32600, "Invalid Request"));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return id.map(|req_id| jsonrpc_err(req_id, -32600, "Missing or invalid method"));
    };

    if method == "notifications/initialized"
        || (id.is_none() && method.starts_with("notifications/"))
    {
        return None;
    }
    // Any other notification without an id gets no reply per JSON-RPC 2.0.
    let req_id = id?;

    match method {
        "initialize" => Some(jsonrpc_ok(
            req_id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "opencopper",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )),
        "ping" => Some(jsonrpc_ok(req_id, json!({}))),
        "tools/list" => Some(jsonrpc_ok(
            req_id,
            json!({
                "tools": tool_definitions(),
            }),
        )),
        "tools/call" => {
            let Some(params) = obj.get("params").and_then(Value::as_object) else {
                return Some(jsonrpc_err(req_id, -32602, "Missing params object"));
            };
            let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
                return Some(jsonrpc_err(req_id, -32602, "Missing tool name"));
            };
            if !is_known_tool(tool_name) {
                return Some(jsonrpc_err(
                    req_id,
                    -32602,
                    format!("Unknown tool: {tool_name}"),
                ));
            }
            let empty = serde_json::Map::new();
            let args = match params.get("arguments") {
                None | Some(Value::Null) => &empty,
                Some(Value::Object(map)) => map,
                Some(_) => {
                    return Some(jsonrpc_err(
                        req_id,
                        -32602,
                        "Tool arguments must be an object",
                    ));
                }
            };
            let result = match execute_tool(store, tool_name, args) {
                Ok(val) => tool_ok(val),
                Err(err) => tool_err(err.to_string()),
            };
            Some(jsonrpc_ok(req_id, result))
        }
        _ => Some(jsonrpc_err(
            req_id,
            -32601,
            format!("Method not found: {method}"),
        )),
    }
}

const MAX_MCP_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Reads a single newline-delimited message up to `max_bytes`. If a line
/// exceeds `max_bytes`, drains the remainder of that line and returns
/// `Ok(Some(Err(...)))` so memory stays bounded.
fn read_bounded_line(
    reader: &mut impl BufRead,
    max_bytes: usize,
) -> io::Result<Option<std::result::Result<String, String>>> {
    let mut buf = Vec::new();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buf.is_empty() && !oversized {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let chunk = &available[..=pos];
            if !oversized && buf.len() + chunk.len() <= max_bytes {
                buf.extend_from_slice(chunk);
            } else {
                oversized = true;
            }
            let consumed = pos + 1;
            reader.consume(consumed);
            break;
        }
        let len = available.len();
        if !oversized && buf.len() + len <= max_bytes {
            buf.extend_from_slice(available);
        } else {
            oversized = true;
        }
        reader.consume(len);
    }
    if oversized {
        return Ok(Some(Err(format!("Message exceeds {max_bytes} byte limit"))));
    }
    match String::from_utf8(buf) {
        Ok(line) => Ok(Some(Ok(line))),
        Err(e) => Ok(Some(Err(format!("Invalid UTF-8 in message: {e}")))),
    }
}

/// Runs the local-first MCP JSON-RPC 2.0 server over stdin/stdout until EOF.
pub fn run_stdio(data_dir: PathBuf) -> Result<()> {
    let mut store = Store::open(data_dir).context("Could not open OpenCopper store")?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut reader = stdin.lock();
    while let Some(next) = read_bounded_line(&mut reader, MAX_MCP_LINE_BYTES)? {
        let response = match next {
            Ok(line) => handle_message(&mut store, &line),
            Err(msg) => Some(jsonrpc_err(Value::Null, -32700, msg)),
        };
        if let Some(response) = response {
            out.write_all(response.as_bytes())?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn temp_store() -> (TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        (dir, store)
    }

    fn call(store: &mut Store, req: Value) -> Value {
        let raw = handle_message(store, &req.to_string()).expect("expected response");
        serde_json::from_str(&raw).unwrap()
    }

    fn call_tool(store: &mut Store, name: &str, args: Value) -> Value {
        let resp = call(
            store,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": name,
                    "arguments": args,
                }
            }),
        );
        assert!(resp.get("error").is_none(), "unexpected error: {resp}");
        resp["result"].clone()
    }

    fn parse_tool_json(result: &Value) -> Value {
        assert_ne!(result.get("isError"), Some(&Value::Bool(true)), "{result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn initialize_notification_ping_and_tools_list() {
        let (_dir, mut store) = temp_store();
        let init = call(
            &mut store,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        );
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(init["result"]["serverInfo"]["name"], "opencopper");
        assert_eq!(
            init["result"]["serverInfo"]["version"],
            env!("CARGO_PKG_VERSION")
        );

        assert!(
            handle_message(
                &mut store,
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
            )
            .is_none()
        );

        let ping = call(
            &mut store,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
        );
        assert_eq!(ping["result"], json!({}));

        let list = call(
            &mut store,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        );
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "list_sections",
                "list_notes",
                "search_notes",
                "add_note",
                "complete_note",
                "move_note",
                "delete_note",
                "create_section",
            ]
        );
    }

    #[test]
    fn all_mcp_tools_end_to_end() {
        let (_dir, mut store) = temp_store();

        let created_sec = parse_tool_json(&call_tool(
            &mut store,
            "create_section",
            json!({ "name": "Backlog" }),
        ));
        let backlog_id = created_sec["id"].as_str().unwrap().to_owned();
        assert_eq!(created_sec["name"], "Backlog");

        let sections = parse_tool_json(&call_tool(&mut store, "list_sections", json!({})));
        assert_eq!(sections.as_array().unwrap().len(), 2);

        let added1 = parse_tool_json(&call_tool(
            &mut store,
            "add_note",
            json!({ "text": "Fix login bug", "section": "Inbox" }),
        ));
        let id1 = added1["id"].as_str().unwrap().to_owned();

        let added2 = parse_tool_json(&call_tool(
            &mut store,
            "add_note",
            json!({ "text": "Ship dark mode", "source": "Design" }),
        ));
        let id2 = added2["id"].as_str().unwrap().to_owned();
        assert_eq!(added2["section_id"].as_str().unwrap(), backlog_id);

        let all_notes = parse_tool_json(&call_tool(&mut store, "list_notes", json!({})));
        assert_eq!(all_notes.as_array().unwrap().len(), 2);

        let inbox_only = parse_tool_json(&call_tool(
            &mut store,
            "list_notes",
            json!({ "section": "inbox", "limit": 10 }),
        ));
        assert_eq!(inbox_only.as_array().unwrap().len(), 1);
        assert_eq!(inbox_only[0]["source"], "MCP");

        // Move note 1 to Backlog before note 2.
        let moved = parse_tool_json(&call_tool(
            &mut store,
            "move_note",
            json!({ "id": &id1[..8], "section": "Backlog", "before_id": &id2[..8] }),
        ));
        assert_eq!(moved["section_id"], backlog_id);

        let backlog_notes = parse_tool_json(&call_tool(
            &mut store,
            "list_notes",
            json!({ "section": "Backlog" }),
        ));
        assert_eq!(backlog_notes[0]["id"], id1);
        assert_eq!(backlog_notes[1]["id"], id2);

        // Complete note 1 and verify search excludes/includes done correctly.
        let completed = parse_tool_json(&call_tool(
            &mut store,
            "complete_note",
            json!({ "id": &id1[..8], "done": true }),
        ));
        assert_eq!(completed["done"], true);

        let search_open = parse_tool_json(&call_tool(
            &mut store,
            "search_notes",
            json!({ "query": "login" }),
        ));
        assert!(search_open.as_array().unwrap().is_empty());

        let search_all = parse_tool_json(&call_tool(
            &mut store,
            "search_notes",
            json!({ "query": "login", "include_done": true }),
        ));
        assert_eq!(search_all.as_array().unwrap().len(), 1);

        let search_source = parse_tool_json(&call_tool(
            &mut store,
            "search_notes",
            json!({ "query": "design" }),
        ));
        assert_eq!(search_source.as_array().unwrap().len(), 1);

        // Delete note 2.
        let deleted = parse_tool_json(&call_tool(
            &mut store,
            "delete_note",
            json!({ "id": &id2[..8] }),
        ));
        assert_eq!(deleted["deleted"], true);

        let remaining = parse_tool_json(&call_tool(
            &mut store,
            "list_notes",
            json!({ "include_done": true }),
        ));
        assert_eq!(remaining.as_array().unwrap().len(), 1);
    }

    #[test]
    fn errors_for_invalid_json_unknown_tool_and_invalid_ids() {
        let (_dir, mut store) = temp_store();
        let bad_json: Value =
            serde_json::from_str(&handle_message(&mut store, "{not json").unwrap()).unwrap();
        assert_eq!(bad_json["error"]["code"], -32700);

        let unknown_method = call(
            &mut store,
            json!({ "jsonrpc": "2.0", "id": 9, "method": "nope" }),
        );
        assert_eq!(unknown_method["error"]["code"], -32601);

        let unknown_tool = call(
            &mut store,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": { "name": "bogus_tool", "arguments": {} }
            }),
        );
        assert_eq!(unknown_tool["error"]["code"], -32602);

        let bad_id = call_tool(
            &mut store,
            "delete_note",
            json!({ "id": "00000000-0000-0000-0000-000000000000" }),
        );
        assert_eq!(bad_id["isError"], true);

        let short_prefix = call_tool(&mut store, "complete_note", json!({ "id": "abc" }));
        assert_eq!(short_prefix["isError"], true);

        let zero_limit = call_tool(&mut store, "list_notes", json!({ "limit": 0 }));
        assert_eq!(zero_limit["isError"], true);

        // Bounded line reader rejects invalid UTF-8 and oversized lines cleanly.
        let mut bad_utf8 = std::io::Cursor::new(vec![0xff, 0xfe, b'\n', b'{', b'}', b'\n']);
        let first = read_bounded_line(&mut bad_utf8, 1024).unwrap().unwrap();
        assert!(first.is_err());
        let second = read_bounded_line(&mut bad_utf8, 1024).unwrap().unwrap();
        assert_eq!(second.unwrap(), "{}\n");

        let mut huge = std::io::Cursor::new(b"123456789012345\nok\n".to_vec());
        let over = read_bounded_line(&mut huge, 8).unwrap().unwrap();
        assert!(over.is_err());
        let after = read_bounded_line(&mut huge, 8).unwrap().unwrap();
        assert_eq!(after.unwrap(), "ok\n");
    }
}
