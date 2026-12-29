//! Pure-Rust Whisper log-mel spectrogram (`[1, 80, 800]`) and 8-second audio ring buffer.

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::OnceLock;

pub const SMART_TURN_WINDOW_SAMPLES: usize = 128_000;
pub const WHISPER_N_FFT: usize = 400;
pub const WHISPER_N_MELS: usize = 80;
pub const WHISPER_N_FRAMES: usize = 800;
pub const WHISPER_MEL_LEN: usize = WHISPER_N_MELS * WHISPER_N_FRAMES;

const N_FREQ_BINS: usize = WHISPER_N_FFT / 2 + 1;
const LOG_FLOOR: f32 = 1e-10;
const BIT_REV_16: [usize; 16] = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];

/// Bounded 8-second (128,000-sample at 16 kHz) ring buffer storing trailing user speech.
#[derive(Debug, Clone, Default)]
pub struct AudioRingBuffer8s(VecDeque<f32>);

impl AudioRingBuffer8s {
    pub fn new() -> Self {
        Self(VecDeque::with_capacity(4096))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn push_samples(&mut self, samples: &[f32]) {
        let cap = SMART_TURN_WINDOW_SAMPLES;
        let slice = if samples.len() >= cap {
            self.0.clear();
            &samples[samples.len() - cap..]
        } else {
            self.0
                .drain(..(self.0.len() + samples.len()).saturating_sub(cap));
            samples
        };
        self.0
            .extend(slice.iter().map(|&s| if s.is_finite() { s } else { 0.0 }));
    }
    pub fn snapshot_into(&self, out: &mut Vec<f32>) {
        out.clear();
        let (a, b) = self.0.as_slices();
        out.reserve(a.len() + b.len());
        out.extend_from_slice(a);
        out.extend_from_slice(b);
    }
}

struct Tables {
    hann: [f32; WHISPER_N_FFT],
    tw16: [(f32, f32); 8],
    tw5: [[(f32, f32); 5]; 5],
    tw25: [[(f32, f32); 5]; 5],
    tw400: [[(f32, f32); 25]; 16],
    filters: Vec<(usize, Vec<f32>)>,
}

static TABLES: OnceLock<Tables> = OnceLock::new();

fn build_tables() -> Tables {
    let c_exp = |n: usize, d: f32| {
        let t = -2.0 * PI * n as f32 / d;
        (t.cos(), t.sin())
    };
    let (ls, m1) = (
        6.4_f64.ln() / 27.0,
        15.0 + 8.0_f64.ln() / (6.4_f64.ln() / 27.0),
    );
    let mel_hz = |i: usize| {
        let m = (i as f64 / 81.0) * m1;
        if m >= 15.0 {
            1000.0 * (ls * (m - 15.0)).exp()
        } else {
            m / 0.015
        }
    };
    let filters = (0..WHISPER_N_MELS)
        .map(|m| {
            let (fl, fc, fr) = (mel_hz(m), mel_hz(m + 1), mel_hz(m + 2));
            let (mut start, mut ws) = (None, Vec::new());
            for k in 0..N_FREQ_BINS {
                let f = k as f64 * 40.0;
                let w = ((f - fl) / (fc - fl).max(1e-12))
                    .min((fr - f) / (fr - fc).max(1e-12))
                    .max(0.0)
                    * (2.0 / (fr - fl).max(1e-12));
                if w > 0.0 {
                    start.get_or_insert(k);
                    ws.push(w as f32);
                } else if start.is_some() {
                    break;
                }
            }
            (start.unwrap_or(0), ws)
        })
        .collect();
    Tables {
        hann: std::array::from_fn(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / 400.0).cos()),
        tw16: std::array::from_fn(|k| c_exp(k, 16.0)),
        tw5: std::array::from_fn(|r| std::array::from_fn(|c| c_exp(r * c, 5.0))),
        tw25: std::array::from_fn(|r| std::array::from_fn(|c| c_exp(r * c, 25.0))),
        tw400: std::array::from_fn(|k| std::array::from_fn(|n| c_exp(k * n, 400.0))),
        filters,
    }
}

