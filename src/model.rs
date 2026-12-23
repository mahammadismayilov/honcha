use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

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
fn validate_attachment_id(id: &str) -> Result<()> {
    let (uuid, ext) = id.rsplit_once('.').context("Invalid attachment filename")?;
    Uuid::parse_str(uuid).context("Invalid attachment id")?;
    ensure!(
        !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric()),
        "Invalid extension"
    );
    Ok(())
}
pub struct Store {
    pub data: Data,
    pub directory: PathBuf,
}
impl Store {
    pub fn open(directory: PathBuf) -> Result<Self> {
        fs::create_dir_all(&directory)?;
        let file = directory.join("notes.json");
        let data: Data = if file.exists() {
            serde_json::from_slice(&fs::read(&file)?).context("Could not read notes.json. Your file has not been overwritten; restore your backup.")?
        } else {
            Data::default()
        };
        data.validate()?;
        let store = Self { data, directory };
        if !file.exists() {
            store.persist(&store.data)?;
        }
        Ok(store)
    }
    fn persist(&self, data: &Data) -> Result<()> {
        data.validate()?;
        let file = self.directory.join("notes.json");
        let mut temp = tempfile::NamedTempFile::new_in(&self.directory)?;
        temp.write_all(&serde_json::to_vec_pretty(data)?)?;
        temp.as_file().sync_all()?;
        if file.exists() {
            fs::copy(&file, self.directory.join("notes.json.bak"))?;
        }
        temp.persist(&file).map_err(|e| e.error)?;
        Ok(())
    }
    pub fn change(&mut self, f: impl FnOnce(&mut Data) -> Result<()>) -> Result<()> {
        let mut next = self.data.clone();
        f(&mut next)?;
        self.persist(&next)?;
        self.data = next;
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
        let ext = file
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| {
                !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric())
            })
            .unwrap_or("bin");
        let id = format!("{}.{}", Uuid::new_v4(), ext);
        fs::create_dir_all(self.directory.join("attachments"))?;
        fs::copy(file, self.attachment_path(&id)?)?;
        Ok(Attachment {
            id,
            name: file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            size,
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
        self.persist(&backup.data)?;
        self.data = backup.data;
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
}
