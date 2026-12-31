#![allow(dead_code)]
// SPDX-License-Identifier: GPL-3.0-only
//! Versioned mock-only shared snapshot ABI for Flydigi DS standard input.
//! This is not a device transport and never contains a device path or a
//! command. Single writer publishes an even sequence with an odd progress
//! marker; readers require the same nonzero even sequence before and after.
//! Every shared word is accessed atomically; no mixed atomic/plain reads.
//! GetTickCount has a coarse clock quantum: expiry budgets include 20ms
//! of conservative allowance, not an extra extension after packet arrival.

pub const SIZE: usize = 128;
pub const MAGIC: u32 = 0x4644_534d; // "FDSM"
pub const VERSION: u32 = 2;
pub const PREFIX: &str = r"Local\BTHaptics.FlydigiDsMock.v2.";
pub const STATE_DISCONNECTED: u32 = 0;
pub const STATE_ACTIVE: u32 = 1;
// Explicit nonterminal loss of freshness in the private mock snapshot.
// V2 also carries the cumulative generation in every active slot, since
// the single-slot map may overwrite this explicit marker before a read.
pub const STATE_STALE: u32 = 2;
pub const STALE_MS: u32 = 120;
pub const HOST_LEASE_MS: u32 = 1000;
pub const CLOCK_ALLOWANCE_MS: u32 = 20;

pub const MAGIC_OFFSET: usize = 0;
pub const VERSION_OFFSET: usize = 4;
pub const STATE_OFFSET: usize = 8;
pub const SEQ_OFFSET: usize = 12;
pub const HOST_TICK_OFFSET: usize = 16;
pub const ARRIVAL_TICK_OFFSET: usize = 20;
pub const TOKEN_OFFSET: usize = 24;
pub const PARENT_PID_OFFSET: usize = 32;
pub const PARENT_BIRTH_OFFSET: usize = 40;
pub const FRAME_OFFSET: usize = 48;
pub const FRAME_LEN: usize = 32;
// Previously reserved bytes, covered by the same atomic seqlock commit.
pub const REVOCATION_GENERATION_OFFSET: usize = 80;

pub const SCRIPT_STALE_START_MS: u64 = 1500;
pub const SCRIPT_RESUME_MS: u64 = 1900;
pub const SCRIPT_DISCONNECT_MS: u64 = 2150;
pub const SCRIPT_TOTAL_MS: u64 = 2400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub magic: u32,
    pub version: u32,
    pub state: u32,
    pub seq: u32,
    pub host_tick: u32,
    pub arrival_tick: u32,
    pub token: u64,
    pub parent_pid: u32,
    pub parent_birth: u64,
    pub frame: [u8; FRAME_LEN],
    pub revocation_generation: u64,
}

