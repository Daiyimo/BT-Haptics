// SPDX-License-Identifier: GPL-3.0-only
//! The engine and desktop share byte offsets. No platform-dependent struct
//! padding or native-endian casts enter the mapping.
use super::{layout::*, profile::*};

fn sound(p: &Profile) -> i32 {
    let mut flags =
        (if p.bgm_enabled() { 7 } else { 0 }) | (i32::from(p.low_latency_dialogue) << 3);
    if p.grip_continuous && p.flydigi_grip_style == "rich" {
        flags |= 1 << 14;
    }
    let option_bits = match p.voice_filter.as_str() {
        "balanced" => 16,
        "strict" => 32,
        _ => 0,
    } | i32::from(!p.impact_protection) << 6
        | i32::from(p.harmonic_suppression) << 7
        | i32::from(p.auto_gain) << 8
        | i32::from(p.focus_effects) << 10;
    if p.grip_continuous && p.audio_response == "continuous" {
        // Only the exact Flydigi direct continuous route exposes the existing
        // SoundOptions bits. Adapter input remains forbidden on this route.
        return flags | option_bits;
    }
    flags |= match p.audio_response.as_str() {
        "adaptive" => 2048,
        "rhythm" => 4096,
        _ => return flags,
    };
    flags |= option_bits | i32::from(p.adapter_input) << 9;
    if p.blending() {
        flags |= 8192 | p.adaptive_share << 16;
    }
    flags
}

fn mix(d: Device, p: &Profile) -> i32 {
    let mut flags = 0;
    if let Some(e) = &p.effects {
        // Attenuation is in five-percent steps. Zero leaves legacy gain intact.
        for (i, level) in [e.impact, e.tail, e.recoil, e.damping, e.separation]
            .into_iter()
            .enumerate()
        {
            flags |= ((100 - level) / 5) << (4 + i * 5);
        }
        flags |= i32::from(e.dynamic_frequency) << 29;
    }
    if p.audio_response == "forza" {
        return flags;
    }
    let adaptive = if p.blending() {
        p.adaptive_share != 0
    } else {
        p.audio_response == "adaptive"
    };
    if !adaptive {
        return 0;
    }
    let route = d.route(p);
    flags |= match p.adaptive_grip_curve.as_str() {
        "strong" => 1,
        "soft" => 2,
        _ => 0,
    };
    flags
        | i32::from(p.adaptive_shoulder_echo && route.channels[0]) << 2
        | i32::from(p.active_trigger() && p.adaptive_resistance && route.mechanical_resistance) << 3
}

fn rack_supports(route: &crate::capability::EffectiveRoute, target: i32) -> bool {
    match target {
        0 => route.channels[0],
        1 => route.channels[2],
        2 => route.channels[4],
        3 => route.channels[4] && route.mechanical_resistance,
        _ => false,
    }
}

fn rack(r: &Rack, route: &crate::capability::EffectiveRoute, mut write: impl FnMut(usize, i32)) {
    // A negative point count reserves this block for the adaptive mixer.
    write(CURVE_BASE, -70701);
    let (mixer, recovery) = r.mixer.as_ref().map_or((0, 0), |m| {
        (1 | m.duck << 8 | m.knee << 16 | m.fatigue << 24, m.recovery)
    });
    write(CURVE_BASE + 4, mixer);
    write(CURVE_BASE + 8, recovery);
    write(CURVE_BASE + 12, 0);
    for (i, n) in r.nodes.iter().flatten().flatten().enumerate() {
        let base = CURVE_BASE + 16 * (i + 1);
        let enabled = n.enabled && rack_supports(route, n.target);
        write(
            base,
            i32::from(enabled) | n.target << 8 | n.gain << 16 | n.sensitivity << 24,
        );
        write(base + 4, n.threshold | n.priority << 8 | n.attack << 16);
        write(base + 8, n.hold | n.release << 16);
        write(base + 12, n.cooldown);
    }
}

