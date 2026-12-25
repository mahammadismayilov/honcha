//! Live-tunable Liquid Glass parameters shared by the app and CLI.
//!
//! The tuning file is a flat JSON object (`dark.veil`, `toast.light.frost`,
//! ...). Missing keys fall back to the shipped defaults, so both full files
//! written by the CLI and hand-edited partial files are valid.

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const TUNING_FILE_NAME: &str = "glass-tuning.json";

const README_KEY: &str = "_readme";
const README_TEXT: &str = "Edit values and save: OpenCopper launched with --glass-tuner reloads live. Missing keys use defaults. Keys that start with _ are ignored. CLI: opencopper-cli glass set <key> <value>.";

/// A file path inside `data_dir` for the live glass tuning file.
pub fn tuning_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TUNING_FILE_NAME)
}

/// Lens optics for one theme mode.
#[derive(Clone, Debug, PartialEq)]
pub struct LensTuning {
    pub tint: String,
    pub tint_amount: f32,
    pub veil: f32,
    pub frost: f32,
    pub bevel: f32,
    pub depth: f32,
    pub dispersion: f32,
    pub magnification: f32,
    pub shadow: f32,
    pub rim: f32,
    pub light_angle: f32,
    pub outline: String,
    pub outline_alpha: f32,
    pub highlight: String,
    pub highlight_alpha: f32,
}

impl Default for LensTuning {
    fn default() -> Self {
        Self::dark()
    }
}

impl LensTuning {
    pub fn dark() -> Self {
        Self {
            tint: "#3a414b".into(),
            tint_amount: 0.22,
            veil: 0.55,
            frost: 0.48,
            bevel: 12.0,
            depth: 16.0,
            dispersion: 0.14,
            magnification: 1.04,
            shadow: 0.34,
            rim: 0.09,
            light_angle: -2.09,
            outline: "#ffffff".into(),
            outline_alpha: 0.03,
            highlight: "#ffffff".into(),
            highlight_alpha: 0.03,
        }
    }

    pub fn light() -> Self {
        Self {
            tint: "#ffffff".into(),
            tint_amount: 0.35,
            veil: 0.72,
            frost: 0.02,
            bevel: 16.0,
            depth: 22.0,
            dispersion: 0.26,
            magnification: 1.07,
            shadow: 0.10,
            rim: 0.70,
            light_angle: -2.09,
            outline: "#8b9298".into(),
            outline_alpha: 1.0,
            highlight: "#ffffff".into(),
            highlight_alpha: 0.72,
        }
    }

    /// Tint as a `0xRRGGBB` integer for `rune_fx::rgb`.
    pub fn tint_rgb(&self) -> Option<u32> {
        hex_rgb_u32(&self.tint)
    }

    fn set_field(&mut self, field: &str, key: &str, value: &Value) -> Result<(), String> {
        match field {
            "tint" => self.tint = color_value(key, value)?,
            "tint_amount" => self.tint_amount = unit_value(key, value)?,
            "veil" => self.veil = unit_value(key, value)?,
            "frost" => self.frost = unit_value(key, value)?,
            "bevel" => self.bevel = non_negative(key, value)?,
            "depth" => self.depth = non_negative(key, value)?,
            "dispersion" => self.dispersion = unit_value(key, value)?,
            "magnification" => self.magnification = positive(key, value)?,
            "shadow" => self.shadow = unit_value(key, value)?,
            "rim" => self.rim = non_negative(key, value)?,
            "light_angle" => self.light_angle = finite_number(key, value)?,
            "outline" => self.outline = color_value(key, value)?,
            "outline_alpha" => self.outline_alpha = unit_value(key, value)?,
            "highlight" => self.highlight = color_value(key, value)?,
            "highlight_alpha" => self.highlight_alpha = unit_value(key, value)?,
            _ => return Err(format!("unknown key \"{key}\"")),
        }
        Ok(())
    }