#[inline(always)]
fn dft5(x: [(f32, f32); 5], t: &[(f32, f32); 5]) -> (f32, f32) {
    let (mut re, mut im) = (0.0f32, 0.0f32);
    for i in 0..5 {
        re += x[i].0 * t[i].0 - x[i].1 * t[i].1;
        im += x[i].0 * t[i].1 + x[i].1 * t[i].0;
    }
    (re, im)
}

#[inline(always)]
fn fft_16(buf: &mut [(f32, f32); 16], tw16: &[(f32, f32); 8]) {
    let orig = *buf;
    for i in 0..16 {
        buf[i] = orig[BIT_REV_16[i]];
    }
    for (half, step) in [(1usize, 8usize), (2, 4), (4, 2), (8, 1)] {
        for base in (0..16).step_by(half * 2) {
            for j in 0..half {
                let ((ar, ai), (br, bi)) = (buf[base + j], buf[base + j + half]);
                let (wr, wi) = tw16[(j * step) & 7];
                let (tr, ti) = (br * wr - bi * wi, br * wi + bi * wr);
                buf[base + j] = (ar + tr, ai + ti);
                buf[base + j + half] = (ar - tr, ai - ti);
            }
        }
    }
}

fn power_spectrum_400_pair(
    fa: &[f32; WHISPER_N_FFT],
    fb: &[f32; WHISPER_N_FFT],
    pa: &mut [f32; N_FREQ_BINS],
    pb: &mut [f32; N_FREQ_BINS],
) {
    let tbl = TABLES.get_or_init(build_tables);
    let (mut s1, mut col) = ([[(0.0f32, 0.0f32); 25]; 16], [(0.0f32, 0.0f32); 16]);
    for n2 in 0..25 {
        for n1 in 0..16 {
            col[n1] = (fa[25 * n1 + n2], fb[25 * n1 + n2]);
        }
        fft_16(&mut col, &tbl.tw16);
        for k1 in 0..16 {
            let ((cr, ci), (wr, wi)) = (col[k1], tbl.tw400[k1][n2]);
            s1[k1][n2] = (cr * wr - ci * wi, cr * wi + ci * wr);
        }
    }
    let (mut spec, mut mid) = ([(0.0f32, 0.0); WHISPER_N_FFT], [[(0.0f32, 0.0); 5]; 5]);
    for (k1, row) in s1.iter().enumerate() {
        for a2 in 0..5 {
            let x = std::array::from_fn(|j| row[5 * j + a2]);
            for b1 in 0..5 {
                let ((re, im), (wr, wi)) = (dft5(x, &tbl.tw5[b1]), tbl.tw25[a2][b1]);
                mid[b1][a2] = (re * wr - im * wi, re * wi + im * wr);
            }
        }
        for (b1, &m) in mid.iter().enumerate() {
            for (b2, t) in tbl.tw5.iter().enumerate() {
                spec[k1 + 16 * (b1 + 5 * b2)] = dft5(m, t);
            }
        }
    }
    (pa[0], pb[0]) = (spec[0].0 * spec[0].0, spec[0].1 * spec[0].1);
    for k in 1..N_FREQ_BINS {
        let ((ar, ai), (br, bi)) = (spec[k], spec[WHISPER_N_FFT - k]);
        let (xar, xai) = (0.5 * (ar + br), 0.5 * (ai - bi));
        let (xbr, xbi) = (0.5 * (ai + bi), 0.5 * (br - ar));
        (pa[k], pb[k]) = (xar * xar + xai * xai, xbr * xbr + xbi * xbi);
    }
}

#[cfg(test)]
pub(crate) fn power_spectrum_400(frame: &[f32; WHISPER_N_FFT], out: &mut [f32; N_FREQ_BINS]) {
    power_spectrum_400_pair(frame, &[0.0; WHISPER_N_FFT], out, &mut [0.0; N_FREQ_BINS]);
}

