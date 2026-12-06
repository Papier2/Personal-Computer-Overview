//! GUI-free audio analysis: FFT spectrum, CAVA-style smoothing and gravity,
//! automatic sensitivity, loudness, bass pulse and a trigger-stabilised
//! waveform. Everything here is plain data so it can be unit-tested without a
//! sound server or a window.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

/// Dynamic range shown by the bars, in dB. A bin this far below the
/// (auto-)gain reference draws as zero height.
const RANGE_DB: f32 = 60.0;
/// Spectral tilt in dB per octave around 1 kHz. Music falls off towards the
/// treble, so without this the right half of the display would sit idle.
const TILT_DB_PER_OCT: f32 = 2.5;
/// Raw RMS below this (≈ -80 dBFS) counts as silence.
const SILENCE_RMS: f32 = 1e-4;
/// Bars below this count as "at rest" once their fall-off finishes.
const REST: f32 = 0.002;
/// Upper edge of the "bass" band used for the pulse.
const BASS_HZ: f32 = 160.0;
/// Gravity acceleration in bar-heights / s² at `gravity = 1.0`: a full-height
/// bar falls to zero in ~0.5 s.
const GRAVITY: f32 = 8.0;

/// Analysis parameters. Mirrors the user-facing [`crate::settings::AudioSettings`].
#[derive(Debug, Clone, PartialEq)]
pub struct DspConfig {
    /// Number of spectrum bars.
    pub bars: usize,
    pub low_hz: f32,
    pub high_hz: f32,
    /// Manual gain multiplier (1.0 = neutral). Applied on top of auto gain.
    pub sensitivity: f32,
    /// Track the loudness so peaks land near full height (like CAVA's autosens).
    pub auto_sensitivity: bool,
    /// 0.0 = instant rise, 0.95 = very soft rise.
    pub smoothing: f32,
    /// Fall-off speed multiplier; 0 disables gravity (bars follow the signal).
    pub gravity: f32,
    /// CAVA "monstercat" neighbour smoothing strength, 0 = off.
    pub monstercat: f32,
    /// Points in the published waveform.
    pub waveform_points: usize,
    /// Analysis (and so repaint) rate while audio plays, 10..=60 Hz. Motion
    /// is time-based, so this changes smoothness, not speed.
    pub fps: u32,
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            bars: 48,
            low_hz: 30.0,
            high_hz: 16_000.0,
            sensitivity: 1.0,
            auto_sensitivity: true,
            smoothing: 0.45,
            gravity: 1.0,
            monstercat: 0.0,
            waveform_points: 256,
            fps: 30,
        }
    }
}

impl DspConfig {
    /// Clamps every field into a range the analyser can work with.
    pub fn sanitized(mut self) -> Self {
        self.bars = self.bars.clamp(4, 256);
        self.low_hz = self.low_hz.clamp(10.0, 2_000.0);
        self.high_hz = self.high_hz.clamp(self.low_hz * 2.0, 24_000.0);
        self.sensitivity =
            if self.sensitivity.is_finite() { self.sensitivity.clamp(0.05, 20.0) } else { 1.0 };
        self.smoothing = self.smoothing.clamp(0.0, 0.95);
        self.gravity = self.gravity.clamp(0.0, 10.0);
        self.monstercat = self.monstercat.clamp(0.0, 10.0);
        self.waveform_points = self.waveform_points.clamp(16, 2048);
        self.fps = self.fps.clamp(10, 60);
        self
    }

    /// Time between analysis frames.
    pub fn frame_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(1.0 / f64::from(self.fps.clamp(10, 60)))
    }
}

/// One analysed frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// 0..=1 per bar, low → high frequency.
    pub bars: Vec<f32>,
    /// -1..=1, auto-scaled.
    pub waveform: Vec<f32>,
    /// Smoothed loudness 0..=1.
    pub level: f32,
    /// Smoothed bass energy 0..=1.
    pub bass: f32,
    /// Beat-ish envelope 0..=1 (fast attack, slow release) for accents.
    pub pulse: f32,
    /// False once the input is silent and every bar has come to rest.
    pub active: bool,
}

/// Frequency band of one bar, in fractional FFT bins.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    lo: f32,
    hi: f32,
    center_hz: f32,
    /// Tilt compensation in dB.
    eq_db: f32,
}

