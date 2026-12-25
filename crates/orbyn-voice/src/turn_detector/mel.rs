//! Pure-Rust Whisper log-mel spectrogram (`[1, 80, 800]`) and 8-second audio ring buffer.

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::OnceLock;

pub const SMART_TURN_SAMPLE_RATE_HZ: u32 = 16_000;
pub const SMART_TURN_WINDOW_SAMPLES: usize = 128_000;
pub const WHISPER_N_FFT: usize = 400;
pub const WHISPER_HOP_LENGTH: usize = 160;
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

    pub fn push_samples(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let cap = SMART_TURN_WINDOW_SAMPLES;
        let slice = if samples.len() > cap {
            self.0.clear();
            &samples[samples.len() - cap..]
        } else {
            let drop_n = self
                .0
                .len()
                .saturating_add(samples.len())
                .saturating_sub(cap);
            if drop_n > 0 {
                self.0.drain(..drop_n);
            }
            samples
        };
        self.0
            .extend(slice.iter().map(|&s| if s.is_finite() { s } else { 0.0 }));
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

    pub fn snapshot_into(&self, out: &mut Vec<f32>) {
        out.clear();
        let (a, b) = self.0.as_slices();
        out.reserve(a.len() + b.len());
        out.extend_from_slice(a);
        out.extend_from_slice(b);
    }

    pub fn snapshot(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.0.len());
        self.snapshot_into(&mut out);
        out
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

fn c_exp(n: usize, d: f32) -> (f32, f32) {
    let t = -2.0 * PI * n as f32 / d;
    (t.cos(), t.sin())
}

fn build_tables() -> Tables {
    let hann = std::array::from_fn(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / 400.0).cos());
    let tw16 = std::array::from_fn(|k| c_exp(k, 16.0));
    let tw5 = std::array::from_fn(|r| std::array::from_fn(|c| c_exp(r * c, 5.0)));
    let tw25 = std::array::from_fn(|r| std::array::from_fn(|c| c_exp(r * c, 25.0)));
    let tw400 = std::array::from_fn(|k| std::array::from_fn(|n| c_exp(k * n, 400.0)));
    let ls = 6.4_f64.ln() / 27.0;
    let m1 = 15.0 + 8.0_f64.ln() / ls;
    let mels: Vec<f64> = (0..82)
        .map(|i| {
            let m = (i as f64 / 81.0) * m1;
            if m >= 15.0 {
                1000.0 * (ls * (m - 15.0)).exp()
            } else {
                m / 0.015
            }
        })
        .collect();
    let filters = (0..WHISPER_N_MELS)
        .map(|m| {
            let (fl, fc, fr) = (mels[m], mels[m + 1], mels[m + 2]);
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
        hann,
        tw16,
        tw5,
        tw25,
        tw400,
        filters,
    }
}

#[inline(always)]
fn fft_16(buf: &mut [(f32, f32); 16], tw16: &[(f32, f32); 8]) {
    let orig = *buf;
    for (s, &r) in buf.iter_mut().zip(BIT_REV_16.iter()) {
        *s = orig[r];
    }
    for (half, step) in [(1usize, 8usize), (2, 4), (4, 2), (8, 1)] {
        for base in (0..16).step_by(half * 2) {
            for j in 0..half {
                let ((ar, ai), (br, bi)) = (buf[base + j], buf[base + j + half]);
                let (wr, wi) = tw16[(j * step) & 7];
                let (tr, ti) = if half == 1 {
                    (br, bi)
                } else {
                    (br * wr - bi * wi, br * wi + bi * wr)
                };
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
    let mut s1 = [[(0.0f32, 0.0f32); 25]; 16];
    let mut col = [(0.0f32, 0.0f32); 16];
    for n2 in 0..25 {
        for (n1, slot) in col.iter_mut().enumerate() {
            *slot = (fa[25 * n1 + n2], fb[25 * n1 + n2]);
        }
        fft_16(&mut col, &tbl.tw16);
        for k1 in 0..16 {
            let ((cr, ci), (wr, wi)) = (col[k1], tbl.tw400[k1][n2]);
            s1[k1][n2] = (cr * wr - ci * wi, cr * wi + ci * wr);
        }
    }
    let (mut spec, mut mid) = (
        [(0.0f32, 0.0f32); WHISPER_N_FFT],
        [[(0.0f32, 0.0f32); 5]; 5],
    );
    for (k1, row) in s1.iter().enumerate() {
        for a2 in 0..5 {
            let (x0, x1, x2, x3, x4) = (
                row[a2],
                row[5 + a2],
                row[10 + a2],
                row[15 + a2],
                row[20 + a2],
            );
            for b1 in 0..5 {
                let t = &tbl.tw5[b1];
                let re = (x0.0 * t[0].0 - x0.1 * t[0].1)
                    + (x1.0 * t[1].0 - x1.1 * t[1].1)
                    + (x2.0 * t[2].0 - x2.1 * t[2].1)
                    + (x3.0 * t[3].0 - x3.1 * t[3].1)
                    + (x4.0 * t[4].0 - x4.1 * t[4].1);
                let im = (x0.0 * t[0].1 + x0.1 * t[0].0)
                    + (x1.0 * t[1].1 + x1.1 * t[1].0)
                    + (x2.0 * t[2].1 + x2.1 * t[2].0)
                    + (x3.0 * t[3].1 + x3.1 * t[3].0)
                    + (x4.0 * t[4].1 + x4.1 * t[4].0);
                let (wr, wi) = tbl.tw25[a2][b1];
                mid[b1][a2] = (re * wr - im * wi, re * wi + im * wr);
            }
        }
        for (b1, m) in mid.iter().enumerate() {
            for (b2, t) in tbl.tw5.iter().enumerate() {
                let re = (m[0].0 * t[0].0 - m[0].1 * t[0].1)
                    + (m[1].0 * t[1].0 - m[1].1 * t[1].1)
                    + (m[2].0 * t[2].0 - m[2].1 * t[2].1)
                    + (m[3].0 * t[3].0 - m[3].1 * t[3].1)
                    + (m[4].0 * t[4].0 - m[4].1 * t[4].1);
                let im = (m[0].0 * t[0].1 + m[0].1 * t[0].0)
                    + (m[1].0 * t[1].1 + m[1].1 * t[1].0)
                    + (m[2].0 * t[2].1 + m[2].1 * t[2].0)
                    + (m[3].0 * t[3].1 + m[3].1 * t[3].0)
                    + (m[4].0 * t[4].1 + m[4].1 * t[4].0);
                spec[k1 + 16 * (b1 + 5 * b2)] = (re, im);
            }
        }
    }
    (pa[0], pb[0]) = (spec[0].0 * spec[0].0, spec[0].1 * spec[0].1);
    for k in 1..N_FREQ_BINS {
        let ((ar, ai), (br, bi)) = (spec[k], spec[WHISPER_N_FFT - k]);
        let (xar, xai, xbr, xbi) = (
            0.5 * (ar + br),
            0.5 * (ai - bi),
            0.5 * (ai + bi),
            0.5 * (br - ar),
        );
        (pa[k], pb[k]) = (xar * xar + xai * xai, xbr * xbr + xbi * xbi);
    }
}

#[cfg(test)]
pub(crate) fn power_spectrum_400(frame: &[f32; WHISPER_N_FFT], out: &mut [f32; N_FREQ_BINS]) {
    let mut unused = [0.0f32; N_FREQ_BINS];
    power_spectrum_400_pair(frame, &[0.0; WHISPER_N_FFT], out, &mut unused);
}

fn fill_frame(
    padded: &[f32],
    hann: &[f32; WHISPER_N_FFT],
    idx: usize,
    out: &mut [f32; WHISPER_N_FFT],
) -> bool {
    let (start, mut nz) = ((idx * WHISPER_HOP_LENGTH) as isize - 200, false);
    if start >= 0 && (start as usize) + WHISPER_N_FFT <= SMART_TURN_WINDOW_SAMPLES {
        let src = &padded[start as usize..start as usize + WHISPER_N_FFT];
        for i in 0..WHISPER_N_FFT {
            let s = src[i];
            nz |= s != 0.0;
            out[i] = s * hann[i];
        }
    } else {
        for (i, (slot, &h)) in out.iter_mut().zip(hann.iter()).enumerate() {
            let r = start + i as isize;
            let k = r
                .unsigned_abs()
                .min((255_998 - r).max(0) as usize)
                .min(127_999);
            nz |= padded[k] != 0.0;
            *slot = padded[k] * h;
        }
    }
    nz
}

/// Extracts a `[1, 80, 800]` Whisper log-mel spectrogram (trailing 8s, left-padded with zeros,
/// non-finite samples sanitized to `0.0`, zero panics).
pub fn extract_whisper_mel_80x800(samples_16k: &[f32]) -> Vec<f32> {
    let tbl = TABLES.get_or_init(build_tables);
    let mut padded = vec![0.0f32; SMART_TURN_WINDOW_SAMPLES];
    let take = samples_16k.len().min(SMART_TURN_WINDOW_SAMPLES);
    for (d, &s) in padded[SMART_TURN_WINDOW_SAMPLES - take..]
        .iter_mut()
        .zip(samples_16k[samples_16k.len() - take..].iter())
    {
        *d = if s.is_finite() { s } else { 0.0 };
    }
    let mut mel = vec![0.0f32; WHISPER_MEL_LEN];
    let (mut fa, mut fb) = ([0.0f32; WHISPER_N_FFT], [0.0f32; WHISPER_N_FFT]);
    let (mut pa, mut pb) = ([0.0f32; N_FREQ_BINS], [0.0f32; N_FREQ_BINS]);
    let (floor, mut max_log) = (LOG_FLOOR.log10(), f32::NEG_INFINITY);
    for pair in (0..WHISPER_N_FRAMES).step_by(2) {
        let (nz_a, nz_b) = (
            fill_frame(&padded, &tbl.hann, pair, &mut fa),
            fill_frame(&padded, &tbl.hann, pair + 1, &mut fb),
        );
        if nz_a || nz_b {
            power_spectrum_400_pair(&fa, &fb, &mut pa, &mut pb);
        }
        for (col, pow) in [(pair, nz_a.then_some(&pa)), (pair + 1, nz_b.then_some(&pb))] {
            match pow {
                None => {
                    for m in 0..WHISPER_N_MELS {
                        mel[m * WHISPER_N_FRAMES + col] = floor;
                    }
                    max_log = max_log.max(floor);
                }
                Some(p) => {
                    for (m, (base, ws)) in tbl.filters.iter().enumerate() {
                        let mut e = 0.0f32;
                        for (o, &w) in ws.iter().enumerate() {
                            e += p[base + o] * w;
                        }
                        let lv = e.max(LOG_FLOOR).log10();
                        mel[m * WHISPER_N_FRAMES + col] = lv;
                        if lv > max_log {
                            max_log = lv;
                        }
                    }
                }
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
