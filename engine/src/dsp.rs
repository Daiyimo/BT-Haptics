// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::f32::consts::TAU;

use crate::protocol::{BAND_COUNT, GripChannel};

pub(crate) const FREQUENCIES: [f32; BAND_COUNT] =
    [40.0, 100.0, 250.0, 630.0, 1600.0, 4000.0, 10_000.0];

// A silent packet and a paused endpoint must release the same way. Count
// consecutive samples per side so a zero crossing cannot cancel a hit.
pub(crate) const RELEASE_MS: u64 = 20;
pub(crate) const GRIP_RELEASE_MS: u64 = 120;
pub(crate) struct SilenceGate {
    frames: [u32; 2],
    limit: u32,
}

impl SilenceGate {
    pub(crate) fn new(rate: u32) -> Self {
        Self::with_limit(rate, RELEASE_MS)
    }

    fn with_limit(rate: u32, milliseconds: u64) -> Self {
        Self {
            frames: [0; 2],
            limit: (u64::from(rate) * milliseconds).div_ceil(1000).max(1) as u32,
        }
    }

    pub(crate) fn released(&mut self, side: usize, sample: f32) -> bool {
        if sample.abs() > 1e-6 {
            self.frames[side] = 0;
        } else if self.frames[side] < self.limit {
            self.frames[side] += 1;
            return self.frames[side] == self.limit;
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn both_silent(&self) -> bool {
        self.frames == [self.limit; 2]
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Band {
    b0: f32,
    a1: f32,
    a2: f32,
    delay: [f32; 2],
    pub(crate) power: f32,
}

impl Band {
    pub(crate) fn new(frequency: f32, sample_rate: f32) -> Self {
        if frequency >= sample_rate / 2.0 {
            return Self::default();
        }
        let omega = TAU * frequency / sample_rate;
        let alpha = omega.sin() / 1.6;
        Self {
            b0: alpha / (1.0 + alpha),
            a1: -2.0 * omega.cos() / (1.0 + alpha),
            a2: (1.0 - alpha) / (1.0 + alpha),
            ..Self::default()
        }
    }

    pub(crate) fn push(&mut self, sample: f32, decay: f32) {
        let filtered = self.filter(sample);
        self.power += decay * (filtered * filtered - self.power);
    }

    pub(crate) fn filter(&mut self, sample: f32) -> f32 {
        let filtered = self.b0 * sample + self.delay[0];
        self.delay[0] = self.delay[1] - self.a1 * filtered;
        self.delay[1] = -self.b0 * sample - self.a2 * filtered;
        filtered
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GripStyle {
    Clear,
    Rich,
}

pub(crate) fn soft_knee_level(value: u16, cap: u8) -> u8 {
    if cap == 0 {
        return 0;
    }
    const X: [u32; 8] = [
        0,
        16 * 257,
        32 * 257,
        64 * 257,
        96 * 257,
        128 * 257,
        192 * 257,
        255 * 257,
    ];
    const Y: [u32; 8] = [0, 16, 28, 44, 54, 59, 62, 64];
    let cap = u32::from(cap.min(64));
    let x = u32::from(value);
    if x >= X[7] {
        return cap as u8;
    }
    let mut i = 0;
    while i + 1 < X.len() && x > X[i + 1] {
        i += 1;
    }
    let dx = X[i + 1] - X[i];
    let dy = Y[i + 1] - Y[i];
    let numerator = (Y[i] * dx + dy * (x - X[i])) * cap;
    let denominator = dx * 64;
    ((numerator + denominator / 2) / denominator).min(cap) as u8
}

/// Flydigi direct-HID two-grip layering DSP. The seven biquad bands are the
/// same math as GripDsp; this path additionally keeps a per-side fast power
/// envelope (6ms/28ms), 5ms low/mid-high energy, and slow 350ms/650ms baseline.
/// It is deliberately only used by the Flydigi direct continuous route.
pub(crate) struct FlydigiLayers {
    rate: u32,
    bands: [[Band; BAND_COUNT]; 2],
    fast: [[f32; BAND_COUNT]; 2],
    baseline: [[f32; 3]; 2],
    e_low: [f32; 2],
    e_mid: [f32; 2],
    e_high: [f32; 2],
    duck: [f32; 2],
    previous: [[f32; BAND_COUNT]; 2],
    flux: [f32; 2],
    occupancy: [f32; 2],
    flatness: [f32; 2],
    narrow: [f32; 2],
    focus_effects: bool,
    muted: [bool; 2],
    release_bins: [u8; 2],
    env: [f32; 2],
    peaks: [[f32; 10]; 2],
    peak_slot: usize,
    input_power: f32,
    silence: [u32; 2],
    silence_limit: u32,
    bin_samples: u32,
    bin_count: u32,
    fast_attack: f32,
    fast_release: f32,
    slow_attack: f32,
    slow_release: f32,
}

impl FlydigiLayers {
    pub(crate) fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(1) as f32;
        let k = |ms: f32| 1.0 - (-1.0 / (ms * 0.001 * rate)).exp();
        Self {
            rate: sample_rate.max(1),
            bands: [FREQUENCIES.map(|f| Band::new(f, rate)); 2],
            fast: [[0.0; BAND_COUNT]; 2],
            baseline: [[0.0; 3]; 2],
            e_low: [0.0; 2],
            e_mid: [0.0; 2],
            e_high: [0.0; 2],
            duck: [1.0; 2],
            previous: [[0.0; BAND_COUNT]; 2],
            flux: [0.0; 2],
            occupancy: [0.0; 2],
            flatness: [0.0; 2],
            narrow: [0.0; 2],
            focus_effects: true,
            muted: [false; 2],
            release_bins: [0; 2],
            env: [0.0; 2],
            peaks: [[0.0; 10]; 2],
            peak_slot: 0,
            input_power: 0.0,
            silence: [0; 2],
            silence_limit: ((u64::from(sample_rate) * 50).div_ceil(1000)).max(1) as u32,
            bin_samples: ((u64::from(sample_rate) * 5).div_ceil(1000)).max(1) as u32,
            bin_count: 0,
            fast_attack: k(6.0),
            fast_release: k(28.0),
            // Baseline updates happen once per 5ms energy bin, not per sample.
            slow_attack: 1.0 - (-5.0f32 / 350.0).exp(),
            slow_release: 1.0 - (-5.0f32 / 650.0).exp(),
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new(self.rate);
    }

    fn clear_side(&mut self, side: usize) {
        for band in &mut self.bands[side] {
            band.delay = [0.0; 2];
            band.power = 0.0;
        }
        self.fast[side] = [0.0; BAND_COUNT];
        self.baseline[side] = [0.0; 3];
        self.e_low[side] = 0.0;
        self.e_mid[side] = 0.0;
        self.e_high[side] = 0.0;
        self.duck[side] = 1.0;
        self.previous[side] = [0.0; BAND_COUNT];
        self.flux[side] = 0.0;
        self.occupancy[side] = 0.0;
        self.flatness[side] = 0.0;
        self.narrow[side] = 0.0;
        self.env[side] = 0.0;
        self.peaks[side] = [0.0; 10];
    }

    pub(crate) fn set_focus_effects(&mut self, focus: bool) {
        self.focus_effects = focus;
    }

    #[cfg(test)]
    pub(crate) fn push(
        &mut self,
        raw: [f32; 2],
        processed: [f32; 2],
        input_gain: f32,
        tuning: [GripChannel; 2],
    ) {
        self.push_protected(raw, processed, input_gain, tuning, 0);
    }

    pub(crate) fn push_protected(
        &mut self,
        raw: [f32; 2],
        processed: [f32; 2],
        input_gain: f32,
        tuning: [GripChannel; 2],
        muted: u8,
    ) {
        let gain = if input_gain.is_finite() {
            input_gain.max(0.0)
        } else {
            0.0
        };
        let samples = processed.map(|v| {
            if v.is_finite() {
                (v * gain).clamp(-4.0, 4.0)
            } else {
                0.0
            }
        });
        let power = (samples[0] * samples[0] + samples[1] * samples[1]) / 2.0;
        self.input_power += self.fast_attack * (power - self.input_power);
        for side in 0..2 {
            let muted_now = muted & (1 << side) != 0;
            if muted_now || self.muted[side] != muted_now {
                self.peaks[side] = [0.0; 10];
                self.release_bins[side] = 6;
            }
            self.muted[side] = muted_now;
            let raw_sample = if raw[side].is_finite() {
                raw[side]
            } else {
                0.0
            };
            if gain == 0.0 || tuning[side].gain <= 0.0 {
                if self.silence[side] != self.silence_limit {
                    self.clear_side(side);
                }
                self.silence[side] = self.silence_limit;
                continue;
            }
            if raw_sample.abs() <= 1e-6 || muted_now && samples[side].abs() <= 1e-6 {
                if self.silence[side] < self.silence_limit {
                    self.silence[side] += 1;
                    if self.silence[side] == self.silence_limit {
                        self.clear_side(side);
                    }
                }
            } else {
                self.silence[side] = 0;
            }
            if self.silence[side] >= self.silence_limit {
                continue;
            }
            for i in 0..BAND_COUNT {
                let filtered = self.bands[side][i].filter(samples[side]);
                let power = filtered * filtered;
                let coeff = if power > self.fast[side][i] {
                    self.fast_attack
                } else {
                    self.fast_release
                };
                self.fast[side][i] += coeff * (power - self.fast[side][i]);
            }
        }
        if self.silence == [self.silence_limit; 2] {
            self.input_power = 0.0;
        }
        self.bin_count += 1;
        if self.bin_count >= self.bin_samples {
            self.bin_count = 0;
            self.compute_5ms(tuning);
        }
    }

    fn compute_5ms(&mut self, tuning: [GripChannel; 2]) {
        for side in 0..2 {
            let profile = tuning[side];
            let weights = profile.bands;
            let weighted = |range: std::ops::Range<usize>| -> f32 {
                range
                    .map(|i| self.fast[side][i] * weights[i] * weights[i])
                    .sum::<f32>()
                    .max(0.0)
                    .sqrt()
                    * profile.sensitivity
            };
            let e_low = weighted(0..2);
            let e_mid = weighted(2..4);
            let e_high = weighted(4..BAND_COUNT);
            let env = weighted(0..BAND_COUNT);
            self.e_low[side] = e_low;
            self.e_mid[side] = e_mid;
            self.e_high[side] = e_high;
            self.env[side] = env;
            // Spectral features honor exactly the user's enabled EQ bands;
            // disabled high frequency content cannot alter the low-band duck.
            let bins: [f32; BAND_COUNT] =
                std::array::from_fn(|i| (self.fast[side][i] * weights[i] * weights[i]).max(0.0));
            let sum_power = bins.iter().sum::<f32>();
            let sum_sqrt = bins.iter().map(|p| p.sqrt()).sum::<f32>();
            let max_power = bins.iter().copied().fold(0.0f32, f32::max);
            let enabled = weights.iter().filter(|w| **w > 0.0).count().max(1) as f32;
            if sum_power > 1e-12 {
                self.occupancy[side] = bins
                    .iter()
                    .filter(|p| **p > (0.08 * max_power).max(1e-10))
                    .count() as f32
                    / enabled;
                let geo = bins
                    .iter()
                    .zip(weights)
                    .filter(|(_, w)| *w > 0.0)
                    .map(|(p, _)| (*p + 1e-12).ln())
                    .sum::<f32>()
                    / enabled;
                self.flatness[side] = (geo.exp() / (sum_power / enabled + 1e-12)).clamp(0.0, 1.0);
                self.narrow[side] = (max_power / sum_power).clamp(0.0, 1.0);
            } else {
                self.occupancy[side] = 0.0;
                self.flatness[side] = 0.0;
                self.narrow[side] = 0.0;
            }
            let positive = bins
                .iter()
                .zip(self.previous[side])
                .map(|(p, prev)| (p.sqrt() - prev.max(0.0).sqrt()).max(0.0))
                .sum::<f32>();
            self.flux[side] = (positive / (sum_sqrt + 1e-6)).clamp(0.0, 1.0);
            self.previous[side] = bins;
            let tonal = (1.0 - self.flatness[side]) * (1.0 - self.occupancy[side]);
            self.duck[side] = if self.focus_effects {
                // Preserve low rolling/vehicle bed, attenuate sustained
                // narrow peaks, and allow broadband positive flux to win.
                1.0 - 0.27 * (1.0 - self.flux[side]) * self.narrow[side] * (0.55 + 0.45 * tonal)
            } else {
                1.0
            };
            let gate = profile.threshold * 0.30;
            let floor = (0.004f32).max(profile.threshold * 0.18);
            let mut a = [0.0f32; 3];
            for (group, energy) in [e_low, e_mid, e_high].into_iter().enumerate() {
                let baseline = self.baseline[side][group];
                let spectral_gate = if self.focus_effects {
                    // A narrow onset is valid, but sustained narrow power is
                    // not elevated into a second persistent transient layer.
                    0.79 + 0.21 * self.flux[side]
                } else {
                    1.0
                };
                let innovation = (energy - 1.10 * baseline - floor).max(0.0) * spectral_gate;
                let drive = (2.8 * innovation / (baseline + 0.08) + 0.8 * innovation).max(0.0);
                // The initial prototype hard-clipped every strong innovation
                // to the same event amplitude. An asymptotic knee preserves
                // distinctions while still giving short onsets room over bed.
                let attack = (drive / (0.65 + drive)).clamp(0.0, 1.0);
                a[group] = if env <= gate || self.muted[side] || self.release_bins[side] > 0 {
                    0.0
                } else {
                    attack
                };
                let coeff = if energy > baseline {
                    self.slow_attack
                } else {
                    self.slow_release
                };
                if !self.muted[side] && self.release_bins[side] > 0 {
                    // A classifier release is not a new impact: prime all
                    // domains from the newly audible bed for one short hold.
                    self.baseline[side][group] = energy;
                } else {
                    self.baseline[side][group] += coeff * (energy - baseline);
                }
            }
            if !self.muted[side] {
                self.release_bins[side] = self.release_bins[side].saturating_sub(1);
            }
            self.peaks[side][self.peak_slot] = a[0].max(a[1]).max(a[2]);
        }
        self.peak_slot = (self.peak_slot + 1) % self.peaks[0].len();
    }

    // Consume the pending accent once after a genuine write or a same-value
    // confirmed output opportunity. The ongoing bed remains current.
    pub(crate) fn consume_peaks(&mut self) {
        self.peaks = [[0.0; 10]; 2];
    }

    pub(crate) fn level(&self) -> u8 {
        percent(self.input_power.max(0.0).sqrt())
    }

    #[cfg(test)]
    pub(crate) fn output(&self, tuning: [GripChannel; 2], cap: u8, style: GripStyle) -> [u8; 2] {
        self.output_with_age(tuning, cap, style, std::time::Duration::ZERO)
    }

    pub(crate) fn output_with_age(
        &self,
        tuning: [GripChannel; 2],
        cap: u8,
        style: GripStyle,
        since_capture: std::time::Duration,
    ) -> [u8; 2] {
        let cap = cap.min(64);
        if since_capture >= std::time::Duration::from_millis(50) {
            return [0; 2];
        }
        std::array::from_fn(|side| {
            let profile = tuning[side];
            let weights = profile.bands;
            let all_zero = weights.iter().all(|w| *w <= 0.0);
            if profile.gain <= 0.0 || all_zero || self.silence[side] >= self.silence_limit {
                return 0;
            }
            let gcap = f32::from(soft_knee_level(
                (profile.gain * f32::from(u16::MAX))
                    .round()
                    .clamp(0.0, 65535.0) as u16,
                cap,
            ));
            let peak = (0..self.peaks[side].len())
                .filter(|age| {
                    let samples =
                        *age as u64 * u64::from(self.bin_samples) + u64::from(self.bin_count);
                    since_capture.as_secs_f64() + samples as f64 / f64::from(self.rate) < 0.05
                })
                .map(|age| self.peaks[side][(self.peak_slot + 9 - age) % 10])
                .fold(0.0f32, f32::max)
                .clamp(0.0, 1.0);
            let (bed_limit, bed_weight) = match style {
                // Original model calibration: preserve the event envelope and input dB; reduce sustained bed only.
                GripStyle::Clear => (0.14, 0.20),
                GripStyle::Rich => (0.30, 0.40),
            };
            let low = (self.e_low[side] - profile.threshold * 0.30).max(0.0);
            let bed = if self.env[side] <= profile.threshold * 0.30 {
                0.0
            } else {
                (bed_weight * gcap * low / (low + 0.12)).min(bed_limit * gcap)
            } * self.duck[side];
            let level = (gcap * peak + bed * (1.0 - 0.6 * peak))
                .round()
                .clamp(0.0, gcap)
                .clamp(0.0, f32::from(cap));
            level as u8
        })
    }
}

// Attenuate sustained energy and center-panned speech-band content in the
// haptic signal only. The original playback stream is never modified.
pub(crate) struct Suppression {
    low: [f32; 2],
    high: [f32; 2],
    coherence: [f32; 2],
    slow: f32,
    fast: f32,
    coeff: [f32; 4],
}

impl Suppression {
    pub fn new(rate: u32) -> Self {
        let k = |hz: f32| 1.0 - (-TAU * hz / rate.max(1) as f32).exp();
        Self {
            low: [0.; 2],
            high: [0.; 2],
            coherence: [0.; 2],
            slow: 0.,
            fast: 0.,
            coeff: [k(180.), k(3600.), k(0.6), k(32.)],
        }
    }

    pub fn apply(&mut self, frame: [f32; 2], settings: &crate::protocol::Settings) -> [f32; 2] {
        let samples = frame.map(|v| if v.is_finite() { v.clamp(-4., 4.) } else { 0. });
        let [bass, treble, slow, fast] = self.coeff;
        // Only the confidence is shared. Never subtract a left waveform from the right.
        let [l, r] = samples;
        self.coherence[0] += fast * (2. * l * r - self.coherence[0]);
        self.coherence[1] += fast * (l * l + r * r - self.coherence[1]);
        let center = (self.coherence[0] / self.coherence[1].max(1e-10)).clamp(0., 1.);
        let level = samples[0].abs().max(samples[1].abs());
        self.slow += slow * (level - self.slow);
        self.fast += fast * (level - self.fast);
        let attack = ((self.fast - self.slow) / (self.fast + 1e-6)).clamp(0., 1.);
        let bed = if settings.suppress_bgm {
            0.2 + 0.8 * attack
        } else {
            1.
        };
        let strength = settings.dialogue
            * if settings.low_latency {
                1.
            } else {
                1. - 0.65 * attack
            };
        std::array::from_fn(|i| {
            let x = samples[i];
            self.low[i] += bass * (x - self.low[i]);
            self.high[i] += treble * (x - self.high[i]);
            (x - center * strength * (self.high[i] - self.low[i])) * bed
        })
    }
}

pub struct GripDsp {
    silence: SilenceGate,
    bands: [[Band; BAND_COUNT]; 2],
    input_power: f32,
    attack: f32,
    release: f32,
}

impl GripDsp {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        Self {
            silence: SilenceGate::with_limit(sample_rate, GRIP_RELEASE_MS),
            bands: [FREQUENCIES.map(|frequency| Band::new(frequency, rate)); 2],
            input_power: 0.0,
            attack: 1.0 - (-1.0 / (0.014 * rate)).exp(),
            release: 1.0 - (-1.0 / (0.078 * rate)).exp(),
        }
    }

    pub fn push(&mut self, samples: [f32; 2], input_gain: f32) {
        let samples = samples.map(|sample| {
            if sample.is_finite() {
                (sample * input_gain).clamp(-4.0, 4.0)
            } else {
                0.0
            }
        });
        let power = (samples[0].powi(2) + samples[1].powi(2)) / 2.0;
        self.input_power += self.attack * (power - self.input_power);
        for (side, (bands, sample)) in self.bands.iter_mut().zip(samples).enumerate() {
            // Silent WASAPI packets count as received, so the worker's missing
            // packet timeout alone cannot bound the tail of a muted channel.
            if self.silence.released(side, sample) {
                for band in bands.iter_mut() {
                    band.delay = [0.; 2];
                    band.power = 0.;
                }
            }
            if self.silence.frames[side] == self.silence.limit {
                continue;
            }
            for band in bands {
                let decay = if sample.abs() > band.power.sqrt() {
                    self.attack
                } else {
                    self.release
                };
                band.push(sample, decay);
            }
        }
    }

    pub fn level(&self) -> u8 {
        percent(self.input_power.max(0.0).sqrt())
    }

    pub fn output(&self, tuning: [GripChannel; 2]) -> [u16; 2] {
        std::array::from_fn(|side| {
            let profile = tuning[side];
            let power: f32 = self.bands[side]
                .iter()
                .zip(profile.bands)
                .map(|(band, weight)| band.power * weight * weight)
                .sum();
            let envelope = power.max(0.0).sqrt() * profile.sensitivity;
            let gate = profile.threshold * 0.30;
            let signal = (envelope - gate).max(0.0) * 4.0;
            let limited = signal / (1.0 + signal);
            (limited * profile.gain * u16::MAX as f32).round() as u16
        })
    }
}

pub fn percent(level: f32) -> u8 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialogue_does_not_create_energy_in_a_silent_channel() {
        for rate in [44100, 48000, 96000] {
            for pan in [[0., 1.], [1., 0.], [1., -1.]] {
                let mut filter = Suppression::new(rate);
                let settings = crate::protocol::Settings {
                    dialogue: 1.,
                    low_latency: true,
                    ..Default::default()
                };
                for n in 0..rate / 4 {
                    let x = pan.map(|v| v * (TAU * 370. * n as f32 / rate as f32).sin());
                    assert_eq!(filter.apply(x, &settings), x);
                }
            }
        }
    }

    #[test]
    fn continuous_filters_preserve_stereo_and_reduce_sustained_center() {
        let mut s = crate::protocol::Settings::default();
        let mut filter = Suppression::new(48_000);
        assert_eq!(filter.apply([0.6, 0.2], &s), [0.6, 0.2]);
        s.dialogue = 1.;
        let mut baseline = 0.;
        let mut filtered = 0.;
        for n in 0..48_000 {
            let x = (TAU * 800. * n as f32 / 48_000.).sin();
            let y = filter.apply([x, x], &s);
            baseline += x * x;
            filtered += y[0] * y[0];
        }
        assert!(filtered < baseline * 0.2);
        let mut clean = Suppression::new(48_000);
        assert_eq!(clean.apply([0.8, -0.8], &s), [0.8, -0.8]);
        s.suppress_bgm = true;
        s.dialogue = 0.;
        for _ in 0..48_000 {
            clean.apply([0.1, 0.1], &s);
        }
        assert!(clean.apply([0.1, 0.1], &s)[0] < 0.03);
        for _ in 0..480 {
            clean.apply([1., 1.], &s);
        }
        assert!(clean.apply([1., 1.], &s)[0] > 0.7);
        assert_eq!(clean.apply([f32::NAN, f32::INFINITY], &s), [0., 0.]);
    }

    #[test]
    fn flydigi_layers_quantized_dynamic_comparison_and_zero_paths() {
        let tuning = [GripChannel {
            gain: 0.5,
            sensitivity: 1.0,
            threshold: 0.05,
            bands: [0.65, 0.90, 0.55, 0.10, 0.0, 0.0, 0.0],
        }; 2];
        for rate in [44_100u32, 48_000, 96_000] {
            let mut old = GripDsp::new(rate);
            let mut new = FlydigiLayers::new(rate);
            let mut old_levels = Vec::new();
            let mut new_levels = Vec::new();
            let mut phase = 0u32;
            let window = rate / 20;
            for n in 0..rate * 2 {
                let t = n as f32 / rate as f32;
                phase = phase.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = ((phase >> 8) as f32 / 16_777_216.0 - 0.5) * 0.04;
                let mut l = 0.10 * (TAU * 40.0 * t).sin()
                    + 0.10 * (TAU * 100.0 * t).sin()
                    + 0.06 * (TAU * 250.0 * t).sin()
                    + 0.03 * (TAU * 1600.0 * t).sin()
                    + noise;
                let mut r = 0.08 * (TAU * 40.0 * t).sin()
                    + 0.08 * (TAU * 250.0 * t).sin()
                    + 0.04 * (TAU * 630.0 * t).sin()
                    - noise;
                for (start, amp) in [(0.60f32, 0.35f32), (1.15, 0.28), (1.60, 0.22)] {
                    if t >= start && t < start + 0.06 {
                        l += amp * (TAU * 40.0 * t).sin();
                        r += amp * 0.8 * (TAU * 250.0 * t).sin();
                    }
                }
                let frame = [l, r];
                old.push(frame, 1.0);
                new.push(frame, frame, 1.0, tuning);
                if (n + 1) % window == 0 {
                    let old_out = old.output(tuning);
                    old_levels.push((
                        soft_knee_level(old_out[0], 64),
                        soft_knee_level(old_out[1], 64),
                    ));
                    let new_out = new.output(tuning, 64, GripStyle::Clear);
                    new.consume_peaks();
                    assert!(new_out[0] <= 64 && new_out[1] <= 64);
                    new_levels.push((new_out[0], new_out[1]));
                }
            }
            let bg = |levels: &[(u8, u8)]| {
                let mut values: Vec<u8> = levels
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !matches!(*i, 12..=14 | 23..=25 | 32..=34))
                    .map(|(_, (l, r))| (*l).max(*r))
                    .collect();
                values.sort_unstable();
                values[values.len() / 2]
            };
            let peak =
                |levels: &[(u8, u8)]| levels.iter().map(|(l, r)| (*l).max(*r)).max().unwrap_or(0);
            let old_bg = bg(&old_levels);
            let new_bg = bg(&new_levels);
            let old_peak = peak(&old_levels);
            let new_peak = peak(&new_levels);
            eprintln!(
                "layers rate={rate} old_bg={old_bg} old_peak={old_peak} new_bg={new_bg} new_peak={new_peak}"
            );
            assert!(new_bg < old_bg, "new background should be lower");
            assert!(new_peak >= 30, "event should remain distinct");
            assert!(new_peak <= 64);
            assert!(new_bg == 0 || new_peak >= new_bg.saturating_mul(2));
        }
        let mut layers = FlydigiLayers::new(48_000);
        let zero_tuning = [GripChannel {
            gain: 0.0,
            sensitivity: 1.0,
            threshold: 0.05,
            bands: [0.65, 0.9, 0.55, 0.1, 0.0, 0.0, 0.0],
        }; 2];
        for n in 0..48_000 {
            let x = (TAU * 100.0 * n as f32 / 48_000.0).sin() * 0.5;
            layers.push([x, 0.0], [x, 0.0], 1.0, zero_tuning);
        }
        assert_eq!(layers.output(zero_tuning, 64, GripStyle::Clear), [0, 0]);
        let eq_zero = [GripChannel {
            gain: 0.5,
            sensitivity: 1.0,
            threshold: 0.05,
            bands: [0.0; 7],
        }; 2];
        for n in 0..48_000 {
            let x = (TAU * 100.0 * n as f32 / 48_000.0).sin() * 0.5;
            layers.push([x, 0.0], [x, 0.0], 1.0, eq_zero);
        }
        assert_eq!(layers.output(eq_zero, 64, GripStyle::Clear), [0, 0]);
        assert_eq!(layers.output(tuning, 0, GripStyle::Clear), [0, 0]);
    }

    #[test]
    fn layered_mixed_background_transients_stereo_and_gain_matrix() {
        // Arbitrary synthetic non-linguistic bands, modulated background
        // and short pulses. Not an existing song, recording, or melody.
        for rate in [44_100u32, 48_000, 96_000] {
            for scene in 0..2 {
                for db in [0.0f32, -7.0] {
                    let gain = 10.0f32.powf(db / 20.0);
                    let profile = [GripChannel::default(); 2];
                    let mut old = GripDsp::new(rate);
                    let mut clear = FlydigiLayers::new(rate);
                    let mut rich = FlydigiLayers::new(rate);
                    let hits = [[1.35f32, 2.15, 3.05], [1.7f32, 2.6, 3.45]];
                    let mut old_bg = [Vec::new(), Vec::new()];
                    let mut new_bg = [Vec::new(), Vec::new()];
                    let mut rich_bg = [Vec::new(), Vec::new()];
                    let mut old_events = [[0u8; 3]; 2];
                    let mut new_events = [[0u8; 3]; 2];
                    let mut above40 = [0u32; 2];
                    let mut cap_hits = [0u32; 2];
                    let mut n_samples = 0u32;
                    let mut rng = 9182u32;
                    let window = rate / 20;
                    for n in 0..rate * 4 {
                        let t = n as f32 / rate as f32;
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        let noise = ((rng >> 8) as f32 / 16_777_216.0 - 0.5) * 0.055;
                        let frame = std::array::from_fn(|side| {
                            let phase = side as f32 * 0.77;
                            let tone = |f: f32, a: f32| a * (TAU * f * t + phase).sin();
                            let base = if scene == 0 {
                                tone(44.0, 0.18)
                                    + tone(103.0, 0.15)
                                    + tone(267.0, 0.09)
                                    + (0.55 + 0.45 * (TAU * 3.1 * t).sin())
                                        * (tone(630.0, 0.10) + tone(1550.0, 0.07))
                            } else {
                                tone(67.0, 0.24)
                                    + tone(116.0, 0.12)
                                    + tone(265.0, 0.14)
                                    + (0.70 + 0.30 * (TAU * 5.4 * t).sin())
                                        * (tone(510.0, 0.13) + tone(1380.0, 0.10))
                            };
                            let pulse = hits[side]
                                .into_iter()
                                .find_map(|start| {
                                    let dt = t - start;
                                    (0.0..0.075).contains(&dt).then(|| {
                                        let env = (1.0 - dt / 0.075).max(0.0);
                                        env * (0.52
                                            * (TAU * (47.0 + 30.0 * side as f32) * dt).sin()
                                            + 0.30 * (TAU * 281.0 * dt).sin())
                                    })
                                })
                                .unwrap_or(0.0);
                            (base + pulse + noise * (if side == 0 { 1.0 } else { -1.0 }))
                                .clamp(-1.0, 1.0)
                        });
                        old.push(frame, gain);
                        clear.push(frame, frame, gain, profile);
                        rich.push(frame, frame, gain, profile);
                        if (n + 1) % window != 0 {
                            continue;
                        }
                        let end = (n + 1) as f32 / rate as f32;
                        let o = old.output(profile).map(|v| soft_knee_level(v, 64));
                        let c = clear.output(profile, 64, GripStyle::Clear);
                        let r = rich.output(profile, 64, GripStyle::Rich);
                        clear.consume_peaks();
                        rich.consume_peaks();
                        assert!(c.into_iter().chain(r).all(|v| v <= 64));
                        if end < 1.05 {
                            continue;
                        }
                        n_samples += 1;
                        for side in 0..2 {
                            above40[side] += u32::from(c[side] >= 40);
                            cap_hits[side] += u32::from(c[side] == 64);
                            if let Some(hit) = hits[side]
                                .iter()
                                .position(|start| end >= *start && end <= *start + 0.16)
                            {
                                old_events[side][hit] = old_events[side][hit].max(o[side]);
                                new_events[side][hit] = new_events[side][hit].max(c[side]);
                            } else if !hits[side]
                                .iter()
                                .any(|start| end >= *start - 0.05 && end <= *start + 0.25)
                            {
                                old_bg[side].push(o[side]);
                                new_bg[side].push(c[side]);
                                rich_bg[side].push(r[side]);
                            }
                        }
                    }
                    for side in 0..2 {
                        let median = |v: &mut Vec<u8>| {
                            v.sort_unstable();
                            v[v.len() / 2]
                        };
                        let old_background = median(&mut old_bg[side]);
                        let background = median(&mut new_bg[side]);
                        let rich_background = median(&mut rich_bg[side]);
                        old_events[side].sort_unstable();
                        new_events[side].sort_unstable();
                        let op = old_events[side][1];
                        let np = new_events[side][1];
                        eprintln!(
                            "MIX scene={scene} rate={rate} dB={db} side={side} old={old_background}/{op} clear={background}/{np} rich_bed={rich_background} above40={}/{} cap={}",
                            above40[side], n_samples, cap_hits[side]
                        );
                        assert!(background < old_background && rich_background >= background);
                        assert!(
                            np >= if db == 0.0 { 26 } else { 16 },
                            "majority of fixed short events should survive"
                        );
                        assert!(f32::from(np) >= 2.2 * f32::from(background.max(1)));
                        assert_eq!(cap_hits[side], 0);
                        assert!(
                            above40[side] * 2 < n_samples,
                            "sustained high amplitude must not dominate"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn spectral_focus_reduces_stationary_bed_but_keeps_low_band_control_and_cancellation_honest() {
        let profile = [GripChannel::default(); 2];
        let mut focused = FlydigiLayers::new(48_000);
        let mut relaxed = FlydigiLayers::new(48_000);
        relaxed.set_focus_effects(false);
        for i in 0..96_000 {
            let x = 0.5 * (TAU * 44.0 * i as f32 / 48_000.0).sin();
            for dsp in [&mut focused, &mut relaxed] {
                dsp.push([x, 0.0], [x, 0.0], 1.0, profile);
            }
            if (i + 1) % 2400 == 0 {
                focused.consume_peaks();
                relaxed.consume_peaks();
            }
        }
        let a = focused.output(profile, 64, GripStyle::Clear);
        let b = relaxed.output(profile, 64, GripStyle::Clear);
        assert!(a[0] > 0 && a[0] < b[0], "stationary bed focus {a:?}/{b:?}");
        assert_eq!([a[1], b[1]], [0, 0]);
        assert!(focused.flatness[0] < 1.0 && focused.narrow[0] > 0.0 && focused.occupancy[0] > 0.0);
        // A source-side exact cancellation is genuinely silence; no DSP
        // can reconstruct a missing impact from zero-valued mixed samples.
        focused.reset();
        for i in 0..2400 {
            let x = 0.5 * (TAU * 44.0 * i as f32 / 48_000.0).sin();
            let opposing = -x;
            let canceled = [x + opposing, 0.0];
            focused.push(canceled, canceled, 1.0, profile);
        }
        assert_eq!(focused.output(profile, 64, GripStyle::Clear), [0, 0]);
    }

    #[test]
    fn muted_side_preserves_only_measured_bed_and_never_recreates_a_peak_on_release() {
        let mut dsp = FlydigiLayers::new(48_000);
        let profile = [GripChannel::default(); 2];
        for i in 0..2400 {
            let x = 0.65 * (TAU * 80.0 * i as f32 / 48_000.0).sin();
            dsp.push([x, 0.0], [x, 0.0], 1.0, profile);
        }
        assert!(dsp.output(profile, 64, GripStyle::Clear)[0] > 30);
        for i in 0..7200 {
            let x = 0.5 * (TAU * 80.0 * i as f32 / 48_000.0).sin();
            dsp.push_protected([x, 0.0], [x, 0.0], 1.0, profile, 1);
            let output = dsp.output(profile, 64, GripStyle::Clear);
            assert!(
                output[0] <= 12 && output[1] == 0,
                "muted side can only carry actual bounded bed: {output:?}"
            );
        }
        for i in 0..6 * 240 {
            let x = 0.85 * (TAU * 99.0 * i as f32 / 48_000.0).sin();
            dsp.push_protected([x, 0.0], [x, 0.0], 1.0, profile, 0);
            assert!(
                dsp.output(profile, 64, GripStyle::Clear)[0] <= 12,
                "classifier release is not an onset"
            );
        }
        // Fully suppressed raw activity must not keep a filter tail alive.
        for _ in 0..2400 {
            dsp.push_protected([0.4, 0.0], [0.0, 0.0], 1.0, profile, 1);
        }
        assert_eq!(dsp.output(profile, 64, GripStyle::Clear), [0, 0]);
    }

    #[test]
    fn layered_peak_consumption_age_silence_and_exact_reset_do_not_cross_sides() {
        let rate = 44_100u32;
        let profile = [GripChannel::default(); 2];
        let mut dsp = FlydigiLayers::new(rate);
        for n in 0..rate / 20 {
            let left = 0.65 * (TAU * 78.0 * n as f32 / rate as f32).sin();
            dsp.push([left, 0.0], [left, 0.0], 1.0, profile);
        }
        let first = dsp.output(profile, 64, GripStyle::Clear);
        assert!(first[0] > 30);
        assert_eq!(first[1], 0);
        assert_eq!(
            dsp.output_with_age(
                profile,
                64,
                GripStyle::Clear,
                std::time::Duration::from_millis(50)
            ),
            [0, 0]
        );
        dsp.consume_peaks();
        let bed = dsp.output(profile, 64, GripStyle::Clear);
        assert!(bed[0] < first[0]);
        assert_eq!(bed[1], 0);
        for _ in 0..rate.div_ceil(20) {
            // A suppression-filter tail cannot make the raw silent side active.
            dsp.push([0.0, 0.0], [0.4, 0.0], 1.0, profile);
        }
        assert_eq!(dsp.output(profile, 64, GripStyle::Clear), [0, 0]);
        assert_eq!(dsp.level(), 0);
        dsp.reset();
        assert_eq!(dsp.rate, rate);
        assert_eq!(dsp.output(profile, 64, GripStyle::Clear), [0, 0]);
    }

    #[test]
    fn percent_clamps_and_rounds() {
        assert_eq!(percent(-1.0), 0);
        assert_eq!(percent(0.255), 26);
        assert_eq!(percent(2.0), 100);
    }

    #[test]
    fn silence_gate_survives_zero_crossings_until_consecutive_silence() {
        let mut gate = SilenceGate::new(48_000);
        for frame in 1..=960 {
            assert_eq!(gate.released(0, 0.0), frame == 960, "frame {frame}");
        }
        assert_eq!(gate.frames[0], 960);
        assert!(!gate.released(0, 0.0));
        assert!(!gate.both_silent());
    }

    #[test]
    fn grip_dsp_releases_after_silence_and_ignores_non_finite_input() {
        let mut dsp = GripDsp::new(48_000);
        let tuning = [GripChannel::default(); 2];
        for _ in 0..480 {
            dsp.push([0.5, -0.5], 1.0);
        }
        assert!(dsp.output(tuning)[0] > 0);
        for _ in 0..48_000 {
            dsp.push([0.0; 2], 1.0);
        }
        assert_eq!(dsp.output(tuning), [0, 0]);

        dsp.push([f32::NAN, f32::INFINITY], 1.0);
        assert_eq!(dsp.level(), 0);
    }

    #[test]
    fn continuous_silent_packets_release_each_grip_even_with_zero_threshold() {
        let mut dsp = GripDsp::new(48_000);
        let tuning = [GripChannel {
            threshold: 0.0,
            ..Default::default()
        }; 2];
        for n in 0..9_600 {
            let x = (TAU * 100. * n as f32 / 48_000.).sin();
            dsp.push([if n < 3_840 { x } else { 0. }, x], 1.);
        }
        let [left, right] = dsp.output(tuning);
        assert_eq!(left, 0);
        assert!(right > 0);
        for _ in 0..5_760 {
            dsp.push([0.; 2], 1.);
        }
        assert_eq!(dsp.output(tuning), [0, 0]);
    }

    #[test]
    fn playback_gain_scales_output_and_stays_bounded() {
        let mut quiet = GripDsp::new(48_000);
        let mut loud = GripDsp::new(48_000);
        let tuning = [GripChannel::default(); 2];
        for _ in 0..480 {
            quiet.push([0.2, 0.2], 0.5);
            loud.push([0.2, 0.2], 2.0);
        }
        assert!(loud.output(tuning)[0] > quiet.output(tuning)[0]);
        assert!(loud.output(tuning)[0] <= (tuning[0].gain * f32::from(u16::MAX)).round() as u16);
    }
}
