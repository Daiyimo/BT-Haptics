// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::mem::transmute;

use windows::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    UI::Input::XboxController::{XINPUT_STATE, XINPUT_VIBRATION, XInputGetState, XInputSetState},
};
use windows::core::{PCSTR, w};

use super::Result;

const BEITONG_VENDOR_ID: u16 = 0x20bc;
type GetIdentity = unsafe extern "system" fn(u32, u32, u32, *mut Identity) -> u32;

#[repr(C, align(4))]
struct Identity([u8; 32]);

pub struct Motors {
    controller: Controller,
    output: Output,
}

struct Controller {
    library: HMODULE,
    identity: GetIdentity,
    vendor: u16,
    product: u16,
}

impl Controller {
    fn matches(&self, slot: u32) -> bool {
        self.sample(slot).is_some()
    }

    fn sample(&self, slot: u32) -> Option<XINPUT_STATE> {
        let mut identity = Identity([0; 32]);
        let success = unsafe { (self.identity)(1, slot, 0, &mut identity) } == 0;
        let vendor = u16::from_le_bytes([identity.0[20], identity.0[21]]);
        let product = u16::from_le_bytes([identity.0[22], identity.0[23]]);
        if !success || vendor != self.vendor || product != self.product {
            return None;
        }
        let mut state = XINPUT_STATE::default();
        (unsafe { XInputGetState(slot, &mut state) } == 0).then_some(state)
    }
}

#[derive(Default)]
struct Output {
    active_slot: Option<u32>,
    last: [u16; 2],
    successful_writes: u64,
}

impl Motors {
    pub fn open(product: u16) -> Result<Self> {
        Ok(Self {
            controller: Controller::open(BEITONG_VENDOR_ID, product)?,
            output: Output::default(),
        })
    }

    pub fn drive(&mut self, levels: Option<[u16; 2]>) -> Result<bool> {
        self.output
            .drive(levels, |slot| self.controller.matches(slot), write)
    }

    pub fn silence(&mut self) -> Result<()> {
        self.output
            .silence(|slot| self.controller.matches(slot), write)
    }

    pub fn take_successful_writes(&mut self) -> u64 {
        std::mem::take(&mut self.output.successful_writes)
    }

    pub fn read_buttons(&self) -> Option<(u16, [u8; 2])> {
        let mut slots = (0..4).filter_map(|slot| self.controller.sample(slot));
        let state = slots.next().filter(|_| slots.next().is_none())?;
        Some((
            state.Gamepad.wButtons.0,
            [state.Gamepad.bLeftTrigger, state.Gamepad.bRightTrigger],
        ))
    }
}

impl Controller {
    fn open(vendor: u16, product: u16) -> Result<Self> {
        let library =
            unsafe { LoadLibraryExW(w!("xinput1_4.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)? };
        // XInputGetCapabilitiesEx uses ordinal 108 in the Windows XInput 1.4 DLL.
        let Some(identity) = (unsafe { GetProcAddress(library, PCSTR(108_usize as *const u8)) })
        else {
            let _ = unsafe { FreeLibrary(library) };
            return Err("XInput controller identity is unavailable".into());
        };
        let identity =
            unsafe { transmute::<unsafe extern "system" fn() -> isize, GetIdentity>(identity) };
        Ok(Self {
            library,
            identity,
            vendor,
            product,
        })
    }
}

impl Output {
    fn drive(
        &mut self,
        levels: Option<[u16; 2]>,
        matches: impl Fn(u32) -> bool,
        mut write: impl FnMut(u32, [u16; 2]) -> bool,
    ) -> Result<bool> {
        let mut matching = (0..4).filter(|&slot| matches(slot));
        let slot = matching.next().filter(|_| matching.next().is_none());
        if self.active_slot != slot || levels.is_none() {
            self.silence(&matches, &mut write)?;
        }
        if let (Some(slot), Some(levels)) = (slot, levels) {
            if self.active_slot != Some(slot) || self.last != levels {
                // Re-verify the online identity right before writing so a slot
                // reused by another controller can never receive this output.
                if !matches(slot) || !write(slot, levels) {
                    // A failed reduction can leave the last, stronger vibration latched.
                    self.silence(&matches, &mut write)?;
                    return Ok(false);
                }
                self.successful_writes = self.successful_writes.saturating_add(1);
            }
            self.active_slot = Some(slot);
            self.last = levels;
        }
        Ok(slot.is_some())
    }

    fn silence(
        &mut self,
        matches: impl Fn(u32) -> bool,
        mut write: impl FnMut(u32, [u16; 2]) -> bool,
    ) -> Result<()> {
        if let Some(slot) = self.active_slot {
            if self.last != [0; 2] {
                if !try_clear(|| matches(slot), || write(slot, [0; 2])) {
                    println!("XINPUT_CLEAR_UNCONFIRMED");
                    // Keep the slot while the device is still present so Drop can retry.
                    // Only forget it after its identity disappears.
                    let still_present = matches(slot);
                    clear_unconfirmed(&mut self.active_slot, &mut self.last, still_present);
                    return Err("XINPUT_CLEAR_UNCONFIRMED".into());
                }
                self.successful_writes = self.successful_writes.saturating_add(1);
            }
            self.active_slot = None;
        }
        self.last = [0; 2];
        Ok(())
    }
}

impl Drop for Motors {
    fn drop(&mut self) {
        let _ = self.silence();
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.library) };
    }
}

fn write(slot: u32, levels: [u16; 2]) -> bool {
    let motors = XINPUT_VIBRATION {
        wLeftMotorSpeed: levels[0],
        wRightMotorSpeed: levels[1],
    };
    unsafe { XInputSetState(slot, &motors) == 0 }
}

fn try_clear(mut matches: impl FnMut() -> bool, mut clear: impl FnMut() -> bool) -> bool {
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if !matches() {
            break;
        }
        if clear() {
            return true;
        }
    }
    false
}

