// SPDX-License-Identifier: GPL-3.0-only
use crate::{
    Result,
    flydigi_ds::{Dpad, DsDecoded, decode_v2_fresh},
    sticks::{StickFilter, valid_sticks},
};
use serde_json::Value;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        UI::Input::XboxController::{
            XINPUT_STATE, XINPUT_VIBRATION, XInputGetState, XInputSetState,
        },
    },
    core::{PCSTR, w},
};

#[derive(Default, Clone, Copy)]
pub struct Pad {
    buttons: u16,
    pub lt: u8,
    pub rt: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum FlydigiSample {
    // Timestamp is the actual validated report arrival, not poll time.
    Frame {
        decoded: DsDecoded,
        arrived: Instant,
    },
    NoFrame,
    Stale,
    Disconnected,
}

#[allow(dead_code)]
pub trait FlydigiDsProvider {
    fn sample(&mut self) -> FlydigiSample;
}

#[allow(dead_code)]
#[derive(Default, Clone, Copy)]
pub struct DsInput {
    last: Option<(Instant, Pad)>,
    watermark: Option<Instant>,
}

#[allow(dead_code)]
impl DsInput {
    pub fn accept(&mut self, decoded: DsDecoded, arrived: Instant, now: Instant) {
        if arrived > now || self.watermark.is_some_and(|last| arrived <= last) {
            return;
        }
        self.watermark = Some(arrived);
        self.last = Some((arrived, Pad::from_ds(decoded)));
    }
    pub fn disconnect(&mut self, now: Instant) {
        // No report captured prior to the disconnect may revive the virtual
        // controller, even if the producer formerly queued it.
        self.watermark = Some(self.watermark.map_or(now, |old| old.max(now)));
        self.last = None;
    }
    pub fn sample(&self, now: Instant, stale_after: Duration) -> Pad {
        let limit = stale_after.min(Duration::from_millis(120));
        self.last
            .filter(|(at, _)| {
                now.checked_duration_since(*at)
                    .is_some_and(|age| age < limit)
            })
            .map_or_else(Pad::default, |(_, pad)| pad)
    }
    pub fn poll(
        &mut self,
        provider: &mut impl FlydigiDsProvider,
        now: Instant,
        stale_after: Duration,
    ) -> Pad {
        match provider.sample() {
            FlydigiSample::Frame { decoded, arrived } => self.accept(decoded, arrived, now),
            FlydigiSample::NoFrame => (),
            FlydigiSample::Stale | FlydigiSample::Disconnected => self.disconnect(now),
        }
        self.sample(now, stale_after)
    }
}

type GetIdentity = unsafe extern "system" fn(u32, u32, u32, *mut [u32; 8]) -> u32;
pub struct Controller {
    dll: HMODULE,
    identity: GetIdentity,
    pid: u16,
}
impl Controller {
    pub fn open(pid: u16) -> Result<Self> {
        let dll =
            unsafe { LoadLibraryExW(w!("xinput1_4.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)? };
        // XInputGetCapabilitiesEx, as in engine/src/win/xinput.rs.
        let Some(ordinal) = (unsafe { GetProcAddress(dll, PCSTR(108usize as *const u8)) }) else {
            let _ = unsafe { FreeLibrary(dll) };
            return Err("XInput controller identity is unavailable".into());
        };
        let identity = unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetIdentity>(ordinal)
        };
        Ok(Self { dll, identity, pid })
    }
    fn identity_of(&self, slot: u32) -> Option<(u16, u16)> {
        let mut identity = [0; 8];
        if unsafe { (self.identity)(1, slot, 0, &mut identity) } != 0 {
            return None;
        }
        let packed = identity[5];
        Some(((packed & 0xffff) as u16, (packed >> 16) as u16))
    }
    fn sample(&self, slot: u32) -> Option<XINPUT_STATE> {
        let mut state = XINPUT_STATE::default();
        (unsafe { XInputGetState(slot, &mut state) } == 0).then_some(state)
    }
    pub fn matches(&self, slot: u32) -> bool {
        self.identity_of(slot) == Some((0x20bc, self.pid)) && self.sample(slot).is_some()
    }
    fn selected(&self) -> Result<(u32, XINPUT_STATE)> {
        unique_slot(
            self.pid,
            |slot| self.identity_of(slot),
            |slot| self.sample(slot),
        )
    }
    pub fn unique(&self) -> Result<u32> {
        self.selected().map(|(slot, _)| slot)
    }
    pub fn read(&self, slot: u32) -> Result<Pad> {
        let (selected, state) = self.selected()?;
        if selected != slot {
            return Err("Selected XInput controller disconnected or ambiguous.".into());
        }
        let p = state.Gamepad;
        Ok(Pad {
            buttons: p.wButtons.0,
            lt: p.bLeftTrigger,
            rt: p.bRightTrigger,
            lx: p.sThumbLX,
            ly: p.sThumbLY,
            rx: p.sThumbRX,
            ry: p.sThumbRY,
        })
    }
    pub fn write(&self, slot: u32, [left, right]: [u16; 2]) -> Result<()> {
        let levels = XINPUT_VIBRATION {
            wLeftMotorSpeed: left,
            wRightMotorSpeed: right,
        };
        if !self.matches(slot) || unsafe { XInputSetState(slot, &levels) } != 0 {
            return Err("XInput grip output failed.".into());
        }
        Ok(())
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.dll) };
    }
}

fn unique_slot<T>(
    pid: u16,
    mut identity: impl FnMut(u32) -> Option<(u16, u16)>,
    mut sample: impl FnMut(u32) -> Option<T>,
) -> Result<(u32, T)> {
    let mut slots = (0..4)
        .filter(|&slot| identity(slot) == Some((0x20bc, pid)))
        .filter_map(|slot| sample(slot).map(|state| (slot, state)));
    let first = slots
        .next()
        .ok_or("No supported Kunpeng XInput controller matches the selected PID.")?;
    if slots.next().is_some() {
        return Err("Multiple Kunpeng XInput controllers match the selected PID.".into());
    }
    Ok(first)
}

pub type Report = [u8; 33];
impl Pad {
    #[allow(dead_code)]
    pub fn from_ds(decoded: DsDecoded) -> Self {
        let b = decoded.buttons;
        let mut buttons = 0u16;
        for (pressed, bit) in [
            (b.a, 0x1000u16),
            (b.b, 0x2000),
            (b.x, 0x4000),
            (b.y, 0x8000),
            (b.view, 0x0020),
            (b.menu, 0x0010),
            (b.left_shoulder, 0x0100),
            (b.right_shoulder, 0x0200),
            (b.left_stick, 0x0040),
            (b.right_stick, 0x0080),
        ] {
            if pressed {
                buttons |= bit;
            }
        }
        buttons |= match decoded.dpad {
            Dpad::Up => 0x0001,
            Dpad::UpRight => 0x0001 | 0x0008,
            Dpad::Right => 0x0008,
            Dpad::DownRight => 0x0002 | 0x0008,
            Dpad::Down => 0x0002,
            Dpad::DownLeft => 0x0002 | 0x0004,
            Dpad::Left => 0x0004,
            Dpad::UpLeft => 0x0001 | 0x0004,
            Dpad::Centered => 0,
        };
        let clamp = |v: i32| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let axes = decoded.xinput_axes();
        Self {
            buttons,
            lt: decoded.left_trigger,
            rt: decoded.right_trigger,
            lx: clamp(axes[0]),
            ly: clamp(axes[1]),
            rx: clamp(axes[2]),
            ry: clamp(axes[3]),
        }
    }
    #[allow(dead_code)]
    pub fn from_ds_v2(frame: &[u8], fresh: bool) -> Option<Self> {
        decode_v2_fresh(frame, fresh).map(Self::from_ds)
    }
    pub fn signature(&self) -> (u16, u8, u8) {
        (self.buttons, self.lt, self.rt)
    }
    // ASB14 input report. Keep the raw right stick
    // for touch coordinates even when the filtered stick is centered.
    pub fn report(self) -> Report {
        let mut frame = [0; 33];
        let axis = |n: i16| ((32768 + i32::from(n)) >> 8) as u8;
        let invert = |n: i16| ((32768 - i32::from(n)) >> 8).min(255) as u8;
        frame[..7].copy_from_slice(&[
            axis(self.lx),
            invert(self.ly),
            axis(self.rx),
            invert(self.ry),
            self.lt,
            self.rt,
            (self.buttons & 15) as u8,
        ]);
        let mut keys = self.buttons & 0x300;
        for (from, to) in [
            (14, 4),
            (12, 5),
            (13, 6),
            (15, 7),
            (5, 12),
            (4, 13),
            (6, 14),
            (7, 15),
        ] {
            keys |= ((self.buttons >> from) & 1) << to;
        }
        keys |= (u16::from(self.lt > 30) << 10) | (u16::from(self.rt > 30) << 11);
        frame[7..9].copy_from_slice(&keys.to_le_bytes());
        frame[32] = 0xc0;
        frame
    }
    fn gesture(self) -> bool {
        self.buttons & 0x20 != 0
            && (self.buttons & 0x80 != 0
                || self.rx.unsigned_abs().max(self.ry.unsigned_abs()) >= 5000)
    }
}

pub struct Mapper {
    left: StickFilter,
    right: StickFilter,
}
impl Mapper {
    pub fn new(json: Option<&str>) -> Result<Self> {
        // Legacy sessions used PascalCase. The settings API uses camelCase.
        fn camel(v: Value) -> Value {
            match v {
                Value::Object(obj) => Value::Object(
                    obj.into_iter()
                        .map(|(mut k, v)| {
                            if let Some(first) = k.get_mut(..1) {
                                first.make_ascii_lowercase()
                            }
                            (k, camel(v))
                        })
                        .collect(),
                ),
                _ => v,
            }
        }
        let cfg = if let Some(text) = json {
            let cfg = camel(serde_json::from_str(text)?);
            if cfg.is_null() {
                return Err("Missing stick settings.".into());
            }
            // JSON records must have named fields. serde also supports
            // positional struct arrays, which are outside the bridge contract.
            if !cfg.is_object()
                || ["right", "lt", "rt"]
                    .iter()
                    .any(|key| !cfg[*key].is_null() && !cfg[*key].is_object())
                || !valid_sticks(&cfg)
            {
                return Err("Invalid stick settings.".into());
            }
            cfg
        } else {
            Value::Null
        };
        let right = if cfg["right"].is_null() {
            &cfg
        } else {
            &cfg["right"]
        };
        Ok(Self {
            left: StickFilter::new(&cfg),
            right: StickFilter::new(right),
        })
    }
    pub fn map(&mut self, raw: Pad, seconds: f64, touch: bool) -> Report {
        let mut p = raw;
        (p.lx, p.ly) = self.left.apply(raw.lx, raw.ly, seconds);
        (p.lt, p.rt) = self.left.triggers(raw.lt, raw.rt);
        let gesture = touch && raw.gesture();
        let (rx, ry) = if gesture { (0, 0) } else { (raw.rx, raw.ry) };
        (p.rx, p.ry) = self.right.apply(rx, ry, seconds);
        let mut frame = p.report();
        if gesture {
            frame[2..4].fill(128);
            frame[8] &= 0x6f;
            if raw.buttons & 0x80 != 0 {
                frame[7] |= 2
            }
            let x = ((i32::from(raw.rx) + 32768) * 1920 / 65536) as u16;
            let y = ((32767 - i32::from(raw.ry)) * 1080 / 65536) as u16;
            frame[9..11].copy_from_slice(&x.to_le_bytes());
            frame[11..13].copy_from_slice(&y.to_le_bytes());
            frame[13] = 1;
        }
        frame
    }
}

#[test]
fn stick_options_require_named_records() {
    for json in [
        r#"[true]"#,
        r#"{"enabled":true,"right":[true]}"#,
        r#"{"Enabled":true,"Lt":[5,90,"linear"]}"#,
        r#"{"enabled":true,"rt":[]}"#,
        "null",
    ] {
        assert!(Mapper::new(Some(json)).is_err(), "{json}");
    }
}

pub fn self_test() -> Result<()> {
    let mut disabled = Mapper::new(None)?;
    let neutral = Pad::default().report();
    assert_eq!(neutral[..4], [128; 4]);
    assert_eq!(neutral[4..32], [0; 28]);
    assert_eq!(neutral[32], 0xc0);
    let edge = Pad {
        buttons: 0x1009,
        lx: i16::MIN,
        ly: i16::MAX,
        lt: 31,
        rt: 30,
        ..Pad::default()
    };
    assert_eq!(edge.report()[..9], [0, 0, 128, 128, 31, 30, 9, 32, 4]);
    let mut seed = 431u32;
    let mut axis = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as i16
    };
    for lt in 0..=255 {
        let p = Pad {
            buttons: axis() as u16,
            lx: axis(),
            ly: axis(),
            rx: axis(),
            ry: axis(),
            lt,
            rt: 255 - lt,
        };
        assert_eq!(disabled.map(p, 0.004, false), p.report());
    }
    let mut split = Mapper::new(Some(
        r#"{"Enabled":true,"ScaleX":50,"Right":{"Enabled":true,"ScaleX":25},"Lt":{"Inner":30},"Rt":{"Limit":50}}"#,
    ))?;
    let raw = Pad {
        lx: i16::MAX,
        rx: i16::MAX,
        lt: 70,
        rt: 255,
        ..Pad::default()
    };
    let frame = split.map(raw, 0.004, false);
    assert_eq!(frame[..6], [192, 128, 160, 128, 0, 128]);
    assert_eq!(frame[8] & 12, 8);
    let mut filtered = Mapper::new(Some(r#"{"enabled":true,"limit":50}"#))?;
    for mapper in [&mut split, &mut filtered, &mut disabled] {
        let p = Pad {
            buttons: 0xa0,
            rx: i16::MAX,
            ry: i16::MIN,
            ..Pad::default()
        };
        let frame = mapper.map(p, 0.004, true);
        assert_eq!(frame[2..4], [128, 128]);
        assert_eq!(frame[7..14], [2, 0, 127, 7, 55, 4, 1]);
    }
    assert_eq!(filtered.map(raw, 0.004, false)[0], 192);
    let p = Pad {
        buttons: 0x1009,
        lx: i16::MIN,
        ly: i16::MAX,
        lt: 128,
        ..Pad::default()
    };
    assert_eq!(p.report()[..9], [0, 0, 128, 128, 128, 0, 9, 32, 4]);
    assert!(Mapper::new(Some(r#"{"enabled":true,"inner":41}"#)).is_err());
    Ok(())
}

#[cfg(test)]
mod flydigi_ds_tests {
    use super::*;

    fn frame(
        raw12: u8,
        raw13: u8,
        raw14: u8,
        raw15: u8,
        lt: u8,
        rt: u8,
        axes: [i16; 4],
    ) -> [u8; 32] {
        let mut frame = [0u8; 32];
        frame[..4].copy_from_slice(&[0x04, 0x5a, 0xa5, 0xef]);
        for (i, value) in axes.into_iter().enumerate() {
            let offset = 4 + i * 2;
            frame[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        frame[12] = raw12;
        frame[13] = raw13;
        frame[14] = raw14;
        frame[15] = raw15;
        frame[16] = lt;
        frame[17] = rt;
        frame
    }

    struct MockProvider(FlydigiSample);
    impl FlydigiDsProvider for MockProvider {
        fn sample(&mut self) -> FlydigiSample {
            self.0
        }
    }

    #[test]
    fn standard_flydigi_buttons_axes_and_independent_triggers_map_to_asb() {
        let decoded = crate::flydigi_ds::decode_v2(&frame(
            0x10 | 0x20 | 0x40 | 0x80 | 0x03,
            0x01 | 0x02 | 0x04 | 0x08 | 0x40 | 0x80,
            0x04 | 0x08 | 0x10 | 0x20 | 0x40 | 0x80,
            0x08,
            17,
            201,
            [i16::MIN, i16::MIN, i16::MAX, i16::MIN],
        ))
        .unwrap();
        let pad = Pad::from_ds(decoded);
        let report = pad.report();
        assert_eq!((report[4], report[5]), (17, 201));
        assert_eq!(report[6] & 0x0f, 0x09, "UpRight dpad");
        assert_eq!(report[32], 0xc0);
        assert!(pad.buttons & 0x1000 != 0 && pad.buttons & 0x2000 != 0);
        assert!(pad.buttons & 0x4000 != 0 && pad.buttons & 0x8000 != 0);
        assert!(pad.buttons & 0x0020 != 0 && pad.buttons & 0x0010 != 0);
        assert!(pad.buttons & 0x0100 != 0 && pad.buttons & 0x0200 != 0);
        assert!(pad.buttons & 0x0040 != 0 && pad.buttons & 0x0080 != 0);
        // M1-M4, M5/M6, Home and touch/gyro are not synthesized as PS input.
        assert_eq!(pad.buttons & 0x0c00, 0);
        assert_eq!(pad.buttons & 0x00f0, 0x00f0);
        assert_eq!(
            (pad.lx, pad.ly, pad.rx, pad.ry),
            (i16::MIN, i16::MAX, i16::MAX, i16::MAX)
        );
    }

    fn asb_oracle() -> Report {
        // Literal ASB neutral bytes, not Pad::report() or another mapping
        // under test. All nonstandard/touch/motion bytes stay zero.
        let mut expected = [0; 33];
        expected[..4].copy_from_slice(&[128, 128, 128, 128]);
        expected[32] = 0xc0;
        expected
    }

    #[test]
    fn ef_one_hot_standard_keys_and_all_dpad_states_have_exact_asb_oracles() {
        // SDL V2 offsets include the report ID in our 32-byte EF frame.
        // Verify each raw bit independently: the previous all-keys fixture
        // could not distinguish two keys that were accidentally swapped.
        for offset in 12..=15 {
            for bit in 0..8 {
                let raw_bit = 1u8 << bit;
                let mut raw = frame(0, 0, 0, 0, 0, 0, [0; 4]);
                raw[offset] = raw_bit;
                let mut expected = asb_oracle();
                match (offset, raw_bit) {
                    (12, 0x01) => expected[6] = 0x01, // Up
                    (12, 0x02) => expected[6] = 0x08, // Right
                    (12, 0x04) => expected[6] = 0x02, // Down
                    (12, 0x08) => expected[6] = 0x04, // Left
                    (12, 0x10) => expected[7] = 0x20, // A / Cross
                    (12, 0x20) => expected[7] = 0x40, // B / Circle
                    (12, 0x40) => expected[8] = 0x10, // View / Create
                    (12, 0x80) => expected[7] = 0x10, // X / Square
                    (13, 0x01) => expected[7] = 0x80, // Y / Triangle
                    (13, 0x02) => expected[8] = 0x20, // Menu / Options
                    (13, 0x04) => expected[8] = 0x01, // LB / L1
                    (13, 0x08) => expected[8] = 0x02, // RB / R1
                    (13, 0x40) => expected[8] = 0x40, // L3
                    (13, 0x80) => expected[8] = 0x80, // R3
                    _ => (), // M/extra/Home/unknown do not become PS inputs
                }
                assert_eq!(
                    Pad::from_ds_v2(&raw, true).unwrap().report(),
                    expected,
                    "EF byte {offset} bit {bit}"
                );
                assert_eq!(
                    Pad::from_ds_v2(&raw, false).unwrap().report(),
                    asb_oracle(),
                    "stale EF byte {offset} bit {bit}"
                );
            }
        }
        // Eight valid directions, neutral, and every contradictory nibble.
        let dpad_oracle = [0, 1, 8, 9, 2, 0, 10, 0, 4, 5, 0, 0, 6, 0, 0, 0];
        for (nibble, expected_dpad) in dpad_oracle.into_iter().enumerate() {
            // A must survive even a malformed/contradictory D-pad nibble.
            let raw = frame(0x10 | nibble as u8, 0, 0, 0, 0, 0, [0; 4]);
            let mut expected = asb_oracle();
            expected[6] = expected_dpad;
            expected[7] = 0x20;
            assert_eq!(Pad::from_ds_v2(&raw, true).unwrap().report(), expected);
        }
    }

    #[test]
    fn ef_each_axis_sign_quantization_and_independent_triggers_have_exact_asb_oracles() {
        // EF axes are signed LE; ASB neutral is 128, X right and Y down
        // increase. The XInput-derived Y inversion must cancel exactly
        // once in Pad::report(), including i16::MIN and small negatives.
        let axis_oracle = [
            (i16::MIN, 0),
            (-32767, 0),
            (-16384, 64),
            (-256, 127),
            (-1, 127),
            (0, 128),
            (1, 128),
            (255, 128),
            (256, 129),
            (16384, 192),
            (i16::MAX, 255),
        ];
        for axis in 0..4 {
            for (raw_value, asb_value) in axis_oracle {
                let mut axes = [0; 4];
                axes[axis] = raw_value;
                let raw = frame(0, 0, 0, 0, 0, 0, axes);
                let mut expected = asb_oracle();
                expected[axis] = asb_value;
                assert_eq!(
                    Pad::from_ds_v2(&raw, true).unwrap().report(),
                    expected,
                    "EF axis {axis}, value {raw_value}"
                );
            }
        }
        // Independent analog values, each possible 0..255; digital trigger
        // flags are distinct and change only above the existing ASB threshold.
        for trigger in 0..=1 {
            for level in 0..=255u8 {
                let (lt, rt) = if trigger == 0 { (level, 0) } else { (0, level) };
                let raw = frame(0, 0, 0, 0, lt, rt, [0; 4]);
                let mut expected = asb_oracle();
                expected[4 + trigger] = level;
                if level > 30 {
                    expected[8] = if trigger == 0 { 0x04 } else { 0x08 };
                }
                assert_eq!(Pad::from_ds_v2(&raw, true).unwrap().report(), expected);
            }
        }
        // Mixed axes, unequal triggers, and extras cannot bleed between
        // standard channels or create touch/motion/PS input.
        let mut raw = frame(
            0,
            0,
            0xff,
            0xff,
            31,
            230,
            [i16::MIN, -16384, 16384, i16::MAX],
        );
        raw[18..30].fill(0xff);
        let mut expected = asb_oracle();
        expected[..6].copy_from_slice(&[0, 64, 192, 255, 31, 230]);
        expected[8] = 0x0c;
        assert_eq!(Pad::from_ds_v2(&raw, true).unwrap().report(), expected);
    }

    #[test]
    fn m_keys_home_and_unknown_extras_are_not_mapped_to_ps_buttons() {
        let decoded = crate::flydigi_ds::decode_v2(&frame(
            0,
            0,
            0x04 | 0x08 | 0x10 | 0x20 | 0x40 | 0x80,
            0x08,
            0,
            0,
            [0; 4],
        ))
        .unwrap();
        let pad = Pad::from_ds(decoded);
        assert_eq!(pad.buttons, 0);
        assert_eq!(pad.report()[6..9], [0, 0, 0]);
    }

    #[test]
    fn provider_stale_and_disconnect_return_neutral_asb_report() {
        let decoded =
            crate::flydigi_ds::decode_v2(&frame(0x10, 0, 0, 0, 12, 13, [1000, 2000, 3000, 4000]))
                .unwrap();
        let now = Instant::now();
        let stale = Duration::from_millis(100);
        let mut input = DsInput::default();
        let mut provider = MockProvider(FlydigiSample::Frame {
            decoded,
            arrived: now,
        });
        let active = input.poll(&mut provider, now, stale);
        assert_ne!(active.report(), Pad::default().report());
        // Repeated cached report does not extend its original arrival time.
        let held = input.poll(&mut provider, now + Duration::from_millis(50), stale);
        assert_eq!(held.report(), active.report());
        let neutral = input.poll(&mut provider, now + Duration::from_millis(101), stale);
        assert_eq!(neutral.report(), Pad::default().report());
        let newer = now + Duration::from_millis(102);
        provider.0 = FlydigiSample::Frame {
            decoded,
            arrived: newer,
        };
        assert_ne!(
            input.poll(&mut provider, newer, stale).report(),
            Pad::default().report()
        );
        provider.0 = FlydigiSample::Disconnected;
        assert_eq!(
            input.poll(&mut provider, newer, stale).report(),
            Pad::default().report()
        );
        provider.0 = FlydigiSample::Frame {
            decoded,
            arrived: newer,
        };
        assert_eq!(
            input
                .poll(&mut provider, newer + Duration::from_millis(1), stale)
                .report(),
            Pad::default().report()
        );
        provider.0 = FlydigiSample::Frame {
            decoded,
            arrived: newer + Duration::from_secs(1),
        };
        assert_eq!(
            input
                .poll(&mut provider, newer + Duration::from_millis(1), stale)
                .report(),
            Pad::default().report()
        );
        assert!(
            Pad::from_ds_v2(&frame(0, 0, 0, 0, 0, 0, [0; 4]), false)
                .unwrap()
                .report()
                == Pad::default().report()
        );
        assert!(Pad::from_ds_v2(&[0u8; 4], true).is_none());
    }
}
#[test]
fn mapped_input() {
    self_test().unwrap()
}

#[test]
fn unique_slot_uses_online_state_and_identity_intersection() {
    let mut reads = Vec::new();
    let identity = |slot| match slot {
        0 | 1 => Some((0x20bc, 0x5173)),
        2 => Some((0x045e, 0x5173)),
        _ => None,
    };
    let selected = unique_slot(0x5173, identity, |slot| {
        reads.push(slot);
        // Slot 0 has a stale identity. Return the live sample from slot 1.
        (slot != 0).then_some(42)
    });
    assert_eq!(selected.unwrap(), (1, 42));
    assert_eq!(reads, [0, 1]);
    assert!(unique_slot(0x5173, identity, |slot| (slot <= 1).then_some(42)).is_err());
    assert!(unique_slot(0x5173, identity, |_| None::<u32>).is_err());
}

#[test]
fn menu_and_faces_roundtrip() {
    let mut mapper = Mapper::new(None).unwrap();
    let mut frame = |buttons: u16, lt: u8, rt: u8, rx: i16, ry: i16, touch: bool| {
        let raw = Pad {
            buttons,
            lt,
            rt,
            rx,
            ry,
            ..Pad::default()
        };
        mapper.map(raw, 0.004, touch)
    };
    let keys = |f: &Report| u16::from_le_bytes([f[7], f[8]]);
    for (buttons, expected, byte7, byte8) in [
        (0x0010u16, 0x2000u16, 0x00u8, 0x20u8),
        (0x0020, 0x1000, 0x00, 0x10),
        (0x1000, 0x0020, 0x20, 0x00),
        (0x2000, 0x0040, 0x40, 0x00),
        (0x4000, 0x0010, 0x10, 0x00),
        (0x8000, 0x0080, 0x80, 0x00),
    ] {
        let pressed = frame(buttons, 0, 0, 0, 0, false);
        assert_eq!(
            (keys(&pressed), pressed[7], pressed[8]),
            (expected, byte7, byte8),
            "{buttons:04X}"
        );
        let held = frame(buttons, 0, 0, 0, 0, false);
        assert_eq!(keys(&held), expected);
        let released = frame(0, 0, 0, 0, 0, false);
        assert_eq!(keys(&released), 0);
        assert_eq!(released, Pad::default().report());
    }
    // Touch gesture consumes Create and R3 only; Options and faces survive.
    let on = frame(0x00A0, 0, 0, 0, 0, true);
    assert_eq!(keys(&on), 0x0002);
    assert_eq!(on[13], 1);
    let off = frame(0x00A0, 0, 0, 0, 0, false);
    assert_eq!(keys(&off), 0x9000);
    assert_eq!(off[13], 0);
    assert_eq!(keys(&frame(0x00B0, 0, 0, 0, 0, true)), 0x2002);
    let start = frame(0x0010, 0, 0, 0, 0, true);
    assert_eq!(keys(&start), 0x2000);
    assert_eq!(start[13], 0);
    // Back + right stick threshold 4999 / 5000 / 5001.
    let below = frame(0x0020, 0, 0, 4999, 0, true);
    assert_eq!((keys(&below), below[13]), (0x1000, 0));
    let at = frame(0x0020, 0, 0, 5000, 0, true);
    assert_eq!((keys(&at), at[13]), (0, 1));
    let above = frame(0x0020, 0, 0, -5001, 0, true);
    assert_eq!((keys(&above), above[13]), (0, 1));
    // R3 alone and Start with a stick are not touch gestures.
    assert_eq!(keys(&frame(0x0080, 0, 0, 0, 0, true)), 0x8000);
    assert_eq!(keys(&frame(0x0010, 0, 0, i16::MAX, i16::MIN, true)), 0x2000);
    // LT / RT digital threshold at 30 / 31.
    assert_eq!(keys(&frame(0, 30, 0, 0, 0, false)), 0);
    assert_eq!(keys(&frame(0, 31, 0, 0, 0, false)), 1 << 10);
    assert_eq!(keys(&frame(0, 0, 30, 0, 0, false)), 0);
    assert_eq!(keys(&frame(0, 0, 31, 0, 0, false)), 1 << 11);
    // Multi-key combinations.
    let all = frame(0xF010, 0, 0, 0, 0, false);
    assert_eq!((keys(&all), all[6]), (0x20F0, 0));
    let full = frame(0xFFFF, 255, 255, i16::MAX, i16::MIN, false);
    assert_eq!((keys(&full), full[6]), (0xFFF0, 15));
    // Diagonal stick direction.
    let diagonal = Pad {
        lx: 16384,
        ly: 16384,
        ..Pad::default()
    }
    .report();
    assert_eq!(&diagonal[..2], &[192, 64]);
    // Disconnect / neutral frame.
    let neutral = Pad::default().report();
    assert_eq!(&neutral[..4], &[128; 4]);
    assert_eq!(&neutral[4..32], &[0; 28]);
    assert_eq!(neutral[32], 0xc0);
}
