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
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Layout {
    Six,
    Force,
    Rumble,
}

impl Layout {
    fn for_product(product: u16) -> Result<Self> {
        Ok(match product {
            0x5173 | 0x5174 | 0x518a..=0x518d | 0x519b..=0x519e => Self::Six,
            0x512f | 0x5130 | 0x515f | 0x5160 | 0x516d | 0x516e => Self::Force,
            0x5125..=0x5128
            | 0x5133
            | 0x5134
            | 0x5145
            | 0x5146
            | 0x5149
            | 0x514a
            | 0x5150..=0x5155
            | 0x5158
            | 0x5159
            | 0x515b..=0x515e
            | 0x5163..=0x5166
            | 0x5169
            | 0x516a
            | 0x516f
            | 0x5170
            | 0x5190
            | 0x5191
            | 0x5194
            | 0x5195 => Self::Rumble,
            _ => return Err("Unsupported native motor product".into()),
        })
    }

    fn reports(self, levels: [u8; 6], trigger: [[u8; 3]; 2], modes: [u8; 2]) -> [[u8; 64]; 5] {
        let mut data = packets_with_modes(levels, trigger, modes);
        if self == Self::Rumble {
            data[2][4..6].copy_from_slice(&levels[4..6]);
        }
        data
    }

    fn audio_reports(self, enabled: [bool; 6]) -> [bool; 5] {
        let grips = enabled[2] || enabled[3];
        [
            enabled[0],
            enabled[1],
            grips || (self == Self::Rumble && (enabled[4] || enabled[5])),
            enabled[4],
            enabled[5],
        ]
    }

    fn indices(self) -> std::ops::Range<usize> {
        match self {
            Self::Six => 0..5,
            Self::Force => 2..5,
            Self::Rumble => 2..3,
        }
    }
}

pub(super) fn audio_parameters(mut trigger: [[u8; 3]; 2], damping: [bool; 2]) -> [[u8; 3]; 2] {
    for side in 0..2 {
        trigger[side][0] = trigger[side][0].min(40);
        trigger[side][1] = trigger[side][1].min(if damping[side] { 36 } else { 60 });
    }
    trigger
}

pub(super) fn supports_bridge(product: u16) -> bool {
    matches!(Layout::for_product(product), Ok(Layout::Six))
}

pub(super) fn list_layouts() {
    for pid in 0..=u16::MAX {
        if let Ok(layout) = Layout::for_product(pid) {
            println!("{pid:04X} {layout:?}");
        }
    }
}

