// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::f32::consts::TAU;

use crate::protocol::{BAND_COUNT, GripChannel};

pub(crate) const FREQUENCIES: [f32; BAND_COUNT] =
    [40.0, 100.0, 250.0, 630.0, 1600.0, 4000.0, 10_000.0];

// A silent packet and a paused endpoint must release the same way. Count
// consecutive samples per side so a zero crossing cannot cancel a hit.
pub(crate) const RELEASE_MS: u64 = 20;
pub(crate) struct SilenceGate {
    frames: [u32; 2],
    limit: u32,
}

impl SilenceGate {
    pub(crate) fn new(rate: u32) -> Self {
        Self {
            frames: [0; 2],
            limit: (u64::from(rate) * RELEASE_MS).div_ceil(1000).max(1) as u32,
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

pub struct GripDsp {
    bands: [[Band; BAND_COUNT]; 2],
    input_power: f32,
    attack: f32,
    release: f32,
}

impl GripDsp {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        Self {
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
        for (bands, sample) in self.bands.iter_mut().zip(samples) {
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
    fn playback_gain_scales_output_and_stays_bounded() {
        let mut quiet = GripDsp::new(48_000);
        let mut loud = GripDsp::new(48_000);
        let tuning = [GripChannel::default(); 2];
        for _ in 0..480 {
            quiet.push([0.2, 0.2], 0.5);
            loud.push([0.2, 0.2], 2.0);
        }
        assert!(loud.output(tuning)[0] > quiet.output(tuning)[0]);
        assert!(loud.output(tuning)[0] <= u16::MAX);
    }
}
