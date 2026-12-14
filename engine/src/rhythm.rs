// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use crate::{dsp::Band, protocol::GripChannel};

// Fast envelope minus a slow local baseline detects new energy, rather than
// making a steady note produce a steady motor command. All timing is sample based.
pub struct RhythmDsp {
    silence: crate::dsp::SilenceGate,
    bands: [[Band; 7]; 2],
    fast: [f32; 6],
    baseline: [f32; 6],
    pulse: [f32; 6],
    fast_decay: f32,
    slow_decay: f32,
    pulse_decay: f32,
    cooldown: [u32; 6],
    rate: u32,
    pub tuning: [GripChannel; 6],
    pub enabled: [bool; 6],
    input: f32,
}
impl RhythmDsp {
    pub fn new(rate: u32) -> Self {
        Self {
            silence: crate::dsp::SilenceGate::new(rate),
            bands: [crate::dsp::FREQUENCIES.map(|hz| Band::new(hz, rate as f32)); 2],
            fast: [0.; 6],
            baseline: [0.; 6],
            pulse: [0.; 6],
            cooldown: [0; 6],
            rate,
            fast_decay: 1. - (-1. / (0.004 * rate as f32)).exp(),
            slow_decay: 1. - (-1. / (0.180 * rate as f32)).exp(),
            pulse_decay: (-1. / (0.024 * rate as f32)).exp(),
            tuning: [GripChannel::default(); 6],
            enabled: [false; 6],
            input: 0.,
        }
    }
    pub fn push(&mut self, samples: [f32; 2], gain: f32) {
        let samples = samples.map(|x| {
            if x.is_finite() {
                (x * gain).clamp(-4., 4.)
            } else {
                0.
            }
        });
        self.input += self.fast_decay
            * ((samples[0] * samples[0] + samples[1] * samples[1]) * 0.5 - self.input);
        for (side, (bands, sample)) in self.bands.iter_mut().zip(samples).enumerate() {
            if self.silence.released(side, sample) {
                *bands = crate::dsp::FREQUENCIES.map(|hz| Band::new(hz, self.rate as f32));
                for channel in (side..6).step_by(2) {
                    self.fast[channel] = 0.;
                    self.baseline[channel] = 0.;
                    self.cooldown[channel] = 0;
                    self.pulse[channel] = 0.;
                }
            }
            for band in bands {
                band.push(sample, self.fast_decay)
            }
        }
        for channel in 0..6 {
            let tuning = self.tuning[channel];
            let power: f32 = self.bands[channel % 2]
                .iter()
                .zip(tuning.bands)
                .map(|(b, w)| b.power * w * w)
                .sum();
            let level = power.max(0.).sqrt() * tuning.sensitivity;
            self.fast[channel] += self.fast_decay * (level - self.fast[channel]);
            self.baseline[channel] +=
                self.slow_decay * (self.fast[channel] - self.baseline[channel]);
            self.cooldown[channel] = self.cooldown[channel].saturating_sub(1);
            let onset = self.fast[channel] - self.baseline[channel] * 1.35;
            let threshold = 0.008 + tuning.threshold * 0.12;
            if onset > threshold && self.cooldown[channel] == 0 {
                self.pulse[channel] = (onset * 7.).clamp(0., 1.);
                self.cooldown[channel] = self.rate * 90 / 1000;
            } else {
                self.pulse[channel] *= self.pulse_decay;
                if self.cooldown[channel] > self.rate * 65 / 1000 {
                    self.pulse[channel] = self.pulse[channel].max((onset * 7.).clamp(0., 1.));
                }
            }
        }
    }
    pub fn output(&self) -> [u8; 6] {
        std::array::from_fn(|i| {
            if self.enabled[i] && self.pulse[i] > 0.025 {
                (self.pulse[i] * self.tuning[i].gain * 255.)
                    .round()
                    .clamp(0., 255.) as u8
            } else {
                0
            }
        })
    }
    pub fn level(&self) -> u8 {
        crate::dsp::percent(self.input.max(0.).sqrt())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_channels_emit_no_output_even_for_loud_input() {
        let mut dsp = RhythmDsp::new(48_000);
        for i in 0..2_000 {
            let x = if i % 2 == 0 { 1.0 } else { -1.0 };
            dsp.push([x, x], 1.0);
        }
        assert_eq!(dsp.output(), [0; 6]);
    }

    #[test]
    fn loud_left_100hz_onset_emits_a_bounded_left_only_pulse() {
        let mut dsp = RhythmDsp::new(48_000);
        dsp.enabled[0] = true;
        let mut saw_onset = false;
        for i in 0..4_800 {
            let x = (std::f32::consts::TAU * 100.0 * i as f32 / 48_000.0).sin();
            dsp.push([x, 0.0], 1.0);
            let out = dsp.output();
            assert!(out[1..].iter().all(|&value| value == 0));
            if out[0] > 0 {
                saw_onset = true;
                break;
            }
        }
        assert!(saw_onset);
        assert!(dsp.level() <= 100);
    }

    #[test]
    fn non_finite_input_is_silent_and_stays_bounded() {
        let mut dsp = RhythmDsp::new(48_000);
        dsp.enabled[0] = true;
        for _ in 0..1_000 {
            dsp.push([f32::NAN, f32::INFINITY], 1.0);
        }
        assert_eq!(dsp.output(), [0; 6]);
        assert_eq!(dsp.level(), 0);
    }
}