    fn insert_fields(&self, map: &mut BTreeMap<String, Value>, prefix: &str) {
        map.insert(format!("{prefix}.tint"), Value::String(self.tint.clone()));
        map.insert(format!("{prefix}.tint_amount"), num(self.tint_amount));
        map.insert(format!("{prefix}.veil"), num(self.veil));
        map.insert(format!("{prefix}.frost"), num(self.frost));
        map.insert(format!("{prefix}.bevel"), num(self.bevel));
        map.insert(format!("{prefix}.depth"), num(self.depth));
        map.insert(format!("{prefix}.dispersion"), num(self.dispersion));
        map.insert(format!("{prefix}.magnification"), num(self.magnification));
        map.insert(format!("{prefix}.shadow"), num(self.shadow));
        map.insert(format!("{prefix}.rim"), num(self.rim));
        map.insert(format!("{prefix}.light_angle"), num(self.light_angle));
        map.insert(
            format!("{prefix}.outline"),
            Value::String(self.outline.clone()),
        );
        map.insert(format!("{prefix}.outline_alpha"), num(self.outline_alpha));
        map.insert(
            format!("{prefix}.highlight"),
            Value::String(self.highlight.clone()),
        );
        map.insert(
            format!("{prefix}.highlight_alpha"),
            num(self.highlight_alpha),
        );
    }
}

/// Per-surface veil/frost overrides for one theme mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceTuning {
    pub frost: f32,
    pub veil: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceModes {
    pub dark: SurfaceTuning,
    pub light: SurfaceTuning,
}

/// Complete live glass tuning state.
#[derive(Clone, Debug, PartialEq)]
pub struct GlassTuning {
    pub dark: LensTuning,
    pub light: LensTuning,
    pub section_switch: SurfaceModes,
    pub toast: SurfaceModes,
    pub lightbox: SurfaceModes,
}

impl Default for GlassTuning {
    fn default() -> Self {
        Self {
            dark: LensTuning::dark(),
            light: LensTuning::light(),
            section_switch: SurfaceModes {
                dark: SurfaceTuning {
                    frost: 0.34,
                    veil: 0.54,
                },
                light: SurfaceTuning {
                    frost: 0.08,
                    veil: 0.82,
                },
            },
            toast: SurfaceModes {
                dark: SurfaceTuning {
                    frost: 0.26,
                    veil: 0.58,
                },
                light: SurfaceTuning {
                    frost: 0.06,
                    veil: 0.78,
                },
            },
            lightbox: SurfaceModes {
                dark: SurfaceTuning {
                    frost: 0.55,
                    veil: 0.88,
                },
                light: SurfaceTuning {
                    frost: 0.14,
                    veil: 0.88,
                },
            },
        }
    }
}

