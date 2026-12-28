use media::{decode, is_supported, Audio, Error, EXTENSIONS, SAMPLE_RATE};
use std::{
    f64::consts::PI,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn has_ffmpeg() -> bool {
    Command::new("ffmpeg").arg("-version").output().is_ok()
}

fn run_audio(path: &Path) -> Result<Audio, Error> {
    decode(path, &AtomicBool::new(false))
}

fn run(path: &Path) -> Result<Vec<f32>, Error> {
    run_audio(path).map(|audio| audio.samples)
}

/// Whether the 100 ms starting at `at` seconds are silent.
fn silent_at(samples: &[f32], at: f64) -> bool {
    let start = (at * f64::from(SAMPLE_RATE)) as usize;
    samples[start..start + 1_600].iter().all(|s| s.abs() < 0.01)
}

/// A temporary file that is removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str, data: &[u8]) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::write(&path, data).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Checks the duration, the 440 Hz tone and its level. FFmpeg's `sine` source has an
/// amplitude of 1/8, and upmixing to stereo scales it by 1/sqrt(2).
fn check(name: &str, samples: &[f32]) {
    let seconds = samples.len() as f64 / f64::from(SAMPLE_RATE);
    assert!((seconds - 1.5).abs() < 0.08, "{name}: {seconds} s");
    let body = &samples[1_600..samples.len() - 1_600];
    let n = body.len() as f64;
    let (mut re, mut im, mut power) = (0.0, 0.0, 0.0);
    for (i, &s) in body.iter().enumerate() {
        let angle = 2.0 * PI * 440.0 * i as f64 / f64::from(SAMPLE_RATE);
        re += f64::from(s) * angle.cos();
        im += f64::from(s) * angle.sin();
        power += f64::from(s).powi(2);
    }
    let amplitude = 2.0 * re.hypot(im) / n;
    let purity = (amplitude * amplitude / 2.0) / (power / n);
    assert!(purity > 0.95, "{name}: purity {purity}");
    assert!(
        (0.07..0.14).contains(&amplitude),
        "{name}: amplitude {amplitude}"
    );
}

#[test]
fn every_extension_decodes() {
    for ext in EXTENSIONS {
        if *ext == "wma" {
            continue;
        }
        let path = fixture(&format!("tone.{ext}"));
        assert!(is_supported(&path));
        let audio = run_audio(&path).unwrap_or_else(|e| panic!("{ext}: {e}"));
        assert!(!audio.damaged, "{ext}");
        check(ext, &audio.samples);
    }
}

#[test]
fn other_codec_and_container_pairs_decode() {
    for name in ["opus.ogg", "opus.mp4", "vorbis.webm"] {
        let samples = run(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        check(name, &samples);
    }
}

#[test]
fn opus_start_is_not_cut() {
    for name in ["tone.opus", "opus.mp4", "tone.mkv", "tone.webm"] {
        let samples = run(&fixture(name)).unwrap();
        // 24000 samples expected; a double or byte-swapped pre-skip would lose more.
        assert!(
            (23_850..24_500).contains(&samples.len()),
            "{name}: {}",
            samples.len()
        );
    }
}

#[test]
fn wma_uses_ffmpeg() {
    if !has_ffmpeg() {
        eprintln!("skipped: ffmpeg is not installed");
        return;
    }
    check("wma", &run(&fixture("tone.wma")).unwrap());
}

#[test]
fn unsupported_native_codecs_use_ffmpeg() {
    if !has_ffmpeg() {
        eprintln!("skipped: ffmpeg is not installed");
        return;
    }
    for name in ["ac3.mp4", "surround.m4a"] {
        let samples = run(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            samples.len().abs_diff(24_000) < 1_500,
            "{name}: {}",
            samples.len()
        );
    }
}

#[test]
fn extension_matching() {
    assert!(is_supported(Path::new("A.MP3")));
    assert!(is_supported(Path::new("/x/y.WebM")));
    for name in ["a.txt", "mp3", "a.mp3.bak", "a."] {
        assert!(!is_supported(Path::new(name)), "{name}");
    }
}

#[test]
fn missing_file_and_directory() {
    assert!(matches!(run(&fixture("nope.mp3")), Err(Error::Io(_))));
    assert!(matches!(
        run(Path::new(env!("CARGO_MANIFEST_DIR"))),
        Err(Error::Io(_))
    ));
}

#[test]
fn garbage_and_empty_files() {
    let noise: Vec<u8> = (0..4_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    for (name, data) in [
        ("noise.mp4", &noise[..]),
        ("empty.wav", &[]),
        ("text.mp3", b"hi"),
    ] {
        let result = run(&Temp::new(name, data).0);
        assert!(
            matches!(result, Err(Error::Unsupported(_) | Error::NoAudio)),
            "{name}: {result:?}"
        );
    }
}

#[test]
fn damaged_files_never_panic() {
    for ext in EXTENSIONS {
        let data = fs::read(fixture(&format!("tone.{ext}"))).unwrap();
        let name = format!("damaged.{ext}");
        for cut in [1, 16, 100, data.len() / 3, data.len() / 2, data.len() - 7] {
            let _ = run(&Temp::new(&name, &data[..cut]).0);
        }
        for seed in 1..40usize {
            let mut bad = data.clone();
            for k in 0..8 {
                let at = (seed * 7_919 + k * k * 104_729) % bad.len();
                bad[at] ^= (seed * 31 + k) as u8 | 1;
            }
            let _ = run(&Temp::new(&name, &bad).0);
        }
    }
}

#[test]
fn truncated_file_keeps_the_beginning() {
    for name in ["tone.wav", "tone.mp3", "opus.ogg", "tone.mkv"] {
        let data = fs::read(fixture(name)).unwrap();
        let file = Temp::new(&format!("cut-{name}"), &data[..data.len() * 2 / 3]);
        let samples = run(&file.0).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            (4_000..24_000).contains(&samples.len()),
            "{name}: {}",
            samples.len()
        );
    }
}

/// The sound starts 2 s after the picture and lasts 1.5 s.
#[test]
fn late_audio_keeps_its_place() {
    for name in ["late.mp4", "late.webm"] {
        let samples = run(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(silent_at(&samples, 1.85), "{name}");
        check(name, &samples[2 * SAMPLE_RATE as usize..]);
    }
}

/// A 4 s recording without its second and third seconds.
#[test]
fn gaps_become_silence() {
    let samples = run(&fixture("gap.mkv")).unwrap();
    assert!(samples.len().abs_diff(64_000) < 1_500, "{}", samples.len());
    for (at, silent) in [(0.8, false), (1.2, true), (2.8, true), (3.2, false)] {
        assert_eq!(silent_at(&samples, at), silent, "{at}");
    }
}

/// Programs writing a WAV to a pipe cannot fill in its length.
#[test]
fn wav_with_a_placeholder_length_is_not_damaged() {
    let mut data = fs::read(fixture("tone.wav")).unwrap();
    let at = data.windows(4).position(|w| w == b"data").unwrap() + 4;
    data[at..at + 4].fill(0xff);
    let audio = run_audio(&Temp::new("piped.wav", &data).0).unwrap();
    assert!(!audio.damaged);
    check("piped.wav", &audio.samples);
}

/// The tone lasts 4 s; the second of its nine clusters is overwritten.
#[test]
fn damage_in_the_middle_is_reported_and_skipped() {
    let mut data = fs::read(fixture("clusters.mkv")).unwrap();
    data[2_484..2_884].fill(0x55);
    let audio = run_audio(&Temp::new("damaged-middle.mkv", &data).0).unwrap();
    assert!(audio.damaged);
    if has_ffmpeg() {
        let samples = audio.samples;
        assert!(samples.len().abs_diff(64_000) < 1_500, "{}", samples.len());
        assert!(!silent_at(&samples, 3.5));
    }
}

#[test]
fn file_without_audio() {
    assert_eq!(run(&fixture("noaudio.mp4")), Err(Error::NoAudio));
}

#[test]
fn cancellation() {
    let cancel = AtomicBool::new(true);
    for name in ["tone.mp3", "tone.wma"] {
        if name == "tone.wma" && !has_ffmpeg() {
            continue;
        }
        assert_eq!(
            decode(&fixture(name), &cancel),
            Err(Error::Cancelled),
            "{name}"
        );
    }
}

#[test]
fn odd_file_names() {
    let data = fs::read(fixture("tone.wma")).unwrap();
    // Windows does not allow `:` nor `|` in names.
    let name = if cfg!(windows) {
        "-concat,a b é.wma"
    } else {
        "-concat:a|b é.wma"
    };
    let file = Temp::new(name, &data);
    if has_ffmpeg() {
        check("odd name", &run(&file.0).unwrap());
    }
}
