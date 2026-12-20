// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use crate::{dsp::Band, protocol::GripChannel};

// A sung syllable can have a strong onset even when speech detection
// is uncertain. In effects mode require a bass accent, sharp high end
// or stereo detail before letting a centered midrange note fire a pulse.
#[derive(Default)]
struct Accent {
    width: f32,
    bass: [f32; 2],
    treble: [f32; 2],
}

impl Accent {
    fn update(
        &mut self,
        samples: [f32; 2],
        bands: &[[Band; 7]; 2],
        fast: f32,
        slow: f32,
    ) -> [bool; 2] {
        let difference = (samples[0] - samples[1]) * 0.5;
        self.width += fast * (difference * difference - self.width);
        std::array::from_fn(|i| {
            let [sub, low, body, mid, upper, high, air] = bands[i].map(|b| b.power);
            let bass = sub + low;
            let voice = body + mid + upper;
            let treble = high + air;
            self.bass[i] += slow * (bass - self.bass[i]);
            self.treble[i] += slow * (treble - self.treble[i]);
            self.width > 0.14 * voice + 0.00003
                || (bass > 0.72 * voice && bass > 2.2 * self.bass[i] + 0.00006)
                || (treble > 0.38 * voice && treble > 2.5 * self.treble[i] + 0.00005)
        })
    }
}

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
    pulse_decay: [f32; 3],
    repeat: [u32; 3],
    release_at: [u32; 3],
    cooldown: [u32; 6],
    rate: u32,
    pub focus_effects: bool,
    accent: Accent,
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
            // Shoulders resolve short details, grips carry the bass tail, triggers give one short accent.
            pulse_decay: [0.015_f32, 0.036, 0.019].map(|tau| (-1. / (tau * rate as f32)).exp()),
            repeat: [58, 92, 88].map(|ms| rate * ms / 1000),
            release_at: [58 - 10, 92 - 25, 88 - 15].map(|ms| rate * ms / 1000),
            focus_effects: false,
            accent: Accent::default(),
            tuning: [GripChannel::default(); 6],
            enabled: [false; 6],
            input: 0.,
        }
    }
    pub fn push(&mut self, samples: [f32; 2], gain: f32) {
        let samples = samples.map(|x| {
            if x.is_finite() && gain.is_finite() {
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
        let accents = if self.focus_effects {
            self.accent
                .update(samples, &self.bands, self.fast_decay, self.slow_decay)
        } else {
            [true; 2]
        };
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
            if accents[channel % 2] && onset > threshold && self.cooldown[channel] == 0 {
                self.pulse[channel] = (onset * 7.).clamp(0., 1.);
                self.cooldown[channel] = self.repeat[channel / 2];
            } else {
                self.pulse[channel] *= self.pulse_decay[channel / 2];
                if accents[channel % 2] && self.cooldown[channel] > self.release_at[channel / 2] {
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
    fn singing_is_quiet_while_regular_kicks_still_land() {
        for rate in [44_100, 48_000, 96_000] {
            let render = |focus, drums| {
                let mut dsp = RhythmDsp::new(rate);
                dsp.enabled.fill(true);
                dsp.focus_effects = focus;
                let mut hit = [false; 4];
                for n in 0..rate {
                    let t = n as f32 / rate as f32;
                    let phase = std::f32::consts::TAU * t;
                    let syllable = (phase * 4.).sin().max(0.);
                    let voice =
                        0.32 * syllable * ((phase * 320.).sin() + 0.4 * (phase * 640.).sin());
                    let kick = if drums && t % 0.25 < 0.055 {
                        0.65 * (phase * 72.).sin()
                    } else {
                        0.
                    };
                    dsp.push([voice + kick, voice * 0.92 + kick], 1.);
                    hit[(n * 4 / rate) as usize] |= dsp.output() != [0; 6];
                }
                hit
            };
            assert_eq!(render(false, false), [true; 4]);
            assert_eq!(render(true, false), [false; 4]);
            assert_eq!(render(true, true), [true; 4]);
        }
    }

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
    fn stereo_layers_have_distinct_tails_and_reset_after_silence() {
        for rate in [44_100, 48_000, 96_000] {
            let mut dsp = RhythmDsp::new(rate);
            dsp.enabled.fill(true);
            for i in 0..rate / 25 {
                let x = (std::f32::consts::TAU * 100.0 * i as f32 / rate as f32).sin();
                dsp.push([0., x], 1.);
            }
            let [l1, r1, l2, r2, l3, r3] = dsp.output();
            assert_eq!([l1, l2, l3], [0; 3]);
            assert!(r2 > r3 && r3 > r1 && r1 > 0);
            for _ in 0..rate / 5 {
                dsp.push([0., 0.], 1.);
            }
            assert_eq!(dsp.output(), [0; 6]);
        }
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
