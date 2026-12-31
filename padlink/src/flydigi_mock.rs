// SPDX-License-Identifier: GPL-3.0-only
//! Mock-only Flydigi DS snapshot consumer. Reads a versioned shared map;
//! no HID, XInput, device path or real output is opened or written.

use crate::{
    Result,
    flydigi_ds::decode_v2_fresh,
    flydigi_ds_ipc as abi,
    input::{FlydigiDsProvider, FlydigiSample},
    ipc::Mapping,
};
use std::time::{Duration, Instant};

struct SnapshotTracker {
    token: u64,
    parent_pid: u32,
    parent_birth: u64,
    last_seq: Option<u32>,
    last_arrival_tick: Option<u32>,
    terminal: bool,
}

impl SnapshotTracker {
    fn new(token: u64, parent_pid: u32, parent_birth: u64) -> Self {
        Self {
            token,
            parent_pid,
            parent_birth,
            last_seq: None,
            last_arrival_tick: None,
            terminal: false,
        }
    }

    fn disconnect(&mut self) -> FlydigiSample {
        self.terminal = true;
        FlydigiSample::Disconnected
    }

    fn accept(&mut self, snapshot: &abi::Snapshot, now_tick: u32, now: Instant) -> FlydigiSample {
        if self.terminal {
            return FlydigiSample::Disconnected;
        }
        if snapshot.magic != abi::MAGIC
            || snapshot.version != abi::VERSION
            || snapshot.token != self.token
            || snapshot.parent_pid != self.parent_pid
            || snapshot.parent_birth != self.parent_birth
            || !abi::Snapshot::even_sequence(snapshot.seq)
            || abi::Snapshot::conservative_age_ms(now_tick, snapshot.host_tick)
                >= abi::HOST_LEASE_MS
        {
            return self.disconnect();
        }
        // A sequence may wrap, but older/replayed/equal snapshots never
        // renew input. Disconnect and invalid schema are terminal.
        if self
            .last_seq
            .is_some_and(|last| !abi::Snapshot::newer_sequence(snapshot.seq, last))
        {
            return FlydigiSample::NoFrame;
        }
        self.last_seq = Some(snapshot.seq);
        if snapshot.state == abi::STATE_STALE {
            // Explicit revocation is not a fresh neutral EF report and
            // never updates the input arrival watermark.
            return if abi::Snapshot::stale_sequence(snapshot.seq) && snapshot.frame == [0; 32] {
                FlydigiSample::Stale
            } else {
                self.disconnect()
            };
        }
        if snapshot.state != abi::STATE_ACTIVE || !abi::Snapshot::active_sequence(snapshot.seq) {
            return self.disconnect();
        }
        let age = abi::Snapshot::conservative_age_ms(now_tick, snapshot.arrival_tick);
        if age >= abi::STALE_MS {
            return FlydigiSample::NoFrame;
        }
        if self.last_arrival_tick.is_some_and(|last| {
            let delta = snapshot.arrival_tick.wrapping_sub(last);
            delta == 0 || delta >= (1u32 << 31)
        }) {
            // A heartbeat or same-coarse-tick rewrite is not another input.
            return FlydigiSample::NoFrame;
        }
        let Some(decoded) = decode_v2_fresh(&snapshot.frame, true) else {
            return self.disconnect();
        };
        let Some(arrived) = now.checked_sub(Duration::from_millis(u64::from(age))) else {
            return FlydigiSample::NoFrame;
        };
        self.last_arrival_tick = Some(snapshot.arrival_tick);
        FlydigiSample::Frame { decoded, arrived }
    }
}

pub struct MockSnapshotProvider {
    map: Mapping<128>,
    tracker: SnapshotTracker,
}

impl MockSnapshotProvider {
    pub fn open(name: &str, token: u64, parent_pid: u32, parent_birth: u64) -> Result<Self> {
        if !abi::valid_name(name)
            || token == 0
            || parent_pid != crate::ipc::current_pid()
            || parent_birth == 0
            || parent_birth != crate::ipc::current_birth()?
        {
            return Err("Invalid Flydigi mock snapshot identity.".into());
        }
        Ok(Self {
            map: Mapping::open_read(name)?,
            tracker: SnapshotTracker::new(token, parent_pid, parent_birth),
        })
    }
}

