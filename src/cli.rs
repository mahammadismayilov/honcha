use crate::{
    glass_tuning::{GlassTuning, default_json_text, tuning_path},
    mcp::{note_json, note_matches_query, run_stdio, sections_json},
    model::{Note, Store, default_data_dir},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const HELP: &str = "\
OpenCopper CLI and local MCP server

Usage:
  opencopper-cli [--data-dir <path>] <command> [options]

Commands:
  mcp                                   Run MCP JSON-RPC 2.0 server over stdio
  add <text> [--section <name>] [--source <name>] [--json]
  list [--section <name>] [--all] [--json]
  search <query> [--all] [--json]
  done <id-prefix> [--undo] [--json]
  delete <id-prefix> [--json]
  sections [--json]
  glass [path|show|reset|get <key>|set <key> <value>]
                                        Live Liquid Glass tuning file for --glass-tuner

Options:
  --data-dir <path>                     Override OpenCopper data directory
  -h, --help                            Show this help text
  -V, --version                         Show version information
";

fn short_id(id: Uuid) -> String {
    id.to_string().chars().take(8).collect()
}

fn next_value<'a>(iter: &mut impl Iterator<Item = &'a str>, flag: &str) -> Result<&'a str> {
    iter.next()
        .ok_or_else(|| anyhow::anyhow!("Missing value for {flag}"))
}

fn format_note_line(note: &Value) -> String {
    let done = note["done"].as_bool().unwrap_or(false);
    let mark = if done { "[x]" } else { "[ ]" };
    let id = note["id"].as_str().unwrap_or("");
    let short: String = id.chars().take(8).collect();
    let section = note["section_name"].as_str().unwrap_or("");
    let text = note["text"].as_str().unwrap_or("").replace('\n', " / ");
    let source = note["source"].as_str().unwrap_or("");
    if source.is_empty() {
        format!("{mark} {short}  [{section}]  {text}")
    } else {
        format!("{mark} {short}  [{section}]  {text}  ({source})")
    }
}

