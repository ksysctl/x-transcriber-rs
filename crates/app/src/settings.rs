//! The few choices remembered between runs. No file names are stored.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::models;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    Spanish,
    English,
    Auto,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::Spanish, Language::English, Language::Auto];

    pub fn code(self) -> &'static str {
        match self {
            Language::Spanish => "es",
            Language::English => "en",
            Language::Auto => "auto",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Language::Spanish => "Spanish",
            Language::English => "English",
            Language::Auto => "Auto-detect",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.code() == code)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub language: Language,
    pub model: &'static models::Model,
    /// Empty means "next to the source file".
    pub output_dir: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: Language::default(),
            model: &models::CATALOGUE[0],
            output_dir: String::new(),
        }
    }
}

pub fn path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        models::env_dir("APPDATA")
    } else {
        models::env_dir("XDG_CONFIG_HOME")
            .or_else(|| models::env_dir("HOME").map(|h| h.join(".config")))
    };
    base.map(|d| d.join("x-transcriber").join("settings.json"))
}

impl Settings {
    /// Anything missing or unreadable falls back to its default.
    pub fn load_from(path: &Path) -> Self {
        let mut settings = Settings::default();
        let Some(stored) = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            return settings;
        };
        let text = |key: &str| stored.get(key).and_then(Value::as_str);
        if let Some(language) = text("language").and_then(Language::from_code) {
            settings.language = language;
        }
        if let Some(model) = text("model").and_then(models::by_id) {
            settings.model = model;
        }
        if let Some(dir) = text("output_dir") {
            settings.output_dir = dir.into();
        }
        settings
    }

    pub fn load() -> Self {
        path().map_or_else(Settings::default, |p| Settings::load_from(&p))
    }

    /// Writes a temporary file and renames it, so a crash cannot leave half a file.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(folder)?;
        let value = json!({
            "language": self.language.code(),
            "model": self.model.id,
            "output_dir": self.output_dir,
        });
        let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&temporary, format!("{value:#}\n"))?;
        fs::rename(&temporary, path).inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        })
    }

    pub fn output_folder(&self) -> Option<PathBuf> {
        let dir = self.output_dir.as_str();
        if dir.is_empty() {
            return None;
        }
        if let Some(rest) = dir.strip_prefix("~/") {
            let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            if let Some(home) = models::env_dir(home) {
                return Some(home.join(rest));
            }
        }
        Some(dir.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::tests::temp_dir;

    #[test]
    fn round_trip_without_temporary_files() {
        let folder = temp_dir("settings");
        let path = folder.join("sub").join("settings.json");
        let settings = Settings {
            language: Language::Auto,
            model: models::by_id("turbo").unwrap(),
            output_dir: "/out".into(),
        };
        settings.save_to(&path).unwrap();
        settings.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), settings);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn bad_files_fall_back_to_defaults() {
        let folder = temp_dir("settings-bad");
        let path = folder.join("settings.json");
        assert_eq!(Settings::load_from(&path), Settings::default());
        for bad in [
            &b"{not json"[..],
            b"[1,2]",
            b"\xff\xfe",
            b"{\"language\": 5}",
        ] {
            fs::write(&path, bad).unwrap();
            assert_eq!(Settings::load_from(&path), Settings::default());
        }
        fs::write(
            &path,
            r#"{"language":"en","model":"gone","recent_files":["a"]}"#,
        )
        .unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.language, Language::English);
        assert_eq!(loaded.model, Settings::default().model);
        fs::remove_dir_all(folder).unwrap();
    }
}
