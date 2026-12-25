use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Returns the default Honcha data directory.
/// Honors `HONCHA_DATA_DIR` when set to a non-empty value. On first launch
/// after the OpenCopper rename, copies existing notes and attachments from
/// the legacy OpenCopper data directory when the new directory is empty.
pub fn default_data_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("HONCHA_DATA_DIR")
        && !value.is_empty()
        && value.to_str().is_none_or(|s| !s.trim().is_empty())
    {
        return PathBuf::from(value);
    }
    let Some(dirs) = directories::ProjectDirs::from("io", "Honcha", "Honcha") else {
        return PathBuf::from("data");
    };
    let dir = dirs.data_local_dir().to_path_buf();
    if let Some(legacy) = directories::ProjectDirs::from("io", "OpenCopper", "OpenCopper") {
        migrate_legacy_data_dir(&dir, legacy.data_local_dir());
    }
    dir
}

fn migrate_legacy_data_dir(new_dir: &Path, legacy_dir: &Path) {
    if new_dir.join("notes.json").exists() || !legacy_dir.join("notes.json").exists() {
        return;
    }
    if let Err(err) = copy_data_dir(legacy_dir, new_dir) {
        eprintln!(
            "honcha: could not migrate legacy data from {}: {err}",
            legacy_dir.display()
        );
    }
}