pub struct NativeMotors {
    layout: Layout,
    output: BoundedHid,
    timings: Timing,
    needs_zero: bool,
    owned: [bool; 5],
    schedule: Schedule,
    writes: u64,
}
impl NativeMotors {
    // In split mode the game owns report 0x16. Even a zero there can
    // cancel the game's rumble, including at startup, reconnect and exit.
    pub fn route_audio(&mut self, enabled: [bool; 6]) -> Result<()> {
        let owned = self.layout.audio_reports(enabled);
        let clear = self.layout.reports([0; 6], [[0; 3]; 2], [0; 2]);
        for i in self.layout.indices() {
            if self.owned[i] && !owned[i] {
                if self.schedule.last[i].is_some_and(|p| !silent(i, &p)) {
                    self.write_timed(&clear[i])?;
                    self.writes += 1;
                }
                self.schedule.last[i] = None;
                self.schedule.active_at[i] = None;
                self.schedule.pending[i] = None;
                self.schedule.retry_at[i] = None;
                if i >= 3 {
                    self.schedule.pulsing_since[i - 3] = None;
                }
            }
            self.owned[i] = owned[i];
        }
        Ok(())
    }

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
            layout: Layout::for_product(product)?,
            output: BoundedHid::new(file)?,
            timings: Timing::default(),
            needs_zero: true,
            owned: [true; 5],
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
        let trigger = audio_parameters(trigger, damping);
        let modes = [
            if damping[0] { 1 } else { 2 },
            if damping[1] { 1 } else { 2 },
        ];
        self.drive_modes(levels, trigger, modes)
    }
    pub(super) fn trigger_handoff(&mut self) {
        self.schedule.trigger_handoff();
    }

    pub fn drive_modes(
        &mut self,
        levels: [u8; 6],
        trigger: [[u8; 3]; 2],
        trigger_mode: [u8; 2],
    ) -> Result<()> {
        let packets = self.layout.reports(levels, trigger, trigger_mode);
        for i in self.layout.indices() {
            if !self.owned[i] {
                continue;
            }
            let packet = &packets[i];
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
        self.schedule.pulsing_since = [None; 2];
        if !self.needs_zero {
            return Ok(());
        }
        let mut error = None;
        let clear = self.layout.reports([0; 6], [[0; 3]; 2], [0; 2]);
        for i in self.layout.indices() {
            if !self.owned[i] {
                continue;
            }
            let packet = &clear[i];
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
    // Active loops use Schedule::next. When there are no inputs (e.g. Forza
    // telemetry stopped), poll just the scheduled releases without blocking.
    pub(super) fn poll_releases(&mut self) -> Result<()> {
        self.flush_releases(false)
    }

    // No next tick is guaranteed on exit. Send any pending second release
    // immediately, before acknowledging shutdown. Never wait in Drop.
    pub(super) fn finish(&mut self) -> Result<()> {
        self.silence()?;
        self.flush_releases(true)
    }

    fn flush_releases(&mut self, final_tick: bool) -> Result<()> {
        let mut error = None;
        for i in 3..5 {
            if !self.owned[i] || self.output.poisoned() {
                continue;
            }
            if let Some(packet) = self.schedule.release(i, Instant::now(), final_tick) {
                match self.write_timed(&packet) {
                    Ok(()) => {
                        self.schedule.record(i, packet, Instant::now());
                        self.writes += 1;
                    }
                    Err(e) => error = Some(e),
                }
            }
        }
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
    retry_at: [Option<Instant>; 5],
    pulsing_since: [Option<Instant>; 2],
}

fn silent(i: usize, p: &[u8; 64]) -> bool {
    match i {
        0 | 1 => p[4] == 0,
        2 => p[2..6] == [0; 4],
        _ => p[3] == 0,
    }
}

impl Schedule {
    fn trigger_handoff(&mut self) {
        // The old source's 20 ms update interval must not swallow the new
        // source's first command. Keep continuous pulse time and release retries.
        self.active_at[3..].fill(None);
    }

    fn release(&self, i: usize, now: Instant, final_tick: bool) -> Option<[u8; 64]> {
        let due = self.retry_at[i]?;
        self.last[i].filter(|packet| silent(i, packet) && (final_tick || now >= due))
    }

    fn next(&mut self, i: usize, mut p: [u8; 64], now: Instant) -> Option<[u8; 64]> {
        // Both audio recoil and DS vibration use mode 2. Repeated packets,
        // including frequency changes, must not defeat the continuous-run limit.
        if i >= 3 {
            let since = &mut self.pulsing_since[i - 3];
            if p[3] != 2 {
                *since = None;
            } else if now.duration_since(*since.get_or_insert(now)) >= Duration::from_millis(650) {
                p[3..].fill(0);
            }
        }
        // End a pulse immediately even when the game changes directly to
        // resistance or a detent. Otherwise the old motor command can remain
        // active for another 20 ms after both pulse timers stopped charging.
        if i >= 3 && matches!(p[3], 1 | 3) && self.last[i].is_some_and(|last| last[3] == 2) {
            return Some(p);
        }
        let peak = self.pending[i].take();
        let interval = Duration::from_millis(if i >= 3 { 20 } else { 10 });
        let limited = self.active_at[i].is_some_and(|last| now.duration_since(last) < interval);
        // While rate-limited, release immediately without starting a new side.
        // Outside that window both grips can change in the same report.
        if i == 2
            && limited
            && let Some(last) = self.last[i]
            && (2..=5).any(|j| p[j] == 0 && last[j] != 0)
        {
            for j in 2..=5 {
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
                        for j in 2..=5 {
                            if p[j] > 0 {
                                p[j] = p[j].max(prev[j]);
                            }
                        }
                    }
                    // Adaptive effects describe a state. A previous peak can carry a
                    // different detent width or keep a released zone under load.
                    _ => {}
                }
            }
            if limited {
                if let Some(last) = self.last[i] {
                    let rising = match i {
                        0 | 1 => p[4] > last[4],
                        2 => {
                            for j in 2..=5 {
                                if p[j] <= last[j] {
                                    p[j] = 0;
                                }
                            }
                            p[2..6] != [0; 4]
                        }
                        _ => false, // only the current trigger state is valid
                    };
                    if rising {
                        self.pending[i] = Some(p);
                    }
                }
                return None;
            }
        }
        // A successful HID write need not mean the receiver delivered
        // the stop. Repeat it once, only while the same side is idle.
        if self.last[i] != Some(p) {
            Some(p)
        } else {
            self.release(i, now, false)
        }
    }

    fn record(&mut self, i: usize, p: [u8; 64], now: Instant) {
        self.pending[i] = None;
        let grip_release_only = i == 2
            && self.last[i].is_some_and(|previous| {
                (2..=5).all(|j| p[j] <= previous[j])
                    && (2..=5).any(|j| p[j] == 0 && previous[j] != 0)
            });
        self.retry_at[i] =
            (i >= 3 && silent(i, &p) && self.last[i].is_some_and(|prev| !silent(i, &prev)))
                .then(|| now + Duration::from_millis(32));
        self.last[i] = Some(p);
        if i >= 3 && silent(i, &p) {
            self.active_at[i] = None;
        } else if !silent(i, &p) && !grip_release_only {
            self.active_at[i] = Some(now);
        }
    }
}
impl Drop for NativeMotors {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            println!("NATIVE_HID_CLEAR_UNCONFIRMED {error}");
        }
        self.emit_timing();
    }
}