impl FlydigiDsProvider for MockSnapshotProvider {
    fn sample(&mut self) -> FlydigiSample {
        if self.tracker.terminal {
            return FlydigiSample::Disconnected;
        }
        let before = self.map.read_atomic_u32(abi::SEQ_OFFSET);
        if !abi::Snapshot::even_sequence(before) {
            return FlydigiSample::NoFrame;
        }
        let bytes = self.map.atomic_bytes();
        if self.map.read_atomic_u32(abi::SEQ_OFFSET) != before {
            return FlydigiSample::NoFrame;
        }
        let Some(snapshot) = abi::Snapshot::decode(&bytes) else {
            return self.tracker.disconnect();
        };
        if snapshot.seq != before {
            return FlydigiSample::NoFrame;
        }
        let now = Instant::now();
        self.tracker
            .accept(&snapshot, crate::ipc::ticks() as u32, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{DsInput, Pad};

    fn snapshot(seq: u32, tick: u32, stage: u8) -> abi::Snapshot {
        abi::Snapshot {
            magic: abi::MAGIC,
            version: abi::VERSION,
            state: abi::STATE_ACTIVE,
            seq,
            host_tick: tick,
            arrival_tick: tick,
            token: 7,
            parent_pid: 8,
            parent_birth: 9,
            frame: abi::script_frame(stage),
        }
    }

    #[test]
    fn repeated_replayed_and_heartbeat_only_snapshots_cannot_extend_input() {
        let mut tracker = SnapshotTracker::new(7, 8, 9);
        let now = Instant::now();
        let mut ds = DsInput::default();
        let first = snapshot(4, 1000, 2);
        let FlydigiSample::Frame { decoded, arrived } = tracker.accept(&first, 1000, now) else {
            panic!("missing fresh frame")
        };
        ds.accept(decoded, arrived, now);
        assert_eq!(ds.sample(now, Duration::from_millis(120)).lt, 37);
        let heartbeat = abi::Snapshot {
            seq: 8,
            host_tick: 1050,
            ..first.clone()
        };
        assert!(matches!(
            tracker.accept(&heartbeat, 1050, now + Duration::from_millis(50)),
            FlydigiSample::NoFrame
        ));
        assert!(matches!(
            tracker.accept(&first, 1050, now + Duration::from_millis(50)),
            FlydigiSample::NoFrame
        ));
        assert_eq!(
            ds.sample(now + Duration::from_millis(100), Duration::from_millis(120))
                .report(),
            Pad::default().report()
        );
        let resumed = snapshot(12, 1120, 3);
        assert!(matches!(
            tracker.accept(&resumed, 1120, now + Duration::from_millis(120)),
            FlydigiSample::Frame { .. }
        ));
        // A newer ABI sequence with an older arrival is also not input.
        let late = abi::Snapshot {
            seq: 16,
            host_tick: 1130,
            arrival_tick: 1110,
            ..resumed
        };
        assert!(matches!(
            tracker.accept(&late, 1130, now + Duration::from_millis(130)),
            FlydigiSample::NoFrame
        ));
    }

    #[test]
    fn explicit_stale_snapshot_revokes_without_renewing_arrival_and_replay() {
        let now = Instant::now();
        let mut tracker = SnapshotTracker::new(7, 8, 9);
        let first = snapshot(4, 1000, 2);
        assert!(matches!(
            tracker.accept(&first, 1000, now),
            FlydigiSample::Frame { .. }
        ));
        let stale = abi::Snapshot {
            seq: 6,
            state: abi::STATE_STALE,
            host_tick: 1010,
            frame: [0; 32],
            ..first.clone()
        };
        assert!(matches!(
            tracker.accept(&stale, 1010, now + Duration::from_millis(10)),
            FlydigiSample::Stale
        ));
        assert_eq!(tracker.last_arrival_tick, Some(1000));
        assert!(matches!(
            tracker.accept(&stale, 1011, now + Duration::from_millis(11)),
            FlydigiSample::NoFrame
        ));
        assert!(matches!(
            tracker.accept(&first, 1011, now + Duration::from_millis(11)),
            FlydigiSample::NoFrame
        ));
        let fresh = snapshot(8, 1020, 3);
        assert!(matches!(
            tracker.accept(&fresh, 1020, now + Duration::from_millis(20)),
            FlydigiSample::Frame { .. }
        ));
        let invalid = abi::Snapshot {
            seq: 10,
            state: abi::STATE_STALE,
            ..fresh
        };
        assert!(matches!(
            tracker.accept(&invalid, 1021, now + Duration::from_millis(21)),
            FlydigiSample::Disconnected
        ));
        assert!(matches!(
            tracker.accept(
                &snapshot(12, 1022, 2),
                1022,
                now + Duration::from_millis(22)
            ),
            FlydigiSample::Disconnected
        ));
    }

    #[test]
    fn wrap_future_invalid_and_terminal_states_are_fail_closed() {
        let now = Instant::now();
        let mut tracker = SnapshotTracker::new(7, 8, 9);
        assert!(matches!(
            tracker.accept(&snapshot(u32::MAX - 3, u32::MAX - 9, 2), u32::MAX - 9, now),
            FlydigiSample::Frame { .. }
        ));
        assert!(matches!(
            tracker.accept(&snapshot(4, 20, 3), 20, now + Duration::from_millis(30)),
            FlydigiSample::Frame { .. }
        ));
        let mut future = snapshot(8, 21, 2);
        future.arrival_tick = 25;
        assert!(matches!(
            tracker.accept(&future, 21, now),
            FlydigiSample::NoFrame
        ));
        let mut done = snapshot(10, 40, 0);
        done.state = abi::STATE_DISCONNECTED;
        assert!(matches!(
            tracker.accept(&done, 40, now),
            FlydigiSample::Disconnected
        ));
        assert!(matches!(
            tracker.accept(&snapshot(12, 41, 2), 41, now),
            FlydigiSample::Disconnected
        ));
        for variant in 0..6 {
            let mut tracker = SnapshotTracker::new(7, 8, 9);
            let mut bad = snapshot(4, 1000, 2);
            let mut tick = 1000;
            match variant {
                0 => bad.token = 99,
                1 => bad.parent_birth = 99,
                2 => bad.version += 1,
                3 => bad.frame[3] = 0x42,
                4 => tick = 2000,
                _ => bad.seq = 2,
            }
            assert!(matches!(
                tracker.accept(&bad, tick, now),
                FlydigiSample::Disconnected
            ));
            assert!(matches!(
                tracker.accept(&snapshot(8, 2001, 3), 2001, now),
                FlydigiSample::Disconnected
            ));
        }
    }
}
