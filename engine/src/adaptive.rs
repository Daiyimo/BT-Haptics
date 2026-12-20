// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use crate::dsp::{SilenceGate, percent};
use crate::effect_rack::{Bank, Rack};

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
    channels: [Detector; 2],
    rack: Option<Rack>,
    pub active: [[bool; 4]; 2],
    effects: [Bank; 2],
    high_power: [f32; 2],
    high_base: [f32; 2],
    high_alpha: f32,
    since_hit: [u32; 2],
    interval: [u32; 2],
    pub focus_effects: bool,
    pub shoulder_echo: bool,
    pub sub_support: [f32; 2],
    pub mix: crate::protocol::EffectMix,
    input: f32,
}

// A hit on one side must never consume the opposite side's retrigger window.
#[derive(Default)]
struct Detector {
    // Candidate timing is independent of accepted hits so rejected beats
    // continue to predict the next beat. Each side keeps its own clock.
    beat_age: u32,
    beat_period: u32,
    beat_locked: bool,
    beat_level: f32,
    freeze_background: bool,
    background: Background,
    low_background: Background,
    low_envelope: f32,
    calibration: u32,
    recent: [f32; 8],
    attack: f32,
    recoil: f32,
    damping: f32,
    bass_hold: u8,
    tail: f32,
    event_age: u32,
    tail_left: u32,
    low_blocks: u32,
    event_level: f32,
    promoted: bool,
}

impl AdaptiveDsp {
    pub fn new(rate: u32) -> Self {
        let alpha = |frequency: f32| 1.0 - (-std::f32::consts::TAU * frequency / rate as f32).exp();
        Self {
            silence: SilenceGate::new(rate),
            rack: None,
            active: [[true; 4]; 2],
            effects: Default::default(),
            high_power: [0.; 2],
            high_base: [0.; 2],
            high_alpha: alpha(2200.),
            since_hit: [u32::MAX; 2],
            interval: [u32::MAX; 2],
            block_frames: ((rate + BLOCKS_PER_SECOND / 2) / BLOCKS_PER_SECOND).max(1),
            frames: 0,
            broad_power: [0.0; 2],
            low_power: [0.0; 2],
            low_pass: [0.0; 2],
            dc_pass: [0.0; 2],
            low_alpha: alpha(155.0),
            dc_alpha: alpha(27.0),
            channels: std::array::from_fn(|_| Detector {
                calibration: CALIBRATION_BLOCKS,
                event_age: u32::MAX,
                ..Detector::default()
            }),
            mix: Default::default(),
            focus_effects: false,
            shoulder_echo: false,
            sub_support: [0.; 2],
            input: 0.0,
        }
    }

    pub fn configure_rack(&mut self, next: Option<Rack>) {
        if self.rack != next {
            self.rack = next;
            self.effects = Default::default();
            self.since_hit = [u32::MAX; 2];
            self.interval = [u32::MAX; 2];
            self.high_base = [0.; 2];
            self.high_power = [0.; 2];
        }
    }

    fn render_effects(&mut self, broad: [f32; 2], low: [f32; 2], high: [f32; 2]) {
        let Some(rack) = &self.rack else {
            return;
        };
        let sources = self
            .channels
            .each_ref()
            .map(|c| c.output(true, self.shoulder_echo, [1.; 5]));
        for side in 0..2 {
            let c = &self.channels[side];
            let [hit, tail, recoil] = sources[side];
            self.since_hit[side] = self.since_hit[side].saturating_add(1);
            if c.event_age == 0 {
                self.interval[side] = self.since_hit[side];
                self.since_hit[side] = 0;
            }
            let repeat = self.interval[side];
            let bass = (low[side] / broad[side].max(0.001)).min(1.);
            let detail = if self.focus_effects && c.event_age >= ATTACK_BLOCKS {
                0.
            } else {
                (high[side] - 0.018).clamp(0., 1.)
            };
            let ambient = if self.focus_effects {
                0.
            } else {
                (c.low_envelope - 0.012).clamp(0., 1.)
            };
            self.effects[side].step(
                rack,
                [
                    hit,
                    hit * bass,
                    tail,
                    recoil,
                    if repeat <= 80 { recoil } else { 0. },
                    c.damping,
                    detail,
                    (hit - sources[1 - side][0]).max(0.),
                    if (32..=400).contains(&repeat) {
                        hit
                    } else {
                        0.
                    },
                    ambient,
                ],
                self.active[side],
            );
        }
    }

