//! Pure helpers: silence detection, chunking and sentence building.
use std::ops::Range;

use crate::Segment;

pub const SAMPLE_RATE: usize = 16_000;
/// Longest Parakeet chunk.
const MAX_CHUNK: usize = 30 * SAMPLE_RATE;
/// How far back from the end of a window a cut may be placed.
const CUT_SEARCH: usize = 8 * SAMPLE_RATE;
const CUT_FRAME: usize = SAMPLE_RATE / 10;
/// RMS below about -60 dBFS counts as silence.
const SILENCE_RMS: f32 = 0.001;

const LONG_SEGMENT_MS: u64 = 15_000;
const LONG_SEGMENT_BYTES: usize = 240;

fn energy(frame: &[f32]) -> f32 {
    frame.iter().map(|s| s * s).sum::<f32>() / frame.len().max(1) as f32
}

/// True when no 100 ms stretch rises above the noise floor.
pub fn is_silent(pcm: &[f32]) -> bool {
    !pcm.chunks(CUT_FRAME)
        .any(|frame| energy(frame) > SILENCE_RMS * SILENCE_RMS)
}

/// Splits into contiguous ranges of at most 30 s, cutting at quiet spots.
pub fn chunks(pcm: &[f32]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    while pcm.len() - start > MAX_CHUNK {
        let from = start + MAX_CHUNK - CUT_SEARCH;
        let to = start + MAX_CHUNK;
        let mut best = (f32::INFINITY, to);
        for at in (from..=to - CUT_FRAME).step_by(CUT_FRAME / 2) {
            let level = energy(&pcm[at..at + CUT_FRAME]);
            // `<=` prefers the latest of equally quiet spots.
            if level <= best.0 {
                best = (level, at + CUT_FRAME / 2);
            }
        }
        out.push(start..best.1);
        start = best.1;
    }
    if start < pcm.len() {
        out.push(start..pcm.len());
    }
    out
}

/// One recognised sub-word piece. `text` starts with a space when it starts a word.
pub struct Piece {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: Vec<u8>,
}

fn ends_sentence(text: &[u8]) -> bool {
    let text = String::from_utf8_lossy(text);
    text.trim_end_matches(['"', '\'', ')', ']', '»', '”', '’', ' '])
        .ends_with(['.', '?', '!', '…'])
}

/// Groups the pieces of one chunk into sentences.
pub fn sentences(pieces: &[Piece], out: &mut Vec<Segment>) {
    let mut text = Vec::new();
    let (mut start, mut end) = (0, 0);
    for (i, piece) in pieces.iter().enumerate() {
        if text.is_empty() {
            start = piece.start_ms;
            end = start;
        }
        end = end.max(piece.end_ms);
        text.extend_from_slice(&piece.text);

        let word_ends = pieces
            .get(i + 1)
            .is_none_or(|next| next.text.starts_with(b" "));
        let long = end.saturating_sub(start) >= LONG_SEGMENT_MS || text.len() >= LONG_SEGMENT_BYTES;
        if word_ends && (i + 1 == pieces.len() || long || ends_sentence(&text)) {
            push_segment(out, start, end, &text);
            text.clear();
        }
    }
}

/// Appends a trimmed, non-empty segment, keeping timestamps monotonic.
pub fn push_segment(out: &mut Vec<Segment>, start_ms: u64, end_ms: u64, text: &[u8]) {
    let text = String::from_utf8_lossy(text).trim().to_string();
    if text.is_empty() {
        return;
    }
    let start_ms = start_ms.max(out.last().map_or(0, |last| last.end_ms));
    out.push(Segment {
        start_ms,
        end_ms: end_ms.max(start_ms),
        text,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_covers(pcm: &[f32], ranges: &[Range<usize>]) {
        let mut at = 0;
        for range in ranges {
            assert_eq!(range.start, at);
            assert!(!range.is_empty() && range.len() <= MAX_CHUNK);
            at = range.end;
        }
        assert_eq!(at, pcm.len());
    }

    #[test]
    fn short_input_is_one_chunk() {
        assert!(chunks(&[]).is_empty());
        for len in [1, MAX_CHUNK] {
            assert_eq!(chunks(&vec![0.1; len]), vec![0..len]);
        }
    }

    #[test]
    fn long_input_is_cut_at_the_quietest_point_without_losing_samples() {
        let mut pcm = vec![0.5; 75 * SAMPLE_RATE + 7];
        let quiet = 25 * SAMPLE_RATE..25 * SAMPLE_RATE + CUT_FRAME * 2;
        pcm[quiet.clone()].fill(0.0);
        let ranges = chunks(&pcm);
        assert_covers(&pcm, &ranges);
        assert!(quiet.contains(&ranges[0].end), "cut at {}", ranges[0].end);
    }

    #[test]
    fn uniform_and_barely_long_inputs_are_covered() {
        for len in [MAX_CHUNK + 1, 3 * MAX_CHUNK] {
            let pcm = vec![0.3; len];
            assert_covers(&pcm, &chunks(&pcm));
        }
    }

    #[test]
    fn silence_detection() {
        assert!(is_silent(&[]));
        assert!(is_silent(&vec![0.0002; SAMPLE_RATE]));
        let mut pcm = vec![0.0; 10 * SAMPLE_RATE];
        pcm[SAMPLE_RATE..SAMPLE_RATE * 2].fill(0.05);
        assert!(!is_silent(&pcm));
    }

    fn split(tokens: &[&str]) -> Vec<String> {
        let pieces: Vec<Piece> = tokens
            .iter()
            .enumerate()
            .map(|(i, t)| Piece {
                start_ms: i as u64 * 100,
                end_ms: i as u64 * 100 + 80,
                text: t.as_bytes().to_vec(),
            })
            .collect();
        let mut out = Vec::new();
        sentences(&pieces, &mut out);
        out.into_iter().map(|s| s.text).collect()
    }

    #[test]
    fn breaks_after_sentence_punctuation() {
        assert_eq!(
            split(&[" Hi", " there", ".", " Why", "?", " No", "!", " ok"]),
            ["Hi there.", "Why?", "No!", "ok"]
        );
        assert_eq!(split(&[" \"Go", ".", "\"", " Now"]), ["\"Go.\"", "Now"]);
    }

    #[test]
    fn does_not_split_inside_a_word() {
        assert_eq!(
            split(&[" Pi", " is", " 3", ".", "5", " x", ".", "com"]),
            ["Pi is 3.5 x.com"]
        );
    }

    #[test]
    fn very_long_text_is_broken_between_words() {
        let tokens = vec![" wor"; 400]
            .into_iter()
            .flat_map(|t| [t, "d"])
            .collect::<Vec<_>>();
        let out = split(&tokens);
        assert!(out.len() > 1);
        assert!(out.iter().all(|s| s.ends_with("word")));
    }

    #[test]
    fn segments_are_trimmed_monotonic_and_utf8_safe() {
        let mut out = Vec::new();
        push_segment(&mut out, 0, 500, b"  a  ");
        push_segment(&mut out, 400, 450, b"   ");
        push_segment(&mut out, 400, 450, b"\xc3");
        assert_eq!(out[0].text, "a");
        assert_eq!(out.len(), 2);
        assert_eq!((out[1].start_ms, out[1].end_ms), (500, 500));
    }
}