pub struct Analyzer {
    cfg: DspConfig,
    rate: u32,
    fft_size: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    mags: Vec<f32>,
    bands: Vec<Band>,
    bars: Vec<f32>,
    fall: Vec<f32>,
    auto_gain_db: f32,
    level: f32,
    bass: f32,
    pulse: f32,
    wave_gain: f32,
}

/// FFT length for a sample rate: ~85 ms, enough to separate bass notes.
pub fn fft_size_for(rate: u32) -> usize {
    if rate >= 32_000 { 4096 } else { 2048 }
}

impl Analyzer {
    pub fn new(cfg: DspConfig, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let fft_size = fft_size_for(rate);
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(fft_size);
        let spectrum = fft.make_output_vec();
        let scratch = fft.make_scratch_vec();
        // Hann window.
        let window = (0..fft_size)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / fft_size as f32).cos())
            .collect();
        let mut a = Self {
            cfg: DspConfig::default(),
            rate,
            fft_size,
            fft,
            window,
            input: vec![0.0; fft_size],
            mags: vec![0.0; spectrum.len()],
            spectrum,
            scratch,
            bands: Vec::new(),
            bars: Vec::new(),
            fall: Vec::new(),
            auto_gain_db: 0.0,
            level: 0.0,
            bass: 0.0,
            pulse: 0.0,
            wave_gain: 1.0,
        };
        a.set_config(cfg);
        a
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// How many recent samples [`Analyzer::process`] wants.
    pub fn window_len(&self) -> usize {
        self.fft_size
    }

    pub fn config(&self) -> &DspConfig {
        &self.cfg
    }

    pub fn set_config(&mut self, cfg: DspConfig) {
        let cfg = cfg.sanitized();
        let nyquist = self.rate as f32 / 2.0;
        let high = cfg.high_hz.min(nyquist * 0.98);
        let low = cfg.low_hz.min(high / 2.0);
        self.bands = make_bands(cfg.bars, low, high, self.rate, self.fft_size);
        if self.bars.len() != cfg.bars {
            self.bars = vec![0.0; cfg.bars];
            self.fall = vec![0.0; cfg.bars];
        }
        self.cfg = cfg;
    }

    /// Analyses the most recent samples (mono, -1..=1, oldest first).
    /// `samples` should hold at least [`Analyzer::window_len`] values; shorter
    /// input is zero-padded at the front. `dt` is the time since the last call.
    pub fn process(&mut self, samples: &[f32], dt: f32) -> Frame {
        let dt = dt.clamp(1.0 / 500.0, 0.25);
        let n = self.fft_size;
        let take = samples.len().min(n);
        let pad = n - take;
        let recent = &samples[samples.len() - take..];
        for (i, slot) in self.input.iter_mut().enumerate() {
            let s = if i < pad { 0.0 } else { recent[i - pad] };
            *slot = if s.is_finite() { s } else { 0.0 } * self.window[i];
        }

        // Loudness of the newest ~1/30 s (what the listener hears "now").
        let hop = ((self.rate / 30) as usize).min(recent.len());
        let rms = if hop == 0 {
            0.0
        } else {
            (recent[recent.len() - hop..].iter().map(|s| s * s).sum::<f32>() / hop as f32).sqrt()
        };
        // NaN-safe: anything not clearly above the threshold is silence.
        let silent = rms.partial_cmp(&SILENCE_RMS) != Some(std::cmp::Ordering::Greater);

        let raw = if silent {
            vec![f32::NEG_INFINITY; self.bands.len()]
        } else {
            self.fft.process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch).ok();
            // Hann-windowed full-scale sine → |X| ≈ N/4.
            let norm = 4.0 / n as f32;
            for (m, c) in self.mags.iter_mut().zip(&self.spectrum) {
                *m = c.norm() * norm;
            }
            self.raw_bars()
        };

        self.update_auto_gain(&raw, silent, dt);
        let gain_db = self.auto_gain_db + 20.0 * self.cfg.sensitivity.log10();
        let mut target: Vec<f32> =
            raw.iter()
                .map(|db| {
                    if db.is_finite() { ((db + gain_db + RANGE_DB) / RANGE_DB).clamp(0.0, 1.0) } else { 0.0 }
                })
                .collect();
        if self.cfg.monstercat > 0.0 {
            monstercat(&mut target, self.cfg.monstercat);
        }
        self.apply_motion(&target, dt);

        // Loudness, bass and pulse envelopes.
        let level_db = 20.0 * rms.max(1e-9).log10();
        let level_now = ((level_db + gain_db.min(20.0) + 50.0) / 50.0).clamp(0.0, 1.0);
        self.level = approach(self.level, level_now, 0.35, 0.08, dt);
        let bass_bars: Vec<f32> = self
            .bands
            .iter()
            .zip(&self.bars)
            .filter(|(b, _)| b.center_hz <= BASS_HZ)
            .map(|(_, v)| *v)
            .collect();
        // Half peak, half mean: a kick lights a few bars hard, a bass line many softly.
        let bass_now = if bass_bars.is_empty() {
            self.bars.first().copied().unwrap_or(0.0)
        } else {
            let max = bass_bars.iter().copied().fold(0.0, f32::max);
            0.5 * max + 0.5 * bass_bars.iter().sum::<f32>() / bass_bars.len() as f32
        };
        self.bass = approach(self.bass, bass_now, 0.6, 0.15, dt);
        // Pulse: snap up on hits, release over ~0.4 s.
        self.pulse = if bass_now > self.pulse { bass_now } else { (self.pulse - dt * 2.5).max(bass_now) };

        let waveform = self.waveform(recent, silent, dt);
        let active = !silent || self.bars.iter().any(|v| *v > REST) || self.pulse > REST;
        Frame {
            bars: self.bars.clone(),
            waveform,
            level: self.level,
            bass: self.bass,
            pulse: self.pulse,
            active,
        }
    }

    /// Per-bar level in dB (tilt-compensated), before gain.
    fn raw_bars(&self) -> Vec<f32> {
        let last = (self.mags.len() - 1) as f32;
        self.bands
            .iter()
            .map(|b| {
                let mag = if b.hi - b.lo < 1.0 {
                    // Narrower than one bin (low bars): interpolate at the centre.
                    interp(&self.mags, ((b.lo + b.hi) / 2.0).min(last))
                } else {
                    let lo = b.lo.round() as usize;
                    let hi = (b.hi.round() as usize).max(lo + 1).min(self.mags.len());
                    self.mags[lo..hi].iter().copied().fold(0.0, f32::max)
                };
                20.0 * mag.max(1e-9).log10() + b.eq_db
            })
            .collect()
    }

    fn update_auto_gain(&mut self, raw: &[f32], silent: bool, dt: f32) {
        if !self.cfg.auto_sensitivity {
            self.auto_gain_db = 0.0;
            return;
        }
        if silent {
            return; // Hold the gain through pauses so the next song doesn't blow up.
        }
        let peak = raw.iter().copied().filter(|v| v.is_finite()).fold(f32::NEG_INFINITY, f32::max);
        if !peak.is_finite() {
            return;
        }
        // Where the loudest bar would land (0..=1 scale) with the current gain.
        let top = (peak + self.auto_gain_db + RANGE_DB) / RANGE_DB;
        if top > 1.0 {
            self.auto_gain_db -= (top - 1.0) * RANGE_DB * (dt * 12.0).min(1.0); // fast down
        } else if top < 0.85 {
            self.auto_gain_db += 4.0 * dt; // slow up, ~4 dB/s
        }
        self.auto_gain_db = self.auto_gain_db.clamp(-40.0, 40.0);
    }

    fn apply_motion(&mut self, target: &[f32], dt: f32) {
        let frames = dt * 60.0;
        let attack = 1.0 - self.cfg.smoothing.powf(frames);
        for ((bar, fall), &t) in self.bars.iter_mut().zip(self.fall.iter_mut()).zip(target) {
            if t >= *bar || self.cfg.gravity == 0.0 {
                *bar += (t - *bar) * attack;
                *fall = 0.0;
            } else {
                *fall += GRAVITY * self.cfg.gravity * dt;
                *bar = (*bar - *fall * dt).max(t);
            }
            if *bar < REST * 0.5 {
                *bar = 0.0;
            }
        }
    }

    /// The newest ~two cycles of a 40 Hz tone, starting at a rising zero
    /// crossing so the trace holds still, decimated and auto-scaled.
    fn waveform(&mut self, recent: &[f32], silent: bool, dt: f32) -> Vec<f32> {
        let points = self.cfg.waveform_points;
        let span = (self.rate as usize / 25).max(points);
        if recent.len() < span * 2 || silent {
            self.wave_gain = approach(self.wave_gain, 1.0, 0.1, 0.1, dt);
            // Decay the trace towards a flat line rather than freezing it.
            return vec![0.0; points];
        }
        let search = &recent[recent.len() - span * 2..recent.len() - span];
        let start = search
            .windows(2)
            .rposition(|w| w[0] <= 0.0 && w[1] > 0.0)
            .map(|i| recent.len() - span * 2 + i + 1)
            .unwrap_or(recent.len() - span);
        let slice = &recent[start..start + span];
        let peak = slice.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-6);
        let want = (0.85 / peak).clamp(1.0, 30.0);
        self.wave_gain =
            if want < self.wave_gain { want } else { approach(self.wave_gain, want, 0.05, 0.05, dt) };
        (0..points)
            .map(|i| {
                let a = i * span / points;
                let b = ((i + 1) * span / points).max(a + 1);
                let avg = slice[a..b].iter().sum::<f32>() / (b - a) as f32;
                (avg * self.wave_gain).clamp(-1.0, 1.0)
            })
            .collect()
    }
}