impl GlassTuning {
    /// Parses a flat JSON tuning object, layering present keys over defaults.
    pub fn from_json_str(text: &str) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|e| format!("JSON parse error: {e}"))?;
        let object = value
            .as_object()
            .ok_or_else(|| "root must be a JSON object".to_string())?;
        let mut tuning = Self::default();
        for (key, value) in object {
            if key.starts_with('_') {
                continue;
            }
            tuning.set_value(key, value)?;
        }
        Ok(tuning)
    }

    /// Reads `path`, returning defaults when the file does not exist.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_json_str(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    /// Sets one key from a CLI-style string (`0.62`, `#3a414b`).
    pub fn set_key(&mut self, key: &str, raw: &str) -> Result<(), String> {
        let value = match serde_json::from_str::<Value>(raw) {
            Ok(value) => value,
            Err(_) => Value::String(raw.to_string()),
        };
        self.set_value(key, &value)
    }

    pub fn get_key(&self, key: &str) -> Result<Value, String> {
        self.to_flat_map()
            .remove(key)
            .ok_or_else(|| format!("unknown key \"{key}\""))
    }

    pub fn to_flat_map(&self) -> BTreeMap<String, Value> {
        let mut map = BTreeMap::new();
        self.dark.insert_fields(&mut map, "dark");
        self.light.insert_fields(&mut map, "light");
        for (name, modes) in [
            ("section_switch", self.section_switch),
            ("toast", self.toast),
            ("lightbox", self.lightbox),
        ] {
            for (mode, surface) in [("dark", modes.dark), ("light", modes.light)] {
                map.insert(format!("{name}.{mode}.frost"), num(surface.frost));
                map.insert(format!("{name}.{mode}.veil"), num(surface.veil));
            }
        }
        map
    }

    /// Pretty JSON text including the ignored `_readme` hint.
    pub fn to_json_text(&self) -> String {
        let mut object = Map::new();
        object.insert(
            README_KEY.to_string(),
            Value::String(README_TEXT.to_string()),
        );
        for (key, value) in self.to_flat_map() {
            object.insert(key, value);
        }
        let mut text =
            serde_json::to_string_pretty(&Value::Object(object)).expect("map serializes");
        text.push('\n');
        text
    }

    fn set_value(&mut self, key: &str, value: &Value) -> Result<(), String> {
        if let Some(field) = key.strip_prefix("dark.") {
            return self.dark.set_field(field, key, value);
        }
        if let Some(field) = key.strip_prefix("light.") {
            return self.light.set_field(field, key, value);
        }
        let (surface, rest) = key
            .split_once('.')
            .ok_or_else(|| format!("unknown key \"{key}\""))?;
        let modes = match surface {
            "section_switch" => &mut self.section_switch,
            "toast" => &mut self.toast,
            "lightbox" => &mut self.lightbox,
            _ => return Err(format!("unknown key \"{key}\"")),
        };
        let (mode, field) = rest
            .split_once('.')
            .ok_or_else(|| format!("unknown key \"{key}\""))?;
        let target = match mode {
            "dark" => &mut modes.dark,
            "light" => &mut modes.light,
            _ => return Err(format!("unknown key \"{key}\"")),
        };
        match field {
            "frost" => target.frost = unit_value(key, value)?,
            "veil" => target.veil = unit_value(key, value)?,
            _ => return Err(format!("unknown key \"{key}\"")),
        }
        Ok(())
    }
}

/// Default tuning file contents (full key set with the `_readme` hint).
pub fn default_json_text() -> String {
    GlassTuning::default().to_json_text()
}

/// Parses `#rgb` or `#rrggbb` into a `0xRRGGBB` integer.
pub fn hex_rgb_u32(text: &str) -> Option<u32> {
    let hex = text.strip_prefix('#')?;
    let expand = |c: u8| -> Option<u32> {
        let digit = (c as char).to_digit(16)?;
        Some(digit * 17)
    };
    match hex.len() {
        3 => {
            let bytes = hex.as_bytes();
            let r = expand(bytes[0])?;
            let g = expand(bytes[1])?;
            let b = expand(bytes[2])?;
            Some((r << 16) | (g << 8) | b)
        }
        6 => u32::from_str_radix(hex, 16).ok(),
        _ => None,
    }
}

/// Parses `#rgb` or `#rrggbb` into RGB bytes.
pub fn hex_rgb_bytes(text: &str) -> Option<[u8; 3]> {
    hex_rgb_u32(text).map(|value| {
        [
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        ]
    })
}

