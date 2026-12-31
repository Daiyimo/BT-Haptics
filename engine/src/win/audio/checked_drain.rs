// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Bounded packet drain shared by live checked WASAPI and the deterministic
//! software fixture. Never expose raw audio/absolute clock or process data in
//! diagnostics. The ordinary legacy drain and native Betong route are unchanged.
use super::{
    CaptureTimeline, Format,
    capture_timeline::{self, PacketReject, ProcessPositionMode},
};
use std::{fmt, slice, time::Instant};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, IAudioCaptureClient,
};

const MAX_PACKETS: usize = 16;
const SILENT: u32 = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
const DISCONTINUITY: u32 = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;
const TIMESTAMP_ERROR: u32 = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CaptureDrainStats {
    pub(crate) drains: u64,
    pub(crate) empty_queue: u64,
    pub(crate) empty_drains: u64,
    pub(crate) packets: u64,
    pub(crate) packet_frames: u64,
    pub(crate) accepted_frames: u64,
    pub(crate) silent_packets: u64,
    pub(crate) silent_frames: u64,
    pub(crate) zero_position: u64,
    pub(crate) zero_count: u64,
    pub(crate) peek_count_mismatch: u64,
    pub(crate) discontinuity_flags: u64,
    pub(crate) timestamp_error_flags: u64,
    pub(crate) reject_discontinuity: u64,
    pub(crate) reject_timestamp: u64,
    pub(crate) reject_qpc_zero: u64,
    pub(crate) reject_qpc_future: u64,
    pub(crate) reject_barrier: u64,
    pub(crate) reject_nonmonotonic: u64,
    pub(crate) reject_position_gap: u64,
    pub(crate) reject_position_overflow: u64,
    pub(crate) reject_oversize: u64,
    pub(crate) reject_stale: u64,
    pub(crate) process_zero_mode_packets: u64,
    pub(crate) process_position_mode_packets: u64,
    pub(crate) reject_position_qualification: u64,
    pub(crate) reject_position_mode_changed: u64,
    pub(crate) reject_qpc_duration_gap: u64,
    pub(crate) reject_qpc_duration_overlap: u64,
    pub(crate) reject_qpc_epoch_drift: u64,
    pub(crate) qpc_timing_pairs: u64,
    pub(crate) min_qpc_delta_100ns: u64,
    pub(crate) max_qpc_delta_100ns: u64,
    pub(crate) min_qpc_expected_100ns: u64,
    pub(crate) max_qpc_expected_100ns: u64,
    pub(crate) max_qpc_step_error_100ns: u64,
    pub(crate) max_qpc_epoch_error_100ns: u64,
    pub(crate) reject_batch_limit: u64,
    pub(crate) reset_batches: u64,
    pub(crate) late_batch: u64,
    pub(crate) packet_budget_exhausted: u64,
    pub(crate) queued_after_budget_frames: u64,
    pub(crate) max_packet_frames: u64,
    pub(crate) max_gap_frames: u64,
    pub(crate) max_source_age_100ns: u64,
    pub(crate) max_drain_us: u64,
}
impl CaptureDrainStats {
    pub(crate) fn merge(&mut self, other: Self) {
        macro_rules! sums{($($f:ident),*)=>{$(self.$f=self.$f.saturating_add(other.$f);)*}}
        sums!(
            drains,
            empty_queue,
            empty_drains,
            packets,
            packet_frames,
            accepted_frames,
            silent_packets,
            silent_frames,
            zero_position,
            zero_count,
            peek_count_mismatch,
            discontinuity_flags,
            timestamp_error_flags,
            reject_discontinuity,
            reject_timestamp,
            reject_qpc_zero,
            reject_qpc_future,
            reject_barrier,
            reject_nonmonotonic,
            reject_position_gap,
            reject_position_overflow,
            reject_oversize,
            reject_stale,
            process_zero_mode_packets,
            process_position_mode_packets,
            reject_position_qualification,
            reject_position_mode_changed,
            reject_qpc_duration_gap,
            reject_qpc_duration_overlap,
            reject_qpc_epoch_drift,
            qpc_timing_pairs,
            reject_batch_limit,
            reset_batches,
            late_batch,
            packet_budget_exhausted,
            queued_after_budget_frames
        );
        self.max_packet_frames = self.max_packet_frames.max(other.max_packet_frames);
        self.max_gap_frames = self.max_gap_frames.max(other.max_gap_frames);
        fn min_nonzero(a: u64, b: u64) -> u64 {
            match (a, b) {
                (0, v) | (v, 0) => v,
                _ => a.min(b),
            }
        }
        self.min_qpc_delta_100ns = min_nonzero(self.min_qpc_delta_100ns, other.min_qpc_delta_100ns);
        self.max_qpc_delta_100ns = self.max_qpc_delta_100ns.max(other.max_qpc_delta_100ns);
        self.min_qpc_expected_100ns =
            min_nonzero(self.min_qpc_expected_100ns, other.min_qpc_expected_100ns);
        self.max_qpc_expected_100ns = self
            .max_qpc_expected_100ns
            .max(other.max_qpc_expected_100ns);
        self.max_qpc_step_error_100ns = self
            .max_qpc_step_error_100ns
            .max(other.max_qpc_step_error_100ns);
        self.max_qpc_epoch_error_100ns = self
            .max_qpc_epoch_error_100ns
            .max(other.max_qpc_epoch_error_100ns);

        self.max_source_age_100ns = self.max_source_age_100ns.max(other.max_source_age_100ns);
        self.max_drain_us = self.max_drain_us.max(other.max_drain_us);
    }
    fn packet(&mut self, p: &RawPacket) {
        self.packets += 1;
        self.packet_frames += u64::from(p.count);
        self.max_packet_frames = self.max_packet_frames.max(u64::from(p.count));
        if p.count == 0 {
            self.zero_count += 1;
            return;
        }
        if p.position == 0 {
            self.zero_position += 1;
        }
        if p.flags & SILENT != 0 {
            self.silent_packets += 1;
            self.silent_frames += u64::from(p.count);
        }
        if p.flags & DISCONTINUITY != 0 {
            self.discontinuity_flags += 1;
        }
        if p.flags & TIMESTAMP_ERROR != 0 {
            self.timestamp_error_flags += 1;
        }
    }
    fn timeline_observation(&mut self, timeline: &CaptureTimeline) {
        match timeline.process_position_mode() {
            Some(ProcessPositionMode::ZeroPosition) => self.process_zero_mode_packets += 1,
            Some(ProcessPositionMode::FramePositions) => self.process_position_mode_packets += 1,
            _ => (),
        }
        if let Some(t) = timeline.qpc_timing() {
            self.qpc_timing_pairs += 1;
            if self.min_qpc_delta_100ns == 0 || t.delta_100ns < self.min_qpc_delta_100ns {
                self.min_qpc_delta_100ns = t.delta_100ns;
            }
            if self.min_qpc_expected_100ns == 0 || t.expected_100ns < self.min_qpc_expected_100ns {
                self.min_qpc_expected_100ns = t.expected_100ns;
            }
            self.max_qpc_delta_100ns = self.max_qpc_delta_100ns.max(t.delta_100ns);
            self.max_qpc_expected_100ns = self.max_qpc_expected_100ns.max(t.expected_100ns);
            self.max_qpc_step_error_100ns = self.max_qpc_step_error_100ns.max(t.step_error_100ns);
            self.max_qpc_epoch_error_100ns =
                self.max_qpc_epoch_error_100ns.max(t.epoch_error_100ns);
        }
    }
    fn rejected(&mut self, reason: PacketReject) {
        match reason {
            PacketReject::Empty => (), // counted once by packet()
            PacketReject::Discontinuity => self.reject_discontinuity += 1,
            PacketReject::TimestampError => self.reject_timestamp += 1,
            PacketReject::QpcZero => self.reject_qpc_zero += 1,
            PacketReject::QpcFuture => self.reject_qpc_future += 1,
            PacketReject::BeforeBarrier => self.reject_barrier += 1,
            PacketReject::QpcNonMonotonic => self.reject_nonmonotonic += 1,
            PacketReject::PositionGap(gap) => {
                self.reject_position_gap += 1;
                self.max_gap_frames = self.max_gap_frames.max(gap);
            }
            PacketReject::PositionOverflow => self.reject_position_overflow += 1,
            PacketReject::Oversize => self.reject_oversize += 1,
            PacketReject::Stale => self.reject_stale += 1,
            PacketReject::PositionQualification => self.reject_position_qualification += 1,
            PacketReject::PositionModeChanged => self.reject_position_mode_changed += 1,
            PacketReject::QpcDurationGap => self.reject_qpc_duration_gap += 1,
            PacketReject::QpcDurationOverlap => self.reject_qpc_duration_overlap += 1,
            PacketReject::QpcEpochDrift => self.reject_qpc_epoch_drift += 1,
        }
    }
}
impl fmt::Display for CaptureDrainStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "drains={} empty_queue={} empty_drains={} packets={} frames={} accepted_frames={} silent_packets={} silent_frames={} zero_position={} zero_count={} peek_count_mismatch={} flags_discontinuity={} flags_timestamp_error={} reject_discontinuity={} reject_timestamp={} reject_qpc_zero={} reject_qpc_future={} reject_barrier={} reject_nonmonotonic={} reject_position_gap={} reject_position_overflow={} reject_oversize={} reject_stale={} reject_batch_limit={} reset_batches={} late_batch={} packet_budget_exhausted={} queued_after_budget_frames={} max_packet_frames={} max_gap_frames={} max_source_age_ms={:.2} max_drain_ms={:.2}",
            self.drains,
            self.empty_queue,
            self.empty_drains,
            self.packets,
            self.packet_frames,
            self.accepted_frames,
            self.silent_packets,
            self.silent_frames,
            self.zero_position,
            self.zero_count,
            self.peek_count_mismatch,
            self.discontinuity_flags,
            self.timestamp_error_flags,
            self.reject_discontinuity,
            self.reject_timestamp,
            self.reject_qpc_zero,
            self.reject_qpc_future,
            self.reject_barrier,
            self.reject_nonmonotonic,
            self.reject_position_gap,
            self.reject_position_overflow,
            self.reject_oversize,
            self.reject_stale,
            self.reject_batch_limit,
            self.reset_batches,
            self.late_batch,
            self.packet_budget_exhausted,
            self.queued_after_budget_frames,
            self.max_packet_frames,
            self.max_gap_frames,
            self.max_source_age_100ns as f64 / 10_000.0,
            self.max_drain_us as f64 / 1000.0
        )?;
        write!(
            f,
            " process_zero_mode_packets={} process_position_mode_packets={} reject_position_qualification={} reject_position_mode_changed={} reject_qpc_duration_gap={} reject_qpc_duration_overlap={} reject_qpc_epoch_drift={} qpc_timing_pairs={} min_qpc_delta_ms={:.4} max_qpc_delta_ms={:.4} min_qpc_expected_ms={:.4} max_qpc_expected_ms={:.4} max_qpc_step_error_ms={:.4} max_qpc_epoch_error_ms={:.4}",
            self.process_zero_mode_packets,
            self.process_position_mode_packets,
            self.reject_position_qualification,
            self.reject_position_mode_changed,
            self.reject_qpc_duration_gap,
            self.reject_qpc_duration_overlap,
            self.reject_qpc_epoch_drift,
            self.qpc_timing_pairs,
            self.min_qpc_delta_100ns as f64 / 10000.0,
            self.max_qpc_delta_100ns as f64 / 10000.0,
            self.min_qpc_expected_100ns as f64 / 10000.0,
            self.max_qpc_expected_100ns as f64 / 10000.0,
            self.max_qpc_step_error_100ns as f64 / 10000.0,
            self.max_qpc_epoch_error_100ns as f64 / 10000.0
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fault {
    op: &'static str,
    hr: Option<u32>,
}
impl Fault {
    fn operation(op: &'static str) -> Self {
        Self { op, hr: None }
    }
    fn windows(op: &'static str, e: windows::core::Error) -> Self {
        Self {
            op,
            hr: Some(e.code().0 as u32),
        }
    }
}
#[derive(Debug)]
pub(crate) struct CaptureDrainError {
    fault: Fault,
    pub(crate) stats: Box<CaptureDrainStats>,
}
impl fmt::Display for CaptureDrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "op={} ", self.fault.op)?;
        if let Some(hr) = self.fault.hr {
            write!(f, "hresult=0x{hr:08X} ")?;
        } else {
            write!(f, "hresult=none ")?;
        }
        write!(
            f,
            "packets={} frames={} queued_after_budget_frames={} drain_ms={:.2}; {}",
            self.stats.packets,
            self.stats.packet_frames,
            self.stats.queued_after_budget_frames,
            self.stats.max_drain_us as f64 / 1000.0,
            self.stats
        )
    }
}
impl std::error::Error for CaptureDrainError {}
pub(crate) struct CheckedDrain {
    pub(crate) reset: bool,
    pub(crate) oldest_packet_100ns: Option<u64>,
    pub(crate) stats: CaptureDrainStats,
}
struct RawPacket {
    data: *const u8,
    count: u32,
    flags: u32,
    position: u64,
    qpc: u64,
}
/// # Safety
/// A successful non-silent, non-empty packet's pointer is valid for
/// count * the stream stride bytes until release(count). The reader must
/// acquire and release on the same thread and must not reopen the source.
unsafe trait PacketSource {
    fn next_size(&mut self) -> windows::core::Result<u32>;
    fn get(&mut self) -> windows::core::Result<RawPacket>;
    fn release(&mut self, count: u32) -> windows::core::Result<()>;
}
struct Wasapi<'a>(&'a IAudioCaptureClient);
// All three calls target exactly the already-open capture and current COM thread.
unsafe impl PacketSource for Wasapi<'_> {
    fn next_size(&mut self) -> windows::core::Result<u32> {
        unsafe { self.0.GetNextPacketSize() }
    }
    fn get(&mut self) -> windows::core::Result<RawPacket> {
        let (mut data, mut count, mut flags, mut position, mut qpc) =
            (std::ptr::null_mut(), 0, 0, 0, 0);
        unsafe {
            self.0.GetBuffer(
                &mut data,
                &mut count,
                &mut flags,
                Some(&mut position),
                Some(&mut qpc),
            )?;
        }
        Ok(RawPacket {
            data,
            count,
            flags,
            position,
            qpc,
        })
    }
    fn release(&mut self, count: u32) -> windows::core::Result<()> {
        unsafe { self.0.ReleaseBuffer(count) }
    }
}

