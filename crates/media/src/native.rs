//! Pure-Rust (plus libopus) decoding through symphonia.

use crate::{mp4, resample::Resampler, reserve, Error, SAMPLE_RATE};
use std::{
    fs::File,
    io::{ErrorKind, Read, Seek},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
};
use symphonia::core::{
    codecs::{
        audio::{well_known::CODEC_ID_OPUS, AudioDecoder, AudioDecoderOptions},
        registry::CodecRegistry,
        CodecParameters,
    },
    errors::Error as SymError,
    formats::{probe::Hint, FormatOptions, FormatReader, TrackType},
    io::MediaSourceStream,
    meta::MetadataOptions,
    packet::Packet,
};
use symphonia_adapter_libopus::OpusDecoder;

/// Sample rates outside this range are taken as a broken file.
const RATES: std::ops::RangeInclusive<u32> = 1_000..=768_000;
/// Largest output preallocation taken from container metadata (two hours).
const MAX_RESERVE: u64 = 2 * 3600 * SAMPLE_RATE as u64;
/// Shorter gaps are rounding or encoder delay. A longer one than the maximum is taken
/// as a damaged timestamp.
const GAPS: std::ops::RangeInclusive<f64> = 0.1..=3600.0;
/// Start of an ASF (WMA/WMV) file. Symphonia cannot read it, but its scanning
/// probe could mistake bytes inside one for another format.
const ASF_MAGIC: [u8; 4] = [0x30, 0x26, 0xB2, 0x75];

fn codecs() -> &'static CodecRegistry {
    static CODECS: OnceLock<CodecRegistry> = OnceLock::new();
    CODECS.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder::<OpusDecoder>();
        registry
    })
}

fn unsupported(what: impl ToString) -> Error {
    Error::Unsupported(what.to_string())
}

/// An audio track with its decoder.
struct Selected {
    track_id: u32,
    decoder: Box<dyn AudioDecoder>,
}

fn select(format: &dyn FormatReader) -> Result<Selected, Error> {
    let Some(track) = format.default_track(TrackType::Audio) else {
        // A track without parameters is one symphonia could not identify.
        return Err(
            if format.tracks().iter().any(|t| t.codec_params.is_none()) {
                unsupported("unknown codec")
            } else {
                Error::NoAudio
            },
        );
    };
    let Some(CodecParameters::Audio(params)) = &track.codec_params else {
        return Err(unsupported("unknown codec"));
    };
    let mut params = params.clone();
    if params.codec == CODEC_ID_OPUS {
        // libopus always decodes to 48 kHz here, whatever the original input rate was.
        params.sample_rate = Some(48_000);
        // The adapter reads the pre-skip from an `OpusHead` block.
        if track.delay.is_some() {
            // Ogg: the demuxer already trims it, so the adapter must not do it again.
            params.extra_data = None;
        } else if let Some(head) = params.extra_data.as_mut() {
            // MP4 stores the same fields big-endian (version 0, `dOps`); swap the
            // pre-skip, which would otherwise read as 0.3 s instead of 6.5 ms.
            if head.len() >= 12 && head[8] == 0 {
                head.swap(10, 11);
            }
        }
    }
    // HE-AAC: symphonia 0.6.1 only implements AAC-LC.
    // - Hierarchical signalling (the configuration starts with object type SBR or PS):
    //   the decoder refuses it ("aac too complex"), so it goes to the FFmpeg fallback.
    // - Backward-compatible signalling (common in MP4) or signalling only inside the
    //   stream (ADTS): it goes unnoticed (symphonia-common reads the sync extension
    //   only when `sbr_ps_info.is_some()`, which looks inverted). The SBR data is
    //   skipped and the LC core is decoded at its own, halved, sample rate. Duration
    //   and pitch are correct; only the upper half of the band is lost. The core of
    //   common 44.1/48 kHz HE-AAC still reaches 11-12 kHz, above what 16 kHz output
    //   can hold, so this is accepted.
    let decoder = codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(unsupported)?;
    Ok(Selected {
        track_id: track.id,
        decoder,
    })
}

/// Why the end of the file was not reached normally.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Damage {
    None,
    /// Some packets were lost.
    Partial,
    /// Reading stopped at a damaged place; there may be more audio after it.
    Stopped,
}

/// Presentation time of a packet in seconds.
fn seconds(format: &dyn FormatReader, packet: &Packet) -> Option<f64> {
    let track = format.tracks().iter().find(|t| t.id == packet.track_id)?;
    Some(track.time_base?.calc_time(packet.pts)?.as_secs_f64())
}