// Legacy rhythm/adaptive path keeps its original ceilings (36 damping, 60 pulse, start 40).
// Only the DualSense bridge uses packets_with_modes directly with the wider 80 range.
#[cfg(test)]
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
    let layout = Layout::for_product(product)?;
    if channel >= 6 || (channel < 2 && layout != Layout::Six) {
        return Err("Invalid motor channel".into());
    }
    let mut motors = NativeMotors::open(path, product)?;
    let mut levels = [0; 6];
    levels[channel] = if channel >= 4 && layout != Layout::Rumble {
        255
    } else {
        45
    };
    for _ in 0..2 {
        motors.drive(levels, [[3, 12, 20]; 2], [false; 2])?;
        std::thread::sleep(std::time::Duration::from_millis(130));
        motors.silence()?;
        std::thread::sleep(std::time::Duration::from_millis(100));
        motors.poll_releases()?;
    }
    println!("MOTOR_TEST_COMPLETE");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_specific_reports_and_release() {
        let levels = [90, 91, 12, 13, 14, 15];
        for (pid, indices) in [
            (0x5174, 0..5),
            (0x518b, 0..5),
            (0x515f, 2..5),
            (0x5195, 2..3),
            (0x5126, 2..3),
            (0x5190, 2..3),
            (0x5191, 2..3),
        ] {
            let layout = Layout::for_product(pid).unwrap();
            assert_eq!(supports_bridge(pid), layout == Layout::Six);
            assert_eq!(layout.indices(), indices);
            let data = layout.reports(levels, [[3, 12, 20]; 2], [2; 2]);
            let clear = layout.reports([0; 6], [[0; 3]; 2], [0; 2]);
            if layout == Layout::Rumble {
                assert_eq!(data[2][..6], [2, 0x16, 12, 13, 14, 15]);
            } else {
                assert_eq!(data[2][..6], [2, 0x16, 12, 13, 0, 0]);
            }
            for i in layout.indices() {
                assert!(!silent(i, &data[i]));
                assert!(silent(i, &clear[i]));
            }
        }
        assert!(Layout::for_product(0xffff).is_err());
    }

    fn grips(left: u8, right: u8) -> [u8; 64] {
        packets([0, 0, left, right, 0, 0], [[0; 3]; 2], [false; 2])[2]
    }

    #[test]
    fn split_mode_leaves_grips_to_game_and_native_mode_owns_nothing() {
        let mixed = [true, true, false, false, true, true];
        assert_eq!(
            Layout::Six.audio_reports(mixed),
            [true, true, false, true, true]
        );
        assert_eq!(Layout::Force.audio_reports([false; 6]), [false; 5]);
        assert!(Layout::Rumble.audio_reports(mixed)[2]);
    }

    #[test]
    fn idle_retries_wait_for_deadline_but_shutdown_flushes_immediately() {
        let mut s = Schedule::default();
        let now = Instant::now();
        let hit = packets([255; 6], [[4, 16, 20]; 2], [false; 2]);
        let clear = packets([0; 6], [[0; 3]; 2], [false; 2]);
        for i in 3..5 {
            s.record(i, hit[i], now);
            s.record(i, clear[i], now);
        }
        let early = now + Duration::from_millis(31);
        let due = now + Duration::from_millis(32);
        assert_eq!(s.release(3, early, false), None);
        assert_eq!(s.next(3, clear[3], early), None);
        assert_eq!(s.release(3, now, true), Some(clear[3]));
        s.record(3, clear[3], now);
        assert_eq!(s.release(3, due, false), None);
        assert_eq!(s.release(4, due, false), Some(clear[4]));
        assert_eq!(s.next(4, hit[4], due), Some(hit[4]));
        s.record(4, hit[4], due);
        assert_eq!(s.release(4, due, true), None);
    }

    #[test]
    fn trigger_stop_repeats_once_and_never_interrupts_a_new_hit() {
        let mut s = Schedule::default();
        let t = Instant::now();
        let hit = packets([255; 6], [[4, 16, 20]; 2], [false; 2])[4];
        let stop = packets([0; 6], [[0; 3]; 2], [false; 2])[4];
        s.record(4, hit, t);
        s.record(4, stop, t);
        assert_eq!(s.next(4, stop, t), None);
        let later = t + Duration::from_millis(40);
        assert_eq!(s.next(4, stop, later), Some(stop));
        s.record(4, stop, later);
        assert_eq!(s.next(4, stop, later + Duration::from_secs(1)), None);
        s.record(4, hit, later);
        s.record(4, stop, later);
        s.record(4, hit, later);
        assert_eq!(s.next(4, hit, later + Duration::from_secs(1)), None);
    }

    #[test]
    fn repeated_vibration_is_cut_off_independently_until_release() {
        let mut s = Schedule::default();
        let t = Instant::now();
        let hit = packets([255; 6], [[4, 16, 20]; 2], [false; 2]);
        let stop = packets([0; 6], [[0; 3]; 2], [false; 2]);
        assert_eq!(s.next(3, hit[3], t), Some(hit[3]));
        s.record(3, hit[3], t);
        let later = t + Duration::from_millis(650);
        assert_eq!(s.next(3, hit[3], later), Some(stop[3]));
        s.record(3, stop[3], later);
        assert_eq!(s.next(4, hit[4], later), Some(hit[4]));
        assert_eq!(s.next(3, hit[3], later), None);
        assert_eq!(s.next(3, stop[3], later), None);
        assert_eq!(s.next(3, hit[3], later), Some(hit[3]));
    }

    #[test]
    fn trigger_release_and_detent_changes_never_replay_old_force() {
        let mut s = Schedule::default();
        let t = Instant::now();
        let step = |force, width| packets_with_modes([255; 6], [[5, force, width]; 2], [3; 2])[3];
        let stop = step(0, 0);
        s.record(3, step(16, 40), t);
        assert_eq!(s.next(3, step(64, 80), t + Duration::from_millis(8)), None);
        assert_eq!(
            s.next(3, step(24, 20), t + Duration::from_millis(20)),
            Some(step(24, 20))
        );
        s.record(3, stop, t + Duration::from_millis(21));
        let tap = t + Duration::from_millis(22);
        s.record(3, step(32, 20), tap);
        s.record(3, stop, tap);
        assert_eq!(
            s.next(3, step(18, 30), tap + Duration::from_millis(1)),
            Some(step(18, 30))
        );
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

    #[test]
    fn rumble_owners_and_clear() {
        let layout = Layout::for_product(0x5194).unwrap();
        assert_eq!(layout, Layout::Rumble);
        assert_eq!(layout.indices(), 2..3);
        for levels in [
            [0, 0, 255, 0, 0, 0],
            [0, 0, 0, 255, 0, 0],
            [0, 0, 255, 255, 0, 0],
            [0, 0, 0, 0, 255, 0],
            [0, 0, 0, 0, 0, 255],
            [0, 0, 255, 255, 255, 255],
        ] {
            let report = layout.reports(levels, [[0; 3]; 2], [0; 2]);
            assert_eq!(
                report[2][..6],
                [2, 0x16, levels[2], levels[3], levels[4], levels[5]]
            );
            assert!(report[2][6..].iter().all(|&b| b == 0));
        }
        // Only the Rumble grip report is owned and driven; other indices are never sent.
        assert_eq!(layout.indices().collect::<Vec<_>>(), vec![2]);
        let clear = layout.reports([0; 6], [[0; 3]; 2], [0; 2]);
        assert!(silent(2, &clear[2]));
        // Dedup, rate limit, immediate release, fast swap and pending peak.
        let mut s = Schedule::default();
        let t = Instant::now();
        let on = layout.reports([0, 0, 200, 0, 0, 0], [[0; 3]; 2], [0; 2])[2];
        let right = layout.reports([0, 0, 0, 180, 0, 0], [[0; 3]; 2], [0; 2])[2];
        let off = layout.reports([0; 6], [[0; 3]; 2], [0; 2])[2];
        assert_eq!(s.next(2, on, t), Some(on));
        s.record(2, on, t);
        assert_eq!(s.next(2, on, t), None);
        assert_eq!(s.next(2, off, t + Duration::from_millis(5)), Some(off));
        s.record(2, off, t + Duration::from_millis(5));
        assert_eq!(s.next(2, off, t + Duration::from_millis(6)), None);
        assert_eq!(s.next(2, right, t + Duration::from_millis(8)), None);
        assert_eq!(s.next(2, on, t + Duration::from_millis(12)), Some(on));
        s.record(2, on, t + Duration::from_millis(12));
        assert_eq!(s.next(2, right, t + Duration::from_millis(22)), Some(right));
        assert_eq!(s.release(2, t + Duration::from_secs(1), true), None);
    }

    #[test]
    fn pulse_cutoff_boundary_and_gap_evidence() {
        let mut s = Schedule::default();
        let t = Instant::now();
        let hit = packets([255; 6], [[4, 16, 20]; 2], [false; 2])[3];
        let stop = packets([0; 6], [[0; 3]; 2], [false; 2])[3];
        assert_eq!(s.next(3, hit, t), Some(hit));
        s.record(3, hit, t);
        assert_eq!(s.next(3, hit, t + Duration::from_millis(649)), None);
        assert_eq!(s.next(3, hit, t + Duration::from_millis(650)), Some(stop));
        s.record(3, stop, t + Duration::from_millis(650));
        // A rendered non-pulse gap (mode 0) clears the continuous-run timer, so
        // 600 ms on / 20 ms off can bypass this single physical layer; padlink's
        // pulse budget guard covers that pattern independently.
        assert_eq!(s.next(3, stop, t + Duration::from_millis(660)), None);
        assert_eq!(s.next(3, hit, t + Duration::from_millis(680)), Some(hit));
    }

    #[test]
    fn ds_audio_handoff_sends_the_first_game_command_immediately() {
        let start = Instant::now();
        for (old, new) in [(1, 3), (1, 2), (2, 2), (2, 3)] {
            let mut s = Schedule::default();
            let audio = packets_with_modes([255; 6], [[2, 25, 10]; 2], [old; 2]);
            let game = packets_with_modes([255; 6], [[20, 55, 22]; 2], [new; 2]);
            for (i, packet) in audio.iter().enumerate().skip(3) {
                assert!(s.next(i, *packet, start).is_some());
                s.record(i, *packet, start);
            }
            s.trigger_handoff();
            for (i, packet) in game.iter().enumerate().skip(3) {
                let next = s.next(i, *packet, start + Duration::from_millis(4));
                assert_eq!(next, Some(*packet), "old={old} new={new} side={i}");
                s.record(i, *packet, start + Duration::from_millis(4));
                if old == 2 && new == 2 {
                    let stopped = s
                        .next(i, *packet, start + Duration::from_millis(650))
                        .unwrap();
                    assert!(silent(i, &stopped));
                }
            }
        }
    }

    #[test]
    fn pulse_handoff_to_resistance_is_immediate() {
        for (mode, param) in [(1, 0), (3, 32)] {
            for i in [3, 4] {
                let now = Instant::now();
                let mut s = Schedule::default();
                let pulse = packets_with_modes([255; 6], [[0, 40, 30]; 2], [2; 2])[i];
                let wall = packets_with_modes([255; 6], [[40, 50, param]; 2], [mode; 2])[i];
                let p = s.next(i, pulse, now).unwrap();
                s.record(i, p, now);
                let at = now + Duration::from_millis(4);
                let out = s.next(i, wall, at);
                println!(
                    "PROBE side={} pulse_to_static_after4ms={:?}",
                    i - 3,
                    out.map(|v| v[3])
                );
                assert_eq!(out, Some(wall));
                s.record(i, wall, at);
                assert_eq!(s.next(i, wall, at + Duration::from_millis(4)), None);
            }
        }
    }
}
