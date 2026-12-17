// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{Result, hid_output::BoundedHid, perf::Timing};
use std::{
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    time::{Duration, Instant},
};
use windows::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;

#[link(name = "hid")]
unsafe extern "system" {
    fn HidD_GetPreparsedData(
        handle: *mut core::ffi::c_void,
        data: *mut *mut core::ffi::c_void,
    ) -> u8;
    fn HidD_FreePreparsedData(data: *mut core::ffi::c_void) -> u8;
    fn HidP_GetCaps(data: *mut core::ffi::c_void, caps: *mut u16) -> i32;
    fn HidD_GetAttributes(handle: *mut core::ffi::c_void, attributes: *mut u32) -> u8;
}

// Volatile output commands from the bundled compatibility worker. No flash,
// configuration, pairing or calibration commands.
pub struct NativeMotors {
    output: BoundedHid,
    timings: Timing,
    needs_zero: bool,
    schedule: Schedule,
    writes: u64,
}
impl NativeMotors {
    pub fn discard_pending(&mut self) {
        self.schedule.pending = [None; 5];
    }
    pub fn open(path: &str, product: u16) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(3)
            .custom_flags(FILE_FLAG_OVERLAPPED.0)
            .open(path)?;
        let handle = file.as_raw_handle();
        let mut attributes = [12u32, 0, 0];
        let mut prep = std::ptr::null_mut();
        unsafe {
            if HidD_GetAttributes(handle, attributes.as_mut_ptr()) == 0
                || attributes[1] & 0xffff != 0x20bc
                || attributes[1] >> 16 != u32::from(product)
            {
                return Err("Native controller identity changed".into());
            }
            if HidD_GetPreparsedData(handle, &mut prep) == 0 {
                return Err("Native HID metadata unavailable".into());
            }
            let mut caps = [0u16; 32];
            let valid = HidP_GetCaps(prep, caps.as_mut_ptr()) == 0x110000
                && caps[0] == 3
                && caps[1] == 0xff
                && caps[3] == 64;
            HidD_FreePreparsedData(prep);
            if !valid {
                return Err("Native HID output interface mismatch".into());
            }
        }
        Ok(Self {
            output: BoundedHid::new(file)?,
            timings: Timing::default(),
            needs_zero: true,
            schedule: Schedule::default(),
            writes: 0,
        })
    }
    pub fn drive(
        &mut self,
        levels: [u8; 6],
        trigger: [[u8; 3]; 2],
        damping: [bool; 2],
    ) -> Result<()> {
        let mut trigger = trigger;
        for side in 0..2 {
            trigger[side][0] = trigger[side][0].min(40);
            trigger[side][1] = trigger[side][1].min(if damping[side] { 36 } else { 60 });
        }
        let modes = [
            if damping[0] { 1 } else { 2 },
            if damping[1] { 1 } else { 2 },
        ];
        self.drive_modes(levels, trigger, modes)
    }
    pub fn drive_modes(
        &mut self,
        levels: [u8; 6],
        trigger: [[u8; 3]; 2],
        trigger_mode: [u8; 2],
    ) -> Result<()> {
        let packets = packets_with_modes(levels, trigger, trigger_mode);
        for (i, packet) in packets.iter().enumerate() {
            if let Some(next) = self.schedule.next(i, *packet, Instant::now()) {
                self.needs_zero = true;
                self.write_timed(&next)?;
                self.writes += 1;
                self.schedule.record(i, next, Instant::now());
            }
        }
        Ok(())
    }
    // Poll an input report on the same bounded, identity-checked handle as
    // motor writes. Never switch modes or update controller configuration.
    pub(super) fn query_motion(&mut self) -> Result<()> {
        let mut report = [0u8; 64];
        report[..2].copy_from_slice(&[2, 0x35]);
        self.write_timed(&report)
    }

    fn write_timed(&mut self, packet: &[u8; 64]) -> Result<()> {
        let stamp = Instant::now();
        let result = self.output.write(packet);
        self.timings.add(stamp.elapsed());
        result
    }

    pub fn emit_timing(&mut self) {
        self.timings.emit("hid_write");
    }

    pub fn silence(&mut self) -> Result<()> {
        if !self.needs_zero {
            return Ok(());
        }
        let mut error = None;
        for (i, packet) in packets([0; 6], [[0; 3]; 2], [false; 2]).iter().enumerate() {
            match self.write_timed(packet) {
                Ok(()) => {
                    self.schedule.record(i, *packet, Instant::now());
                    self.writes += 1;
                }
                Err(e) => {
                    error = Some(e);
                    if self.output.poisoned() {
                        break;
                    }
                }
            }
        }
        self.needs_zero = error.is_some();
        error.map_or(Ok(()), Err)
    }
    pub fn take_writes(&mut self) -> u64 {
        std::mem::take(&mut self.writes)
    }
}