fn write_json(out: &mut impl Write, value: &Value) -> Result<()> {
    writeln!(out, "{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

/// Executes the CLI against `stdout` using already-stripped argv entries.
pub fn run_with_writer(args: Vec<String>, out: &mut impl Write) -> Result<()> {
    let mut data_dir: Option<PathBuf> = None;
    let mut rest: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--data-dir" {
            let val = args
                .get(i + 1)
                .ok_or_else(|| anyhow::anyhow!("Missing value for --data-dir"))?;
            data_dir = Some(PathBuf::from(val));
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--data-dir=") {
            ensure!(!val.is_empty(), "Missing value for --data-dir");
            data_dir = Some(PathBuf::from(val));
            i += 1;
        } else if arg == "--help" || arg == "-h" {
            write!(out, "{HELP}")?;
            return Ok(());
        } else if arg == "--version" || arg == "-V" {
            writeln!(out, "opencopper-cli {}", env!("CARGO_PKG_VERSION"))?;
            return Ok(());
        } else {
            rest.push(arg.clone());
            i += 1;
        }
    }

    let Some(cmd) = rest.first().map(String::as_str) else {
        write!(out, "{HELP}")?;
        return Ok(());
    };
    let dir = data_dir.unwrap_or_else(default_data_dir);
    let tail: Vec<&str> = rest[1..].iter().map(String::as_str).collect();

    match cmd {
        "help" => {
            write!(out, "{HELP}")?;
            Ok(())
        }
        "version" => {
            writeln!(out, "opencopper-cli {}", env!("CARGO_PKG_VERSION"))?;
            Ok(())
        }
        "mcp" => {
            ensure!(tail.is_empty(), "Unexpected arguments for mcp command");
            run_stdio(dir)
        }
        "add" => {
            let mut text: Option<String> = None;
            let mut section: Option<String> = None;
            let mut source: Option<String> = None;
            let mut as_json = false;
            let mut stop_flags = false;
            let mut iter = tail.into_iter();
            while let Some(arg) = iter.next() {
                if !stop_flags {
                    match arg {
                        "--" => {
                            stop_flags = true;
                            continue;
                        }
                        "--section" => {
                            section = Some(next_value(&mut iter, "--section")?.to_owned());
                            continue;
                        }
                        "--source" => {
                            source = Some(next_value(&mut iter, "--source")?.to_owned());
                            continue;
                        }
                        "--json" => {
                            as_json = true;
                            continue;
                        }
                        s if s.starts_with("--section=") => {
                            section = Some(s["--section=".len()..].to_owned());
                            continue;
                        }
                        s if s.starts_with("--source=") => {
                            source = Some(s["--source=".len()..].to_owned());
                            continue;
                        }
                        s if s.starts_with('-') => bail!("Unknown option: {s}"),
                        _ => {}
                    }
                }
                if text.is_none() {
                    text = Some(arg.to_owned());
                } else {
                    bail!("Unexpected argument: {arg}");
                }
            }
            let text = text.ok_or_else(|| anyhow::anyhow!("Usage: opencopper-cli add <text>"))?;
            let trimmed = text.trim();
            ensure!(!trimmed.is_empty(), "Note text must not be empty");
            let mut store = Store::open(dir).context("Could not open OpenCopper store")?;
            let id = Uuid::new_v4();
            let src = source.unwrap_or_else(|| "CLI".into());
            let mut target_section = Uuid::nil();
            let mut target_name = String::new();
            store.change(|d| {
                let sec = match section.as_deref() {
                    Some(name) => {
                        let q = name.trim();
                        let by_uuid = Uuid::parse_str(q)
                            .ok()
                            .and_then(|u| d.sections.iter().find(|s| s.id == u));
                        let found = by_uuid.or_else(|| {
                            let lower = q.to_lowercase();
                            d.sections.iter().find(|s| s.name.to_lowercase() == lower)
                        });
                        found.ok_or_else(|| anyhow::anyhow!("Section not found: {name}"))?
                    }
                    None => d
                        .sections
                        .iter()
                        .find(|s| s.id == d.settings.active_section)
                        .ok_or_else(|| anyhow::anyhow!("Active section not found"))?,
                };
                target_section = sec.id;
                target_name = sec.name.clone();
                d.notes.push(Note {
                    id,
                    section_id: target_section,
                    text: trimmed.to_owned(),
                    done: false,
                    source: src,
                    created_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
                    attachments: vec![],
                });
                Ok(())
            })?;
            if as_json {
                write_json(
                    out,
                    &json!({
                        "id": id.to_string(),
                        "section_id": target_section.to_string(),
                        "section_name": target_name,
                    }),
                )?;
            } else {
                writeln!(out, "Added {} to {target_name}", short_id(id))?;
            }
            Ok(())
        }
        "list" => {
            let mut section: Option<String> = None;
            let mut include_done = false;
            let mut as_json = false;
            let mut iter = tail.into_iter();
            while let Some(arg) = iter.next() {
                match arg {
                    "--section" => section = Some(next_value(&mut iter, "--section")?.to_owned()),
                    "--all" => include_done = true,
                    "--json" => as_json = true,
                    s if s.starts_with("--section=") => {
                        section = Some(s["--section=".len()..].to_owned());
                    }
                    s => bail!("Unknown option: {s}"),
                }
            }
            let store = Store::open(dir).context("Could not open OpenCopper store")?;
            let section_filter = match section.as_deref() {
                Some(name) => Some(
                    store
                        .resolve_section(name)
                        .ok_or_else(|| anyhow::anyhow!("Section not found: {name}"))?,
                ),
                None => None,
            };
            let notes: Vec<Value> = store
                .data
                .notes
                .iter()
                .filter(|n| include_done || !n.done)
                .filter(|n| section_filter.is_none_or(|sid| n.section_id == sid))
                .map(|n| note_json(&store, n))
                .collect();
            if as_json {
                write_json(out, &Value::Array(notes))?;
            } else if notes.is_empty() {
                writeln!(out, "No notes.")?;
            } else {
                for note in &notes {
                    writeln!(out, "{}", format_note_line(note))?;
                }
            }
            Ok(())
        }
        "search" => {
            let mut query: Option<String> = None;
            let mut include_done = false;
            let mut as_json = false;
            let mut stop_flags = false;
            for arg in tail {
                if !stop_flags {
                    match arg {
                        "--" => {
                            stop_flags = true;
                            continue;
                        }
                        "--all" => {
                            include_done = true;
                            continue;
                        }
                        "--json" => {
                            as_json = true;
                            continue;
                        }
                        s if s.starts_with('-') => bail!("Unknown option: {s}"),
                        _ => {}
                    }
                }
                if query.is_none() {
                    query = Some(arg.to_owned());
                } else {
                    bail!("Unexpected argument: {arg}");
                }
            }
            let query =
                query.ok_or_else(|| anyhow::anyhow!("Usage: opencopper-cli search <query>"))?;
            let needle = query.trim().to_lowercase();
            ensure!(!needle.is_empty(), "Search query must not be empty");
            let store = Store::open(dir).context("Could not open OpenCopper store")?;
            let notes: Vec<Value> = store
                .data
                .notes
                .iter()
                .filter(|n| include_done || !n.done)
                .filter(|n| note_matches_query(n, &needle))
                .map(|n| note_json(&store, n))
                .collect();
            if as_json {
                write_json(out, &Value::Array(notes))?;
            } else if notes.is_empty() {
                writeln!(out, "No matching notes.")?;
            } else {
                for note in &notes {
                    writeln!(out, "{}", format_note_line(note))?;
                }
            }
            Ok(())
        }
        "done" => {
            let mut id_arg: Option<String> = None;
            let mut undo = false;
            let mut as_json = false;
            let mut stop_flags = false;
            for arg in tail {
                if !stop_flags {
                    match arg {
                        "--" => {
                            stop_flags = true;
                            continue;
                        }
                        "--undo" => {
                            undo = true;
                            continue;
                        }
                        "--json" => {
                            as_json = true;
                            continue;
                        }
                        s if s.starts_with('-') => bail!("Unknown option: {s}"),
                        _ => {}
                    }
                }
                if id_arg.is_none() {
                    id_arg = Some(arg.to_owned());
                } else {
                    bail!("Unexpected argument: {arg}");
                }
            }
            let id_arg =
                id_arg.ok_or_else(|| anyhow::anyhow!("Usage: opencopper-cli done <id-prefix>"))?;
            let mut store = Store::open(dir).context("Could not open OpenCopper store")?;
            let id = store.resolve_note(&id_arg)?;
            let done = !undo;
            store.set_done(id, done)?;
            if as_json {
                write_json(out, &json!({ "id": id.to_string(), "done": done }))?;
            } else if done {
                writeln!(out, "Marked {} done", short_id(id))?;
            } else {
                writeln!(out, "Marked {} open", short_id(id))?;
            }
            Ok(())
        }
        "delete" => {
            let mut id_arg: Option<String> = None;
            let mut as_json = false;
            let mut stop_flags = false;
            for arg in tail {
                if !stop_flags {
                    match arg {
                        "--" => {
                            stop_flags = true;
                            continue;
                        }
                        "--json" => {
                            as_json = true;
                            continue;
                        }
                        s if s.starts_with('-') => bail!("Unknown option: {s}"),
                        _ => {}
                    }
                }
                if id_arg.is_none() {
                    id_arg = Some(arg.to_owned());
                } else {
                    bail!("Unexpected argument: {arg}");
                }
            }
            let id_arg = id_arg
                .ok_or_else(|| anyhow::anyhow!("Usage: opencopper-cli delete <id-prefix>"))?;
            let mut store = Store::open(dir).context("Could not open OpenCopper store")?;
            let id = store.resolve_note(&id_arg)?;
            store.delete_note(id)?;
            if as_json {
                write_json(out, &json!({ "id": id.to_string(), "deleted": true }))?;
            } else {
                writeln!(out, "Deleted {}", short_id(id))?;
            }
            Ok(())
        }
        "sections" => {
            let mut as_json = false;
            for arg in tail {
                match arg {
                    "--json" => as_json = true,
                    s => bail!("Unknown option: {s}"),
                }
            }
            let store = Store::open(dir).context("Could not open OpenCopper store")?;
            let sections = sections_json(&store);
            if as_json {
                write_json(out, &Value::Array(sections))?;
            } else {
                for sec in &sections {
                    let marker = if sec["active"].as_bool().unwrap_or(false) {
                        "*"
                    } else {
                        " "
                    };
                    let name = sec["name"].as_str().unwrap_or("");
                    let open = sec["open_count"].as_u64().unwrap_or(0);
                    let total = sec["note_count"].as_u64().unwrap_or(0);
                    let id: String = sec["id"].as_str().unwrap_or("").chars().take(8).collect();
                    writeln!(out, "{marker} {name} ({open} open, {total} total)  {id}")?;
                }
            }
            Ok(())
        }
        "glass" => glass_command(&dir, &tail, out),
        other => bail!("Unknown command: {other}. Run with --help for usage."),
    }
}