fn copy_data_dir(source: &Path, dest: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "instance.lock" || name == "notes.lock" {
            continue;
        }
        let target = dest.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_data_dir(&entry.path(), &target)?;
        } else if file_type.is_file() && !target.exists() {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Section {
    pub id: Uuid,
    pub name: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub size: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    pub id: Uuid,
    pub section_id: Uuid,
    pub text: String,
    pub done: bool,
    pub source: String,
    pub created_at: u64,
    pub attachments: Vec<Attachment>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub active_section: Uuid,
    pub double_shift: bool,
    #[serde(default = "default_toggle_shift")]
    pub right_shift_toggle: bool,
    #[serde(default = "default_tap_interval")]
    pub shift_tap_interval_ms: u32,
    #[serde(default = "default_hold_limit")]
    pub shift_hold_limit_ms: u32,
    pub always_on_top: bool,
    #[serde(default)]
    pub start_with_windows: bool,
    #[serde(default = "default_capture_hotkey")]
    pub capture_hotkey: String,
    #[serde(default = "default_summon_hotkey")]
    pub summon_hotkey: String,
    #[serde(default)]
    pub theme: ThemeMode,
}
fn default_capture_hotkey() -> String {
    "Ctrl+Shift+Space".into()
}
fn default_summon_hotkey() -> String {
    "Ctrl+Alt+Space".into()
}

/// Modifier bits for [`Hotkey`]. Internal to storage; Win32 flags are mapped at registration.
pub const HOTKEY_CTRL: u32 = 1;
pub const HOTKEY_ALT: u32 = 2;
pub const HOTKEY_SHIFT: u32 = 4;
pub const HOTKEY_WIN: u32 = 8;

/// A global chord such as Ctrl+Shift+Space, stored in settings as a label string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u16,
}
fn hotkey_key_name(vk: u16) -> Option<String> {
    let named = match vk {
        0x20 => "Space",
        0x0D => "Enter",
        0x09 => "Tab",
        0x08 => "Backspace",
        0x2E => "Delete",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2D => "Insert",
        0xBC => "Comma",
        0xBE => "Period",
        0xBA => "Semicolon",
        0xDE => "Quote",
        0xDB => "BracketLeft",
        0xDD => "BracketRight",
        0xDC => "Backslash",
        0xBD => "Minus",
        0xBB => "Equal",
        0xBF => "Slash",
        0xC0 => "Backtick",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.into());
    }
    match vk {
        0x41..=0x5A | 0x30..=0x39 => char::from_u32(vk as u32).map(|c| c.to_string()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6F)),
        _ => None,
    }
}
fn hotkey_vk(name: &str) -> Option<u16> {
    let named: &[(&str, u16)] = &[
        ("Space", 0x20),
        ("Enter", 0x0D),
        ("Tab", 0x09),
        ("Backspace", 0x08),
        ("Delete", 0x2E),
        ("Home", 0x24),
        ("End", 0x23),
        ("PageUp", 0x21),
        ("PageDown", 0x22),
        ("Left", 0x25),
        ("Up", 0x26),
        ("Right", 0x27),
        ("Down", 0x28),
        ("Insert", 0x2D),
        ("Comma", 0xBC),
        ("Period", 0xBE),
        ("Semicolon", 0xBA),
        ("Quote", 0xDE),
        ("BracketLeft", 0xDB),
        ("BracketRight", 0xDD),
        ("Backslash", 0xDC),
        ("Minus", 0xBD),
        ("Equal", 0xBB),
        ("Slash", 0xBF),
        ("Backtick", 0xC0),
        ("Escape", 0x1B),
    ];
    if let Some((_, vk)) = named.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(*vk);
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase() as u16),
        (Some('f' | 'F'), Some(_)) if name[1..].chars().all(|c| c.is_ascii_digit()) => {
            let n: u16 = name[1..].parse().ok()?;
            (1..=24).contains(&n).then_some(0x6F + n)
        }
        _ => None,
    }
}
impl Hotkey {
    pub fn parse(label: &str) -> Result<Self> {
        let parts: Vec<&str> = label.split('+').map(str::trim).collect();
        ensure!(
            parts.len() >= 2 && parts.iter().all(|p| !p.is_empty()),
            "Invalid shortcut '{label}'"
        );
        let mut mods = 0;
        for part in &parts[..parts.len() - 1] {
            mods |= if part.eq_ignore_ascii_case("Ctrl") || part.eq_ignore_ascii_case("Control") {
                HOTKEY_CTRL
            } else if part.eq_ignore_ascii_case("Alt") {
                HOTKEY_ALT
            } else if part.eq_ignore_ascii_case("Shift") {
                HOTKEY_SHIFT
            } else if part.eq_ignore_ascii_case("Win") || part.eq_ignore_ascii_case("Super") {
                HOTKEY_WIN
            } else {
                bail!("Invalid shortcut '{label}'");
            };
        }
        let vk = hotkey_vk(parts[parts.len() - 1])
            .ok_or_else(|| anyhow::anyhow!("Invalid shortcut '{label}'"))?;
        let hotkey = Self { mods, vk };
        hotkey.validate()?;
        Ok(hotkey)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.mods & (HOTKEY_CTRL | HOTKEY_ALT | HOTKEY_WIN) != 0,
            "A shortcut needs Ctrl, Alt, or Win"
        );
        ensure!(
            self.vk != 0 && self.vk != 0x1B && hotkey_key_name(self.vk).is_some(),
            "Invalid shortcut key"
        );
        Ok(())
    }
    pub fn label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.mods & HOTKEY_CTRL != 0 {
            parts.push("Ctrl".into());
        }
        if self.mods & HOTKEY_ALT != 0 {
            parts.push("Alt".into());
        }
        if self.mods & HOTKEY_SHIFT != 0 {
            parts.push("Shift".into());
        }
        if self.mods & HOTKEY_WIN != 0 {
            parts.push("Win".into());
        }
        parts.push(hotkey_key_name(self.vk).unwrap_or_default());
        parts.join("+")
    }
    /// Win32 RegisterHotKey modifier flags, with repeat suppression.
    pub fn win32_mods(&self) -> u32 {
        const MOD_ALT: u32 = 0x0001;
        const MOD_CONTROL: u32 = 0x0002;
        const MOD_SHIFT: u32 = 0x0004;
        const MOD_WIN: u32 = 0x0008;
        const MOD_NOREPEAT: u32 = 0x4000;
        let mut mods = MOD_NOREPEAT;
        if self.mods & HOTKEY_CTRL != 0 {
            mods |= MOD_CONTROL;
        }
        if self.mods & HOTKEY_ALT != 0 {
            mods |= MOD_ALT;
        }
        if self.mods & HOTKEY_SHIFT != 0 {
            mods |= MOD_SHIFT;
        }
        if self.mods & HOTKEY_WIN != 0 {
            mods |= MOD_WIN;
        }
        mods
    }
}
fn default_toggle_shift() -> bool {
    true
}
fn default_tap_interval() -> u32 {
    400
}
fn default_hold_limit() -> u32 {
    500
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Data {
    pub version: u32,
    pub sections: Vec<Section>,
    pub notes: Vec<Note>,
    pub settings: Settings,
}
impl Default for Data {
    fn default() -> Self {
        let id = Uuid::new_v4();
        Self {
            version: 1,
            sections: vec![Section {
                id,
                name: "Inbox".into(),
            }],
            notes: vec![],
            settings: Settings {
                active_section: id,
                double_shift: true,
                right_shift_toggle: true,
                shift_tap_interval_ms: 400,
                shift_hold_limit_ms: 500,
                always_on_top: false,
                start_with_windows: false,
                capture_hotkey: default_capture_hotkey(),
                summon_hotkey: default_summon_hotkey(),
                theme: ThemeMode::System,
            },
        }
    }
}
impl Data {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Unsupported backup version");
        ensure!(
            !self.sections.is_empty() && self.sections.len() <= 500 && self.notes.len() <= 50000,
            "Invalid collection size"
        );
        ensure!(
            (150..=1000).contains(&self.settings.shift_tap_interval_ms)
                && (100..=1000).contains(&self.settings.shift_hold_limit_ms),
            "Invalid Shift gesture timing"
        );
        let capture =
            Hotkey::parse(&self.settings.capture_hotkey).context("Invalid capture shortcut")?;
        let summon =
            Hotkey::parse(&self.settings.summon_hotkey).context("Invalid show shortcut")?;
        ensure!(capture != summon, "Capture and show shortcuts must differ");
        let mut sections = HashSet::new();
        for s in &self.sections {
            ensure!(
                sections.insert(s.id) && !s.name.trim().is_empty() && s.name.len() <= 160,
                "Invalid section"
            );
        }
        ensure!(
            sections.contains(&self.settings.active_section),
            "Invalid active section"
        );
        let mut notes = HashSet::new();
        for n in &self.notes {
            ensure!(
                notes.insert(n.id)
                    && sections.contains(&n.section_id)
                    && n.text.len() <= 800000
                    && n.source.len() <= 1000,
                "Invalid note"
            );
            for a in &n.attachments {
                validate_attachment_id(&a.id)?;
                ensure!(
                    a.name.len() <= 1000 && a.size <= 50 * 1024 * 1024,
                    "Invalid attachment"
                );
            }
        }
        Ok(())
    }
    pub fn selected_text(&self, ids: &HashSet<Uuid>) -> String {
        let notes: Vec<_> = self.notes.iter().filter(|n| ids.contains(&n.id)).collect();
        if notes.len() == 1 {
            return notes[0].text.clone();
        }
        notes
            .iter()
            .map(|n| format!("- {}", n.text.replace('\n', "\n  ")))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
/// Lowercase-safe file extension for a stored attachment id: the source
/// extension lowercased when it is short ASCII alphanumeric, else "bin".
fn safe_extension(source: &Path) -> String {
    source
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "bin".to_string())
}
/// Display name for an attachment: file name component only (capped at 1000
/// UTF-8 bytes so it always passes `Data::validate`), else "Attachment".
fn display_name(source: &Path) -> String {
    let raw = source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if raw.trim().is_empty() {
        return "Attachment".into();
    }
    if raw.len() <= 1000 {
        return raw;
    }
    let mut end = 1000;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    let truncated = &raw[..end];
    if truncated.trim().is_empty() {
        "Attachment".into()
    } else {
        truncated.to_string()
    }
}
fn validate_attachment_id(id: &str) -> Result<()> {
    let (uuid, ext) = id.rsplit_once('.').context("Invalid attachment filename")?;
    Uuid::parse_str(uuid).context("Invalid attachment id")?;
    ensure!(
        !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric()),
        "Invalid extension"
    );
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: SystemTime,
    len: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: meta.modified().ok()?,
        len: meta.len(),
    })
}

