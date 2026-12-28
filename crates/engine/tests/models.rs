//! End-to-end checks against real models. Skipped when the models are absent.
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use engine::{Engine, Error, ModelKind, Options, Segment};

/// One model in memory at a time.
static HEAVY: Mutex<()> = Mutex::new(());

const PARAKEET: &str = "ggml-parakeet-tdt-0.6b-v3-q8_0.bin";
const WHISPER: &str = "ggml-large-v3-turbo-q5_0.bin";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn model(name: &str) -> Option<PathBuf> {
    let path = root().join("models").join(name);
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipped: {} is missing", path.display());
        None
    }
}

/// Samples of a 16 kHz mono PCM16 WAV.
fn jfk() -> Vec<f32> {
    let path = root().join("vendor/whisper.cpp/samples/jfk.wav");
    let wav = std::fs::read(path).expect("jfk.wav");
    let mut at = 12;
    loop {
        let len = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        if &wav[at..at + 4] == b"data" {
            return wav[at + 8..at + 8 + len]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0)
                .collect();
        }
        at += 8 + len + len % 2;
    }
}

fn options() -> Options {
    Options {
        language: None,
        threads: 4,
    }
}

fn check(segments: &[Segment], total_ms: u64) {
    assert!(!segments.is_empty());
    let mut previous = 0;
    for s in segments {
        assert!(
            previous <= s.start_ms && s.start_ms <= s.end_ms,
            "{segments:?}"
        );
        assert!(s.end_ms <= total_ms && !s.text.is_empty(), "{segments:?}");
        previous = s.end_ms;
    }
}

fn words(segments: &[Segment]) -> String {
    let text = segments
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .collect()
}

fn run(name: &str, kind: ModelKind) {
    let _guard = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(path) = model(name) else { return };
    let mut engine = Engine::load(&path, kind).expect("load");
    let pcm = jfk();
    let cancel = AtomicBool::new(false);

    let mut reported = Vec::new();
    let segments = engine
        .transcribe(&pcm, &options(), &mut |p| reported.push(p), &cancel)
        .expect("transcribe");
    println!("{kind:?}: {segments:?}");
    check(&segments, pcm.len() as u64 / 16);
    assert!(
        words(&segments).contains("ask not what your country can do for you"),
        "{segments:?}"
    );
    assert!(reported.windows(2).all(|w| w[0] <= w[1]), "{reported:?}");
    assert_eq!(reported.last(), Some(&1.0));

    let silence = vec![0.0; 5 * 16_000];
    let quiet = engine.transcribe(&silence, &options(), &mut |_| {}, &cancel);
    assert_eq!(quiet, Ok(Vec::new()));
    assert_eq!(
        engine.transcribe(&[], &options(), &mut |_| {}, &cancel),
        Ok(Vec::new())
    );

    // Cancel while the encoder is busy.
    let delay = Duration::from_millis(400);
    let (result, latency) = thread::scope(|scope| {
        let setter = scope.spawn(|| {
            thread::sleep(delay);
            cancel.store(true, Ordering::Relaxed);
            Instant::now()
        });
        let result = engine.transcribe(&pcm, &options(), &mut |_| {}, &cancel);
        let done = Instant::now();
        (result, done.duration_since(setter.join().unwrap()))
    });
    println!("{kind:?}: cancel took {latency:?}");
    assert_eq!(result, Err(Error::Cancelled));
    assert!(latency < Duration::from_secs(2), "{latency:?}");

    // The context stays usable after a cancelled run.
    cancel.store(false, Ordering::Relaxed);
    let again = engine
        .transcribe(&pcm, &options(), &mut |_| {}, &cancel)
        .expect("transcribe after cancel");
    assert_eq!(words(&again), words(&segments));
}

#[test]
fn parakeet() {
    run(PARAKEET, ModelKind::Parakeet);
}

#[test]
fn whisper() {
    run(WHISPER, ModelKind::Whisper);
}

#[test]
fn loads_from_a_non_ascii_path() {
    let _guard = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(path) = model(PARAKEET) else { return };
    let dir = std::env::temp_dir().join(format!("xt-módelo-ñ-模型-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let link = dir.join("módelo.bin");
    #[cfg(unix)]
    std::os::unix::fs::symlink(path.canonicalize().unwrap(), &link).unwrap();
    #[cfg(not(unix))]
    std::fs::copy(&path, &link).unwrap();
    let loaded = Engine::load(&link, ModelKind::Parakeet).map(drop);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(loaded, Ok(()));
}

#[test]
fn bad_model_files_are_errors() {
    let missing = Engine::load(&root().join("models/nope.bin"), ModelKind::Whisper);
    assert!(matches!(missing, Err(Error::Load(_))));
    let not_a_model = Engine::load(&root().join("Cargo.toml"), ModelKind::Parakeet);
    assert!(matches!(not_a_model, Err(Error::Load(_))));
    if let Some(path) = model(WHISPER) {
        let wrong_kind = Engine::load(&path, ModelKind::Parakeet);
        assert!(matches!(wrong_kind, Err(Error::Load(_))));
    }
}
