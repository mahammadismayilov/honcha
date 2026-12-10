//! Tear model tests for the opencopper `Store` (src/model.rs).
//!
//! Run with:  tear test tear/Cargo.toml --runs 100
//! from the repository root (the `tear` CLI builds and serves this crate).

use std::collections::HashSet;

use opencopper::model::Store;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tear_host::{
    expect_eq, g, serve_tests, Choice, ErasedTest, Failure, Host, HostCtx, Hosts, Sent, Test,
    TestInfo, World,
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Action {
    Add { text: String },
    Merge { ids: Vec<String> },
    Delete { ids: Vec<String> },
    Reopen,
    /// change() that must fail validation and leave data untouched.
    BreakSettings,
}

fn parse_ids(ids: &[String]) -> HashSet<Uuid> {
    ids.iter().filter_map(|s| Uuid::parse_str(s).ok()).collect()
}

struct StoreHost;

impl Host for StoreHost {
    type App = Store;
    type Action = Action;
    type Reply = Value;
    type Snap = Value;

    fn open(&self, ctx: &HostCtx) -> Result<Store, Failure> {
        // data_dir can be reused across trials; give each seed a fresh store dir.
        let dir = std::path::PathBuf::from(&ctx.data_dir).join(format!("trial-{}", ctx.seed));
        let _ = std::fs::remove_dir_all(&dir);
        Store::open(dir)
            .map_err(|e| Failure::assert("open", format!("Store::open failed: {e:#}")))
    }

    fn act(&self, app: &mut Store, action: Action, _ctx: &HostCtx) -> Result<Value, Failure> {
        match action {
            Action::Add { text } => match app.add(text, "tear".into(), vec![]) {
                Ok(id) => Ok(json!({ "ok": true, "id": id.to_string() })),
                Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
            },
            Action::Merge { ids } => {
                let set = parse_ids(&ids);
                let before = app.data.notes.len();
                match app.merge(&set) {
                    Ok(()) => Ok(json!({
                        "ok": true,
                        "removed": (before - app.data.notes.len()) as i64,
                        "selected": set.len() as i64,
                    })),
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
            Action::Delete { ids } => {
                let set = parse_ids(&ids);
                if set.is_empty() {
                    return Ok(json!({ "ok": false, "error": "no valid note ids" }));
                }
                let before = app.data.notes.len();
                match app.change(|d| {
                    d.notes.retain(|n| !set.contains(&n.id));
                    Ok(())
                }) {
                    Ok(()) => Ok(json!({
                        "ok": true,
                        "removed": (before - app.data.notes.len()) as i64,
                    })),
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
            Action::BreakSettings => {
                match app.change(|d| {
                    d.settings.shift_tap_interval_ms = 0;
                    Ok(())
                }) {
                    Ok(()) => Ok(json!({ "ok": true })),
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
            Action::Reopen => {
                let dir = app.directory.clone();
                let before = serde_json::to_value(&app.data).unwrap();
                match Store::open(dir) {
                    Ok(s) => {
                        let after = serde_json::to_value(&s.data).unwrap();
                        *app = s;
                        if before != after {
                            return Err(Failure::assert(
                                "reopen-preserves-data",
                                format!("reopened data differs from pre-reopen memory:\nbefore: {before}\nafter:  {after}"),
                            ));
                        }
                        Ok(json!({ "ok": true }))
                    }
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
        }
    }

    fn observe(&self, app: &Store, _ctx: &HostCtx) -> Option<Value> {
        Some(snapshot(app))
    }
}

fn snapshot(app: &Store) -> Value {
    let disk = std::fs::read(app.directory.join("notes.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let mut attachments = serde_json::Map::new();
    if let Ok(rd) = std::fs::read_dir(app.directory.join("attachments")) {
        for e in rd.flatten() {
            if let Ok(md) = e.metadata() {
                attachments.insert(
                    e.file_name().to_string_lossy().into_owned(),
                    json!(md.len()),
                );
            }
        }
    }
    json!({
        "data": serde_json::to_value(&app.data).unwrap(),
        "disk": disk,
        "note_ids": app.data.notes.iter().map(|n| n.id.to_string()).collect::<Vec<_>>(),
        "notes_len": app.data.notes.len(),
        "attachments": Value::Object(attachments),
    })
}

/// Only what the app can't tell us: an independent note-count oracle.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ModelState {
    expected_notes: i64,
}

struct StoreTest;

impl Test for StoreTest {
    type State = ModelState;
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "store".to_owned(),
            description: Some(
                "Store add/merge/delete/reopen: disk matches memory, data validates, count oracle holds".to_owned(),
            ),
            max_steps: Some(12),
            bug: None,
            services: None,
            hosts: vec!["store".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("store", StoreHost)
    }

    fn state(&self) -> ModelState {
        ModelState::default()
    }

    fn choices(&self, w: &World<'_, ModelState>) -> Vec<Choice<Action>> {
        let snap = w.snapshot("store").cloned().unwrap_or_else(|| json!({}));
        let ids = snap["note_ids"].as_array().cloned().unwrap_or_default();
        let mut out = vec![
            Choice::generated(
                "add",
                g::object([
                    ("op", g::constant(json!("add"))),
                    (
                        "text",
                        g::one_of([
                            g::ascii_printable().max_len(40),
                            g::constant(json!("")),
                            g::constant(json!("   ")),
                        ]),
                    ),
                ]),
            )
            .weight(4),
            Choice::generated(
                "reopen",
                g::object([("op", g::constant(json!("reopen")))]),
            )
            .weight(1),
            Choice::generated(
                "break-settings",
                g::object([("op", g::constant(json!("break_settings")))]),
            )
            .weight(1),
        ];
        if !ids.is_empty() {
            out.push(
                Choice::generated(
                    "delete",
                    g::object([
                        ("op", g::constant(json!("delete"))),
                        (
                            "ids",
                            g::array(g::element(ids.clone())).min_len(1).max_len(3),
                        ),
                    ]),
                )
                .weight(2),
            );
        }
        if ids.len() >= 2 {
            out.push(
                Choice::generated(
                    "merge",
                    g::object([
                        ("op", g::constant(json!("merge"))),
                        ("ids", g::array(g::element(ids)).min_len(2).max_len(3)),
                    ]),
                )
                .weight(2),
            );
        }
        out
    }

    fn act(&self, w: &mut World<'_, ModelState>, action: Action) -> Result<(), Failure> {
        w.send("store", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, ModelState>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action: Action = sent
            .decode()
            .map_err(|e| Failure::assert("reply-decode", format!("{e}")))?;
        let ok = reply["ok"].as_bool().unwrap_or(false);
        if matches!(action, Action::BreakSettings) && ok {
            return Err(Failure::assert(
                "reject-invalid-settings",
                "change() accepted shift_tap_interval_ms = 0, which fails Data::validate",
            ));
        }
        if !ok {
            return Ok(());
        }
        match action {
            Action::Add { .. } => w.state.expected_notes += 1,
            Action::Merge { .. } | Action::Delete { .. } => {
                w.state.expected_notes -= reply["removed"].as_i64().unwrap_or(0)
            }
            Action::Reopen | Action::BreakSettings => {}
        }
        Ok(())
    }

    fn check(&self, w: &World<'_, ModelState>) -> Result<(), Failure> {
        let app = w.app::<Store>("store");
        app.data
            .validate()
            .map_err(|e| Failure::assert("validate", format!("{e:#}")))?;
        let snap = w
            .snapshot("store")
            .ok_or_else(|| Failure::assert("snapshot", "missing store snapshot"))?;
        expect_eq!("persist-matches-memory", snap["data"].clone(), snap["disk"].clone());
        expect_eq!(
            "note-count",
            snap["notes_len"].as_i64().unwrap_or(-1),
            w.state.expected_notes
        );
        Ok(())
    }
}

fn main() {
    let tests: Vec<Box<dyn ErasedTest>> = vec![
        Box::new(StoreTest),
        Box::new(FilesTest),
        Box::new(NotesTest),
    ];
    if let Err(err) = serve_tests(tests) {
        eprintln!("opencopper tear host error: {err}");
        std::process::exit(1);
    }
}

// ---------------------------------------------------------------------------
// Pass 2: attachments + export/import round-trip.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum FilesAction {
    Add { text: String },
    Attach { note: String, content: String, ext: String },
    Export,
    Import,
    Reopen,
}

struct FilesHost;

impl Host for FilesHost {
    type App = Store;
    type Action = FilesAction;
    type Reply = Value;
    type Snap = Value;

    fn open(&self, ctx: &HostCtx) -> Result<Store, Failure> {
        StoreHost.open(ctx)
    }

    fn act(&self, app: &mut Store, action: FilesAction, ctx: &HostCtx) -> Result<Value, Failure> {
        match action {
            FilesAction::Add { text } => match app.add(text, "tear".into(), vec![]) {
                Ok(id) => Ok(json!({ "ok": true, "id": id.to_string() })),
                Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
            },
            FilesAction::Attach { note, content, ext } => {
                let Ok(note_id) = Uuid::parse_str(&note) else {
                    return Ok(json!({ "ok": false, "error": "bad note id" }));
                };
                if !app.data.notes.iter().any(|n| n.id == note_id) {
                    return Ok(json!({ "ok": false, "error": "note not found" }));
                }
                let file = std::path::PathBuf::from(&ctx.data_dir)
                    .join(format!("incoming-{}.{ext}", Uuid::new_v4()));
                if let Err(e) = std::fs::write(&file, &content) {
                    return Ok(json!({ "ok": false, "error": format!("{e}") }));
                }
                let attach_result = app.attach(&file).and_then(|att| {
                    app.change(|d| {
                        let n = d.notes.iter_mut().find(|n| n.id == note_id).unwrap();
                        n.attachments.push(att.clone());
                        Ok(())
                    })?;
                    Ok(att)
                });
                let _ = std::fs::remove_file(&file);
                match attach_result {
                    Ok(att) => Ok(json!({
                        "ok": true,
                        "attachment": att.id,
                        "size": att.size,
                        "content_len": content.len() as u64,
                    })),
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
            FilesAction::Export => {
                let backup = std::path::PathBuf::from(&ctx.data_dir).join("backup.json");
                match app.export(&backup) {
                    Ok(()) => {
                        let summary = json!({
                            "sections": app.data.sections.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
                            "notes": app.data.notes.iter().map(|n| json!({
                                "text": n.text,
                                "done": n.done,
                                "attachments": n.attachments.iter().map(|a| json!({
                                    "name": a.name, "size": a.size,
                                })).collect::<Vec<_>>(),
                            })).collect::<Vec<_>>(),
                        });
                        Ok(json!({ "ok": true, "summary": summary }))
                    }
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
            FilesAction::Import => {
                let backup = std::path::PathBuf::from(&ctx.data_dir).join("backup.json");
                if !backup.exists() {
                    return Ok(json!({ "ok": false, "error": "no backup file" }));
                }
                match app.import(&backup) {
                    Ok(()) => Ok(json!({ "ok": true })),
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
            FilesAction::Reopen => {
                let dir = app.directory.clone();
                let before = serde_json::to_value(&app.data).unwrap();
                match Store::open(dir) {
                    Ok(s) => {
                        let after = serde_json::to_value(&s.data).unwrap();
                        *app = s;
                        if before != after {
                            return Err(Failure::assert(
                                "reopen-preserves-data",
                                format!("reopened data differs:\nbefore: {before}\nafter:  {after}"),
                            ));
                        }
                        Ok(json!({ "ok": true }))
                    }
                    Err(e) => Ok(json!({ "ok": false, "error": format!("{e:#}") })),
                }
            }
        }
    }

    fn observe(&self, app: &Store, _ctx: &HostCtx) -> Option<Value> {
        Some(snapshot(app))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct FilesState {
    has_backup: bool,
    export_summary: Option<Value>,
    imported: bool,
}

struct FilesTest;

impl Test for FilesTest {
    type State = FilesState;
    type Action = FilesAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "store-files".to_owned(),
            description: Some(
                "Store attachments + export/import: files on disk match note metadata, import restores the exported data"
                    .to_owned(),
            ),
            max_steps: Some(14),
            bug: None,
            services: None,
            hosts: vec!["store".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("store", FilesHost)
    }

    fn state(&self) -> FilesState {
        FilesState::default()
    }

    fn choices(&self, w: &World<'_, FilesState>) -> Vec<Choice<FilesAction>> {
        let snap = w.snapshot("store").cloned().unwrap_or_else(|| json!({}));
        let ids = snap["note_ids"].as_array().cloned().unwrap_or_default();
        let mut out = vec![
            Choice::generated(
                "add",
                g::object([
                    ("op", g::constant(json!("add"))),
                    ("text", g::ascii_printable().max_len(40)),
                ]),
            )
            .weight(4),
            Choice::generated(
                "export",
                g::object([("op", g::constant(json!("export")))]),
            )
            .weight(2),
            Choice::generated(
                "reopen",
                g::object([("op", g::constant(json!("reopen")))]),
            )
            .weight(1),
        ];
        if !ids.is_empty() {
            out.push(
                Choice::generated(
                    "attach",
                    g::object([
                        ("op", g::constant(json!("attach"))),
                        ("note", g::element(ids)),
                        ("content", g::ascii_printable().max_len(200)),
                        (
                            "ext",
                            g::element(vec![
                                json!("txt"),
                                json!("png"),
                                json!("bin"),
                                json!("with space"),
                            ]),
                        ),
                    ]),
                )
                .weight(3),
            );
        }
        if w.state.has_backup {
            out.push(
                Choice::generated(
                    "import",
                    g::object([("op", g::constant(json!("import")))]),
                )
                .weight(3),
            );
        }
        out
    }

    fn act(&self, w: &mut World<'_, FilesState>, action: FilesAction) -> Result<(), Failure> {
        if !matches!(action, FilesAction::Import) {
            w.state.imported = false;
        }
        w.send("store", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, FilesState>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action: FilesAction = sent
            .decode()
            .map_err(|e| Failure::assert("reply-decode", format!("{e}")))?;
        let ok = reply["ok"].as_bool().unwrap_or(false);
        match action {
            FilesAction::Export if ok => {
                w.state.has_backup = true;
                w.state.export_summary = reply.get("summary").cloned();
            }
            FilesAction::Import if ok => {
                if !w.state.has_backup {
                    return Err(Failure::assert(
                        "import-without-export",
                        "import succeeded although no export happened in this trial",
                    ));
                }
                w.state.imported = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn check(&self, w: &World<'_, FilesState>) -> Result<(), Failure> {
        let app = w.app::<Store>("store");
        app.data
            .validate()
            .map_err(|e| Failure::assert("validate", format!("{e:#}")))?;
        let snap = w
            .snapshot("store")
            .ok_or_else(|| Failure::assert("snapshot", "missing store snapshot"))?;
        expect_eq!("persist-matches-memory", snap["data"].clone(), snap["disk"].clone());

        // Every attachment a note references must exist on disk with the recorded size.
        let disk_att = &snap["attachments"];
        if let Some(notes) = snap["data"]["notes"].as_array() {
            for n in notes {
                if let Some(atts) = n["attachments"].as_array() {
                    for a in atts {
                        let id = a["id"].as_str().unwrap_or("");
                        let size = a["size"].as_u64().unwrap_or(0);
                        match disk_att.get(id).and_then(|v| v.as_u64()) {
                            Some(s) if s == size => {}
                            other => {
                                return Err(Failure::assert(
                                    "attachment-file-on-disk",
                                    format!("attachment {id} size {size}: disk has {other:?}"),
                                ))
                            }
                        }
                    }
                }
            }
        }

        // After a successful import, the in-memory data must equal what export wrote.
        if w.state.imported {
            if let Some(exp) = &w.state.export_summary {
                let cur = &snap["data"];
                let exp_sections = exp["sections"].as_array().cloned().unwrap_or_default();
                let cur_sections: Vec<Value> = cur["sections"]
                    .as_array()
                    .map(|a| a.iter().map(|s| s["name"].clone()).collect())
                    .unwrap_or_default();
                expect_eq!("import-sections", cur_sections, exp_sections);
                let exp_notes = exp["notes"].as_array().cloned().unwrap_or_default();
                let cur_notes: Vec<Value> = cur["notes"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|n| {
                                json!({
                                    "text": n["text"],
                                    "done": n["done"],
                                    "attachments": n["attachments"].as_array().map(|atts| {
                                        atts.iter().map(|x| json!({ "name": x["name"], "size": x["size"] })).collect::<Vec<_>>()
                                    }).unwrap_or_default(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                expect_eq!("import-notes", cur_notes, exp_notes);
            }
        }
        Ok(())
    }
}


// ---------------------------------------------------------------------------
// Pass 3: note lifecycle — sections, edit, done, move, merge content/order.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum NotesAction {
    Add { text: String },
    AddSection { name: String },
    SelectSection { section: String },
    Edit { note: String, text: String },
    ToggleDone { note: String },
    Move { note: String, section: String },
    Merge { ids: Vec<String> },
    Delete { ids: Vec<String> },
    Reopen,
}

struct NotesHost;

impl Host for NotesHost {
    type App = Store;
    type Action = NotesAction;
    type Reply = Value;
    type Snap = Value;

    fn open(&self, ctx: &HostCtx) -> Result<Store, Failure> {
        StoreHost.open(ctx)
    }

    fn act(&self, app: &mut Store, action: NotesAction, _ctx: &HostCtx) -> Result<Value, Failure> {
        let err = |e: anyhow::Error| json!({ "ok": false, "error": format!("{e:#}") });
        match action {
            NotesAction::Add { text } => match app.add(text, "tear".into(), vec![]) {
                Ok(id) => Ok(json!({
                    "ok": true,
                    "id": id.to_string(),
                    "section": app.data.settings.active_section.to_string(),
                })),
                Err(e) => Ok(err(e)),
            },
            NotesAction::AddSection { name } => match app.section(name) {
                Ok(()) => Ok(json!({
                    "ok": true,
                    "id": app.data.settings.active_section.to_string(),
                })),
                Err(e) => Ok(err(e)),
            },
            NotesAction::SelectSection { section } => {
                let Ok(id) = Uuid::parse_str(&section) else {
                    return Ok(json!({ "ok": false, "error": "bad section id" }));
                };
                match app.change(|d| {
                    d.settings.active_section = id;
                    Ok(())
                }) {
                    Ok(()) => Ok(json!({ "ok": true })),
                    Err(e) => Ok(err(e)),
                }
            }
            NotesAction::Edit { note, text } => {
                let Ok(id) = Uuid::parse_str(&note) else {
                    return Ok(json!({ "ok": false, "error": "bad note id" }));
                };
                let trimmed = text.trim().to_string();
                match app.change(|d| {
                    let n = d
                        .notes
                        .iter_mut()
                        .find(|n| n.id == id)
                        .ok_or_else(|| anyhow::anyhow!("note not found"))?;
                    n.text = trimmed.clone();
                    Ok(())
                }) {
                    Ok(()) => Ok(json!({ "ok": true, "id": id.to_string(), "text": trimmed })),
                    Err(e) => Ok(err(e)),
                }
            }
            NotesAction::ToggleDone { note } => {
                let Ok(id) = Uuid::parse_str(&note) else {
                    return Ok(json!({ "ok": false, "error": "bad note id" }));
                };
                match app.change(|d| {
                    let n = d
                        .notes
                        .iter_mut()
                        .find(|n| n.id == id)
                        .ok_or_else(|| anyhow::anyhow!("note not found"))?;
                    n.done = !n.done;
                    Ok(())
                }) {
                    Ok(()) => {
                        let done = app.data.notes.iter().find(|n| n.id == id).unwrap().done;
                        Ok(json!({ "ok": true, "id": id.to_string(), "done": done }))
                    }
                    Err(e) => Ok(err(e)),
                }
            }
            NotesAction::Move { note, section } => {
                let Ok(id) = Uuid::parse_str(&note) else {
                    return Ok(json!({ "ok": false, "error": "bad note id" }));
                };
                let Ok(sec) = Uuid::parse_str(&section) else {
                    return Ok(json!({ "ok": false, "error": "bad section id" }));
                };
                match app.change(|d| {
                    let n = d
                        .notes
                        .iter_mut()
                        .find(|n| n.id == id)
                        .ok_or_else(|| anyhow::anyhow!("note not found"))?;
                    n.section_id = sec;
                    Ok(())
                }) {
                    Ok(()) => Ok(json!({ "ok": true, "id": id.to_string(), "section": sec.to_string() })),
                    Err(e) => Ok(err(e)),
                }
            }
            NotesAction::Merge { ids } => {
                let set = parse_ids(&ids);
                let pre: Vec<(Uuid, String, Uuid)> = app
                    .data
                    .notes
                    .iter()
                    .filter(|n| set.contains(&n.id))
                    .map(|n| (n.id, n.text.clone(), n.section_id))
                    .collect();
                let before = app.data.notes.len();
                match app.merge(&set) {
                    Ok(()) => {
                        let merged_id = pre.first().map(|p| p.0).unwrap();
                        let merged = app.data.notes.iter().find(|n| n.id == merged_id).unwrap();
                        Ok(json!({
                            "ok": true,
                            "id": merged_id.to_string(),
                            "text": merged.text,
                            "done": merged.done,
                            "section": merged.section_id.to_string(),
                            "removed": (before - app.data.notes.len()) as i64,
                            "pre_texts": pre.iter().map(|p| p.1.clone()).collect::<Vec<_>>(),
                            "pre_section": pre.first().map(|p| p.2.to_string()),
                        }))
                    }
                    Err(e) => Ok(err(e)),
                }
            }
            NotesAction::Delete { ids } => {
                let set = parse_ids(&ids);
                if set.is_empty() {
                    return Ok(json!({ "ok": false, "error": "no valid note ids" }));
                }
                let before = app.data.notes.len();
                match app.change(|d| {
                    d.notes.retain(|n| !set.contains(&n.id));
                    Ok(())
                }) {
                    Ok(()) => Ok(json!({
                        "ok": true,
                        "removed": (before - app.data.notes.len()) as i64,
                        "ids": set.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
                    })),
                    Err(e) => Ok(err(e)),
                }
            }
            NotesAction::Reopen => {
                let dir = app.directory.clone();
                let before = serde_json::to_value(&app.data).unwrap();
                match Store::open(dir) {
                    Ok(s) => {
                        let after = serde_json::to_value(&s.data).unwrap();
                        *app = s;
                        if before != after {
                            return Err(Failure::assert(
                                "reopen-preserves-data",
                                format!("reopened data differs:\nbefore: {before}\nafter:  {after}"),
                            ));
                        }
                        Ok(json!({ "ok": true }))
                    }
                    Err(e) => Ok(err(e)),
                }
            }
        }
    }

    fn observe(&self, app: &Store, _ctx: &HostCtx) -> Option<Value> {
        let mut snap = snapshot(app);
        snap["section_ids"] = json!(
            app.data.sections.iter().map(|s| s.id.to_string()).collect::<Vec<_>>()
        );
        snap["active_section"] = json!(app.data.settings.active_section.to_string());
        Some(snap)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct NoteExp {
    done: bool,
    section: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct NotesState {
    notes: std::collections::BTreeMap<String, NoteExp>,
    expected_merged: Option<(String, String)>,
}

struct NotesTest;

impl Test for NotesTest {
    type State = NotesState;
    type Action = NotesAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "store-notes".to_owned(),
            description: Some(
                "Note lifecycle: add/edit/done/move/merge/delete track an independent oracle; disk matches memory"
                    .to_owned(),
            ),
            max_steps: Some(16),
            bug: None,
            services: None,
            hosts: vec!["store".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("store", NotesHost)
    }

    fn state(&self) -> NotesState {
        NotesState::default()
    }

    fn choices(&self, w: &World<'_, NotesState>) -> Vec<Choice<NotesAction>> {
        let snap = w.snapshot("store").cloned().unwrap_or_else(|| json!({}));
        let ids = snap["note_ids"].as_array().cloned().unwrap_or_default();
        let sections = snap["section_ids"].as_array().cloned().unwrap_or_default();
        let text_gen = || {
            g::one_of([
                g::ascii_printable().max_len(40),
                g::constant(json!("")),
            ])
        };
        let mut out = vec![
            Choice::generated(
                "add",
                g::object([("op", g::constant(json!("add"))), ("text", text_gen())]),
            )
            .weight(4),
            Choice::generated(
                "add-section",
                g::object([
                    ("op", g::constant(json!("add_section"))),
                    (
                        "name",
                        g::one_of([
                            g::ascii_printable().max_len(20),
                            g::constant(json!("  ")),
                        ]),
                    ),
                ]),
            )
            .weight(1),
            Choice::generated(
                "select-section",
                g::object([
                    ("op", g::constant(json!("select_section"))),
                    ("section", g::element(sections.clone())),
                ]),
            )
            .weight(1),
            Choice::generated(
                "reopen",
                g::object([("op", g::constant(json!("reopen")))]),
            )
            .weight(1),
        ];
        if !ids.is_empty() {
            let note = || g::element(ids.clone());
            out.push(
                Choice::generated(
                    "edit",
                    g::object([
                        ("op", g::constant(json!("edit"))),
                        ("note", note()),
                        ("text", text_gen()),
                    ]),
                )
                .weight(2),
            );
            out.push(
                Choice::generated(
                    "toggle-done",
                    g::object([
                        ("op", g::constant(json!("toggle_done"))),
                        ("note", note()),
                    ]),
                )
                .weight(2),
            );
            out.push(
                Choice::generated(
                    "move",
                    g::object([
                        ("op", g::constant(json!("move"))),
                        ("note", note()),
                        ("section", g::element(sections.clone())),
                    ]),
                )
                .weight(1),
            );
            out.push(
                Choice::generated(
                    "delete",
                    g::object([
                        ("op", g::constant(json!("delete"))),
                        ("ids", g::array(g::element(ids.clone())).min_len(1).max_len(3)),
                    ]),
                )
                .weight(2),
            );
        }
        if ids.len() >= 2 {
            out.push(
                Choice::generated(
                    "merge",
                    g::object([
                        ("op", g::constant(json!("merge"))),
                        ("ids", g::array(g::element(ids)).min_len(2).max_len(3)),
                    ]),
                )
                .weight(2),
            );
        }
        out
    }

    fn act(&self, w: &mut World<'_, NotesState>, action: NotesAction) -> Result<(), Failure> {
        if !matches!(action, NotesAction::Merge { .. }) {
            w.state.expected_merged = None;
        }
        w.send("store", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, NotesState>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action: NotesAction = sent
            .decode()
            .map_err(|e| Failure::assert("reply-decode", format!("{e}")))?;
        if !reply["ok"].as_bool().unwrap_or(false) {
            return Ok(());
        }
        match action {
            NotesAction::Add { .. } => {
                w.state.notes.insert(
                    reply["id"].as_str().unwrap_or_default().to_string(),
                    NoteExp {
                        done: false,
                        section: reply["section"].as_str().unwrap_or_default().to_string(),
                    },
                );
            }
            NotesAction::ToggleDone { .. } => {
                if let Some(n) = w.state.notes.get_mut(reply["id"].as_str().unwrap_or("")) {
                    n.done = reply["done"].as_bool().unwrap_or(false);
                }
            }
            NotesAction::Move { .. } => {
                if let Some(n) = w.state.notes.get_mut(reply["id"].as_str().unwrap_or("")) {
                    n.section = reply["section"].as_str().unwrap_or_default().to_string();
                }
            }
            NotesAction::Merge { ids } => {
                let merged_id = reply["id"].as_str().unwrap_or_default().to_string();
                for id in &ids {
                    if id != &merged_id {
                        w.state.notes.remove(id);
                    }
                }
                w.state.notes.insert(
                    merged_id.clone(),
                    NoteExp {
                        done: reply["done"].as_bool().unwrap_or(true),
                        section: reply["pre_section"].as_str().unwrap_or_default().to_string(),
                    },
                );
                let expected_text = reply["pre_texts"]
                    .as_array()
                    .map(|t| {
                        t.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect::<Vec<_>>()
                            .join("\n\n")
                    })
                    .unwrap_or_default();
                w.state.expected_merged = Some((merged_id, expected_text));
            }
            NotesAction::Delete { ids } => {
                for id in &ids {
                    w.state.notes.remove(id);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn check(&self, w: &World<'_, NotesState>) -> Result<(), Failure> {
        let app = w.app::<Store>("store");
        app.data
            .validate()
            .map_err(|e| Failure::assert("validate", format!("{e:#}")))?;
        let snap = w
            .snapshot("store")
            .ok_or_else(|| Failure::assert("snapshot", "missing store snapshot"))?;
        expect_eq!("persist-matches-memory", snap["data"].clone(), snap["disk"].clone());
        expect_eq!(
            "note-count",
            snap["notes_len"].as_i64().unwrap_or(-1),
            w.state.notes.len() as i64
        );
        let notes = snap["data"]["notes"].as_array().cloned().unwrap_or_default();
        for (id, exp) in &w.state.notes {
            let note = notes.iter().find(|n| n["id"].as_str() == Some(id.as_str()));
            let Some(note) = note else {
                return Err(Failure::assert(
                    "note-present",
                    format!("oracle expects note {id} but it is missing"),
                ));
            };
            if note["done"].as_bool() != Some(exp.done)
                || note["section_id"].as_str() != Some(exp.section.as_str())
            {
                return Err(Failure::mismatch(
                    "note-fields",
                    json!({ "done": exp.done, "section": exp.section }),
                    json!({ "done": note["done"], "section_id": note["section_id"] }),
                ));
            }
        }
        if let Some((id, text)) = &w.state.expected_merged {
            let note = notes.iter().find(|n| n["id"].as_str() == Some(id.as_str()));
            match note {
                Some(n) if n["text"].as_str() == Some(text.as_str()) => {}
                other => {
                    return Err(Failure::mismatch(
                        "merged-text",
                        text.clone(),
                        other.map(|n| n["text"].clone()).unwrap_or(Value::Null),
                    ))
                }
            }
        }
        Ok(())
    }
}
