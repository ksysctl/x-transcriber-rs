//! Speech recognition on top of vendored whisper.cpp (Whisper and Parakeet models).
//! The public signatures here are the contract with the app crate.
use std::{fmt, path::Path, sync::atomic::AtomicBool};

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    Parakeet,
    Whisper,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// ISO code such as "es"; `None` auto-detects. Parakeet always auto-detects.
    pub language: Option<String>,
    pub threads: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The CPU lacks AVX2/FMA/F16C/BMI2, which the bundled engine needs.
    UnsupportedCpu,
    Load(String),
    Cancelled,
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnsupportedCpu => write!(f, "This processor is too old (AVX2 is required)"),
            Error::Load(m) => write!(f, "Could not load the model: {m}"),
            Error::Cancelled => write!(f, "Cancelled"),
            Error::Failed(m) => write!(f, "Transcription failed: {m}"),
        }
    }
}
impl std::error::Error for Error {}

pub struct Engine {}

impl Engine {
    pub fn load(_model: &Path, _kind: ModelKind) -> Result<Self, Error> {
        todo!()
    }

    /// `pcm` is 16 kHz mono. `progress` receives 0.0..=1.0. Setting `cancel` stops promptly.
    pub fn transcribe(
        &mut self,
        _pcm: &[f32],
        _options: &Options,
        _progress: &mut dyn FnMut(f32),
        _cancel: &AtomicBool,
    ) -> Result<Vec<Segment>, Error> {
        todo!()
    }
}
