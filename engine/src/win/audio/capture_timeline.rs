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
    PositionQualification,
    PositionModeChanged,
    QpcDurationGap,
    QpcDurationOverlap,
    QpcEpochDrift,
}

// Only a successfully opened virtual process-loopback stream may select
// this measured zero-cursor policy. These are conservative bounds for
// time evidence, not measured device jitter guarantees.
const PROCESS_QUALIFY_PACKETS: u8 = 3;
const QPC_MAX_ERROR_100NS: u64 = 10_000; // 1ms, also limited to 1/8 packet duration
const QPC_RECHECK_100NS: u64 = 2_500_000; // re-anchor only after aligned 250ms
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessPositionMode {
    Undecided,
    ProbingZero,
    FramePositions,
    ZeroPosition,
    Invalid,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct QpcTiming {
    pub(crate) delta_100ns: u64,
    pub(crate) expected_100ns: u64,
    pub(crate) step_error_100ns: u64,
    pub(crate) epoch_error_100ns: u64,
}
#[derive(Clone, Copy, Debug)]
struct QpcChain {
    previous_qpc: u64,
    previous_count: u32,
    epoch_qpc: u64,
    epoch_frames: u64,
    streak: u8,
}
fn frames_100ns(frames: u64, rate: u32) -> Option<u64> {
    if rate == 0 {
        return None;
    }
    u64::try_from(u128::from(frames) * QPC_100NS_PER_SECOND / u128::from(rate)).ok()
}
impl QpcChain {
    fn new(qpc: u64, count: u32) -> Self {
        Self {
            previous_qpc: qpc,
            previous_count: count,
            epoch_qpc: qpc,
            epoch_frames: 0,
            streak: 1,
        }
    }
    fn advance(
        &mut self,
        qpc: u64,
        count: u32,
        rate: u32,
    ) -> (Result<(), PacketReject>, Option<QpcTiming>) {
        let Some(expected) = frames_100ns(u64::from(self.previous_count), rate) else {
            *self = Self::new(qpc, count);
            return (Err(PacketReject::QpcEpochDrift), None);
        };
        let Some(epoch_frames) = self
            .epoch_frames
            .checked_add(u64::from(self.previous_count))
        else {
            *self = Self::new(qpc, count);
            return (Err(PacketReject::QpcEpochDrift), None);
        };
        let Some(epoch_expected) = frames_100ns(epoch_frames, rate) else {
            *self = Self::new(qpc, count);
            return (Err(PacketReject::QpcEpochDrift), None);
        };
        let Some(delta) = qpc.checked_sub(self.previous_qpc) else {
            *self = Self::new(qpc, count);
            return (Err(PacketReject::QpcNonMonotonic), None);
        };
        let Some(epoch_delta) = qpc.checked_sub(self.epoch_qpc) else {
            *self = Self::new(qpc, count);
            return (Err(PacketReject::QpcNonMonotonic), None);
        };
        let timing = QpcTiming {
            delta_100ns: delta,
            expected_100ns: expected,
            step_error_100ns: delta.abs_diff(expected),
            epoch_error_100ns: epoch_delta.abs_diff(epoch_expected),
        };
        // At most 1ms, and never accept an ambiguous full missing packet.
        // Two ticks cover integer conversion of tiny valid frame durations.
        let allowed = (expected / 8).clamp(2, QPC_MAX_ERROR_100NS);
        let verdict = if timing.step_error_100ns > allowed {
            Err(if delta > expected {
                PacketReject::QpcDurationGap
            } else {
                PacketReject::QpcDurationOverlap
            })
        } else if timing.epoch_error_100ns > QPC_MAX_ERROR_100NS {
            Err(PacketReject::QpcEpochDrift)
        } else {
            Ok(())
        };
        if verdict.is_err() {
            // Current *trustworthy, fresh* metadata is consumed as high-water,
            // but its samples are discarded. Require three wholly new aligned
            // observations before authorizing a subsequent packet.
            *self = Self::new(qpc, count);
        } else {
            self.previous_qpc = qpc;
            self.previous_count = count;
            self.streak = self
                .streak
                .saturating_add(1)
                .min(PROCESS_QUALIFY_PACKETS + 1);
            if epoch_expected >= QPC_RECHECK_100NS {
                self.epoch_qpc = qpc;
                self.epoch_frames = 0;
            } else {
                self.epoch_frames = epoch_frames;
            }
        }
        (verdict, Some(timing))
    }
}
#[derive(Clone, Copy, Debug)]
struct ProcessClock {
    mode: ProcessPositionMode,
    // Only initial credible zero followed by exact contiguous nonzero may
    // select ordinary frame positions. Two trustworthy zero observations
    // make a later nonzero mode change ambiguous; never silently switch.
    observed_zeros: u8,
    chain: Option<QpcChain>,
    last_timing: Option<QpcTiming>,
}
impl Default for ProcessClock {
    fn default() -> Self {
        Self {
            mode: ProcessPositionMode::Undecided,
            observed_zeros: 0,
            chain: None,
            last_timing: None,
        }
    }
}
impl ProcessClock {
    fn reset_chain(&mut self) {
        self.chain = None;
        self.last_timing = None;
        if self.mode == ProcessPositionMode::ProbingZero && self.observed_zeros == 1 {
            // A lone *unconfirmed* initial zero is normal for a real
            // position stream. Re-evaluate only before repeated evidence.
            self.mode = ProcessPositionMode::Undecided;
            self.observed_zeros = 0;
        }
    }
    fn next_qpc(&mut self, qpc: u64, count: u32, rate: u32) -> Result<(), PacketReject> {
        self.last_timing = None;
        if let Some(chain) = self.chain.as_mut() {
            let (result, timing) = chain.advance(qpc, count, rate);
            self.last_timing = timing;
            result
        } else {
            self.chain = Some(QpcChain::new(qpc, count));
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CaptureTimeline {
    last_qpc: Option<u64>,
    last_end: Option<u64>,
    barrier: u64,
    process: Option<ProcessClock>,
}
impl CaptureTimeline {
    pub(crate) fn for_process_loopback() -> Self {
        Self {
            process: Some(ProcessClock::default()),
            ..Default::default()
        }
    }
    pub(crate) fn is_process_loopback(&self) -> bool {
        self.process.is_some()
    }
    pub(crate) fn process_position_mode(&self) -> Option<ProcessPositionMode> {
        self.process.as_ref().map(|p| p.mode)
    }
    pub(crate) fn qpc_timing(&self) -> Option<QpcTiming> {
        self.process.as_ref().and_then(|p| p.last_timing)
    }
    /// Owner startup and settings change set a local source-time watermark.
    /// A buffered packet from an older generation can never renew freshness.
    pub(crate) fn barrier(&mut self, now_100ns: u64) {
        self.barrier = self.barrier.max(now_100ns);
        self.last_end = None;
        if let Some(p) = self.process.as_mut() {
            p.reset_chain();
        }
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
        if self.process.is_some() {
            self.packet_process(
                qpc,
                position,
                count,
                now,
                rate,
                discontinuity,
                timestamp_error,
            )
        } else {
            self.packet_exact(
                qpc,
                position,
                count,
                now,
                rate,
                discontinuity,
                timestamp_error,
            )
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn packet_process(
        &mut self,
        qpc: u64,
        position: u64,
        count: u32,
        now: u64,
        rate: u32,
        discontinuity: bool,
        timestamp_error: bool,
    ) -> Result<(), PacketReject> {
        let mode = self.process.as_ref().expect("exact process policy").mode;
        self.process.as_mut().unwrap().last_timing = None;
        if mode == ProcessPositionMode::Invalid {
            return Err(PacketReject::PositionModeChanged);
        }
        if mode == ProcessPositionMode::FramePositions {
            // A valid return to zero after proven real nonzero positions is
            // a mode change, not permission to auto-enable zero-QPC mode.
            let trustworthy = count != 0
                && count <= rate.saturating_mul(50) / 1000
                && !discontinuity
                && !timestamp_error
                && source_fresh(qpc, now)
                && qpc > self.barrier
                && self.last_qpc.is_none_or(|last| qpc > last);
            if trustworthy && position == 0 {
                self.process.as_mut().unwrap().mode = ProcessPositionMode::Invalid;
                return Err(PacketReject::PositionModeChanged);
            }
            return self.packet_exact(
                qpc,
                position,
                count,
                now,
                rate,
                discontinuity,
                timestamp_error,
            );
        }
        let Some(end) = position.checked_add(u64::from(count)) else {
            self.last_end = None;
            self.process.as_mut().unwrap().reset_chain();
            return Err(PacketReject::PositionOverflow);
        };
        if count == 0 {
            return Err(PacketReject::Empty);
        }
        if discontinuity || timestamp_error || qpc == 0 || qpc > now {
            self.last_end = None;
            self.process.as_mut().unwrap().reset_chain();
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
        if qpc <= self.barrier || self.last_qpc.is_some_and(|last| qpc <= last) {
            self.last_end = None;
            self.process.as_mut().unwrap().reset_chain();
            return Err(if qpc <= self.barrier {
                PacketReject::BeforeBarrier
            } else {
                PacketReject::QpcNonMonotonic
            });
        }
        if count > rate.saturating_mul(50) / 1000 || !source_fresh(qpc, now) {
            self.last_qpc = Some(qpc);
            self.last_end = None;
            self.process.as_mut().unwrap().reset_chain();
            return Err(if count > rate.saturating_mul(50) / 1000 {
                PacketReject::Oversize
            } else {
                PacketReject::Stale
            });
        }
        // Trustworthy fresh metadata: inspect mode and duration separately.
        let p = self.process.as_mut().unwrap();
        if position != 0 {
            if p.mode == ProcessPositionMode::Undecided {
                p.mode = ProcessPositionMode::FramePositions;
                p.reset_chain();
                return self.packet_exact(
                    qpc,
                    position,
                    count,
                    now,
                    rate,
                    discontinuity,
                    timestamp_error,
                );
            }
            if p.mode == ProcessPositionMode::ProbingZero
                && p.observed_zeros == 1
                && self.last_end == Some(position)
                && p.chain.is_some()
                && p.next_qpc(qpc, count, rate).is_ok()
            {
                // Natural first position=0, then exactly its frame count.
                p.mode = ProcessPositionMode::FramePositions;
                p.reset_chain();
                return self.packet_exact(
                    qpc,
                    position,
                    count,
                    now,
                    rate,
                    discontinuity,
                    timestamp_error,
                );
            }
            p.mode = ProcessPositionMode::Invalid;
            p.chain = None;
            return Err(PacketReject::PositionModeChanged);
        }
        if p.mode == ProcessPositionMode::Undecided {
            p.mode = ProcessPositionMode::ProbingZero;
        }
        p.observed_zeros = p.observed_zeros.saturating_add(1).min(2);
        let aligned = p.next_qpc(qpc, count, rate);
        // Never rewind raw source high-water. A trustworthy gap can become a
        // new qualification anchor, but not an accepted audio packet.
        self.last_qpc = Some(qpc);
        self.last_end = Some(end);
        aligned?;
        let streak = p.chain.as_ref().map_or(0, |v| v.streak);
        if streak >= PROCESS_QUALIFY_PACKETS {
            p.mode = ProcessPositionMode::ZeroPosition;
        }
        // All three qualification packets are discarded, including the one
        // that proves the mode; only a subsequent contiguous packet can feed
        // DSP. A gap/barrier/flags/expired packet requires requalification.
        if streak <= PROCESS_QUALIFY_PACKETS {
            return Err(PacketReject::PositionQualification);
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)] // exact physical/system/rear policy unchanged
    fn packet_exact(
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
    fn process_zero(t: &mut CaptureTimeline, qpc: u64) -> Result<(), PacketReject> {
        t.packet_checked(qpc, 0, 441, qpc + 118_900, 44_100, false, false)
    }
    fn qualified() -> CaptureTimeline {
        let mut t = CaptureTimeline::for_process_loopback();
        t.barrier(900_000);
        for qpc in [1_000_000, 1_100_000, 1_200_000] {
            assert_eq!(
                process_zero(&mut t, qpc),
                Err(PacketReject::PositionQualification)
            );
        }
        assert_eq!(
            t.process_position_mode(),
            Some(ProcessPositionMode::ZeroPosition)
        );
        assert_eq!(process_zero(&mut t, 1_300_000), Ok(()));
        t
    }
    #[test]
    fn process_zero_position_requires_three_discarded_qualification_packets_and_mode_change_is_terminal()
     {
        let mut t = qualified();
        assert_eq!(process_zero(&mut t, 1_398_000), Ok(())); // -0.2ms
        assert_eq!(process_zero(&mut t, 1_500_000), Ok(())); // +0.2ms
        assert_eq!(t.qpc_timing().unwrap().delta_100ns, 102_000);
        assert_eq!(t.qpc_timing().unwrap().step_error_100ns, 2_000);
        assert_eq!(
            t.packet_checked(1_600_000, 441, 441, 1_710_000, 44_100, false, false),
            Err(PacketReject::PositionModeChanged)
        );
        assert_eq!(
            t.process_position_mode(),
            Some(ProcessPositionMode::Invalid)
        );
        t.barrier(1_650_000);
        assert_eq!(
            process_zero(&mut t, 1_700_000),
            Err(PacketReject::PositionModeChanged)
        );

        // Even before qualification completes, repeated trustworthy zeros
        // cannot transparently switch to a mixed nonzero cursor.
        let mut p = CaptureTimeline::for_process_loopback();
        assert_eq!(
            process_zero(&mut p, 1_000_000),
            Err(PacketReject::PositionQualification)
        );
        assert_eq!(
            process_zero(&mut p, 1_100_000),
            Err(PacketReject::PositionQualification)
        );
        assert_eq!(
            p.packet_checked(1_200_000, 441, 441, 1_310_000, 44_100, false, false),
            Err(PacketReject::PositionModeChanged)
        );
    }

    #[test]
    fn process_zero_position_qpc_missing_overlap_epoch_drift_and_replay_requalify() {
        let mut t = qualified();
        // A missing normal 441-frame packet implies 20ms, not the expected
        // 10ms. A half-packet overlap is likewise not a fresh continuation.
        assert_eq!(
            process_zero(&mut t, 1_500_000),
            Err(PacketReject::QpcDurationGap)
        );
        assert_eq!(
            process_zero(&mut t, 1_550_000),
            Err(PacketReject::QpcDurationOverlap)
        );
        assert_eq!(
            process_zero(&mut t, 1_650_000),
            Err(PacketReject::PositionQualification)
        );
        assert_eq!(
            process_zero(&mut t, 1_750_000),
            Err(PacketReject::PositionQualification)
        );
        assert_eq!(process_zero(&mut t, 1_850_000), Ok(()));
        assert_eq!(
            process_zero(&mut t, 1_850_000),
            Err(PacketReject::QpcNonMonotonic)
        );
        assert_eq!(
            process_zero(&mut t, 1_840_000),
            Err(PacketReject::QpcNonMonotonic)
        );
        for qpc in [1_950_000, 2_050_000, 2_150_000] {
            assert_eq!(
                process_zero(&mut t, qpc),
                Err(PacketReject::PositionQualification)
            );
        }
        assert_eq!(process_zero(&mut t, 2_250_000), Ok(()));
        // Per-step 0.2ms bias fits the local threshold but cumulative
        // deviation cannot be hidden across the 250ms anchor window.
        let mut t = qualified();
        for i in 1..=5 {
            assert_eq!(process_zero(&mut t, 1_300_000 + i * 102_000), Ok(()));
        }
        assert_eq!(
            process_zero(&mut t, 1_300_000 + 6 * 102_000),
            Err(PacketReject::QpcEpochDrift)
        );
        let timing = t.qpc_timing().unwrap();
        assert_eq!(timing.step_error_100ns, 2_000);
        assert_eq!(timing.epoch_error_100ns, 12_000);
    }

    #[test]
    fn process_zero_position_flags_expiry_future_watermark_and_variable_packet_duration() {
        let mut t = qualified();
        assert_eq!(
            t.packet_checked(1_400_000, 0, 441, 1_900_000, 44_100, false, false),
            Err(PacketReject::Stale)
        );
        assert_eq!(
            process_zero(&mut t, 1_400_000),
            Err(PacketReject::QpcNonMonotonic)
        );
        assert_eq!(
            t.packet_checked(9_000_000, 0, 441, 2_000_000, 44_100, false, false),
            Err(PacketReject::QpcFuture)
        );
        assert_eq!(
            t.packet_checked(2_000_000, 0, 441, 2_110_000, 44_100, true, false),
            Err(PacketReject::Discontinuity)
        );
        assert_eq!(
            t.packet_checked(2_100_000, 0, 441, 2_210_000, 44_100, false, true),
            Err(PacketReject::TimestampError)
        );
        assert_eq!(
            t.packet_checked(2_200_000, 0, 2206, 2_310_000, 44_100, false, false),
            Err(PacketReject::Oversize)
        );
        assert_eq!(
            process_zero(&mut t, 2_200_000),
            Err(PacketReject::QpcNonMonotonic)
        );
        t.barrier(2_250_000);
        assert_eq!(
            process_zero(&mut t, 2_250_000),
            Err(PacketReject::BeforeBarrier)
        );
        assert_eq!(
            t.process_position_mode(),
            Some(ProcessPositionMode::ZeroPosition)
        );
        // Separate age and source clock; the rejected future timestamp
        // never poisons the trusted high-water or re-times the old PCM.
        let base = 2_300_000;
        let mut cumulative = 0u64;
        for i in 0..12 {
            let count = if i % 2 == 0 { 220 } else { 221 };
            let qpc = base + frames_100ns(cumulative, 44_100).unwrap();
            let verdict = t.packet_checked(qpc, 0, count, qpc + 118_900, 44_100, false, false);
            assert_eq!(
                verdict,
                if i < 3 {
                    Err(PacketReject::PositionQualification)
                } else {
                    Ok(())
                }
            );
            cumulative += u64::from(count);
        }
        assert_eq!(
            t.process_position_mode(),
            Some(ProcessPositionMode::ZeroPosition)
        );
    }

    #[test]
    fn process_native_position_mode_stays_exact_and_physical_default_never_uses_qpc_fallback() {
        let mut t = CaptureTimeline::for_process_loopback();
        assert_eq!(
            process_zero(&mut t, 1_000_000),
            Err(PacketReject::PositionQualification)
        );
        assert_eq!(
            t.packet_checked(1_100_000, 441, 441, 1_210_000, 44_100, false, false),
            Ok(())
        );
        assert_eq!(
            t.process_position_mode(),
            Some(ProcessPositionMode::FramePositions)
        );
        assert_eq!(
            t.packet_checked(1_200_000, 882, 441, 1_310_000, 44_100, false, false),
            Ok(())
        );
        assert_eq!(
            process_zero(&mut t, 1_300_000),
            Err(PacketReject::PositionModeChanged)
        );
        assert_eq!(
            process_zero(&mut t, 1_400_000),
            Err(PacketReject::PositionModeChanged)
        );

        let mut t = CaptureTimeline::default();
        assert!(!t.is_process_loopback());
        assert_eq!(process_zero(&mut t, 1_000_000), Ok(()));
        for qpc in [1_100_000, 1_200_000, 1_300_000] {
            assert!(matches!(
                process_zero(&mut t, qpc),
                Err(PacketReject::PositionGap(441))
            ));
        }
        assert_eq!(t.process_position_mode(), None);
    }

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
