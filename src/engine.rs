//! Audio engine: the Android app's EqEngine (band layout and band gains, same formulas) plus a
//! processor doing what Android's DynamicsProcessing does with them: per-channel input gain,
//! an FFT-block EQ with one gain per band, a two-band compressor (MBC) and the limiter.

use crate::dsp::{Settings, F_MIN};
use std::f64::consts::PI;
use std::sync::Arc;

/// EQ band count of the original's default pipeline (EqEngine.BANDS_NORMAL).
pub const BANDS: usize = 300;
/// DynamicsProcessing block in samples, as the original (peq_blocksize = 4096).
pub const BLOCK: usize = 4096;
const GAIN_STEP_DB: f64 = 0.1;
const MIN_DB: f64 = -60.0;
const MAX_DB: f64 = 30.0;
const LIMITER_RATIO: f32 = 768.0;

/// FFT size for the block (EqEngine.fftSize): next power of two, 8..16384.
pub fn fft_size(samples: usize) -> usize { samples.max(8).next_power_of_two().min(16384) }

/// How many one-bin bands fit before switching to log spacing (EqEngine.linearBins).
fn linear_bins(n: usize, bin: f64, top: f64) -> usize {
    let mut k = 2;
    loop {
        let k1 = k + 1;
        let f = k1 as f64 * bin;
        if f >= top { return k; }
        if ((top / f).ln() / (1.0 / k1 as f64).ln_1p()).ceil() + (k + 3) as f64 > n as f64 { return k; }
        k = k1;
    }
}

/// Upper band edges on the FFT bins (EqEngine.cutoffs): one band per bin at the bottom, then log-spaced.
pub fn cutoffs(n: usize, rate: f64, fft: usize) -> Vec<f64> {
    let bin = rate / fft as f64;
    let mut top = rate / 2.0 - bin;
    let limit = 20000f64.min(top);
    let mut k = linear_bins(n, bin, limit);
    if ((k + 1) as f64) * bin < limit { top = limit } else { k = linear_bins(n, bin, top) }
    let m = n - k - 2;
    let mut out = vec![0.0; n];
    for (i, o) in out.iter_mut().enumerate().take(k + 1) { *o = ((i as f64 + 0.1) * bin) as f32 as f64; }
    let base = k as f64 * bin;
    for j in 1..=m { out[k + j] = (base * (top / base).powf(j as f64 / m as f64)) as f32 as f64; }
    out[n - 1] = rate / 2.0;
    out
}

/// Frequencies each band's gain is averaged over (EqEngine.bandFreqs).
fn band_freqs(cut: &[f64], rate: f64, fft: usize) -> Vec<Vec<f64>> {
    let bin = rate / fft as f64;
    cut.iter().enumerate().map(|(i, &hi)| {
        let lo = if i == 0 { 0.0 } else { cut[i - 1] };
        let (first, last) = ((lo / bin).floor() as i64 + 1, (hi / bin).floor() as i64);
        if last >= first { (first..=last).map(|k| (k as f64 * bin).max(F_MIN / 2.0)).collect() } else { vec![(lo.max(1.0) * hi).sqrt()] }
    }).collect()
}

/// Band gains rounded to 0.1 dB, 0 stays 0 (EqEngine.g).
fn g(v: f64) -> f64 { (v.clamp(MIN_DB, MAX_DB) / GAIN_STEP_DB).round() * GAIN_STEP_DB }

/// Balance attenuation of the opposite side (EqEngine.balanceDb).
fn balance_db(x: f32) -> f32 { if x >= 0.999 { -60.0 } else { (20.0 * (1.0 - x as f64).log10()) as f32 }.max(-60.0) }

/// Everything the processor needs, computed from the settings on the UI thread.
pub struct Params {
    pub rate: f64,
    pub fft: usize,
    pub enabled: bool,
    /// Per channel, per FFT bin (0..=fft/2): linear EQ gain.
    pub bin_gain: [Vec<f32>; 2],
    /// Per channel: linear input gain (preamp + balance).
    pub input: [f32; 2],
    pub compressor: bool,
    pub compr: crate::dsp::Compressor,
    pub limiter: bool,
    pub lim_threshold_db: f32,
    pub lim_release_ms: f32,
}

