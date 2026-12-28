//! The few choices remembered between runs. No file names are stored.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};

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
    /// Missing or unknown values fall back to their defaults. A file that cannot be
    /// understood is an error, because its `output_dir` would be silently ignored.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        let mut settings = Settings::default();
        let stored = read(path)?;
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
        Ok(settings)
    }

    pub fn load() -> Result<Self, String> {
        path().map_or_else(|| Ok(Settings::default()), |p| Settings::load_from(&p))
    }

    /// Saves the choices made in the window. `output_dir` is only edited by hand, so
    /// what the file says is kept.
    pub fn save_choices_to(&self, path: &Path) -> Result<(), String> {
        let mut stored = read(path)?;
        stored.insert("language".into(), self.language.code().into());
        stored.insert("model".into(), self.model.id.into());
        stored.entry("output_dir").or_insert_with(|| "".into());
        write(path, &stored.into()).map_err(|e| format!("Could not save the settings: {e}"))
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

/// The stored values, or none if there is no file yet.
fn read(path: &Path) -> Result<Map<String, Value>, String> {
    let problem = |e: String| {
        format!(
            "The settings file has a mistake: {e}. Correct or delete {}. \
             Folders must be written with / or \\\\, not a single \\.",
            path.display()
        )
    };
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
    };
    // Some Windows editors start the file with a byte order mark.
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(text).map_err(|e| problem(e.to_string()))
}

/// Writes a temporary file and renames it, so a crash cannot leave half a file.
fn write(path: &Path, value: &Value) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let (temporary, mut file) = create_temporary(path)?;
    let written = file.write_all(format!("{value:#}\n").as_bytes());
    drop(file);
    written
        .and_then(|()| fs::rename(&temporary, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        })
}

/// `create_new` never opens an existing file nor follows a link, so names that are
/// taken, by a crash or by someone else, are skipped.
fn create_temporary(path: &Path) -> io::Result<(PathBuf, File)> {
    for counter in 0..100 {
        let name = format!("json.{}-{counter}.tmp", std::process::id());
        let temporary = path.with_extension(name);
        match File::create_new(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many temporary files"))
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
            output_dir: String::new(),
        };
        settings.save_choices_to(&path).unwrap();
        settings.save_choices_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), Ok(settings));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_written_through() {
        let folder = temp_dir("settings-links");
        let path = folder.join("settings.json");
        let target = folder.join("target");
        fs::write(&target, "precious").unwrap();
        let (taken, file) = create_temporary(&path).unwrap();
        drop(file);
        fs::remove_file(&taken).unwrap();
        std::os::unix::fs::symlink(&target, &taken).unwrap();
        Settings::default().save_choices_to(&path).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"precious");
        assert_eq!(Settings::load_from(&path), Ok(Settings::default()));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn saving_keeps_an_output_folder_edited_by_hand() {
        let folder = temp_dir("settings-edited");
        let path = folder.join("settings.json");
        let mut settings = Settings::default();
        settings.save_choices_to(&path).unwrap();
        fs::write(&path, r#"{"output_dir": "/edited"}"#).unwrap();
        settings.model = models::by_id("base").unwrap();
        settings.save_choices_to(&path).unwrap();
        let loaded = Settings::load_from(&path).unwrap();
        assert_eq!(loaded.output_dir, "/edited");
        assert_eq!(loaded.model.id, "base");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn mistakes_are_reported_and_never_overwritten() {
        let folder = temp_dir("settings-bad");
        let path = folder.join("settings.json");
        assert_eq!(Settings::load_from(&path), Ok(Settings::default()));
        for bad in [
            &b"{not json"[..],
            b"[1,2]",
            b"\xff\xfe",
            br#"{"output_dir": "C:\Users\me"}"#,
        ] {
            fs::write(&path, bad).unwrap();
            let message = Settings::load_from(&path).unwrap_err();
            assert!(message.contains("settings.json"), "{message}");
            assert!(Settings::default().save_choices_to(&path).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn unknown_values_fall_back_to_defaults() {
        let folder = temp_dir("settings-unknown");
        let path = folder.join("settings.json");
        fs::write(&path, "\u{feff}{\"language\": 5}").unwrap();
        assert_eq!(Settings::load_from(&path), Ok(Settings::default()));
        fs::write(
            &path,
            r#"{"language":"en","model":"gone","recent_files":["a"]}"#,
        )
        .unwrap();
        let loaded = Settings::load_from(&path).unwrap();
        assert_eq!(loaded.language, Language::English);
        assert_eq!(loaded.model, Settings::default().model);
        fs::remove_dir_all(folder).unwrap();
    }
}
