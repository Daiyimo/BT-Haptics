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
const FLYDIGI_VENDOR_ID: u16 = 0x37d7;
const FLYDIGI_PRODUCT_ID: u16 = 0x2501;
type GetIdentity = unsafe extern "system" fn(u32, u32, u32, *mut Identity) -> u32;

#[repr(C, align(4))]
struct Identity([u8; 32]);

pub struct Motors {
    controller: Controller,
    output: Output,
}

// Flydigi APEX 5 only: standard 16-bit XInput dual-grip motors. The physical
// container is checked independently from XInput and is re-confirmed before
// every write. A slot migration or duplicate identity stops the worker instead
// of retargeting, and a zero is only written when a nonzero was actually
// written to that same confirmed slot.
pub struct FlydigiMotors {
    controller: Controller,
    physical: super::flydigi::Physical,
    output: FlydigiOutput,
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

impl FlydigiMotors {
    pub fn open(container: &str) -> Result<Self> {
        let physical = super::flydigi::Physical::new(container)?;
        let controller = Controller::open(FLYDIGI_VENDOR_ID, FLYDIGI_PRODUCT_ID)?;
        Ok(Self {
            controller,
            physical,
            output: FlydigiOutput::default(),
        })
    }

    pub fn check(&mut self) -> Result<()> {
        let Self {
            controller,
            physical,
            output,
        } = self;
        let mut unique = |force: bool| unique_slot(controller, physical, force);
        output.check(&mut unique).map_err(|error| error.into())
    }

    pub fn anchor(&mut self) -> Result<()> {
        let Self {
            controller,
            physical,
            output,
        } = self;
        let mut unique = |force: bool| unique_slot(controller, physical, force);
        output.anchor(&mut unique).map_err(|error| error.into())
    }

    pub fn drive(&mut self, levels: Option<[u16; 2]>) -> Result<bool> {
        let Self {
            controller,
            physical,
            output,
        } = self;
        let mut unique = |force: bool| unique_slot(controller, physical, force);
        output
            .drive(levels, &mut unique, write)
            .map_err(|error| error.into())
    }

    pub fn stop(&mut self) -> Result<()> {
        let Self {
            controller,
            physical,
            output,
        } = self;
        let mut unique = |force: bool| unique_slot(controller, physical, force);
        output
            .stop(&mut unique, write)
            .map_err(|error| error.into())
    }

    pub fn take_successful_writes(&mut self) -> u64 {
        std::mem::take(&mut self.output.successful_writes)
    }
}

fn unique_slot(
    controller: &Controller,
    physical: &mut super::flydigi::Physical,
    force: bool,
) -> Option<u32> {
    if !physical.matches(force) {
        return None;
    }
    let mut slots = (0..4).filter(|&slot| controller.matches(slot));
    slots.next().filter(|_| slots.next().is_none())
}

#[derive(Default)]
pub(super) struct FlydigiOutput {
    bound: Option<u32>,
    last: [u16; 2],
    wrote_nonzero: bool,
    // A write that failed may have been accepted by the driver even though the
    // API reported an error. Until a later confirmed write resolves it, do not
    // claim the motors are stopped.
    uncertain: bool,
    successful_writes: u64,
}

impl FlydigiOutput {
    // Establish the original slot before any output. This never writes; it
    // makes a slot migration before the first nonzero update a stop condition
    // instead of silently binding to the new slot.
    pub(super) fn anchor(
        &mut self,
        unique_slot: &mut impl FnMut(bool) -> Option<u32>,
    ) -> std::result::Result<(), &'static str> {
        if let Some(bound) = self.bound {
            return (unique_slot(true) == Some(bound))
                .then_some(())
                .ok_or("FLYDIGI_IDENTITY_LOST");
        }
        let slot = unique_slot(true).ok_or("FLYDIGI_IDENTITY_LOST")?;
        self.bound = Some(slot);
        Ok(())
    }

