// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
pub const SETTINGS_SIZE: usize = 1552;
pub const BAND_COUNT: usize = 7;
const GRIP_CHANNELS: [usize; 2] = [2, 3];
const CURVE_LIMIT: usize = 24;
const CURVE_BASE: usize = 364;
const CURVE_STRIDE: usize = (1 + 2 * CURVE_LIMIT) * 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GripChannel {
    pub gain: f32,
    pub sensitivity: f32,
    pub threshold: f32,
    pub bands: [f32; BAND_COUNT],
}

impl Default for GripChannel {
    fn default() -> Self {
        Self {
            gain: 0.5,
            sensitivity: 1.0,
            threshold: 0.05,
            bands: DEFAULT_GRIP_BANDS,
        }
    }
}

const DEFAULT_GRIP_BANDS: [f32; BAND_COUNT] = [0.65, 0.90, 0.55, 0.10, 0.0, 0.0, 0.0];

// Bits 4..28 store attenuation in 5% steps. Legacy mappings are all zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectMix(u32);

impl EffectMix {
    pub fn gains(self) -> [f32; 5] {
        std::array::from_fn(|i| {
            let steps = (self.0 >> (4 + i * 5)) & 31;
            (20 - steps.min(20)) as f32 / 20.
        })
    }

    pub fn frequency(self, ceiling: u8, level: u8) -> u8 {
        if self.0 & (1 << 29) == 0 {
            return ceiling;
        }
        (u32::from(ceiling) * (255 + u32::from(level)) / 510).max(1) as u8
    }

    pub fn stereo(self, input: [f32; 2]) -> [f32; 2] {
        let bleed = (1. - self.gains()[4]) * 0.5;
        [
            input[0] + (input[1] - input[0]) * bleed,
            input[1] + (input[0] - input[1]) * bleed,
        ]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    pub sound: SoundOptions,
    pub grip_enabled: bool,
    pub needs_compatibility_worker: bool,
    pub dialogue: f32,
    pub low_latency: bool,
    pub suppress_bgm: bool,
    pub focus_effects: bool,
    pub adaptive_mode: Option<bool>,
    pub grip: [GripChannel; 2],
    pub channels: [GripChannel; 6],
    pub enabled: [bool; 6],
    pub press_only: [bool; 6],
    pub trigger: [[u8; 3]; 2],
    pub resistance: [u8; 2],
    pub mix: EffectMix,
    pub rack: Option<crate::effect_rack::Rack>,
    pub grip_curve: u8,
    pub shoulder_echo: bool,
    pub playback_generation: i32,
    pub playback_gain_db: i32,
}

// Upper bits of the old continuous-suppression flags at byte 360.
// Zero still selects the original six-channel algorithm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoundOptions {
    pub voice: u8,
    pub bypass_protection: bool,
    pub harmonic: bool,
    pub auto_gain: bool,
    pub adapter: bool,
}

