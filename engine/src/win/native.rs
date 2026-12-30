// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{Result, hid_output::BoundedHid, perf::Timing};
use crate::capability::{self, Layout, Policy};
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
fn layout_reports(
    layout: Layout,
    levels: [u8; 6],
    trigger: [[u8; 3]; 2],
    modes: [u8; 2],
) -> [[u8; 64]; 5] {
    let mut data = packets_with_modes(levels, trigger, modes);
    if layout == Layout::Rumble {
        data[2][4..6].copy_from_slice(&levels[4..6]);
    }
    data
}

fn audio_reports(policy: Policy, enabled: [bool; 6]) -> [bool; 5] {
    let grips = enabled[2] || enabled[3];
    let mut owned = [false; 5];
    match policy {
        Policy::S6 => {
            owned[0] = enabled[0];
            owned[1] = enabled[1];
            owned[2] = grips;
            owned[3] = enabled[4];
            owned[4] = enabled[5];
        }
        Policy::F4 => {
            owned[2] = grips;
            owned[3] = enabled[4];
            owned[4] = enabled[5];
        }
        Policy::R4 => {
            // R4 triggers share 0x16 with the grips. The report is only
            // app-owned while the grips are app-owned; a game passthrough
            // must never be cleared or combined with audio trigger vibration.
            owned[2] = grips;
            owned[3] = grips && enabled[4];
            owned[4] = grips && enabled[5];
        }
        Policy::G4 => {
            owned[2] = grips;
        }
    }
    owned
}

#[cfg(test)]
fn layout_indices(layout: Layout) -> std::ops::Range<usize> {
    match layout {
        Layout::Six => 0..5,
        Layout::Force => 2..5,
        Layout::Rumble => 2..3,
    }
}

// The DS bridge serializer is policy driven. Standalone audio keeps the old
// layout behavior above so route_audio ownership is not changed.
fn policy_reports(
    policy: Policy,
    levels: [u8; 6],
    trigger: [[u8; 3]; 2],
    modes: [u8; 2],
) -> [[u8; 64]; 5] {
    let mut data = layout_reports(policy.layout(), levels, trigger, modes);
    if policy == Policy::G4 {
        data[2][4..6].fill(0);
    }
    if !policy.shoulders() {
        data[0] = [0; 64];
        data[1] = [0; 64];
    }
    if !policy.game_force() {
        data[3] = [0; 64];
        data[4] = [0; 64];
    }
    data
}

// Final policy guard. Unsupported indices or opcodes are never written, even
// as all-zero packets. Bytes outside the policy's allowed fields are cleared.
fn sanitize_packet(policy: Policy, index: usize, packet: &mut [u8; 64]) -> bool {
    if !policy.report_indices().contains(&index) || packet[0] != 2 {
        return false;
    }
    let allowed = match index {
        0 | 1 => policy == Policy::S6 && packet[1] == 0x76,
        2 => packet[1] == 0x16,
        3 | 4 => policy.game_force() && packet[1] == 0x56,
        _ => false,
    };
    if !allowed {
        return false;
    }
    match index {
        0 | 1 => packet[5..].fill(0),
        2 => {
            if policy == Policy::G4 || policy.game_force() {
                packet[4..6].fill(0);
            }
            packet[6..].fill(0);
        }
        3 | 4 => packet[8..].fill(0),
        _ => return false,
    }
    true
}

pub(super) fn audio_parameters(mut trigger: [[u8; 3]; 2], damping: [bool; 2]) -> [[u8; 3]; 2] {
    for side in 0..2 {
        trigger[side][0] = trigger[side][0].min(40);
        trigger[side][1] = trigger[side][1].min(if damping[side] { 36 } else { 60 });
    }
    trigger
}

pub(super) fn list_layouts() {
    for pid in 0..=u16::MAX {
        if let Some(entry) = capability::lookup(pid) {
            println!("{pid:04X} {:?}", entry.layout);
        }
    }
}

pub struct NativeMotors {
    policy: Policy,
    bridge: bool,
    output: OutputWriter,
    timings: Timing,
    needs_zero: bool,
    owned: [bool; 5],
    schedule: Schedule,
    writes: u64,
    command_counts: [u64; 4],
    #[cfg(test)]
    fail_next_write: bool,
}

enum OutputWriter {
    Hid(BoundedHid),
    #[cfg(test)]
    Record(Vec<[u8; 64]>),
}

impl OutputWriter {
    fn write(&mut self, packet: &[u8; 64]) -> Result<()> {
        match self {
            Self::Hid(hid) => hid.write(packet),
            #[cfg(test)]
            Self::Record(log) => {
                log.push(*packet);
                Ok(())
            }
        }
    }
    fn poisoned(&self) -> bool {
        match self {
            Self::Hid(hid) => hid.poisoned(),
            #[cfg(test)]
            Self::Record(_) => false,
        }
    }
}

impl NativeMotors {
    // In split mode the game owns report 0x16. Even a zero there can
    // cancel the game's rumble, including at startup, reconnect and exit.
    pub fn route_audio(&mut self, enabled: [bool; 6]) -> Result<()> {
        let owned = audio_reports(self.policy, enabled);
        let lost_combined = self.owned[2] && !owned[2];
        let clear = policy_reports(self.policy, [0; 6], [[0; 3]; 2], [0; 2]);
        // If the application actually drove a report (or still owes an idle
        // release retry), confirm one bounded clear while it still owns that
        // report before handing ownership to the game. Never retry after the
        // handoff has happened. A write failure keeps the old ownership and
        // cleanup state intact so finish/reconnect cannot falsely claim release.
        let mut handoff = Vec::new();
        for i in self.policy.report_indices() {
            if self.owned[i] && !owned[i] {
                if self.report_needs_handoff_clear(i) {
                    let mut packet = clear[i];
                    if !sanitize_packet(self.policy, i, &mut packet) {
                        return Err("Native HID policy violation".into());
                    }
                    self.write_timed(&packet)?;
                    self.writes += 1;
                }
                handoff.push(i);
            }
        }
        for i in &handoff {
            self.schedule.last[*i] = None;
            self.schedule.active_at[*i] = None;
            self.schedule.pending[*i] = None;
            self.schedule.retry_at[*i] = None;
            if *i >= 3 {
                self.schedule.pulsing_since[*i - 3] = None;
            }
        }
        for i in self.policy.report_indices() {
            self.owned[i] = owned[i];
        }
        // R4 keeps per-trigger ownership for masking bytes 4/5, although it
        // has no separate trigger report index.
        if self.policy == Policy::R4 {
            self.owned[3] = owned[3];
            self.owned[4] = owned[4];
        } else if self.policy == Policy::G4 {
            self.owned[3] = false;
            self.owned[4] = false;
        }
        if lost_combined {
            // A pending R4/G4 combined release retry must not survive a handoff
            // to the game. Even an all-zero 0x16 is forbidden after ownership
            // moves away from the application.
            self.schedule.combined = CombinedSchedule::default();
        }
        Ok(())
    }

