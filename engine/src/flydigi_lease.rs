#![allow(dead_code)]
// SPDX-License-Identifier: GPL-3.0-only
//! Shared schema for the Flydigi direct-grip host lease mapping.
//! This is separate from the 1552-byte Session settings ABI; the last three
//! settings fields remain untouched.

pub const SIZE: usize = 64;
pub const MAGIC: u32 = 0x464c_4752; // "FLGR"
pub const VERSION: u32 = 1;
pub const STATE_INVALID: u32 = 0;
pub const STATE_ACTIVE: u32 = 1;
pub const PREFIX: &str = r"Local\BTHaptics.FlydigiDirectGripLease.";
pub const MAX_AGE_MS: u32 = 1000;
pub const RECEIVER_PROCESS_SESSION_PREFIX: &str = "APEX5ReceiverProcess_";
pub const RECEIVER_PROCESS_LEASE_PREFIX: &str = r"Local\BTHaptics.FlydigiReceiverProcessLease.";
pub const RECEIVER_PROCESS_MAX_SECS: u64 = 900;
pub const RECEIVER_VALIDATION_MAX_SECS: u64 = 30;

pub const MAGIC_OFFSET: usize = 0;
pub const VERSION_OFFSET: usize = 4;
pub const STATE_OFFSET: usize = 8;
pub const TOKEN_OFFSET: usize = 16;
pub const HOST_TICK_OFFSET: usize = 24;
pub const ENDPOINT_GENERATION_OFFSET: usize = 28;
pub const PARENT_BIRTH_OFFSET: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeaseSnapshot {
    pub magic: u32,
    pub version: u32,
    pub state: u32,
    pub token: u64,
    pub host_tick: u32,
    pub endpoint_generation: u32,
    pub parent_birth: u64,
}

impl LeaseSnapshot {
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
        Some(Self {
            magic: u32_at(MAGIC_OFFSET)?,
            version: u32_at(VERSION_OFFSET)?,
            state: u32_at(STATE_OFFSET)?,
            token: u64_at(TOKEN_OFFSET)?,
            host_tick: u32_at(HOST_TICK_OFFSET)?,
            endpoint_generation: u32_at(ENDPOINT_GENERATION_OFFSET)?,
            parent_birth: u64_at(PARENT_BIRTH_OFFSET)?,
        })
    }

    pub fn fresh(&self, now_tick: u32) -> bool {
        self.magic == MAGIC
            && self.version == VERSION
            && self.state == STATE_ACTIVE
            && self.token != 0
            && now_tick.wrapping_sub(self.host_tick) <= MAX_AGE_MS
    }
}

fn valid_suffix(suffix: &str) -> bool {
    suffix.len() == 32
        && suffix.bytes().all(|b| b.is_ascii_hexdigit())
        && suffix.bytes().any(|b| b != b'0')
}

pub fn valid_name(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(valid_suffix)
}

pub fn valid_pair(session_name: &str, lease_name: &str, token: u64) -> bool {
    let Some(suffix) = session_name.strip_prefix("APEX5Studio_") else {
        return false;
    };
    valid_suffix(suffix)
        && lease_name.strip_prefix(PREFIX) == Some(suffix)
        && u64::from_str_radix(&suffix[16..], 16).is_ok_and(|n| token == n.max(1))
}

/// The daily receiver grant cannot open the wired/30s-lab authority and
/// vice versa. The underlying immutable header and freshness ABI are shared.
pub fn valid_receiver_process_name(name: &str) -> bool {
    name.strip_prefix(RECEIVER_PROCESS_LEASE_PREFIX)
        .is_some_and(valid_suffix)
}

