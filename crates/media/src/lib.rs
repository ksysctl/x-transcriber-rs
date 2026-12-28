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
/// Longest recording accepted. Six hours of samples take 1.4 GB of memory.
pub const MAX_HOURS: usize = 6;
const MAX_SAMPLES: usize = MAX_HOURS * 3600 * SAMPLE_RATE as usize;
pub const EXTENSIONS: &[&str] = &[
    "aac", "flac", "m4a", "mp3", "oga", "ogg", "opus", "wav", "wma", "mp4", "mkv", "mov", "webm",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Io(String),
    NoAudio,
    Unsupported(String),
    TooLong,
    NoMemory,
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(m) => write!(f, "Could not read the file: {m}"),
            Error::NoAudio => write!(f, "The file has no audio"),
            Error::Unsupported(m) => write!(f, "Unsupported audio format: {m}"),
            Error::TooLong => write!(
                f,
                "The recording is longer than {MAX_HOURS} hours. Split it into shorter files"
            ),
            Error::NoMemory => write!(f, "There is not enough memory for this recording"),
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
    decode_with("ffmpeg", path, MAX_SAMPLES, cancel)
}

/// Makes room for `extra` more samples, unless that would exceed `limit` in total.
fn reserve(out: &mut Vec<f32>, extra: usize, limit: usize) -> Result<(), Error> {
    let needed = out
        .len()
        .checked_add(extra)
        .filter(|n| *n <= limit)
        .ok_or(Error::TooLong)?;
    if needed > out.capacity() {
        // Doubling keeps copies rare, but must not go past the limit either.
        let target = out.capacity().saturating_mul(2).clamp(needed, limit);
        out.try_reserve_exact(target - out.len())
            .map_err(|_| Error::NoMemory)?;
    }
    Ok(())
}