fn clear_unconfirmed(active_slot: &mut Option<u32>, last: &mut [u16; 2], still_present: bool) {
    if !still_present {
        *active_slot = None;
        *last = [0; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::{Output, clear_unconfirmed, try_clear};
    use std::cell::Cell;

    #[test]
    fn failed_nonzero_update_clears_previous_output_or_reports_failure() {
        for can_clear in [true, false] {
            let mut output = Output::default();
            let matches = |slot| slot == 2;
            assert!(
                output
                    .drive(Some([50000, 0]), matches, |_, _| true)
                    .unwrap()
            );
            let mut writes = Vec::new();
            let result = output.drive(Some([0, 10]), matches, |slot, levels| {
                assert_eq!(slot, 2);
                writes.push(levels);
                can_clear && levels == [0; 2]
            });
            assert_eq!(writes[0], [0, 10]);
            assert_eq!(writes[1..], vec![[0; 2]; if can_clear { 1 } else { 3 }]);
            if can_clear {
                assert!(!result.unwrap());
                assert_eq!(output.active_slot, None);
            } else {
                assert_eq!(result.unwrap_err().to_string(), "XINPUT_CLEAR_UNCONFIRMED");
                assert_eq!(output.active_slot, Some(2));
                assert_eq!(output.last, [50000, 0]);
            }
        }
    }

    #[test]
    fn retry_clear_with_identity_check_and_limit() {
        let mut attempts = 0;
        assert!(try_clear(
            || true,
            || {
                attempts += 1;
                attempts == 2
            }
        ));
        let mut identities = [true, false].into_iter();
        attempts = 0;
        assert!(!try_clear(
            || identities.next().unwrap(),
            || {
                attempts += 1;
                false
            }
        ));
        assert_eq!(attempts, 1);
        attempts = 0;
        assert!(!try_clear(
            || true,
            || {
                attempts += 1;
                false
            }
        ));
        assert_eq!(attempts, 3);
    }

    #[test]
    fn unconfirmed_clear_keeps_slot_until_identity_disappears() {
        let mut slot = Some(2);
        let mut last = [120, 0];
        clear_unconfirmed(&mut slot, &mut last, true);
        assert_eq!(slot, Some(2));
        assert_eq!(last, [120, 0]);
        clear_unconfirmed(&mut slot, &mut last, false);
        assert_eq!(slot, None);
        assert_eq!(last, [0, 0]);
    }
    #[test]
    fn stale_slot_is_ignored_and_identity_is_rechecked_before_write() {
        // Slot 0 still reports identity but is offline; only slot 1 is usable.
        let mut output = Output::default();
        let mut writes = Vec::new();
        let online = |slot| slot == 1;
        let identity = |slot| slot <= 1;
        let matches = |slot| online(slot) && identity(slot);
        assert!(
            output
                .drive(Some([100, 200]), matches, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap()
        );
        assert_eq!(writes, vec![(1, [100, 200])]);
        // Both slots online -> ambiguous, never write.
        let mut output = Output::default();
        let mut wrote = false;
        assert!(
            !output
                .drive(
                    Some([1, 2]),
                    |slot| slot <= 1,
                    |_, _| {
                        wrote = true;
                        true
                    }
                )
                .unwrap()
        );
        assert!(!wrote);
        // Identity changes between selection and write -> reject without write.
        let mut output = Output::default();
        let calls = Cell::new(0);
        let changing = |slot: u32| {
            calls.set(calls.get() + 1);
            slot == 2 && calls.get() <= 4
        };
        let mut writes = 0;
        let result = output.drive(Some([10, 20]), changing, |_, _| {
            writes += 1;
            true
        });
        assert!(
            !result.unwrap_or(false),
            "calls={} writes={}",
            calls.get(),
            writes
        );
        assert_eq!(writes, 0);
    }
}
