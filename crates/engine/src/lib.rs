//! Speech recognition on top of vendored whisper.cpp (Whisper and Parakeet models).
//! The public signatures here are the contract with the app crate.
mod ffi;
mod split;

use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    fmt,
    fs::File,
    io::{BufReader, Read, Seek},
    ptr::{self, NonNull},
    sync::{
        atomic::{AtomicBool, Ordering},
        Once,
    },
};

use split::{Piece, SAMPLE_RATE};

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

pub struct Engine {
    model: Model,
}

enum Model {
    Whisper(NonNull<ffi::Whisper>),
    Parakeet(NonNull<ffi::Parakeet>),
}

// SAFETY: a context is owned by exactly one `Engine`, has no thread affinity, and
// every use goes through `&mut self` or `Drop`.
unsafe impl Send for Engine {}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: the pointer came from the matching loader and is freed once.
        unsafe {
            match self.model {
                Model::Whisper(h) => ffi::xt_whisper_free(h.as_ptr()),
                Model::Parakeet(h) => ffi::xt_parakeet_free(h.as_ptr()),
            }
        }
    }
}

/// The model file, read through callbacks so that C++ never handles the path
/// (it cannot open non-ANSI paths on Windows with this toolchain).
struct Source {
    file: BufReader<File>,
    eof: bool,
}

extern "C" fn read_model(source: *mut c_void, out: *mut c_void, len: usize) -> usize {
    // SAFETY: `source` is the `Source` passed to the loader and `out` holds `len` bytes.
    let (source, out) = unsafe {
        ptr::write_bytes(out.cast::<u8>(), 0, len);
        (
            &mut *source.cast::<Source>(),
            std::slice::from_raw_parts_mut(out.cast::<u8>(), len),
        )
    };
    if source.file.read_exact(out).is_err() {
        source.eof = true;
    }
    len
}

extern "C" fn model_eof(source: *mut c_void) -> bool {
    // SAFETY: `source` is the `Source` passed to the loader.
    unsafe { (*source.cast::<Source>()).eof }
}

/// Rejects files that are not the requested kind of model. Loading a Whisper
/// file as Parakeet (same magic) could abort the process inside ggml.
fn check_header(file: &mut BufReader<File>, kind: ModelKind) -> Result<(), Error> {
    const MAGIC: u32 = 0x6767_6d6c;
    let mut header = [0u8; 8];
    file.read_exact(&mut header)
        .and_then(|()| file.rewind())
        .map_err(|e| Error::Load(e.to_string()))?;
    let word = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap_or_default());
    if word(0) != MAGIC {
        return Err(Error::Load("not a ggml model file".into()));
    }
    // Every Whisper vocabulary has over 50k entries; Parakeet ones are far smaller.
    let is_whisper = word(4) >= 50_000;
    if is_whisper != (kind == ModelKind::Whisper) {
        return Err(Error::Load(format!("the file is not a {kind:?} model")));
    }
    Ok(())
}

fn cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
            && is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

extern "C" fn should_abort(cancel: *mut c_void) -> bool {
    // SAFETY: `cancel` is the caller's `AtomicBool`, borrowed for the whole run.
    unsafe { (*cancel.cast::<AtomicBool>()).load(Ordering::Relaxed) }
}

struct ProgressSink<'a>(&'a mut dyn FnMut(f32));

extern "C" fn on_progress(sink: *mut c_void, percent: c_int) {
    // SAFETY: `sink` is the `ProgressSink` on the stack of `run_whisper`.
    let sink = unsafe { &mut *sink.cast::<ProgressSink>() };
    (sink.0)(percent.clamp(0, 100) as f32 / 100.0);
}

/// # Safety
/// `text` must be null or a NUL-terminated string.
unsafe fn bytes<'a>(text: *const c_char) -> &'a [u8] {
    if text.is_null() {
        b""
    } else {
        CStr::from_ptr(text).to_bytes()
    }
}

fn samples_to_ms(samples: usize) -> u64 {
    samples as u64 * 1000 / SAMPLE_RATE as u64
}

fn run_error(code: c_int, cancel: &AtomicBool) -> Result<(), Error> {
    if cancel.load(Ordering::Relaxed) {
        Err(Error::Cancelled)
    } else if code != 0 {
        Err(Error::Failed(format!("engine error {code}")))
    } else {
        Ok(())
    }
}

impl Engine {
    /// Takes an open file, so that the caller can verify it and be sure that the same
    /// file is loaded. The native parser is not hardened against crafted models.
    pub fn load(model: File, kind: ModelKind) -> Result<Self, Error> {
        // Must stay ahead of any C++ call: the libraries are compiled for AVX2.
        if !cpu_supported() {
            return Err(Error::UnsupportedCpu);
        }
        static SILENCE: Once = Once::new();
        // SAFETY: only installs no-op log callbacks.
        SILENCE.call_once(|| unsafe { ffi::xt_silence_logs() });

        let mut file = BufReader::with_capacity(1 << 20, model);
        check_header(&mut file, kind)?;
        let mut source = Source { file, eof: false };
        let user = ptr::from_mut(&mut source).cast::<c_void>();

        // SAFETY: `source` outlives the call, and the loader is not used after it.
        let model = unsafe {
            match kind {
                ModelKind::Whisper => {
                    NonNull::new(ffi::xt_whisper_load(user, read_model, model_eof))
                        .map(Model::Whisper)
                }
                ModelKind::Parakeet => {
                    NonNull::new(ffi::xt_parakeet_load(user, read_model, model_eof))
                        .map(Model::Parakeet)
                }
            }
        };
        match model {
            Some(model) => Ok(Engine { model }),
            None => Err(Error::Load(
                "the file is damaged, or there is not enough memory".into(),
            )),
        }
    }

