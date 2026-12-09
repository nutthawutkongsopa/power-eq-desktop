//! Filter math and curve building — the same rules as the Android app (see MECHANICS.md in power-eq-android).

use std::f64::consts::PI;

pub const RATE: f64 = 48000.0;
pub const F_MIN: f64 = 20.0;
pub const F_MAX: f64 = 24000.0;
pub const GAIN_DB: f32 = 15.0;
pub const BASS_MAX_DB: f32 = 22.5;
pub const TREBLE_MAX_DB: f32 = 15.0;

pub const LOW_PASS: usize = 0;
pub const HIGH_PASS: usize = 1;
pub const BAND_PASS: usize = 2;
pub const PEAKING: usize = 3;
pub const LOW_SHELF: usize = 4;
pub const HIGH_SHELF: usize = 5;
pub const BAND_PASS_APO: usize = 6;
pub const FILTER_NAMES: [&str; 7] = ["Low Pass", "High Pass", "Band Pass", "Peaking Band", "Low Shelf", "High Shelf", "Band Pass (APO)"];

#[derive(Clone, Copy, Debug)]
pub struct Coefs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    gain_included: bool,
}

/// Cookbook biquads; A = 10^(gain/40); APO band pass scaled by 10^(gain/20); LP/HP/BP carry no gain.
pub fn coefs(kind: usize, freq: f64, q: f64, gain_db: f64) -> Coefs {
    let f = freq.min(RATE / 2.0 - 1.0).max(1.0);
    let w0 = 2.0 * PI * f / RATE;
    let (cs, sn) = (w0.cos(), w0.sin());
    let alpha = sn / (2.0 * q.max(0.01));
    let (mut b0, b1, mut b2, a0, a1, a2, mut inc);
    inc = true;
    match kind {
        LOW_PASS => {
            b1 = 1.0 - cs; b0 = b1 / 2.0; b2 = b0;
            a0 = 1.0 + alpha; a1 = -2.0 * cs; a2 = 1.0 - alpha; inc = false;
        }
        HIGH_PASS => {
            b0 = (1.0 + cs) / 2.0; b1 = -(1.0 + cs); b2 = b0;
            a0 = 1.0 + alpha; a1 = -2.0 * cs; a2 = 1.0 - alpha; inc = false;
        }
        BAND_PASS | BAND_PASS_APO => {
            b0 = alpha; b1 = 0.0; b2 = -alpha;
            a0 = 1.0 + alpha; a1 = -2.0 * cs; a2 = 1.0 - alpha;
            if kind == BAND_PASS_APO {
                let g = 10f64.powf(gain_db / 20.0);
                b0 *= g; b2 *= g;
            } else {
                inc = false;
            }
        }
        PEAKING => {
            let a = 10f64.powf(gain_db / 40.0);
            b0 = 1.0 + alpha * a; b1 = -2.0 * cs; b2 = 1.0 - alpha * a;
            a0 = 1.0 + alpha / a; a1 = -2.0 * cs; a2 = 1.0 - alpha / a;
        }
        LOW_SHELF => {
            let a = 10f64.powf(gain_db / 40.0);
            let sq = 2.0 * a.sqrt() * alpha;
            b0 = a * ((a + 1.0) - (a - 1.0) * cs + sq);
            b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cs);
            b2 = a * ((a + 1.0) - (a - 1.0) * cs - sq);
            a0 = (a + 1.0) + (a - 1.0) * cs + sq;
            a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cs);
            a2 = (a + 1.0) + (a - 1.0) * cs - sq;
        }
        _ => {
            let a = 10f64.powf(gain_db / 40.0);
            let sq = 2.0 * a.sqrt() * alpha;
            b0 = a * ((a + 1.0) + (a - 1.0) * cs + sq);
            b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cs);
            b2 = a * ((a + 1.0) + (a - 1.0) * cs - sq);
            a0 = (a + 1.0) - (a - 1.0) * cs + sq;
            a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cs);
            a2 = (a + 1.0) - (a - 1.0) * cs - sq;
        }
    }
    Coefs { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, gain_included: inc }
}

pub fn magnitude(c: &Coefs, f: f64) -> f64 {
    let w = 2.0 * PI * f / RATE;
    let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
    let nr = c.b0 + c.b1 * c1 + c.b2 * c2;
    let ni = -(c.b1 * s1 + c.b2 * s2);
    let dr = 1.0 + c.a1 * c1 + c.a2 * c2;
    let di = -(c.a1 * s1 + c.a2 * s2);
    let den = dr * dr + di * di;
    if den <= 0.0 { return 0.0; }
    ((nr * nr + ni * ni) / den).max(0.0).sqrt()
}