/// Log-spaced bands between `low` and `high` Hz.
fn make_bands(count: usize, low: f32, high: f32, rate: u32, fft_size: usize) -> Vec<Band> {
    let bin_hz = rate as f32 / fft_size as f32;
    let ratio = high / low;
    let edge = |i: usize| low * ratio.powf(i as f32 / count as f32);
    (0..count)
        .map(|i| {
            let (f0, f1) = (edge(i), edge(i + 1));
            let center_hz = (f0 * f1).sqrt();
            Band {
                lo: (f0 / bin_hz).max(1.0),
                hi: (f1 / bin_hz).max(1.0),
                center_hz,
                eq_db: TILT_DB_PER_OCT * (center_hz / 1000.0).log2(),
            }
        })
        .collect()
}

/// Centre frequency of each bar, for axis labels and hover.
pub fn bar_frequencies(cfg: &DspConfig, rate: u32) -> Vec<f32> {
    let cfg = cfg.clone().sanitized();
    let high = cfg.high_hz.min(rate as f32 / 2.0 * 0.98);
    make_bands(cfg.bars, cfg.low_hz.min(high / 2.0), high, rate, fft_size_for(rate))
        .into_iter()
        .map(|b| b.center_hz)
        .collect()
}

fn interp(v: &[f32], x: f32) -> f32 {
    let i = x.floor() as usize;
    let f = x - i as f32;
    match (v.get(i), v.get(i + 1)) {
        (Some(a), Some(b)) => a + (b - a) * f,
        (Some(a), None) => *a,
        _ => 0.0,
    }
}