impl Settings {
    pub fn decode(bytes: &[u8; SETTINGS_SIZE]) -> Self {
        let value =
            |offset: usize| i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let channels = std::array::from_fn(|index| {
            let base = 36 + index * 44;
            let mut bands = DEFAULT_GRIP_BANDS;
            if value(base + 12) != 0 {
                bands = std::array::from_fn(|band| {
                    value(base + 16 + 4 * band).clamp(0, 100) as f32 / 100.0
                });
                let block = CURVE_BASE + index * CURVE_STRIDE;
                let count = value(block).clamp(0, CURVE_LIMIT as i32) as usize;
                if count >= 3 {
                    let points: Vec<_> = (0..count)
                        .map(|i| (value(block + 4 + i * 8), value(block + 8 + i * 8)))
                        .collect();
                    if points
                        .iter()
                        .all(|&(x, y)| (0..=10_000).contains(&x) && (0..=10_000).contains(&y))
                        && points.windows(2).all(|p| p[1].0 - p[0].0 >= 100)
                    {
                        bands = std::array::from_fn(|band| {
                            let x = (10_000 * band) as f32 / (BAND_COUNT - 1) as f32;
                            interpolate(&points, x)
                        });
                    }
                }
            }
            GripChannel {
                gain: value(base).clamp(0, 100) as f32 / 100.0,
                sensitivity: value(base + 4).clamp(10, 250) as f32 / 100.0,
                threshold: value(base + 8).clamp(0, 100) as f32 / 100.0,
                bands,
            }
        });
        Self {
            channels,
            sound: SoundOptions {
                voice: ((value(360) >> 4) & 3).min(2) as u8,
                bypass_protection: value(360) & 64 != 0,
                harmonic: value(360) & 128 != 0,
                auto_gain: value(360) & 256 != 0,
                adapter: value(360) & 512 != 0,
            },
            mix: EffectMix(value(24) as u32),
            rack: crate::effect_rack::Rack::decode(&bytes[CURVE_BASE..CURVE_BASE + CURVE_STRIDE]),
            grip_curve: (value(24) & 3) as u8,
            shoulder_echo: value(24) & 4 != 0,
            resistance: std::array::from_fn(|i| {
                if value(24) & 8 != 0 {
                    value(324 + 4 * i).clamp(0, 36) as u8
                } else {
                    0
                }
            }),
            enabled: [
                value(0) != 0,
                value(0) != 0,
                value(4) != 0,
                value(4) != 0,
                value(8) != 0,
                value(8) != 0,
            ],
            press_only: std::array::from_fn(|i| value(300 + i * 4) != 0),
            trigger: std::array::from_fn(|i| {
                [
                    value(340 + i * 4).clamp(0, 40) as u8,
                    value(332 + i * 4).clamp(0, 60) as u8,
                    value(348 + i * 4).clamp(1, 63) as u8,
                ]
            }),
            grip_enabled: value(4) != 0,
            needs_compatibility_worker: value(0) != 0 || value(8) != 0,
            dialogue: value(356).clamp(0, 100) as f32 / 100.0,
            low_latency: value(360) & 8 != 0,
            focus_effects: value(360) & 1024 != 0,
            // Legacy hosts choose the DSP from the capture source.
            adaptive_mode: match value(360) & (2048 | 4096) {
                2048 => Some(true),
                4096 => Some(false),
                _ => None,
            },
            suppress_bgm: value(360) & 7 != 0,
            grip: GRIP_CHANNELS.map(|i| channels[i]),
            playback_generation: value(1544),
            playback_gain_db: value(1548).clamp(-24, 24),
        }
    }

    pub fn playback_gain(&self, generation: i32, dry_run: bool) -> f32 {
        if self.playback_generation == generation {
            10.0f32.powf(self.playback_gain_db as f32 / 20.0)
        } else if dry_run {
            1.0
        } else {
            // AUDIO_ENDPOINT is asynchronous. Never feed uncalibrated audio
            // into the envelopes before the host restores this source's gain.
            0.0
        }
    }
}

