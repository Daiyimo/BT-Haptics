// SPDX-License-Identifier: GPL-3.0-only
use crate::{
    Result,
    sticks::{StickFilter, valid_sticks},
};
use serde_json::Value;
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