/// 20*log10(|H|) (floor 1e-6) when the gain is in the coefficients, otherwise gain * |H|.
pub fn response_db(c: &Coefs, gain_db: f64, f: f64) -> f64 {
    let m = magnitude(c, f);
    if c.gain_included { 20.0 * m.max(1e-6).log10() } else { m * gain_db }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Band {
    pub kind: usize,
    pub freq: f32,
    pub q: f32,
    pub gain: f32,
    pub channels: usize,
}

impl Band {
    pub fn new(kind: usize, freq: f32, q: f32, gain: f32) -> Self { Band { kind, freq, q, gain, channels: 0 } }
}

pub struct Eval {
    c: Coefs,
    gain: f64,
    kind: usize,
    silent: bool,
}

impl Eval {
    pub fn of(b: &Band) -> Eval {
        Eval { c: coefs(b.kind, b.freq as f64, b.q as f64, b.gain as f64), gain: b.gain as f64, kind: b.kind, silent: false }
    }
    fn raw(&self, f: f64) -> f64 { response_db(&self.c, self.gain, f) }
    pub fn db(&self, f: f64) -> f64 { if self.silent { 0.0 } else { self.raw(f) } }
    /// A band at 0 dB has no shape, so flat neighbours don't dilute a raised band (Curve.kt EvalBand.shape).
    fn shape(&self, f: f64) -> f64 {
        if self.gain.abs() <= 1e-9 { 0.0 }
        else if !self.c.gain_included { magnitude(&self.c, f) }
        else if self.kind == BAND_PASS_APO { 0.0 }
        else if self.gain.abs() > 1e-9 { (self.raw(f) / self.gain).clamp(0.0, 1.0) }
        else { 0.0 }
    }
}

/// Cascade sums dB; Envelope divides by the summed overlap of the band shapes (no spikes).
fn combine(bands: &[Eval], f: f64, envelope: bool) -> f64 {
    if !envelope { return bands.iter().map(|b| b.db(f)).sum(); }
    let (mut sum, mut shapes, mut free) = (0.0, 0.0, 0.0);
    for b in bands {
        let d = b.db(f);
        if b.kind == BAND_PASS_APO { free += d; continue; }
        sum += d;
        shapes += b.shape(f);
    }
    sum / shapes.max(1.0) + free
}

// ---------- graphic layout ----------
pub const TEN: [f32; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
#[allow(dead_code)]
const ISO15: [f32; 15] = [25.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0, 630.0, 1000.0, 1600.0, 2500.0, 4000.0, 6300.0, 10000.0, 16000.0];
#[allow(dead_code)]
const ISO31: [f32; 31] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0,
    800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0, 16000.0, 20000.0,
];

#[allow(dead_code)]
pub fn log_spaced(n: usize, first: f32, last: f32) -> Vec<f32> {
    let (a, b) = ((first as f64).ln(), (last as f64).ln());
    (0..n).map(|i| (a + (b - a) * i as f64 / (n.max(2) - 1) as f64).exp() as f32).collect()
}

/// Graphic layout as the original computes it: first/last frequency per band count,
/// log-spaced centres rounded to whole Hz.
pub fn graphic_freqs(count: usize) -> Vec<f32> {
    let n = count.clamp(5, 32);
    let (first, last) = match n {
        0..=9 => (60.0f64, 14000.0f64),
        10..=11 => (31.0, 16000.0),
        12..=14 => (29.5, 16000.0),
        15..=23 => (25.0, 16000.0),
        24..=30 => (25.0, 20000.0),
        _ => (15.874, 20000.0),
    };
    let (lf, ll) = (first.log10(), last.log10());
    (0..n).map(|i| 10f64.powf(lf + (ll - lf) * i as f64 / (n - 1) as f64).round() as f32).collect()
}

/// Graphic band Q: 1.0841 at 5 bands .. 3.33 at 32 bands.
pub fn q_for(freqs: &[f32]) -> f32 {
    let n = freqs.len().clamp(5, 32) as f32;
    1.0841 + (3.33 - 1.0841) * (n - 5.0) / 27.0
}

pub fn interp(fs: &[f32], gs: &[f32], f: f32) -> f32 {
    let n = fs.len().min(gs.len());
    if n == 0 { return 0.0; }
    if f <= fs[0] { return gs[0]; }
    if f >= fs[n - 1] { return gs[n - 1]; }
    for i in 1..n {
        if f <= fs[i] {
            let t = (f / fs[i - 1]).ln() / (fs[i] / fs[i - 1]).ln();
            return gs[i - 1] + (gs[i] - gs[i - 1]) * t;
        }
    }
    gs[n - 1]
}

// ---------- preset + settings ----------
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[allow(dead_code)]
pub struct Preset {
    pub name: String,
    pub built_in: bool,
    pub parametric: bool,
    pub ff: Vec<f32>,
    pub gg: Vec<f32>,
    pub bands: Vec<Band>,
    pub bass: f32,
    pub treble: f32,
    pub preamp: f32,
}

impl Preset {
    pub fn gains_on(&self, layout: &[f32]) -> Vec<f32> {
        if self.ff.is_empty() { return vec![0.0; layout.len()]; }
        layout.iter().map(|&f| interp(&self.ff, &self.gg, f)).collect()
    }
}

/// Compressor parameters (Android EqSettings defaults).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Compressor {
    pub freq: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub ratio: f32,
    pub threshold_db: f32,
    pub knee_db: f32,
    pub noise_gate_db: f32,
    pub expand_ratio: f32,
    pub pre_gain_db: f32,
    pub makeup_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Compressor { freq: 20000.0, attack_ms: 2.5, release_ms: 17.0, ratio: 8.7, threshold_db: -50.0, knee_db: 4.0, noise_gate_db: -90.0, expand_ratio: 1.0, pre_gain_db: 0.0, makeup_db: 35.0 }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub enabled: bool,
    pub eq: bool,
    pub tone: bool,
    pub limiter: bool,
    pub compressor: bool,
    pub band_count: usize,
    pub graphic_envelope: bool,
    pub parametric_envelope: bool,
    pub bass_freq: f32,
    pub bass_q: f32,
    pub treble_freq: f32,
    pub treble_q: f32,
    pub current: Preset,
    pub preset_index: usize,
    pub modified: bool,
    /// -1 (left only) .. 1 (right only).
    pub balance: f32,
    pub limiter_threshold_db: f32,
    pub limiter_release_ms: f32,
    pub compr: Compressor,
}

