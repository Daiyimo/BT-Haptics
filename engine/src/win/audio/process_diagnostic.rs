// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Explicit lab-only 30s process-loopback diagnostic, no hardware owner,
//! HID, system fallback, recording, PCM output or audio rendering.
//! Only aggregate packet metadata and simulated DSP change counts are printed.
use super::{
    Capture, CaptureDrainStats, Com, ProcessTarget, checked_capture_now, checked_source_fresh,
};
use crate::win::flydigi_front::FlydigiFront;
use crate::{
    dsp::{FlydigiLayers, GripStyle},
    protocol::Settings,
};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::WaitForSingleObject,
};

const LIMIT: Duration = Duration::from_secs(30);
const PERIOD: Duration = Duration::from_millis(50);
const CAP: u8 = 26;

#[derive(Default)]
struct Counts {
    packet: CaptureDrainStats,
    fresh_batches: u64,
    processed_frames: u64,
    requested_nonzero: u64,
    simulated_nonzero_changes: u64,
    simulated_zero_changes: u64,
    max_fresh_gap_us: u64,
    max_dynamic_gap_us: u64,
    post_drain_stale: u64,
    gap_resets: u64,
}
impl Counts {
    fn merge(&mut self, other: &Self) {
        self.packet.merge(other.packet);
        self.fresh_batches += other.fresh_batches;
        self.processed_frames += other.processed_frames;
        self.requested_nonzero += other.requested_nonzero;
        self.simulated_nonzero_changes += other.simulated_nonzero_changes;
        self.simulated_zero_changes += other.simulated_zero_changes;
        self.max_fresh_gap_us = self.max_fresh_gap_us.max(other.max_fresh_gap_us);
        self.max_dynamic_gap_us = self.max_dynamic_gap_us.max(other.max_dynamic_gap_us);
        self.post_drain_stale += other.post_drain_stale;
        self.gap_resets += other.gap_resets;
    }
    fn report(&self, label: &str, elapsed: Duration) {
        println!(
            "FLYDIGI_PROCESS_CAPTURE_{label} elapsed_ms={} hardware=false recording=false fresh_batches={} processed_frames={} requested_nonzero_batches={} simulated_nonzero_changes={} simulated_zero_changes={} max_fresh_gap_ms={:.2} max_dynamic_gap_ms={:.2} post_drain_stale={} gap_resets={} {}",
            elapsed.as_millis(),
            self.fresh_batches,
            self.processed_frames,
            self.requested_nonzero,
            self.simulated_nonzero_changes,
            self.simulated_zero_changes,
            self.max_fresh_gap_us as f64 / 1000.0,
            self.max_dynamic_gap_us as f64 / 1000.0,
            self.post_drain_stale,
            self.gap_resets,
            self.packet
        );
    }
}
/// Exact PID + creation FILETIME only; caller separately authorizes this
/// restricted process tree. No Session, lease, physical owner, USB, HID or
/// output transport is constructed. Windows COM calls themselves are not
/// hard realtime; the caller should also bound the child process wall time.
pub(in crate::win) fn run(identity: &str) -> super::super::Result<()> {
    let target = ProcessTarget::open(identity).map_err(|_| "FLYDIGI_PROCESS_CAPTURE_IDENTITY")?;
    let _com = Com::initialize()?;
    let capture = Capture::start_process(&target).map_err(|e| {
        if let Some(w) = e.downcast_ref::<windows::core::Error>() {
            format!(
                "FLYDIGI_PROCESS_CAPTURE_START hresult=0x{:08X}",
                w.code().0 as u32
            )
        } else {
            format!("FLYDIGI_PROCESS_CAPTURE_START {e}")
        }
    })?;
    let Some(ready) = capture.ready_event.as_ref() else {
        return Err("FLYDIGI_PROCESS_CAPTURE_EVENT_REQUIRED".into());
    };
    let rate = capture.rate();
    let settings = Settings {
        grip_enabled: true,
        playback_generation: 1,
        ..Default::default()
    };
    let mut timeline = capture.checked_timeline();
    timeline.barrier(checked_capture_now()?);
    let mut front = FlydigiFront::new(rate, &settings, true);
    let mut dsp = FlydigiLayers::new(rate);
    let mut frames = Vec::new();
    let start = Instant::now();
    let deadline = start + LIMIT;
    let mut next_report = start + Duration::from_secs(1);
    let mut total = Counts::default();
    let mut counts = Counts::default();
    let mut fresh_seconds = 0u32;
    let mut dynamic_seconds = 0u32;
    let mut last_capture = None::<Instant>;
    let mut first_fresh_seen = None::<Instant>;
    let mut last_fresh_seen = None::<Instant>;
    let mut last_source = None::<Instant>;
    let mut pending_source = None::<Instant>;
    let mut last_sim_at = None::<Instant>;
    let mut last_sim = [0u8; 2];
    let mut first_dynamic_seen = None::<Instant>;
    let mut last_dynamic_seen = None::<Instant>;
    println!(
        "FLYDIGI_PROCESS_CAPTURE_START mode=process duration_ms=30000 rate={rate} hardware=false recording=false"
    );
    let result = (|| -> super::super::Result<()> {
        while Instant::now() < deadline {
            if target.exited() {
                return Err("FLYDIGI_PROCESS_CAPTURE_TARGET_EXITED".into());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let wait = remaining.as_millis().min(10) as u32;
            match unsafe { WaitForSingleObject(ready.0, wait) } {
                WAIT_OBJECT_0 | WAIT_TIMEOUT => (),
                _ => return Err("FLYDIGI_PROCESS_CAPTURE_WAIT".into()),
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            if target.exited() {
                return Err("FLYDIGI_PROCESS_CAPTURE_TARGET_EXITED".into());
            }
            if last_capture.is_some_and(|at| now.saturating_duration_since(at) >= PERIOD) {
                dsp.reset();
                front.reset(&settings, true);
                last_capture = None;
                last_source = None;
                pending_source = None;
                counts.gap_resets += 1;
            }
            let block = capture
                .drain_checked(false, &mut timeline, &mut frames)
                .map_err(|e| format!("FLYDIGI_PROCESS_CAPTURE_DRAIN {e}"))?;
            counts.packet.merge(block.stats);
            if Instant::now() >= deadline {
                frames.clear();
                break;
            }
            if target.exited() {
                frames.clear();
                return Err("FLYDIGI_PROCESS_CAPTURE_TARGET_EXITED".into());
            }
            if block.reset {
                dsp.reset();
                front.reset(&settings, true);
                last_capture = None;
                last_source = None;
                pending_source = None;
            }
            let reference = Instant::now();
            let clock = checked_capture_now()?;
            let source_at = block
                .oldest_packet_100ns
                .filter(|&qpc| checked_source_fresh(qpc, clock))
                .and_then(|qpc| reference.checked_sub(Duration::from_nanos((clock - qpc) * 100)));
            if block.oldest_packet_100ns.is_some() && source_at.is_none() {
                counts.post_drain_stale += 1;
            }
            let mut processed = 0usize;
            if source_at.is_some() {
                for &frame in &frames {
                    processed += front.push(frame, &settings, |raw, processed, muted| {
                        dsp.push_protected(raw, processed, 1., settings.grip, muted)
                    })?;
                }
            }
            // Samples live only in transient process memory. No sample data
            // is printed, saved, encoded, rendered or passed to any device.
            frames.clear();
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            if processed > 0 {
                counts.fresh_batches += 1;
                counts.processed_frames += processed as u64;
                if let Some(at) = last_fresh_seen {
                    counts.max_fresh_gap_us = counts.max_fresh_gap_us.max(
                        now.saturating_duration_since(at)
                            .as_micros()
                            .min(u128::from(u64::MAX)) as u64,
                    );
                }
                first_fresh_seen.get_or_insert(now);
                last_fresh_seen = Some(now);
                last_capture = Some(now);
            }
            if let Some(at) = source_at {
                last_source = Some(at);
                pending_source = Some(pending_source.map_or(at, |old| old.min(at)));
            }
            let source_valid = pending_source.or(last_source).is_some_and(|at| {
                now.checked_duration_since(at)
                    .is_some_and(|age| age < Duration::from_millis(100))
            });
            let levels = dsp.output_with_age(
                settings.grip,
                CAP,
                GripStyle::Clear,
                if source_valid {
                    last_capture.map_or(PERIOD, |at| now.saturating_duration_since(at))
                } else {
                    PERIOD
                },
            );
            if processed > 0 && levels != [0, 0] {
                counts.requested_nonzero += 1;
            }
            // In-memory change count only. It is *not* physical transfer
            // rate; actual owner pace/lease/device checks remain separate.
            if last_sim_at.is_none_or(|at| now.saturating_duration_since(at) >= PERIOD) {
                if levels != last_sim {
                    if levels == [0, 0] {
                        counts.simulated_zero_changes += 1;
                    } else {
                        counts.simulated_nonzero_changes += 1;
                        first_dynamic_seen.get_or_insert(now);
                        if let Some(last) = last_dynamic_seen {
                            counts.max_dynamic_gap_us = counts.max_dynamic_gap_us.max(
                                now.saturating_duration_since(last)
                                    .as_micros()
                                    .min(u128::from(u64::MAX))
                                    as u64,
                            );
                        }
                        last_dynamic_seen = Some(now);
                    }
                    last_sim = levels;
                    last_sim_at = Some(now);
                }
                dsp.consume_peaks();
                pending_source = None;
            }
            if now >= next_report {
                if counts.fresh_batches > 0 {
                    fresh_seconds += 1;
                }
                if counts.simulated_nonzero_changes > 0 {
                    dynamic_seconds += 1;
                }
                counts.report("STATUS", now.saturating_duration_since(start));
                total.merge(&counts);
                counts = Counts::default();
                next_report = now + Duration::from_secs(1);
            }
        }
        Ok(())
    })();
    // Dropping the capture ends it before the final aggregate report. If a
    // COM method hung the caller's independent wall-time supervisor must
    // terminate this no-output child; no persisted audio exists.
    let ended = Instant::now().min(deadline);
    drop(capture);
    if counts.fresh_batches > 0 {
        fresh_seconds += 1;
    }
    if counts.simulated_nonzero_changes > 0 {
        dynamic_seconds += 1;
    }
    total.merge(&counts);
    total.report("SUMMARY", ended.saturating_duration_since(start));
    println!(
        "FLYDIGI_PROCESS_CAPTURE_RESULT complete={} fresh_windows={fresh_seconds} dynamic_windows={dynamic_seconds} first_fresh_delay_ms={:?} fresh_span_ms={} trailing_no_pcm_ms={} dynamic_span_ms={} trailing_no_dynamic_ms={} hardware=false recording=false",
        result.is_ok(),
        first_fresh_seen.map(|at| at.saturating_duration_since(start).as_millis()),
        last_fresh_seen
            .zip(first_fresh_seen)
            .map_or(0, |(last, first)| last
                .saturating_duration_since(first)
                .as_millis()),
        ended
            .saturating_duration_since(last_fresh_seen.unwrap_or(start))
            .as_millis(),
        last_dynamic_seen
            .zip(first_dynamic_seen)
            .map_or(0, |(last, first)| last
                .saturating_duration_since(first)
                .as_millis()),
        ended
            .saturating_duration_since(last_dynamic_seen.unwrap_or(start))
            .as_millis()
    );
    result
}