impl Params {
    pub fn new(s: &Settings, rate: f64) -> Params {
        let fft = fft_size(BLOCK);
        let cut = cutoffs(BANDS, rate, fft);
        let groups = band_freqs(&cut, rate, fft);
        let flat: Vec<f64> = groups.iter().flatten().copied().collect();
        let bin = rate / fft as f64;
        let bin_gain = [0, 1].map(|ch| {
            let v = s.curve_db(&flat, ch);
            let mut o = 0;
            let bands: Vec<f64> = groups.iter().map(|gr| { let m = v[o..o + gr.len()].iter().sum::<f64>() / gr.len() as f64; o += gr.len(); g(m) }).collect();
            // Bin k takes the gain of the first band whose upper edge is at or above it.
            let mut b = 0;
            (0..=fft / 2).map(|k| {
                while b + 1 < cut.len() && k as f64 * bin > cut[b] { b += 1; }
                10f64.powf(bands[b] / 20.0) as f32
            }).collect::<Vec<f32>>()
        });
        let bal = s.balance.clamp(-1.0, 1.0);
        let att = [if bal > 0.0 { balance_db(bal) } else { 0.0 }, if bal < 0.0 { balance_db(-bal) } else { 0.0 }];
        let input = att.map(|a| 10f32.powf(((s.current.preamp + a) * 100.0).round() / 100.0 / 20.0));
        Params {
            rate, fft, enabled: s.enabled, bin_gain, input,
            compressor: s.compressor, compr: s.compr.clone(),
            limiter: s.limiter, lim_threshold_db: s.limiter_threshold_db, lim_release_ms: s.limiter_release_ms,
        }
    }
}

/// Iterative radix-2 complex FFT.
struct Fft {
    n: usize,
    rev: Vec<usize>,
    tw: Vec<(f64, f64)>,
}

impl Fft {
    fn new(n: usize) -> Fft {
        let bits = n.trailing_zeros();
        let rev = (0..n).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect();
        let tw = (0..n / 2).map(|k| { let a = -2.0 * PI * k as f64 / n as f64; (a.cos(), a.sin()) }).collect();
        Fft { n, rev, tw }
    }

    /// In place; `inverse` conjugates the twiddles (no 1/n scaling).
    fn run(&self, re: &mut [f64], im: &mut [f64], inverse: bool) {
        for i in 0..self.n {
            let j = self.rev[i];
            if j > i { re.swap(i, j); im.swap(i, j); }
        }
        let mut len = 2;
        while len <= self.n {
            let step = self.n / len;
            for start in (0..self.n).step_by(len) {
                for k in 0..len / 2 {
                    let (c, s) = self.tw[k * step];
                    let s = if inverse { -s } else { s };
                    let (a, b) = (start + k, start + k + len / 2);
                    let (xr, xi) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                    re[b] = re[a] - xr; im[b] = im[a] - xi;
                    re[a] += xr; im[a] += xi;
                }
            }
            len <<= 1;
        }
    }
}

/// Streaming processor for interleaved stereo f32. Latency: fft - fft/2 samples.
pub struct Processor {
    p: Arc<Params>,
    fft: Fft,
    win: Vec<f64>,
    input: [Vec<f64>; 2],
    acc: [Vec<f64>; 2],
    out: [Vec<f64>; 2],
    pos: usize,
    re: Vec<f64>,
    im: Vec<f64>,
    /// Smoothed compressor gain per channel per band, dB.
    mbc_db: [[f64; 2]; 2],
    lim_db: f32,
}