fn equivalent_bands(points: &[Vec<f64>]) -> Option<[i32; BAND_COUNT]> {
    if !(3..=CURVE_LIMIT).contains(&points.len()) {
        return None;
    }
    let mut scaled = [(0, 0); CURVE_LIMIT];
    for (slot, point) in scaled.iter_mut().zip(points) {
        let [x, y] = point.as_slice() else {
            return None;
        };
        *slot = (
            (x * 10_000.).round_ties_even() as i32,
            (y * 10_000.).round_ties_even() as i32,
        );
    }
    let points = &scaled[..points.len()];
    if !points
        .iter()
        .all(|&(x, y)| (0..=10_000).contains(&x) && (0..=10_000).contains(&y))
        || !points.windows(2).all(|p| p[1].0 - p[0].0 >= 100)
    {
        return None;
    }
    Some(std::array::from_fn(|band| {
        let x = (10_000 * band) as f32 / (BAND_COUNT - 1) as f32;
        (interpolate_curve(points, x) * 100.)
            .round()
            .clamp(0., 100.) as i32
    }))
}

pub(super) fn encode(d: Device, p: &Profile, generation: i32, gain: i32) -> Vec<u8> {
    let mut bytes = vec![0; SETTINGS_SIZE];
    let mut write =
        |offset: usize, word: i32| bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    let route = d.route(p);
    let trigger_enabled = route.channels[4] && p.active_trigger();
    let rack_enabled = (p.audio_response == "adaptive" || p.blending())
        && p.rack.as_ref().is_some_and(|r| r.enabled);
    write(SHOULDER, i32::from(route.channels[0] && p.shoulder));
    write(GRIP, i32::from(route.channels[2]));
    write(TRIGGER, i32::from(trigger_enabled));
    write(
        BASE,
        if route.mechanical_resistance {
            p.base
        } else {
            0
        },
    );
    write(
        START,
        if route.mechanical_resistance {
            p.start
        } else {
            0
        },
    );
    write(
        FREQUENCY,
        if route.mechanical_resistance {
            p.frequency
        } else {
            0
        },
    );
    write(MIX, mix(d, p));
    write(
        SHOULDER_PRESS,
        i32::from(route.channels[0] && p.shoulder_press),
    );
    write(
        TRIGGER_PRESS,
        i32::from(route.channels[4] && p.trigger_press),
    );
    write(DIALOGUE, p.dialogue_level());
    write(SOUND_FLAGS, sound(p));
    for i in 0..CHANNEL_COUNT {
        if !route.channels[i] {
            continue;
        }
        let mut c = p.output(d, i);
        if i == 0
            && rack_enabled
            && c.curve.is_some()
            && let Some(bands) = c.points.as_deref().and_then(equivalent_bands)
        {
            // CURVE_BASE belongs to the rack when it is present, so keep the
            // channel's curve as the seven bands the engine would derive.
            c.curve = Some(bands.to_vec());
            c.points = None;
        }
        let channel = CHANNEL_BASE + i * CHANNEL_STRIDE;
        write(channel + GAIN, c.gain);
        write(channel + SENSITIVITY, c.sensitivity);
        write(channel + THRESHOLD, c.threshold);
        if let Some(bands) = c.curve {
            write(channel + CUSTOM, 1);
            for (j, v) in bands.into_iter().enumerate() {
                write(channel + BANDS + 4 * j, v);
            }
            if let Some(points) = c.points
                && !(i == 0 && rack_enabled)
            {
                let block = CURVE_BASE + i * CURVE_STRIDE;
                write(block, points.len() as i32);
                for (j, coord) in points.into_iter().flatten().enumerate() {
                    write(block + 4 + 4 * j, (coord * 10000.).round_ties_even() as i32);
                }
            }
        }
        let pressed = match i / 2 {
            0 => route.channels[0] && p.shoulder_press,
            2 => route.channels[4] && p.trigger_press,
            _ => false,
        };
        write(PRESS_ONLY + 4 * i, i32::from(pressed));
        if i >= 4 {
            let offset = (i - 4) * 4;
            write(
                RESISTANCE + offset,
                if route.mechanical_resistance {
                    c.base
                } else {
                    0
                },
            );
            write(KICK + offset, c.kick);
            write(
                TRIGGER_START + offset,
                if d.linear_effects_allowed() {
                    256 + (c.travel * 255 + 50) / 100
                } else if route.mechanical_resistance {
                    c.start
                } else {
                    0
                },
            );
            write(
                TRIGGER_FREQUENCY + offset,
                if d.linear_effects_allowed() {
                    100
                } else if route.mechanical_resistance {
                    c.frequency
                } else {
                    0
                },
            );
        }
    }
    if rack_enabled && let Some(r) = p.rack.as_ref().filter(|r| r.enabled) {
        rack(r, &route, &mut write);
    }
    write(PLAYBACK_GENERATION, generation);
    write(PLAYBACK_GAIN, gain);
    bytes
}
