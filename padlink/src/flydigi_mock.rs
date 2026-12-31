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
    revocation_generation: u64,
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
            revocation_generation: 0,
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
            || snapshot.revocation_generation < self.revocation_generation
            || snapshot.revocation_generation == u64::MAX
        {
            return self.disconnect();
        }
        // A generation regression can never be an authorized slot rewrite.
        // Same-generation older/replayed/equal snapshots never renew input.
        // A higher generation is valid only with a new commit sequence.
        if self
            .last_seq
            .is_some_and(|last| !abi::Snapshot::newer_sequence(snapshot.seq, last))
        {
            return if snapshot.revocation_generation > self.revocation_generation {
                self.disconnect()
            } else {
                FlydigiSample::NoFrame
            };
        }
        self.last_seq = Some(snapshot.seq);
        let crossed_generation = snapshot.revocation_generation > self.revocation_generation;
        if snapshot.state == abi::STATE_STALE {
            // Explicit revocation is not a fresh neutral EF report and
            // never updates the input arrival watermark.
            return if crossed_generation
                && abi::Snapshot::stale_sequence(snapshot.seq)
                && snapshot.frame == [0; 32]
            {
                self.revocation_generation = snapshot.revocation_generation;
                FlydigiSample::Stale
            } else {
                self.disconnect()
            };
        }
        if snapshot.state != abi::STATE_ACTIVE || !abi::Snapshot::active_sequence(snapshot.seq) {
            return self.disconnect();
        }
        let age = abi::Snapshot::conservative_age_ms(now_tick, snapshot.arrival_tick);
        let advancing_arrival = self.last_arrival_tick.is_none_or(|last| {
            let delta = snapshot.arrival_tick.wrapping_sub(last);
            delta != 0 && delta < (1u32 << 31)
        });
        let Some(decoded) = decode_v2_fresh(&snapshot.frame, true) else {
            return self.disconnect();
        };
        if crossed_generation {
            // The one-slot map can skip any number of explicit STALE
            // markers. Consume the first ACTIVE commit in the new generation
            // as revocation, never input. The existing preview lifecycle
            // requires a completed disarmed neutral ACK and a newer arrival.
            if abi::Snapshot::age_ms(now_tick, snapshot.arrival_tick) >= (1u32 << 31) {
                return self.disconnect();
            }
            self.revocation_generation = snapshot.revocation_generation;
            if advancing_arrival {
                self.last_arrival_tick = Some(snapshot.arrival_tick);
            }
            return FlydigiSample::Stale;
        }
        if age >= abi::STALE_MS || !advancing_arrival {
            // A heartbeat or same-coarse-tick rewrite is not another input.
            return FlydigiSample::NoFrame;
        }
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
            revocation_generation: 0,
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
            revocation_generation: 1,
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
        let fresh = abi::Snapshot {
            revocation_generation: 1,
            ..snapshot(8, 1020, 3)
        };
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
    fn skipped_stale_generation_revokes_held_asb_until_neutral_ack_and_later_arrival() {
        use crate::{feedback::Feedback, flydigi_fusion::FlydigiPreviewSession};
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let mut tracker = SnapshotTracker::new(7, 8, 9);
        let mut session = FlydigiPreviewSession::new(7, base);
        let mut feedback = Feedback::default();
        let neutral = FlydigiPreviewSession::neutral_report();
        assert!(session.exchange_complete(&neutral, false, at(1), true, &mut feedback));
        let first = tracker.accept(&snapshot(4, 1030, 2), 1030, at(30));
        assert_ne!(session.observe(first, at(30), &mut feedback), neutral);
        assert!(session.active(at(31))); // No ordinary TTL expiry.
        // Deliberately omit STALE seq 6, as when a reader misses a slot.
        let skipped = abi::Snapshot {
            revocation_generation: 1,
            ..snapshot(8, 1040, 3)
        };
        let sample = tracker.accept(&skipped, 1040, at(40));
        assert!(matches!(sample, FlydigiSample::Stale));
        assert_eq!(session.observe(sample, at(40), &mut feedback), neutral);
        assert!(session.needs_neutral());
        assert_eq!(tracker.last_arrival_tick, Some(1040));
        // No re-delivery of the crossed commit or same tick.
        assert!(matches!(
            tracker.accept(&skipped, 1041, at(41)),
            FlydigiSample::NoFrame
        ));
        let before_ack = abi::Snapshot {
            revocation_generation: 1,
            ..snapshot(12, 1045, 3)
        };
        let sample = tracker.accept(&before_ack, 1045, at(45));
        assert_eq!(session.observe(sample, at(45), &mut feedback), neutral);
        assert!(session.exchange_complete(&neutral, false, at(46), true, &mut feedback));
        // New sequence with an arrival captured before ACK is still ignored.
        let pre_ack = abi::Snapshot {
            revocation_generation: 1,
            ..snapshot(16, 1046, 3)
        };
        let sample = tracker.accept(&pre_ack, 1047, at(47));
        assert_eq!(session.observe(sample, at(47), &mut feedback), neutral);
        let recovery = abi::Snapshot {
            revocation_generation: 1,
            ..snapshot(20, 1070, 3)
        };
        let sample = tracker.accept(&recovery, 1070, at(70));
        assert_ne!(session.observe(sample, at(70), &mut feedback), neutral);
        // Two additional revocations can also be missed in a single slot.
        let jump = abi::Snapshot {
            revocation_generation: 3,
            ..snapshot(36, 1080, 2)
        };
        let sample = tracker.accept(&jump, 1080, at(80));
        assert!(matches!(sample, FlydigiSample::Stale));
        assert_eq!(session.observe(sample, at(80), &mut feedback), neutral);
        assert!(session.needs_neutral());
        // A lower generation, even with a new commit, is terminal.
        let regression = abi::Snapshot {
            revocation_generation: 2,
            ..snapshot(40, 1081, 2)
        };
        let sample = tracker.accept(&regression, 1081, at(81));
        assert!(matches!(sample, FlydigiSample::Disconnected));
        assert_eq!(session.observe(sample, at(81), &mut feedback), neutral);
        assert!(session.exchange_complete(&neutral, false, at(82), true, &mut feedback));
        let later = abi::Snapshot {
            revocation_generation: 3,
            ..snapshot(44, 1110, 3)
        };
        let sample = tracker.accept(&later, 1110, at(110));
        assert!(matches!(sample, FlydigiSample::Disconnected));
        assert_eq!(session.observe(sample, at(110), &mut feedback), neutral);
    }

    #[test]
    fn revocation_generation_invalid_version_future_replay_and_overflow_are_terminal() {
        let now = Instant::now();
        for variant in 0..7 {
            let mut tracker = SnapshotTracker::new(7, 8, 9);
            let start = abi::Snapshot {
                revocation_generation: 1,
                ..snapshot(8, 1000, 2)
            };
            assert!(matches!(
                tracker.accept(&start, 1000, now),
                FlydigiSample::Stale
            ));
            let mut invalid = abi::Snapshot {
                revocation_generation: 2,
                ..snapshot(12, 1005, 3)
            };
            match variant {
                0 => invalid.version = 1,
                1 => invalid.revocation_generation = 0,
                2 => invalid.revocation_generation = u64::MAX,
                3 => invalid.arrival_tick = 1006,
                4 => invalid.seq = 8,
                5 => invalid.parent_birth += 1,
                6 => {
                    invalid.state = abi::STATE_STALE;
                    invalid.seq = 10;
                    invalid.revocation_generation = 1;
                    invalid.frame = [0; 32];
                }
                _ => unreachable!(),
            }
            assert!(
                matches!(
                    tracker.accept(&invalid, 1005, now + Duration::from_millis(5)),
                    FlydigiSample::Disconnected
                ),
                "variant {variant}"
            );
            let later = abi::Snapshot {
                revocation_generation: 2,
                ..snapshot(16, 1006, 2)
            };
            assert!(matches!(
                tracker.accept(&later, 1006, now + Duration::from_millis(6)),
                FlydigiSample::Disconnected
            ));
        }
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