    /// `pcm` is 16 kHz mono. `progress` receives 0.0..=1.0. Setting `cancel` stops promptly.
    pub fn transcribe(
        &mut self,
        pcm: &[f32],
        options: &Options,
        progress: &mut dyn FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<Vec<Segment>, Error> {
        run_error(0, cancel)?;
        if split::is_silent(pcm) {
            progress(1.0);
            return Ok(Vec::new());
        }
        let threads = options.threads.clamp(1, 512) as c_int;
        progress(0.0);
        let segments = match self.model {
            Model::Whisper(h) => run_whisper(
                h,
                pcm,
                options.language.as_deref(),
                threads,
                progress,
                cancel,
            )?,
            Model::Parakeet(h) => run_parakeet(h, pcm, threads, progress, cancel)?,
        };
        progress(1.0);
        Ok(segments)
    }
}

fn run_whisper(
    h: NonNull<ffi::Whisper>,
    pcm: &[f32],
    language: Option<&str>,
    threads: c_int,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Vec<Segment>, Error> {
    let language = language.unwrap_or("auto");
    let unknown = || Error::Failed(format!("unknown language \"{language}\""));
    let code_name = CString::new(language).map_err(|_| unknown())?;
    let n = c_int::try_from(pcm.len()).map_err(|_| Error::Failed("audio is too long".into()))?;
    let mut sink = ProgressSink(progress);

    // SAFETY: every pointer stays valid for the duration of the call.
    let code = unsafe {
        ffi::xt_whisper_run(
            h.as_ptr(),
            pcm.as_ptr(),
            n,
            code_name.as_ptr(),
            threads,
            on_progress,
            ptr::from_mut(&mut sink).cast(),
            should_abort,
            ptr::from_ref(cancel).cast_mut().cast(),
        )
    };
    if code == -100 {
        return Err(unknown());
    }
    run_error(code, cancel)?;

    let total = samples_to_ms(pcm.len());
    let mut segments = Vec::new();
    // SAFETY: indices are below the segment count; texts are copied immediately.
    unsafe {
        for i in 0..ffi::xt_whisper_segments(h.as_ptr()) {
            let (mut t0, mut t1) = (0, 0);
            let text = bytes(ffi::xt_whisper_segment(h.as_ptr(), i, &mut t0, &mut t1));
            let ms = |t: i64| (t.max(0) as u64 * 10).min(total);
            split::push_segment(&mut segments, ms(t0), ms(t1), text);
        }
    }
    Ok(segments)
}

fn run_parakeet(
    h: NonNull<ffi::Parakeet>,
    pcm: &[f32],
    threads: c_int,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Vec<Segment>, Error> {
    let mut segments = Vec::new();
    for range in split::chunks(pcm) {
        run_error(0, cancel)?;
        let chunk = &pcm[range.clone()];
        if !split::is_silent(chunk) {
            // Very short tails are padded to one second.
            let mut padded;
            let input = if chunk.len() < SAMPLE_RATE {
                padded = chunk.to_vec();
                padded.resize(SAMPLE_RATE, 0.0);
                &padded[..]
            } else {
                chunk
            };
            // SAFETY: the buffer and `cancel` outlive the call; a chunk fits in c_int.
            let code = unsafe {
                ffi::xt_parakeet_run(
                    h.as_ptr(),
                    input.as_ptr(),
                    input.len() as c_int,
                    threads,
                    should_abort,
                    ptr::from_ref(cancel).cast_mut().cast(),
                )
            };
            run_error(code, cancel)?;
            let offset = samples_to_ms(range.start);
            let pieces = parakeet_pieces(h, offset, samples_to_ms(range.end));
            split::sentences(&pieces, &mut segments);
        }
        progress(range.end as f32 / pcm.len() as f32);
    }
    Ok(segments)
}

/// Tokens of the last run, with times shifted into the whole recording.
fn parakeet_pieces(h: NonNull<ffi::Parakeet>, offset_ms: u64, end_ms: u64) -> Vec<Piece> {
    let ms = |t: i64| (offset_ms + t.max(0) as u64 * 10).min(end_ms);
    let mut pieces = Vec::new();
    // SAFETY: indices are below the reported counts, and the token strings live in
    // the context. `buffer` is large enough for any vocabulary piece.
    unsafe {
        let mut buffer = [0u8; 256];
        for segment in 0..ffi::xt_parakeet_segments(h.as_ptr()) {
            for i in 0..ffi::xt_parakeet_tokens(h.as_ptr(), segment) {
                let token = ffi::xt_parakeet_token(h.as_ptr(), segment, i);
                if token.text.is_null() {
                    continue;
                }
                let len = ffi::xt_parakeet_piece(
                    token.text,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as c_int,
                );
                let len = (len.max(0) as usize).min(buffer.len() - 1);
                if len > 0 {
                    pieces.push(Piece {
                        start_ms: ms(token.t0),
                        end_ms: ms(token.t1),
                        text: buffer[..len].to_vec(),
                    });
                }
            }
        }
    }
    pieces
}