impl Snapshot {
    pub fn encode(&self) -> [u8; SIZE] {
        let mut bytes = [0u8; SIZE];
        for (offset, value) in [
            (MAGIC_OFFSET, self.magic),
            (VERSION_OFFSET, self.version),
            (STATE_OFFSET, self.state),
            (SEQ_OFFSET, self.seq),
            (HOST_TICK_OFFSET, self.host_tick),
            (ARRIVAL_TICK_OFFSET, self.arrival_tick),
            (PARENT_PID_OFFSET, self.parent_pid),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[TOKEN_OFFSET..TOKEN_OFFSET + 8].copy_from_slice(&self.token.to_le_bytes());
        bytes[PARENT_BIRTH_OFFSET..PARENT_BIRTH_OFFSET + 8]
            .copy_from_slice(&self.parent_birth.to_le_bytes());
        bytes[FRAME_OFFSET..FRAME_OFFSET + FRAME_LEN].copy_from_slice(&self.frame);
        bytes[REVOCATION_GENERATION_OFFSET..REVOCATION_GENERATION_OFFSET + 8]
            .copy_from_slice(&self.revocation_generation.to_le_bytes());
        bytes
    }
    pub fn decode(bytes: &[u8; SIZE]) -> Option<Self> {
        let u32_at = |offset: usize| -> Option<u32> {
            Some(u32::from_le_bytes(
                bytes[offset..offset + 4].try_into().ok()?,
            ))
        };
        let u64_at = |offset: usize| -> Option<u64> {
            Some(u64::from_le_bytes(
                bytes[offset..offset + 8].try_into().ok()?,
            ))
        };
        let mut frame = [0u8; FRAME_LEN];
        frame.copy_from_slice(&bytes[FRAME_OFFSET..FRAME_OFFSET + FRAME_LEN]);
        Some(Self {
            magic: u32_at(MAGIC_OFFSET)?,
            version: u32_at(VERSION_OFFSET)?,
            state: u32_at(STATE_OFFSET)?,
            seq: u32_at(SEQ_OFFSET)?,
            host_tick: u32_at(HOST_TICK_OFFSET)?,
            arrival_tick: u32_at(ARRIVAL_TICK_OFFSET)?,
            token: u64_at(TOKEN_OFFSET)?,
            parent_pid: u32_at(PARENT_PID_OFFSET)?,
            parent_birth: u64_at(PARENT_BIRTH_OFFSET)?,
            frame,
            revocation_generation: u64_at(REVOCATION_GENERATION_OFFSET)?,
        })
    }

    pub fn even_sequence(seq: u32) -> bool {
        seq != 0 && seq & 1 == 0
    }

    // Private mock publication maps each actual RawPoll sequence to an
    // active slot, reserving the intervening even slot for revocation.
    pub fn active_sequence(seq: u32) -> bool {
        seq != 0 && seq & 3 == 0
    }
    pub fn stale_sequence(seq: u32) -> bool {
        seq & 3 == 2
    }

    pub fn age_ms(now_tick: u32, then_tick: u32) -> u32 {
        now_tick.wrapping_sub(then_tick)
    }

    pub fn conservative_age_ms(now_tick: u32, then_tick: u32) -> u32 {
        Self::age_ms(now_tick, then_tick).saturating_add(CLOCK_ALLOWANCE_MS)
    }

    pub fn newer_sequence(next: u32, prior: u32) -> bool {
        Self::even_sequence(next) && {
            let delta = next.wrapping_sub(prior);
            delta != 0 && delta < (1u32 << 31)
        }
    }

    pub fn valid_for(&self, now_tick: u32, token: u64, parent_pid: u32, parent_birth: u64) -> bool {
        self.magic == MAGIC
            && self.version == VERSION
            && self.state == STATE_ACTIVE
            && Self::active_sequence(self.seq)
            && self.token == token
            && self.parent_pid == parent_pid
            && self.parent_birth == parent_birth
            && Self::conservative_age_ms(now_tick, self.host_tick) < HOST_LEASE_MS
            && Self::conservative_age_ms(now_tick, self.arrival_tick) < STALE_MS
    }
}

pub fn valid_name(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn script_stage(elapsed_ms: u64) -> Option<u8> {
    match elapsed_ms {
        0..250 => Some(0),
        250..500 => Some(1),
        500..750 => Some(2),
        750..1000 => Some(3),
        1000..1250 => Some(4),
        1250..SCRIPT_STALE_START_MS => Some(5),
        SCRIPT_STALE_START_MS..SCRIPT_RESUME_MS => None,
        SCRIPT_RESUME_MS..SCRIPT_DISCONNECT_MS => Some(6),
        SCRIPT_DISCONNECT_MS..SCRIPT_TOTAL_MS => Some(7),
        _ => None,
    }
}

/// Fixed synthetic EF frames for the mock-only producer. No frame is derived
/// from any real device, HID handle, XInput slot or user input.
pub fn script_frame(stage: u8) -> [u8; FRAME_LEN] {
    let mut frame = [0u8; FRAME_LEN];
    frame[..4].copy_from_slice(&[0x04, 0x5a, 0xa5, 0xef]);
    match stage {
        1 => {
            frame[12] = 0x10 | 0x20 | 0x40 | 0x80 | 0x01; // A/B/View/X + Up
            frame[13] = 0x01 | 0x02 | 0x04 | 0x08 | 0x40 | 0x80; // Y/Menu/LB/RB/LS/RS
            // Unverified extras must not leak to PS/touch/gyro in ASB.
            frame[14] = 0xfc;
            frame[15] = 0x08;
            frame[18..30].fill(0x55);
        }
        2 => frame[16] = 37,
        3 => frame[17] = 211,
        4 => {
            frame[4..6].copy_from_slice(&i16::MIN.to_le_bytes());
            frame[6..8].copy_from_slice(&i16::MAX.to_le_bytes());
            frame[8..10].copy_from_slice(&i16::MIN.to_le_bytes());
            frame[10..12].copy_from_slice(&i16::MAX.to_le_bytes());
            frame[16] = 255;
            frame[17] = 1;
        }
        5 => {
            frame[12] = 0x20; // Held B + LT: deliberately go stale non-neutral.
            frame[16] = 119;
        }
        6 => {
            frame[12] = 0x40; // Held View + RT: disconnect before expiry.
            frame[17] = 173;
        }
        _ => {}
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_abi_name_schema_and_script_are_fixed_and_bounded() {
        assert!(valid_name(&format!("{}{}", PREFIX, "a".repeat(32))));
        for bad in [
            format!("{}{}", PREFIX, "a".repeat(31)),
            format!("Local\\Other.{}", "a".repeat(32)),
            format!(r"Local\BTHaptics.FlydigiDsMock.v1.{}", "a".repeat(32)),
        ] {
            assert!(!valid_name(&bad));
        }
        let mut bytes = [0u8; SIZE];
        bytes[MAGIC_OFFSET..MAGIC_OFFSET + 4].copy_from_slice(&MAGIC.to_le_bytes());
        bytes[VERSION_OFFSET..VERSION_OFFSET + 4].copy_from_slice(&VERSION.to_le_bytes());
        bytes[STATE_OFFSET..STATE_OFFSET + 4].copy_from_slice(&STATE_ACTIVE.to_le_bytes());
        bytes[SEQ_OFFSET..SEQ_OFFSET + 4].copy_from_slice(&4u32.to_le_bytes());
        bytes[TOKEN_OFFSET..TOKEN_OFFSET + 8].copy_from_slice(&7u64.to_le_bytes());
        bytes[PARENT_BIRTH_OFFSET..PARENT_BIRTH_OFFSET + 8].copy_from_slice(&9u64.to_le_bytes());
        bytes[REVOCATION_GENERATION_OFFSET..REVOCATION_GENERATION_OFFSET + 8]
            .copy_from_slice(&0x1122334455667788u64.to_le_bytes());
        let snapshot = Snapshot::decode(&bytes).unwrap();
        assert_eq!(snapshot.revocation_generation, 0x1122334455667788);
        assert_eq!(snapshot.token, 7);
        assert_eq!(snapshot.parent_birth, 9);
        assert!(Snapshot::even_sequence(2));
        assert!(!Snapshot::even_sequence(0));
        assert!(!Snapshot::even_sequence(3));
        assert!(Snapshot::active_sequence(4));
        assert!(!Snapshot::active_sequence(2));
        assert!(Snapshot::stale_sequence(6));
        assert!(!Snapshot::stale_sequence(4));
        assert_eq!(Snapshot::age_ms(1, u32::MAX), 2);
        let mut snapshot = snapshot;
        snapshot.host_tick = u32::MAX - 10;
        snapshot.arrival_tick = u32::MAX - 10;
        assert!(snapshot.valid_for(5, 7, 0, 9));
        snapshot.version = 1;
        assert!(!snapshot.valid_for(5, 7, 0, 9));
        snapshot.version = VERSION;
        assert!(!snapshot.valid_for(5, 8, 0, 9));
        assert!(!snapshot.valid_for(5, 7, 1, 9));
        snapshot.magic = 0;
        assert!(!snapshot.valid_for(5, 7, 0, 9));
        snapshot.magic = MAGIC;
        snapshot.arrival_tick = 6;
        assert!(!snapshot.valid_for(5, 7, 0, 9), "future arrival is invalid");
        snapshot.arrival_tick = u32::MAX - 10;
        snapshot.host_tick = 0;
        assert!(!snapshot.valid_for(1001, 7, 0, 9), "host lease expires");
        assert_eq!(script_stage(0), Some(0));
        assert_eq!(script_stage(250), Some(1));
        assert_eq!(script_stage(500), Some(2));
        assert_eq!(script_stage(750), Some(3));
        assert_eq!(script_stage(1000), Some(4));
        assert_eq!(script_stage(1500), None);
        assert_eq!(script_stage(1250), Some(5));
        assert_eq!(script_stage(1900), Some(6));
        assert_eq!(script_stage(2150), Some(7));
        assert_eq!(script_stage(2400), None);
        assert!(Snapshot::newer_sequence(2, u32::MAX - 1));
        assert!(!Snapshot::newer_sequence(u32::MAX - 1, 2));
        assert!(!Snapshot::newer_sequence(2, 2));
        assert!(!Snapshot::newer_sequence(0, u32::MAX - 1));
        assert_eq!(Snapshot::decode(&snapshot.encode()), Some(snapshot));
        assert_eq!(
            script_frame(0),
            [
                0x04, 0x5a, 0xa5, 0xef, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
        assert_eq!(script_frame(2)[16], 37);
        assert_eq!(script_frame(3)[17], 211);
    }
}
