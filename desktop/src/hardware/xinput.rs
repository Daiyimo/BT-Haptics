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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SlotProbe {
    pub slot: u32,
    pub online: bool,
    pub vendor: Option<u16>,
    pub product: Option<u16>,
}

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

// Read-only four-slot evidence. XInputGetCapabilitiesEx may still answer for a
// stale slot, so online state and the reported identity are recorded separately.
pub(super) fn probe_slots() -> Vec<SlotProbe> {
    (0..4)
        .map(|slot| {
            let (vendor, product) = identify(slot)
                .map(|(vendor, product)| (Some(vendor), Some(product)))
                .unwrap_or((None, None));
            SlotProbe {
                slot,
                online: read_state(slot).is_some(),
                vendor,
                product,
            }
        })
        .collect()
}
// Test input must sample the slot before checking identity. A disconnected
// slot can still report capabilities and must not shadow a connected pad.
fn single_match_for<T>(
    vendor: u16,
    pid: &str,
    mut read: impl FnMut(u32) -> Option<T>,
    mut identity: impl FnMut(u32) -> Option<(u16, u16)>,
) -> Option<T> {
    let product = u16::from_str_radix(pid, 16).ok()?;
    let mut matching = (0..4).filter_map(|slot| {
        let sample = read(slot)?;
        (identity(slot) == Some((vendor, product))).then_some(sample)
    });
    matching.next().filter(|_| matching.next().is_none())
}

fn single_match<T>(
    pid: &str,
    read: impl FnMut(u32) -> Option<T>,
    identity: impl FnMut(u32) -> Option<(u16, u16)>,
) -> Option<T> {
    single_match_for(0x20bc, pid, read, identity)
}

fn read_state(slot: u32) -> Option<XINPUT_GAMEPAD> {
    let mut state = XINPUT_STATE::default();
    (unsafe { XInputGetState(slot, &mut state) } == 0).then_some(state.Gamepad)
}

// Selection uses the same intersection as the input test page: the slot must
// report a live XInput state and the expected VID/PID identity. A stale slot
// that still answers the identity query must not shadow an online controller.
fn unique_with(
    pid: &str,
    mut read: impl FnMut(u32) -> Option<XINPUT_GAMEPAD>,
    identity: impl FnMut(u32) -> Option<(u16, u16)>,
) -> bool {
    single_match(pid, &mut read, identity).is_some()
}

pub(super) fn unique(pid: &str) -> bool {
    unique_with(pid, read_state, identify)
}

fn count_with(
    pid: &str,
    mut read: impl FnMut(u32) -> Option<XINPUT_GAMEPAD>,
    identity: impl FnMut(u32) -> Option<(u16, u16)>,
) -> usize {
    let Some(product) = u16::from_str_radix(pid, 16).ok() else {
        return 0;
    };
    let mut identity = identity;
    (0..4)
        .filter(|&slot| read(slot).is_some() && identity(slot) == Some((0x20bc, product)))
        .count()
}

#[cfg(test)]
fn count_for_with(
    vendor: u16,
    pid: &str,
    mut read: impl FnMut(u32) -> Option<XINPUT_GAMEPAD>,
    mut identity: impl FnMut(u32) -> Option<(u16, u16)>,
) -> usize {
    let Some(product) = u16::from_str_radix(pid, 16).ok() else {
        return 0;
    };
    (0..4)
        .filter(|&slot| read(slot).is_some() && identity(slot) == Some((vendor, product)))
        .count()
}

pub(super) fn count(pid: &str) -> usize {
    count_with(pid, read_state, identify)
}

pub(super) fn unique_for(vendor: u16, pid: &str) -> bool {
    single_match_for(vendor, pid, read_state, identify).is_some()
}

