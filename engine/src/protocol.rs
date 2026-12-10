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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    pub grip_enabled: bool,
    pub needs_compatibility_worker: bool,
    pub grip: [GripChannel; 2],
    pub channels: [GripChannel; 6],
    pub enabled: [bool; 6],
    pub press_only: [bool; 6],
    pub trigger: [[u8; 3]; 2],
    pub playback_generation: i32,
    pub playback_gain_db: i32,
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
            needs_compatibility_worker: value(0) != 0
                || value(8) != 0
                || value(356) != 0
                || value(360) & 7 != 0,
            grip: GRIP_CHANNELS.map(|i| channels[i]),
            playback_generation: value(1544),
            playback_gain_db: value(1548).clamp(-24, 24),
        }
    }

    pub fn playback_gain(self, generation: i32) -> f32 {
        if self.playback_generation == generation {
            10.0f32.powf(self.playback_gain_db as f32 / 20.0)
        } else {
            1.0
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

    fn put(map: &mut [u8; SETTINGS_SIZE], offset: usize, value: i32) {
        map[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn decodes_grip_axes_and_endpoint_calibration() {
        let mut map = [0; SETTINGS_SIZE];
        put(&mut map, 4, 1);
        let left = 36 + 2 * 44;
        let right = 36 + 3 * 44;
        put(&mut map, left, 71);
        put(&mut map, right, 34);
        put(&mut map, right + 4, 250);
        put(&mut map, right + 8, 13);
        put(&mut map, 1544, 7);
        put(&mut map, 1548, -6);
        let settings = Settings::decode(&map);
        assert!(settings.grip_enabled);
        assert!(!settings.needs_compatibility_worker);
        assert_eq!(settings.grip[0].gain, 0.71);
        assert_eq!(settings.grip[1].gain, 0.34);
        assert_eq!(settings.grip[1].sensitivity, 2.5);
        assert_eq!(settings.grip[1].threshold, 0.13);
        assert_eq!(settings.playback_gain(6), 1.0);
        assert!((settings.playback_gain(7) - 0.501).abs() < 0.001);
    }

    #[test]
    fn reads_extended_points_and_recovers_from_invalid_order() {
        let mut map = [0; SETTINGS_SIZE];
        let block = CURVE_BASE + 2 * CURVE_STRIDE;
        put(&mut map, 36 + 2 * 44 + 12, 1);
        put(&mut map, 36 + 2 * 44 + 16, 30);
        for (i, field) in [3, 0, 0, 5000, 10_000, 10_000, 0].into_iter().enumerate() {
            put(&mut map, block + 4 * i, field);
        }
        assert_eq!(Settings::decode(&map).grip[0].bands[3], 1.0);
        put(&mut map, block + 12, 0);
        assert_eq!(Settings::decode(&map).grip[0].bands[0], 0.30);
    }

    #[test]
    fn detects_compatibility_features() {
        for offset in [0, 8, 356, 360] {
            let mut map = [0; SETTINGS_SIZE];
            put(&mut map, offset, 1);
            assert!(Settings::decode(&map).needs_compatibility_worker);
        }
        assert!(!Settings::decode(&[0; SETTINGS_SIZE]).needs_compatibility_worker);
    }
}