    pub fn set_suppression(&mut self, muted: u8) {
        for (i, channel) in self.channels.iter_mut().enumerate() {
            channel.freeze_background = muted & (1 << i) != 0;
        }
    }
    pub fn echo_mask(&self) -> u8 {
        let mut mask = 0;
        if self.shoulder_echo && self.rack.is_none() {
            for (i, c) in self.channels.iter().enumerate() {
                if (32..44).contains(&c.event_age) {
                    mask |= 1 << i;
                }
            }
        }
        mask
    }
    pub fn push(&mut self, samples: [f32; 2], gain: f32) {
        for (side, sample) in samples.into_iter().enumerate() {
            let sample = if sample.is_finite() && gain.is_finite() {
                (sample * gain).clamp(-4.0, 4.0)
            } else {
                0.0
            };
            if self.silence.released(side, sample) {
                self.channels[side].release();
                if self.rack.is_some() {
                    self.effects[side].release();
                    self.high_base[side] = 0.;
                    self.high_power[side] = 0.;
                }
                self.low_pass[side] = 0.;
                self.dc_pass[side] = 0.;
            }
            if self.rack.is_some() || self.focus_effects {
                self.high_base[side] += self.high_alpha * (sample - self.high_base[side]);
                self.high_power[side] += (sample - self.high_base[side]).powi(2);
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
            let high = self.high_power.map(rms);
            self.high_power = [0.; 2];
            self.frames = 0;
            self.input = broad[0].max(broad[1]);
            for side in 0..2 {
                self.channels[side].observe(broad[side], low[side], high[side], self.focus_effects);
            }
            self.render_effects(broad, low, high);
        }
    }

    pub fn output(&self, shoulder_enabled: [bool; 2]) -> [f32; 6] {
        let mut output = [0.0; 6];
        for (side, channel) in self.channels.iter().enumerate() {
            if self.rack.is_some() {
                let gains = self.mix.gains();
                for pair in 0..3 {
                    output[side + pair * 2] = self.effects[side].output[pair] * gains[pair];
                }
                continue;
            }
            let [shoulder, grip, trigger] =
                channel.output(shoulder_enabled[side], self.shoulder_echo, self.mix.gains());
            output[side] = shoulder;
            output[side + 2] = grip;
            output[side + 4] = trigger;
        }
        for pair in output.as_chunks_mut::<2>().0 {
            *pair = self.mix.stereo(*pair);
        }
        output
    }

    pub fn level(&self) -> u8 {
        percent(self.input)
    }

    pub fn resistance(&self) -> [f32; 2] {
        if self.rack.is_some() {
            return self.mix.stereo(
                self.effects
                    .each_ref()
                    .map(|fx| fx.output[3] * self.mix.gains()[3]),
            );
        }
        self.mix.stereo(std::array::from_fn(|i| {
            self.channels[i].damping.max(if self.focus_effects {
                0.
            } else {
                self.sub_support[i]
            }) * self.mix.gains()[3]
        }))
    }
}

impl Detector {
    fn release(&mut self) {
        self.attack = 0.;
        self.recoil = 0.;
        self.damping = 0.;
        self.bass_hold = 0;
        self.tail = 0.;
        self.tail_left = 0;
        self.event_age = u32::MAX;
        self.low_blocks = 0;
        self.low_envelope = 0.;
        self.recent.fill(0.);
    }

    fn sound_effect(&mut self, level: f32, high: f32, rise: f32, floor: f32) -> bool {
        // Reject slow swells and narrow bass pulses. A very prominent
        // impact still passes when it coincides with a regular drum beat.
        let gap = self.beat_age;
        let periodic = (48..=400).contains(&self.beat_period)
            && gap.abs_diff(self.beat_period) <= (self.beat_period / 20).max(3)
            && level < self.beat_level * 1.65;
        // Do not let an off-beat game effect shift an established beat grid.
        let early = self.beat_locked && gap + self.beat_period / 20 < self.beat_period;
        if gap >= 24 && !early {
            self.beat_locked = periodic;
            self.beat_period = gap;
            self.beat_age = 0;
            self.beat_level = level;
        }
        !periodic
            && level > floor * 1.18
            && rise > (0.016 + self.background.level * 0.25).max(level * 0.20)
            && (high > level * 0.16 || (level > floor * 2.5 && rise > 0.09))
    }