fn atomic_write(path: &std::path::Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, text)?;
    }
    Ok(())
}

fn glass_command(dir: &std::path::Path, tail: &[&str], out: &mut impl Write) -> Result<()> {
    let path = tuning_path(dir);
    let sub = tail.first().copied().unwrap_or("show");
    let extra = |expected: usize| -> Result<()> {
        ensure!(
            tail.len() <= expected,
            "Unexpected arguments for glass {sub}"
        );
        Ok(())
    };
    match sub {
        "path" => {
            extra(1)?;
            writeln!(out, "{}", path.display())?;
            Ok(())
        }
        "show" => {
            extra(1)?;
            let current = GlassTuning::load(&path).map_err(anyhow::Error::msg)?;
            write!(out, "{}", current.to_json_text())?;
            Ok(())
        }
        "reset" => {
            extra(1)?;
            atomic_write(&path, &default_json_text())?;
            writeln!(out, "Reset {}", path.display())?;
            Ok(())
        }
        "get" => {
            ensure!(tail.len() == 2, "Usage: glass get <key>");
            let current = GlassTuning::load(&path).map_err(anyhow::Error::msg)?;
            let value = current.get_key(tail[1]).map_err(anyhow::Error::msg)?;
            match value {
                Value::String(text) => writeln!(out, "{text}")?,
                other => writeln!(out, "{other}")?,
            }
            Ok(())
        }
        "set" => {
            ensure!(tail.len() == 3, "Usage: glass set <key> <value>");
            let mut current = GlassTuning::load(&path).map_err(anyhow::Error::msg)?;
            current
                .set_key(tail[1], tail[2])
                .map_err(anyhow::Error::msg)?;
            atomic_write(&path, &current.to_json_text())?;
            writeln!(out, "{} = {}", tail[1], tail[2])?;
            Ok(())
        }
        other => bail!("Unknown glass command \"{other}\" (use path, show, get, set, reset)"),
    }
}