pub(super) fn drain_client(
    client: &IAudioCaptureClient,
    format: Format,
    rear: bool,
    timeline: &mut CaptureTimeline,
    frames: &mut Vec<[f32; 2]>,
) -> Result<CheckedDrain, CaptureDrainError> {
    frames.clear();
    let freq = super::super::apex_ring::qpc_frequency().map_err(|_| CaptureDrainError {
        fault: Fault::operation("QueryPerformanceFrequency"),
        stats: Box::new(CaptureDrainStats {
            drains: 1,
            ..Default::default()
        }),
    })?;
    let mut clock = || {
        let counter = super::super::apex_ring::qpc_now()
            .map_err(|_| Fault::operation("QueryPerformanceCounter"))?;
        capture_timeline::qpc_100ns(counter, freq).ok_or(Fault::operation("QPCConversion"))
    };
    drain_packets(
        &mut Wasapi(client),
        format,
        rear,
        timeline,
        frames,
        &mut clock,
    )
}

/// Same algorithm for real and scripted packet streams. An observed empty
/// queue ends this drain. The next packet arriving afterwards belongs to the
/// next scheduled drain; only a genuinely exhausted 16-packet budget may
/// inspect remaining queue depth and fail closed as backlog.
fn drain_packets<S: PacketSource>(
    source: &mut S,
    format: Format,
    rear: bool,
    timeline: &mut CaptureTimeline,
    frames: &mut Vec<[f32; 2]>,
    clock: &mut dyn FnMut() -> Result<u64, Fault>,
) -> Result<CheckedDrain, CaptureDrainError> {
    let began = Instant::now();
    frames.clear();
    let mut stats = CaptureDrainStats {
        drains: 1,
        ..Default::default()
    };
    let result = (|| -> Result<(bool, Option<u64>), Fault> {
        if rear && format.channels != 4 {
            return Err(Fault::operation("RearFormat"));
        }
        let max_frames = (format.rate.saturating_mul(50) / 1000) as usize;
        let mut reset = false;
        let mut oldest = None;
        let mut empty_observed = false;
        for _ in 0..MAX_PACKETS {
            let peek = source
                .next_size()
                .map_err(|e| Fault::windows("GetNextPacketSize", e))?;
            if peek == 0 {
                empty_observed = true;
                stats.empty_queue += 1;
                if stats.packets == 0 {
                    stats.empty_drains += 1;
                }
                break;
            }
            let p = source.get().map_err(|e| Fault::windows("GetBuffer", e))?;
            stats.packet(&p);
            if p.count != peek {
                stats.peek_count_mismatch += 1;
            }
            let stage = (|| -> Result<(), Fault> {
                if p.count == 0 {
                    return Ok(());
                }
                let now = clock()?;
                if p.qpc != 0 && p.qpc <= now {
                    stats.max_source_age_100ns = stats.max_source_age_100ns.max(now - p.qpc);
                }
                let decision = timeline.packet_checked(
                    p.qpc,
                    p.position,
                    p.count,
                    now,
                    format.rate,
                    p.flags & DISCONTINUITY != 0,
                    p.flags & TIMESTAMP_ERROR != 0,
                );
                stats.timeline_observation(timeline);
                let batch_full = frames.len().saturating_add(p.count as usize) > max_frames;
                // Keep the same packet and batch freshness/discontinuity policy.
                if let Err(reason) = decision {
                    stats.rejected(reason);
                    if reason == PacketReject::PositionModeChanged {
                        // ReleaseBuffer below still runs before this terminal
                        // error. Never switch/reopen a physical or process path.
                        return Err(Fault::operation("ProcessPositionModeChanged"));
                    }
                    reset = true;
                }
                if batch_full {
                    stats.reject_batch_limit += 1;
                    reset = true;
                }
                if reset {
                    frames.clear();
                    return Ok(());
                }
                if p.flags & SILENT != 0 {
                    frames.resize(frames.len() + p.count as usize, [0.; 2]);
                } else {
                    if p.data.is_null() {
                        return Err(Fault::operation("NullBuffer"));
                    }
                    let size = (p.count as usize)
                        .checked_mul(format.stride)
                        .ok_or(Fault::operation("PacketSizeOverflow"))?;
                    // SAFETY: PacketSource owns the valid buffer until release;
                    // current packet and staged batch are bounded to 50ms.
                    let pcm = unsafe { slice::from_raw_parts(p.data, size) };
                    frames.extend(pcm.chunks_exact(format.stride).map(|f| {
                        if rear {
                            format.rear(f)
                        } else {
                            format.stereo(f)
                        }
                    }));
                }
                oldest.get_or_insert(p.qpc);
                Ok(())
            })();
            // Always release successful GetBuffer, even malformed/clock
            // error. A release failure itself is terminal and retains HRESULT.
            source
                .release(p.count)
                .map_err(|e| Fault::windows("ReleaseBuffer", e))?;
            stage?;
        }
        if !empty_observed {
            stats.packet_budget_exhausted += 1;
            let queued = source
                .next_size()
                .map_err(|e| Fault::windows("GetNextPacketSizeAfterBudget", e))?;
            if queued != 0 {
                stats.queued_after_budget_frames = u64::from(queued);
                return Err(Fault::operation("PacketBudgetBacklog"));
            }
        }
        if let Some(qpc) = oldest {
            let now = clock()?;
            if qpc <= now {
                stats.max_source_age_100ns = stats.max_source_age_100ns.max(now - qpc);
            }
            if !capture_timeline::source_fresh(qpc, now) {
                stats.late_batch += 1;
                reset = true;
            }
        }
        if reset {
            frames.clear();
            oldest = None;
            stats.reset_batches += 1;
        }
        stats.accepted_frames = frames.len() as u64;
        Ok((reset, oldest))
    })();
    stats.max_drain_us = began.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
    match result {
        Ok((reset, oldest_packet_100ns)) => Ok(CheckedDrain {
            reset,
            oldest_packet_100ns,
            stats,
        }),
        Err(fault) => {
            frames.clear();
            Err(CaptureDrainError {
                fault,
                stats: Box::new(stats),
            })
        }
    }
}

