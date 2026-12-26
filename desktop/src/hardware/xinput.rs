// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::field;
use anyhow::Result;
use serde_json::{Value, json};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Input::XboxController::*;
use windows_sys::core::w;

// XInputGetCapabilitiesEx, ordinal 108. Only accept a uniquely identified
// controller. Unknown or generic Xbox slots cannot establish physical identity.
#[repr(C)]
#[derive(Default)]
struct Identity {
    caps: XINPUT_CAPABILITIES,
    vendor: u16,
    product: u16,
    rest: [u32; 2],
}
type Identify = unsafe extern "system" fn(u32, u32, u32, *mut Identity) -> u32;

fn identify(slot: u32) -> Option<(u16, u16)> {
    let mut id = Identity::default();
    unsafe {
        // XInputGetState is statically imported from the same module.
        let dll = GetModuleHandleW(w!("xinput1_4.dll"));
        if dll.is_null() {
            return None;
        }
        let proc = GetProcAddress(dll, 108usize as *const u8)?;
        let read = std::mem::transmute::<unsafe extern "system" fn() -> isize, Identify>(proc);
        (read(1, slot, 0, &mut id) == 0).then_some((id.vendor, id.product))
    }
}
// Test input must sample the slot before checking identity. A disconnected
// slot can still report capabilities and must not shadow a connected pad.
fn single_match<T>(
    pid: &str,
    mut read: impl FnMut(u32) -> Option<T>,
    mut identity: impl FnMut(u32) -> Option<(u16, u16)>,
) -> Option<T> {
    let product = u16::from_str_radix(pid, 16).ok()?;
    let mut matching = (0..4).filter_map(|slot| {
        let sample = read(slot)?;
        (identity(slot) == Some((0x20bc, product))).then_some(sample)
    });
    matching.next().filter(|_| matching.next().is_none())
}

pub(super) fn unique(pid: &str) -> bool {
    single_match(pid, Some, identify).is_some()
}

pub fn can_grip(device: &Value, profile: &Value) -> bool {
    device["input"] == true
        && profile["grip"] == true
        && profile["audioGrip"] == true
        && profile["shoulder"] == false
        && profile["trigger"] == false
        && unique(field(device, "pid"))
}

pub fn input(device: &Value) -> Result<Value> {
    // The display scan can precede Windows' XInput binding. Recheck identity
    // here even if the cached input flag was false during that scan.
    if device["sessionAttached"] == true {
        return Ok(Value::Null);
    }
    let read = |slot| {
        let mut state = XINPUT_STATE::default();
        (unsafe { XInputGetState(slot, &mut state) } == 0).then_some(state.Gamepad)
    };
    Ok(single_match(field(device, "pid"), read, identify)
        .map_or(Value::Null, |pad| decode(field(device, "id"), pad)))
}

pub(super) fn diagram_bits(low: u16) -> u16 {
    ((low & 15) << 12) | ((low & 16) << 5) | ((low & 32) << 3) | ((low & 192) << 4)
}

fn decode(id: &str, g: XINPUT_GAMEPAD) -> Value {
    fn axis(n: i16) -> f64 {
        f64::from(n) / if n < 0 { 32768. } else { 32767. }
    }
    let bits = g.wButtons;
    let buttons = diagram_bits(bits) | (bits >> 12) | ((bits & 0x300) >> 4);
    json!({"deviceId":id,"available":true,"mask":0,"message":"XInput 已连接",
        "buttons":buttons,"axes":[axis(g.sThumbLX),-axis(g.sThumbLY),axis(g.sThumbRX),-axis(g.sThumbRY)],
        "triggers":[g.bLeftTrigger,g.bRightTrigger],"extraButtons":null})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_input_requires_one_connected_matching_slot() {
        let identify = |slot| match slot {
            0 => Some((0x045e, 0x5173)),
            1 => Some((0x20bc, 0x5174)),
            _ => Some((0x20bc, 0x5173)),
        };
        assert_eq!(single_match("5173", Some, identify), None);
        let read = |slot| (slot != 2).then_some(slot);
        assert_eq!(single_match("5173", read, identify), Some(3));
        assert_eq!(single_match("5173", read, |_| None), None);
        assert_eq!(
            single_match("5173", |slot| (slot < 2).then_some(slot), identify),
            None
        );
        assert_eq!(single_match("bad pid", Some, identify), None);
    }
    #[test]
    fn correct_identity_offsets_and_stick_polarity() {
        assert_eq!(std::mem::offset_of!(Identity, vendor), 20);
        assert_eq!(size_of::<Identity>(), 32);
        let sample = decode(
            "id",
            XINPUT_GAMEPAD {
                wButtons: 0x31d9,
                bLeftTrigger: 128,
                bRightTrigger: 255,
                sThumbLX: i16::MIN,
                sThumbLY: i16::MAX,
                sThumbRX: 0,
                sThumbRY: i16::MIN,
            },
        );
        assert_eq!(sample["buttons"], 0x9e13);
        assert_eq!(sample["axes"], json!([-1., -1., 0., 1.]));
        assert_eq!(sample["triggers"], json!([128, 255]));
    }
}