/// Formats RGB bytes as lowercase `#rrggbb`.
pub fn rgb_hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn num(value: f32) -> Value {
    let rounded = (value as f64 * 10_000.0).round() / 10_000.0;
    serde_json::Number::from_f64(rounded)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn finite_number(key: &str, value: &Value) -> Result<f32, String> {
    let number = value
        .as_f64()
        .ok_or_else(|| format!("{key} must be a number"))?;
    if !number.is_finite() {
        return Err(format!("{key} must be finite"));
    }
    Ok(number as f32)
}

fn non_negative(key: &str, value: &Value) -> Result<f32, String> {
    let number = finite_number(key, value)?;
    if number < 0.0 {
        return Err(format!("{key} must be 0 or greater"));
    }
    Ok(number)
}

fn positive(key: &str, value: &Value) -> Result<f32, String> {
    let number = finite_number(key, value)?;
    if number <= 0.0 {
        return Err(format!("{key} must be greater than 0"));
    }
    Ok(number)
}

fn unit_value(key: &str, value: &Value) -> Result<f32, String> {
    let number = finite_number(key, value)?;
    if !(0.0..=1.0).contains(&number) {
        return Err(format!("{key} must be between 0 and 1"));
    }
    Ok(number)
}

fn color_value(key: &str, value: &Value) -> Result<String, String> {
    let text = value
        .as_str()
        .ok_or_else(|| format!("{key} must be a \"#rrggbb\" string"))?;
    if hex_rgb_u32(text).is_none() {
        return Err(format!("{key} must be a \"#rrggbb\" hex colour"));
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip_through_json_text() {
        let tuning = GlassTuning::default();
        let text = tuning.to_json_text();
        assert!(text.contains("\"_readme\""));
        let parsed = GlassTuning::from_json_str(&text).unwrap();
        assert_eq!(parsed, tuning);
    }

    #[test]
    fn partial_json_layers_over_defaults() {
        let parsed = GlassTuning::from_json_str(
            r##"{"dark.veil": 0.75, "toast.light.frost": 0.2, "_note": "ignored"}"##,
        )
        .unwrap();
        assert_eq!(parsed.dark.veil, 0.75);
        assert_eq!(parsed.toast.light.frost, 0.2);
        assert_eq!(parsed.dark.rim, 0.09);
        assert_eq!(parsed.light.veil, 0.72);
        assert_eq!(parsed.toast.light.veil, 0.78);
    }

    #[test]
    fn invalid_keys_and_values_are_rejected() {
        assert!(
            GlassTuning::from_json_str(r##"{"dark.nope": 1}"##)
                .unwrap_err()
                .contains("unknown key")
        );
        assert!(
            GlassTuning::from_json_str(r##"{"dark.veil": 2.0}"##)
                .unwrap_err()
                .contains("between 0 and 1")
        );
        assert!(
            GlassTuning::from_json_str(r##"{"dark.tint": "red"}"##)
                .unwrap_err()
                .contains("hex colour")
        );
        assert!(GlassTuning::from_json_str("[]").is_err());
        assert!(GlassTuning::from_json_str("{").is_err());
    }

    #[test]
    fn set_and_get_key_handle_cli_style_values() {
        let mut tuning = GlassTuning::default();
        tuning.set_key("dark.veil", "0.61").unwrap();
        tuning.set_key("dark.tint", "#112233").unwrap();
        tuning.set_key("dark.outline", "#AABBCC").unwrap();
        assert_eq!(tuning.dark.veil, 0.61);
        assert_eq!(tuning.dark.tint, "#112233");
        assert_eq!(tuning.dark.outline, "#AABBCC");
        assert_eq!(tuning.dark.tint_rgb(), Some(0x112233));
        assert_eq!(
            tuning.get_key("dark.tint").unwrap(),
            Value::String("#112233".into())
        );
        assert_eq!(tuning.get_key("dark.veil").unwrap(), num(0.61));
        assert!(tuning.set_key("dark.missing", "1").is_err());
        assert!(tuning.set_key("dark.tint", "#12").is_err());
    }

    #[test]
    fn hex_colours_parse_short_and_long_forms() {
        assert_eq!(hex_rgb_u32("#abc"), Some(0xaabbcc));
        assert_eq!(hex_rgb_u32("#3a414b"), Some(0x3a414b));
        assert_eq!(hex_rgb_u32("3a414b"), None);
        assert_eq!(hex_rgb_u32("#12345"), None);
        assert_eq!(LensTuning::dark().tint_rgb(), Some(0x3a414b));
        assert_eq!(LensTuning::light().tint_rgb(), Some(0xffffff));
        assert_eq!(hex_rgb_bytes("#3a414b"), Some([0x3a, 0x41, 0x4b]));
        assert_eq!(hex_rgb_bytes("#abc"), Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(rgb_hex([0x3a, 0x41, 0x4b]), "#3a414b");
    }
}