/// CAVA's "monstercat" filter: each bar props up its neighbours with a
/// geometric fall-off, giving smooth hills instead of spiky bars.
pub fn monstercat(bars: &mut [f32], strength: f32) {
    let k = 1.0 + 1.5 / strength.max(0.1);
    let src = bars.to_vec();
    for (i, &v) in src.iter().enumerate() {
        for (j, b) in bars.iter_mut().enumerate() {
            let d = i.abs_diff(j);
            if d > 0 {
                *b = b.max(v / k.powi(d as i32));
            }
        }
    }
}

/// Exponential approach with separate rise/fall rates (per 1/60 s frame).
fn approach(current: f32, target: f32, rise: f32, fall: f32, dt: f32) -> f32 {
    let r = if target > current { rise } else { fall };
    let k = 1.0 - (1.0 - r).powf(dt * 60.0);
    current + (target - current) * k
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const DT: f32 = 1.0 / 60.0;

    fn sine(freq: f32, amp: f32, len: usize) -> Vec<f32> {
        (0..len).map(|i| amp * (std::f32::consts::TAU * freq * i as f32 / RATE as f32).sin()).collect()
    }

    fn run(a: &mut Analyzer, samples: &[f32], frames: usize) -> Frame {
        let mut f = Frame::default();
        for _ in 0..frames {
            f = a.process(samples, DT);
        }
        f
    }

    fn argmax(v: &[f32]) -> usize {
        v.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap()
    }

    #[test]
    fn sine_peaks_in_the_right_bar() {
        let cfg = DspConfig::default();
        let freqs = bar_frequencies(&cfg, RATE);
        for hz in [60.0, 440.0, 1_000.0, 5_000.0] {
            let mut a = Analyzer::new(cfg.clone(), RATE);
            let f = run(&mut a, &sine(hz, 0.5, 8192), 90);
            let peak = argmax(&f.bars);
            let expected = freqs
                .iter()
                .enumerate()
                .min_by(|a, b| (a.1 - hz).abs().total_cmp(&(b.1 - hz).abs()))
                .unwrap()
                .0;
            assert!(peak.abs_diff(expected) <= 1, "{hz} Hz peaked at bar {peak}, expected ~{expected}");
            assert!(
                f.bars[peak] > 0.8,
                "auto-gain should lift the peak near full height, got {}",
                f.bars[peak]
            );
            assert!(f.active);
        }
    }

    #[test]
    fn silence_is_flat_and_goes_inactive() {
        let mut a = Analyzer::new(DspConfig::default(), RATE);
        run(&mut a, &sine(200.0, 0.5, 8192), 30);
        let f = run(&mut a, &vec![0.0; 8192], 120);
        assert!(f.bars.iter().all(|v| *v == 0.0), "{:?}", f.bars);
        assert!(!f.active);
        assert!(f.waveform.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn gravity_falls_gradually() {
        let mut a = Analyzer::new(DspConfig::default(), RATE);
        let f0 = run(&mut a, &sine(440.0, 0.5, 8192), 60);
        let p = argmax(&f0.bars);
        let f1 = a.process(&vec![0.0; 8192], DT);
        assert!(f1.bars[p] > 0.5 && f1.bars[p] < f0.bars[p], "{} -> {}", f0.bars[p], f1.bars[p]);
        let f2 = run(&mut a, &vec![0.0; 8192], 60);
        assert_eq!(f2.bars[p], 0.0);
    }

    #[test]
    fn manual_sensitivity_scales_without_autogain() {
        let quiet = DspConfig { auto_sensitivity: false, ..Default::default() };
        let loud = DspConfig { sensitivity: 4.0, ..quiet.clone() };
        let s = sine(1_000.0, 0.05, 8192);
        let fq = run(&mut Analyzer::new(quiet, RATE), &s, 30);
        let fl = run(&mut Analyzer::new(loud, RATE), &s, 30);
        let p = argmax(&fq.bars);
        assert!(fl.bars[p] > fq.bars[p] + 0.1, "{} vs {}", fl.bars[p], fq.bars[p]);
    }

    #[test]
    fn bands_are_monotonic_and_in_range() {
        let cfg = DspConfig { bars: 64, low_hz: 20.0, high_hz: 30_000.0, ..Default::default() };
        let f = bar_frequencies(&cfg, 44_100);
        assert_eq!(f.len(), 64);
        assert!(f.windows(2).all(|w| w[1] > w[0]));
        assert!(*f.last().unwrap() < 22_050.0);
        assert!(f[0] >= 20.0);
    }

    #[test]
    fn waveform_is_stable_and_scaled() {
        let mut a = Analyzer::new(DspConfig::default(), RATE);
        let s = sine(100.0, 0.1, 8192);
        let f = run(&mut a, &s, 120);
        assert_eq!(f.waveform.len(), 256);
        let peak = f.waveform.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.6 && peak <= 1.0, "peak {peak}");
        // Starts at a rising zero crossing.
        assert!(f.waveform[0].abs() < 0.15 && f.waveform[3] > f.waveform[0], "{:?}", &f.waveform[..4]);
    }

    #[test]
    fn bass_and_pulse_follow_low_end() {
        let mut a = Analyzer::new(DspConfig::default(), RATE);
        let f = run(&mut a, &sine(60.0, 0.5, 8192), 60);
        assert!(f.bass > 0.4 && f.pulse > 0.4, "bass {} pulse {}", f.bass, f.pulse);
        let mut b = Analyzer::new(DspConfig::default(), RATE);
        let g = run(&mut b, &sine(6_000.0, 0.5, 8192), 60);
        assert!(g.bass < 0.2, "treble shouldn't register as bass: {}", g.bass);
    }

    #[test]
    fn monstercat_props_up_neighbours() {
        let mut v = vec![0.0, 0.0, 1.0, 0.0, 0.0];
        monstercat(&mut v, 1.0);
        assert_eq!(v[2], 1.0);
        assert!(v[1] > 0.0 && v[1] < 1.0 && v[0] < v[1]);
        assert_eq!(v[1], v[3]);
    }

    #[test]
    fn short_and_garbage_input_is_safe() {
        let mut a = Analyzer::new(DspConfig::default(), RATE);
        let f = a.process(&[f32::NAN, 1.0, -1.0], DT);
        assert_eq!(f.bars.len(), 48);
        assert!(f.bars.iter().all(|v| v.is_finite()));
        let f = a.process(&[], DT);
        assert!(f.bars.iter().all(|v| v.is_finite()));
    }
}
