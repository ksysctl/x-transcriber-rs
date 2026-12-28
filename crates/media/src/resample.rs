//! Streaming Kaiser-windowed sinc resampler to 16 kHz, with a polyphase table.

use crate::SAMPLE_RATE;
use std::f64::consts::PI;

/// Stop-band attenuation in dB.
const ATTENUATION: f64 = 80.0;
/// Upper bound on the table size; finer positions are rounded to the nearest phase.
const MAX_PHASES: u64 = 1024;
const LANES: usize = 8;

pub(crate) struct Resampler {
    /// Output samples per `down` input samples (reduced ratio).
    up: u64,
    down: u64,
    phases: u64,
    taps: usize,
    /// `phases + 1` filters of `taps` coefficients each. Empty when no resampling is needed.
    table: Vec<f32>,
    buf: Vec<f32>,
    /// Start of the next output's window in `buf`.
    pos: usize,
    /// Position between two input samples, in units of `1 / up`.
    frac: u64,
    consumed: u64,
    produced: u64,
}

impl Resampler {
    /// `rate` must be non-zero.
    pub(crate) fn new(rate: u32) -> Self {
        let g = gcd(u64::from(rate), u64::from(SAMPLE_RATE));
        let up = u64::from(SAMPLE_RATE) / g;
        let down = u64::from(rate) / g;
        let mut r = Resampler {
            up,
            down,
            phases: up.min(MAX_PHASES),
            taps: 0,
            table: Vec::new(),
            buf: Vec::new(),
            pos: 0,
            frac: 0,
            consumed: 0,
            produced: 0,
        };
        if rate == SAMPLE_RATE {
            return r;
        }

        // Pass band to about 0.44 and stop band from about 0.51 of the lower of the two rates.
        let low = f64::from(rate.min(SAMPLE_RATE));
        let cutoff = 0.475 * low / f64::from(rate);
        let transition = 0.0625 * low / f64::from(rate);
        let order = (ATTENUATION - 7.95) / (2.285 * 2.0 * PI * transition);
        let half = (order / 2.0).ceil() as usize;
        let taps = 2 * half;
        let beta = 0.1102 * (ATTENUATION - 8.7);

        let mut table = Vec::with_capacity(taps * (r.phases as usize + 1));
        for p in 0..=r.phases {
            let start = table.len();
            let offset = p as f64 / r.phases as f64;
            for k in 0..taps {
                let t = k as f64 + 1.0 - half as f64 - offset;
                let x = t / half as f64;
                let window = bessel_i0(beta * (1.0 - x * x).max(0.0).sqrt()) / bessel_i0(beta);
                let angle = 2.0 * PI * cutoff * t;
                let sinc = if t == 0.0 { 1.0 } else { angle.sin() / angle };
                table.push((2.0 * cutoff * sinc * window) as f32);
            }
            let sum: f32 = table[start..].iter().sum();
            table[start..].iter_mut().for_each(|c| *c /= sum);
        }
        r.taps = taps;
        r.table = table;
        // History before the first sample, so that the output is not delayed.
        r.buf = vec![0.0; half - 1];
        r
    }

    /// Samples still to be appended, tail included, if `input` more samples are fed.
    pub(crate) fn upcoming(&self, input: usize) -> usize {
        let total = ((self.consumed + input as u64) * self.up).div_ceil(self.down);
        (total - self.produced) as usize
    }

    /// Feeds input samples and appends every output sample that is now computable.
    pub(crate) fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.table.is_empty() {
            out.extend_from_slice(input);
            return;
        }
        self.consumed += input.len() as u64;
        self.buf.extend_from_slice(input);
        self.run(u64::MAX, out);
    }

    /// Appends the tail, so that the total output is `ceil(input * 16000 / rate)` samples.
    pub(crate) fn finish(mut self, out: &mut Vec<f32>) {
        if self.table.is_empty() {
            return;
        }
        let total = (self.consumed * self.up).div_ceil(self.down);
        // Enough silence for every remaining window, also when `down / up` is large.
        let silence = self.taps + (self.down / self.up) as usize + 1;
        self.buf.resize(self.buf.len() + silence, 0.0);
        self.run(total, out);
    }

    fn run(&mut self, limit: u64, out: &mut Vec<f32>) {
        while self.produced < limit && self.pos + self.taps <= self.buf.len() {
            let phase = ((self.frac * self.phases + self.up / 2) / self.up) as usize;
            let filter = &self.table[phase * self.taps..][..self.taps];
            out.push(dot(filter, &self.buf[self.pos..][..self.taps]));
            self.produced += 1;
            self.frac += self.down;
            self.pos += (self.frac / self.up) as usize;
            self.frac %= self.up;
        }
        let used = self.pos.min(self.buf.len());
        self.buf.drain(..used);
        self.pos -= used;
    }
}

/// Dot product written with independent lanes so that it vectorizes.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a_chunks, a_tail) = a.as_chunks::<LANES>();
    let (b_chunks, b_tail) = b.as_chunks::<LANES>();
    let tail: f32 = a_tail.iter().zip(b_tail).map(|(x, y)| x * y).sum();
    let mut acc = [0.0f32; LANES];
    for (x, y) in a_chunks.iter().zip(b_chunks) {
        for i in 0..LANES {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + tail
}

/// Zeroth-order modified Bessel function of the first kind.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..50 {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum += term;
        if term < sum * 1e-12 {
            break;
        }
    }
    sum
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(rate: u32, freq: f64, chunk: usize) -> Vec<f32> {
        let input: Vec<f32> = (0..rate)
            .map(|i| (2.0 * PI * freq * f64::from(i) / f64::from(rate)).sin() as f32)
            .collect();
        let mut r = Resampler::new(rate);
        let mut out = Vec::new();
        input.chunks(chunk).for_each(|c| r.push(c, &mut out));
        r.finish(&mut out);
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn keeps_length_timing_and_level() {
        for rate in [
            8_000, 11_025, 22_050, 32_000, 44_100, 48_000, 96_000, 44_101,
        ] {
            let out = run(rate, 1_000.0, 1_000);
            assert_eq!(out.len(), 16_000, "{rate}");
            for (i, s) in out.iter().enumerate().take(15_000).skip(1_000) {
                let want = (2.0 * PI * 1_000.0 * i as f64 / 16_000.0).sin() as f32;
                assert!((s - want).abs() < 0.01, "{rate} at {i}: {s} != {want}");
            }
        }
    }

    #[test]
    fn rejects_frequencies_above_nyquist() {
        for freq in [8_500.0, 10_000.0, 15_000.0, 23_000.0] {
            let out = run(48_000, freq, 4_096);
            let level = rms(&out[1_000..15_000]);
            assert!(level < 3e-4, "{freq} Hz leaks: {level}");
        }
    }

    #[test]
    fn chunking_does_not_change_the_result() {
        assert_eq!(run(44_100, 440.0, 1), run(44_100, 440.0, 44_100));
    }

    #[test]
    fn handles_extreme_ratios() {
        for rate in [1_000, 767_999] {
            assert_eq!(run(rate, 100.0, 333).len(), 16_000, "{rate}");
        }
    }
}
