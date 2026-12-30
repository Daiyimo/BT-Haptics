#![allow(dead_code)]
// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Pure offline Apex 5 mechanical-trigger encoding and fake lifecycle.
//!
//! Facts from OpenFlydigi `PROTOCOL.md` (CC0-1.0) section 3a and `flydigi/effects.py`
//! (MIT) at fixed commit `94cb58e984a0718632a04d5b818b7b251edb47ca`: V2 HID
//! report `03 5A A5 51`, length 10, applyFlag at byte 5, per-side Left=1 /
//! Right=2, Normal=0 / Race=1, Race payload stroke/resistance/matchStroke.
//! This module is never wired to a device or CLI. Mechanical effects can
//! persist after the host exits; Normal only clears our own low-resistance
//! request and cannot prove restoration of an unknown prior user state.

use super::direct_vendor::ProbeError;
use std::time::{Duration, Instant};

const REPORT_BYTES: usize = 32;
const CMD_FORCE: u8 = 0x51;
const PAYLOAD_LEN: u8 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TriggerSide {
    Left,
    Right,
}
impl TriggerSide {
    fn byte(self) -> u8 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
        }
    }
    pub(super) fn parse(raw: u8) -> Option<Self> {
        match raw {
            1 => Some(Self::Left),
            2 => Some(Self::Right),
            _ => None, // Both=3 is ACK-and-ignore on the measured Apex 5.
        }
    }
    fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ForceMode {
    Normal,
    Race,
}
impl ForceMode {
    fn byte(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Race => 1,
        }
    }
    pub(super) fn parse(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Normal),
            1 => Some(Self::Race),
            _ => None, // Lock/strong/Sniper/Recoil/Vibration are out of scope.
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ForceRequest {
    pub side: TriggerSide,
    pub mode: ForceMode,
    pub stroke: u8,
    pub resistance: u8,
    pub apply: bool,
}

pub(super) fn build_force_frame(request: ForceRequest) -> Result<[u8; REPORT_BYTES], ProbeError> {
    if request.mode == ForceMode::Normal {
        if request.stroke != 0 || request.resistance != 0 {
            return Err(error(
                "FLYDIGI_FORCE_NORMAL",
                "Normal clear must not carry Race stroke/resistance",
            ));
        }
    } else {
        if request.stroke > 192 {
            return Err(error(
                "FLYDIGI_FORCE_STROKE",
                "low-resistance Race stroke must be 0..=192",
            ));
        }
        if !(1..=64).contains(&request.resistance) {
            return Err(error(
                "FLYDIGI_FORCE_RESISTANCE",
                "low-resistance Race resistance must be 1..=64",
            ));
        }
    }
    let mut frame = [0u8; REPORT_BYTES];
    frame[0] = 0x03;
    frame[1] = 0x5a;
    frame[2] = 0xa5;
    frame[3] = CMD_FORCE;
    frame[4] = PAYLOAD_LEN;
    frame[5] = u8::from(request.apply);
    frame[6] = request.side.byte();
    frame[7] = request.mode.byte();
    frame[8] = request.stroke;
    frame[9] = request.resistance;
    frame[10] = 0; // matchStroke=false for the conservative low-resistance fixture.
    Ok(frame)
}

fn error(code: &'static str, detail: impl Into<String>) -> ProbeError {
    super::direct_vendor::session_error(code, detail)
}

/// Offline-only fake lifecycle. It records frames but performs no I/O and has
/// no CLI or worker entry. `confirmed` represents the user's explicit choice
/// of low resistance and prior-state acknowledgement; cleanup is a bounded
/// Normal clear for only the sides this fake armed.
#[derive(Default)]
pub(super) struct FakeMechanicalLifecycle {
    confirmed: bool,
    active: [bool; 2],
    started: [Option<Instant>; 2],
    writes: Vec<[u8; REPORT_BYTES]>,
    cleanup_fail: bool,
    max_hold: Duration,
}

impl FakeMechanicalLifecycle {
    pub(super) fn new(confirmed: bool) -> Self {
        Self {
            confirmed,
            max_hold: Duration::from_millis(400),
            ..Self::default()
        }
    }

    pub(super) fn preview_race(
        &self,
        side: TriggerSide,
        stroke: u8,
        resistance: u8,
    ) -> Result<[u8; REPORT_BYTES], ProbeError> {
        build_force_frame(ForceRequest {
            side,
            mode: ForceMode::Race,
            stroke,
            resistance,
            apply: false,
        })
    }

    pub(super) fn apply_low_race(
        &mut self,
        side: TriggerSide,
        stroke: u8,
        resistance: u8,
    ) -> Result<(), ProbeError> {
        self.apply_low_race_at(side, stroke, resistance, Instant::now())
    }

    pub(super) fn apply_low_race_at(
        &mut self,
        side: TriggerSide,
        stroke: u8,
        resistance: u8,
        now: Instant,
    ) -> Result<(), ProbeError> {
        if !self.confirmed {
            return Err(error(
                "FLYDIGI_FORCE_UNCONFIRMED",
                "explicit low-resistance user confirmation is required",
            ));
        }
        if self.active[side.index()] {
            return Err(error(
                "FLYDIGI_FORCE_ACTIVE",
                "do not extend a bounded mechanical test by reapplying",
            ));
        }
        let frame = build_force_frame(ForceRequest {
            side,
            mode: ForceMode::Race,
            stroke,
            resistance,
            apply: true,
        })?;
        self.writes.push(frame);
        self.active[side.index()] = true;
        self.started[side.index()] = Some(now);
        Ok(())
    }