/// Never holds more than `limit` samples, counting both decoders.
fn decode_with(
    ffmpeg: &str,
    path: &Path,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<Audio, Error> {
    let intact = |samples| Audio {
        samples,
        damaged: false,
    };
    match native::decode(path, limit, cancel) {
        Err(native @ (Error::Unsupported(_) | Error::NoAudio)) => {
            match ffmpeg::decode(ffmpeg, path, limit, cancel) {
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
        Ok((samples, Damage::Stopped)) => recover(
            samples,
            limit,
            |limit| ffmpeg::decode(ffmpeg, path, limit, cancel),
            || native::decode(path, limit, cancel).map(|(samples, _)| samples),
        )
        .map(|samples| Audio {
            samples,
            damaged: true,
        }),
        result => result.map(|(samples, damage)| Audio {
            samples,
            damaged: damage != Damage::None,
        }),
    }
}

/// Releases what `samples` does not use. Returns how many more fit within `limit`.
fn room_beside(samples: &mut Vec<f32>, limit: usize) -> usize {
    samples.shrink_to_fit();
    limit.saturating_sub(samples.capacity())
}

/// FFmpeg can often find the audio after the damaged place where `samples` ends. Gives
/// the longer of the two results. `ffmpeg` takes its limit; `native` decodes again.
fn recover(
    mut samples: Vec<f32>,
    limit: usize,
    ffmpeg: impl Fn(usize) -> Option<Result<Vec<f32>, Error>>,
    native: impl Fn() -> Result<Vec<f32>, Error>,
) -> Result<Vec<f32>, Error> {
    let kept = samples.len();
    match ffmpeg(room_beside(&mut samples, limit)) {
        Some(Ok(more)) if more.len() > kept => return Ok(more),
        Some(Err(Error::Cancelled)) => return Err(Error::Cancelled),
        Some(Err(Error::TooLong | Error::NoMemory)) => {}
        _ => return Ok(samples),
    }
    // Both do not fit, which says nothing about the recording: try with all the room.
    drop(samples);
    match ffmpeg(limit) {
        Some(Ok(more)) if more.len() > kept => Ok(more),
        Some(Err(e @ (Error::Cancelled | Error::TooLong | Error::NoMemory))) => Err(e),
        _ => native(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    fn limited(name: &str, limit: usize) -> Result<Audio, Error> {
        decode_with("ffmpeg", &fixture(name), limit, &AtomicBool::new(false))
    }

    #[test]
    fn reserving_stops_at_the_limit() {
        let mut out = vec![0.0; 6];
        assert_eq!(reserve(&mut out, 4, 10), Ok(()));
        assert!(out.capacity() >= 10);
        assert_eq!(reserve(&mut out, 5, 10), Err(Error::TooLong));
        assert_eq!(reserve(&mut out, usize::MAX, 10), Err(Error::TooLong));
        let huge = usize::MAX / 2;
        assert_eq!(reserve(&mut out, huge, usize::MAX), Err(Error::NoMemory));
    }

    #[test]
    fn long_audio_is_refused() {
        // Without resampling, with resampling, and with a 2 s gap after the first second.
        for name in ["tone.wav", "tone.mp3", "tone.flac", "gap.mkv"] {
            let whole = limited(name, MAX_SAMPLES).unwrap().samples.len();
            let exact = limited(name, whole).map(|a| a.samples.len());
            assert_eq!(exact, Ok(whole), "{name}");
            assert_eq!(limited(name, whole - 1), Err(Error::TooLong), "{name}");
        }
        // One second fits, so here it is the silence that does not.
        assert_eq!(limited("gap.mkv", 20_000), Err(Error::TooLong));
    }

    #[test]
    fn ffmpeg_shares_the_limit() {
        if std::process::Command::new("ffmpeg").output().is_err() {
            eprintln!("skipped: ffmpeg is not installed");
            return;
        }
        assert!(limited("tone.wma", 30_000).is_ok());
        assert_eq!(limited("tone.wma", 10_000), Err(Error::TooLong));

        // Damaged in the middle: what the first decoder kept counts too.
        let mut data = std::fs::read(fixture("clusters.mkv")).unwrap();
        data[2_484..2_884].fill(0x55);
        let path = std::env::temp_dir().join(format!("media-limit-{}.mkv", std::process::id()));
        std::fs::write(&path, data).unwrap();
        let cancel = AtomicBool::new(false);
        let count = |program, limit| {
            decode_with(program, &path, limit, &cancel).map(|audio| audio.samples.len())
        };
        let kept = count("no-such-ffmpeg-program", MAX_SAMPLES).unwrap();
        let recovered = count("ffmpeg", MAX_SAMPLES).unwrap();
        let shared = count("ffmpeg", kept + recovered);
        // Only one of them fits, and then not even that.
        let alone = count("ffmpeg", recovered);
        let too_long = count("ffmpeg", recovered - 1);
        let _ = std::fs::remove_file(&path);
        assert!(recovered > kept);
        assert_eq!(shared, Ok(recovered));
        assert_eq!(alone, Ok(recovered));
        assert_eq!(too_long, Err(Error::TooLong));
    }

    #[test]
    fn unused_capacity_counts_towards_the_limit() {
        // As when the container announces far more audio than can be read.
        let mut samples = Vec::with_capacity(4_000);
        samples.resize(1_000, 0.0);
        let room = room_beside(&mut samples, 10_000);
        assert!(room > 6_000, "{room}");
        let mut more = Vec::new();
        while reserve(&mut more, 100, room).is_ok() {
            more.resize(more.len() + 100, 0.0f32);
        }
        assert!(samples.capacity() + more.capacity() <= 10_000);
    }

    #[test]
    fn recovery_reports_why_it_stopped() {
        // 40 samples were kept of at most 100, so FFmpeg first gets room for 60.
        let run = |shared: Result<usize, Error>, alone: Result<usize, Error>| {
            let ffmpeg = |limit| {
                let result = if limit == 100 { &alone } else { &shared };
                Some(result.clone().map(|n| vec![0.0; n]))
            };
            recover(vec![0.0; 40], 100, ffmpeg, || Ok(vec![0.0; 40])).map(|s| s.len())
        };
        let unused = || Err(Error::Io("must not be tried".into()));
        let failed = || Err(Error::Unsupported("x".into()));
        assert_eq!(run(Ok(50), unused()), Ok(50));
        assert_eq!(run(Ok(30), unused()), Ok(40));
        assert_eq!(run(failed(), unused()), Ok(40));
        assert_eq!(run(Err(Error::Cancelled), unused()), Err(Error::Cancelled));
        for full in [Error::TooLong, Error::NoMemory] {
            assert_eq!(run(Err(full.clone()), Ok(90)), Ok(90));
            assert_eq!(run(Err(full.clone()), Ok(30)), Ok(40));
            assert_eq!(run(Err(full.clone()), failed()), Ok(40));
            for error in [Error::TooLong, Error::NoMemory, Error::Cancelled] {
                assert_eq!(run(Err(full.clone()), Err(error.clone())), Err(error));
            }
        }
    }

    #[test]
    fn missing_ffmpeg_is_explained() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.wma");
        let cancel = AtomicBool::new(false);
        match decode_with("no-such-ffmpeg-program", &path, MAX_SAMPLES, &cancel) {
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
        let result = native::decode(&path, MAX_SAMPLES, &AtomicBool::new(false));
        let _ = std::fs::remove_file(&path);
        match result {
            Err(Error::Unsupported(m)) => assert!(m.contains("too complex"), "{m}"),
            other => panic!("unexpected {:?}", other.map(|(s, _)| s.len())),
        }
    }
}