impl Settings {
    pub fn layout(&self) -> Vec<f32> { graphic_freqs(self.band_count) }

    fn tone_bands(&self) -> Vec<Eval> {
        let mut v = Vec::new();
        if !self.tone { return v; }
        if self.current.bass > 0.01 {
            v.push(Eval { c: coefs(LOW_PASS, self.bass_freq as f64, self.bass_q as f64, 0.0), gain: self.current.bass as f64, kind: LOW_PASS, silent: false });
        }
        if self.current.treble > 0.01 {
            v.push(Eval { c: coefs(HIGH_PASS, self.treble_freq as f64, self.treble_q as f64, 0.0), gain: self.current.treble as f64, kind: HIGH_PASS, silent: false });
        }
        v
    }

    fn graphic_bands(&self) -> Vec<Eval> {
        let fs = self.layout();
        let gains = self.current.gains_on(&fs);
        let q = q_for(&fs) as f64;
        // Graphic bands are Band Pass filters: dB = gain x |H|.
        fs.iter().zip(gains).map(|(&f, g)| Eval { c: coefs(BAND_PASS, f as f64, q, 0.0), gain: g as f64, kind: BAND_PASS, silent: false }).collect()
    }

    /// EQ + tone curve in dB for a channel (0 = left, 1 = right), without preamp (Curve.kt curveDb).
    pub fn curve_db(&self, freqs: &[f64], channel: usize) -> Vec<f64> {
        let tone = self.tone_bands();
        let (eq, env): (Vec<Eval>, bool) = if !self.eq {
            (Vec::new(), false)
        } else if self.current.parametric {
            let on_ch = |b: &&Band| b.channels == 0 || b.channels == channel + 1;
            (self.current.bands.iter().filter(on_ch).map(Eval::of).collect(), self.parametric_envelope)
        } else {
            (self.graphic_bands(), self.graphic_envelope)
        };
        freqs.iter().map(|&f| combine(&eq, f, env) + tone.iter().map(|t| t.db(f)).sum::<f64>()).collect()
    }

    /// Displayed curve: both channels averaged, plus preamp.
    pub fn display_db(&self, freqs: &[f64]) -> Vec<f64> {
        let (l, r) = (self.curve_db(freqs, 0), self.curve_db(freqs, 1));
        l.iter().zip(&r).map(|(a, b)| (a + b) / 2.0 + self.current.preamp as f64).collect()
    }
}

pub fn log_freqs(n: usize) -> Vec<f64> {
    let (a, b) = (F_MIN.ln(), F_MAX.ln());
    (0..n).map(|i| (a + (b - a) * i as f64 / (n - 1) as f64).exp()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peaking_hits_gain() {
        let c = coefs(PEAKING, 1000.0, 1.0, 6.0);
        assert!((response_db(&c, 6.0, 1000.0) - 6.0).abs() < 0.01);
    }
    #[test]
    fn zero_bands_do_not_dilute() {
        // One +6 dB graphic band among flat ones keeps its full height in Envelope mode.
        let e: Vec<Eval> = graphic_freqs(10).iter().enumerate()
            .map(|(i, &f)| Eval::of(&Band::new(BAND_PASS, f, q_for(&graphic_freqs(10)), if i == 5 { 6.0 } else { 0.0 }))).collect();
        assert!((combine(&e, graphic_freqs(10)[5] as f64, true) - 6.0).abs() < 0.01);
    }
    #[test]
    fn low_pass_tone_scales() {
        let c = coefs(LOW_PASS, 90.0, 0.8, 0.0);
        assert!((response_db(&c, 12.0, 20.0) - 12.0).abs() < 0.3);
    }
}
