//! Dev-only live reload of Liquid Glass tuning values.
//!
//! Enabled by `--glass-tuner[=PATH]` or `OPENCOPPER_GLASS_TUNING=PATH`.
//! The file is re-read while the app runs; valid edits publish a new tuning
//! state to the palette and lens compositor without a restart.

use opencopper::glass_tuning::{GlassTuning, default_json_text, tuning_path};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(120);

static CURRENT: OnceLock<RwLock<Option<Arc<GlassTuning>>>> = OnceLock::new();

fn cell() -> &'static RwLock<Option<Arc<GlassTuning>>> {
    CURRENT.get_or_init(|| RwLock::new(None))
}

/// Tuning currently in effect, or `None` when live tuning is off.
pub fn current() -> Option<Arc<GlassTuning>> {
    cell().read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn publish(value: Option<Arc<GlassTuning>>) {
    *cell().write().unwrap_or_else(|e| e.into_inner()) = value;
}

/// Path requested through the environment or command line.
pub fn requested_path(data_dir: &Path) -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("OPENCOPPER_GLASS_TUNING")
        && !value.is_empty()
    {
        if value == "1" {
            return Some(tuning_path(data_dir));
        }
        return Some(PathBuf::from(value));
    }
    let args: Vec<String> = std::env::args().collect();
    let mut requested = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--glass-tuner" {
            let mut path = tuning_path(data_dir);
            if let Some(next) = args.get(i + 1)
                && !next.starts_with("--")
            {
                path = PathBuf::from(next);
                i += 1;
            }
            requested = Some(path);
        } else if let Some(value) = arg.strip_prefix("--glass-tuner=")
            && !value.is_empty()
        {
            requested = Some(PathBuf::from(value));
        }
        i += 1;
    }
    requested
}

/// Result of one live reload check.
pub enum Poll {
    Unchanged,
    Reloaded(Arc<GlassTuning>),
    Error(String),
}

/// File watcher state held by the main window.
pub struct Tuner {
    path: PathBuf,
    current: Arc<GlassTuning>,
    last_text: Option<String>,
    missing: bool,
    dirty: bool,
    next_poll: Instant,
}

impl Tuner {
    /// Starts watching the requested file, creating the default template
    /// when missing. Returns the startup parse error, if any.
    pub fn start(data_dir: &Path) -> Option<(Tuner, Option<String>)> {
        let path = requested_path(data_dir)?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        if !path.exists() {
            let _ = std::fs::write(&path, default_json_text());
        }
        let (tuner, error) = Self::open(path);
        Some((tuner, error))
    }

    /// Loads an existing file without touching the process-global tuning slot.
    fn open(path: PathBuf) -> (Tuner, Option<String>) {
        let (tuning, text, error) = match std::fs::read_to_string(&path) {
            Ok(text) => match GlassTuning::from_json_str(&text) {
                Ok(tuning) => (tuning, Some(text), None),
                Err(err) => (GlassTuning::default(), Some(text), Some(concise(&err))),
            },
            Err(err) => (
                GlassTuning::default(),
                None,
                Some(format!("cannot read {}: {err}", path.display())),
            ),
        };
        let tuner = Tuner {
            path,
            current: Arc::new(tuning),
            last_text: text,
            missing: false,
            dirty: false,
            next_poll: Instant::now() + POLL_INTERVAL,
        };
        (tuner, error)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn current(&self) -> Arc<GlassTuning> {
        Arc::clone(&self.current)
    }

    /// Applies an in-memory edit and returns the new tuning when it changed.
    /// The file is not written until [`Tuner::save`] runs.
    pub fn update(&mut self, edit: impl FnOnce(&mut GlassTuning)) -> Option<Arc<GlassTuning>> {
        let mut tuning = (*self.current).clone();
        edit(&mut tuning);
        if tuning == *self.current {
            return None;
        }
        self.current = Arc::new(tuning);
        self.dirty = true;
        Some(self.current())
    }

    /// Writes pending UI edits back to the tuning file atomically.
    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let text = self.current.to_json_text();
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, &text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        if std::fs::rename(&tmp, &self.path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            std::fs::write(&self.path, &text)
                .map_err(|e| format!("cannot write {}: {e}", self.path.display()))?;
        }
        self.last_text = Some(text);
        self.missing = false;
        self.dirty = false;
        Ok(())
    }

    /// Polls when the 120 ms interval has elapsed.
    pub fn poll_due(&mut self, now: Instant) -> Option<Poll> {
        if now < self.next_poll {
            return None;
        }
        self.next_poll = now + POLL_INTERVAL;
        Some(self.poll())
    }

