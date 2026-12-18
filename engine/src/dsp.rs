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
        let filtered = self.b0 * sample + self.delay[0];
        self.delay[0] = self.delay[1] - self.a1 * filtered;
        self.delay[1] = -self.b0 * sample - self.a2 * filtered;
        self.power += decay * (filtered * filtered - self.power);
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