    fn observe(&mut self, level: f32, low: f32, high: f32, focus: bool) {
        self.beat_age = self.beat_age.saturating_add(1);
        self.low_envelope += (low - self.low_envelope) * 0.20;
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
            && (!focus || self.sound_effect(level, high, rise, floor))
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
            self.attack = strength;
            let bass = (low / level.max(0.001)).min(1.0);
            self.recoil = strength * (0.60 + 0.40 * bass);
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
                self.tail = strength;
                self.tail_left = if focus { TAIL_BLOCKS / 2 } else { TAIL_BLOCKS };
                self.promoted = true;
                confirmed_now = true;
            }
        }
        // A confirmed event tolerates up to 20 ms of spectral dropout.
        if level < 0.005 || (focus && self.event_age >= TAIL_BLOCKS) {
            self.bass_hold = 0;
            self.damping = 0.;
        } else if low > (level * 0.20).max(0.008) && (confirmed_now || self.bass_hold > 0) {
            self.bass_hold = 8;
            self.damping += ((low * 2.5).min(1.0) - self.damping) * 0.35;
        } else {
            self.bass_hold = self.bass_hold.saturating_sub(1);
            if self.bass_hold == 0 {
                self.damping = 0.;
            }
        }
        let impact = self.event_age < 48;
        if !self.freeze_background {
            self.background.observe(level, calibrating, impact);
            self.low_background.observe(low, calibrating, impact);
        }
    }

    fn output(&self, shoulder_enabled: bool, echo: bool, gains: [f32; 5]) -> [f32; 3] {
        let attack = ATTACK_BLOCKS.saturating_sub(self.event_age) as f32 / ATTACK_BLOCKS as f32;
        // Optional KP70C three-stage shoulder response (30/50/30 ms).
        let shoulder = if echo {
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
        let tail = self.tail * decay * gains[1];
        let hit = self.attack * gains[0];
        let kick = self.recoil * recoil * gains[2];
        if shoulder_enabled {
            [hit * shoulder, tail, kick]
        } else {
            [0., tail.max(hit * attack), kick]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_rejects_repeating_beats_but_passes_a_louder_offbeat_hit() {
        for rate in [44100, 48000, 96000] {
            let mut dsp = AdaptiveDsp::new(rate);
            dsp.focus_effects = true;
            let mut hits = Vec::new();
            for block in 0..1050 {
                let hit = block == 942;
                let beat = block % 160 == 80;
                for frame in 0..dsp.block_frames {
                    let t = (block * dsp.block_frames + frame) as f32 / rate as f32;
                    let music = 0.03 * (std::f32::consts::TAU * 110. * t).sin();
                    let click = if frame % 2 == 0 { 1. } else { -1. };
                    let amplitude = if hit {
                        0.55
                    } else if beat {
                        0.14
                    } else {
                        0.
                    };
                    dsp.push([music + click * amplitude, music], 1.);
                }
                if dsp.channels[0].event_age == 0 {
                    hits.push(block);
                }
                assert_eq!(dsp.output([true; 2])[1], 0.);
            }
            assert_eq!(hits, [80, 240, 942]);
        }
    }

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
    fn staggered_hits_are_independent_at_different_rates() {
        for rate in [44100, 48000, 96000] {
            for bed in [0., 0.02] {
                for delay in [0, 5, 10, 15, 20, 25, 30, 40, 50, 60, 100] {
                    for reversed in [false, true] {
                        let mut dsp = AdaptiveDsp::new(rate);
                        let mut peak = [0.0_f32; 6];
                        let tone = |hz: f32, t: i32| {
                            (std::f32::consts::TAU * hz * t as f32 / rate as f32).sin()
                        };
                        let burst = |t: i32| {
                            if (0..rate as i32 / 100).contains(&t) {
                                0.5 * tone(400., t)
                            } else {
                                0.
                            }
                        };
                        for t in -(rate as i32) / 5..rate as i32 / 7 {
                            let bg = bed * tone(100., t);
                            let mut frame =
                                [bg + burst(t), bg + burst(t - delay * rate as i32 / 1000)];
                            if reversed {
                                frame.reverse();
                            }
                            dsp.push(frame, 1.);
                            if t >= 0 && dsp.frames == 0 {
                                for (p, x) in peak.iter_mut().zip(dsp.output([true; 2])) {
                                    *p = p.max(x);
                                }
                            }
                        }
                        for ch in [0, 4] {
                            let lo = peak[ch].min(peak[ch + 1]);
                            assert!(
                                lo > 0.5 && lo >= 0.9 * peak[ch].max(peak[ch + 1]),
                                "{rate}Hz {delay}ms bed={bed} reversed={reversed} {peak:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mono_hits_leave_the_other_side_silent_and_release_independently() {
        let mut dsp = AdaptiveDsp::new(48000);
        push_blocks(&mut dsp, 60, 0.);
        for _ in 0..240 {
            dsp.push([0.4, 0.], 1.);
        }
        let left = dsp.output([false, false]);
        assert!(left[2] > 0. && left[4] > 0.);
        assert_eq!([left[1], left[3], left[5]], [0.; 3]);
        for _ in 0..960 {
            dsp.push([0., 0.4], 1.);
        }
        let right = dsp.output([true, true]);
        assert_eq!([right[0], right[2], right[4]], [0.; 3]);
        assert!(right[1] > 0. && right[5] > 0.);
        for _ in 0..960 {
            dsp.push([0.4; 2], f32::NAN);
        }
        assert_eq!(dsp.output([true; 2]), [0.; 6]);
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
            dsp.channels[0].event_age,
            dsp.channels[0].tail_left,
            dsp.channels[0].attack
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