fn fill_frame(
    padded: &[f32],
    hann: &[f32; WHISPER_N_FFT],
    idx: usize,
    out: &mut [f32; WHISPER_N_FFT],
) -> bool {
    let (start, mut nz) = ((idx * 160) as isize - 200, false);
    for i in 0..WHISPER_N_FFT {
        let r = start + i as isize;
        let k = if (0..128_000).contains(&r) {
            r as usize
        } else {
            r.unsigned_abs()
                .min((255_998 - r).max(0) as usize)
                .min(127_999)
        };
        let s = padded[k];
        nz |= s != 0.0;
        out[i] = s * hann[i];
    }
    nz
}

/// Extracts a `[1, 80, 800]` Whisper log-mel spectrogram (trailing 8s, left-padded with zeros,
/// zero-mean unit-variance normalized, non-finite samples sanitized to `0.0`, zero panics).
pub fn extract_whisper_mel_80x800(samples_16k: &[f32]) -> Vec<f32> {
    let tbl = TABLES.get_or_init(build_tables);
    let mut padded = vec![0.0f32; SMART_TURN_WINDOW_SAMPLES];
    let take = samples_16k.len().min(SMART_TURN_WINDOW_SAMPLES);
    let (dst, src) = (
        &mut padded[SMART_TURN_WINDOW_SAMPLES - take..],
        &samples_16k[samples_16k.len() - take..],
    );
    let (mut sum, mut sum2) = (0.0f64, 0.0f64);
    for (d, &s) in dst.iter_mut().zip(src) {
        let v = if s.is_finite() { s } else { 0.0 };
        *d = v;
        sum += f64::from(v);
        sum2 += f64::from(v) * f64::from(v);
    }
    let n = SMART_TURN_WINDOW_SAMPLES as f64;
    let mean = sum / n;
    let var = (sum2 / n - mean * mean).max(0.0);
    if var > 0.0 {
        let (m32, inv_std) = (mean as f32, (1.0 / (var + 1e-7).sqrt()) as f32);
        for s in &mut padded {
            *s = (*s - m32) * inv_std;
        }
    }
    let mut mel = vec![0.0f32; WHISPER_MEL_LEN];
    let (mut fa, mut fb) = ([0.0f32; WHISPER_N_FFT], [0.0f32; WHISPER_N_FFT]);
    let (mut pa, mut pb) = ([0.0f32; N_FREQ_BINS], [0.0f32; N_FREQ_BINS]);
    let (floor, mut max_log) = (LOG_FLOOR.log10(), f32::NEG_INFINITY);
    for pair in (0..WHISPER_N_FRAMES).step_by(2) {
        let nz_a = fill_frame(&padded, &tbl.hann, pair, &mut fa);
        let nz_b = fill_frame(&padded, &tbl.hann, pair + 1, &mut fb);
        if nz_a || nz_b {
            power_spectrum_400_pair(&fa, &fb, &mut pa, &mut pb);
        }
        for (col, pow) in [(pair, nz_a.then_some(&pa)), (pair + 1, nz_b.then_some(&pb))] {
            for (m, (base, ws)) in tbl.filters.iter().enumerate() {
                let lv = pow.map_or(floor, |p| {
                    ws.iter()
                        .enumerate()
                        .map(|(o, &w)| p[base + o] * w)
                        .sum::<f32>()
                        .max(LOG_FLOOR)
                        .log10()
                });
                mel[m * WHISPER_N_FRAMES + col] = lv;
                max_log = max_log.max(lv);
            }
        }
    }
    let clamp_min = max_log - 8.0;
    for v in &mut mel {
        let norm = ((*v).max(clamp_min) + 4.0) / 4.0;
        *v = if norm.is_finite() { norm } else { 0.0 };
    }
    mel
}
