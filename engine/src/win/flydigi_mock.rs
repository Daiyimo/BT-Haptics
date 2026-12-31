// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Mock-only Flydigi DS producer. It never opens HID, XInput, a device path or
//! any real/virtual output. It publishes a fixed synthetic script into the
//! shared versioned snapshot for driverless PadLink tests.

use super::flydigi_raw::{RawPoll, RawSession, SyntheticRawTransport};
use super::ipc::Handle;
use crate::flydigi_ds_ipc as ipc;
use std::{
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, FILETIME, GetLastError, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    },
    System::{
        Memory::{
            CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
        },
        Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            WaitForSingleObject,
        },
    },
};
use windows::core::PCWSTR;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
}

struct MockMap {
    _mapping: Handle,
    view: windows::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS,
}
impl Drop for MockMap {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}
impl MockMap {
    fn create(name: &str) -> super::Result<Self> {
        if !ipc::valid_name(name) {
            return Err("Invalid Flydigi mock mapping name".into());
        }
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mapping = Handle(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                ipc::SIZE as u32,
                PCWSTR(wide.as_ptr()),
            )?
        });
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err("Flydigi mock mapping already exists".into());
        }
        let view = unsafe { MapViewOfFile(mapping.0, FILE_MAP_WRITE, 0, 0, ipc::SIZE) };
        if view.Value.is_null() {
            return Err("Flydigi mock mapping view failed".into());
        }
        Ok(Self {
            _mapping: mapping,
            view,
        })
    }
    fn publish(&mut self, snapshot: &ipc::Snapshot) {
        let bytes = snapshot.encode();
        let base = self.view.Value.cast::<u8>();
        let word = |offset| unsafe { &*base.add(offset).cast::<AtomicU32>() };
        // All participants use seq-cst atomic word accesses, including payload.
        // The final even sequence commits the complete immutable observation.
        word(ipc::SEQ_OFFSET).store(snapshot.seq.wrapping_sub(1) | 1, Ordering::SeqCst);
        for (i, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let offset = i * 4;
            if offset != ipc::SEQ_OFFSET {
                word(offset).store(u32::from_le_bytes(*chunk), Ordering::SeqCst);
            }
        }
        word(ipc::SEQ_OFFSET).store(snapshot.seq, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Owner {
    token: u64,
    parent_pid: u32,
    parent_birth: u64,
}

#[derive(Clone, Copy)]
struct HostClock {
    at: Instant,
    tick: u32,
    trustworthy: bool,
}
impl HostClock {
    fn sample() -> Self {
        let before = Instant::now();
        let tick = unsafe { GetTickCount() };
        let at = Instant::now();
        Self {
            at,
            tick,
            trustworthy: at.saturating_duration_since(before)
                < Duration::from_millis(u64::from(ipc::CLOCK_ALLOWANCE_MS)),
        }
    }
}

/// Private mock-only publisher. RawPoll's sequence and completion Instant
/// are inputs; GetTickCount is only a conservative cross-process *host*
/// clock translation, never a controller clock or hardware scan sequence.
struct SnapshotPublisher {
    owner: Owner,
    last_raw_seq: u64,
    last_arrived: Option<Instant>,
    last_clock: Option<HostClock>,
    revoked_at: Option<Instant>,
    last_commit: u32,
    last_arrival_tick: Option<u32>,
    revocation_generation: u64,
    stale: bool,
    terminal: bool,
    terminal_sent: bool,
}
impl SnapshotPublisher {
    fn new(owner: Owner) -> Self {
        Self {
            owner,
            last_raw_seq: 0,
            last_arrived: None,
            last_clock: None,
            revoked_at: None,
            last_commit: 0,
            last_arrival_tick: None,
            revocation_generation: 0,
            stale: false,
            terminal: false,
            terminal_sent: false,
        }
    }

    fn reject<T>(&mut self, message: &'static str) -> std::result::Result<T, &'static str> {
        self.terminal = true;
        Err(message)
    }

    fn snapshot(
        &mut self,
        seq: u32,
        state: u32,
        clock: HostClock,
        arrival_tick: u32,
        frame: [u8; 32],
    ) -> ipc::Snapshot {
        self.last_commit = seq;
        ipc::Snapshot {
            magic: ipc::MAGIC,
            version: ipc::VERSION,
            state,
            seq,
            host_tick: clock.tick,
            arrival_tick,
            token: self.owner.token,
            parent_pid: self.owner.parent_pid,
            parent_birth: self.owner.parent_birth,
            frame,
            revocation_generation: self.revocation_generation,
        }
    }

    fn revoke_freshness(
        &mut self,
        clock: HostClock,
    ) -> std::result::Result<Option<ipc::Snapshot>, &'static str> {
        // One explicit stale marker per gap. Preserve the previous arrival
        // rather than making a heartbeat or neutral report look like input.
        self.revoked_at = Some(clock.at);
        if self.stale {
            return Ok(None);
        }
        // Do not allow the single-slot consumer to miss a revocation when
        // an ACTIVE packet overwrites the explicit STALE marker.
        let Some(generation) = self.revocation_generation.checked_add(1) else {
            return self.reject("Flydigi mock revocation generation exhausted");
        };
        self.revocation_generation = generation;
        self.stale = true;
        let seq = self.last_commit + 2;
        let origin = self
            .last_arrival_tick
            .unwrap_or_else(|| clock.tick.wrapping_sub(ipc::STALE_MS));
        Ok(Some(self.snapshot(
            seq,
            ipc::STATE_STALE,
            clock,
            origin,
            [0; 32],
        )))
    }

    fn disconnect(&mut self, clock: HostClock) -> Option<ipc::Snapshot> {
        self.terminal = true;
        if self.terminal_sent {
            return None;
        }
        self.terminal_sent = true;
        // Each active raw seq reserves space for stale and terminal markers.
        let seq = self.last_commit + 2;
        let origin = self
            .last_arrival_tick
            .unwrap_or_else(|| clock.tick.wrapping_sub(ipc::STALE_MS));
        Some(self.snapshot(seq, ipc::STATE_DISCONNECTED, clock, origin, [0; 32]))
    }

    fn accept(
        &mut self,
        owner: Owner,
        sample: RawPoll,
        clock: HostClock,
    ) -> std::result::Result<Option<ipc::Snapshot>, &'static str> {
        if self.terminal {
            return Err("Flydigi mock publisher is terminal");
        }
        if owner != self.owner
            || owner.token == 0
            || owner.parent_pid == 0
            || owner.parent_birth == 0
        {
            return self.reject("Flydigi mock publisher owner changed");
        }
        if !clock.trustworthy
            || self.last_clock.is_some_and(|last| {
                let elapsed = clock.at.checked_duration_since(last.at);
                let ticks = clock.tick.wrapping_sub(last.tick);
                ticks >= (1u32 << 31)
                    || elapsed.is_none_or(|elapsed| {
                        elapsed.as_millis().abs_diff(u128::from(ticks))
                            > u128::from(ipc::CLOCK_ALLOWANCE_MS) * 2
                    })
            })
        {
            return self.reject("Flydigi mock host clock is uncertain");
        }
        self.last_clock = Some(clock);
        let (decoded, wire, raw_seq, arrived) = match sample {
            RawPoll::NoFrame => return Ok(None),
            RawPoll::Stale => return self.revoke_freshness(clock),
            RawPoll::Frame {
                decoded,
                wire,
                seq,
                arrived,
            } => (decoded, wire, seq, arrived),
        };
        // The atomic IPC sequence is not a hardware sequence. Map the
        // RawSession sequence to even commit slots, leaving room for explicit
        // stale/terminal markers, and fail closed before u32 exhaustion.
        let Some(seq) = raw_seq
            .checked_mul(4)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v != 0 && v <= u32::MAX - 4)
        else {
            return self.reject("Flydigi mock raw sequence exhausted or zero");
        };
        if raw_seq <= self.last_raw_seq {
            return Ok(None);
        }
        if crate::flydigi_ds::decode_v2(&wire) != Some(decoded) {
            return self.reject("Flydigi mock decoded/raw frame mismatch");
        }
        let Some(age) = clock.at.checked_duration_since(arrived) else {
            return self.reject("Flydigi mock input arrived in the future");
        };
        self.last_raw_seq = raw_seq;
        // Never rewrite the original Instant when dropping a duplicate,
        // out-of-order, or pre-revocation frame.
        if self.last_arrived.is_some_and(|last| arrived <= last)
            || self.revoked_at.is_some_and(|floor| arrived <= floor)
        {
            return Ok(None);
        }
        self.last_arrived = Some(arrived);
        let ceil_ms = age.as_millis() + u128::from(age.subsec_nanos() % 1_000_000 != 0);
        let Ok(age_ms) = u32::try_from(ceil_ms) else {
            return self.reject("Flydigi mock input age is unrepresentable");
        };
        let arrival_tick = clock.tick.wrapping_sub(age_ms);
        if ipc::Snapshot::conservative_age_ms(clock.tick, arrival_tick) >= ipc::STALE_MS {
            return self.revoke_freshness(clock);
        }
        if self.last_commit != 0 && !ipc::Snapshot::newer_sequence(seq, self.last_commit) {
            return self.reject("Flydigi mock publication sequence regressed");
        }
        self.last_arrival_tick = Some(arrival_tick);
        self.stale = false;
        Ok(Some(self.snapshot(
            seq,
            ipc::STATE_ACTIVE,
            clock,
            arrival_tick,
            wire,
        )))
    }
}