    fn report_needs_handoff_clear(&self, i: usize) -> bool {
        if i == 2 && self.bridge && matches!(self.policy, Policy::R4 | Policy::G4) {
            let c = &self.schedule.combined;
            c.last.is_some_and(|packet| !silent(2, &packet))
                || c.retry_at.iter().any(Option::is_some)
        } else {
            self.schedule.last[i].is_some_and(|packet| !silent(i, &packet))
                || self.schedule.retry_at[i].is_some()
        }
    }

    pub fn discard_pending(&mut self) {
        self.schedule.pending = [None; 5];
        self.schedule.combined.pending_grip = None;
    }
    pub fn open(path: &str, product: u16) -> Result<Self> {
        Self::open_impl(path, product, false)
    }
    pub fn open_bridge(path: &str, product: u16) -> Result<Self> {
        Self::open_impl(path, product, true)
    }
    fn open_impl(path: &str, product: u16, bridge: bool) -> Result<Self> {
        let capability = capability::lookup_identity(product, path)
            .ok_or_else(|| "Unsupported native motor product".to_string())?;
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
            policy: capability.policy,
            bridge,
            output: OutputWriter::Hid(BoundedHid::new(file)?),
            timings: Timing::default(),
            needs_zero: true,
            owned: [true; 5],
            schedule: Schedule::default(),
            writes: 0,
            command_counts: [0; 4],
            #[cfg(test)]
            fail_next_write: false,
        })
    }
    #[cfg(test)]
    pub(super) fn test_motors(product: u16, bridge: bool) -> Self {
        let capability = capability::lookup(product).unwrap();
        Self {
            policy: capability.policy,
            bridge,
            output: OutputWriter::Record(Vec::new()),
            timings: Timing::default(),
            needs_zero: true,
            owned: [true; 5],
            schedule: Schedule::default(),
            writes: 0,
            command_counts: [0; 4],
            #[cfg(test)]
            fail_next_write: false,
        }
    }
    #[cfg(test)]
    pub(super) fn recorded(&self) -> &[[u8; 64]] {
        match &self.output {
            OutputWriter::Record(log) => log,
            _ => panic!("test motors must use the recording sink"),
        }
    }
    #[cfg(test)]
    fn fail_next_write(&mut self) {
        self.fail_next_write = true;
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
        let now = Instant::now();
        if self.bridge {
            return self.drive_bridge_at(levels, trigger, trigger_mode, now);
        }
        let mut packets = policy_reports(self.policy, levels, trigger, trigger_mode);
        if self.policy == Policy::R4 {
            if !self.owned[3] {
                packets[2][4] = 0;
            }
            if !self.owned[4] {
                packets[2][5] = 0;
            }
        }
        for i in self.policy.report_indices() {
            if !self.owned[i] {
                continue;
            }
            let mut packet = packets[i];
            if !sanitize_packet(self.policy, i, &mut packet) {
                continue;
            }
            if let Some(next) = self.schedule.next(i, packet, now) {
                self.write_policy_packet(i, &next, now)?;
            }
        }
        Ok(())
    }
    pub(super) fn drive_bridge_at(
        &mut self,
        levels: [u8; 6],
        trigger: [[u8; 3]; 2],
        trigger_mode: [u8; 2],
        now: Instant,
    ) -> Result<()> {
        let policy = self.policy;
        let packets = policy_reports(policy, levels, trigger, trigger_mode);
        if matches!(policy, Policy::R4 | Policy::G4) {
            if !self.owned[2] {
                return Ok(());
            }
            let mut packet = packets[2];
            if policy == Policy::R4 {
                if !self.owned[3] {
                    packet[4] = 0;
                }
                if !self.owned[4] {
                    packet[5] = 0;
                }
            }
            let next = self.schedule.next_combined(policy, packet, now);
            if let Some(next) = next {
                self.write_policy_packet(2, &next, now)?;
            }
            return Ok(());
        }
        for i in policy.report_indices() {
            if !self.owned[i] {
                continue;
            }
            if let Some(next) = self.schedule.next(i, packets[i], now) {
                self.write_policy_packet(i, &next, now)?;
            }
        }
        Ok(())
    }
    fn write_policy_packet(&mut self, index: usize, packet: &[u8; 64], now: Instant) -> Result<()> {
        let mut packet = *packet;
        if !sanitize_packet(self.policy, index, &mut packet) {
            return Err("Native HID policy violation".into());
        }
        self.needs_zero = true;
        self.write_timed(&packet)?;
        self.writes += 1;
        if self.bridge && matches!(self.policy, Policy::R4 | Policy::G4) {
            self.schedule.record_combined(self.policy, packet, now);
        } else {
            self.schedule.record(index, packet, now);
        }
        Ok(())
    }
    // Poll an input report on the same bounded, identity-checked handle as
    // motor writes. Never switch modes or update controller configuration.
    pub(super) fn query_motion(&mut self) -> Result<()> {
        if !self.policy.allows_opcode(0x35) {
            return Ok(());
        }
        let mut report = [0u8; 64];
        report[..2].copy_from_slice(&[2, 0x35]);
        self.write_timed(&report)
    }

    fn write_timed(&mut self, packet: &[u8; 64]) -> Result<()> {
        #[cfg(test)]
        if self.fail_next_write {
            self.fail_next_write = false;
            return Err("injected native write failure".into());
        }
        let stamp = Instant::now();
        let result = self.output.write(packet);
        self.timings.add(stamp.elapsed());
        if result.is_ok() {
            let slot = match packet[1] {
                0x76 => Some(0),
                0x16 => Some(1),
                0x56 => Some(2),
                0x35 => Some(3),
                _ => None,
            };
            if let Some(slot) = slot {
                self.command_counts[slot] += 1;
            }
        }
        result
    }

    pub fn emit_timing(&mut self) {
        self.timings.emit("hid_write");
    }

    pub fn silence(&mut self) -> Result<()> {
        self.silence_at(Instant::now())
    }
    fn silence_at(&mut self, now: Instant) -> Result<()> {
        self.schedule.pulsing_since = [None; 2];
        if !self.needs_zero {
            return Ok(());
        }
        let mut error = None;
        let policy = self.policy;
        let clear = policy_reports(policy, [0; 6], [[0; 3]; 2], [0; 2]);
        for i in policy.report_indices() {
            if !self.owned[i] {
                continue;
            }
            let mut packet = clear[i];
            if !sanitize_packet(policy, i, &mut packet) {
                continue;
            }
            match self.write_timed(&packet) {
                Ok(()) => {
                    if self.bridge && matches!(policy, Policy::R4 | Policy::G4) {
                        self.schedule.record_combined(policy, packet, now);
                    } else {
                        self.schedule.record(i, packet, now);
                    }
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
        self.finish_at(Instant::now())
    }
    pub(super) fn finish_at(&mut self, now: Instant) -> Result<()> {
        self.silence_at(now)?;
        self.flush_releases_at(now, true)
    }

    fn flush_releases(&mut self, final_tick: bool) -> Result<()> {
        self.flush_releases_at(Instant::now(), final_tick)
    }
    fn flush_releases_at(&mut self, now: Instant, final_tick: bool) -> Result<()> {
        let mut error = None;
        if self.bridge && matches!(self.policy, Policy::R4 | Policy::G4) {
            let policy = self.policy;
            if self.output.poisoned() {
                return Ok(());
            }
            if !self.owned[2] {
                return Ok(());
            }
            if let Some(packet) = self.schedule.combined_release(policy, now, final_tick) {
                let mut packet = packet;
                if sanitize_packet(policy, 2, &mut packet) {
                    match self.write_timed(&packet) {
                        Ok(()) => {
                            self.schedule.record_combined(policy, packet, now);
                            self.writes += 1;
                        }
                        Err(e) => error = Some(e),
                    }
                }
            }
            return error.map_or(Ok(()), Err);
        }
        for i in 3..5 {
            if !self.owned[i] || self.output.poisoned() {
                continue;
            }
            if let Some(packet) = self.schedule.release(i, now, final_tick) {
                let mut packet = packet;
                if !sanitize_packet(self.policy, i, &mut packet) {
                    continue;
                }
                match self.write_timed(&packet) {
                    Ok(()) => {
                        self.schedule.record(i, packet, now);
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
    pub(super) fn take_command_counts(&mut self) -> [u64; 4] {
        std::mem::take(&mut self.command_counts)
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
    combined: CombinedSchedule,
}

// R4/G4 share report index 2 between both grips and both triggers. Keep one
// physical timeline with release priority and per-side trigger retries.
#[derive(Default)]
struct CombinedSchedule {
    last: Option<[u8; 64]>,
    normal_at: Option<Instant>,
    pending_grip: Option<[u8; 2]>,
    retry_at: [Option<Instant>; 2],
    pulse_since: [Option<Instant>; 2],
    bypass: bool,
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
        self.combined.pending_grip = None;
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

    fn next_combined(&mut self, policy: Policy, mut p: [u8; 64], now: Instant) -> Option<[u8; 64]> {
        let c = &mut self.combined;
        c.bypass = false;
        let input_triggers = [p[4], p[5]];
        if policy == Policy::R4 {
            for side in 0..2 {
                if input_triggers[side] == 0 {
                    c.pulse_since[side] = None;
                } else {
                    let since = *c.pulse_since[side].get_or_insert(now);
                    if now.duration_since(since) >= Duration::from_millis(650) {
                        p[4 + side] = 0;
                    }
                }
            }
        } else {
            p[4..6].fill(0);
        }
        let last = c.last;
        let limited = c
            .normal_at
            .is_some_and(|at| now.duration_since(at) < Duration::from_millis(16));
        let release = last.is_some_and(|last| (2..6).any(|j| p[j] == 0 && last[j] != 0));
        if release {
            let mut q = p;
            c.pending_grip = None;
            if limited && let Some(last) = last {
                for j in 2..6 {
                    if q[j] > last[j] {
                        q[j] = last[j];
                    }
                }
            }
            for side in 0..2 {
                if c.retry_at[side].is_some_and(|at| now >= at) && input_triggers[side] == 0 {
                    c.retry_at[side] = None;
                }
            }
            c.bypass = true;
            return Some(q);
        }
        let mut due = [false; 2];
        for side in 0..2 {
            due[side] = c.retry_at[side].is_some_and(|at| now >= at) && input_triggers[side] == 0;
        }
        if due.iter().any(|due| *due) {
            let mut q = p;
            for side in 0..2 {
                if due[side] {
                    q[4 + side] = 0;
                    c.retry_at[side] = None;
                }
            }
            if limited && let Some(last) = last {
                for j in 2..6 {
                    if q[j] > last[j] {
                        q[j] = last[j];
                    }
                }
            }
            c.bypass = true;
            return Some(q);
        }
        if limited && let Some(last) = last {
            let entry = c.pending_grip.get_or_insert([0; 2]);
            for side in 0..2 {
                if p[2 + side] > last[2 + side] && p[2 + side] > 0 {
                    entry[side] = entry[side].max(p[2 + side]);
                }
                if p[2 + side] == 0 {
                    entry[side] = 0;
                }
            }
            if *entry == [0, 0] {
                c.pending_grip = None;
            }
            return None;
        }
        let mut q = p;
        if let Some(pending) = c.pending_grip.take() {
            for side in 0..2 {
                if q[2 + side] > 0 {
                    q[2 + side] = q[2 + side].max(pending[side]);
                }
            }
        }
        if last == Some(q) {
            return None;
        }
        Some(q)
    }

    fn record_combined(&mut self, policy: Policy, p: [u8; 64], now: Instant) {
        let c = &mut self.combined;
        let prev = c.last;
        c.pending_grip = None;
        let has_nonzero = (2..6).any(|j| p[j] != 0);
        let increased = prev.is_none_or(|prev| (2..6).any(|j| p[j] > prev[j]));
        if (!c.bypass && has_nonzero) || (c.bypass && increased) {
            c.normal_at = Some(now);
        }
        c.bypass = false;
        if policy == Policy::R4 {
            for side in 0..2 {
                let before = prev.map_or(0, |prev| prev[4 + side]);
                let after = p[4 + side];
                if before != 0 && after == 0 {
                    c.retry_at[side] = Some(now + Duration::from_millis(32));
                } else if after != 0 {
                    c.retry_at[side] = None;
                }
            }
        } else {
            c.retry_at = [None; 2];
        }
        c.last = Some(p);
    }

    fn combined_release(
        &mut self,
        _policy: Policy,
        now: Instant,
        final_tick: bool,
    ) -> Option<[u8; 64]> {
        let c = &mut self.combined;
        let due = [0usize, 1]
            .into_iter()
            .any(|side| c.retry_at[side].is_some_and(|at| final_tick || now >= at));
        if !due {
            return None;
        }
        for slot in &mut c.retry_at {
            if slot.is_some_and(|at| final_tick || now >= at) {
                *slot = None;
            }
        }
        let mut packet = [0u8; 64];
        packet[..2].copy_from_slice(&[2, 0x16]);
        c.bypass = true;
        Some(packet)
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
    let capability = capability::lookup_identity(product, path)
        .ok_or_else(|| "Unsupported native motor product".to_string())?;
    if !capability.supports_channel(channel) {
        return Err("Invalid motor channel".into());
    }
    let mut motors = NativeMotors::open(path, product)?;
    let mut levels = [0; 6];
    levels[channel] = if channel >= 4 && capability.policy.game_force() {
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
            let layout = capability::layout(pid).unwrap();
            assert_eq!(layout_indices(layout), indices);
            let data = layout_reports(layout, levels, [[3, 12, 20]; 2], [2; 2]);
            let clear = layout_reports(layout, [0; 6], [[0; 3]; 2], [0; 2]);
            if layout == Layout::Rumble {
                assert_eq!(data[2][..6], [2, 0x16, 12, 13, 14, 15]);
            } else {
                assert_eq!(data[2][..6], [2, 0x16, 12, 13, 0, 0]);
            }
            for i in layout_indices(layout) {
                assert!(!silent(i, &data[i]));
                assert!(silent(i, &clear[i]));
            }
        }
        assert!(capability::layout(0xffff).is_none());
    }

    fn grips(left: u8, right: u8) -> [u8; 64] {
        packets([0, 0, left, right, 0, 0], [[0; 3]; 2], [false; 2])[2]
    }

    #[test]
    fn split_mode_leaves_grips_to_game_and_native_mode_owns_nothing() {
        let mixed = [true, true, false, false, true, true];
        assert_eq!(
            audio_reports(Policy::S6, mixed),
            [true, true, false, true, true]
        );
        assert_eq!(audio_reports(Policy::F4, [false; 6]), [false; 5]);
        // R4 triggers share 0x16 and cannot claim it while the grips are
        // game-owned; G4 triggers never claim it.
        assert_eq!(
            audio_reports(Policy::R4, mixed),
            [false, false, false, false, false]
        );
        assert_eq!(
            audio_reports(Policy::R4, [false, false, true, true, false, false]),
            [false, false, true, false, false]
        );
        assert!(!audio_reports(Policy::G4, mixed)[2]);
        assert!(audio_reports(Policy::R4, [false, false, true, true, true, true])[2]);
    }

    #[test]
    fn full_mode_split_never_writes_grip_report_for_s6_or_f4() {
        let started = Instant::now();
        for (pid, shoulders) in [(0x5174, true), (0x515f, false)] {
            let mut motors = NativeMotors::test_motors(pid, false);
            let split = [true, true, false, false, true, true];
            // start: game owns 0x16, audio owns only the independent accents.
            motors.route_audio(split).unwrap();
            motors
                .drive([90, 80, 0, 0, 200, 210], [[3, 20, 20]; 2], [false; 2])
                .unwrap();
            // update: a repeated ownership update must not clear or claim the grip.
            motors.route_audio(split).unwrap();
            motors
                .drive([40, 50, 0, 0, 120, 140], [[3, 18, 22]; 2], [false; 2])
                .unwrap();
            // stop: finish clears only reports this worker owns.
            motors.finish_at(started + Duration::from_secs(1)).unwrap();
            let packets = motors.recorded();
            assert!(!packets.is_empty(), "{pid:04X}");
            assert!(
                packets.iter().all(|packet| packet[1] != 0x16),
                "{pid:04X} wrote the game-owned grip report: {packets:?}"
            );
            assert!(packets.iter().any(|packet| packet[1] == 0x56));
            assert_eq!(
                packets.iter().any(|packet| packet[1] == 0x76),
                shoulders,
                "{pid:04X}"
            );
        }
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
        let layout = capability::layout(0x5194).unwrap();
        assert_eq!(layout, Layout::Rumble);
        assert_eq!(layout_indices(layout), 2..3);
        for levels in [
            [0, 0, 255, 0, 0, 0],
            [0, 0, 0, 255, 0, 0],
            [0, 0, 255, 255, 0, 0],
            [0, 0, 0, 0, 255, 0],
            [0, 0, 0, 0, 0, 255],
            [0, 0, 255, 255, 255, 255],
        ] {
            let report = layout_reports(layout, levels, [[0; 3]; 2], [0; 2]);
            assert_eq!(
                report[2][..6],
                [2, 0x16, levels[2], levels[3], levels[4], levels[5]]
            );
            assert!(report[2][6..].iter().all(|&b| b == 0));
        }
        // Only the Rumble grip report is owned and driven; other indices are never sent.
        assert_eq!(layout_indices(layout).collect::<Vec<_>>(), vec![2]);
        let clear = layout_reports(layout, [0; 6], [[0; 3]; 2], [0; 2]);
        assert!(silent(2, &clear[2]));
        // Dedup, rate limit, immediate release, fast swap and pending peak.
        let mut s = Schedule::default();
        let t = Instant::now();
        let on = layout_reports(layout, [0, 0, 200, 0, 0, 0], [[0; 3]; 2], [0; 2])[2];
        let right = layout_reports(layout, [0, 0, 0, 180, 0, 0], [[0; 3]; 2], [0; 2])[2];
        let off = layout_reports(layout, [0; 6], [[0; 3]; 2], [0; 2])[2];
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

    #[test]
    fn sch_01_r4_combined_schedule_partial_release_retry_and_exit() {
        let t = Instant::now();
        let mut motors = NativeMotors::test_motors(0x5191, true);
        let drive = |motors: &mut NativeMotors, ms: u64, levels: [u8; 6]| {
            motors
                .drive_bridge_at(levels, [[0; 3]; 2], [0; 2], t + Duration::from_millis(ms))
                .unwrap();
        };
        drive(&mut motors, 0, [0, 0, 30, 40, 48, 0]);
        assert_eq!(motors.recorded().len(), 1);
        assert_eq!(&motors.recorded()[0][..6], &[2, 0x16, 30, 40, 48, 0]);

        drive(&mut motors, 4, [0, 0, 60, 40, 0, 32]);
        assert_eq!(motors.recorded().len(), 2);
        assert_eq!(&motors.recorded()[1][..6], &[2, 0x16, 30, 40, 0, 0]);

        drive(&mut motors, 16, [0, 0, 60, 40, 0, 32]);
        assert_eq!(motors.recorded().len(), 3);
        assert_eq!(&motors.recorded()[2][..6], &[2, 0x16, 60, 40, 0, 32]);

        // t=36 left retry uses the current right/grip target, not the old packet.
        drive(&mut motors, 36, [0, 0, 50, 40, 0, 32]);
        assert_eq!(motors.recorded().len(), 4);
        assert_eq!(&motors.recorded()[3][..6], &[2, 0x16, 50, 40, 0, 32]);

        motors.finish_at(t + Duration::from_millis(40)).unwrap();
        assert!(motors.recorded().iter().all(|p| p[0] == 2 && p[1] == 0x16));
        let last = motors.recorded().last().unwrap();
        assert_eq!(last[..6], [2, 0x16, 0, 0, 0, 0]);
        assert!(last[6..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn sch_01_reactivation_cancels_old_retry_and_pending_peak_is_bounded() {
        let t = Instant::now();
        let mut motors = NativeMotors::test_motors(0x5191, true);
        let drive = |motors: &mut NativeMotors, ms: u64, levels: [u8; 6]| {
            motors
                .drive_bridge_at(levels, [[0; 3]; 2], [0; 2], t + Duration::from_millis(ms))
                .unwrap();
        };
        drive(&mut motors, 0, [0, 0, 30, 40, 48, 0]);
        drive(&mut motors, 4, [0, 0, 30, 40, 0, 0]);
        assert_eq!(&motors.recorded()[1][..6], &[2, 0x16, 30, 40, 0, 0]);
        // Reactivate left before the 36 ms retry. The old retry is cancelled.
        drive(&mut motors, 32, [0, 0, 30, 40, 40, 0]);
        assert_eq!(&motors.recorded()[2][..6], &[2, 0x16, 30, 40, 40, 0]);
        drive(&mut motors, 36, [0, 0, 30, 40, 40, 0]);
        assert_eq!(motors.recorded().len(), 3);

        // A short grip peak is retained while the 16 ms window is active.
        let mut grips = NativeMotors::test_motors(0x5191, true);
        let drive_grip = |motors: &mut NativeMotors, ms: u64, levels: [u8; 6]| {
            motors
                .drive_bridge_at(levels, [[0; 3]; 2], [0; 2], t + Duration::from_millis(ms))
                .unwrap();
        };
        drive_grip(&mut grips, 0, [0, 0, 30, 40, 0, 0]);
        drive_grip(&mut grips, 4, [0, 0, 60, 40, 0, 0]);
        assert_eq!(grips.recorded().len(), 1);
        drive_grip(&mut grips, 16, [0, 0, 50, 40, 0, 0]);
        assert_eq!(&grips.recorded()[1][..6], &[2, 0x16, 60, 40, 0, 0]);
    }

    #[test]
    fn out_01_every_pid_writes_only_policy_allowed_bytes() {
        for entry in capability::capabilities() {
            let mut motors = NativeMotors::test_motors(entry.pid, true);
            let t = Instant::now();
            let policy = entry.policy;
            motors
                .drive_bridge_at([255; 6], [[40, 80, 12]; 2], [2; 2], t)
                .unwrap();
            let _ = motors.finish_at(t + Duration::from_millis(1));
            assert!(!motors.recorded().is_empty(), "{:04X}", entry.pid);
            for packet in motors.recorded() {
                assert_eq!(packet[0], 2, "{:04X}", entry.pid);
                let opcode = packet[1];
                assert!(
                    policy.allows_opcode(opcode),
                    "{:04X} policy {:?} wrote opcode {opcode:02X}",
                    entry.pid,
                    policy
                );
                let index = match opcode {
                    0x76 => {
                        assert_eq!(packet[2], 1);
                        assert!(matches!(packet[3], 4 | 5));
                        (packet[3] - 4) as usize
                    }
                    0x16 => 2,
                    0x56 => {
                        assert!(packet[2] <= 1);
                        3 + packet[2] as usize
                    }
                    _ => panic!("unexpected opcode {opcode:02X}"),
                };
                assert!(policy.report_indices().contains(&index));
                match opcode {
                    0x76 => assert!(packet[5..].iter().all(|byte| *byte == 0)),
                    0x16 => {
                        assert!(packet[6..].iter().all(|byte| *byte == 0));
                        if policy.game_force() || policy == Policy::G4 {
                            assert_eq!(&packet[4..6], &[0, 0]);
                        }
                    }
                    0x56 => assert!(packet[8..].iter().all(|byte| *byte == 0)),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn policy_sanitizer_never_writes_unsupported_zero_packets() {
        let mut packet = [0u8; 64];
        packet[..6].copy_from_slice(&[2, 0x16, 10, 20, 30, 40]);
        let mut g4 = packet;
        assert!(sanitize_packet(Policy::G4, 2, &mut g4));
        assert_eq!(&g4[..6], &[2, 0x16, 10, 20, 0, 0]);
        let mut r4 = packet;
        assert!(sanitize_packet(Policy::R4, 2, &mut r4));
        assert_eq!(&r4[..6], &[2, 0x16, 10, 20, 30, 40]);
        let mut f4 = packet;
        assert!(sanitize_packet(Policy::F4, 2, &mut f4));
        assert_eq!(&f4[..6], &[2, 0x16, 10, 20, 0, 0]);
        let mut trigger = [0u8; 64];
        trigger[..3].copy_from_slice(&[2, 0x56, 0]);
        assert!(!sanitize_packet(Policy::R4, 3, &mut trigger));
        assert!(!sanitize_packet(Policy::G4, 3, &mut trigger));
        assert!(!sanitize_packet(Policy::F4, 0, &mut trigger));
        let mut shoulder = [0u8; 64];
        shoulder[..5].copy_from_slice(&[2, 0x76, 1, 4, 9]);
        assert!(!sanitize_packet(Policy::F4, 0, &mut shoulder));
        assert!(sanitize_packet(Policy::S6, 0, &mut shoulder));
    }

    #[test]
    fn r2_unwritten_short_pulse_never_cancels_release_retry() {
        let t = Instant::now();
        for right in [false, true] {
            let mut motors = NativeMotors::test_motors(0x5191, true);
            let drive = |motors: &mut NativeMotors, ms: u64, left: u8, right_level: u8| {
                let levels = if right {
                    [0, 0, 30, 40, right_level, left]
                } else {
                    [0, 0, 30, 40, left, right_level]
                };
                motors
                    .drive_bridge_at(levels, [[0; 3]; 2], [0; 2], t + Duration::from_millis(ms))
                    .unwrap();
            };
            drive(&mut motors, 0, 48, 0);
            drive(&mut motors, 4, 0, 0);
            drive(&mut motors, 8, 24, 0);
            drive(&mut motors, 12, 0, 0);
            drive(&mut motors, 16, 0, 0);
            drive(&mut motors, 32, 0, 0);
            drive(&mut motors, 36, 0, 0);
            drive(&mut motors, 40, 0, 0);
            let packets: Vec<Vec<u8>> = motors
                .recorded()
                .iter()
                .map(|packet| packet[..6].to_vec())
                .collect();
            let active = if right {
                vec![2, 0x16, 30, 40, 0, 48]
            } else {
                vec![2, 0x16, 30, 40, 48, 0]
            };
            assert_eq!(
                packets,
                vec![
                    active,
                    vec![2, 0x16, 30, 40, 0, 0],
                    vec![2, 0x16, 30, 40, 0, 0]
                ],
                "right={right}"
            );
            assert!(
                motors
                    .recorded()
                    .iter()
                    .all(|packet| packet[4 + usize::from(right)] != 24),
                "rate-limited 24 must never be written"
            );
        }
    }

    #[test]
    fn r2_retry_keeps_the_active_side_and_exits_zero() {
        let t = Instant::now();
        let mut motors = NativeMotors::test_motors(0x5191, true);
        let drive = |motors: &mut NativeMotors, ms: u64, levels: [u8; 6]| {
            motors
                .drive_bridge_at(levels, [[0; 3]; 2], [0; 2], t + Duration::from_millis(ms))
                .unwrap();
        };
        drive(&mut motors, 0, [0, 0, 30, 40, 48, 32]);
        drive(&mut motors, 4, [0, 0, 30, 40, 0, 32]);
        drive(&mut motors, 36, [0, 0, 30, 40, 0, 32]);
        assert_eq!(
            motors.recorded()[2][..6],
            [2, 0x16, 30, 40, 0, 32],
            "retry must keep the other side and current grips"
        );

        let mut exiting = NativeMotors::test_motors(0x5191, true);
        let drive_exit = |motors: &mut NativeMotors, ms: u64, levels: [u8; 6]| {
            motors
                .drive_bridge_at(levels, [[0; 3]; 2], [0; 2], t + Duration::from_millis(ms))
                .unwrap();
        };
        drive_exit(&mut exiting, 0, [0, 0, 30, 40, 48, 0]);
        drive_exit(&mut exiting, 4, [0, 0, 30, 40, 0, 0]);
        drive_exit(&mut exiting, 8, [0, 0, 30, 40, 24, 0]);
        exiting.finish_at(t + Duration::from_millis(10)).unwrap();
        let recorded = exiting.recorded();
        assert_eq!(
            &recorded[..2],
            &[
                {
                    let mut p = [0; 64];
                    p[..6].copy_from_slice(&[2, 0x16, 30, 40, 48, 0]);
                    p
                },
                {
                    let mut p = [0; 64];
                    p[..6].copy_from_slice(&[2, 0x16, 30, 40, 0, 0]);
                    p
                }
            ]
        );
        assert!(recorded.iter().skip(2).all(|packet| packet[2..6] == [0; 4]));
        assert!(recorded.iter().all(|packet| packet[4] != 24));
    }

    #[test]
    fn standalone_policy_guard_masks_g4_and_f4_and_never_clears_game_grip() {
        let t = Instant::now();
        for (pid, policy) in [
            (0x5126, Policy::G4),
            (0x515F, Policy::F4),
            (0x5191, Policy::R4),
            (0x5174, Policy::S6),
        ] {
            let mut motors = NativeMotors::test_motors(pid, false);
            motors.route_audio([true; 6]).unwrap();
            motors
                .drive_modes([255; 6], [[40, 80, 20]; 2], [2; 2])
                .unwrap();
            motors.finish_at(t + Duration::from_millis(1)).unwrap();
            assert!(!motors.recorded().is_empty(), "{pid:04X}");
            for packet in motors.recorded() {
                assert_eq!(packet[0], 2, "{pid:04X}");
                assert!(policy.allows_opcode(packet[1]), "{pid:04X}");
                match packet[1] {
                    0x16 => assert!(packet[6..].iter().all(|byte| *byte == 0), "{pid:04X}"),
                    0x76 => assert!(packet[5..].iter().all(|byte| *byte == 0), "{pid:04X}"),
                    0x56 => assert!(packet[8..].iter().all(|byte| *byte == 0), "{pid:04X}"),
                    _ => {}
                }
                if policy == Policy::G4 {
                    assert_eq!(packet[1], 0x16, "{pid:04X}");
                    assert_eq!(&packet[4..6], &[0, 0], "{pid:04X}");
                }
                if policy == Policy::F4 {
                    assert_ne!(packet[1], 0x76, "{pid:04X}");
                }
                if policy == Policy::R4 {
                    assert_eq!(packet[1], 0x16, "{pid:04X}");
                }
            }
        }

        // R4 with grips game-owned must not write 0x16 at startup or update,
        // even when forged trigger levels remain in the settings snapshot.
        let mut r4 = NativeMotors::test_motors(0x5191, false);
        r4.route_audio([false, false, false, false, true, true])
            .unwrap();
        r4.drive_modes([255; 6], [[40, 80, 20]; 2], [2; 2]).unwrap();
        r4.finish_at(t + Duration::from_millis(1)).unwrap();
        assert!(r4.recorded().iter().all(|packet| packet[1] != 0x16));

        for pid in [0x5174, 0x515F] {
            let mut motors = NativeMotors::test_motors(pid, false);
            motors.route_audio([true; 6]).unwrap();
            motors
                .drive_modes([0, 0, 200, 180, 0, 0], [[0; 3]; 2], [2; 2])
                .unwrap();
            let before = motors.recorded().len();
            motors
                .route_audio([true, true, false, false, true, true])
                .unwrap();
            let handoff = &motors.recorded()[before..];
            assert_eq!(handoff.len(), 1, "{pid:04X} handoff clear");
            assert_eq!(handoff[0][1], 0x16, "{pid:04X} handoff clear");
            assert!(
                handoff[0][2..].iter().all(|byte| *byte == 0),
                "{pid:04X} handoff clear must be zero"
            );
            let after_handoff = motors.recorded().len();
            motors
                .route_audio([true, true, false, false, true, true])
                .unwrap();
            motors
                .drive_modes([0, 0, 200, 180, 120, 140], [[0; 3]; 2], [2; 2])
                .unwrap();
            motors.finish_at(t + Duration::from_secs(1)).unwrap();
            assert!(
                motors.recorded()[after_handoff..]
                    .iter()
                    .all(|packet| packet[1] != 0x16),
                "{pid:04X} wrote 0x16 after game ownership handoff"
            );
        }
    }

    #[test]
    fn standalone_r4_trigger_bytes_require_trigger_ownership() {
        let mut motors = NativeMotors::test_motors(0x5191, false);
        motors
            .route_audio([false, false, true, true, false, false])
            .unwrap();
        motors
            .drive_modes([255; 6], [[40, 80, 20]; 2], [2; 2])
            .unwrap();
        assert!(!motors.recorded().is_empty());
        assert!(
            motors
                .recorded()
                .iter()
                .all(|packet| packet[1] == 0x16 && packet[4..6] == [0, 0])
        );
    }

    #[test]
    fn active_grip_close_handoff_clears_once_and_never_retries() {
        let t = Instant::now();
        for pid in [0x5174, 0x515F, 0x5191, 0x5126] {
            let mut motors = NativeMotors::test_motors(pid, false);
            motors.route_audio([true; 6]).unwrap();
            motors
                .drive_modes([0, 0, 200, 180, 120, 140], [[3, 20, 20]; 2], [2; 2])
                .unwrap();
            let before = motors.recorded().len();
            // Closing the grip (or handing it to the game) is an ownership
            // handoff. It may clear the report it actually activated exactly
            // once, while still owning it.
            motors
                .route_audio([true, true, false, false, true, true])
                .unwrap();
            let handoff = &motors.recorded()[before..];
            assert_eq!(handoff.len(), 1, "{pid:04X} handoff clear");
            assert_eq!(handoff[0][1], 0x16, "{pid:04X}");
            assert!(
                handoff[0][2..].iter().all(|byte| *byte == 0),
                "{pid:04X} handoff clear must be zero"
            );
            let after_handoff = motors.recorded().len();
            // Repeated ownership updates, drives and finish must never touch
            // 0x16 again after the handoff.
            motors
                .route_audio([true, true, false, false, true, true])
                .unwrap();
            motors
                .drive_modes([255; 6], [[40, 80, 20]; 2], [2; 2])
                .unwrap();
            motors.finish_at(t + Duration::from_secs(1)).unwrap();
            assert!(
                motors.recorded()[after_handoff..]
                    .iter()
                    .all(|packet| packet[1] != 0x16),
                "{pid:04X} wrote 0x16 after handoff"
            );
        }
        for pid in [0x5191, 0x5126] {
            let mut motors = NativeMotors::test_motors(pid, false);
            motors.route_audio([false; 6]).unwrap();
            motors
                .drive_modes([255; 6], [[40, 80, 20]; 2], [2; 2])
                .unwrap();
            motors.finish_at(t + Duration::from_secs(1)).unwrap();
            assert!(
                motors.recorded().iter().all(|packet| packet[1] != 0x16),
                "{pid:04X} initial split wrote 0x16"
            );
        }
    }

    #[test]
    fn failed_handoff_clear_keeps_ownership_and_cleanup_responsibility() {
        let t = Instant::now();
        let mut motors = NativeMotors::test_motors(0x5174, false);
        motors.route_audio([true; 6]).unwrap();
        motors
            .drive_modes([0, 0, 200, 180, 0, 0], [[0; 3]; 2], [2; 2])
            .unwrap();
        let before = motors.recorded().len();
        motors.fail_next_write();
        assert!(
            motors
                .route_audio([true, true, false, false, true, true])
                .is_err()
        );
        assert_eq!(
            motors.recorded().len(),
            before,
            "failed clear must not be recorded as a successful handoff"
        );
        // Ownership was not handed off on failure; finish must still perform
        // the old-owner cleanup and confirm it.
        motors.finish_at(t + Duration::from_secs(1)).unwrap();
        let cleanup = &motors.recorded()[before..];
        assert!(
            cleanup
                .iter()
                .any(|packet| packet[1] == 0x16 && packet[2..].iter().all(|byte| *byte == 0)),
            "failed handoff lost the old cleanup responsibility"
        );
    }

    #[test]
    fn bridge_r4_combined_report_respects_grip_ownership_and_trigger_mask() {
        let t = Instant::now();
        let mut game_owned = NativeMotors::test_motors(0x5191, true);
        game_owned
            .route_audio([false, false, false, false, true, true])
            .unwrap();
        game_owned
            .drive_modes([0, 0, 0, 0, 200, 210], [[3, 20, 20]; 2], [2; 2])
            .unwrap();
        game_owned.finish_at(t + Duration::from_millis(1)).unwrap();
        assert!(game_owned.recorded().iter().all(|packet| packet[1] != 0x16));

        let mut grip_only = NativeMotors::test_motors(0x5191, true);
        grip_only
            .route_audio([false, false, true, true, false, false])
            .unwrap();
        grip_only
            .drive_modes([0, 0, 100, 110, 200, 210], [[3, 20, 20]; 2], [2; 2])
            .unwrap();
        assert!(!grip_only.recorded().is_empty());
        assert!(
            grip_only
                .recorded()
                .iter()
                .all(|packet| packet[1] == 0x16 && packet[4..6] == [0, 0])
        );

        let mut with_triggers = NativeMotors::test_motors(0x5191, true);
        with_triggers
            .route_audio([false, false, true, true, true, true])
            .unwrap();
        with_triggers
            .drive_modes([0, 0, 100, 110, 200, 210], [[3, 20, 20]; 2], [2; 2])
            .unwrap();
        assert!(
            with_triggers
                .recorded()
                .iter()
                .any(|packet| packet[1] == 0x16 && packet[4..6] == [200, 210])
        );
    }

    #[test]
    fn bridge_r4_pending_release_retry_is_dropped_when_grip_handoff_occurs() {
        let t = Instant::now();
        let mut motors = NativeMotors::test_motors(0x5191, true);
        motors
            .route_audio([false, false, true, true, true, true])
            .unwrap();
        motors
            .drive_modes([0, 0, 100, 110, 200, 210], [[3, 20, 20]; 2], [2; 2])
            .unwrap();
        // Releasing the triggers arms the 32 ms retry in CombinedSchedule.
        motors
            .drive_modes([0, 0, 100, 110, 0, 0], [[3, 20, 20]; 2], [2; 2])
            .unwrap();
        let before_handoff = motors.recorded().len();
        // Hand the shared report back to the game before that retry fires.
        motors
            .route_audio([false, false, false, false, true, true])
            .unwrap();
        let handoff = &motors.recorded()[before_handoff..];
        assert_eq!(handoff.len(), 1, "exactly one old-ownership clear");
        assert_eq!(handoff[0][1], 0x16);
        assert!(handoff[0][2..].iter().all(|byte| *byte == 0));
        let after_handoff = motors.recorded().len();
        motors.poll_releases().unwrap();
        motors.finish_at(t + Duration::from_secs(1)).unwrap();
        assert!(
            motors.recorded()[after_handoff..]
                .iter()
                .all(|packet| packet[1] != 0x16),
            "a pending combined release wrote 0x16 after game handoff: {:?}",
            &motors.recorded()[before_handoff..]
        );
    }

    #[test]
    fn query_motion_is_policy_gated_for_standalone_and_bridge() {
        for (pid, allowed) in [
            (0x5174, true),
            (0x515F, false),
            (0x5191, false),
            (0x5126, false),
        ] {
            for bridge in [false, true] {
                let mut motors = NativeMotors::test_motors(pid, bridge);
                motors.query_motion().unwrap();
                assert_eq!(
                    motors.recorded().iter().any(|packet| packet[1] == 0x35),
                    allowed,
                    "{pid:04X} bridge={bridge}"
                );
            }
        }
    }

    #[test]
    fn motor_test_rejects_unsupported_channels_and_targets_before_open() {
        for (pid, channel) in [
            (0x5126, 0),
            (0x5126, 1),
            (0x5126, 4),
            (0x5126, 5),
            (0x515F, 0),
            (0x515F, 1),
            (0x5191, 0),
            (0x5191, 1),
        ] {
            let path = format!(r"\\?\hid#vid_20bc&pid_{pid:04x}&mi_02#fixture");
            assert!(
                test(&path, pid, channel)
                    .unwrap_err()
                    .to_string()
                    .contains("Invalid motor channel"),
                "{pid:04X}/{channel}"
            );
        }
        for (path, pid, channel) in [
            (r"\\?\hid#vid_20dd&pid_5174&mi_02#fixture", 0x5174, 2),
            (r"\\?\hid#vid_20bc&pid_5196&mi_02#fixture", 0x5196, 2),
            (r"\\?\hid#vid_37d7&pid_2501&mi_02#fixture", 0x2501, 2),
        ] {
            assert!(
                test(path, pid, channel)
                    .unwrap_err()
                    .to_string()
                    .contains("Unsupported native motor product")
            );
        }
    }

    #[test]
    fn out_01_every_pid_standalone_writes_only_policy_allowed_bytes() {
        for entry in capability::capabilities() {
            let mut motors = NativeMotors::test_motors(entry.pid, false);
            let t = Instant::now();
            motors.route_audio([true; 6]).unwrap();
            motors
                .drive_modes([255; 6], [[40, 80, 12]; 2], [2; 2])
                .unwrap();
            let _ = motors.finish_at(t + Duration::from_millis(1));
            assert!(!motors.recorded().is_empty(), "{:04X}", entry.pid);
            for packet in motors.recorded() {
                assert_eq!(packet[0], 2, "{:04X}", entry.pid);
                assert!(
                    entry.policy.allows_opcode(packet[1]),
                    "{:04X} policy {:?} wrote opcode {:02X}",
                    entry.pid,
                    entry.policy,
                    packet[1]
                );
                let index = match packet[1] {
                    0x76 => {
                        assert_eq!(packet[2], 1);
                        assert!(matches!(packet[3], 4 | 5));
                        (packet[3] - 4) as usize
                    }
                    0x16 => 2,
                    0x56 => {
                        assert!(packet[2] <= 1);
                        3 + packet[2] as usize
                    }
                    _ => panic!("unexpected opcode {:02X}", packet[1]),
                };
                assert!(entry.policy.report_indices().contains(&index));
                match packet[1] {
                    0x76 => assert!(packet[5..].iter().all(|byte| *byte == 0)),
                    0x16 => {
                        assert!(packet[6..].iter().all(|byte| *byte == 0));
                        if entry.policy == Policy::G4 {
                            assert_eq!(&packet[4..6], &[0, 0]);
                        }
                    }
                    0x56 => assert!(packet[8..].iter().all(|byte| *byte == 0)),
                    _ => {}
                }
            }
        }
    }
}