fn interpolate(points: &[(i32, i32)], x: f32) -> f32 {
    for pair in points.windows(2) {
        let [(left, a), (right, b)] = [pair[0], pair[1]];
        if x <= right as f32 {
            let ratio = ((x - left as f32) / (right - left) as f32).clamp(0.0, 1.0);
            return (a as f32 + ratio * (b - a) as f32) / 10_000.0;
        }
    }
    points[points.len() - 1].1 as f32 / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(bytes: &mut [u8; SETTINGS_SIZE], offset: usize, value: i32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn continuous_filters_decode_without_legacy_worker() {
        let mut bytes = [0u8; SETTINGS_SIZE];
        put(&mut bytes, 356, 135);
        put(&mut bytes, 360, 15);
        let s = Settings::decode(&bytes);
        assert_eq!(s.dialogue, 1.0);
        assert!(s.low_latency && s.suppress_bgm && !s.needs_compatibility_worker);
    }

    #[test]
    fn zeroed_settings_keep_documented_layout_defaults() {
        let settings = Settings::decode(&[0; SETTINGS_SIZE]);

        assert!(!settings.grip_enabled);
        assert!(!settings.needs_compatibility_worker);
        assert!(settings.enabled.iter().all(|enabled| !enabled));
        assert_eq!(settings.channels[0].gain, 0.0);
        assert_eq!(settings.channels[0].bands, DEFAULT_GRIP_BANDS);
        assert_eq!(settings.trigger, [[0, 0, 1], [0, 0, 1]]);
        assert_eq!(settings.playback_gain(1, false), 0.0);
        assert_eq!(settings.playback_gain(1, true), 1.0);
    }

    #[test]
    fn effects_keep_legacy_levels_and_decode_independent_controls() {
        let old = EffectMix(15);
        assert_eq!(old.gains(), [1.; 5]);
        assert_eq!(old.frequency(30, 0), 30);
        assert_eq!(old.stereo([1., 0.]), [1., 0.]);
        let mix = EffectMix(20 << 4 | 15 << 9 | 10 << 14 | 5 << 19 | 20 << 24 | 1 << 29);
        assert_eq!(mix.gains(), [0., 0.25, 0.5, 0.75, 0.]);
        assert_eq!(mix.stereo([1., 0.]), [0.5, 0.5]);
        assert_eq!((mix.frequency(30, 0), mix.frequency(30, 255)), (15, 30));
    }

    #[test]
    fn decodes_channels_flags_and_generation() {
        let mut bytes = [0u8; SETTINGS_SIZE];
        put(&mut bytes, 0, 1);
        put(&mut bytes, 4, 1);
        put(&mut bytes, 36, 80);
        put(&mut bytes, 40, 180);
        put(&mut bytes, 44, 25);
        put(&mut bytes, 60, 1);
        put(&mut bytes, 64, 200);
        put(&mut bytes, 24, 12);
        put(&mut bytes, 1544, 7);
        put(&mut bytes, 1548, -6);

        let settings = Settings::decode(&bytes);
        let channel = settings.channels[0];
        assert_eq!(
            (channel.gain, channel.sensitivity, channel.threshold),
            (0.8, 1.8, 0.25)
        );
        assert!(settings.grip_enabled);
        assert!(settings.shoulder_echo);
        assert_eq!(settings.resistance, [0, 0]);
        assert_eq!(settings.enabled, [true, true, true, true, false, false]);
        assert!((settings.playback_gain(7, false) - 10.0_f32.powf(-6.0 / 20.0)).abs() < 1e-6);
        assert_eq!(settings.playback_gain(8, false), 0.0);
        assert_eq!(settings.playback_gain(8, true), 1.0);
    }

    #[test]
    fn clamps_invalid_values_and_ignores_invalid_curve_points() {
        let mut bytes = [0u8; SETTINGS_SIZE];
        put(&mut bytes, 36, 900);
        put(&mut bytes, 40, -10);
        put(&mut bytes, 44, 900);
        put(&mut bytes, 48, 50);
        let block = CURVE_BASE;
        put(&mut bytes, block, 3);
        put(&mut bytes, block + 4, 0);
        put(&mut bytes, block + 8, 0);
        put(&mut bytes, block + 12, 5000);
        put(&mut bytes, block + 16, 10_000);
        put(&mut bytes, block + 20, 20_000);

        let channel = Settings::decode(&bytes).channels[0];
        assert_eq!(
            (channel.gain, channel.sensitivity, channel.threshold),
            (1.0, 0.1, 1.0)
        );
        assert_eq!(channel.bands, [0.0; BAND_COUNT]);
    }

    #[test]
    fn decodes_valid_curve_points_and_clamps_point_count() {
        let mut bytes = [0u8; SETTINGS_SIZE];
        put(&mut bytes, 48, 1);
        let block = CURVE_BASE;
        put(&mut bytes, block, 3);
        put(&mut bytes, block + 4, 0);
        put(&mut bytes, block + 8, 0);
        put(&mut bytes, block + 12, 5000);
        put(&mut bytes, block + 16, 5000);
        put(&mut bytes, block + 20, 10_000);
        put(&mut bytes, block + 24, 10_000);

        let settings = Settings::decode(&bytes);
        assert_eq!(settings.channels[0].bands[0], 0.0);
        assert_eq!(settings.channels[0].bands[3], 0.5);
        assert_eq!(settings.channels[0].bands[6], 1.0);
    }
}