// Record successful writes only. An idle report must not start a fresh
// limiter window and delay the first impact after a release.
#[derive(Default)]
struct Schedule {
    last: [Option<[u8; 64]>; 5],
    active_at: [Option<Instant>; 5],
    pending: [Option<[u8; 64]>; 5],
}

fn silent(i: usize, p: &[u8; 64]) -> bool {
    match i {
        0 | 1 => p[4] == 0,
        2 => p[2] == 0 && p[3] == 0,
        _ => p[3] == 0,
    }
}

impl Schedule {
    fn next(&mut self, i: usize, mut p: [u8; 64], now: Instant) -> Option<[u8; 64]> {
        let peak = self.pending[i].take();
        let interval = Duration::from_millis(if i >= 3 { 20 } else { 10 });
        let limited = self.active_at[i].is_some_and(|last| now.duration_since(last) < interval);
        // While rate-limited, release immediately without starting a new side.
        // Outside that window both grips can change in the same report.
        if i == 2
            && limited
            && let Some(last) = self.last[i]
            && (2..=3).any(|j| p[j] == 0 && last[j] != 0)
        {
            for j in 2..=3 {
                p[j] = p[j].min(last[j]);
            }
            return Some(p);
        }
        if !silent(i, &p) {
            if let Some(prev) = peak {
                // Retain a short transient until the next permitted report.
                // A released side and new trigger parameters always win.
                match i {
                    0 | 1 => p[4] = p[4].max(prev[4]),
                    2 => {
                        for j in 2..=3 {
                            if p[j] > 0 {
                                p[j] = p[j].max(prev[j]);
                            }
                        }
                    }
                    _ if prev[3] == p[3]
                        && prev[4] == p[4]
                        && prev[7] == p[7]
                        && prev[5] > p[5] =>
                    {
                        p = prev
                    }
                    _ => {}
                }
            }
            if limited {
                if let Some(last) = self.last[i] {
                    let rising = match i {
                        0 | 1 => p[4] > last[4],
                        2 => {
                            for j in 2..=3 {
                                if p[j] <= last[j] {
                                    p[j] = 0;
                                }
                            }
                            p[2] != 0 || p[3] != 0
                        }
                        _ => p[5] > last[5],
                    };
                    if rising {
                        self.pending[i] = Some(p);
                    }
                }
                return None;
            }
        }
        (self.last[i] != Some(p)).then_some(p)
    }

    fn record(&mut self, i: usize, p: [u8; 64], now: Instant) {
        self.pending[i] = None;
        let grip_release_only = i == 2
            && self.last[i].is_some_and(|previous| {
                (2..=3).all(|j| p[j] <= previous[j])
                    && (2..=3).any(|j| p[j] == 0 && previous[j] != 0)
            });
        self.last[i] = Some(p);
        if !silent(i, &p) && !grip_release_only {
            self.active_at[i] = Some(now);
        }
    }
}
impl Drop for NativeMotors {
    fn drop(&mut self) {
        if let Err(error) = self.silence() {
            println!("NATIVE_HID_CLEAR_UNCONFIRMED {error}");
        }
        self.emit_timing();
    }
}