pub fn valid_receiver_process_pair(session_name: &str, lease_name: &str, token: u64) -> bool {
    let Some(suffix) = session_name.strip_prefix(RECEIVER_PROCESS_SESSION_PREFIX) else {
        return false;
    };
    valid_suffix(suffix)
        && lease_name.strip_prefix(RECEIVER_PROCESS_LEASE_PREFIX) == Some(suffix)
        && u64::from_str_radix(&suffix[16..], 16).is_ok_and(|n| token == n.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lease_schema_wrap_and_name_prefix_are_strict() {
        let mut bytes = [0u8; SIZE];
        bytes[MAGIC_OFFSET..MAGIC_OFFSET + 4].copy_from_slice(&MAGIC.to_le_bytes());
        bytes[VERSION_OFFSET..VERSION_OFFSET + 4].copy_from_slice(&VERSION.to_le_bytes());
        bytes[STATE_OFFSET..STATE_OFFSET + 4].copy_from_slice(&STATE_ACTIVE.to_le_bytes());
        bytes[TOKEN_OFFSET..TOKEN_OFFSET + 8]
            .copy_from_slice(&0x1234_5678_9abc_def0u64.to_le_bytes());
        bytes[HOST_TICK_OFFSET..HOST_TICK_OFFSET + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes[ENDPOINT_GENERATION_OFFSET..ENDPOINT_GENERATION_OFFSET + 4]
            .copy_from_slice(&7u32.to_le_bytes());
        bytes[PARENT_BIRTH_OFFSET..PARENT_BIRTH_OFFSET + 8]
            .copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        let lease = LeaseSnapshot::decode(&bytes).unwrap();
        assert_eq!(lease.token, 0x1234_5678_9abc_def0);
        assert!(lease.fresh(100));
        assert!(lease.fresh(999));
        assert!(!lease.fresh(1001));
        let suffix = "0123456789abcdef0123456789abcdef";
        let name = format!("{PREFIX}{suffix}");
        assert!(valid_name(&name));
        assert!(valid_pair(
            &format!("APEX5Studio_{suffix}"),
            &name,
            0x0123456789abcdef
        ));
        assert!(!valid_pair(&format!("APEX5Studio_{suffix}"), &name, 9));
        assert!(!valid_pair(
            "APEX5Studio_11111111111111111111111111111111",
            &name,
            0x0123456789abcdef
        ));
        assert!(!valid_name(r"Local\BTHaptics.FlydigiDirectGripLease.abc"));
        for name in [
            r"Local\BTHaptics.FlydigiDirectGripLease.",
            r"Global\BTHaptics.FlydigiDirectGripLease.abc",
            r"Local\BTHaptics.FlydigiDirectGripLease.abc\def",
        ] {
            assert!(!valid_name(name), "{name}");
        }
    }
    #[test]
    fn receiver_process_lease_names_are_disjoint_and_bound_to_exact_pair() {
        let suffix = "11223344556677880123456789abcdef";
        let session = format!("{RECEIVER_PROCESS_SESSION_PREFIX}{suffix}");
        let lease = format!("{RECEIVER_PROCESS_LEASE_PREFIX}{suffix}");
        let legacy_session = format!("APEX5Studio_{suffix}");
        let legacy_lease = format!("{PREFIX}{suffix}");
        let token = 0x0123456789abcdef;
        assert!(valid_receiver_process_name(&lease));
        assert!(valid_receiver_process_pair(&session, &lease, token));
        assert!(!valid_name(&lease));
        assert!(!valid_pair(&session, &lease, token));
        assert!(!valid_receiver_process_name(&legacy_lease));
        assert!(!valid_receiver_process_pair(&legacy_session, &lease, token));
        assert!(!valid_receiver_process_pair(&session, &legacy_lease, token));
        assert!(!valid_receiver_process_pair(&session, &lease, token + 1));
        assert!(!valid_receiver_process_pair(
            &session,
            &format!("{RECEIVER_PROCESS_LEASE_PREFIX}{}", "1".repeat(32)),
            token
        ));
        assert!(!valid_receiver_process_name(&format!(
            "{RECEIVER_PROCESS_LEASE_PREFIX}{}",
            "0".repeat(32)
        )));
        assert_eq!(RECEIVER_PROCESS_MAX_SECS, 900);
        assert_eq!(RECEIVER_VALIDATION_MAX_SECS, 30);
    }
}
