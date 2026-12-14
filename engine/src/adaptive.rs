// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use crate::dsp::{SilenceGate, percent};

// 2.5 ms decisions. Audio frames, not wall-clock polling, drive every envelope.
const BLOCKS_PER_SECOND: u32 = 400;
const CALIBRATION_BLOCKS: u32 = 48;
const ATTACK_BLOCKS: u32 = 18;
const RETRIGGER_BLOCKS: u32 = 20;
const LOW_CONFIRM_BLOCKS: u32 = 12;
const TAIL_BLOCKS: u32 = 96;

#[derive(Default)]
struct Background {
    level: f32,
    variation: f32,
}

impl Background {
    fn observe(&mut self, level: f32, calibrating: bool, impact: bool) {
        let difference = level - self.level;
        if calibrating {
            self.level += difference * 0.084;
            self.variation += (difference.abs() - self.variation) * 0.062;
        } else if !impact || difference < 0.0 {
            let bounded = difference.clamp(-0.15, 0.035 + self.level * 0.28);
            self.level += bounded * 0.011;
            self.variation += (bounded.abs() - self.variation) * 0.006;
        }
    }

    fn onset_floor(&self) -> f32 {
        (0.018 + self.level * 1.22 + self.variation * 2.5).max(0.023)
    }
}

pub struct AdaptiveDsp {
    silence: SilenceGate,
    block_frames: u32,
    frames: u32,
    broad_power: [f32; 2],
    low_power: [f32; 2],
    low_pass: [f32; 2],
    dc_pass: [f32; 2],
    low_alpha: f32,
    dc_alpha: f32,
    background: Background,
    low_background: Background,
    low_envelope: f32,
    calibration: u32,
    recent: [f32; 8],
    attack: [f32; 2],
    recoil: [f32; 2],
    damping: [f32; 2],
    bass_hold: [u8; 2],
    pub shoulder_echo: bool,
    tail: [f32; 2],
    event_age: u32,
    tail_left: u32,
    low_blocks: u32,
    event_level: f32,
    promoted: bool,
    input: f32,
}

impl AdaptiveDsp {
    pub fn new(rate: u32) -> Self {
        let alpha = |frequency: f32| 1.0 - (-std::f32::consts::TAU * frequency / rate as f32).exp();
        Self {
            silence: SilenceGate::new(rate),
            block_frames: ((rate + BLOCKS_PER_SECOND / 2) / BLOCKS_PER_SECOND).max(1),
            frames: 0,
            broad_power: [0.0; 2],
            low_power: [0.0; 2],
            low_pass: [0.0; 2],
            dc_pass: [0.0; 2],
            low_alpha: alpha(155.0),
            dc_alpha: alpha(27.0),
            background: Background::default(),
            low_background: Background::default(),
            low_envelope: 0.0,
            calibration: CALIBRATION_BLOCKS,
            recent: [0.0; 8],
            attack: [0.0; 2],
            recoil: [0.0; 2],
            damping: [0.0; 2],
            bass_hold: [0; 2],
            shoulder_echo: false,
            tail: [0.0; 2],
            event_age: u32::MAX,
            tail_left: 0,
            low_blocks: 0,
            event_level: 0.0,
            promoted: false,
            input: 0.0,
        }
    }

    pub fn push(&mut self, samples: [f32; 2], gain: f32) {
        for (side, sample) in samples.into_iter().enumerate() {
            let sample = if sample.is_finite() {
                (sample * gain).clamp(-4.0, 4.0)
            } else {
                0.0
            };
            if self.silence.released(side, sample) {
                self.attack[side] = 0.;
                self.recoil[side] = 0.;
                self.damping[side] = 0.;
                self.bass_hold[side] = 0;
                self.tail[side] = 0.;
                self.low_pass[side] = 0.;
                self.dc_pass[side] = 0.;
                if self.silence.both_silent() {
                    // Keep calibration, but don't promote or replay the old event.
                    self.event_age = u32::MAX;
                    self.low_blocks = 0;
                    self.low_envelope = 0.;
                    self.recent.fill(0.);
                }
            }
            self.low_pass[side] += self.low_alpha * (sample - self.low_pass[side]);
            self.dc_pass[side] += self.dc_alpha * (sample - self.dc_pass[side]);
            let low = self.low_pass[side] - self.dc_pass[side];
            self.broad_power[side] += sample * sample;
            self.low_power[side] += low * low;
        }
        self.frames += 1;
        if self.frames == self.block_frames {
            let rms = |power: f32| (power / self.frames as f32).sqrt();
            let broad = self.broad_power.map(rms);
            let low = self.low_power.map(rms);
            self.broad_power = [0.0; 2];
            self.low_power = [0.0; 2];
            self.frames = 0;
            self.observe(broad, low);
        }
    }

