#![allow(dead_code)]
// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Pure offline decoder for the Flydigi APEX 5 V2 raw state report.
//!
//! Independently implemented from public protocol facts:
//! - SDL release-3.4.0 `SDL_hidapi_flydigi.c` `HandleStatePacketV2` (zlib):
//!   report-ID stripping, report magic `5A A5 EF`, raw axis/button/trigger/
//!   gyro/accel offsets and the Y-axis inversion direction.
//! - OpenFlydigi commit `94cb58e984a0718632a04d5b818b7b251edb47ca`
//!   `flydigi/motion.py` (MIT): measured 32-byte raw `04 5A A5 EF` framing and
//!   raw sensor offsets.
//!
//! No vendor code or proprietary APEXtoDS source is copied. This module is
//! pure data parsing only: it never opens a device, sends 0x10/0x11/0x1C or
//! any raw enable/takeover command, and makes no calibration claim.

pub const REPORT_BYTES: usize = 32;
pub const REPORT_ID: u8 = 0x04;
pub const MAGIC1: u8 = 0x5a;
pub const MAGIC2: u8 = 0xa5;
pub const CMD_STATE: u8 = 0xef;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dpad {
    Up,
    UpRight,
    Right,
    DownRight,
    Down,
    DownLeft,
    Left,
    UpLeft,
    #[default]
    Centered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DsButtons {
    pub a: bool,
    pub b: bool,
    pub x: bool,
    pub y: bool,
    pub view: bool,
    pub menu: bool,
    pub left_shoulder: bool,
    pub right_shoulder: bool,
    pub left_stick: bool,
    pub right_stick: bool,
    pub m1: bool,
    pub m2: bool,
    pub m3: bool,
    pub m4: bool,
    pub home: bool,
    /// Raw14 bits 6/7 only. The original model maps these to M5/M6, but the
    /// mapping has not been independently verified on the current hardware;
    /// callers must not present them as verified M5/M6 input.
    pub m5_m6_unverified: [bool; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DsDecoded {
    pub report_id: u8,
    pub command: u8,
    /// Raw little-endian i16 values at full-frame offsets 4/6/8/10.
    /// Y values are preserved exactly, including i16::MIN.
    pub axes_raw: [i16; 4],
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub dpad: Dpad,
    pub buttons: DsButtons,
    /// Raw little-endian i16 values at full-frame offsets 18/20/22.
    /// No calibration, scaling, axis reordering, or sign rewrite is applied.
    pub gyro_raw: [i16; 3],
    /// Raw little-endian i16 values at full-frame offsets 24/26/28.
    pub accel_raw: [i16; 3],
    pub raw12: u8,
    pub raw13: u8,
    pub raw14: u8,
    pub raw15: u8,
}

impl DsDecoded {
    pub fn neutral() -> Self {
        Self {
            report_id: REPORT_ID,
            command: CMD_STATE,
            axes_raw: [0; 4],
            left_trigger: 0,
            right_trigger: 0,
            dpad: Dpad::Centered,
            buttons: DsButtons::default(),
            gyro_raw: [0; 3],
            accel_raw: [0; 3],
            raw12: 0,
            raw13: 0,
            raw14: 0,
            raw15: 0,
        }
    }

    /// Derived i32 view with the Y/RY directions inverted as in the public
    /// SDL/XInput convention. The raw i16 fields above are never overwritten,
    /// so i16::MIN remains intact here and becomes +32768 in this derived view.
    pub fn xinput_axes(&self) -> [i32; 4] {
        [
            i32::from(self.axes_raw[0]),
            -i32::from(self.axes_raw[1]),
            i32::from(self.axes_raw[2]),
            -i32::from(self.axes_raw[3]),
        ]
    }
}

fn read_i16(frame: &[u8; REPORT_BYTES], offset: usize) -> i16 {
    i16::from_le_bytes([frame[offset], frame[offset + 1]])
}

fn decode_dpad(nibble: u8) -> Dpad {
    match nibble & 0x0f {
        0x01 => Dpad::Up,
        0x03 => Dpad::UpRight,
        0x02 => Dpad::Right,
        0x06 => Dpad::DownRight,
        0x04 => Dpad::Down,
        0x0c => Dpad::DownLeft,
        0x08 => Dpad::Left,
        0x09 => Dpad::UpLeft,
        // 0, mutually-exclusive multi-bit combinations, and any other value
        // are represented as neutral/centered rather than a guessed direction.
        _ => Dpad::Centered,
    }
}

fn decode_buttons(raw12: u8, raw13: u8, raw14: u8, raw15: u8) -> DsButtons {
    DsButtons {
        a: raw12 & 0x10 != 0,
        b: raw12 & 0x20 != 0,
        view: raw12 & 0x40 != 0,
        x: raw12 & 0x80 != 0,
        y: raw13 & 0x01 != 0,
        menu: raw13 & 0x02 != 0,
        left_shoulder: raw13 & 0x04 != 0,
        right_shoulder: raw13 & 0x08 != 0,
        left_stick: raw13 & 0x40 != 0,
        right_stick: raw13 & 0x80 != 0,
        m1: raw14 & 0x04 != 0,
        m2: raw14 & 0x08 != 0,
        m3: raw14 & 0x10 != 0,
        m4: raw14 & 0x20 != 0,
        home: raw15 & 0x08 != 0,
        m5_m6_unverified: [raw14 & 0x40 != 0, raw14 & 0x80 != 0],
    }
}

/// Decode only a complete 32-byte `[04 5A A5 EF]` V2 raw state frame.
/// Short/long frames, other report IDs, ACKs/other commands, and non-magic
/// bytes are rejected. No state is retained by this pure function.
pub fn decode_v2(frame: &[u8]) -> Option<DsDecoded> {
    if frame.len() != REPORT_BYTES {
        return None;
    }
    let frame: &[u8; REPORT_BYTES] = frame.try_into().ok()?;
    if frame[0] != REPORT_ID || frame[1] != MAGIC1 || frame[2] != MAGIC2 || frame[3] != CMD_STATE {
        return None;
    }
    let raw12 = frame[12];
    let raw13 = frame[13];
    let raw14 = frame[14];
    let raw15 = frame[15];
    Some(DsDecoded {
        report_id: frame[0],
        command: frame[3],
        axes_raw: [
            read_i16(frame, 4),
            read_i16(frame, 6),
            read_i16(frame, 8),
            read_i16(frame, 10),
        ],
        left_trigger: frame[16],
        right_trigger: frame[17],
        dpad: decode_dpad(raw12),
        buttons: decode_buttons(raw12, raw13, raw14, raw15),
        gyro_raw: [
            read_i16(frame, 18),
            read_i16(frame, 20),
            read_i16(frame, 22),
        ],
        accel_raw: [
            read_i16(frame, 24),
            read_i16(frame, 26),
            read_i16(frame, 28),
        ],
        raw12,
        raw13,
        raw14,
        raw15,
    })
}

/// Stale/frozen reports must be consumed as neutral input by the caller.
/// A valid but stale frame still returns a neutral sample; malformed frames
/// remain rejected so they cannot be mistaken for a fresh neutral report.
pub fn decode_v2_fresh(frame: &[u8], fresh: bool) -> Option<DsDecoded> {
    let decoded = decode_v2(frame)?;
    Some(if fresh { decoded } else { DsDecoded::neutral() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> [u8; REPORT_BYTES] {
        let mut frame = [0u8; REPORT_BYTES];
        frame[0] = REPORT_ID;
        frame[1] = MAGIC1;
        frame[2] = MAGIC2;
        frame[3] = CMD_STATE;
        frame[4..6].copy_from_slice(&i16::MIN.to_le_bytes());
        frame[6..8].copy_from_slice(&(-1234i16).to_le_bytes());
        frame[8..10].copy_from_slice(&i16::MAX.to_le_bytes());
        frame[10..12].copy_from_slice(&4321i16.to_le_bytes());
        frame[12] = 0x10 | 0x20 | 0x40 | 0x80 | 0x03; // A/B/View/X + UpRight
        frame[13] = 0x01 | 0x02 | 0x04 | 0x08 | 0x40 | 0x80; // Y/Menu/LB/RB/LS/RS
        frame[14] = 0x04 | 0x08 | 0x10 | 0x20 | 0x40; // M1-M4 + unverified bit6
        frame[15] = 0x08; // Home
        frame[16] = 0x12;
        frame[17] = 0xfe;
        frame[18..20].copy_from_slice(&100i16.to_le_bytes());
        frame[20..22].copy_from_slice(&(-200i16).to_le_bytes());
        frame[22..24].copy_from_slice(&300i16.to_le_bytes());
        frame[24..26].copy_from_slice(&(-400i16).to_le_bytes());
        frame[26..28].copy_from_slice(&500i16.to_le_bytes());
        frame[28..30].copy_from_slice(&(-600i16).to_le_bytes());
        frame
    }

    #[test]
    fn raw_v2_decodes_all_documented_offsets_and_preserves_i16_min() {
        let decoded = decode_v2(&frame()).unwrap();
        assert_eq!(decoded.axes_raw, [i16::MIN, -1234, i16::MAX, 4321]);
        assert_eq!(
            decoded.xinput_axes(),
            [i32::from(i16::MIN), 1234, i32::from(i16::MAX), -4321],
            "Y/RY are inverted only in the derived i32 view"
        );
        assert_eq!(decoded.axes_raw[0], i16::MIN);
        assert_eq!(decoded.dpad, Dpad::UpRight);
        assert!(
            decoded.buttons.a && decoded.buttons.b && decoded.buttons.view && decoded.buttons.x
        );
        assert!(decoded.buttons.y && decoded.buttons.menu);
        assert!(decoded.buttons.left_shoulder && decoded.buttons.right_shoulder);
        assert!(decoded.buttons.left_stick && decoded.buttons.right_stick);
        assert!(
            decoded.buttons.m1 && decoded.buttons.m2 && decoded.buttons.m3 && decoded.buttons.m4
        );
        assert_eq!(decoded.buttons.m5_m6_unverified, [true, false]);
        assert!(decoded.buttons.home);
        assert_eq!([decoded.left_trigger, decoded.right_trigger], [0x12, 0xfe]);
        assert_eq!(decoded.gyro_raw, [100, -200, 300]);
        assert_eq!(decoded.accel_raw, [-400, 500, -600]);
    }

    #[test]
    fn dpad_valid_values_map_and_mutually_exclusive_bits_are_centered() {
        for (nibble, expected) in [
            (0x01, Dpad::Up),
            (0x03, Dpad::UpRight),
            (0x02, Dpad::Right),
            (0x06, Dpad::DownRight),
            (0x04, Dpad::Down),
            (0x0c, Dpad::DownLeft),
            (0x08, Dpad::Left),
            (0x09, Dpad::UpLeft),
            (0x00, Dpad::Centered),
            (0x05, Dpad::Centered),
            (0x07, Dpad::Centered),
            (0x0a, Dpad::Centered),
            (0x0b, Dpad::Centered),
            (0x0d, Dpad::Centered),
            (0x0e, Dpad::Centered),
            (0x0f, Dpad::Centered),
        ] {
            let mut f = frame();
            f[12] = (f[12] & 0xf0) | nibble;
            assert_eq!(decode_v2(&f).unwrap().dpad, expected, "nibble {nibble:#x}");
        }
    }

    #[test]
    fn neutral_and_stale_frames_are_safe_and_do_not_leak_state() {
        let neutral = DsDecoded::neutral();
        assert_eq!(neutral.axes_raw, [0; 4]);
        assert_eq!(neutral.dpad, Dpad::Centered);
        assert_eq!(neutral.buttons, DsButtons::default());
        assert_eq!([neutral.left_trigger, neutral.right_trigger], [0, 0]);
        assert_eq!(neutral.gyro_raw, [0; 3]);
        assert_eq!(neutral.accel_raw, [0; 3]);
        let stale = decode_v2_fresh(&frame(), false).unwrap();
        assert_eq!(stale, neutral);
        assert_eq!(
            decode_v2_fresh(&frame(), true).unwrap(),
            decode_v2(&frame()).unwrap()
        );
        assert_eq!(decode_v2_fresh(&[0u8; 4], false), None);
    }

    #[test]
    fn short_long_wrong_report_command_magic_and_ack_frames_are_rejected() {
        assert!(decode_v2(&[]).is_none());
        assert!(decode_v2(&frame()[..31]).is_none());
        assert!(decode_v2(&[frame().as_slice(), &[0]].concat()).is_none());
        for mutate in [
            (|f: &mut [u8; REPORT_BYTES]| f[0] = 0x03) as fn(&mut [u8; REPORT_BYTES]),
            |f| f[0] = 0x05,
            |f| f[1] = 0,
            |f| f[2] = 0,
            |f| f[3] = 0x01,
            |f| f[3] = 0x12,
            |f| f[3] = 0x10,
        ] {
            let mut f = frame();
            mutate(&mut f);
            assert!(decode_v2(&f).is_none());
        }
        // A 31-byte stripped report is not the accepted 32-byte raw form.
        assert!(decode_v2(&frame()[1..]).is_none());
    }
}
