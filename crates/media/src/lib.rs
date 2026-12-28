//! Media decoding to 16 kHz mono PCM. Public signatures are the contract with the app crate.
use std::{fmt, path::Path, sync::atomic::AtomicBool};

pub const SAMPLE_RATE: u32 = 16_000;
pub const EXTENSIONS: &[&str] = &[
    "aac", "flac", "m4a", "mp3", "oga", "ogg", "opus", "wav", "wma", "mp4", "mkv", "mov", "webm",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Io(String),
    NoAudio,
    Unsupported(String),
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(m) => write!(f, "Could not read the file: {m}"),
            Error::NoAudio => write!(f, "The file has no audio"),
            Error::Unsupported(m) => write!(f, "Unsupported audio format: {m}"),
            Error::Cancelled => write!(f, "Cancelled"),
        }
    }
}
impl std::error::Error for Error {}

/// Case-insensitive extension check.
pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

pub fn decode(_path: &Path, _cancel: &AtomicBool) -> Result<Vec<f32>, Error> {
    todo!()
}
