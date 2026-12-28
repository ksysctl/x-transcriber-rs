//! Manual check: `transcribe <parakeet|whisper> <model> <16 kHz mono PCM16 wav>`.
use std::{fs::File, sync::atomic::AtomicBool, time::Instant};

use engine::{Engine, ModelKind, Options};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [kind, model, wav] = args.as_slice() else {
        return Err("usage: transcribe <parakeet|whisper> <model> <wav>".into());
    };
    let kind = match kind.as_str() {
        "parakeet" => ModelKind::Parakeet,
        _ => ModelKind::Whisper,
    };
    let bytes = std::fs::read(wav)?;
    let mut at = 12;
    let pcm: Vec<f32> = loop {
        let header = bytes.get(at..at + 8).ok_or("no data chunk")?;
        let len = u32::from_le_bytes(header[4..].try_into()?) as usize;
        if &header[..4] == b"data" {
            break bytes[at + 8..(at + 8 + len).min(bytes.len())]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0)
                .collect();
        }
        at += 8 + len + len % 2;
    };

    let started = Instant::now();
    let mut engine = Engine::load(File::open(model)?, kind)?;
    let loaded = started.elapsed();
    let options = Options {
        language: None,
        threads: 4,
    };
    let segments = engine.transcribe(&pcm, &options, &mut |_| {}, &AtomicBool::new(false))?;
    for s in segments {
        println!("[{:>6} - {:>6} ms] {}", s.start_ms, s.end_ms, s.text);
    }
    println!(
        "audio {:.1} s, load {loaded:.2?}, transcribe {:.2?}",
        pcm.len() as f64 / 16_000.0,
        started.elapsed() - loaded
    );
    Ok(())
}