/// Fails with `TooLong` before `limit` samples are exceeded.
pub(crate) fn decode(
    path: &Path,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, Damage), Error> {
    let io = |e: std::io::Error| Error::Io(e.to_string());
    if !std::fs::metadata(path).map_err(io)?.is_file() {
        return Err(Error::Io("not a regular file".into()));
    }
    let mut file = File::open(path).map_err(io)?;
    let mut magic = [0; 4];
    if file.read_exact(&mut magic).is_ok() && magic == ASF_MAGIC {
        return Err(unsupported("Windows Media"));
    }
    file.rewind().map_err(io)?;

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(&ext.to_ascii_lowercase());
    }
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(unsupported)?;

    let mut selected = select(format.as_ref())?;
    // Unreadable edit lists only cost the delay, so errors are ignored.
    let delay = if format.format_info().short_name == "isomp4" {
        File::open(path)
            .and_then(|mut f| mp4::start_delay(&mut f, selected.track_id))
            .unwrap_or(0.0)
    } else {
        0.0
    };

    let mut out = Vec::new();
    let frames = format.default_track(TrackType::Audio).and_then(|t| {
        let rate = match &t.codec_params {
            Some(CodecParameters::Audio(p)) => p.sample_rate?,
            _ => return None,
        };
        Some(t.num_frames?.saturating_mul(u64::from(SAMPLE_RATE)) / u64::from(rate.max(1)))
    });
    if let Some(n) = frames {
        // Only an optimisation, so a failure is ignored.
        let expected = n.min(MAX_RESERVE) as usize + SAMPLE_RATE as usize;
        let _ = reserve(&mut out, expected.min(limit), limit);
    }

    let mut resampler: Option<(u32, Resampler)> = None;
    let mut interleaved: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    let mut bad_packets = 0u64;
    let mut damage = Damage::None;
    // Earliest timestamp seen: the start of the recording, as players show it.
    let mut origin = f64::INFINITY;
    // Seconds of audio, including silence, produced so far.
    let mut position = 0.0;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // Chained Ogg streams: the tracks changed, start again with the new one.
            Err(SymError::ResetRequired) => {
                selected = select(format.as_ref())?;
                // The clock restarts: carry on from the current position.
                origin = f64::NAN;
                continue;
            }
            // A truncated file; keep what was read. Not reported as damage, because WAV
            // files written to a pipe declare a false length and also end like this.
            Err(SymError::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(SymError::IoError(e)) => return Err(io(e)),
            Err(e) if out.is_empty() => return Err(unsupported(e)),
            Err(_) => {
                damage = Damage::Stopped;
                break;
            }
        };
        let time = seconds(format.as_ref(), &packet);
        if let Some(time) = time {
            origin = if origin.is_nan() {
                time - position
            } else if position == 0.0 {
                origin.min(time)
            } else {
                origin
            };
        }
        if packet.track_id != selected.track_id {
            continue;
        }
        let decoded = match selected.decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymError::DecodeError(_) | SymError::IoError(_)) => {
                bad_packets += 1;
                // Streams cut from a longer one often start with undecodable packets.
                if position > 0.0 {
                    damage = Damage::Partial;
                }
                continue;
            }
            Err(e) => return Err(unsupported(e)),
        };
        let rate = decoded.spec().rate();
        let channels = decoded.num_planes();
        if decoded.frames() == 0 || channels == 0 {
            continue;
        }
        if !RATES.contains(&rate) {
            return Err(unsupported(format!("sample rate of {rate} Hz")));
        }
        decoded.copy_to_vec_interleaved(&mut interleaved);
        mono.clear();
        mono.extend(interleaved.chunks_exact(channels).map(|frame| {
            let s = frame.iter().sum::<f32>() / channels as f32;
            // Float files can carry NaN or infinity.
            if s.is_finite() {
                s
            } else {
                0.0
            }
        }));
        // Silence takes the place of missing audio, so that later times stay right.
        let gap = time.map_or(0.0, |t| t - origin + delay - position);
        let gap = if GAPS.contains(&gap) { gap } else { 0.0 };
        // The rate can change mid-stream: flush the old filter and start another.
        if gap > 0.0 || resampler.as_ref().is_some_and(|(r, _)| *r != rate) {
            if let Some((_, old)) = resampler.take() {
                old.finish(&mut out);
            }
            let silence = (gap * f64::from(SAMPLE_RATE)).round() as usize;
            reserve(&mut out, silence, limit)?;
            out.resize(out.len() + silence, 0.0);
        }
        position += gap + mono.len() as f64 / f64::from(rate);
        let (_, resampler) = resampler.get_or_insert_with(|| (rate, Resampler::new(rate)));
        // Includes the tail, so `finish` needs no check of its own.
        reserve(&mut out, resampler.upcoming(mono.len()), limit)?;
        resampler.push(&mono, &mut out);
    }

    if let Some((_, last)) = resampler {
        last.finish(&mut out);
    }
    if out.is_empty() {
        return Err(if bad_packets > 0 {
            unsupported("no audio could be decoded")
        } else {
            Error::NoAudio
        });
    }
    Ok((out, damage))
}