    /// Reads the file and publishes a new value when its text changed.
    pub fn poll(&mut self) -> Poll {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => {
                self.missing = false;
                text
            }
            Err(err) => {
                if self.missing {
                    return Poll::Unchanged;
                }
                self.missing = true;
                return Poll::Error(concise(&format!("cannot read glass tuning file: {err}")));
            }
        };
        if self.last_text.as_deref() == Some(text.as_str()) {
            return Poll::Unchanged;
        }
        self.last_text = Some(text.clone());
        match GlassTuning::from_json_str(&text) {
            Ok(tuning) => {
                self.current = Arc::new(tuning);
                self.dirty = false;
                Poll::Reloaded(self.current())
            }
            Err(err) => Poll::Error(concise(&err)),
        }
    }
}

/// Applies a reload result to the live tuning slot and reports UI changes.
pub fn apply_poll(s: &mut crate::State, poll: Poll) -> bool {
    match poll {
        Poll::Unchanged => false,
        Poll::Reloaded(tuning) => {
            publish(Some(tuning));
            true
        }
        Poll::Error(err) => {
            s.set_status(format!("Glass tuning: {err}"));
            true
        }
    }
}

/// Sets or clears the process-global tuning slot at startup.
pub fn activate(tuner: Option<&Tuner>) {
    match tuner {
        Some(tuner) => publish(Some(tuner.current())),
        None => publish(None),
    }
}

fn concise(message: &str) -> String {
    let line = message.lines().next().unwrap_or(message);
    if line.chars().count() > 90 {
        let mut short: String = line.chars().take(87).collect();
        short.push_str("...");
        short
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "opencopper-tuner-test-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn tuner_loads_partial_config_and_reloads_on_change() {
        let dir = temp_dir("reload");
        let path = dir.join("glass-tuning.json");
        write(&path, r##"{"dark.veil": 0.62, "dark.tint": "#112233"}"##);
        let (mut tuner, error) = Tuner::open(path.clone());
        assert!(error.is_none());
        assert_eq!(tuner.current().dark.veil, 0.62);
        assert_eq!(tuner.current().dark.tint, "#112233");
        assert_eq!(tuner.current().dark.rim, 0.09);

        match tuner.poll() {
            Poll::Unchanged => {}
            _ => panic!("unchanged file must not reload"),
        }

        write(&path, r##"{"dark.rim": 0.25, "light.veil": 0.5}"##);
        let reloaded = match tuner.poll() {
            Poll::Reloaded(tuning) => tuning,
            _ => panic!("edited file must reload"),
        };
        assert_eq!(reloaded.dark.rim, 0.25);
        assert_eq!(reloaded.light.veil, 0.5);
        assert_eq!(reloaded.dark.veil, 0.58);

        // Invalid JSON reports an error and keeps the last good values.
        write(&path, "{");
        let error = match tuner.poll() {
            Poll::Error(err) => err,
            _ => panic!("invalid JSON must report an error"),
        };
        assert!(error.contains("JSON parse error"));
        assert_eq!(tuner.current().dark.rim, 0.25);

        // A missing file reports once and keeps the last good values.
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(tuner.poll(), Poll::Error(_)));
        assert!(matches!(tuner.poll(), Poll::Unchanged));
        assert_eq!(tuner.current().dark.rim, 0.25);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_at_start_reports_read_error() {
        let dir = temp_dir("missing");
        let path = dir.join("absent.json");
        let (tuner, error) = Tuner::open(path);
        assert!(error.unwrap().contains("cannot read"));
        assert_eq!(tuner.current().dark.veil, 0.58);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ui_edits_update_memory_and_save_to_file() {
        let dir = temp_dir("save");
        let path = dir.join("glass-tuning.json");
        write(&path, &default_json_text());
        let (mut tuner, error) = Tuner::open(path.clone());
        assert!(error.is_none());

        let updated = tuner
            .update(|t| t.dark.veil = 0.7)
            .expect("edit changes tuning");
        assert_eq!(updated.dark.veil, 0.7);
        assert!(tuner.update(|t| t.dark.veil = 0.7).is_none());
        tuner.save().unwrap();

        let saved = GlassTuning::from_json_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.dark.veil, 0.7);
        assert!(matches!(tuner.poll(), Poll::Unchanged));
        tuner.save().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn due_poll_respects_interval() {
        let dir = temp_dir("interval");
        let path = dir.join("glass-tuning.json");
        write(&path, "{}");
        let (mut tuner, error) = Tuner::open(path);
        assert!(error.is_none());
        let now = Instant::now();
        assert!(tuner.poll_due(now).is_none());
        assert!(
            tuner
                .poll_due(now + POLL_INTERVAL + Duration::from_millis(1))
                .is_some()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
