//! Media decoding to 16 kHz mono PCM. Public signatures are the contract with the app crate.
//!
//! Decoding is done in process with symphonia and libopus. Files it cannot handle
//! (WMA, HE-AAC, AAC with more than two channels, unusual codecs) are passed to an
//! `ffmpeg` executable if one is on PATH.
mod ffmpeg;
mod mp4;
mod native;
mod resample;

use native::Damage;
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

#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    /// Silence stands in for gaps, so positions match the times a player shows.
    pub samples: Vec<f32>,
    /// Part of the file could not be read, so some audio may be missing.
    pub damaged: bool,
}

/// Case-insensitive extension check.
pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

pub fn decode(path: &Path, cancel: &AtomicBool) -> Result<Audio, Error> {
    decode_with("ffmpeg", path, cancel)
}

fn decode_with(ffmpeg: &str, path: &Path, cancel: &AtomicBool) -> Result<Audio, Error> {
    let intact = |samples| Audio {
        samples,
        damaged: false,
    };
    match native::decode(path, cancel) {
        Err(native @ (Error::Unsupported(_) | Error::NoAudio)) => {
            match ffmpeg::decode(ffmpeg, path, cancel) {
                Some(result) => result.map(intact),
                None => Err(match native {
                    Error::Unsupported(detail) => Error::Unsupported(format!(
                        "{detail}. This format needs FFmpeg installed, \
                         or convert the file to WAV, MP3, M4A or FLAC"
                    )),
                    other => other,
                }),
            }
        }
        // FFmpeg can often find the audio after a damaged place.
        Ok((samples, Damage::Stopped)) => match ffmpeg::decode(ffmpeg, path, cancel) {
            Some(Err(Error::Cancelled)) => Err(Error::Cancelled),
            Some(Ok(more)) if more.len() > samples.len() => Ok(Audio {
                samples: more,
                damaged: true,
            }),
            _ => Ok(Audio {
                samples,
                damaged: true,
            }),
        },
        result => result.map(|(samples, damage)| Audio {
            samples,
            damaged: damage != Damage::None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ffmpeg_is_explained() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.wma");
        let cancel = AtomicBool::new(false);
        match decode_with("no-such-ffmpeg-program", &path, &cancel) {
            Err(Error::Unsupported(m)) => assert!(m.contains("needs FFmpeg"), "{m}"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn signalled_he_aac_is_refused_natively() {
        // Replace the AAC-LC AudioSpecificConfig with a hierarchical SBR one of the
        // same length: SBR (5), 44.1 kHz, stereo, extension rate 88.2 kHz, LC (2).
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.m4a");
        let mut data = std::fs::read(fixture).unwrap();
        let at = data
            .windows(5)
            .position(|w| w == [0x12, 0x10, 0x56, 0xe5, 0x00]);
        let at = at.expect("no AudioSpecificConfig");
        data[at..at + 5].copy_from_slice(&[0x2a, 0x10, 0x88, 0x00, 0x00]);
        let path = std::env::temp_dir().join(format!("media-he-aac-{}.m4a", std::process::id()));
        std::fs::write(&path, data).unwrap();
        let result = native::decode(&path, &AtomicBool::new(false));
        let _ = std::fs::remove_file(&path);
        match result {
            Err(Error::Unsupported(m)) => assert!(m.contains("too complex"), "{m}"),
            other => panic!("unexpected {:?}", other.map(|(s, _)| s.len())),
        }
    }
}