// Legacy rhythm/adaptive path keeps its original ceilings (36 damping, 60 pulse, start 40).
// Only the DualSense bridge uses packets_with_modes directly with the wider 80 range.
fn packets(levels: [u8; 6], mut trigger: [[u8; 3]; 2], damping: [bool; 2]) -> [[u8; 64]; 5] {
    for side in 0..2 {
        trigger[side][0] = trigger[side][0].min(40);
        trigger[side][1] = trigger[side][1].min(if damping[side] { 36 } else { 60 });
    }
    let modes = [
        if damping[0] { 1 } else { 2 },
        if damping[1] { 1 } else { 2 },
    ];
    packets_with_modes(levels, trigger, modes)
}

fn packets_with_modes(
    levels: [u8; 6],
    trigger: [[u8; 3]; 2],
    trigger_mode: [u8; 2],
) -> [[u8; 64]; 5] {
    let mut packets = [[0; 64]; 5];
    for side in 0..2 {
        packets[side][..5].copy_from_slice(&[2, 0x76, 1, 4 + side as u8, levels[side]]);
        let packet = &mut packets[3 + side];
        packet[..3].copy_from_slice(&[2, 0x56, side as u8]);
        if levels[4 + side] > 0 && trigger[side][1] > 0 && trigger_mode[side] > 0 {
            let force = (u32::from(levels[4 + side]) * u32::from(trigger[side][1]) / 255)
                .clamp(1, 80) as u8;
            match trigger_mode[side] {
                1 => {
                    packet[3..6].copy_from_slice(&[1, trigger[side][0], force]);
                }
                3 => {
                    packet[3..7].copy_from_slice(&[3, trigger[side][0], force, trigger[side][2]]);
                }
                _ => {
                    packet[3..8].copy_from_slice(&[
                        2,
                        trigger[side][0],
                        force,
                        force,
                        trigger[side][2].clamp(1, 63),
                    ]);
                }
            }
        }
    }
    packets[2][..6].copy_from_slice(&[2, 0x16, levels[2], levels[3], 0, 0]);
    packets
}

pub fn test(path: &str, product: u16, channel: usize) -> Result<()> {
    if channel >= 6 {
        return Err("Invalid motor channel".into());
    }
    let mut motors = NativeMotors::open(path, product)?;
    let mut levels = [0; 6];
    levels[channel] = if channel >= 4 { 255 } else { 45 };
    for _ in 0..2 {
        motors.drive(levels, [[3, 12, 20]; 2], [false; 2])?;
        std::thread::sleep(std::time::Duration::from_millis(130));
        motors.silence()?;
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    println!("MOTOR_TEST_COMPLETE");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grips(left: u8, right: u8) -> [u8; 64] {
        packets([0, 0, left, right, 0, 0], [[0; 3]; 2], [false; 2])[2]
    }

    #[test]
    fn alternate_grips_in_one_report_after_limit() {
        let mut s = Schedule::default();
        let t = Instant::now();
        s.record(2, grips(90, 0), t);
        let right = s
            .next(2, grips(0, 100), t + Duration::from_millis(15))
            .unwrap();
        assert_eq!(right, grips(0, 100));
        s.record(2, right, t + Duration::from_millis(15));
        assert_eq!(
            s.next(2, grips(0, 0), t + Duration::from_millis(20)),
            Some(grips(0, 0))
        );
    }

    #[test]
    fn early_release_never_replays_an_ended_pulse() {
        for level in [0, 75] {
            let mut s = Schedule::default();
            let t = Instant::now();
            s.record(2, grips(0, 100), t);
            assert_eq!(
                s.next(2, grips(80, 100), t + Duration::from_millis(2)),
                None
            );
            let release = s
                .next(2, grips(80, 0), t + Duration::from_millis(5))
                .unwrap();
            assert_eq!(release, grips(0, 0));
            s.record(2, release, t + Duration::from_millis(5));
            let next = s.next(2, grips(level, 0), t + Duration::from_millis(10));
            assert_eq!(next, (level != 0).then(|| grips(level, 0)));
        }
    }

    #[test]
    fn full_pulse_encodes_selected_force_once() {
        for force in [0, 15, 30, 60] {
            let p = packets([0, 0, 0, 0, 255, 0], [[3, force, 20]; 2], [false; 2]);
            assert_eq!(p[3][5], force);
            assert_eq!(p[4][5], 0);
        }
    }
}