#[cfg(any(test, feature = "lab-receiver-grip"))]
pub(super) mod synthetic {
    use super::*;
    use crate::win::audio::Encoding;
    use std::collections::VecDeque;

    pub(in crate::win) struct SyntheticPacket {
        pub(in crate::win) frames: u32,
        pub(in crate::win) position: u64,
        // Synthetic waveform phase is independent of reported cursor.
        pub(in crate::win) sample_offset: u64,
        pub(in crate::win) qpc: u64,
        pub(in crate::win) flags: u32,
        pub(in crate::win) amplitude: [f32; 2],
    }
    struct Packet {
        spec: SyntheticPacket,
        data: Vec<u8>,
    }
    impl Packet {
        fn new(spec: SyntheticPacket) -> Self {
            // Original deterministic test signal, no recordings or actual audio.
            let mut data = Vec::with_capacity(spec.frames as usize * 4);
            for i in 0..spec.frames {
                let t = (spec.sample_offset + u64::from(i)) as f32 / 44_100.0;
                for (side, hz) in [92.0f32, 151.0].into_iter().enumerate() {
                    let value = (t * std::f32::consts::TAU * hz).sin() * spec.amplitude[side];
                    data.extend_from_slice(&((value.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
                }
            }
            Self { spec, data }
        }
    }
    #[derive(Default)]
    struct FakeSource {
        pending: VecDeque<Packet>,
        scripted_next: VecDeque<u32>,
        held: Option<Packet>,
        next_calls: u32,
        releases: Vec<u32>,
        next_error: Option<u32>,
        get_error: Option<u32>,
        release_error: Option<u32>,
    }
    fn failure(code: u32) -> windows::core::Error {
        windows::core::Error::from_hresult(windows::core::HRESULT(code as i32))
    }
    // The held Vec owns the exact PCM bytes until release, satisfying
    // PacketSource's pointer/lifetime and same-thread contract. No COM.
    unsafe impl PacketSource for FakeSource {
        fn next_size(&mut self) -> windows::core::Result<u32> {
            assert!(self.held.is_none());
            self.next_calls += 1;
            if let Some(e) = self.next_error.take() {
                return Err(failure(e));
            }
            Ok(self
                .scripted_next
                .pop_front()
                .unwrap_or_else(|| self.pending.front().map_or(0, |p| p.spec.frames)))
        }
        fn get(&mut self) -> windows::core::Result<RawPacket> {
            assert!(self.held.is_none());
            if let Some(e) = self.get_error.take() {
                return Err(failure(e));
            }
            self.held = self.pending.pop_front();
            let p = self.held.as_ref().expect("script promised a packet");
            Ok(RawPacket {
                data: if p.spec.flags & SILENT != 0 {
                    std::ptr::null()
                } else {
                    p.data.as_ptr()
                },
                count: p.spec.frames,
                flags: p.spec.flags,
                position: p.spec.position,
                qpc: p.spec.qpc,
            })
        }
        fn release(&mut self, count: u32) -> windows::core::Result<()> {
            let p = self.held.take().expect("exactly one release per acquire");
            assert_eq!(count, p.spec.frames);
            self.releases.push(count);
            if let Some(e) = self.release_error.take() {
                return Err(failure(e));
            }
            Ok(())
        }
    }
    fn format() -> Format {
        // Same process-loopback format as Capture::start_process.
        Format {
            rate: 44_100,
            channels: 2,
            stride: 4,
            sample_size: 2,
            encoding: Encoding::I16,
        }
    }
    /// One deterministic packet through the actual bounded drain, with the
    /// identical 44.1kHz process PCM format. Lab selftest uses this before
    /// running the real DSP and output scheduler's memory-only fake.
    pub(in crate::win) fn process_batch(
        spec: SyntheticPacket,
        now: u64,
        timeline: &mut CaptureTimeline,
        frames: &mut Vec<[f32; 2]>,
    ) -> Result<CheckedDrain, CaptureDrainError> {
        let mut source = FakeSource::default();
        source.pending.push_back(Packet::new(spec));
        drain_packets(&mut source, format(), false, timeline, frames, &mut || {
            Ok(now)
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn spec(frames: u32, position: u64, qpc: u64, flags: u32) -> SyntheticPacket {
            SyntheticPacket {
                frames,
                position,
                sample_offset: position,
                qpc,
                flags,
                amplitude: [0.8, 0.3],
            }
        }
        #[test]
        fn checked_process_zero_position_thirty_seconds_with_bounded_qpc_jitter_and_exact_age() {
            let mut timeline = CaptureTimeline::for_process_loopback();
            timeline.barrier(900_000);
            let mut frames = Vec::new();
            let mut aggregate = CaptureDrainStats::default();
            // Reproduce the measured 441-frame, all-zero device positions.
            // Source age 11.89ms matches observed max; independent deterministic
            // timestamp jitter (not asserted to be measured) stays <1ms.
            let jitter = [0i64, 1800, -2200, 3200, -3000, 1000];
            for i in 0..3000u64 {
                let qpc =
                    (1_000_000i64 + i as i64 * 100_000 + jitter[i as usize % jitter.len()]) as u64;
                let mut packet = spec(441, 0, qpc, 0);
                packet.sample_offset = i * 441; // genuine advancing synthetic sample sequence
                let block =
                    process_batch(packet, qpc + 118_900, &mut timeline, &mut frames).unwrap();
                if i < 3 {
                    assert!(block.reset);
                    assert!(frames.is_empty());
                    assert_eq!(block.stats.reject_position_qualification, 1);
                } else {
                    assert!(!block.reset, "valid zero-position QPC packet {i} rejected");
                    assert_eq!(frames.len(), 441);
                    assert_eq!(block.oldest_packet_100ns, Some(qpc));
                }
                aggregate.merge(block.stats);
            }
            assert_eq!(aggregate.packets, 3000);
            assert_eq!(aggregate.zero_position, 3000);
            assert_eq!(aggregate.reject_position_qualification, 3);
            assert_eq!(aggregate.accepted_frames, 2997 * 441);
            assert_eq!(aggregate.reject_position_gap, 0);
            assert_eq!(aggregate.reject_qpc_duration_gap, 0);
            assert_eq!(aggregate.reject_qpc_duration_overlap, 0);
            assert_eq!(aggregate.reject_qpc_epoch_drift, 0);
            assert_eq!(aggregate.qpc_timing_pairs, 2999);
            assert!(aggregate.max_qpc_step_error_100ns <= 10_000);
            assert!(aggregate.max_qpc_epoch_error_100ns <= 10_000);
            assert_eq!(aggregate.max_source_age_100ns, 118_900);
            assert_eq!(
                timeline.process_position_mode(),
                Some(ProcessPositionMode::ZeroPosition)
            );
        }

        #[test]
        fn checked_process_zero_mode_switch_releases_packet_and_drops_batch_terminally() {
            let mut timeline = CaptureTimeline::for_process_loopback();
            let mut frames = Vec::new();
            for qpc in [1_000_000, 1_100_000, 1_200_000, 1_300_000] {
                process_batch(
                    spec(441, 0, qpc, 0),
                    qpc + 100_000,
                    &mut timeline,
                    &mut frames,
                )
                .unwrap();
            }
            // A valid zero-mode packet followed by changed nonzero cursor:
            // discard even the already staged valid packet and release both.
            let mut fake = FakeSource {
                pending: [
                    Packet::new(spec(441, 0, 1_400_000, 0)),
                    Packet::new(spec(441, 441, 1_500_000, 0)),
                ]
                .into(),
                ..Default::default()
            };
            let result = drain_packets(
                &mut fake,
                format(),
                false,
                &mut timeline,
                &mut frames,
                &mut || Ok(1_600_000),
            );
            let Err(e) = result else {
                panic!("mode change accepted");
            };
            assert_eq!(e.fault.op, "ProcessPositionModeChanged");
            assert_eq!(e.stats.reject_position_mode_changed, 1);
            assert_eq!(fake.releases, [441, 441]);
            assert!(frames.is_empty());
            assert_eq!(
                timeline.process_position_mode(),
                Some(ProcessPositionMode::Invalid)
            );
        }

        #[test]
        fn checked_process_drain_empty_boundary_defers_new_packet_not_false_backlog() {
            let mut source = FakeSource {
                // First published packet, observed empty, *new* packet
                // arriving before any second immediate peek; the old code
                // wrongly used that third result as a fatal backlog.
                scripted_next: [441, 0, 441, 0].into(),
                pending: [
                    Packet::new(spec(441, 0, 1_000_000, 0)),
                    Packet::new(spec(441, 441, 1_100_000, 0)),
                ]
                .into(),
                ..Default::default()
            };
            let mut timeline = CaptureTimeline::default();
            let mut frames = Vec::new();
            let first = drain_packets(
                &mut source,
                format(),
                false,
                &mut timeline,
                &mut frames,
                &mut || Ok(1_100_000),
            )
            .unwrap();
            assert_eq!(source.next_calls, 2);
            assert_eq!(source.pending.len(), 1);
            assert_eq!(source.releases, [441]);
            assert_eq!(first.oldest_packet_100ns, Some(1_000_000));
            assert_eq!(first.stats.accepted_frames, 441);
            assert_eq!(first.stats.packet_budget_exhausted, 0);
            assert_eq!(frames.len(), 441);
            let second = drain_packets(
                &mut source,
                format(),
                false,
                &mut timeline,
                &mut frames,
                &mut || Ok(1_200_000),
            )
            .unwrap();
            assert_eq!(source.next_calls, 4);
            assert_eq!(source.pending.len(), 0);
            assert_eq!(source.releases, [441, 441]);
            assert_eq!(second.oldest_packet_100ns, Some(1_100_000));
            assert_eq!(second.stats.accepted_frames, 441);
        }
        #[test]
        fn checked_process_drain_true_packet_budget_backlog_and_batch_limit_still_fail_closed() {
            let packets = |n| {
                (0..n)
                    .map(|i| Packet::new(spec(44, i * 44, 1_000_000 + i * 10_000, 0)))
                    .collect::<VecDeque<_>>()
            };
            let mut timeline = CaptureTimeline::default();
            let mut frames = Vec::new();
            let mut source = FakeSource {
                pending: packets(17),
                ..Default::default()
            };
            match drain_packets(
                &mut source,
                format(),
                false,
                &mut timeline,
                &mut frames,
                &mut || Ok(1_200_000),
            ) {
                Err(e) => {
                    assert_eq!(e.fault.op, "PacketBudgetBacklog");
                    assert_eq!(e.stats.packets, 16);
                    assert_eq!(e.stats.queued_after_budget_frames, 44);
                }
                Ok(_) => panic!("real queued backlog was accepted"),
            }
            assert!(frames.is_empty());
            assert_eq!(source.releases.len(), 16);
            // Exactly the budget, followed by genuine empty, is valid.
            let mut source = FakeSource {
                pending: packets(16),
                ..Default::default()
            };
            let block = drain_packets(
                &mut source,
                format(),
                false,
                &mut CaptureTimeline::default(),
                &mut frames,
                &mut || Ok(1_200_000),
            )
            .unwrap();
            assert_eq!(block.stats.packet_budget_exhausted, 1);
            assert_eq!(block.stats.accepted_frames, 16 * 44);
            let mut source = FakeSource {
                pending: [
                    Packet::new(spec(1_200, 0, 1_000_000, 0)),
                    Packet::new(spec(1_200, 1_200, 1_100_000, 0)),
                ]
                .into(),
                ..Default::default()
            };
            let block = drain_packets(
                &mut source,
                format(),
                false,
                &mut CaptureTimeline::default(),
                &mut frames,
                &mut || Ok(1_200_000),
            )
            .unwrap();
            assert!(block.reset);
            assert_eq!(block.stats.reject_batch_limit, 1);
            assert!(frames.is_empty());
        }
        #[test]
        fn checked_process_drain_flags_qpc_and_position_rejection_reasons_preserve_watermark() {
            let mut timeline = CaptureTimeline::default();
            timeline.barrier(1_000_000);
            let mut frames = Vec::new();
            let block = process_batch(
                spec(441, 0, 990_000, 0),
                1_100_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert_eq!(block.stats.reject_barrier, 1);
            let block = process_batch(
                spec(441, 0, 1_100_000, SILENT),
                1_200_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert_eq!(block.stats.silent_packets, 1);
            assert_eq!(block.stats.silent_frames, 441);
            assert!(frames.iter().all(|f| *f == [0., 0.]));
            let block = process_batch(
                spec(441, 0, 1_200_000, 0),
                1_300_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert_eq!(block.stats.reject_position_gap, 1); // repeated zero cursor is not trusted
            assert_eq!(block.stats.max_gap_frames, 441);
            assert!(block.reset);
            let block = process_batch(
                spec(441, 441, 1_300_000, DISCONTINUITY | TIMESTAMP_ERROR),
                1_400_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert_eq!(block.stats.discontinuity_flags, 1);
            assert_eq!(block.stats.timestamp_error_flags, 1);
            assert_eq!(block.stats.reject_discontinuity, 1);
            assert!(frames.is_empty());
            let block = process_batch(
                spec(441, 882, 1_400_000, TIMESTAMP_ERROR),
                1_500_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert_eq!(block.stats.reject_timestamp, 1);
            let block = process_batch(
                spec(441, 1323, 1_500_000, 0),
                2_000_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert_eq!(block.stats.reject_stale, 1); // exactly 50ms remains invalid
            assert!(frames.is_empty());
            let block = process_batch(
                spec(441, 1764, 1_600_000, 0),
                1_700_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert!(!block.reset);
            assert_eq!(block.stats.accepted_frames, 441);
            let block = process_batch(
                spec(441, 2205, 1_600_000, 0),
                1_700_000,
                &mut timeline,
                &mut frames,
            )
            .unwrap();
            assert_eq!(block.stats.reject_nonmonotonic, 1);
            assert!(frames.is_empty());
        }
        #[test]
        fn checked_process_drain_records_hresult_operation_and_releases_on_clock_error() {
            const HR: u32 = 0x8889_0004;
            for op in 0..4 {
                let mut source = FakeSource {
                    pending: [Packet::new(spec(441, 0, 1_000_000, 0))].into(),
                    ..Default::default()
                };
                match op {
                    0 => source.next_error = Some(HR),
                    1 => source.get_error = Some(HR),
                    2 => source.release_error = Some(HR),
                    _ => (),
                }
                let mut frames = Vec::new();
                let mut timeline = CaptureTimeline::default();
                let mut clock = || {
                    if op == 3 {
                        Err(Fault::operation("QueryPerformanceCounter"))
                    } else {
                        Ok(1_100_000)
                    }
                };
                let result = drain_packets(
                    &mut source,
                    format(),
                    false,
                    &mut timeline,
                    &mut frames,
                    &mut clock,
                );
                let Err(e) = result else {
                    panic!("fault {op} accepted");
                };
                assert_eq!(
                    e.fault.op,
                    [
                        "GetNextPacketSize",
                        "GetBuffer",
                        "ReleaseBuffer",
                        "QueryPerformanceCounter"
                    ][op]
                );
                assert_eq!(e.fault.hr, if op == 3 { None } else { Some(HR) });
                assert_eq!(source.releases.len(), usize::from(op >= 2));
                assert!(frames.is_empty());
            }
        }
    }
}