    fn observe(&mut self, broad: [f32; 2], lows: [f32; 2]) {
        let level = broad[0].max(broad[1]);
        let low = lows[0].max(lows[1]);
        self.low_envelope += (low - self.low_envelope) * 0.20;
        self.input = level;
        self.event_age = self.event_age.saturating_add(1);
        self.tail_left = self.tail_left.saturating_sub(1);
        let floor = self.background.onset_floor();
        // Compare with the preceding 20 ms, not only a 2.5 ms trough of
        // a sustained engine tone. The first attack still has no lookahead.
        let rise = level - self.recent.iter().copied().fold(0.0, f32::max);
        self.recent.rotate_right(1);
        self.recent[0] = level;
        let calibrating = self.calibration > 0;
        self.calibration = self.calibration.saturating_sub(1);
        if !calibrating
            && self.event_age >= RETRIGGER_BLOCKS
            && (self.low_blocks < 6 || self.promoted || self.event_age > 48)
            && level > floor
            && rise > (0.011 + self.background.level * 0.12)
        {
            self.event_age = 0;
            self.event_level = 0.0;
            self.low_blocks = 0;
            self.promoted = false;
        }
        // The first partial block can be much quieter than the hit. Refine
        // force for 7.5 ms without moving the onset or extending its duration.
        if self.event_age < 3 && level > self.event_level {
            self.event_level = level;
            let strength = (0.26 + (level - floor) * 1.7).min(1.0);
            self.attack = broad.map(|side| strength * side / level);
            self.recoil = std::array::from_fn(|i| {
                let bass = (lows[i] / broad[i].max(0.001)).min(1.0);
                self.attack[i] * (0.60 + 0.40 * bass)
            });
        }
        let mut confirmed_now = false;
        if !self.promoted && (4..=48).contains(&self.event_age) {
            let low_floor = self
                .low_background
                .onset_floor()
                .max(self.event_level * 0.13);
            // A short kick leaves energy in the filters. Require live audio
            // as well, otherwise the envelope alone can promote silence.
            if level > low_floor
                && self.low_envelope > low_floor
                && self.low_envelope > level * 0.30
            {
                self.low_blocks += 1;
            } else {
                self.low_blocks = self.low_blocks.saturating_sub(1);
            }
            if self.low_blocks >= LOW_CONFIRM_BLOCKS {
                let strength = (0.35 + (self.low_envelope - low_floor) * 2.0).min(1.0);
                self.tail = lows.map(|side| strength * side / low.max(0.001));
                self.tail_left = TAIL_BLOCKS;
                self.promoted = true;
                confirmed_now = true;
            }
        }
        // A newly confirmed bass event arms only the sides containing bass.
        // Use block energy, not a single filter sample near a zero crossing.
        // A brief spectral dip is OK, but silence must release immediately.
        for side in 0..2 {
            if broad[side] < 0.005 {
                self.bass_hold[side] = 0;
                self.damping[side] = 0.0;
                continue;
            }
            let bass = lows[side] > (broad[side] * 0.20).max(0.008);
            if bass && (confirmed_now || self.bass_hold[side] > 0) {
                self.bass_hold[side] = 8; // 20 ms maximum spectral dropout
                let target = (lows[side] * 2.5).min(1.0);
                self.damping[side] += (target - self.damping[side]) * 0.35;
            } else {
                self.bass_hold[side] = self.bass_hold[side].saturating_sub(1);
                if self.bass_hold[side] == 0 {
                    self.damping[side] = 0.0;
                }
            }
        }
        let impact = self.event_age < 48;
        self.background.observe(level, calibrating, impact);
        self.low_background.observe(low, calibrating, impact);
    }