impl Processor {
    pub fn new(p: Arc<Params>) -> Processor {
        let n = p.fft;
        // Square-root periodic Hann on analysis and synthesis: at 50% overlap the two sum to 1.
        let win = (0..n).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).sqrt()).collect();
        Processor {
            fft: Fft::new(n), win,
            input: [vec![0.0; n], vec![0.0; n]], acc: [vec![0.0; n], vec![0.0; n]], out: [vec![0.0; n / 2], vec![0.0; n / 2]],
            pos: n / 2, re: vec![0.0; n], im: vec![0.0; n], mbc_db: [[0.0; 2]; 2], lim_db: 0.0, p,
        }
    }

    pub fn params(&self) -> &Arc<Params> { &self.p }

    /// Swap in new settings; the stream keeps running (a new FFT size starts a fresh processor).
    pub fn set(&mut self, p: Arc<Params>) {
        if p.fft != self.p.fft { *self = Processor::new(p) } else { self.p = p }
    }

    pub fn process(&mut self, io: &mut [f32]) {
        let n = self.p.fft;
        let hop = n / 2;
        for fr in io.chunks_exact_mut(2) {
            for ch in 0..2 {
                self.input[ch][self.pos] = (fr[ch] * if self.p.enabled { self.p.input[ch] } else { 1.0 }) as f64;
                fr[ch] = self.out[ch][self.pos - hop] as f32;
            }
            self.pos += 1;
            if self.pos == n {
                self.pos = hop;
                for ch in 0..2 { self.block(ch); }
            }
            if self.p.enabled && self.p.limiter { self.limit(fr); }
        }
    }

    fn block(&mut self, ch: usize) {
        let n = self.p.fft;
        let hop = n / 2;
        for i in 0..n { self.re[i] = self.input[ch][i] * self.win[i]; self.im[i] = 0.0; }
        self.fft.run(&mut self.re, &mut self.im, false);
        if self.p.enabled {
            let gains = &self.p.bin_gain[ch];
            for k in 0..=n / 2 {
                let gk = gains[k] as f64;
                self.re[k] *= gk; self.im[k] *= gk;
                if k > 0 && k < n / 2 { self.re[n - k] *= gk; self.im[n - k] *= gk; }
            }
            if self.p.compressor { self.mbc(ch); }
        }
        self.fft.run(&mut self.re, &mut self.im, true);
        for i in 0..n { self.acc[ch][i] += self.re[i] / n as f64 * self.win[i]; }
        self.out[ch].copy_from_slice(&self.acc[ch][..hop]);
        self.acc[ch].copy_within(hop.., 0);
        self.acc[ch][hop..].fill(0.0);
        self.input[ch].copy_within(hop.., 0);
    }

    /// Two-band compressor on the spectrum (EqEngine.mbc: band 0 up to the compressor frequency,
    /// band 1 the rest, same parameters). Level is the band's power, 0 dB = a full-scale sine.
    fn mbc(&mut self, ch: usize) {
        let c = &self.p.compr;
        let n = self.p.fft;
        let bin = self.p.rate / n as f64;
        let split = ((c.freq as f64).clamp(20.0, 20000.0) / bin).floor() as usize + 1;
        let w2: f64 = self.win.iter().map(|w| w * w).sum();
        let hop_s = (n / 2) as f64 / self.p.rate;
        for (band, (lo, hi)) in [(0, split.min(n / 2 + 1)), (split.min(n / 2 + 1), n / 2 + 1)].into_iter().enumerate() {
            if lo >= hi { continue; }
            let e: f64 = (lo..hi).map(|k| self.re[k] * self.re[k] + self.im[k] * self.im[k]).sum::<f64>() * 2.0 / (n as f64 * w2);
            let x = 10.0 * e.max(1e-12).log10() + 3.0103 + c.pre_gain_db as f64;
            let (thr, knee, ratio) = (c.threshold_db as f64, c.knee_db as f64, (c.ratio as f64).max(1.0));
            let mut y = if 2.0 * (x - thr) < -knee { x }
                else if 2.0 * (x - thr).abs() <= knee { x + (1.0 / ratio - 1.0) * (x - thr + knee / 2.0).powi(2) / (2.0 * knee) }
                else { thr + (x - thr) / ratio };
            let gate = c.noise_gate_db as f64;
            if x < gate { y = gate + (x - gate) * c.expand_ratio as f64; }
            let target = y - x;
            let ms = if target < self.mbc_db[ch][band] { c.attack_ms } else { c.release_ms } as f64;
            let a = (-hop_s / (ms / 1000.0).max(1e-6)).exp();
            self.mbc_db[ch][band] = a * self.mbc_db[ch][band] + (1.0 - a) * target;
            let gl = 10f64.powf((self.mbc_db[ch][band] + c.pre_gain_db as f64 + c.makeup_db as f64) / 20.0);
            for k in lo..hi {
                self.re[k] *= gl; self.im[k] *= gl;
                if k > 0 && k < n / 2 { self.re[n - k] *= gl; self.im[n - k] *= gl; }
            }
        }
    }

    /// Peak limiter, channels linked, instant attack, ratio 768 (EqEngine.limiter).
    fn limit(&mut self, fr: &mut [f32]) {
        let peak = fr[0].abs().max(fr[1].abs()).max(1e-9);
        let x = 20.0 * peak.log10();
        let thr = self.p.lim_threshold_db;
        let target = if x > thr { (thr - x) * (1.0 - 1.0 / LIMITER_RATIO) } else { 0.0 };
        if target < self.lim_db { self.lim_db = target } else {
            let a = (-1.0 / (self.p.lim_release_ms.max(1.0) / 1000.0 * self.p.rate as f32)).exp();
            self.lim_db = a * self.lim_db + (1.0 - a) * target;
        }
        let gl = 10f32.powf(self.lim_db / 20.0);
        fr[0] *= gl; fr[1] *= gl;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::*;

    fn settings() -> Settings {
        let flat = crate::presets::all().into_iter().find(|p| p.name == "Flat").unwrap();
        Settings {
            enabled: true, eq: true, tone: true, limiter: false, compressor: false,
            band_count: 10, graphic_envelope: true, parametric_envelope: false,
            bass_freq: 90.0, bass_q: 0.8, treble_freq: 10000.0, treble_q: 0.6,
            current: flat, preset_index: 0, modified: false,
            balance: 0.0, limiter_threshold_db: 0.0, limiter_release_ms: 75.0, compr: Compressor::default(),
        }
    }

    /// RMS gain in dB of a sine through the processor, after the latency has passed.
    fn sine_gain(s: &Settings, f: f64, amp: f32) -> f64 {
        let mut p = Processor::new(Arc::new(Params::new(s, 48000.0)));
        let len = 48000;
        let mut buf: Vec<f32> = (0..len).flat_map(|i| { let v = amp * (2.0 * PI * f * i as f64 / 48000.0).sin() as f32; [v, v] }).collect();
        p.process(&mut buf);
        let tail = &buf[len..];
        let rms = (tail.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / tail.len() as f64).sqrt();
        20.0 * (rms / (amp as f64 / 2f64.sqrt())).log10()
    }

    #[test]
    fn cutoffs_rise_to_nyquist() {
        let c = cutoffs(BANDS, 48000.0, 4096);
        assert_eq!(c.len(), BANDS);
        assert!(c.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(c[BANDS - 1], 24000.0);
    }

    #[test]
    fn flat_passes_unchanged() {
        assert!(sine_gain(&settings(), 1000.0, 0.5).abs() < 0.05);
    }

    #[test]
    fn peaking_band_matches_curve() {
        let mut s = settings();
        s.current.parametric = true;
        s.current.bands = vec![Band::new(PEAKING, 1000.0, 1.0, 6.0)];
        let g = sine_gain(&s, 1000.0, 0.25);
        assert!((g - 6.0).abs() < 0.3, "{g}");
        s.current.bands = vec![Band::new(PEAKING, 125.0, 1.0, 6.0)];
        let g = sine_gain(&s, 125.0, 0.25);
        assert!((g - 6.0).abs() < 0.5, "{g}");
    }

    #[test]
    fn limiter_caps_peaks() {
        let mut s = settings();
        s.limiter = true;
        s.current.preamp = 12.0;
        let g = sine_gain(&s, 1000.0, 0.5);
        // 0.5 + 12 dB would be ~2.0 peak; the limiter holds the peak at 0 dBFS (~+6 dB from 0.5).
        assert!(g < 6.3, "{g}");
    }

    #[test]
    fn fft_round_trip() {
        let f = Fft::new(16);
        let mut re: Vec<f64> = (0..16).map(|i| i as f64).collect();
        let mut im = vec![0.0; 16];
        f.run(&mut re, &mut im, false);
        f.run(&mut re, &mut im, true);
        assert!(re.iter().enumerate().all(|(i, v)| (v / 16.0 - i as f64).abs() < 1e-9));
    }
}