struct FileLock(File);

impl FileLock {
    fn open_lock_file(directory: &Path) -> Result<File> {
        fs::create_dir_all(directory)?;
        OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(directory.join("notes.lock"))
            .context("Could not open notes.lock")
    }
    fn exclusive(directory: &Path) -> Result<Self> {
        let file = Self::open_lock_file(directory)?;
        file.lock_exclusive()
            .context("Could not acquire exclusive lock on notes.lock")?;
        Ok(Self(file))
    }
    fn shared(directory: &Path) -> Result<Self> {
        let file = Self::open_lock_file(directory)?;
        file.lock_shared()
            .context("Could not acquire shared lock on notes.lock")?;
        Ok(Self(file))
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn read_data(file: &Path) -> Result<Data> {
    let data: Data = serde_json::from_slice(&fs::read(file)?).context(
        "Could not read notes.json. Your file has not been overwritten; restore your backup.",
    )?;
    data.validate()?;
    Ok(data)
}

pub struct Store {
    pub data: Data,
    pub directory: PathBuf,
    stamp: Option<FileStamp>,
}
impl Store {
    pub fn open(directory: PathBuf) -> Result<Self> {
        fs::create_dir_all(&directory)?;
        let _lock = FileLock::exclusive(&directory)?;
        let file = directory.join("notes.json");
        if file.exists() {
            let data = read_data(&file)?;
            let stamp = file_stamp(&file);
            Ok(Self {
                data,
                directory,
                stamp,
            })
        } else {
            let data = Data::default();
            data.validate()?;
            let mut store = Self {
                data,
                directory,
                stamp: None,
            };
            store.stamp = store.persist(&store.data)?;
            Ok(store)
        }
    }
    fn persist(&self, data: &Data) -> Result<Option<FileStamp>> {
        data.validate()?;
        let file = self.directory.join("notes.json");
        let mut temp = tempfile::NamedTempFile::new_in(&self.directory)?;
        temp.write_all(&serde_json::to_vec_pretty(data)?)?;
        temp.as_file().sync_all()?;
        if file.exists() {
            fs::copy(&file, self.directory.join("notes.json.bak"))?;
        }
        temp.persist(&file).map_err(|e| e.error)?;
        Ok(file_stamp(&file))
    }
    /// Reloads `notes.json` from disk when its `(modified, len)` changed since
    /// this `Store` last read or wrote it. Returns `Ok(true)` if reloaded.
    pub fn reload_if_changed(&mut self) -> Result<bool> {
        let file = self.directory.join("notes.json");
        let current = file_stamp(&file);
        if current == self.stamp || current.is_none() {
            return Ok(false);
        }
        let _lock = FileLock::shared(&self.directory)?;
        let locked_stamp = file_stamp(&file);
        if locked_stamp == self.stamp || locked_stamp.is_none() {
            return Ok(false);
        }
        let data = read_data(&file)?;
        self.data = data;
        self.stamp = locked_stamp;
        Ok(true)
    }
    pub fn change(&mut self, f: impl FnOnce(&mut Data) -> Result<()>) -> Result<()> {
        self.change_if(|d| {
            f(d)?;
            Ok(true)
        })
    }
    fn change_if(&mut self, f: impl FnOnce(&mut Data) -> Result<bool>) -> Result<()> {
        let _lock = FileLock::exclusive(&self.directory)?;
        let file = self.directory.join("notes.json");
        // Unconditionally reload under the exclusive lock so same-tick,
        // same-length external writes cannot be missed by NTFS mtime granularity.
        if file.exists() {
            let latest = read_data(&file)?;
            self.data = latest;
            self.stamp = file_stamp(&file);
        }
        let mut next = self.data.clone();
        if !f(&mut next)? {
            return Ok(());
        }
        let stamp = self.persist(&next)?;
        self.data = next;
        self.stamp = stamp;
        Ok(())
    }
    pub fn add(
        &mut self,
        text: String,
        source: String,
        attachments: Vec<Attachment>,
    ) -> Result<Uuid> {
        ensure!(
            !text.trim().is_empty() || !attachments.is_empty(),
            "Write a note or attach a file first"
        );
        let id = Uuid::new_v4();
        self.change(|d| {
            d.notes.push(Note {
                id,
                section_id: d.settings.active_section,
                text: text.trim().into(),
                done: false,
                source,
                created_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
                attachments,
            });
            Ok(())
        })?;
        Ok(id)
    }
    pub fn merge(&mut self, ids: &HashSet<Uuid>) -> Result<()> {
        self.change(|d| {
            let notes: Vec<_> = d
                .notes
                .iter()
                .filter(|n| ids.contains(&n.id))
                .cloned()
                .collect();
            ensure!(notes.len() >= 2, "Select at least two notes");
            let mut merged = notes[0].clone();
            merged.text = notes
                .iter()
                .map(|n| n.text.as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            merged.done = false;
            let mut files = HashSet::new();
            merged.attachments = notes
                .iter()
                .flat_map(|n| n.attachments.clone())
                .filter(|a| files.insert(a.id.clone()))
                .collect();
            d.notes
                .retain(|n| !ids.contains(&n.id) || n.id == merged.id);
            if let Some(n) = d.notes.iter_mut().find(|n| n.id == merged.id) {
                *n = merged;
            }
            Ok(())
        })
    }
    pub fn set_done(&mut self, note_id: Uuid, done: bool) -> Result<()> {
        self.change(|d| {
            let note = d
                .notes
                .iter_mut()
                .find(|n| n.id == note_id)
                .ok_or_else(|| anyhow::anyhow!("Note not found"))?;
            note.done = done;
            Ok(())
        })
    }
    pub fn delete_note(&mut self, note_id: Uuid) -> Result<()> {
        self.change(|d| {
            let before = d.notes.len();
            d.notes.retain(|n| n.id != note_id);
            ensure!(d.notes.len() < before, "Note not found");
            Ok(())
        })
    }
    /// Matches a section by exact UUID or case-insensitive name.
    pub fn resolve_section(&self, name_or_id: &str) -> Option<Uuid> {
        let trimmed = name_or_id.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Ok(id) = Uuid::parse_str(trimmed) {
            return self.data.sections.iter().find(|s| s.id == id).map(|s| s.id);
        }
        let needle = trimmed.to_lowercase();
        self.data
            .sections
            .iter()
            .find(|s| s.name.to_lowercase() == needle)
            .map(|s| s.id)
    }
    /// Matches a note by exact UUID or unique lowercase prefix (at least 6 chars).
    pub fn resolve_note(&self, id_or_prefix: &str) -> Result<Uuid> {
        let trimmed = id_or_prefix.trim();
        ensure!(!trimmed.is_empty(), "Enter a note id or prefix");
        if let Ok(id) = Uuid::parse_str(trimmed) {
            return self
                .data
                .notes
                .iter()
                .find(|n| n.id == id)
                .map(|n| n.id)
                .ok_or_else(|| anyhow::anyhow!("Note not found"));
        }
        let prefix = trimmed.to_lowercase();
        ensure!(
            prefix.len() >= 6,
            "Note id prefix must be at least 6 characters"
        );
        let matches: Vec<Uuid> = self
            .data
            .notes
            .iter()
            .filter(|n| {
                n.id.to_string().starts_with(&prefix)
                    || (!prefix.contains('-') && n.id.simple().to_string().starts_with(&prefix))
            })
            .map(|n| n.id)
            .collect();
        match matches.len() {
            1 => Ok(matches[0]),
            0 => bail!("Note not found: {trimmed}"),
            count => bail!("Ambiguous note id prefix '{trimmed}' ({count} matches)"),
        }
    }
    /// Move one note to `target_section`. `before`: Some(other) inserts
    /// immediately before that note (which must belong to `target_section`);
    /// None appends to the end of `target_section`.
    pub fn move_note(
        &mut self,
        note_id: Uuid,
        target_section: Uuid,
        before: Option<Uuid>,
    ) -> Result<()> {
        self.change_if(|d| {
            ensure!(
                d.sections.iter().any(|s| s.id == target_section),
                "Section not found"
            );
            let current_pos = d
                .notes
                .iter()
                .position(|n| n.id == note_id)
                .ok_or_else(|| anyhow::anyhow!("Note not found"))?;
            if let Some(other) = before {
                let target = d
                    .notes
                    .iter()
                    .find(|n| n.id == other)
                    .ok_or_else(|| anyhow::anyhow!("Target note is not in that section"))?;
                ensure!(
                    target.section_id == target_section,
                    "Target note is not in that section"
                );
                if other == note_id {
                    return Ok(false);
                }
            }
            // Short-circuit semantic no-op moves so we do not rewrite notes.json
            // or overwrite notes.json.bak with identical contents.
            if d.notes[current_pos].section_id == target_section {
                let next_in_section = d.notes[current_pos + 1..]
                    .iter()
                    .find(|n| n.section_id == target_section)
                    .map(|n| n.id);
                if next_in_section == before {
                    return Ok(false);
                }
            }
            let mut note = d.notes.remove(current_pos);
            note.section_id = target_section;
            let insert_at = match before {
                Some(other) => d
                    .notes
                    .iter()
                    .position(|n| n.id == other)
                    .ok_or_else(|| anyhow::anyhow!("Target note is not in that section"))?,
                None => d.notes.len(),
            };
            d.notes.insert(insert_at, note);
            Ok(true)
        })
    }
    pub fn attachment_path(&self, id: &str) -> Result<PathBuf> {
        validate_attachment_id(id)?;
        Ok(self.directory.join("attachments").join(id))
    }
    pub fn attach(&self, file: &Path) -> Result<Attachment> {
        let size = fs::metadata(file)?.len();
        ensure!(
            file.is_file() && size <= 50 * 1024 * 1024,
            "Files must be smaller than 50 MB"
        );
        let id = format!("{}.{}", Uuid::new_v4(), safe_extension(file));
        fs::create_dir_all(self.directory.join("attachments"))?;
        fs::copy(file, self.attachment_path(&id)?)?;
        Ok(Attachment {
            id,
            name: display_name(file),
            size,
        })
    }
    /// Copy bytes into the attachments folder with a safe, unique id.
    /// `name` is the display filename (clipboard images: "Pasted image.png").
    /// Rejects empty payloads and payloads over 50 MB.
    pub fn attach_bytes(&self, name: &str, bytes: &[u8]) -> Result<Attachment> {
        ensure!(!bytes.is_empty(), "File is empty");
        ensure!(
            bytes.len() as u64 <= 50 * 1024 * 1024,
            "Files must be smaller than 50 MB"
        );
        let source = Path::new(name);
        let id = format!("{}.{}", Uuid::new_v4(), safe_extension(source));
        fs::create_dir_all(self.directory.join("attachments"))?;
        fs::write(self.attachment_path(&id)?, bytes)?;
        Ok(Attachment {
            id,
            name: display_name(source),
            size: bytes.len() as u64,
        })
    }
    pub fn export(&self, file: &Path) -> Result<()> {
        #[derive(Serialize)]
        struct Backup<'a> {
            data: &'a Data,
            files: Vec<(String, Vec<u8>)>,
        }
        let mut files = Vec::new();
        let mut seen = HashSet::new();
        for a in self.data.notes.iter().flat_map(|n| &n.attachments) {
            if seen.insert(&a.id) {
                files.push((a.id.clone(), fs::read(self.attachment_path(&a.id)?)?));
            }
        }
        let mut temp =
            tempfile::NamedTempFile::new_in(file.parent().context("Invalid backup location")?)?;
        serde_json::to_writer(
            &mut temp,
            &Backup {
                data: &self.data,
                files,
            },
        )?;
        temp.as_file().sync_all()?;
        temp.persist(file).map_err(|e| e.error)?;
        Ok(())
    }
    pub fn import(&mut self, file: &Path) -> Result<()> {
        #[derive(Deserialize)]
        struct Backup {
            data: Data,
            files: Vec<(String, Vec<u8>)>,
        }
        ensure!(
            fs::metadata(file)?.len() <= 250 * 1024 * 1024,
            "Backup exceeds 250 MB"
        );
        let mut backup: Backup = serde_json::from_slice(&fs::read(file)?)?;
        backup.data.validate()?;
        let mut files = std::collections::HashMap::new();
        for (id, bytes) in backup.files {
            validate_attachment_id(&id)?;
            ensure!(bytes.len() <= 50 * 1024 * 1024, "Attachment too large");
            ensure!(files.insert(id, bytes).is_none(), "Duplicate attachment");
        }
        for a in backup.data.notes.iter().flat_map(|n| &n.attachments) {
            ensure!(
                files.get(&a.id).is_some_and(|b| b.len() as u64 == a.size),
                "Missing or damaged attachment"
            );
        }
        let mut remap = std::collections::HashMap::new();
        fs::create_dir_all(self.directory.join("attachments"))?;
        for (id, bytes) in files {
            let ext = id.rsplit_once('.').unwrap().1;
            let new_id = format!("{}.{}", Uuid::new_v4(), ext);
            fs::write(self.attachment_path(&new_id)?, bytes)?;
            remap.insert(id, new_id);
        }
        for a in backup
            .data
            .notes
            .iter_mut()
            .flat_map(|n| &mut n.attachments)
        {
            a.id = remap[&a.id].clone();
        }
        let _lock = FileLock::exclusive(&self.directory)?;
        let stamp = self.persist(&backup.data)?;
        self.data = backup.data;
        self.stamp = stamp;
        Ok(())
    }
    pub fn section(&mut self, name: String) -> Result<()> {
        if name.trim().is_empty() {
            bail!("Enter a section name");
        }
        self.change(|d| {
            let id = Uuid::new_v4();
            d.sections.push(Section {
                id,
                name: name.trim().into(),
            });
            d.settings.active_section = id;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_gesture_preferences_load_and_new_preferences_persist() {
        let dir = tempfile::tempdir().unwrap();
        let mut json = serde_json::to_value(Data::default()).unwrap();
        let settings = json["settings"].as_object_mut().unwrap();
        settings.insert("double_shift".into(), serde_json::Value::Bool(false));
        for key in [
            "right_shift_toggle",
            "shift_tap_interval_ms",
            "shift_hold_limit_ms",
            "start_with_windows",
            "capture_hotkey",
            "summon_hotkey",
        ] {
            settings.remove(key);
        }
        fs::write(
            dir.path().join("notes.json"),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        assert!(!store.data.settings.double_shift);
        assert!(store.data.settings.right_shift_toggle);
        assert!(!store.data.settings.start_with_windows);
        assert_eq!(store.data.settings.capture_hotkey, "Ctrl+Shift+Space");
        assert_eq!(store.data.settings.summon_hotkey, "Ctrl+Alt+Space");
        assert_eq!(store.data.settings.shift_tap_interval_ms, 400);
        store
            .change(|d| {
                d.settings.right_shift_toggle = false;
                d.settings.shift_tap_interval_ms = 600;
                Ok(())
            })
            .unwrap();
        let reopened = Store::open(dir.path().into()).unwrap();
        assert!(!reopened.data.settings.right_shift_toggle);
        assert_eq!(reopened.data.settings.shift_tap_interval_ms, 600);
        assert!(
            store
                .change(|d| {
                    d.settings.shift_tap_interval_ms = 0;
                    Ok(())
                })
                .is_err()
        );
    }
    #[test]
    fn hotkey_parse_label_roundtrip_and_validation() {
        let capture = Hotkey::parse("Ctrl+Shift+Space").unwrap();
        assert_eq!(capture.mods, HOTKEY_CTRL | HOTKEY_SHIFT);
        assert_eq!(capture.vk, 0x20);
        assert_eq!(capture.label(), "Ctrl+Shift+Space");
        assert_eq!(Hotkey::parse(&capture.label()).unwrap(), capture);
        let f4 = Hotkey::parse("alt+f4").unwrap();
        assert_eq!(f4.label(), "Alt+F4");
        assert_eq!(f4.vk, 0x73);
        assert!(Hotkey::parse("A").is_err(), "plain key must be rejected");
        assert!(
            Hotkey::parse("Shift+A").is_err(),
            "Shift alone must be rejected"
        );
        assert!(Hotkey::parse("Ctrl+Nope").is_err());
        assert!(Hotkey::parse("Ctrl+Escape").is_err());
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        assert!(
            s.change(|d| {
                d.settings.summon_hotkey = d.settings.capture_hotkey.clone();
                Ok(())
            })
            .is_err(),
            "identical capture and summon chords must be rejected"
        );
        assert!(
            s.change(|d| {
                d.settings.capture_hotkey = "Win+K".into();
                Ok(())
            })
            .is_ok()
        );
    }
    #[test]
    fn persistence_and_merge_preserve_prompt_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let a = s
            .add("First\ncontinued".into(), "Browser".into(), vec![])
            .unwrap();
        let b = s.add("Second".into(), "".into(), vec![]).unwrap();
        let ids = HashSet::from([a, b]);
        assert_eq!(s.data.selected_text(&ids), "- First\n  continued\n- Second");
        s.merge(&ids).unwrap();
        drop(s);
        let s = Store::open(dir.path().into()).unwrap();
        assert_eq!(s.data.notes.len(), 1);
        assert_eq!(s.data.notes[0].text, "First\ncontinued\n\nSecond");
    }
    #[test]
    fn invalid_change_does_not_modify_memory_or_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let old = fs::read(s.directory.join("notes.json")).unwrap();
        assert!(
            s.change(|d| {
                d.sections.clear();
                Ok(())
            })
            .is_err()
        );
        assert_eq!(s.data.sections.len(), 1);
        assert_eq!(old, fs::read(s.directory.join("notes.json")).unwrap());
    }
    #[test]
    fn backup_restores_attachments_and_rejects_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().join("data")).unwrap();
        let file = dir.path().join("sample.txt");
        fs::write(&file, "useful context").unwrap();
        let a = s.attach(&file).unwrap();
        s.add("Prompt".into(), "".into(), vec![a]).unwrap();
        let backup = dir.path().join("backup.json");
        s.export(&backup).unwrap();
        let mut restored = Store::open(dir.path().join("restored")).unwrap();
        restored.import(&backup).unwrap();
        let path = restored
            .attachment_path(&restored.data.notes[0].attachments[0].id)
            .unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "useful context");
        fs::write(&backup, "{}").unwrap();
        assert!(restored.import(&backup).is_err());
        assert_eq!(restored.data.notes.len(), 1);
    }
    #[test]
    fn attach_bytes_saves_png_and_reports_size() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        let bytes = [0x89, b'P', b'N', b'G', 1, 2, 3];
        let a = s.attach_bytes("Pasted image.png", &bytes).unwrap();
        assert_eq!(a.name, "Pasted image.png");
        assert_eq!(a.size, bytes.len() as u64);
        assert!(a.id.ends_with(".png"));
        let path = s.attachment_path(&a.id).unwrap();
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    #[test]
    fn attach_bytes_rejects_empty_and_oversize() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        assert_eq!(
            s.attach_bytes("x.png", &[]).unwrap_err().to_string(),
            "File is empty"
        );
        let big = vec![0u8; 50 * 1024 * 1024 + 1];
        assert_eq!(
            s.attach_bytes("x.png", &big).unwrap_err().to_string(),
            "Files must be smaller than 50 MB"
        );
    }
    #[test]
    fn attach_bytes_strips_display_name_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let a = s.attach_bytes("some/dir/Shot.PNG", b"data").unwrap();
        assert_eq!(a.name, "Shot.PNG");
        assert!(a.id.ends_with(".png"));
        let b = s.attach_bytes("", b"data").unwrap();
        assert_eq!(b.name, "Attachment");
        assert!(b.id.ends_with(".bin"));
        // Names longer than 1000 bytes truncate cleanly and pass Data::validate.
        let long_name = format!("{}.png", "a".repeat(1200));
        let c = s.attach_bytes(&long_name, b"data").unwrap();
        assert!(c.name.len() <= 1000);
        assert!(c.id.ends_with(".png"));
        s.add("Long name note".into(), "".into(), vec![c]).unwrap();
    }
    #[test]
    fn backup_roundtrip_keeps_attach_bytes_attachment() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().join("data")).unwrap();
        let a = s.attach_bytes("Pasted image.png", b"png-bytes").unwrap();
        s.add("With image".into(), "".into(), vec![a]).unwrap();
        let backup = dir.path().join("backup.json");
        s.export(&backup).unwrap();
        let mut restored = Store::open(dir.path().join("restored")).unwrap();
        restored.import(&backup).unwrap();
        let path = restored
            .attachment_path(&restored.data.notes[0].attachments[0].id)
            .unwrap();
        assert_eq!(fs::read(path).unwrap(), b"png-bytes");
    }
    #[test]
    fn corrupt_notes_are_never_overwritten_and_paths_cannot_escape() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("notes.json"), "broken").unwrap();
        assert!(Store::open(dir.path().into()).is_err());
        assert_eq!(
            fs::read_to_string(dir.path().join("notes.json")).unwrap(),
            "broken"
        );
        assert!(validate_attachment_id("../../secret.txt").is_err());
    }
    fn section_note_texts(data: &Data, section: Uuid) -> Vec<&str> {
        data.notes
            .iter()
            .filter(|n| n.section_id == section)
            .map(|n| n.text.as_str())
            .collect()
    }
    #[test]
    fn move_note_reorders_within_section_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let section = s.data.sections[0].id;
        let a = s.add("A".into(), "".into(), vec![]).unwrap();
        let b = s.add("B".into(), "".into(), vec![]).unwrap();
        let c = s.add("C".into(), "".into(), vec![]).unwrap();
        s.move_note(c, section, Some(a)).unwrap();
        assert_eq!(section_note_texts(&s.data, section), ["C", "A", "B"]);
        s.move_note(a, section, Some(b)).unwrap();
        assert_eq!(section_note_texts(&s.data, section), ["C", "A", "B"]);
        drop(s);
        let s = Store::open(dir.path().into()).unwrap();
        assert_eq!(section_note_texts(&s.data, section), ["C", "A", "B"]);
    }
    #[test]
    fn move_note_moves_across_sections_and_preserves_others() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let first = s.data.sections[0].id;
        let a = s.add("A".into(), "".into(), vec![]).unwrap();
        let _b = s.add("B".into(), "".into(), vec![]).unwrap();
        s.section("Later".into()).unwrap();
        let second = s.data.sections[1].id;
        let x = s.add("X".into(), "".into(), vec![]).unwrap();
        let y = s.add("Y".into(), "".into(), vec![]).unwrap();
        s.move_note(a, second, Some(y)).unwrap();
        assert_eq!(section_note_texts(&s.data, first), ["B"]);
        assert_eq!(section_note_texts(&s.data, second), ["X", "A", "Y"]);
        let moved = s.data.notes.iter().find(|n| n.id == a).unwrap();
        assert_eq!(moved.section_id, second);
        assert_eq!(s.data.notes.iter().find(|n| n.id == x).unwrap().text, "X");
    }
    #[test]
    fn move_note_to_end_and_empty_section() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let first = s.data.sections[0].id;
        let a = s.add("A".into(), "".into(), vec![]).unwrap();
        s.add("B".into(), "".into(), vec![]).unwrap();
        s.section("Empty".into()).unwrap();
        let empty = s.data.sections[1].id;
        s.move_note(a, empty, None).unwrap();
        assert_eq!(section_note_texts(&s.data, empty), ["A"]);
        assert_eq!(section_note_texts(&s.data, first), ["B"]);
        let b = s.data.notes.iter().find(|n| n.text == "B").unwrap().id;
        s.move_note(b, empty, None).unwrap();
        assert_eq!(section_note_texts(&s.data, empty), ["A", "B"]);
    }
    #[test]
    fn move_note_rejects_bad_ids_and_foreign_before() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let first = s.data.sections[0].id;
        let a = s.add("A".into(), "".into(), vec![]).unwrap();
        s.section("Later".into()).unwrap();
        let second = s.data.sections[1].id;
        let x = s.add("X".into(), "".into(), vec![]).unwrap();
        let before = fs::read(s.directory.join("notes.json")).unwrap();
        assert_eq!(
            s.move_note(Uuid::new_v4(), first, None)
                .unwrap_err()
                .to_string(),
            "Note not found"
        );
        assert_eq!(
            s.move_note(a, Uuid::new_v4(), None)
                .unwrap_err()
                .to_string(),
            "Section not found"
        );
        assert_eq!(
            s.move_note(a, first, Some(x)).unwrap_err().to_string(),
            "Target note is not in that section"
        );
        assert_eq!(
            s.move_note(a, first, Some(Uuid::new_v4()))
                .unwrap_err()
                .to_string(),
            "Target note is not in that section"
        );
        assert_eq!(second, s.data.sections[1].id);
        assert_eq!(before, fs::read(s.directory.join("notes.json")).unwrap());
        assert_eq!(section_note_texts(&s.data, first), ["A"]);
    }
    #[test]
    fn move_note_before_self_is_noop_and_backup_keeps_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let first = s.data.sections[0].id;
        let a = s.add("A".into(), "".into(), vec![]).unwrap();
        let b = s.add("B".into(), "".into(), vec![]).unwrap();
        s.section("Other".into()).unwrap();
        let other = s.data.sections[1].id;
        // Self-target in a mismatched section must be rejected.
        assert_eq!(
            s.move_note(b, other, Some(b)).unwrap_err().to_string(),
            "Target note is not in that section"
        );
        // No-op moves in the same section must not overwrite notes.json.bak.
        let bak_path = s.directory.join("notes.json.bak");
        fs::write(&bak_path, "sentinel-bak").unwrap();
        s.move_note(b, first, Some(b)).unwrap();
        s.move_note(a, first, Some(b)).unwrap();
        s.move_note(b, first, None).unwrap();
        assert_eq!(fs::read_to_string(&bak_path).unwrap(), "sentinel-bak");
        assert_eq!(section_note_texts(&s.data, first), ["A", "B"]);
        s.move_note(b, first, Some(a)).unwrap();
        let backup = dir.path().join("backup.json");
        s.export(&backup).unwrap();
        let mut restored = Store::open(dir.path().join("restored")).unwrap();
        restored.import(&backup).unwrap();
        assert_eq!(
            section_note_texts(&restored.data, restored.data.sections[0].id),
            ["B", "A"]
        );
    }
    #[test]
    fn complete_move_and_section_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let id = s.add("A task".into(), "".into(), vec![]).unwrap();
        s.section("Research".into()).unwrap();
        s.change(|d| {
            d.notes[0].done = true;
            d.notes[0].section_id = d.settings.active_section;
            Ok(())
        })
        .unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        assert!(
            s.data
                .notes
                .iter()
                .any(|n| n.id == id && n.done && n.section_id == s.data.settings.active_section)
        );
    }
    #[test]
    fn theme_mode_serde_roundtrip_and_legacy_default() {
        for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
            let encoded = serde_json::to_string(&mode).unwrap();
            let decoded: ThemeMode = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, mode);
        }
        assert_eq!(
            serde_json::to_string(&ThemeMode::System).unwrap(),
            "\"system\""
        );
        assert_eq!(
            serde_json::to_string(&ThemeMode::Light).unwrap(),
            "\"light\""
        );
        assert_eq!(serde_json::to_string(&ThemeMode::Dark).unwrap(), "\"dark\"");

        let dir = tempfile::tempdir().unwrap();
        let mut json = serde_json::to_value(Data::default()).unwrap();
        json["settings"].as_object_mut().unwrap().remove("theme");
        fs::write(
            dir.path().join("notes.json"),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        assert_eq!(store.data.settings.theme, ThemeMode::System);
        store
            .change(|d| {
                d.settings.theme = ThemeMode::Dark;
                Ok(())
            })
            .unwrap();
        let reopened = Store::open(dir.path().into()).unwrap();
        assert_eq!(reopened.data.settings.theme, ThemeMode::Dark);
    }
    #[test]
    fn concurrent_stores_reload_and_do_not_clobber_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Store::open(dir.path().into()).unwrap();
        let mut b = Store::open(dir.path().into()).unwrap();

        assert!(!a.reload_if_changed().unwrap());
        assert!(dir.path().join("notes.lock").exists());

        let id_a = a.add("From store A".into(), "A".into(), vec![]).unwrap();
        // B must observe A's write via reload_if_changed.
        assert!(b.reload_if_changed().unwrap());
        assert!(!b.reload_if_changed().unwrap());
        assert!(b.data.notes.iter().any(|n| n.id == id_a));

        // Now mutate through A and B without calling reload_if_changed on B first.
        let id_a2 = a.add("Second from A".into(), "A".into(), vec![]).unwrap();
        let id_b = b.add("From store B".into(), "B".into(), vec![]).unwrap();

        assert!(a.reload_if_changed().unwrap());
        let ids: HashSet<Uuid> = a.data.notes.iter().map(|n| n.id).collect();
        assert!(ids.contains(&id_a));
        assert!(ids.contains(&id_a2));
        assert!(ids.contains(&id_b));
        assert_eq!(a.data.notes.len(), 3);
    }
    #[test]
    fn set_done_delete_note_and_resolvers() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let inbox = s.data.sections[0].id;
        assert_eq!(s.resolve_section("inbox"), Some(inbox));
        assert_eq!(s.resolve_section("INBOX"), Some(inbox));
        assert_eq!(s.resolve_section(&inbox.to_string()), Some(inbox));
        assert_eq!(s.resolve_section("missing"), None);

        let id = s.add("Task one".into(), "".into(), vec![]).unwrap();
        let prefix = &id.to_string()[..8];
        assert_eq!(s.resolve_note(&id.to_string()).unwrap(), id);
        assert_eq!(s.resolve_note(prefix).unwrap(), id);
        assert_eq!(s.resolve_note(&prefix.to_uppercase()).unwrap(), id);
        assert!(s.resolve_note("abc").is_err());
        assert!(s.resolve_note("00000000").is_err());

        s.set_done(id, true).unwrap();
        assert!(s.data.notes[0].done);
        s.set_done(id, false).unwrap();
        assert!(!s.data.notes[0].done);

        s.delete_note(id).unwrap();
        assert!(s.data.notes.is_empty());
        assert!(s.delete_note(id).is_err());

        // Ambiguous prefix detection with a synthetic pair of notes.
        let id1 = Uuid::parse_str("abcdef01-0000-4000-8000-000000000001").unwrap();
        let id2 = Uuid::parse_str("abcdef01-0000-4000-8000-000000000002").unwrap();
        s.change(|d| {
            for id in [id1, id2] {
                d.notes.push(Note {
                    id,
                    section_id: inbox,
                    text: "dup".into(),
                    done: false,
                    source: "".into(),
                    created_at: 1,
                    attachments: vec![],
                });
            }
            Ok(())
        })
        .unwrap();
        let err = s.resolve_note("abcdef01").unwrap_err().to_string();
        assert!(err.contains("Ambiguous"), "unexpected error: {err}");
    }
    #[test]
    fn default_data_dir_returns_non_empty_path() {
        let dir = default_data_dir();
        assert!(!dir.as_os_str().is_empty());
    }
    #[test]
    fn migrates_legacy_opencopper_data_once() {
        let legacy = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        fs::write(legacy.path().join("notes.json"), r#"{"version":1}"#).unwrap();
        fs::write(legacy.path().join("instance.lock"), b"").unwrap();
        fs::create_dir_all(legacy.path().join("attachments")).unwrap();
        fs::write(legacy.path().join("attachments/a.png"), b"png").unwrap();

        migrate_legacy_data_dir(new.path(), legacy.path());
        assert_eq!(
            fs::read_to_string(new.path().join("notes.json")).unwrap(),
            r#"{"version":1}"#
        );
        assert_eq!(
            fs::read(new.path().join("attachments/a.png")).unwrap(),
            b"png"
        );
        assert!(!new.path().join("instance.lock").exists());

        // Existing new data is never overwritten by a later launch.
        fs::write(new.path().join("notes.json"), r#"{"version":2}"#).unwrap();
        migrate_legacy_data_dir(new.path(), legacy.path());
        assert_eq!(
            fs::read_to_string(new.path().join("notes.json")).unwrap(),
            r#"{"version":2}"#
        );
    }
    #[test]
    fn move_note_handles_concurrent_delete_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Store::open(dir.path().into()).unwrap();
        let sec = a.data.sections[0].id;
        let n1 = a.add("First".into(), "".into(), vec![]).unwrap();
        let n2 = a.add("Second".into(), "".into(), vec![]).unwrap();

        let mut b = Store::open(dir.path().into()).unwrap();
        // Store B deletes n1 externally, then Store A (with stale memory) tries to move it.
        b.delete_note(n1).unwrap();
        let err = a.move_note(n1, sec, Some(n2)).unwrap_err().to_string();
        assert_eq!(err, "Note not found");
        // Store A also survives moving a live note before a concurrently deleted target.
        let n3 = b.add("Third".into(), "".into(), vec![]).unwrap();
        b.delete_note(n2).unwrap();
        let err = a.move_note(n3, sec, Some(n2)).unwrap_err().to_string();
        assert_eq!(err, "Target note is not in that section");
    }
}
