// SPDX-License-Identifier: GPL-3.0-only
// Byte offsets and lengths for the little-endian desktop/engine settings mapping.
pub const SHOULDER: usize = 0;
pub const GRIP: usize = 4;
pub const TRIGGER: usize = 8;
pub const BASE: usize = 12;
pub const START: usize = 16;
pub const FREQUENCY: usize = 20;
pub const MIX: usize = 24;
pub const SHOULDER_PRESS: usize = 28;
pub const TRIGGER_PRESS: usize = 32;
pub const CHANNEL_BASE: usize = 36;
pub const CHANNEL_STRIDE: usize = 44;
pub const CHANNEL_COUNT: usize = 6;
pub const BAND_COUNT: usize = 7;
pub const GAIN: usize = 0;
pub const SENSITIVITY: usize = 4;
pub const THRESHOLD: usize = 8;
pub const CUSTOM: usize = 12;
pub const BANDS: usize = 16;
pub const PRESS_ONLY: usize = 300;
pub const RESISTANCE: usize = 324;
pub const KICK: usize = 332;
pub const TRIGGER_START: usize = 340;
pub const TRIGGER_FREQUENCY: usize = 348;
pub const DIALOGUE: usize = 356;
pub const SOUND_FLAGS: usize = 360;
pub const CURVE_BASE: usize = 364;
pub const CURVE_STRIDE: usize = 196;
pub const CURVE_LIMIT: usize = 24;
pub const XBOX_SHORTCUT: usize = 1540;
pub const PLAYBACK_GENERATION: usize = 1544;
pub const PLAYBACK_GAIN: usize = 1548;
pub const SETTINGS_SIZE: usize = 1552;

// Shared by the desktop encoder and the engine decoder so custom curve points
// and their seven-band fallback use the same piecewise-linear interpolation.
pub fn interpolate_curve(points: &[(i32, i32)], x: f32) -> f32 {
    for pair in points.windows(2) {
        let [(left, a), (right, b)] = [pair[0], pair[1]];
        if x <= right as f32 {
            let ratio = ((x - left as f32) / (right - left) as f32).clamp(0.0, 1.0);
            return (a as f32 + ratio * (b - a) as f32) / 10_000.0;
        }
    }
    points.last().map_or(0.0, |point| point.1 as f32 / 10_000.0)
}
