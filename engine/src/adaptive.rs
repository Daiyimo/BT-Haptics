use crate::dsp::percent;

const BLOCK_MS: u32 = 5;
const CALIBRATION_BLOCKS: u32 = 24;
const ATTACK_BLOCKS: u32 = 9;
const RETRIGGER_BLOCKS: u32 = 12;
const LOW_CONFIRM_BLOCKS: u32 = 9;
const TAIL_BLOCKS: u32 = 40;

#[derive(Default)]
struct Background {
    level: f32,
    variation: f32,
}

impl Background {
    fn observe(&mut self, level: f32, calibrating: bool, impact: bool) {
        let difference = level - self.level;
        if calibrating {
            self.level += difference * 0.16;
            self.variation += (difference.abs() - self.variation) * 0.12;
        } else if !impact || difference < 0.0 {
            let bounded = difference.clamp(-0.15, 0.035 + self.level * 0.28);
            self.level += bounded * 0.022;
            self.variation += (bounded.abs() - self.variation) * 0.012;
        }
    }

    fn onset_floor(&self) -> f32 {
        (0.018 + self.level * 1.22 + self.variation * 2.5).max(0.023)
    }
}

pub struct AdaptiveDsp {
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
    previous: f32,
    attack: [f32; 2],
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
            block_frames: (rate * BLOCK_MS / 1000).max(1),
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
            previous: 0.0,
            attack: [0.0; 2],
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
        self.low_envelope += (low - self.low_envelope) * 0.36;
        self.input = level;
        self.event_age = self.event_age.saturating_add(1);
        self.tail_left = self.tail_left.saturating_sub(1);
        let floor = self.background.onset_floor();
        let rise = level - self.previous;
        self.previous = level;
        let calibrating = self.calibration > 0;
        self.calibration = self.calibration.saturating_sub(1);
        if !calibrating
            && self.event_age >= RETRIGGER_BLOCKS
            && (self.low_blocks < 3 || self.promoted || self.event_age > 24)
            && level > floor
            && rise > (0.011 + self.background.level * 0.12)
        {
            self.event_age = 0;
            self.event_level = level;
            self.low_blocks = 0;
            self.promoted = false;
            let strength = (0.26 + (level - floor) * 1.7).min(1.0);
            self.attack = broad.map(|side| strength * side / level);
        }
        if !self.promoted && (3..=24).contains(&self.event_age) {
            let low_floor = self
                .low_background
                .onset_floor()
                .max(self.event_level * 0.13);
            if self.low_envelope > low_floor && self.low_envelope > level * 0.30 {
                self.low_blocks += 1;
            } else {
                self.low_blocks = self.low_blocks.saturating_sub(1);
            }
            if self.low_blocks >= LOW_CONFIRM_BLOCKS {
                let strength = (0.35 + (self.low_envelope - low_floor) * 2.0).min(1.0);
                self.tail = lows.map(|side| strength * side / low.max(0.001));
                self.tail_left = TAIL_BLOCKS;
                self.promoted = true;
            }
        }
        let impact = self.event_age < 24;
        self.background.observe(level, calibrating, impact);
        self.low_background.observe(low, calibrating, impact);
    }

    pub fn output(&self, shoulder_enabled: [bool; 2]) -> [f32; 6] {
        let attack = ATTACK_BLOCKS.saturating_sub(self.event_age) as f32 / ATTACK_BLOCKS as f32;
        let decay = (self.tail_left as f32 / TAIL_BLOCKS as f32).powi(2);
        let mut output = [0.0; 6];
        for side in 0..2 {
            let hit = self.attack[side] * attack;
            let tail = self.tail[side] * decay;
            if shoulder_enabled[side] {
                output[side] = hit;
                output[side + 2] = tail;
            } else {
                output[side + 2] = tail.max(hit);
            }
        }
        output
    }

    pub fn level(&self) -> u8 {
        percent(self.input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn replay(
        rate: u32,
        background: f32,
        impact: f32,
        frequency: f32,
        duration_ms: u32,
    ) -> Vec<[f32; 6]> {
        let mut dsp = AdaptiveDsp::new(rate);
        (0..rate)
            .map(|sample| {
                let t = sample as f32 / rate as f32;
                let offset = t - 0.4;
                let bed = background * (TAU * 75.0 * t).sin();
                let hit = if (0.0..duration_ms as f32 / 1000.0).contains(&offset) {
                    impact * (TAU * frequency * offset).sin() * (-offset * 4.0).exp()
                } else {
                    0.0
                };
                dsp.push([bed + hit, bed + hit * 0.2], 1.0);
                dsp.output([true; 2])
            })
            .collect()
    }

    #[test]
    fn same_defaults_detect_short_and_heavy_impacts_over_quiet_or_loud_background() {
        for rate in [44100, 48000] {
            for bed in [0.0, 0.20] {
                let short = replay(rate, bed, 0.55, 1600.0, 18);
                let heavy = replay(rate, bed, 0.65, 100.0, 160);
                let start = (rate as f32 * 0.4) as usize;
                let end = start + (rate / 50) as usize;
                for result in [&short, &heavy] {
                    assert!(result[..start].iter().all(|frame| *frame == [0.0; 6]));
                    assert!(
                        result[start..end]
                            .iter()
                            .any(|frame| frame[0] > 0.2 && frame[0] > frame[1])
                    );
                    assert_eq!(result.last().unwrap(), &[0.0; 6]);
                }
                assert!(short.iter().all(|frame| frame[2] == 0.0));
                let tails = &heavy[(rate as f32 * 0.57) as usize..];
                assert!(
                    tails
                        .iter()
                        .any(|frame| frame[2] > 0.08 && frame[2] > frame[3]),
                    "missing tail at {rate} Hz, background {bed}; peak grip {}",
                    heavy.iter().map(|frame| frame[2]).fold(0.0, f32::max)
                );
            }
        }
    }

    #[test]
    fn repeated_short_bass_drums_have_quiet_gaps_without_explosion_tails() {
        let rate = 48000;
        let mut dsp = AdaptiveDsp::new(rate);
        let mut hits = 0;
        for beat in 0..10 {
            let mut attack = false;
            for sample in 0..14400 {
                let kick = if sample < 1200 {
                    0.55 * (TAU * 85.0 * sample as f32 / rate as f32).sin()
                } else {
                    0.0
                };
                dsp.push([kick; 2], 1.0);
                let output = dsp.output([true; 2]);
                attack |= output[0] > 0.2;
                assert_eq!(output[2], 0.0, "unexpected tail on beat {beat}");
                if sample > 11520 {
                    assert_eq!(output, [0.0; 6]);
                }
            }
            hits += usize::from(attack);
        }
        assert!(hits >= 9);
    }
}