    fn clear_side(&mut self, side: TriggerSide) -> Result<(), ProbeError> {
        if !self.active[side.index()] {
            return Ok(());
        }
        if self.cleanup_fail {
            return Err(error(
                "FLYDIGI_FORCE_CLEANUP_UNCONFIRMED",
                "fake cleanup failed; mechanical effects may persist after host exit",
            ));
        }
        self.writes.push(build_force_frame(ForceRequest {
            side,
            mode: ForceMode::Normal,
            stroke: 0,
            resistance: 0,
            apply: true,
        })?);
        self.active[side.index()] = false;
        self.started[side.index()] = None;
        Ok(())
    }

    pub(super) fn cleanup_normal(&mut self) -> Result<(), ProbeError> {
        let left = self.clear_side(TriggerSide::Left);
        let right = self.clear_side(TriggerSide::Right);
        left.and(right)
    }

    pub(super) fn tick(&mut self, now: Instant) -> Result<(), ProbeError> {
        let left =
            self.started[0].is_some_and(|at| now.saturating_duration_since(at) >= self.max_hold);
        let right =
            self.started[1].is_some_and(|at| now.saturating_duration_since(at) >= self.max_hold);
        let l = if left {
            self.clear_side(TriggerSide::Left)
        } else {
            Ok(())
        };
        let r = if right {
            self.clear_side(TriggerSide::Right)
        } else {
            Ok(())
        };
        l.and(r)
    }

    pub(super) fn active(&self) -> [bool; 2] {
        self.active
    }
    pub(super) fn writes(&self) -> &[[u8; REPORT_BYTES]] {
        &self.writes
    }
    pub(super) fn set_cleanup_fail(&mut self, fail: bool) {
        self.cleanup_fail = fail;
    }
    pub(super) fn max_hold(&self) -> Duration {
        self.max_hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn race_and_normal_frames_are_typed_bounded_and_have_no_52_or_checksum() {
        let race = build_force_frame(ForceRequest {
            side: TriggerSide::Left,
            mode: ForceMode::Race,
            stroke: 192,
            resistance: 64,
            apply: true,
        })
        .unwrap();
        assert_eq!(
            &race[..11],
            &[0x03, 0x5a, 0xa5, 0x51, 10, 1, 1, 1, 192, 64, 0]
        );
        assert!(race[11..].iter().all(|b| *b == 0));
        assert_ne!(race[3], 0x52);
        let preview = build_force_frame(ForceRequest {
            side: TriggerSide::Right,
            mode: ForceMode::Race,
            stroke: 0,
            resistance: 1,
            apply: false,
        })
        .unwrap();
        assert_eq!(&preview[..10], &[0x03, 0x5a, 0xa5, 0x51, 10, 0, 2, 1, 0, 1]);
        let normal = build_force_frame(ForceRequest {
            side: TriggerSide::Right,
            mode: ForceMode::Normal,
            stroke: 0,
            resistance: 0,
            apply: true,
        })
        .unwrap();
        assert_eq!(&normal[..10], &[0x03, 0x5a, 0xa5, 0x51, 10, 1, 2, 0, 0, 0]);
        for (stroke, resistance) in [(193, 1), (0, 0), (0, 65)] {
            assert!(
                build_force_frame(ForceRequest {
                    side: TriggerSide::Left,
                    mode: ForceMode::Race,
                    stroke,
                    resistance,
                    apply: true,
                })
                .is_err()
            );
        }
        assert_eq!(TriggerSide::parse(3), None);
        assert_eq!(ForceMode::parse(4), None);
    }

    #[test]
    fn fake_hold_is_bounded_per_side_and_reapplication_cannot_extend_it() {
        let now = Instant::now();
        let mut fake = FakeMechanicalLifecycle::new(true);
        fake.apply_low_race_at(TriggerSide::Left, 50, 20, now)
            .unwrap();
        assert!(
            fake.apply_low_race_at(TriggerSide::Left, 50, 20, now + Duration::from_millis(50))
                .is_err()
        );
        fake.apply_low_race_at(TriggerSide::Right, 50, 20, now + Duration::from_millis(100))
            .unwrap();
        fake.tick(now + Duration::from_millis(399)).unwrap();
        assert_eq!(fake.active(), [true, true]);
        fake.tick(now + Duration::from_millis(400)).unwrap();
        assert_eq!(fake.active(), [false, true]);
        fake.tick(now + Duration::from_millis(500)).unwrap();
        assert_eq!(fake.active(), [false, false]);
        assert_eq!(fake.writes().len(), 4);
    }

    #[test]
    fn fake_lifecycle_requires_confirmation_and_cleans_only_its_own_sides() {
        let mut fake = FakeMechanicalLifecycle::new(false);
        assert!(fake.apply_low_race(TriggerSide::Left, 100, 20).is_err());
        assert!(fake.writes().is_empty());
        let mut fake = FakeMechanicalLifecycle::new(true);
        fake.apply_low_race(TriggerSide::Left, 100, 20).unwrap();
        assert_eq!(fake.active(), [true, false]);
        fake.cleanup_normal().unwrap();
        assert_eq!(fake.active(), [false, false]);
        assert_eq!(fake.writes().len(), 2);
        assert_eq!(fake.writes()[0][7], 1);
        assert_eq!(fake.writes()[1][7], 0);
        assert!(fake.max_hold() > Duration::ZERO);
        let mut failing = FakeMechanicalLifecycle::new(true);
        failing.apply_low_race(TriggerSide::Right, 100, 20).unwrap();
        failing.set_cleanup_fail(true);
        assert!(failing.cleanup_normal().is_err());
        assert_eq!(failing.active(), [false, true]);
    }
}