fn parent_alive(parent: &Handle) -> bool {
    unsafe { WaitForSingleObject(parent.0, 0) == WAIT_TIMEOUT }
}

pub(super) fn run(name: &str, parent: u32, parent_birth: u64, token: u64) -> super::Result<()> {
    if parent == 0 || token == 0 || !ipc::valid_name(name) {
        return Err("Invalid Flydigi mock-only arguments".into());
    }
    let parent_handle = Handle(unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            parent,
        )?
    });
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            parent_handle.0,
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )?;
    }
    let actual = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    if actual != parent_birth {
        return Err("Flydigi mock parent birth mismatch".into());
    }
    let owner = Owner {
        token,
        parent_pid: parent,
        parent_birth,
    };
    let mut map = MockMap::create(name)?;
    let mut raw = RawSession::start(SyntheticRawTransport::new())?;
    let mut publisher = SnapshotPublisher::new(owner);
    let start = Instant::now();
    let result = (|| -> super::Result<()> {
        loop {
            let elapsed = start.elapsed().as_millis() as u64;
            if !parent_alive(&parent_handle) || elapsed >= ipc::SCRIPT_DISCONNECT_MS {
                return Ok(());
            }
            // The synthetic script injects actual typed RawPoll observations;
            // the gap polls the same owner with no pending frame. No input
            // renewal is inferred from the loop/heartbeat clock.
            let sample = raw.poll_synthetic(|| {
                if !parent_alive(&parent_handle) {
                    return None;
                }
                let at = start.elapsed().as_millis() as u64;
                ipc::script_stage(at)
                    .filter(|&stage| stage < 7)
                    .map(ipc::script_frame)
            })?;
            if !parent_alive(&parent_handle)
                || start.elapsed().as_millis() as u64 >= ipc::SCRIPT_DISCONNECT_MS
            {
                return Ok(());
            }
            if let Some(snapshot) = publisher.accept(owner, sample, HostClock::sample())? {
                map.publish(&snapshot);
            }
            thread::sleep(Duration::from_millis(20));
        }
    })();
    // Revoke the shared input owner before ordinary cleanup. Error paths
    // never rearm or publish a later frame. The independently expiring
    // reader remains safe even if raw.poll itself failed during restoration.
    if let Some(snapshot) = publisher.disconnect(HostClock::sample()) {
        map.publish(&snapshot);
    }
    let cleanup: super::Result<()> = (|| {
        raw.stop()?;
        if !raw.synthetic_restored() {
            return Err("Synthetic raw restore was not exact".into());
        }
        Ok(())
    })();
    match (result, cleanup) {
        (Err(primary), Err(cleanup)) => Err(format!("{primary}; raw cleanup: {cleanup}").into()),
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> Owner {
        Owner {
            token: 7,
            parent_pid: 8,
            parent_birth: 9,
        }
    }
    fn frame(seq: u64, at: Instant, stage: u8) -> RawPoll {
        let wire = ipc::script_frame(stage);
        RawPoll::Frame {
            decoded: crate::flydigi_ds::decode_v2(&wire).unwrap(),
            wire,
            seq,
            arrived: at,
        }
    }
    fn clock(base: Instant, ms: u64) -> HostClock {
        HostClock {
            at: base + Duration::from_millis(ms),
            tick: 1000u32.wrapping_add(ms as u32),
            trustworthy: true,
        }
    }

    #[test]
    fn raw_publisher_preserves_original_age_sequence_and_stale_floor() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let mut p = SnapshotPublisher::new(owner());
        let first = p
            .accept(owner(), frame(1, at(10), 2), clock(base, 50))
            .unwrap()
            .unwrap();
        assert_eq!(
            (first.seq, first.host_tick, first.arrival_tick, first.state),
            (4, 1050, 1010, ipc::STATE_ACTIVE)
        );
        assert_eq!(first.frame, ipc::script_frame(2));
        // Producer polls, repeat reports, and higher-seq older arrivals do
        // not refresh the original 40ms host age.
        assert!(
            p.accept(owner(), RawPoll::NoFrame, clock(base, 60))
                .unwrap()
                .is_none()
        );
        assert!(
            p.accept(owner(), frame(1, at(60), 3), clock(base, 61))
                .unwrap()
                .is_none()
        );
        assert!(
            p.accept(owner(), frame(2, at(9), 3), clock(base, 62))
                .unwrap()
                .is_none()
        );
        assert_eq!(p.last_commit, 4);
        let stale = p
            .accept(owner(), RawPoll::Stale, clock(base, 80))
            .unwrap()
            .unwrap();
        assert_eq!(
            (stale.seq, stale.state, stale.arrival_tick),
            (6, ipc::STATE_STALE, 1010)
        );
        assert_eq!(stale.frame, [0; 32]);
        assert!(
            p.accept(owner(), RawPoll::Stale, clock(base, 90))
                .unwrap()
                .is_none()
        );
        // Captured before the most recent revocation cannot reactivate.
        assert!(
            p.accept(owner(), frame(3, at(85), 3), clock(base, 95))
                .unwrap()
                .is_none()
        );
        let fresh = p
            .accept(owner(), frame(4, at(96), 3), clock(base, 100))
            .unwrap()
            .unwrap();
        assert_eq!(
            (fresh.seq, fresh.state, fresh.arrival_tick),
            (16, ipc::STATE_ACTIVE, 1096)
        );
        assert_eq!(fresh.frame, ipc::script_frame(3));
        let end = p.disconnect(clock(base, 101)).unwrap();
        assert_eq!(
            (end.seq, end.state, end.arrival_tick),
            (18, ipc::STATE_DISCONNECTED, 1096)
        );
        assert!(p.disconnect(clock(base, 102)).is_none());
        assert!(
            p.accept(owner(), frame(5, at(103), 2), clock(base, 103))
                .is_err()
        );
    }

    #[test]
    fn raw_publisher_persists_revocation_across_active_slots_and_never_wraps_generation() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let mut p = SnapshotPublisher::new(owner());
        assert_eq!(
            p.accept(owner(), frame(1, at(1), 2), clock(base, 1))
                .unwrap()
                .unwrap()
                .revocation_generation,
            0
        );
        for generation in 1..=3u64 {
            let t = generation * 10;
            let marker = p
                .accept(owner(), RawPoll::Stale, clock(base, t))
                .unwrap()
                .unwrap();
            assert_eq!(marker.revocation_generation, generation);
            assert_eq!(marker.state, ipc::STATE_STALE);
            assert!(
                p.accept(owner(), RawPoll::Stale, clock(base, t + 1))
                    .unwrap()
                    .is_none()
            );
            let newer = p
                .accept(
                    owner(),
                    frame(generation + 1, at(t + 2), 3),
                    clock(base, t + 2),
                )
                .unwrap()
                .unwrap();
            assert_eq!(newer.revocation_generation, generation);
            assert_eq!(newer.state, ipc::STATE_ACTIVE);
            assert_eq!(ipc::Snapshot::decode(&newer.encode()), Some(newer));
        }
        p.revocation_generation = u64::MAX;
        assert!(p.accept(owner(), RawPoll::Stale, clock(base, 40)).is_err());
        assert!(
            p.accept(owner(), frame(5, at(41), 2), clock(base, 41))
                .is_err()
        );
        let end = p.disconnect(clock(base, 42)).unwrap();
        assert_eq!(
            (end.state, end.revocation_generation),
            (ipc::STATE_DISCONNECTED, u64::MAX)
        );
    }

    #[test]
    fn raw_publisher_conservative_timestamp_threshold_and_wrap_are_exact() {
        let base = Instant::now();
        let mut p = SnapshotPublisher::new(owner());
        let first = p
            .accept(owner(), frame(1, base, 2), clock(base, 99))
            .unwrap()
            .unwrap();
        assert_eq!(
            ipc::Snapshot::conservative_age_ms(first.host_tick, first.arrival_tick),
            119
        );
        // 99.999999ms rounds age toward the past, not back into eligibility.
        let second = p
            .accept(
                owner(),
                frame(2, base + Duration::from_nanos(1), 3),
                clock(base, 100),
            )
            .unwrap()
            .unwrap();
        assert_eq!(second.state, ipc::STATE_STALE);
        assert_eq!(second.arrival_tick, first.arrival_tick);
        assert_eq!(second.seq, first.seq + 2);
        let mut p = SnapshotPublisher::new(owner());
        let wrapping = HostClock {
            at: base + Duration::from_millis(5),
            tick: 2,
            trustworthy: true,
        };
        let first = p
            .accept(owner(), frame(1, base, 2), wrapping)
            .unwrap()
            .unwrap();
        assert_eq!(first.arrival_tick, u32::MAX - 2);
        assert_eq!(
            ipc::Snapshot::age_ms(first.host_tick, first.arrival_tick),
            5
        );
    }

    #[test]
    fn raw_publisher_owner_future_invalid_wire_and_untrusted_clock_are_terminal() {
        let base = Instant::now();
        for variant in 0..7 {
            let mut p = SnapshotPublisher::new(owner());
            let mut raw = frame(1, base, 2);
            let mut from = owner();
            let mut here = clock(base, 1);
            match variant {
                0 => from.token += 1,
                1 => raw = frame(1, base + Duration::from_millis(2), 2),
                2 => raw = frame(u64::MAX, base, 2),
                3 => {
                    if let RawPoll::Frame { wire, .. } = &mut raw {
                        wire[16] ^= 1
                    }
                }
                4 => here.trustworthy = false,
                5 | 6 => {
                    p.accept(owner(), frame(1, base, 2), clock(base, 1))
                        .unwrap();
                    raw = frame(2, base + Duration::from_millis(1), 3);
                    if variant == 5 {
                        here = clock(base, 0)
                    } else {
                        here.tick += 1000
                    }
                }
                _ => unreachable!(),
            }
            assert!(p.accept(from, raw, here).is_err());
            let end = p.disconnect(clock(base, 3)).unwrap();
            assert_eq!(end.state, ipc::STATE_DISCONNECTED);
            assert!(p.disconnect(clock(base, 4)).is_none());
            assert!(
                p.accept(
                    owner(),
                    frame(3, base + Duration::from_millis(5), 2),
                    clock(base, 5)
                )
                .is_err()
            );
        }
    }
}