    pub(super) fn check(
        &mut self,
        unique_slot: &mut impl FnMut(bool) -> Option<u32>,
    ) -> std::result::Result<(), &'static str> {
        if self.uncertain && self.bound.is_none() {
            return Err("FLYDIGI_CLEAR_UNCONFIRMED");
        }
        if let Some(bound) = self.bound
            && unique_slot(false) != Some(bound)
        {
            return Err("FLYDIGI_IDENTITY_LOST");
        }
        Ok(())
    }

    pub(super) fn drive(
        &mut self,
        levels: Option<[u16; 2]>,
        unique_slot: &mut impl FnMut(bool) -> Option<u32>,
        mut write: impl FnMut(u32, [u16; 2]) -> bool,
    ) -> std::result::Result<bool, &'static str> {
        let current = unique_slot(false);
        let Some(bound) = self.bound else {
            let Some(slot) = current else {
                return Ok(false);
            };
            let Some(levels) = levels else {
                return Ok(false);
            };
            if levels == [0, 0] {
                return Ok(false);
            }
            if unique_slot(true) != Some(slot) {
                return Ok(false);
            }
            if !write(slot, levels) {
                self.uncertain = true;
                return Err("FLYDIGI_WRITE_FAILED");
            }
            self.bound = Some(slot);
            self.last = levels;
            self.wrote_nonzero = true;
            self.uncertain = false;
            self.successful_writes = self.successful_writes.saturating_add(1);
            return Ok(true);
        };
        if current != Some(bound) {
            return Err("FLYDIGI_IDENTITY_LOST");
        }
        let levels = levels.unwrap_or([0, 0]);
        if levels == self.last && !self.uncertain {
            return Ok(true);
        }
        if unique_slot(true) != Some(bound) {
            return Err("FLYDIGI_IDENTITY_LOST");
        }
        if !write(bound, levels) {
            self.uncertain = true;
            return Err("FLYDIGI_WRITE_FAILED");
        }
        self.successful_writes = self.successful_writes.saturating_add(1);
        self.last = levels;
        self.wrote_nonzero = levels != [0, 0];
        self.uncertain = false;
        Ok(true)
    }

    pub(super) fn stop(
        &mut self,
        unique_slot: &mut impl FnMut(bool) -> Option<u32>,
        mut write: impl FnMut(u32, [u16; 2]) -> bool,
    ) -> std::result::Result<(), &'static str> {
        let Some(bound) = self.bound else {
            if self.uncertain {
                println!("FLYDIGI_CLEAR_UNCONFIRMED 不确定是否停止");
                return Err("FLYDIGI_CLEAR_UNCONFIRMED");
            }
            return Ok(());
        };
        if !self.wrote_nonzero && !self.uncertain {
            return Ok(());
        }
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if unique_slot(true) != Some(bound) {
                println!("FLYDIGI_CLEAR_UNCONFIRMED 不确定是否停止");
                return Err("FLYDIGI_CLEAR_UNCONFIRMED");
            }
            if write(bound, [0, 0]) {
                self.successful_writes = self.successful_writes.saturating_add(1);
                self.last = [0, 0];
                self.wrote_nonzero = false;
                self.uncertain = false;
                return Ok(());
            }
        }
        self.uncertain = true;
        println!("FLYDIGI_CLEAR_UNCONFIRMED 不确定是否停止");
        Err("FLYDIGI_CLEAR_UNCONFIRMED")
    }
}

// Explicit, bounded low-strength pulse fixture. Only the unit tests use this
// helper in Phase 2; the real device has not consented to or verified a pulse.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PulseSide {
    Left,
    Right,
}
#[cfg(test)]
pub(super) const PULSE_MAX_LEVEL: u16 = 0x4000;
#[cfg(test)]
pub(super) const PULSE_MAX_MS: u64 = 120;

#[cfg(test)]
pub(super) fn pulse_levels(side: PulseSide, strength: u16) -> [u16; 2] {
    let level = strength.min(PULSE_MAX_LEVEL);
    match side {
        PulseSide::Left => [level, 0],
        PulseSide::Right => [0, level],
    }
}

