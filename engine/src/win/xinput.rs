// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::mem::transmute;

use windows::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    UI::Input::XboxController::{XINPUT_VIBRATION, XInputSetState},
};
use windows::core::{PCSTR, w};

use super::Result;

const BEITONG_VENDOR_ID: u16 = 0x20bc;
type GetIdentity = unsafe extern "system" fn(u32, u32, u32, *mut Identity) -> u32;

#[repr(C, align(4))]
struct Identity([u8; 32]);

pub struct Motors {
    library: HMODULE,
    identity: GetIdentity,
    product: u16,
    active_slot: Option<u32>,
    last: [u16; 2],
    successful_writes: u64,
}

impl Motors {
    pub fn open(product: u16) -> Result<Self> {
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
            product,
            active_slot: None,
            last: [0; 2],
            successful_writes: 0,
        })
    }

    fn matches(&self, slot: u32) -> bool {
        let mut identity = Identity([0; 32]);
        let success = unsafe { (self.identity)(1, slot, 0, &mut identity) } == 0;
        let vendor = u16::from_le_bytes([identity.0[20], identity.0[21]]);
        let product = u16::from_le_bytes([identity.0[22], identity.0[23]]);
        success && vendor == BEITONG_VENDOR_ID && product == self.product
    }

    pub fn drive(&mut self, levels: Option<[u16; 2]>) -> Result<bool> {
        let mut matching = (0..4).filter(|&slot| self.matches(slot));
        let slot = matching.next().filter(|_| matching.next().is_none());
        if self.active_slot != slot || levels.is_none() {
            self.silence()?;
        }
        if let (Some(slot), Some(levels)) = (slot, levels) {
            if self.active_slot != Some(slot) || self.last != levels {
                if !write(slot, levels) {
                    if levels == [0; 2] {
                        self.silence()?;
                    }
                    return Ok(false);
                }
                self.successful_writes = self.successful_writes.saturating_add(1);
            }
            self.active_slot = Some(slot);
            self.last = levels;
        }
        Ok(slot.is_some())
    }

    pub fn silence(&mut self) -> Result<()> {
        if let Some(slot) = self.active_slot {
            if self.last != [0; 2] {
                if !try_clear(|| self.matches(slot), || write(slot, [0; 2])) {
                    println!("XINPUT_CLEAR_UNCONFIRMED");
                    // Keep the slot while the device is still present so Drop can retry.
                    // Only forget it after its identity disappears.
                    let still_present = self.matches(slot);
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

    pub fn take_successful_writes(&mut self) -> u64 {
        std::mem::take(&mut self.successful_writes)
    }

    pub fn read_buttons(&self) -> Option<(u16, [u8; 2])> {
        use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
        let mut matches = (0..4).filter(|&slot| self.matches(slot));
        let slot = matches.next().filter(|_| matches.next().is_none())?;
        let mut state = XINPUT_STATE::default();
        (unsafe { XInputGetState(slot, &mut state) } == 0).then_some((
            state.Gamepad.wButtons.0,
            [state.Gamepad.bLeftTrigger, state.Gamepad.bRightTrigger],
        ))
    }
}

impl Drop for Motors {
    fn drop(&mut self) {
        let _ = self.silence();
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
    use super::{clear_unconfirmed, try_clear};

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
}