    pub fn output(&self, shoulder_enabled: [bool; 2]) -> [f32; 6] {
        let attack = ATTACK_BLOCKS.saturating_sub(self.event_age) as f32 / ATTACK_BLOCKS as f32;
        // Optional KP70C three-stage shoulder response (30/50/30 ms).
        let shoulder = if self.shoulder_echo {
            match self.event_age {
                0..12 => 1.0,
                12..32 => 70.0 / 255.0,
                32..44 => 210.0 / 255.0,
                _ => 0.0,
            }
        } else {
            attack
        };
        let recoil = (22u32.saturating_sub(self.event_age) as f32 / 22.0).powi(2);
        let decay = (self.tail_left as f32 / TAIL_BLOCKS as f32).powi(2);
        let mut output = [0.0; 6];
        for side in 0..2 {
            let hit = self.attack[side] * attack;
            let tail = self.tail[side] * decay;
            if shoulder_enabled[side] {
                output[side] = self.attack[side] * shoulder;
                output[side + 2] = tail;
            } else {
                output[side + 2] = tail.max(hit);
            }
            output[side + 4] = self.recoil[side] * recoil;
        }
        output
    }

    pub fn level(&self) -> u8 {
        percent(self.input)
    }

    // Resistance follows confirmed bass only while audio is present. It is
    // independent of the grip enable switch and the shoulder fallback path.
    pub fn resistance(&self) -> [f32; 2] {
        self.damping
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_blocks(dsp: &mut AdaptiveDsp, count: usize, sample: f32) {
        for _ in 0..count {
            for _ in 0..dsp.block_frames {
                dsp.push([sample; 2], 1.0);
            }
        }
    }

    fn push_tone(dsp: &mut AdaptiveDsp, blocks: usize, amplitude: f32) {
        let rate = dsp.block_frames as f64 * 400.0;
        for block in 0..blocks {
            for frame in 0..dsp.block_frames as usize {
                let phase = (block * dsp.block_frames as usize + frame) as f64 / rate;
                let sample = (std::f64::consts::TAU * 40.0 * phase).sin() as f32 * amplitude;
                dsp.push([sample; 2], 1.0);
            }
            assert!(
                !dsp.silence.both_silent(),
                "unexpected silence at block {block}"
            );
        }
    }

    #[test]
    fn non_finite_samples_are_silent_and_outputs_stay_bounded() {
        let mut dsp = AdaptiveDsp::new(48_000);
        dsp.push([f32::NAN, f32::INFINITY], 1.0);
        assert_eq!(dsp.level(), 0);
        assert_eq!(dsp.output([true, true]), [0.0; 6]);

        push_blocks(&mut dsp, 60, 4.0);
        assert!(
            dsp.output([true, true])
                .iter()
                .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
        );
    }

    #[test]
    fn silence_releases_attack_recoil_and_bass_tail() {
        let mut dsp = AdaptiveDsp::new(48_000);
        push_blocks(&mut dsp, 60, 0.0);
        push_tone(&mut dsp, 55, 0.8);
        assert!(dsp.level() > 0, "level {}", dsp.level());
        assert!(
            dsp.output([true, true]).iter().any(|value| *value > 0.0),
            "event {} tail {} attack {:?}",
            dsp.event_age,
            dsp.tail_left,
            dsp.attack
        );

        push_blocks(&mut dsp, 600, 0.0);
        assert_eq!(dsp.output([true, true]), [0.0; 6]);
        assert_eq!(dsp.resistance(), [0.0; 2]);
    }

    #[test]
    fn disabled_shoulders_route_energy_to_grip_without_trigger_recoil_from_grip() {
        let mut dsp = AdaptiveDsp::new(48_000);
        push_blocks(&mut dsp, 60, 0.0);
        push_tone(&mut dsp, 55, 0.6);
        let output = dsp.output([false, false]);

        assert_eq!(*output.first().unwrap(), 0.0);
        assert!(output[2] > 0.0);
    }
}
