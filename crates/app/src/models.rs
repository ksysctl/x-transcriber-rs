//! The fixed list of speech models and where to find them on disk.

use std::path::{Path, PathBuf};

use engine::ModelKind;

/// Host named to the user before anything is downloaded.
pub const DOWNLOAD_HOST: &str = "huggingface.co";

#[derive(Debug, PartialEq)]
pub struct Model {
    /// Stable identifier, used in settings and on the command line.
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub file_name: &'static str,
    /// Pinned to a commit, never a moving branch.
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub kind: ModelKind,
}

impl Model {
    /// Parakeet always detects the language by itself.
    pub fn chooses_language(&self) -> bool {
        self.kind == ModelKind::Whisper
    }

    pub fn size_mb(&self) -> u64 {
        self.size.div_ceil(1_000_000)
    }
}

/// The first entry is the default.
pub static CATALOGUE: &[Model] = &[
    Model {
        id: "fast",
        name: "Fast (recommended)",
        description: "Parakeet TDT 0.6B v3. Detects the language by itself, so there is nothing to choose.",
        file_name: "ggml-parakeet-tdt-0.6b-v3-q8_0.bin",
        url: "https://huggingface.co/ggml-org/parakeet-GGUF/resolve/35156454d1a39de06863303dd209fd2bed6ee079/ggml-parakeet-tdt-0.6b-v3-q8_0.bin",
        size: 668_757_119,
        sha256: "4d64e9e96c2792186d072fde0034df0ad670cf680a2f53069052ead827fd600e",
        kind: ModelKind::Parakeet,
    },
    Model {
        id: "turbo",
        name: "Whisper large-v3-turbo (slower)",
        description: "Whisper large-v3-turbo. Slower; lets you set the language.",
        file_name: "ggml-large-v3-turbo-q5_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
        size: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        kind: ModelKind::Whisper,
    },
    Model {
        id: "base",
        name: "Small (low memory)",
        description: "Whisper base. For computers with little memory; less accurate.",
        file_name: "ggml-base-q5_1.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base-q5_1.bin",
        size: 59_707_625,
        sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        kind: ModelKind::Whisper,
    },
];

pub fn by_id(id: &str) -> Option<&'static Model> {
    CATALOGUE.iter().find(|m| m.id == id)
}

/// Per-user folder where downloads are stored.
pub fn user_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        env_dir("LOCALAPPDATA").map(|d| d.join("x-transcriber").join("models"))
    } else {
        env_dir("XDG_DATA_HOME")
            .or_else(|| env_dir("HOME").map(|h| h.join(".local").join("share")))
            .map(|d| d.join("x-transcriber").join("models"))
    }
}

/// An absolute path from an environment variable, if set.
pub fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// Folders to look in, in order of preference.
pub fn search_dirs() -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok();
    let override_dir = std::env::var_os("X_TRANSCRIBER_MODELS").map(PathBuf::from);
    dirs_for(exe.as_deref(), override_dir, user_dir())
}

fn dirs_for(
    exe: Option<&Path>,
    override_dir: Option<PathBuf>,
    user: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    // The override is a developer convenience: only honoured for a build inside the source tree.
    if let (Some(exe), Some(dir)) = (exe, override_dir) {
        if exe
            .ancestors()
            .any(|a| a.join("crates").join("app").join("Cargo.toml").is_file())
        {
            dirs.push(dir);
        }
    }
    if let Some(folder) = exe.and_then(Path::parent) {
        dirs.push(folder.join("models"));
    }
    dirs.extend(user);
    dirs
}

/// A model counts as present only when it has exactly the expected size.
pub fn find_in(model: &Model, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .map(|d| d.join(model.file_name))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == model.size))
}

pub fn find(model: &Model) -> Option<PathBuf> {
    find_in(model, &search_dirs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_sane() {
        assert_eq!(CATALOGUE[0].kind, ModelKind::Parakeet);
        for (i, m) in CATALOGUE.iter().enumerate() {
            assert!(m.url.starts_with(&format!("https://{DOWNLOAD_HOST}/")));
            assert!(m.url.ends_with(m.file_name));
            assert!(!m.url.contains("/resolve/main/"), "{} is not pinned", m.id);
            assert_eq!(m.sha256.len(), 64);
            assert!(m
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
            assert!(m.size > 1_000_000);
            assert!(CATALOGUE[..i]
                .iter()
                .all(|o| o.id != m.id && o.file_name != m.file_name));
            assert_eq!(by_id(m.id), Some(m));
        }
    }

    #[test]
    fn lookup_order_and_size_check() {
        let root = crate::output::tests::temp_dir("lookup");
        let tree = root.join("tree");
        let exe = tree.join("target").join("release").join("x-transcriber");
        std::fs::create_dir_all(tree.join("crates/app")).unwrap();
        std::fs::write(tree.join("crates/app/Cargo.toml"), "").unwrap();
        let (over, user) = (root.join("over"), root.join("user"));
        let inside = dirs_for(Some(&exe), Some(over.clone()), Some(user.clone()));
        assert_eq!(
            inside,
            [
                over.clone(),
                exe.parent().unwrap().join("models"),
                user.clone()
            ]
        );
        let outside = root.join("bin").join("x-transcriber");
        let dirs = dirs_for(Some(&outside), Some(over), Some(user.clone()));
        assert_eq!(dirs, [root.join("bin").join("models"), user.clone()]);

        let model = Model {
            id: "t",
            name: "t",
            description: "",
            file_name: "m.bin",
            url: "",
            size: 4,
            sha256: "",
            kind: ModelKind::Whisper,
        };
        std::fs::create_dir_all(&dirs[0]).unwrap();
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(dirs[0].join("m.bin"), "12").unwrap(); // truncated: skipped
        assert_eq!(find_in(&model, &dirs), None);
        std::fs::write(user.join("m.bin"), "1234").unwrap();
        assert_eq!(find_in(&model, &dirs), Some(user.join("m.bin")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