#[cfg(test)]
pub(super) fn pulse_bounded(strength: u16, milliseconds: u64) -> bool {
    (1..=PULSE_MAX_LEVEL).contains(&strength) && (1..=PULSE_MAX_MS).contains(&milliseconds)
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

impl Drop for FlydigiMotors {
    fn drop(&mut self) {
        let _ = self.stop();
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
    use super::{
        FlydigiOutput, Output, PULSE_MAX_LEVEL, PULSE_MAX_MS, PulseSide, clear_unconfirmed,
        pulse_bounded, pulse_levels, try_clear,
    };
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

    #[test]
    fn flydigi_zero_is_written_only_after_nonzero_to_the_same_confirmed_slot() {
        let mut output = FlydigiOutput::default();
        let mut writes = Vec::new();
        let mut unique = |_force: bool| Some(1);
        // A zero request before any nonzero output must not write or bind.
        assert!(
            !output
                .drive(Some([0, 0]), &mut unique, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap()
        );
        output
            .stop(&mut unique, |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap();
        assert!(writes.is_empty());
        // The first nonzero write binds the exact slot.
        assert!(
            output
                .drive(Some([0x1234, 0]), &mut unique, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap()
        );
        // Repeated levels are not written again.
        assert!(
            output
                .drive(Some([0x1234, 0]), &mut unique, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap()
        );
        assert_eq!(writes, vec![(1, [0x1234, 0])]);
        // Stop writes one zero to that same confirmed slot.
        output
            .stop(&mut unique, |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap();
        assert_eq!(writes, vec![(1, [0x1234, 0]), (1, [0, 0])]);
        // A second stop has nothing to clear.
        output
            .stop(&mut unique, |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap();
        assert_eq!(writes.len(), 2);
    }

    #[test]
    fn flydigi_anchor_binds_the_original_slot_without_writing_and_rejects_early_migration() {
        let mut output = FlydigiOutput::default();
        let mut writes = Vec::new();
        let mut slot = Some(2);
        output.anchor(&mut |_| slot).unwrap();
        assert_eq!(output.bound, Some(2));
        // Zero output before any nonzero write still does not write or clear.
        assert!(
            output
                .drive(Some([0, 0]), &mut |_| slot, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap()
        );
        assert!(writes.is_empty());
        output.anchor(&mut |_| slot).unwrap();

        // A slot migration before the first nonzero update is a stop, not a
        // silent rebind to the new slot.
        slot = Some(3);
        assert_eq!(
            output.anchor(&mut |_| slot).unwrap_err(),
            "FLYDIGI_IDENTITY_LOST"
        );
        assert_eq!(
            output.check(&mut |_| slot).unwrap_err(),
            "FLYDIGI_IDENTITY_LOST"
        );
        assert_eq!(
            output
                .drive(Some([100, 0]), &mut |_| slot, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap_err(),
            "FLYDIGI_IDENTITY_LOST"
        );
        assert!(writes.is_empty());
        // Bound, but never written nonzero: stop must not write zero to an
        // unconfirmed replacement slot.
        output
            .stop(&mut |_| slot, |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap();
        assert!(writes.is_empty());

        let mut missing = FlydigiOutput::default();
        assert_eq!(
            missing.anchor(&mut |_| None).unwrap_err(),
            "FLYDIGI_IDENTITY_LOST"
        );
    }

    #[test]
    fn flydigi_slot_migration_duplicate_and_identity_loss_stop_without_retarget() {
        let mut output = FlydigiOutput::default();
        let mut writes = Vec::new();
        let mut slot = Some(1);
        assert!(
            output
                .drive(Some([200, 0]), &mut |_| slot, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap()
        );
        // Slot migration: old output is never zeroed on the new slot and no
        // output is retargeted to it.
        slot = Some(2);
        assert_eq!(
            output
                .drive(Some([0, 0]), &mut |_| slot, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap_err(),
            "FLYDIGI_IDENTITY_LOST"
        );
        assert_eq!(
            output
                .stop(&mut |_| slot, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap_err(),
            "FLYDIGI_CLEAR_UNCONFIRMED"
        );
        assert_eq!(writes, vec![(1, [200, 0])]);
        assert_eq!(output.bound, Some(1));
        assert_eq!(output.last, [200, 0]);
        assert!(output.wrote_nonzero);

        // Duplicate slots (None) are ambiguous and never written.
        let mut duplicate = FlydigiOutput::default();
        let mut wrote = false;
        assert!(
            !duplicate
                .drive(Some([10, 20]), &mut |_| None, |_, _| {
                    wrote = true;
                    true
                })
                .unwrap()
        );
        assert!(!wrote);

        // Identity race between selection and the write: unbound selection
        // returns false without writing, bound selection reports loss.
        let calls = std::cell::Cell::new(0);
        let mut racing = |force: bool| {
            if force {
                None
            } else {
                calls.set(calls.get() + 1);
                Some(0)
            }
        };
        let mut race = FlydigiOutput::default();
        let mut race_writes = 0;
        assert!(
            !race
                .drive(Some([1, 2]), &mut racing, |_, _| {
                    race_writes += 1;
                    true
                })
                .unwrap()
        );
        assert_eq!(race_writes, 0);
        // A physical container loss while a nonzero is latched must not write
        // zero to an unknown replacement; it reports unconfirmed.
        let mut lost = FlydigiOutput::default();
        let mut writes = Vec::new();
        lost.drive(Some([300, 0]), &mut |_| Some(0), |slot, levels| {
            writes.push((slot, levels));
            true
        })
        .unwrap();
        assert_eq!(
            lost.stop(&mut |_| None, |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap_err(),
            "FLYDIGI_CLEAR_UNCONFIRMED"
        );
        assert_eq!(writes, vec![(0, [300, 0])]);
        assert!(lost.wrote_nonzero);
    }

    #[test]
    fn flydigi_pulse_fixture_is_bounded_left_right_16bit_and_silences() {
        assert!(pulse_bounded(1, 1));
        assert!(pulse_bounded(PULSE_MAX_LEVEL, PULSE_MAX_MS));
        assert!(!pulse_bounded(0, 10));
        assert!(!pulse_bounded(PULSE_MAX_LEVEL + 1, 10));
        assert!(!pulse_bounded(10, 0));
        assert!(!pulse_bounded(10, PULSE_MAX_MS + 1));
        assert_eq!(pulse_levels(PulseSide::Left, 0x2000), [0x2000, 0]);
        assert_eq!(pulse_levels(PulseSide::Right, 0x2000), [0, 0x2000]);
        assert_eq!(
            pulse_levels(PulseSide::Left, u16::MAX),
            [PULSE_MAX_LEVEL, 0]
        );
        for side in [PulseSide::Left, PulseSide::Right] {
            let mut output = FlydigiOutput::default();
            let mut writes = Vec::new();
            let levels = pulse_levels(side, 0x2000);
            output
                .drive(Some(levels), &mut |_| Some(3), |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap();
            output
                .stop(&mut |_| Some(3), |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap();
            assert_eq!(writes, vec![(3, levels), (3, [0, 0])]);
        }
    }

    #[test]
    fn flydigi_failed_writes_stay_uncertain_and_only_clear_with_confirmed_identity() {
        // A failed first nonzero write is never treated as confirmed zero.
        let mut output = FlydigiOutput::default();
        let mut writes = Vec::new();
        assert_eq!(
            output
                .drive(Some([100, 0]), &mut |_| Some(2), |slot, levels| {
                    writes.push((slot, levels));
                    false
                })
                .unwrap_err(),
            "FLYDIGI_WRITE_FAILED"
        );
        assert!(output.bound.is_none());
        assert!(output.uncertain);
        assert_eq!(
            output
                .stop(&mut |_| Some(2), |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap_err(),
            "FLYDIGI_CLEAR_UNCONFIRMED"
        );
        assert_eq!(writes, vec![(2, [100, 0])]);

        // A failed zero after a confirmed nonzero is retried by stop on the
        // same confirmed slot, never on a replacement.
        let mut output = FlydigiOutput::default();
        let mut writes = Vec::new();
        output
            .drive(Some([100, 0]), &mut |_| Some(2), |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap();
        assert_eq!(
            output
                .drive(Some([0, 0]), &mut |_| Some(2), |slot, levels| {
                    writes.push((slot, levels));
                    false
                })
                .unwrap_err(),
            "FLYDIGI_WRITE_FAILED"
        );
        assert!(output.uncertain && output.wrote_nonzero);
        output
            .stop(&mut |_| Some(2), |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap();
        assert_eq!(writes, vec![(2, [100, 0]), (2, [0, 0]), (2, [0, 0])]);
        assert!(!output.uncertain && !output.wrote_nonzero);

        // If identity is lost before the retry, no zero is written anywhere.
        let mut output = FlydigiOutput::default();
        let mut writes = Vec::new();
        output
            .drive(Some([100, 0]), &mut |_| Some(2), |slot, levels| {
                writes.push((slot, levels));
                true
            })
            .unwrap();
        assert_eq!(
            output
                .drive(Some([0, 0]), &mut |_| Some(2), |slot, levels| {
                    writes.push((slot, levels));
                    false
                })
                .unwrap_err(),
            "FLYDIGI_WRITE_FAILED"
        );
        assert_eq!(
            output
                .stop(&mut |_| None, |slot, levels| {
                    writes.push((slot, levels));
                    true
                })
                .unwrap_err(),
            "FLYDIGI_CLEAR_UNCONFIRMED"
        );
        assert_eq!(writes, vec![(2, [100, 0]), (2, [0, 0])]);
    }
}