pub fn can_grip(device: &Value, profile: &Value) -> bool {
    if device["brand"] == "flydigi" {
        // This build does not establish which physical container owns an XInput
        // slot. The unique tuple and unique container only prove coexistence.
        // Keep the real output path closed even if a JSON field is forged.
        return super::flydigi::output_verified(device)
            && device["input"] == true
            && device["gripContinuous"] == true
            && profile["audioResponse"] == "continuous"
            && profile["grip"] == true
            && profile["audioGrip"] == true
            && profile["shoulder"] == false
            && profile["trigger"] == false
            && super::flydigi::identity_matches(device)
            && unique_for(super::flydigi::VENDOR, super::flydigi::PID);
    }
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
    let sample = if device["brand"] == "flydigi" {
        // The candidate's input flag is the read-only observation decision. Do
        // not let a later HTTP call bypass a failed MI00/PnP/slot check.
        if device["input"] != true || device["access"] != "readonly" {
            return Ok(Value::Null);
        }
        if !super::flydigi::identity_matches(device) {
            return Ok(Value::Null);
        }
        single_match_for(
            super::flydigi::VENDOR,
            super::flydigi::PID,
            read_state,
            identify,
        )
    } else {
        single_match(field(device, "pid"), read_state, identify)
    };
    Ok(sample.map_or(Value::Null, |pad| {
        let mut report = decode(field(device, "id"), pad);
        if device["brand"] == "flydigi" {
            report["source"] = json!("xinput-observation");
            report["physicalBindingVerified"] = json!(false);
            report["outputVerified"] = json!(false);
        }
        report
    }))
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
    #[test]
    fn identity_is_required_per_slot_and_stale_slots_do_not_shadow() {
        let same_pid = |slot: u32| match slot {
            0 | 1 => Some((0x20bc, 0x5173)),
            _ => None,
        };
        // Slot 0 reports identity but GetState fails (stale), slot 1 is online.
        let read = |slot: u32| (slot == 1).then_some(slot);
        assert_eq!(single_match("5173", read, same_pid), Some(1));
        // Both online with the same PID is ambiguous, never a guess.
        assert_eq!(single_match("5173", Some, same_pid), None);
        // Ordinal 108 unavailable (identity None) never guesses slot 0.
        assert_eq!(single_match("5173", Some, |_: u32| None), None);
        assert_eq!(single_match("5173", |_: u32| None::<u32>, same_pid), None);
        // A runtime slot reuse that changes identity is rejected.
        let moved = |slot: u32| match slot {
            0 => Some((0x20bc, 0x5173)),
            1 => Some((0x045e, 0x5173)),
            _ => None,
        };
        assert_eq!(single_match("5173", Some, moved), Some(0));
    }
    #[test]
    fn production_unique_uses_online_state_and_identity_intersection() {
        let identity = |slot: u32| match slot {
            0 | 1 => Some((0x20bc, 0x5173)),
            _ => None,
        };
        // Slot 0 still answers identity but GetState fails; slot 1 is online.
        let online = |slot: u32| (slot == 1).then_some(XINPUT_GAMEPAD::default());
        assert!(unique_with("5173", online, identity));
        // Both online -> ambiguous, never guess.
        let both = |slot: u32| (slot <= 1).then_some(XINPUT_GAMEPAD::default());
        assert!(!unique_with("5173", both, identity));
        // Identity query unavailable -> never guess slot 0.
        let online = |slot: u32| (slot == 0).then_some(XINPUT_GAMEPAD::default());
        assert!(!unique_with("5173", online, |_| None));
        // Slot reused by another controller identity -> rejected.
        let moved = |slot: u32| match slot {
            0 => Some((0x045e, 0x5173)),
            1 => Some((0x20bc, 0x5173)),
            _ => None,
        };
        let online = |slot: u32| (slot == 1).then_some(XINPUT_GAMEPAD::default());
        assert!(unique_with("5173", online, moved));
        let online = |slot: u32| (slot == 0).then_some(XINPUT_GAMEPAD::default());
        assert!(!unique_with("5173", online, moved));
    }
    #[test]
    fn count_distinguishes_zero_one_and_two_live_matches() {
        let identity = |slot: u32| match slot {
            0 | 1 => Some((0x20bc, 0x5191)),
            _ => None,
        };
        assert_eq!(count_with("5191", |_| None::<XINPUT_GAMEPAD>, identity), 0);
        assert_eq!(
            count_with(
                "5191",
                |slot| (slot == 1).then_some(XINPUT_GAMEPAD::default()),
                identity
            ),
            1
        );
        assert_eq!(
            count_with(
                "5191",
                |slot| (slot <= 1).then_some(XINPUT_GAMEPAD::default()),
                identity
            ),
            2
        );
        assert_eq!(
            count_with("bad", |_| Some(XINPUT_GAMEPAD::default()), identity),
            0
        );
    }
    #[test]
    fn flydigi_requires_exact_vendor_and_product_on_one_online_slot() {
        let identity = |slot: u32| match slot {
            0 => Some((0x37d7, 0x2501)),
            1 => Some((0x045e, 0x02e0)),
            2 => Some((0x37d7, 0x2502)),
            _ => Some((0x20bc, 0x2501)),
        };
        assert_eq!(single_match_for(0x37d7, "2501", Some, identity), Some(0));
        // BT alias 045E:02E0, sibling PIDs, Betong 20BC:2501 and slot 0 guesses
        // are all rejected even though one of them shares a product number.
        assert_eq!(single_match_for(0x045e, "02e0", Some, identity), Some(1));
        assert_eq!(single_match_for(0x20bc, "2501", Some, identity), Some(3));
        assert_eq!(single_match_for(0x37d7, "2502", Some, identity), Some(2));
        assert_eq!(single_match_for(0x37d7, "02e0", Some, identity), None);
        assert_eq!(
            count_for_with(
                0x37d7,
                "2501",
                |_| Some(XINPUT_GAMEPAD::default()),
                identity
            ),
            1
        );
        let both = |slot: u32| match slot {
            0 | 3 => Some((0x37d7, 0x2501)),
            _ => None,
        };
        assert_eq!(
            count_for_with(0x37d7, "2501", |_| Some(XINPUT_GAMEPAD::default()), both),
            2
        );
        assert_eq!(single_match_for(0x37d7, "2501", Some, both), None);
        assert_eq!(
            single_match_for(0x37d7, "2501", |_| None::<u32>, both),
            None
        );
    }
}
