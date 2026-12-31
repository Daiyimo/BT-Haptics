// SPDX-License-Identifier: GPL-3.0-only
//! Pure timestamp and continuity checks for the Flydigi-only WASAPI path.
//! The unit is 100ns, not raw QPC counts (IAudioCaptureClient::GetBuffer).
pub(crate) const SOURCE_MAX_AGE_100NS: u64 = 500_000; // 50ms
const QPC_100NS_PER_SECOND: u128 = 10_000_000;
pub(crate) fn qpc_100ns(counter: u64, frequency: u64) -> Option<u64> {
    if frequency == 0 {
        return None;
    }
    u64::try_from(u128::from(counter) * QPC_100NS_PER_SECOND / u128::from(frequency)).ok()
}
pub(crate) fn source_fresh(qpc: u64, now: u64) -> bool {
    qpc != 0 && qpc <= now && now - qpc < SOURCE_MAX_AGE_100NS
}
/// Keep the exact rejection policy and its high-water updates, but distinguish
/// evidence instead of treating every dropped packet as an unspecified reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PacketReject {
    Empty,
    Discontinuity,
    TimestampError,
    QpcZero,
    QpcFuture,
    PositionOverflow,
    BeforeBarrier,
    QpcNonMonotonic,
    PositionGap(u64),
    Oversize,
    Stale,
}
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CaptureTimeline {
    last_qpc: Option<u64>,
    last_end: Option<u64>,
    barrier: u64,
}
impl CaptureTimeline {
    /// Owner startup and settings change set a local source-time watermark.
    /// A buffered packet from an older generation can never renew freshness.
    pub(crate) fn barrier(&mut self, now_100ns: u64) {
        self.barrier = self.barrier.max(now_100ns);
        self.last_end = None;
    }
    #[allow(clippy::too_many_arguments)] // mirrors the packet metadata contract
    pub(crate) fn packet_checked(
        &mut self,
        qpc: u64,
        position: u64,
        count: u32,
        now: u64,
        rate: u32,
        discontinuity: bool,
        timestamp_error: bool,
    ) -> Result<(), PacketReject> {
        if count == 0 {
            return Err(PacketReject::Empty);
        }
        if discontinuity || timestamp_error || qpc == 0 || qpc > now {
            // Keep accepted QPC high-water; do not trust this packet's position.
            self.last_end = None;
            return Err(if discontinuity {
                PacketReject::Discontinuity
            } else if timestamp_error {
                PacketReject::TimestampError
            } else if qpc == 0 {
                PacketReject::QpcZero
            } else {
                PacketReject::QpcFuture
            });
        }
        let max_frames = rate.saturating_mul(50) / 1000;
        let Some(end) = position.checked_add(u64::from(count)) else {
            self.last_end = None;
            return Err(PacketReject::PositionOverflow);
        };
        if qpc <= self.barrier {
            return Err(PacketReject::BeforeBarrier);
        }
        if self.last_qpc.is_some_and(|last| qpc <= last) {
            return Err(PacketReject::QpcNonMonotonic);
        }
        let gap = self.last_end.map_or(0, |last| last.abs_diff(position));
        // Consume exactly the same trustworthy metadata high-water even when
        // an old packet, gap or oversized packet is discarded. Never regress.
        self.last_qpc = Some(qpc);
        self.last_end = Some(end);
        if gap != 0 {
            Err(PacketReject::PositionGap(gap))
        } else if count > max_frames {
            Err(PacketReject::Oversize)
        } else if !source_fresh(qpc, now) {
            Err(PacketReject::Stale)
        } else {
            Ok(())
        }
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn packet(
        &mut self,
        qpc: u64,
        position: u64,
        count: u32,
        now: u64,
        rate: u32,
        discontinuity: bool,
        timestamp_error: bool,
    ) -> bool {
        self.packet_checked(
            qpc,
            position,
            count,
            now,
            rate,
            discontinuity,
            timestamp_error,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qpc_unit_conversion_and_age_boundary() {
        assert_eq!(qpc_100ns(3_579_545, 3_579_545), Some(10_000_000));
        assert_eq!(qpc_100ns(1, 0), None);
        assert!(source_fresh(1_000_000, 1_499_999));
        assert!(!source_fresh(1_000_000, 1_500_000));
        assert!(!source_fresh(1_500_001, 1_500_000));
    }
    #[test]
    fn monotonic_and_flags_with_new_epoch() {
        let mut t = CaptureTimeline::default();
        assert!(t.packet(1_000_000, 0, 480, 1_100_000, 48_000, false, false));
        assert!(t.packet(1_100_000, 480, 480, 1_200_000, 48_000, false, false));
        assert!(!t.packet(1_100_000, 480, 480, 1_200_000, 48_000, false, false));
        assert!(!t.packet(1_200_000, 960, 480, 1_300_000, 48_000, true, false));
        assert!(!t.packet(1_300_000, 0, 480, 1_400_000, 48_000, false, true));
        assert!(t.packet(1_400_000, 1440, 480, 1_500_000, 48_000, false, false));
        assert!(!t.packet(1_500_000, 9999, 480, 1_600_000, 48_000, false, false));
        assert!(t.packet(1_600_000, 10479, 480, 1_700_000, 48_000, false, false));
    }
    #[test]
    fn startup_settings_stale_and_overflow_not_fresh() {
        let mut t = CaptureTimeline::default();
        t.barrier(1_000_000);
        assert!(!t.packet(999_000, 0, 480, 1_010_000, 48_000, false, false));
        assert!(t.packet(1_100_000, 480, 480, 1_200_000, 48_000, false, false));
        t.barrier(2_000_000);
        assert!(!t.packet(1_999_999, 960, 480, 2_010_000, 48_000, false, false));
        assert!(!t.packet(2_010_000, 1440, 480, 2_600_000, 48_000, false, false));
        assert!(!t.packet(2_599_000, u64::MAX, 480, 2_600_000, 48_000, false, false));
        assert!(!t.packet(2_600_000, 1920, 48_000, 2_601_000, 48_000, false, false));
        assert!(t.packet(2_650_000, 49920, 480, 2_660_000, 48_000, false, false));
    }
}