/// Runs the OpenCopper CLI, writing standard output to stdout.
pub fn run(args: impl IntoIterator<Item = String>) -> Result<()> {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    run_with_writer(args.into_iter().collect(), &mut out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec(dir: &std::path::Path, args: &[&str]) -> String {
        let mut full = vec!["--data-dir".to_owned(), dir.to_string_lossy().into_owned()];
        full.extend(args.iter().map(|s| (*s).to_owned()));
        let mut buf = Vec::new();
        run_with_writer(full, &mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn cli_commands_roundtrip_and_json_output() {
        let dir = tempfile::tempdir().unwrap();
        let added: Value = serde_json::from_str(&exec(
            dir.path(),
            &["add", "Check release notes", "--source", "Term", "--json"],
        ))
        .unwrap();
        let id = added["id"].as_str().unwrap().to_owned();
        let prefix = &id[..8];

        let listed: Value = serde_json::from_str(&exec(dir.path(), &["list", "--json"])).unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 1);
        assert_eq!(listed[0]["text"], "Check release notes");
        assert_eq!(listed[0]["source"], "Term");

        let found: Value =
            serde_json::from_str(&exec(dir.path(), &["search", "release", "--json"])).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 1);

        let sections: Value =
            serde_json::from_str(&exec(dir.path(), &["sections", "--json"])).unwrap();
        assert_eq!(sections.as_array().unwrap().len(), 1);
        assert_eq!(sections[0]["open_count"], 1);

        let done: Value =
            serde_json::from_str(&exec(dir.path(), &["done", prefix, "--json"])).unwrap();
        assert_eq!(done["done"], true);

        let open_after: Value =
            serde_json::from_str(&exec(dir.path(), &["list", "--json"])).unwrap();
        assert!(open_after.as_array().unwrap().is_empty());

        let all_after: Value =
            serde_json::from_str(&exec(dir.path(), &["list", "--all", "--json"])).unwrap();
        assert_eq!(all_after.as_array().unwrap().len(), 1);

        let undone: Value =
            serde_json::from_str(&exec(dir.path(), &["done", prefix, "--undo", "--json"])).unwrap();
        assert_eq!(undone["done"], false);

        let deleted: Value =
            serde_json::from_str(&exec(dir.path(), &["delete", prefix, "--json"])).unwrap();
        assert_eq!(deleted["deleted"], true);

        let empty_out = exec(dir.path(), &["list"]);
        assert_eq!(empty_out.trim(), "No notes.");

        // `--` stops option parsing so notes starting with '-' succeed.
        let dash: Value =
            serde_json::from_str(&exec(dir.path(), &["add", "--json", "--", "- bullet item"]))
                .unwrap();
        assert!(dash["id"].as_str().is_some());
        let found: Value =
            serde_json::from_str(&exec(dir.path(), &["search", "--json", "--", "- bullet"]))
                .unwrap();
        assert_eq!(found.as_array().unwrap().len(), 1);
    }

    #[test]
    fn cli_help_and_version_and_errors() {
        let mut help = Vec::new();
        run_with_writer(vec!["--help".into()], &mut help).unwrap();
        assert!(String::from_utf8(help).unwrap().contains("opencopper-cli"));

        let mut ver = Vec::new();
        run_with_writer(vec!["--version".into()], &mut ver).unwrap();
        assert!(
            String::from_utf8(ver)
                .unwrap()
                .contains(env!("CARGO_PKG_VERSION"))
        );

        let dir = tempfile::tempdir().unwrap();
        let mut buf = Vec::new();
        assert!(
            run_with_writer(
                vec![
                    "--data-dir".into(),
                    dir.path().to_string_lossy().into_owned(),
                    "unknown-cmd".into(),
                ],
                &mut buf
            )
            .is_err()
        );
    }

    #[test]
    fn glass_cli_edits_tuning_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = exec(dir.path(), &["glass", "path"]);
        assert!(path.trim().ends_with("glass-tuning.json"));

        assert_eq!(
            exec(dir.path(), &["glass", "set", "dark.veil", "0.62"]).trim(),
            "dark.veil = 0.62"
        );
        assert_eq!(
            exec(dir.path(), &["glass", "get", "dark.veil"]).trim(),
            "0.62"
        );
        exec(dir.path(), &["glass", "set", "dark.tint", "#112233"]);

        let shown: Value = serde_json::from_str(&exec(dir.path(), &["glass", "show"])).unwrap();
        assert_eq!(shown["dark.tint"], "#112233");
        assert_eq!(shown["dark.rim"], 0.09);
        assert_eq!(shown["light.tint"], "#ffffff");
        assert_eq!(shown["light.veil"], 0.72);

        let mut buf = Vec::new();
        assert!(
            run_with_writer(
                vec![
                    "--data-dir".into(),
                    dir.path().to_string_lossy().into_owned(),
                    "glass".into(),
                    "set".into(),
                    "dark.missing".into(),
                    "1".into(),
                ],
                &mut buf
            )
            .is_err()
        );

        exec(dir.path(), &["glass", "reset"]);
        assert_eq!(
            exec(dir.path(), &["glass", "get", "dark.veil"]).trim(),
            "0.58"
        );

        // Missing files read as defaults while `set` creates the data directory.
        let fresh = tempfile::tempdir().unwrap();
        let nested = fresh.path().join("nested");
        assert_eq!(
            exec(&nested, &["glass", "set", "dark.rim", "0.2"]).trim(),
            "dark.rim = 0.2"
        );
        assert!(nested.join("glass-tuning.json").exists());
    }
}
