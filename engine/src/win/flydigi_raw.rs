// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Bounded, explicitly confirmed raw-observation probe for wired APEX 5.
//!
//! Protocol facts are independently implemented from OpenFlydigi
//! `docs/research/steam.md` (CC0-1.0) at commit
//! `94cb58e984a0718632a04d5b818b7b251edb47ca`: command 0x10 transport query,
//! command 0x11 five-flag modification with 0xFF leave-alone bytes, raw flag
//! index, checksum ranges and the 20-byte holder tag. It reuses the already
//! verified `DirectHidOwner` lock/handle/metadata/INFO checks and the shared
//! pure `flydigi_ds` decoder. It never sends 0x12, 0x51, 0x1C, USB/driver or
//! NVM commands, and it never retries or rebinds another device.

use super::direct_vendor::{DeviceInfo, DirectHidOwner, ProbeError};
use crate::flydigi_ds::{Dpad, DsDecoded, decode_v2};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
#[cfg(feature = "lab-raw-probe")]
use windows::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
#[cfg(feature = "lab-raw-probe")]
use windows::core::BOOL;

const RAW_QUERY_DEADLINE: Duration = Duration::from_millis(500);
const RAW_OBSERVE_READ_SLICE: Duration = Duration::from_millis(100);
static RAW_CANCELLED: AtomicBool = AtomicBool::new(false);

pub(super) fn raw_cancel_requested() -> bool {
    RAW_CANCELLED.load(Ordering::Acquire)
}

#[cfg(feature = "lab-raw-probe")]
unsafe extern "system" fn cancel_raw(event: u32) -> BOOL {
    let recognized = matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT);
    if recognized {
        RAW_CANCELLED.store(true, Ordering::Release);
    }
    recognized.into()
}

#[cfg(feature = "lab-raw-probe")]
struct RawCancelGuard;
#[cfg(feature = "lab-raw-probe")]
impl RawCancelGuard {
    fn install() -> std::result::Result<Self, ProbeError> {
        RAW_CANCELLED.store(false, Ordering::Release);
        unsafe { SetConsoleCtrlHandler(Some(cancel_raw), true) }
            .map_err(|e| error("FLYDIGI_RAW_CANCEL_HANDLER", e.to_string()))?;
        Ok(Self)
    }
}
#[cfg(feature = "lab-raw-probe")]
impl Drop for RawCancelGuard {
    fn drop(&mut self) {
        let _ = unsafe { SetConsoleCtrlHandler(Some(cancel_raw), false) };
    }
}

fn error(code: &'static str, detail: impl Into<String>) -> ProbeError {
    super::direct_vendor::session_error(code, detail)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RawTransportState {
    pub controller_data: bool,
    pub raw_data: bool,
    pub keyboard: bool,
    pub mouse: bool,
    pub third_party: bool,
    pub holder: String,
}

// Command 0x10 has no transaction nonce. One original owner must never
// begin a new query or set after a submitted command with unresolved effect
// or reply. Confirmed is single-use and expiring, not a firmware CAS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RawQueryPhase {
    #[default]
    Idle,
    Prepared,
    Pending,
    Confirmed(Instant),
    Uncertain,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RawSetOutcome {
    #[default]
    NotSubmitted,
    SubmittedUnknown,
    FullWrite,
}
#[derive(Default)]
pub(super) struct RawCommandFence {
    query: RawQueryPhase,
    set: RawSetOutcome,
}
impl RawCommandFence {
    fn uncertain() -> ProbeError {
        error(
            "FLYDIGI_RAW_COMMAND_UNCERTAIN",
            "original owner has an unresolved raw query or set; no additional query or write",
        )
    }
    fn can_query(&self) -> std::result::Result<(), ProbeError> {
        match self.query {
            RawQueryPhase::Idle | RawQueryPhase::Confirmed(_) => Ok(()),
            _ => Err(Self::uncertain()),
        }
    }
    pub(super) fn prepare_query(&mut self) -> std::result::Result<(), ProbeError> {
        self.can_query()?;
        // Invalidate the old confirmation before any new preflight I/O.
        self.query = RawQueryPhase::Prepared;
        Ok(())
    }
    /// Immediately preceding an actual 0x10 WriteFile.
    pub(super) fn submit_query(&mut self) -> std::result::Result<(), ProbeError> {
        if self.query != RawQueryPhase::Prepared {
            return Err(Self::uncertain());
        }
        self.query = RawQueryPhase::Pending;
        Ok(())
    }
    fn confirm_query(&mut self, at: Instant) -> std::result::Result<(), ProbeError> {
        if self.query != RawQueryPhase::Pending {
            return Err(Self::uncertain());
        }
        self.query = RawQueryPhase::Confirmed(at);
        Ok(())
    }
    fn failed_query(&mut self) {
        self.query = match self.query {
            RawQueryPhase::Prepared => RawQueryPhase::Idle,
            RawQueryPhase::Pending => RawQueryPhase::Uncertain,
            other => other,
        };
    }
    fn lock_uncertain(&mut self) {
        self.query = RawQueryPhase::Uncertain;
    }
    pub(super) fn prepare_set(&mut self) -> std::result::Result<(), ProbeError> {
        self.set = RawSetOutcome::NotSubmitted;
        if !matches!(self.query, RawQueryPhase::Confirmed(_)) {
            return Err(Self::uncertain());
        }
        Ok(())
    }
    /// Immediately preceding an actual 0x11 WriteFile, after device checks.
    pub(super) fn submit_set(&mut self, now: Instant) -> std::result::Result<(), ProbeError> {
        if !matches!(self.query, RawQueryPhase::Confirmed(at)
            if now.checked_duration_since(at).is_some_and(|age| age < RAW_QUERY_DEADLINE))
        {
            if matches!(self.query, RawQueryPhase::Confirmed(_)) {
                self.query = RawQueryPhase::Idle;
            }
            return Err(error(
                "FLYDIGI_RAW_SET_AUTHORIZATION",
                "fresh, unused transport-state confirmation required before raw set",
            ));
        }
        self.query = RawQueryPhase::Idle;
        self.set = RawSetOutcome::SubmittedUnknown;
        Ok(())
    }
    pub(super) fn finish_set(&mut self, complete: bool) {
        if self.set == RawSetOutcome::SubmittedUnknown {
            if complete {
                self.set = RawSetOutcome::FullWrite;
            } else {
                // A failed/cancelled write may apply later. Immediate
                // original-state readback would not resolve that ambiguity.
                self.lock_uncertain();
            }
        } else if matches!(self.query, RawQueryPhase::Confirmed(_)) {
            self.query = RawQueryPhase::Idle;
        }
    }
    fn set_outcome(&self) -> RawSetOutcome {
        self.set
    }
}

pub(super) trait RawTransport {
    fn command_fence(&mut self) -> &mut RawCommandFence;
    fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError>;
    fn revalidate(&mut self) -> std::result::Result<(), ProbeError>;
    fn flush_queue(&mut self) -> std::result::Result<(), ProbeError> {
        Ok(())
    }
    fn write_query(&mut self, deadline: Instant) -> std::result::Result<(), ProbeError>;
    fn write_set_raw(&mut self, raw: bool) -> std::result::Result<(), ProbeError>;
    fn restore_query(&mut self, deadline: Instant) -> std::result::Result<(), ProbeError> {
        self.write_query(deadline)
    }
    fn restore_raw(&mut self) -> std::result::Result<(), ProbeError> {
        self.write_set_raw(false)
    }
    fn observation_ready(&mut self) {}
    fn read_report(&mut self, wait: Duration) -> std::result::Result<[u8; 32], ProbeError>;
    fn cancelled(&mut self) -> bool {
        false
    }
}

impl RawTransport for DirectHidOwner {
    fn command_fence(&mut self) -> &mut RawCommandFence {
        DirectHidOwner::raw_command_fence(self)
    }
    fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError> {
        DirectHidOwner::verify_info(self)
    }

    fn revalidate(&mut self) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::revalidate(self)
    }

    fn flush_queue(&mut self) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::flush_input_queue(self)
    }

    fn write_query(&mut self, deadline: Instant) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::write_raw_transport_query(self, false, deadline)
    }

    fn write_set_raw(&mut self, raw: bool) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::write_raw_transport_set(self, raw, false)
    }

    fn restore_query(&mut self, deadline: Instant) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::write_raw_transport_query(self, true, deadline)
    }
    fn restore_raw(&mut self) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::write_raw_transport_set(self, false, true)
    }
    fn observation_ready(&mut self) {
        use std::io::Write as _;
        println!("FLYDIGI_RAW_READY duration_ms=6000");
        let _ = std::io::stdout().flush();
    }
    fn read_report(&mut self, wait: Duration) -> std::result::Result<[u8; 32], ProbeError> {
        DirectHidOwner::read_raw_transport_report(self, wait)
    }

    fn cancelled(&mut self) -> bool {
        raw_cancel_requested()
    }
}

fn verify_before_enable<T: RawTransport>(
    transport: &mut T,
    initial: &RawTransportState,
) -> std::result::Result<(), ProbeError> {
    transport.revalidate()?;
    if transport.cancelled() {
        return Err(error("FLYDIGI_RAW_CANCELLED", "cancelled before enable"));
    }
    // Verify every flag and the holder *again* after explicit identity
    // validation. In particular, an independently enabled raw flag is not
    // ours to adopt or clear.
    let current = query_transport(transport, Instant::now() + RAW_QUERY_DEADLINE, false)?;
    if current != *initial || current.raw_data || current.third_party || !current.holder.is_empty()
    {
        transport.command_fence().lock_uncertain();
        return Err(error(
            "FLYDIGI_RAW_TRANSPORT_UNSAFE",
            "transport changed before enable; no raw set submitted",
        ));
    }
    if transport.cancelled() {
        return Err(error("FLYDIGI_RAW_CANCELLED", "cancelled before enable"));
    }
    Ok(())
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RawPoll {
    Frame {
        decoded: DsDecoded,
        wire: [u8; 32],
        seq: u64,
        arrived: Instant,
    },
    NoFrame,
    Stale,
}

/// Future continuous raw-input session. No real product/CLI entry: the
/// authorized bounded observation probe remains separately available. This
/// owner moves its original handle; no rebind or second restore attempt.
#[allow(dead_code)]
pub(super) struct RawSession<T: RawTransport> {
    transport: T,
    initial: RawTransportState,
    possibly_changed: bool,
    terminal: bool,
    restore_attempted: bool,
    restore_uncertain: bool,
    seq: u64,
    started: Instant,
    clock_floor: Instant,
    last_frame: Option<Instant>,
    next_identity_check: Instant,
}
#[allow(dead_code)]
impl<T: RawTransport> RawSession<T> {
    fn same_other_flags(a: &RawTransportState, b: &RawTransportState) -> bool {
        a.controller_data == b.controller_data
            && a.keyboard == b.keyboard
            && a.mouse == b.mouse
            && !a.third_party
            && a.holder.is_empty()
    }
    fn uncertainty() -> ProbeError {
        error(
            "FLYDIGI_RAW_RESTORE_UNCERTAIN",
            "original raw owner or restore could not be confirmed; never issue a second restore",
        )
    }
    pub(super) fn start(mut transport: T) -> std::result::Result<Self, ProbeError> {
        if transport.cancelled() {
            return Err(error("FLYDIGI_RAW_CANCELLED", "cancelled before INFO"));
        }
        let info = transport.verify_info()?;
        if info.device_type != 128 || info.firmware != [7, 0, 4, 5] {
            return Err(error(
                "FLYDIGI_RAW_INFO_MODEL",
                "raw session requires type 128 firmware 7.0.4.5",
            ));
        }
        let initial = query_transport(&mut transport, Instant::now() + RAW_QUERY_DEADLINE, false)?;
        if !initial.controller_data || initial.third_party || !initial.holder.is_empty() {
            return Err(error(
                "FLYDIGI_RAW_TRANSPORT_UNSAFE",
                "controller_data and no competing holder required",
            ));
        }
        let now = Instant::now();
        let mut s = Self {
            transport,
            initial: initial.clone(),
            possibly_changed: false,
            terminal: false,
            restore_attempted: false,
            restore_uncertain: false,
            seq: 0,
            started: now,
            clock_floor: now,
            last_frame: None,
            next_identity_check: now + Duration::from_millis(250),
        };
        if !initial.raw_data {
            verify_before_enable(&mut s.transport, &initial)?;
            let set = s.transport.write_set_raw(true);
            let outcome = s.transport.command_fence().set_outcome();
            s.possibly_changed = outcome != RawSetOutcome::NotSubmitted;
            if let Err(failure) = set {
                // Never query our way out of a possibly delayed set. A
                // failure proven to precede submission did not change raw.
                return Err(if s.possibly_changed {
                    s.unconfirmed_enable()
                } else {
                    s.terminal = true;
                    failure
                });
            }
            if outcome != RawSetOutcome::FullWrite {
                return Err(s.unconfirmed_enable());
            }
            match confirm_completed_enable(&mut s.transport) {
                Ok(state) if state.raw_data && Self::same_other_flags(&state, &initial) => {}
                // No verified enable means no verified ownership of the
                // changed flag, even if immediate readback looks original.
                _ => return Err(s.unconfirmed_enable()),
            }
        }
        // A cancellation after the full enable write must wait for its
        // necessary bounded confirmation and then restore, never READY.
        if s.transport.cancelled() {
            return Err(s.fail(error(
                "FLYDIGI_RAW_CANCELLED",
                "cancelled before observation",
            )));
        }
        s.transport.observation_ready();
        Ok(s)
    }
    fn unconfirmed_enable(&mut self) -> ProbeError {
        self.terminal = true;
        self.restore_attempted = true;
        self.restore_uncertain = true;
        self.transport.command_fence().lock_uncertain();
        Self::uncertainty()
    }
    fn fail(&mut self, e: ProbeError) -> ProbeError {
        self.terminal = true;
        if self.restore_once().is_err() {
            Self::uncertainty()
        } else {
            e
        }
    }
    pub(super) fn restore_uncertain(&self) -> bool {
        self.restore_uncertain
    }
    fn restore_once(&mut self) -> std::result::Result<(), ProbeError> {
        if self.restore_attempted || self.restore_uncertain {
            return if self.restore_uncertain {
                Err(Self::uncertainty())
            } else {
                Ok(())
            };
        }
        if !self.possibly_changed && !self.initial.raw_data {
            // A proven pre-submit failure never owned an enable.
            return Ok(());
        }
        self.restore_attempted = true;
        // Share the bounded CLI's guarded original-owner cleanup, including
        // pre-enabled raw: read-only final verification, never a clear.
        let mut report = RawProbeReport::default();
        if self.possibly_changed {
            restore_original(&mut self.transport, &self.initial, &mut report);
        } else {
            verify_unmodified_original(&mut self.transport, &self.initial, &mut report);
        }
        self.restore_uncertain = report.restore_uncertain || !report.final_state_verified;
        if self.restore_uncertain {
            Err(Self::uncertainty())
        } else {
            self.possibly_changed = false;
            Ok(())
        }
    }

    fn check_live_at(&mut self, now: Instant) -> std::result::Result<(), ProbeError> {
        if self.transport.cancelled() {
            return Err(self.fail(error("FLYDIGI_RAW_CANCELLED", "cancelled")));
        }
        if now < self.clock_floor {
            return Err(self.fail(error("FLYDIGI_RAW_CLOCK", "raw observation time regressed")));
        }
        if let Err(failure) = self.transport.command_fence().can_query() {
            return Err(self.fail(failure));
        }
        self.clock_floor = now;
        Ok(())
    }

    pub(super) fn poll(&mut self, wait: Duration) -> std::result::Result<RawPoll, ProbeError> {
        self.poll_with_clock(wait, Instant::now)
    }

    fn poll_with_clock(
        &mut self,
        wait: Duration,
        now: impl FnMut() -> Instant,
    ) -> std::result::Result<RawPoll, ProbeError> {
        self.poll_prepared(wait, now, None::<fn(&mut T)>)
    }

    // Only the synthetic fixture supplies a prepare hook. The ordinary
    // reusable owner reads exactly as before, without generating input.
    fn poll_prepared(
        &mut self,
        wait: Duration,
        mut now: impl FnMut() -> Instant,
        prepare: Option<impl FnOnce(&mut T)>,
    ) -> std::result::Result<RawPoll, ProbeError> {
        if self.terminal {
            return Err(error("FLYDIGI_RAW_TERMINAL", "raw session is terminal"));
        }
        let entered = now();
        self.check_live_at(entered)?;
        if entered >= self.next_identity_check {
            if let Err(failure) = self.transport.revalidate() {
                return Err(self.fail(failure));
            }
            self.check_live_at(now())?;
            let result = query_transport(
                &mut self.transport,
                Instant::now() + RAW_QUERY_DEADLINE,
                false,
            );
            match result {
                Ok(state) if state.raw_data && Self::same_other_flags(&state, &self.initial) => {}
                Ok(state) if !Self::same_other_flags(&state, &self.initial) => {
                    self.terminal = true;
                    self.restore_attempted = true;
                    self.restore_uncertain = true;
                    self.transport.command_fence().lock_uncertain();
                    return Err(error(
                        "FLYDIGI_RAW_TRANSPORT_UNSAFE",
                        "competing holder or non-raw transport change; no raw write",
                    ));
                }
                Ok(_) => {
                    return Err(
                        self.fail(error("FLYDIGI_RAW_READBACK_MISMATCH", "transport changed"))
                    );
                }
                Err(failure) => return Err(self.fail(failure)),
            }
            let confirmed = now();
            self.check_live_at(confirmed)?;
            // The query can span multiple input periods. Discard reports
            // queued during validation rather than restamping them as fresh.
            // This is only the future reusable owner, not the bounded
            // physical-observation probe.
            if let Err(failure) = self.transport.flush_queue() {
                return Err(self.fail(failure));
            }
            self.check_live_at(now())?;
            self.next_identity_check = confirmed + Duration::from_millis(250);
        }
        let before_read = now();
        self.check_live_at(before_read)?;
        if before_read >= self.next_identity_check {
            return Ok(RawPoll::Stale);
        }
        let owner_remaining = self.next_identity_check - before_read;
        let mut read_wait = wait.min(RAW_OBSERVE_READ_SLICE).min(owner_remaining);
        // Duration::ZERO denotes a nonblocking attempt, not a fictional
        // zero-length host clock interval. Never give it more than the
        // existing bounded read slice or the remaining identity interval.
        let read_limit = if read_wait.is_zero() {
            RAW_OBSERVE_READ_SLICE.min(owner_remaining)
        } else {
            read_wait
        };
        if let Some(prepare) = prepare {
            // Synthetic arrival is generated only after confirmed owner and
            // queue purge. Its generation time also consumes the read budget;
            // a scheduler stall after prepare cannot restamp an old fixture.
            prepare(&mut self.transport);
            let prepared_at = now();
            self.check_live_at(prepared_at)?;
            let spent = prepared_at.saturating_duration_since(before_read);
            if spent >= read_limit {
                return Ok(RawPoll::Stale);
            }
            read_wait = read_wait.min(read_limit - spent);
        }
        let result = self.transport.read_report(read_wait);
        let arrived = now();
        // Cancel may be raised inside identity validation or the read itself.
        // Never publish the returned packet after such revocation.
        self.check_live_at(arrived)?;
        match result {
            Err(failure) if failure.code() != "FLYDIGI_GRIP_IO_TIMEOUT" => Err(self.fail(failure)),
            _ if arrived >= self.next_identity_check => Ok(RawPoll::Stale),
            Ok(_) if arrived.saturating_duration_since(before_read) >= read_limit => {
                // Late success is not fresh input. Age/revocation is observed
                // by the consumer independently of this worker.
                Ok(RawPoll::Stale)
            }
            Ok(frame) if frame[..4] == [0x04, 0x5a, 0xa5, 0xef] => {
                let Some(decoded) = decode_v2(&frame) else {
                    return Err(self.fail(error("FLYDIGI_RAW_DECODE", "invalid EF frame")));
                };
                let Some(seq) = self.seq.checked_add(1) else {
                    return Err(self.fail(error("FLYDIGI_RAW_TERMINAL", "sequence exhaustion")));
                };
                self.seq = seq;
                self.last_frame = Some(arrived);
                Ok(RawPoll::Frame {
                    decoded,
                    wire: frame,
                    seq,
                    arrived,
                })
            }
            Ok(_) | Err(_) => Ok(self.age(arrived)),
        }
    }
    fn age(&self, now: Instant) -> RawPoll {
        if now.saturating_duration_since(self.last_frame.unwrap_or(self.started))
            >= Duration::from_millis(120)
        {
            RawPoll::Stale
        } else {
            RawPoll::NoFrame
        }
    }
    pub(super) fn stop(&mut self) -> std::result::Result<(), ProbeError> {
        self.terminal = true;
        self.restore_once()
    }
}
impl<T: RawTransport> Drop for RawSession<T> {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// A deliberately synthetic implementation used only by the existing
/// driverless software loopback. Cannot open real hardware; it exercises the
/// same reversible RawSession and exact state parsing as a future owner.
pub(super) struct SyntheticRawTransport {
    fence: RawCommandFence,
    raw: bool,
    response: Option<[u8; 32]>,
    pending: Option<[u8; 32]>,
    enable_count: u8,
    restore_count: u8,
}
impl SyntheticRawTransport {
    pub(super) fn new() -> Self {
        Self {
            fence: RawCommandFence::default(),
            raw: false,
            response: None,
            pending: None,
            enable_count: 0,
            restore_count: 0,
        }
    }
}
impl RawTransport for SyntheticRawTransport {
    fn command_fence(&mut self) -> &mut RawCommandFence {
        &mut self.fence
    }
    fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError> {
        Ok(DeviceInfo {
            device_type: 128,
            model: "Synthetic Apex 5",
            firmware: [7, 0, 4, 5],
        })
    }
    fn revalidate(&mut self) -> std::result::Result<(), ProbeError> {
        Ok(())
    }
    fn flush_queue(&mut self) -> std::result::Result<(), ProbeError> {
        self.response = None;
        self.pending = None;
        Ok(())
    }
    fn write_query(&mut self, _: Instant) -> std::result::Result<(), ProbeError> {
        self.fence.submit_query()?;
        let mut p = [0; 32];
        p[..4].copy_from_slice(&[4, 0x5a, 0xa5, 0x10]);
        p[6] = 1;
        p[7] = u8::from(self.raw);
        self.response = Some(p);
        Ok(())
    }
    fn write_set_raw(&mut self, raw: bool) -> std::result::Result<(), ProbeError> {
        self.fence.prepare_set()?;
        self.fence.submit_set(Instant::now())?;
        self.raw = raw;
        if raw {
            self.enable_count += 1
        } else {
            self.restore_count += 1
        }
        self.fence.finish_set(true);
        Ok(())
    }
    fn read_report(&mut self, _: Duration) -> std::result::Result<[u8; 32], ProbeError> {
        self.response
            .take()
            .or_else(|| self.pending.take())
            .ok_or_else(|| error("FLYDIGI_GRIP_IO_TIMEOUT", "synthetic no frame"))
    }
}
impl RawSession<SyntheticRawTransport> {
    pub(super) fn poll_synthetic(
        &mut self,
        fixture: impl FnOnce() -> Option<[u8; 32]>,
    ) -> std::result::Result<RawPoll, ProbeError> {
        self.poll_synthetic_with_clock(Instant::now, fixture)
    }

    fn poll_synthetic_with_clock(
        &mut self,
        now: impl FnMut() -> Instant,
        fixture: impl FnOnce() -> Option<[u8; 32]>,
    ) -> std::result::Result<RawPoll, ProbeError> {
        let result = self.poll_prepared(
            Duration::ZERO,
            now,
            Some(|transport: &mut SyntheticRawTransport| transport.pending = fixture()),
        );
        // A cancelled or over-budget prepare must not leave a sample queued
        // for the next owner observation.
        self.transport.pending = None;
        result
    }
    pub(super) fn synthetic_restored(&self) -> bool {
        !self.transport.raw
            && self.transport.enable_count == 1
            && self.transport.restore_count == 1
            && !self.restore_uncertain
    }
}
/// Strict 32-byte command-16 reply. ACK success bytes are intentionally not
/// inferred; only the report header, five 0/1 flags and bounded holder tag are
/// accepted. The holder is printable ASCII, NUL-padded with no hidden suffix.
pub(super) fn parse_transport_reply(
    frame: &[u8; 32],
) -> std::result::Result<RawTransportState, ProbeError> {
    if frame[..4] != [0x04, 0x5a, 0xa5, 0x10] {
        return Err(error(
            "FLYDIGI_RAW_TRANSPORT_INVALID",
            "not a 32-byte report 04/5A/A5 command-10 reply",
        ));
    }
    let mut flags = [false; 5];
    for (i, flag) in flags.iter_mut().enumerate() {
        *flag = match frame[6 + i] {
            0 => false,
            1 => true,
            _ => {
                return Err(error(
                    "FLYDIGI_RAW_TRANSPORT_INVALID",
                    "transport flag is not 0 or 1",
                ));
            }
        };
    }
    let holder_bytes = &frame[11..31];
    let end = holder_bytes
        .iter()
        .position(|b| *b == 0)
        .unwrap_or(holder_bytes.len());
    if holder_bytes[end..].iter().any(|b| *b != 0)
        || holder_bytes[..end]
            .iter()
            .any(|b| !(0x20..=0x7e).contains(b))
    {
        return Err(error(
            "FLYDIGI_RAW_TRANSPORT_INVALID",
            "holder tag is not bounded printable ASCII with NUL padding",
        ));
    }
    let holder = std::str::from_utf8(&holder_bytes[..end])
        .map_err(|_| error("FLYDIGI_RAW_TRANSPORT_INVALID", "holder is not ASCII"))?
        .to_owned();
    Ok(RawTransportState {
        controller_data: flags[0],
        raw_data: flags[1],
        keyboard: flags[2],
        mouse: flags[3],
        third_party: flags[4],
        holder,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RawObservationSummary {
    pub valid_frames: u64,
    pub elapsed_ms: u64,
    pub frames_per_second: f64,
    pub basic_buttons_seen: u16,
    /// Union of frames containing exactly one standard digital key (no
    /// timestamp or order; analog triggers are summarized separately).
    pub basic_buttons_single_seen: u16,
    pub left_trigger_changed: bool,
    pub right_trigger_changed: bool,
    pub left_trigger_min: Option<u8>,
    pub left_trigger_max: Option<u8>,
    pub right_trigger_min: Option<u8>,
    pub right_trigger_max: Option<u8>,
    pub distinct_state_samples: u64,
    pub left_only_frames: u64,
    pub right_only_frames: u64,
    pub both_trigger_frames: u64,
    pub neutral_samples: u64,
    pub axis_active_frames: [u64; 4],
    /// Each raw EF axis [LX, LY, RX, RY] has three aggregate bins:
    /// negative <= -8192, centered (-8192,8192), positive >= 8192.
    /// This excludes small drift without retaining extrema or samples.
    pub axis_direction_frames: [[u64; 3]; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RawProbeReport {
    pub ok: bool,
    pub raw_already_enabled: bool,
    /// A set was submitted, so the flag may have changed; not proof of application.
    pub raw_changed: bool,
    pub set_write_submitted: bool,
    pub set_write_uncertain: bool,
    pub set_write_ok: bool,
    pub readback_ok: bool,
    pub observation: RawObservationSummary,
    pub restore_attempted: bool,
    pub restore_write_attempted: bool,
    pub restore_write_submitted: bool,
    pub restore_write_uncertain: bool,
    pub restore_write_ok: bool,
    pub restore_readback_ok: bool,
    pub restore_uncertain: bool,
    pub final_state_verified: bool,
    pub failure: Option<ProbeError>,
}

fn query_timeout() -> ProbeError {
    error(
        "FLYDIGI_RAW_TRANSPORT_TIMEOUT",
        "no fresh matching command-10 reply within the bounded wait",
    )
}

fn query_transport<T: RawTransport>(
    transport: &mut T,
    deadline: Instant,
    restoring: bool,
) -> std::result::Result<RawTransportState, ProbeError> {
    query_transport_with_clock(transport, deadline, restoring, Instant::now)
}

fn query_transport_with_clock<T: RawTransport>(
    transport: &mut T,
    deadline: Instant,
    restoring: bool,
    mut now: impl FnMut() -> Instant,
) -> std::result::Result<RawTransportState, ProbeError> {
    transport.command_fence().prepare_query()?;
    let result = (|| {
        if !restoring && transport.cancelled() {
            return Err(error("FLYDIGI_RAW_CANCELLED", "raw probe was cancelled"));
        }
        if now() >= deadline {
            return Err(query_timeout());
        }
        transport.flush_queue()?;
        if !restoring && transport.cancelled() {
            return Err(error("FLYDIGI_RAW_CANCELLED", "raw probe was cancelled"));
        }
        if now() >= deadline {
            return Err(query_timeout());
        }
        if restoring {
            transport.restore_query(deadline)?;
        } else {
            transport.write_query(deadline)?;
        }
        loop {
            if !restoring && transport.cancelled() {
                return Err(error("FLYDIGI_RAW_CANCELLED", "raw probe was cancelled"));
            }
            let before_read = now();
            if before_read >= deadline {
                return Err(query_timeout());
            }
            let wait = deadline
                .saturating_duration_since(before_read)
                .min(RAW_OBSERVE_READ_SLICE);
            let result = transport.read_report(wait);
            let received = now();
            if !restoring && transport.cancelled() {
                return Err(error("FLYDIGI_RAW_CANCELLED", "raw probe was cancelled"));
            }
            match result {
                Err(failure) if failure.code() != "FLYDIGI_GRIP_IO_TIMEOUT" => return Err(failure),
                _ if received >= deadline => return Err(query_timeout()),
                Ok(frame) => {
                    if frame[..4] == [0x04, 0x5a, 0xa5, 0x10] {
                        let state = parse_transport_reply(&frame)?;
                        transport.command_fence().confirm_query(received)?;
                        return Ok(state);
                    }
                    // Ignore EF input, ACKs and unrelated reports; the absolute
                    // deadline prevents an old/unmatched stream from extending it.
                }
                Err(_) => {}
            }
        }
    })();
    if result.is_err() {
        transport.command_fence().failed_query();
    }
    result
}

#[allow(dead_code)]
fn basic_button_mask(decoded: &DsDecoded) -> u16 {
    let b = decoded.buttons;
    let mut mask = 0u16;
    for (bit, pressed) in [
        b.a,
        b.b,
        b.x,
        b.y,
        b.view,
        b.menu,
        b.left_shoulder,
        b.right_shoulder,
        b.left_stick,
        b.right_stick,
    ]
    .into_iter()
    .enumerate()
    {
        if pressed {
            mask |= 1 << bit;
        }
    }
    let dpad = match decoded.dpad {
        Dpad::Up => 1 << 10,
        Dpad::UpRight => (1 << 10) | (1 << 11),
        Dpad::Right => 1 << 11,
        Dpad::DownRight => (1 << 11) | (1 << 12),
        Dpad::Down => 1 << 12,
        Dpad::DownLeft => (1 << 12) | (1 << 13),
        Dpad::Left => 1 << 13,
        Dpad::UpLeft => (1 << 13) | (1 << 10),
        Dpad::Centered => 0,
    };
    mask | dpad
}

#[allow(dead_code)]
fn update_summary(
    summary: &mut RawObservationSummary,
    decoded: &DsDecoded,
    last: &mut Option<([i16; 4], u16, u8, u8, Dpad)>,
) {
    let mask = basic_button_mask(decoded);
    summary.valid_frames = summary.valid_frames.saturating_add(1);
    summary.basic_buttons_seen |= mask;
    if mask.count_ones() == 1 {
        summary.basic_buttons_single_seen |= mask;
    }
    summary.left_trigger_min = Some(
        summary
            .left_trigger_min
            .map_or(decoded.left_trigger, |v| v.min(decoded.left_trigger)),
    );
    summary.left_trigger_max = Some(
        summary
            .left_trigger_max
            .map_or(decoded.left_trigger, |v| v.max(decoded.left_trigger)),
    );
    summary.right_trigger_min = Some(
        summary
            .right_trigger_min
            .map_or(decoded.right_trigger, |v| v.min(decoded.right_trigger)),
    );
    summary.right_trigger_max = Some(
        summary
            .right_trigger_max
            .map_or(decoded.right_trigger, |v| v.max(decoded.right_trigger)),
    );
    summary.left_trigger_changed = summary.left_trigger_min != summary.left_trigger_max;
    summary.right_trigger_changed = summary.right_trigger_min != summary.right_trigger_max;
    // Small raw deadband avoids counting idle sensor jitter as an independent
    // physical press. These counts still require the player's confirmation.
    match (decoded.left_trigger > 8, decoded.right_trigger > 8) {
        (true, false) => summary.left_only_frames = summary.left_only_frames.saturating_add(1),
        (false, true) => summary.right_only_frames = summary.right_only_frames.saturating_add(1),
        (true, true) => summary.both_trigger_frames = summary.both_trigger_frames.saturating_add(1),
        _ => {}
    }
    for (i, axis) in decoded.axes_raw.into_iter().enumerate() {
        if axis != 0 {
            summary.axis_active_frames[i] = summary.axis_active_frames[i].saturating_add(1);
        }
        let direction = if axis <= -8192 {
            0
        } else if axis >= 8192 {
            2
        } else {
            1
        };
        let count = &mut summary.axis_direction_frames[i][direction];
        *count = count.saturating_add(1);
    }
    if decoded.axes_raw == [0; 4]
        && mask == 0
        && decoded.left_trigger == 0
        && decoded.right_trigger == 0
    {
        summary.neutral_samples = summary.neutral_samples.saturating_add(1);
    }
    let state = (
        decoded.axes_raw,
        mask,
        decoded.left_trigger,
        decoded.right_trigger,
        decoded.dpad,
    );
    if last.as_ref() != Some(&state) {
        summary.distinct_state_samples = summary.distinct_state_samples.saturating_add(1);
        *last = Some(state);
    }
}

fn read_original_owner<T: RawTransport>(
    transport: &mut T,
) -> std::result::Result<RawTransportState, ProbeError> {
    // Even cancellation may not suppress a bounded final-state query on the
    // original handle. Never reopen, rebind or use metadata alone to infer a
    // live transport holder.
    transport.command_fence().can_query()?;
    transport.revalidate()?;
    query_transport(transport, Instant::now() + RAW_QUERY_DEADLINE, true)
}

fn confirm_completed_enable<T: RawTransport>(
    transport: &mut T,
) -> std::result::Result<RawTransportState, ProbeError> {
    if transport.command_fence().set_outcome() != RawSetOutcome::FullWrite {
        return Err(error(
            "FLYDIGI_RAW_COMMAND_UNCERTAIN",
            "enable write was not fully confirmed",
        ));
    }
    // A complete 0x11 is already submitted. Its first status confirmation
    // is necessary cleanup even when Ctrl+C arrives before or during it.
    // read_original_owner revalidates identity, rejects an unresolved query
    // before any I/O, and uses the same absolute 500ms query fence.
    read_original_owner(transport)
}

fn mark_restore_uncertain(report: &mut RawProbeReport) {
    report.ok = false;
    report.restore_uncertain = true;
    if report.failure.is_none() {
        report.failure = Some(error(
            "FLYDIGI_RAW_RESTORE_UNCERTAIN",
            "original raw owner or flags could not be verified; do not retry or rebind automatically",
        ));
    }
}

fn restore_original<T: RawTransport>(
    transport: &mut T,
    initial: &RawTransportState,
    report: &mut RawProbeReport,
) {
    // Be idempotent even for a future caller using the same report.
    if report.restore_attempted {
        return;
    }
    report.restore_attempted = true;

    // First read the current five flags and holder on the *same* validated
    // original owner; an exclusive Windows HID handle alone cannot prove
    // that a firmware transport holder has not changed.
    match read_original_owner(transport) {
        Ok(ref state) if state == initial => {
            // A previously verified enable has returned to its original
            // state; no unresolved set may enter here.
            report.restore_readback_ok = true;
            report.final_state_verified = true;
            return;
        }
        Ok(ref state)
            if !initial.raw_data
                && state.raw_data
                && RawSession::<T>::same_other_flags(state, initial) => {}
        _ => {
            mark_restore_uncertain(report);
            return;
        }
    }

    // Only our previously verified raw-off -> raw-on change, with every
    // other flag and the empty holder freshly verified. At most one clear;
    // readback is allowed only after a confirmed complete write.
    report.restore_write_attempted = true;
    let restore = transport.restore_raw();
    let outcome = transport.command_fence().set_outcome();
    report.restore_write_submitted = outcome != RawSetOutcome::NotSubmitted;
    report.restore_write_uncertain = outcome == RawSetOutcome::SubmittedUnknown;
    report.restore_write_ok = restore.is_ok() && outcome == RawSetOutcome::FullWrite;
    if !report.restore_write_ok {
        if let Err(failure) = restore
            && report.failure.is_none()
        {
            report.failure = Some(failure);
        }
        // A failed clear may land after a status query. Neither a new query
        // nor another set can certify its future effect.
        transport.command_fence().lock_uncertain();
        mark_restore_uncertain(report);
        return;
    }
    if read_original_owner(transport).is_ok_and(|state| state == *initial) {
        report.restore_readback_ok = true;
        report.final_state_verified = true;
    } else {
        mark_restore_uncertain(report);
    }
}

fn verify_unmodified_original<T: RawTransport>(
    transport: &mut T,
    initial: &RawTransportState,
    report: &mut RawProbeReport,
) {
    // If raw was already on, this probe never owned an enable and therefore
    // must never write a restore. Verify the actual end state read-only.
    report.final_state_verified =
        read_original_owner(transport).is_ok_and(|state| state == *initial);
    if !report.final_state_verified && report.failure.is_none() {
        report.failure = Some(error(
            "FLYDIGI_RAW_FINAL_STATE_UNVERIFIED",
            "preexisting raw flags no longer match or cannot be read; no raw restore was attempted",
        ));
    }
}

#[allow(dead_code)]
pub(super) fn run_raw_observation<T: RawTransport>(
    transport: &mut T,
    observation: Duration,
) -> RawProbeReport {
    run_raw_observation_with_clock(transport, observation, Instant::now)
}

fn run_raw_observation_with_clock<T: RawTransport>(
    transport: &mut T,
    observation: Duration,
    mut now: impl FnMut() -> Instant,
) -> RawProbeReport {
    let mut report = RawProbeReport::default();
    if transport.cancelled() {
        report.failure = Some(error(
            "FLYDIGI_RAW_CANCELLED",
            "raw probe was cancelled before INFO",
        ));
        return report;
    }
    let observation = observation.min(Duration::from_secs(6));
    let info = match transport.verify_info() {
        Ok(info) => info,
        Err(failure) => {
            report.failure = Some(failure);
            return report;
        }
    };
    if info.device_type != 128 || info.firmware != [7, 0, 4, 5] {
        report.failure = Some(error(
            "FLYDIGI_RAW_INFO_MODEL",
            "raw observation requires wired type 128 firmware 7.0.4.5",
        ));
        return report;
    }
    let initial = match query_transport(transport, Instant::now() + RAW_QUERY_DEADLINE, false) {
        Ok(state) => state,
        Err(failure) => {
            report.failure = Some(failure);
            return report;
        }
    };
    if !initial.controller_data || initial.third_party || !initial.holder.is_empty() {
        report.failure = Some(error(
            "FLYDIGI_RAW_TRANSPORT_UNSAFE",
            "controller_data must be enabled and third-party/holder must be clear",
        ));
        return report;
    }
    report.raw_already_enabled = initial.raw_data;
    if initial.raw_data {
        report.readback_ok = true;
    } else {
        if let Err(failure) = verify_before_enable(transport, &initial) {
            report.failure = Some(failure);
            return report;
        }
        let set = transport.write_set_raw(true);
        let outcome = transport.command_fence().set_outcome();
        report.set_write_submitted = outcome != RawSetOutcome::NotSubmitted;
        report.set_write_uncertain = outcome == RawSetOutcome::SubmittedUnknown;
        report.raw_changed = report.set_write_submitted;
        report.set_write_ok = set.is_ok() && outcome == RawSetOutcome::FullWrite;
        if !report.set_write_ok {
            report.failure = Some(set.err().unwrap_or_else(|| {
                error(
                    "FLYDIGI_RAW_SET_AUTHORIZATION",
                    "complete raw set was not confirmed",
                )
            }));
            if report.raw_changed {
                transport.command_fence().lock_uncertain();
                mark_restore_uncertain(&mut report);
            }
            return report;
        }

        match confirm_completed_enable(transport) {
            Ok(state) if state.raw_data && RawSession::<T>::same_other_flags(&state, &initial) => {
                report.readback_ok = true;
            }
            Ok(_) => {
                report.failure = Some(error(
                    "FLYDIGI_RAW_READBACK_MISMATCH",
                    "raw enable was not confirmed with original non-raw flags and empty holder",
                ));
            }
            Err(failure) => report.failure = Some(failure),
        }
        if !report.readback_ok {
            // We have no confirmed ownership of an enable, and cannot infer
            // absence of later device application from a single original-
            // state readback. Do not re-query, clear, or certify restoration.
            transport.command_fence().lock_uncertain();
            mark_restore_uncertain(&mut report);
            return report;
        }
    }

    // The required confirmation proved our completed enable. If cancelled,
    // restore that state via the same owner, never emit READY or observe.
    // A route that was enabled already remains read-only.
    if transport.cancelled() {
        report.failure = Some(error(
            "FLYDIGI_RAW_CANCELLED",
            "raw probe cancelled before observation",
        ));
        if report.raw_changed {
            restore_original(transport, &initial, &mut report);
        } else {
            verify_unmodified_original(transport, &initial, &mut report);
        }
        return report;
    }

    transport.observation_ready();
    let started = now();
    let deadline = started + observation;
    let mut recheck = started + Duration::from_millis(250);
    let mut last = None;
    loop {
        if transport.cancelled() {
            report.failure = Some(error("FLYDIGI_RAW_CANCELLED", "raw probe was cancelled"));
            break;
        }
        let current = now();
        if current >= deadline {
            break;
        }
        if current >= recheck {
            if let Err(failure) = transport.revalidate() {
                report.failure = Some(failure);
                break;
            }
            // Configuration Manager/descriptor verification itself can
            // consume the remaining observation interval.
            let checked = now();
            if checked >= deadline {
                break;
            }
            recheck = checked + Duration::from_millis(250);
        }
        if transport.cancelled() {
            report.failure = Some(error("FLYDIGI_RAW_CANCELLED", "raw probe was cancelled"));
            break;
        }
        let before_read = now();
        if before_read >= deadline {
            break;
        }
        let wait = deadline
            .saturating_duration_since(before_read)
            .min(RAW_OBSERVE_READ_SLICE);
        let result = transport.read_report(wait);
        let received = now();
        if transport.cancelled() {
            report.failure = Some(error("FLYDIGI_RAW_CANCELLED", "raw probe was cancelled"));
            break;
        }
        match result {
            // A hard I/O error is still a failure if Windows returns it
            // after the deadline; never turn a disconnect into success.
            Err(failure) if failure.code() != "FLYDIGI_GRIP_IO_TIMEOUT" => {
                report.failure = Some(failure);
                break;
            }
            // A read may return after its requested wait/cancel boundary.
            // Do not count that packet or schedule another observation read.
            _ if received >= deadline => break,
            Ok(frame) => {
                if frame[..4] == [0x04, 0x5a, 0xa5, 0xef]
                    && let Some(decoded) = decode_v2(&frame)
                {
                    update_summary(&mut report.observation, &decoded, &mut last);
                }
            }
            Err(_) => {}
        }
    }
    // Report actual elapsed I/O drainage time honestly; the acceptance
    // window above is fixed, even when Windows cleanup lasts longer.
    let elapsed = now().saturating_duration_since(started);
    report.observation.elapsed_ms = elapsed.as_millis().min(u128::from(u64::MAX)) as u64;
    report.observation.frames_per_second = if elapsed.is_zero() {
        0.0
    } else {
        report.observation.valid_frames as f64 / elapsed.as_secs_f64()
    };
    if report.raw_changed {
        restore_original(transport, &initial, &mut report);
    } else {
        verify_unmodified_original(transport, &initial, &mut report);
    }
    if report.observation.valid_frames == 0 && report.failure.is_none() {
        report.failure = Some(error(
            "FLYDIGI_RAW_NO_INPUT",
            "transport was checked but no valid raw input report arrived",
        ));
    }
    report.ok =
        report.failure.is_none() && !report.restore_uncertain && report.final_state_verified;
    report
}

#[cfg(feature = "lab-raw-probe")]
fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

#[cfg(feature = "lab-raw-probe")]
fn print_report(report: &RawProbeReport) {
    println!("FLYDIGI_RAW_OBSERVATION_PROBE_V1");
    println!("result={}", if report.ok { "OK" } else { "FAILED" });
    println!("raw_already_enabled={}", yes_no(report.raw_already_enabled));
    println!("raw_changed={}", yes_no(report.raw_changed));
    println!("set_write_submitted={}", yes_no(report.set_write_submitted));
    println!("set_write_uncertain={}", yes_no(report.set_write_uncertain));
    println!("set_write_ok={}", yes_no(report.set_write_ok));
    println!("readback_ok={}", yes_no(report.readback_ok));
    println!("valid_frames={}", report.observation.valid_frames);
    println!("elapsed_ms={}", report.observation.elapsed_ms);
    println!("fresh_hz={:.1}", report.observation.frames_per_second);
    println!(
        "basic_buttons_seen={}",
        report.observation.basic_buttons_seen
    );
    println!(
        "basic_buttons_single_seen={}",
        report.observation.basic_buttons_single_seen
    );
    println!(
        "left_trigger_changed={}",
        yes_no(report.observation.left_trigger_changed)
    );
    println!(
        "right_trigger_changed={}",
        yes_no(report.observation.right_trigger_changed)
    );
    println!(
        "distinct_state_samples={}",
        report.observation.distinct_state_samples
    );
    println!("left_only_frames={}", report.observation.left_only_frames);
    println!("right_only_frames={}", report.observation.right_only_frames);
    println!(
        "both_trigger_frames={}",
        report.observation.both_trigger_frames
    );
    println!(
        "left_trigger_min={:?} max={:?}",
        report.observation.left_trigger_min, report.observation.left_trigger_max
    );
    println!(
        "right_trigger_min={:?} max={:?}",
        report.observation.right_trigger_min, report.observation.right_trigger_max
    );
    println!("neutral_samples={}", report.observation.neutral_samples);
    println!(
        "axis_active_frames={:?}",
        report.observation.axis_active_frames
    );
    println!(
        "axis_direction_frames_neg_center_pos={:?}",
        report.observation.axis_direction_frames
    );
    println!("restore_attempted={}", yes_no(report.restore_attempted));
    println!(
        "restore_write_attempted={}",
        yes_no(report.restore_write_attempted)
    );
    println!(
        "restore_write_submitted={}",
        yes_no(report.restore_write_submitted)
    );
    println!(
        "restore_write_uncertain={}",
        yes_no(report.restore_write_uncertain)
    );
    println!("restore_write_ok={}", yes_no(report.restore_write_ok));
    println!("restore_readback_ok={}", yes_no(report.restore_readback_ok));
    println!("restore_uncertain={}", yes_no(report.restore_uncertain));
    println!(
        "final_state_verified={}",
        yes_no(report.final_state_verified)
    );
    if let Some(failure) = &report.failure {
        println!("failure={failure}");
    }
}

/// Explicit-confirmation CLI entry. The caller must have matched
/// `--confirm-raw-observation`; this function never rebinds or retries.
#[cfg(feature = "lab-raw-probe")]
pub(super) fn run_cli(path: &str, container: &str) -> super::Result<()> {
    let _cancel = RawCancelGuard::install()?;
    let mut owner = DirectHidOwner::acquire(path, container)?;
    let report = run_raw_observation(&mut owner, Duration::from_secs(6));
    print_report(&report);
    if report.ok {
        Ok(())
    } else {
        Err(report
            .failure
            .unwrap_or_else(|| error("FLYDIGI_RAW_FAILED", "raw observation failed"))
            .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::direct_vendor::{build_raw_transport_query, build_raw_transport_set};
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    fn info() -> DeviceInfo {
        DeviceInfo {
            device_type: 128,
            model: "Apex 5",
            firmware: [7, 0, 4, 5],
        }
    }

    fn transport_frame(
        controller: bool,
        raw: bool,
        keyboard: bool,
        mouse: bool,
        third: bool,
        holder: &str,
    ) -> [u8; 32] {
        let mut frame = [0u8; 32];
        frame[..4].copy_from_slice(&[0x04, 0x5a, 0xa5, 0x10]);
        frame[6] = u8::from(controller);
        frame[7] = u8::from(raw);
        frame[8] = u8::from(keyboard);
        frame[9] = u8::from(mouse);
        frame[10] = u8::from(third);
        frame[11..11 + holder.len()].copy_from_slice(holder.as_bytes());
        frame
    }

    fn ds_frame(raw12: u8, raw13: u8, lt: u8, rt: u8, axis: i16) -> [u8; 32] {
        let mut frame = [0u8; 32];
        frame[..4].copy_from_slice(&[0x04, 0x5a, 0xa5, 0xef]);
        frame[4..6].copy_from_slice(&axis.to_le_bytes());
        frame[6..8].copy_from_slice(&axis.to_le_bytes());
        frame[8..10].copy_from_slice(&axis.to_le_bytes());
        frame[10..12].copy_from_slice(&axis.to_le_bytes());
        frame[12] = raw12;
        frame[13] = raw13;
        frame[16] = lt;
        frame[17] = rt;
        frame
    }

    struct FakeTransport {
        fence: RawCommandFence,
        info: DeviceInfo,
        state: RawTransportState,
        queue: VecDeque<[u8; 32]>,
        observation: VecDeque<[u8; 32]>,
        writes: Vec<[u8; 32]>,
        flush_clears: bool,
        fail_set: bool,
        fail_restore: bool,
        fail_read: bool,
        fail_read_after: Option<usize>,
        mismatch_after_set: bool,
        cancel_after_reads: Option<usize>,
        cancel_on_revalidate: bool,
        reads: usize,
        cancelled: bool,
        next_query_override: Option<[u8; 32]>,
        change_on_observation: Option<RawTransportState>,
        override_on_observation: Option<[u8; 32]>,
        disappear_on_observation: bool,
        disappeared: bool,
        enable_not_applied: bool,
        delay_enable_effect: bool,
        full_write_without_apply: bool,
        delayed_enable: bool,
        change_on_query: Option<(usize, RawTransportState)>,
        reject_query_before_submit: bool,
        fail_query_after_submit: Option<&'static str>,
        write_trace: Option<Rc<RefCell<Vec<[u8; 32]>>>>,
        cancel_on_completed_enable: bool,
        override_after_enable: Option<[u8; 32]>,
        delay_at_read: Option<(usize, Duration)>,
        observing: bool,
        observation_waits: Vec<Duration>,
    }

    impl FakeTransport {
        fn new(state: RawTransportState) -> Self {
            Self {
                fence: RawCommandFence::default(),
                info: info(),
                state,
                queue: VecDeque::new(),
                observation: VecDeque::new(),
                writes: Vec::new(),
                flush_clears: true,
                fail_set: false,
                fail_restore: false,
                fail_read: false,
                fail_read_after: None,
                mismatch_after_set: false,
                cancel_after_reads: None,
                cancel_on_revalidate: false,
                reads: 0,
                cancelled: false,
                next_query_override: None,
                change_on_observation: None,
                override_on_observation: None,
                disappear_on_observation: false,
                disappeared: false,
                enable_not_applied: false,
                delay_enable_effect: false,
                full_write_without_apply: false,
                delayed_enable: false,
                change_on_query: None,
                reject_query_before_submit: false,
                fail_query_after_submit: None,
                write_trace: None,
                cancel_on_completed_enable: false,
                override_after_enable: None,
                delay_at_read: None,
                observing: false,
                observation_waits: Vec::new(),
            }
        }
        fn record(&mut self, frame: [u8; 32]) {
            self.writes.push(frame);
            if let Some(trace) = &self.write_trace {
                trace.borrow_mut().push(frame);
            }
        }
    }

    impl RawTransport for FakeTransport {
        fn command_fence(&mut self) -> &mut RawCommandFence {
            &mut self.fence
        }
        fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError> {
            Ok(self.info)
        }
        fn revalidate(&mut self) -> std::result::Result<(), ProbeError> {
            if std::mem::take(&mut self.cancel_on_revalidate) {
                self.cancelled = true;
            }
            if self.disappeared {
                return Err(error("MOCK_DISCONNECT", "original owner disappeared"));
            }
            Ok(())
        }
        fn observation_ready(&mut self) {
            self.observing = true;
            if let Some(state) = self.change_on_observation.take() {
                self.state = state;
            }
            if let Some(frame) = self.override_on_observation.take() {
                self.next_query_override = Some(frame);
            }
            if self.disappear_on_observation {
                self.disappeared = true;
            }
        }
        fn flush_queue(&mut self) -> std::result::Result<(), ProbeError> {
            if self.flush_clears {
                self.queue.clear();
            }
            Ok(())
        }
        fn write_query(&mut self, _: Instant) -> std::result::Result<(), ProbeError> {
            if self.reject_query_before_submit {
                return Err(error(
                    "MOCK_QUERY_EXPIRED_PREWRITE",
                    "deadline before submission",
                ));
            }
            self.fence.submit_query()?;
            self.record(build_raw_transport_query());
            if let Some(code) = self.fail_query_after_submit {
                return Err(error(code, "query submitted but completion uncertain"));
            }
            let count = self.writes.iter().filter(|f| f[3] == 0x10).count();
            if self
                .change_on_query
                .as_ref()
                .is_some_and(|(at, _)| *at == count)
            {
                self.state = self.change_on_query.take().unwrap().1;
            }
            let frame = self.next_query_override.take().unwrap_or_else(|| {
                transport_frame(
                    self.state.controller_data,
                    self.state.raw_data,
                    self.state.keyboard,
                    self.state.mouse,
                    self.state.third_party,
                    &self.state.holder,
                )
            });
            self.queue.push_back(frame);
            Ok(())
        }
        fn write_set_raw(&mut self, raw: bool) -> std::result::Result<(), ProbeError> {
            self.fence.prepare_set()?;
            if raw && self.enable_not_applied {
                self.fence.finish_set(false);
                return Err(error(
                    "MOCK_ENABLE_NOT_SUBMITTED",
                    "enable rejected before submission",
                ));
            }
            let result = (|| {
                self.fence.submit_set(Instant::now())?;
                self.record(build_raw_transport_set(raw));
                if raw {
                    if self.fail_set {
                        // A timed-out write might already have applied or
                        // might apply after an immediate original-state query.
                        if self.delay_enable_effect {
                            self.delayed_enable = true;
                        } else {
                            self.state.raw_data = true;
                        }
                        return Err(error("MOCK_SET_WRITE", "set write timed out"));
                    }
                    if self.full_write_without_apply {
                        self.delayed_enable = true;
                        return Ok(());
                    }
                    self.state.raw_data = true;
                    if self.mismatch_after_set {
                        self.state.keyboard = !self.state.keyboard;
                    }
                } else if self.fail_restore {
                    return Err(error("MOCK_RESTORE", "restore write failed"));
                } else {
                    self.state.raw_data = false;
                }
                Ok(())
            })();
            self.fence.finish_set(result.is_ok());
            if raw && result.is_ok() {
                if self.cancel_on_completed_enable {
                    self.cancelled = true;
                }
                if let Some(frame) = self.override_after_enable.take() {
                    self.next_query_override = Some(frame);
                }
            }
            result
        }

        fn read_report(&mut self, wait: Duration) -> std::result::Result<[u8; 32], ProbeError> {
            self.reads += 1;
            if self.disappeared
                || self.fail_read
                || self
                    .fail_read_after
                    .is_some_and(|limit| self.reads >= limit)
            {
                return Err(error("MOCK_READ", "disconnected during read"));
            }
            if self
                .cancel_after_reads
                .is_some_and(|limit| self.reads >= limit)
            {
                self.cancelled = true;
            }
            if self
                .delay_at_read
                .as_ref()
                .is_some_and(|(at, _)| *at == self.reads)
            {
                let (_, delay) = self.delay_at_read.take().unwrap();
                std::thread::sleep(delay);
            }
            if let Some(frame) = self.queue.pop_front() {
                return Ok(frame);
            }
            if self.observing {
                self.observation_waits.push(wait);
            }
            if let Some(frame) = self.observation.pop_front() {
                return Ok(frame);
            }
            Err(error("FLYDIGI_GRIP_IO_TIMEOUT", "no queued report"))
        }
        fn cancelled(&mut self) -> bool {
            self.cancelled
        }
    }

    fn safe_state() -> RawTransportState {
        RawTransportState {
            controller_data: true,
            raw_data: false,
            keyboard: true,
            mouse: false,
            third_party: false,
            holder: String::new(),
        }
    }

    #[test]
    fn reusable_raw_session_stales_on_non_state_and_restores_only_once() {
        let fake = FakeTransport::new(RawTransportState {
            controller_data: true,
            raw_data: false,
            keyboard: false,
            mouse: false,
            third_party: false,
            holder: String::new(),
        });
        let mut session = RawSession::start(fake).unwrap();
        let t = Instant::now();
        let mut frame = [0u8; 32];
        frame[..4].copy_from_slice(&[4, 0x5a, 0xa5, 0xef]);
        frame[16] = 110;
        session.transport.observation.push_back(frame);
        assert!(
            matches!(session.poll_with_clock(Duration::ZERO, || t).unwrap(),RawPoll::Frame{seq:1,decoded,..} if decoded.left_trigger==110)
        );
        session.transport.observation.push_back([0; 32]);
        assert_eq!(
            session
                .poll_with_clock(Duration::ZERO, || t + Duration::from_millis(130))
                .unwrap(),
            RawPoll::Stale
        );
        session.stop().unwrap();
        let count = session
            .transport
            .writes
            .iter()
            .filter(|f| f[3] == 0x11 && f[6] == 0)
            .count();
        assert_eq!(count, 1);
        session.stop().unwrap();
        assert_eq!(
            session
                .transport
                .writes
                .iter()
                .filter(|f| f[3] == 0x11 && f[6] == 0)
                .count(),
            1
        );
        assert!(session.poll(Duration::ZERO).is_err());
    }

    #[test]
    fn reusable_raw_session_competing_owner_and_uncertain_restore_never_retry() {
        let fake = || {
            FakeTransport::new(RawTransportState {
                controller_data: true,
                raw_data: false,
                keyboard: false,
                mouse: false,
                third_party: false,
                holder: String::new(),
            })
        };
        let mut changed = RawSession::start(fake()).unwrap();
        changed.transport.state.third_party = true;
        changed.transport.state.holder = "other".into();
        assert!(changed.stop().is_err() && changed.restore_uncertain());
        assert!(changed.stop().is_err());
        assert_eq!(
            changed
                .transport
                .writes
                .iter()
                .filter(|f| f[3] == 0x11 && f[6] == 0)
                .count(),
            0
        );
        let mut failed = RawSession::start(fake()).unwrap();
        failed.transport.fail_restore = true;
        assert!(failed.stop().is_err() && failed.restore_uncertain());
        assert!(failed.stop().is_err());
        assert_eq!(
            failed
                .transport
                .writes
                .iter()
                .filter(|f| f[3] == 0x11 && f[6] == 0)
                .count(),
            1
        );
    }

    #[test]
    fn reusable_raw_already_enabled_does_not_change_flag() {
        let fake = FakeTransport::new(RawTransportState {
            controller_data: true,
            raw_data: true,
            keyboard: false,
            mouse: false,
            third_party: false,
            holder: String::new(),
        });
        let mut s = RawSession::start(fake).unwrap();
        s.stop().unwrap();
        assert!(!s.transport.writes.iter().any(|f| f[3] == 0x11));
    }
    #[test]
    fn reusable_raw_cancel_during_identity_or_read_cannot_publish_and_restores_once() {
        for during_identity in [true, false] {
            let mut session = RawSession::start(FakeTransport::new(safe_state())).unwrap();
            session
                .transport
                .observation
                .push_back(ds_frame(0x10, 0, 37, 0, 0));
            let at = session.clock_floor + Duration::from_millis(1);
            if during_identity {
                session.next_identity_check = at;
                session.transport.cancel_on_revalidate = true;
            } else {
                session.transport.cancel_after_reads = Some(session.transport.reads + 1);
            }
            let result = session.poll_with_clock(Duration::from_millis(10), || at);
            assert!(matches!(result, Err(e) if e.code()=="FLYDIGI_RAW_CANCELLED"));
            assert_eq!(session.seq, 0);
            assert!(session.last_frame.is_none() && session.terminal);
            assert!(!session.restore_uncertain());
            assert!(!session.transport.state.raw_data);
            assert_eq!(
                session.transport.observation_waits.len(),
                usize::from(!during_identity)
            );
            // Only necessary cleanup after revocation; repeat stop/drop has
            // no second clear and no future ordinary query/read.
            let writes = session.transport.writes.clone();
            assert_eq!(
                writes.iter().filter(|f| f[3] == 0x11 && f[6] == 0).count(),
                1
            );
            session.stop().unwrap();
            assert!(session.poll(Duration::ZERO).is_err());
            assert_eq!(session.transport.writes, writes);
        }
    }

    #[test]
    fn reusable_raw_poll_uses_monotonic_completion_and_rejects_late_owner_or_clock() {
        let mut session = RawSession::start(FakeTransport::new(safe_state())).unwrap();
        let base = session.clock_floor + Duration::from_millis(1);
        let at = |ms| base + Duration::from_millis(ms);
        session.next_identity_check = at(70);
        let ef = ds_frame(0, 0, 37, 0, 0);
        session.transport.observation.push_back(ef);
        let mut times = [at(0), at(0), at(19)].into_iter();
        let fresh = session
            .poll_with_clock(Duration::from_millis(20), || times.next().unwrap())
            .unwrap();
        assert!(matches!(fresh,RawPoll::Frame{seq:1,arrived,..} if arrived==at(19)));
        assert!(times.next().is_none());

        // A late successful read must not become a new arrival or sequence.
        session.transport.observation.push_back(ef);
        let mut times = [at(20), at(20), at(40)].into_iter();
        assert_eq!(
            session
                .poll_with_clock(Duration::from_millis(20), || times.next().unwrap())
                .unwrap(),
            RawPoll::Stale
        );
        assert_eq!(session.seq, 1);
        assert_eq!(session.last_frame, Some(at(19)));
        assert!(times.next().is_none());

        // Reaching the confirmed owner interval drops a returned frame
        // even if the requested transport wait was longer.
        session.transport.observation.push_back(ef);
        let mut times = [at(60), at(60), at(70)].into_iter();
        assert_eq!(
            session
                .poll_with_clock(Duration::from_millis(100), || times.next().unwrap())
                .unwrap(),
            RawPoll::Stale
        );
        assert_eq!(
            session.transport.observation_waits.last(),
            Some(&Duration::from_millis(10))
        );
        assert_eq!(session.seq, 1);
        assert_eq!(session.last_frame, Some(at(19)));
        assert!(times.next().is_none());

        // No caller-supplied future timestamp may restamp a captured report.
        // A clock regression is terminal and the original raw flag restored.
        let result = session.poll_with_clock(Duration::ZERO, || at(69));
        assert!(matches!(result,Err(e) if e.code()=="FLYDIGI_RAW_CLOCK"));
        assert!(session.terminal && !session.restore_uncertain());
        assert!(!session.transport.state.raw_data);
        assert_eq!(session.seq, 1);

        // A slow post-confirmation queue discard cannot extend the actual
        // identity lease. No new observation may start at that boundary.
        let mut session = RawSession::start(FakeTransport::new(safe_state())).unwrap();
        let at = session.clock_floor + Duration::from_millis(1);
        session.next_identity_check = at;
        session.transport.observation.push_back(ef);
        let after = at + Duration::from_millis(250);
        let mut times = [at, at, at, after, after].into_iter();
        assert_eq!(
            session
                .poll_with_clock(Duration::ZERO, || times.next().unwrap())
                .unwrap(),
            RawPoll::Stale
        );
        assert!(times.next().is_none());
        assert!(session.transport.observation_waits.is_empty());
        assert_eq!(session.seq, 0);
        session.stop().unwrap();

        // A fenced/unknown original owner cannot publish even if an EF
        // report happens to be available. No further read/query/clear.
        let mut session = RawSession::start(FakeTransport::new(safe_state())).unwrap();
        let writes = session.transport.writes.clone();
        let reads = session.transport.reads;
        session.transport.command_fence().lock_uncertain();
        let result = session.poll(Duration::ZERO);
        assert!(result.is_err() && session.restore_uncertain() && session.terminal);
        assert_eq!(session.transport.writes, writes);
        assert_eq!(session.transport.reads, reads);
    }

    #[test]
    fn synthetic_queue_flush_drops_prevalidation_fixture_and_prepares_only_after_owner() {
        use std::cell::Cell;
        let old = ds_frame(0, 0, 37, 0, 0);
        let fresh = ds_frame(0, 0, 211, 0, 0);
        let mut session = RawSession::start(SyntheticRawTransport::new()).unwrap();
        let at = session.clock_floor + Duration::from_millis(1);
        session.next_identity_check = at;
        session.transport.pending = Some(old);
        assert_eq!(
            session.poll_with_clock(Duration::ZERO, || at).unwrap(),
            RawPoll::NoFrame
        );
        assert_eq!(session.seq, 0);
        assert!(session.last_frame.is_none() && session.transport.pending.is_none());

        // The observation generated after the second successful identity
        // proof is distinguishable from the older, purged fixture.
        let at = at + Duration::from_millis(250);
        session.transport.pending = Some(old);
        let sample = session
            .poll_synthetic_with_clock(|| at, || Some(fresh))
            .unwrap();
        assert!(
            matches!(sample, RawPoll::Frame { seq:1, wire, arrived, .. } if wire == fresh && arrived == at)
        );
        assert!(session.transport.pending.is_none());

        // If the proof/flush already consumed the owner interval, don't
        // invoke a fixture closure (nor retain a previous pending frame).
        let at = at + Duration::from_millis(250);
        session.transport.pending = Some(old);
        let late = at + Duration::from_millis(250);
        let mut times = [at, at, at, late, late].into_iter();
        let prepared = Cell::new(false);
        assert_eq!(
            session
                .poll_synthetic_with_clock(
                    || times.next().unwrap(),
                    || {
                        prepared.set(true);
                        Some(fresh)
                    }
                )
                .unwrap(),
            RawPoll::Stale
        );
        assert!(!prepared.get() && session.transport.pending.is_none());
        assert_eq!(session.seq, 1);

        // A callback itself crossing the deadline leaves no queued report.
        let at = late + Duration::from_millis(1);
        session.next_identity_check = at + Duration::from_millis(10);
        let mut times = [at, at, at + Duration::from_millis(10)].into_iter();
        assert_eq!(
            session
                .poll_synthetic_with_clock(|| times.next().unwrap(), || Some(fresh))
                .unwrap(),
            RawPoll::Stale
        );
        assert!(session.transport.pending.is_none());
        assert_eq!(session.seq, 1);

        // Even within a still-valid owner interval, a descheduled fixture
        // cannot be given a new arrival after its original read budget.
        let at = at + Duration::from_millis(11);
        session.next_identity_check = at + Duration::from_millis(250);
        let mut times = [at, at, at + RAW_OBSERVE_READ_SLICE].into_iter();
        assert_eq!(
            session
                .poll_synthetic_with_clock(|| times.next().unwrap(), || Some(fresh))
                .unwrap(),
            RawPoll::Stale
        );
        assert!(session.transport.pending.is_none());
        assert_eq!(session.seq, 1);
        session.stop().unwrap();
        assert!(session.synthetic_restored());
        assert!(
            session
                .poll_synthetic(|| panic!("terminal prepare invoked"))
                .is_err()
        );
    }

    #[test]
    fn reusable_raw_pre_enabled_end_state_verified_readonly_and_unknown_terminal() {
        let preenabled = RawTransportState {
            raw_data: true,
            ..safe_state()
        };
        let mut ok = RawSession::start(FakeTransport::new(preenabled.clone())).unwrap();
        assert_eq!(
            ok.transport.writes.iter().map(|f| f[3]).collect::<Vec<_>>(),
            vec![0x10]
        );
        ok.stop().unwrap();
        assert!(!ok.restore_uncertain());
        assert!(ok.transport.state.raw_data);
        assert_eq!(
            ok.transport.writes.iter().map(|f| f[3]).collect::<Vec<_>>(),
            vec![0x10, 0x10]
        );
        ok.stop().unwrap();
        assert_eq!(ok.transport.writes.len(), 2);

        for kind in 0..5 {
            let mut s = RawSession::start(FakeTransport::new(preenabled.clone())).unwrap();
            match kind {
                0 => s.transport.state.raw_data = false,
                1 => s.transport.state.keyboard = !s.transport.state.keyboard,
                2 => {
                    s.transport.state.third_party = true;
                    s.transport.state.holder = "other".into();
                }
                3 => s.transport.fail_query_after_submit = Some("MOCK_QUERY_UNCERTAIN"),
                _ => s.transport.disappeared = true,
            }
            assert!(s.stop().is_err() && s.restore_uncertain());
            let writes = s.transport.writes.clone();
            assert!(writes.iter().all(|f| f[3] == 0x10));
            assert!(s.stop().is_err());
            assert_eq!(s.transport.writes, writes);
        }

        // Periodic verification must also be terminal if another holder
        // appears, even when our session never changed the pre-enabled flag.
        let mut s = RawSession::start(FakeTransport::new(preenabled)).unwrap();
        let at = s.clock_floor + Duration::from_millis(1);
        s.next_identity_check = at;
        s.transport.state.third_party = true;
        s.transport.state.holder = "other".into();
        assert!(
            matches!(s.poll_with_clock(Duration::ZERO,||at),Err(e) if e.code()=="FLYDIGI_RAW_TRANSPORT_UNSAFE")
        );
        assert!(s.terminal && s.restore_uncertain());
        let writes = s.transport.writes.clone();
        assert!(writes.iter().all(|f| f[3] == 0x10));
        assert!(s.stop().is_err());
        assert_eq!(s.transport.writes, writes);
    }

    #[test]
    fn raw_transport_frames_and_reply_boundaries_are_exact() {
        let query = build_raw_transport_query();
        assert_eq!(&query[..6], &[0x03, 0x5a, 0xa5, 0x10, 2, 0x12]);
        assert!(query[6..].iter().all(|b| *b == 0));
        let set = build_raw_transport_set(true);
        assert_eq!(
            &set[..11],
            &[0x03, 0x5a, 0xa5, 0x11, 7, 0xff, 1, 0xff, 0xff, 0xff, 0x15]
        );
        assert!(set[11..].iter().all(|b| *b == 0));
        let restore = build_raw_transport_set(false);
        assert_eq!(&restore[5..11], &[0xff, 0, 0xff, 0xff, 0xff, 0x14]);
        let state =
            parse_transport_reply(&transport_frame(true, true, true, false, false, "PC")).unwrap();
        assert!(state.controller_data && state.raw_data && state.keyboard);
        assert!(!state.mouse && !state.third_party && state.holder == "PC");
        for bad in [
            {
                let mut f = transport_frame(true, false, false, false, false, "");
                f[0] = 0x05;
                f
            },
            {
                let mut f = transport_frame(true, false, false, false, false, "");
                f[3] = 0x01;
                f
            },
            {
                let mut f = transport_frame(true, false, false, false, false, "");
                f[6] = 2;
                f
            },
            {
                let mut f = transport_frame(true, false, false, false, false, "");
                f[10] = 0xff;
                f
            },
            {
                let mut f = transport_frame(true, false, false, false, false, "");
                f[11] = 0x01;
                f
            },
            {
                let mut f = transport_frame(true, false, false, false, false, "");
                f[11] = b'P';
                f[12] = 0;
                f[13] = b'X';
                f
            },
        ] {
            assert!(parse_transport_reply(&bad).is_err());
        }
    }

    #[test]
    fn raw_already_enabled_is_not_changed_and_summary_is_aggregate_only() {
        let mut state = safe_state();
        state.raw_data = true;
        let mut fake = FakeTransport::new(state);
        fake.observation.push_back(ds_frame(0x10, 0, 10, 0, 100));
        fake.observation.push_back(ds_frame(0x10, 0, 20, 0, 200));
        let report = run_raw_observation(&mut fake, Duration::from_millis(4));
        assert!(report.ok, "{:?}", report.failure);
        assert!(report.raw_already_enabled);
        assert!(!report.raw_changed && !report.restore_attempted);
        assert!(report.final_state_verified);
        assert_eq!(fake.writes.iter().filter(|f| f[3] == 0x10).count(), 2);
        assert_eq!(report.observation.valid_frames, 2);
        assert_eq!(report.observation.basic_buttons_seen & 1, 1);
        assert!(report.observation.left_trigger_changed);
        assert!(!report.observation.right_trigger_changed);
        assert_eq!(report.observation.distinct_state_samples, 2);
        assert_eq!(report.observation.axis_active_frames, [2, 2, 2, 2]);
        assert!(fake.writes.iter().all(|f| f[3] == 0x10));
        assert!(
            !fake
                .writes
                .iter()
                .any(|f| matches!(f[3], 0x11 | 0x12 | 0x51 | 0x1c))
        );
    }

    #[test]
    fn raw_off_enable_observe_restore_only_raw_and_preserve_other_flags() {
        let mut fake = FakeTransport::new(safe_state());
        fake.observation.push_back(ds_frame(0, 0, 0, 0, 0));
        let report = run_raw_observation(&mut fake, Duration::from_millis(4));
        assert!(report.ok, "{:?}", report.failure);
        assert!(report.raw_changed && report.set_write_ok && report.readback_ok);
        assert!(
            report.restore_attempted
                && report.restore_write_attempted
                && report.restore_write_ok
                && report.restore_readback_ok
        );
        assert!(report.final_state_verified && !report.restore_uncertain);
        assert_eq!(
            fake.writes.iter().map(|f| f[3]).collect::<Vec<_>>(),
            vec![0x10, 0x10, 0x11, 0x10, 0x10, 0x11, 0x10]
        );
        assert!(report.set_write_submitted && !report.set_write_uncertain);
        assert!(report.restore_write_submitted && !report.restore_write_uncertain);
        for set in [&fake.writes[2], &fake.writes[5]] {
            assert_eq!(&set[5..10], &[0xff, set[6], 0xff, 0xff, 0xff]);
        }
        assert!(!fake.state.raw_data);
        assert!(fake.state.controller_data && fake.state.keyboard);
        assert!(!fake.state.mouse && !fake.state.third_party && fake.state.holder.is_empty());
    }

    #[test]
    fn trigger_combinations_are_counted_separately_from_distinct_states() {
        let mut state = safe_state();
        state.raw_data = true;
        let mut fake = FakeTransport::new(state);
        for (lt, rt) in [(0, 0), (50, 0), (50, 0), (0, 60), (70, 80), (0, 0)] {
            fake.observation.push_back(ds_frame(0, 0, lt, rt, 0));
        }
        let report = run_raw_observation(&mut fake, Duration::from_millis(4));
        assert!(report.ok);
        assert_eq!(report.observation.valid_frames, 6);
        assert_eq!(report.observation.left_only_frames, 2);
        assert_eq!(report.observation.right_only_frames, 1);
        assert_eq!(report.observation.both_trigger_frames, 1);
        assert_eq!(report.observation.left_trigger_max, Some(70));
        assert_eq!(report.observation.right_trigger_max, Some(80));
        assert_eq!(report.observation.distinct_state_samples, 5);
        assert!(!report.restore_attempted);
    }

    #[test]
    fn aggregate_single_keys_and_axis_direction_bins_distinguish_drift_and_combinations() {
        let mut summary = RawObservationSummary::default();
        let mut last = None;
        let consume = |summary: &mut RawObservationSummary,
                       last: &mut Option<_>,
                       raw12,
                       raw13,
                       axes: [i16; 4]| {
            let mut frame = ds_frame(raw12, raw13, 0, 0, 0);
            for (i, axis) in axes.into_iter().enumerate() {
                frame[4 + i * 2..6 + i * 2].copy_from_slice(&axis.to_le_bytes());
            }
            frame[14] = 0xff; // Extras cannot provide standard key hits.
            frame[15] = 0xff;
            update_summary(summary, &decode_v2(&frame).unwrap(), last);
        };
        // Literal diagnostic mask oracle for all 14 individual standard
        // keys: the ASB mapping test does not validate this separate mask.
        for (raw12, raw13, expected) in [
            (0x10, 0, 0x0001),
            (0x20, 0, 0x0002),
            (0x80, 0, 0x0004),
            (0, 0x01, 0x0008),
            (0x40, 0, 0x0010),
            (0, 0x02, 0x0020),
            (0, 0x04, 0x0040),
            (0, 0x08, 0x0080),
            (0, 0x40, 0x0100),
            (0, 0x80, 0x0200),
            (0x01, 0, 0x0400),
            (0x02, 0, 0x0800),
            (0x04, 0, 0x1000),
            (0x08, 0, 0x2000),
        ] {
            let mut single = RawObservationSummary::default();
            consume(&mut single, &mut None, raw12, raw13, [0; 4]);
            assert_eq!(single.basic_buttons_seen, expected);
            assert_eq!(single.basic_buttons_single_seen, expected);
        }
        // Combined A+B and UpRight appear in union, but never independently.
        consume(&mut summary, &mut last, 0x33, 0, [-8192, 8191, -8191, 8192]);
        assert_eq!(summary.basic_buttons_seen, 0x0c03);
        assert_eq!(summary.basic_buttons_single_seen, 0);
        consume(&mut summary, &mut last, 0x10, 0, [8192, -8192, 0, i16::MIN]);
        assert_eq!(summary.basic_buttons_single_seen, 0x0001);
        consume(&mut summary, &mut last, 0x02, 0, [-1, 0, i16::MAX, 8191]);
        assert_eq!(summary.basic_buttons_single_seen, 0x0801);
        consume(&mut summary, &mut last, 0, 0x40, [0; 4]);
        assert_eq!(summary.basic_buttons_single_seen, 0x0901);
        assert_eq!(summary.basic_buttons_seen, 0x0d03);
        consume(&mut summary, &mut last, 0, 0, [0; 4]);
        // Only the exact observed standard buttons and coarse per-axis bins
        // are retained; no ordered event list and no motion sensor data.
        assert_eq!(summary.valid_frames, 5);
        assert_eq!(summary.basic_buttons_single_seen, 0x0901);
        assert_eq!(
            summary.axis_direction_frames,
            [[1, 3, 1], [1, 4, 0], [0, 4, 1], [1, 3, 1]]
        );
        assert_eq!(summary.axis_active_frames, [3, 2, 2, 3]);
        assert_eq!(summary.neutral_samples, 1);
        assert_eq!(summary.left_only_frames, 0);
        assert_eq!(summary.right_only_frames, 0);
        assert_eq!(summary.both_trigger_frames, 0);
    }

    #[test]
    fn unsafe_initial_transport_fails_closed_before_any_set() {
        for mutate in [
            (|s: &mut RawTransportState| s.third_party = true) as fn(&mut RawTransportState),
            |s| s.holder = "Steam".into(),
            |s| s.controller_data = false,
        ] {
            let mut state = safe_state();
            mutate(&mut state);
            let mut fake = FakeTransport::new(state);
            let report = run_raw_observation(&mut fake, Duration::from_millis(2));
            assert!(!report.ok);
            assert_eq!(fake.writes.len(), 1);
            assert_eq!(fake.writes[0][3], 0x10);
            assert!(!report.restore_attempted);
        }
    }

    #[test]
    fn set_write_uncertain_and_readback_mismatch_restore_same_owner_once() {
        for mismatch in [false, true] {
            let mut fake = FakeTransport::new(safe_state());
            fake.fail_set = !mismatch;
            fake.mismatch_after_set = mismatch;
            let report = run_raw_observation(&mut fake, Duration::from_millis(2));
            assert!(!report.ok && report.raw_changed && report.set_write_submitted);
            assert_eq!(report.set_write_uncertain, !mismatch);
            assert_eq!(report.set_write_ok, mismatch);
            assert!(report.restore_uncertain && !report.final_state_verified);
            // No clear (or extra query to attempt a clear) can be authorized
            // after a submitted-but-unconfirmed enable or mismatched flags.
            assert!(!report.restore_attempted && !report.restore_write_attempted);
            assert!(fake.state.raw_data);
            assert_eq!(fake.writes.iter().filter(|f| f[3] == 0x11).count(), 1);
            assert_eq!(
                fake.writes.iter().filter(|f| f[3] == 0x10).count(),
                if mismatch { 3 } else { 2 }
            );
            assert_eq!(report.observation.valid_frames, 0);
        }
    }

    #[test]
    fn cancel_and_disconnect_restore_or_report_uncertain_without_retry_or_rebind() {
        let mut fake = FakeTransport::new(safe_state());
        fake.cancel_after_reads = Some(4);
        let report = run_raw_observation(&mut fake, Duration::from_millis(20));
        assert!(!report.ok);
        assert!(report.raw_changed && report.restore_attempted);
        assert!(report.restore_readback_ok && !report.restore_uncertain);
        assert_eq!(
            report.failure.as_ref().unwrap().code(),
            "FLYDIGI_RAW_CANCELLED"
        );
        assert!(!fake.state.raw_data);

        let mut fake = FakeTransport::new(safe_state());
        fake.fail_restore = true;
        let report = run_raw_observation(&mut fake, Duration::from_millis(2));
        assert!(!report.ok);
        assert!(report.restore_attempted && !report.restore_write_ok);
        assert!(report.restore_write_submitted && report.restore_write_uncertain);
        assert!(report.restore_uncertain && !report.final_state_verified);
        assert!(fake.state.raw_data);
        assert_eq!(
            fake.writes.iter().map(|f| f[3]).collect::<Vec<_>>(),
            vec![0x10, 0x10, 0x11, 0x10, 0x10, 0x11]
        );
        // Even if a failed clear eventually takes effect, this owner no
        // longer has authority to supersede or verify that operation.
        fake.state.raw_data = false;
        assert!(query_transport(&mut fake, Instant::now() + RAW_QUERY_DEADLINE, true).is_err());
        assert!(fake.write_set_raw(false).is_err());

        let mut fake = FakeTransport::new(safe_state());
        fake.fail_read_after = Some(4);
        let report = run_raw_observation(&mut fake, Duration::from_millis(2));
        assert!(!report.ok);
        assert!(report.restore_attempted && report.restore_uncertain);
        assert!(!report.restore_write_attempted);
        assert_eq!(fake.writes.iter().filter(|f| f[3] == 0x11).count(), 1);
    }

    #[test]
    fn no_reports_is_not_a_fake_sample_and_old_or_unrelated_frames_are_ignored() {
        let mut fake = FakeTransport::new(safe_state());
        let report = run_raw_observation(&mut fake, Duration::from_millis(3));
        assert!(!report.ok);
        assert_eq!(
            report.failure.as_ref().unwrap().code(),
            "FLYDIGI_RAW_NO_INPUT"
        );
        assert_eq!(report.observation.valid_frames, 0);
        assert_eq!(report.observation.distinct_state_samples, 0);
        assert!(report.restore_readback_ok);

        let mut fake = FakeTransport::new(safe_state());
        fake.flush_clears = false;
        fake.queue.push_back(ds_frame(0, 0, 0, 0, 0));
        let mut ack = [0u8; 32];
        ack[..4].copy_from_slice(&[0x04, 0x5a, 0xa5, 0x12]);
        fake.queue.push_back(ack);
        fake.observation.push_back(ds_frame(0, 0, 20, 0, 0));
        let report = run_raw_observation(&mut fake, Duration::from_millis(2));
        assert!(report.ok, "{:?}", report.failure);
        assert_eq!(fake.writes[0][3], 0x10);
        assert_eq!(fake.writes[1][3], 0x10);
        assert_eq!(fake.writes[2][3], 0x11);
    }

    #[test]
    fn real_probe_restore_requires_confirmed_original_holder_and_nonraw_flags() {
        for changed in [
            RawTransportState {
                raw_data: true,
                third_party: true,
                ..safe_state()
            },
            RawTransportState {
                raw_data: true,
                holder: "other".into(),
                ..safe_state()
            },
            RawTransportState {
                raw_data: true,
                mouse: true,
                ..safe_state()
            },
            RawTransportState {
                raw_data: true,
                controller_data: false,
                ..safe_state()
            },
        ] {
            let mut fake = FakeTransport::new(safe_state());
            fake.change_on_observation = Some(changed.clone());
            fake.observation.push_back(ds_frame(0, 0, 1, 0, 0));
            let report = run_raw_observation(&mut fake, Duration::from_millis(4));
            assert!(!report.ok && report.raw_changed && report.restore_uncertain);
            assert!(report.restore_attempted && !report.restore_write_attempted);
            assert!(!report.final_state_verified);
            assert_eq!(fake.state, changed);
            assert_eq!(
                fake.writes
                    .iter()
                    .filter(|f| f[3] == 0x11 && f[6] == 0)
                    .count(),
                0
            );
        }

        let mut fake = FakeTransport::new(safe_state());
        let mut malformed = transport_frame(true, true, true, false, false, "");
        malformed[10] = 2;
        fake.override_on_observation = Some(malformed);
        let report = run_raw_observation(&mut fake, Duration::from_millis(4));
        assert!(!report.ok && report.restore_uncertain && !report.restore_write_attempted);
        assert!(!report.final_state_verified && fake.state.raw_data);
        assert_eq!(
            fake.writes
                .iter()
                .filter(|f| f[3] == 0x11 && f[6] == 0)
                .count(),
            0
        );

        let mut fake = FakeTransport::new(safe_state());
        fake.disappear_on_observation = true;
        let report = run_raw_observation(&mut fake, Duration::from_millis(4));
        assert!(!report.ok && report.restore_uncertain && !report.restore_write_attempted);
        assert!(!report.final_state_verified);
        // Identity could not be revalidated; no extra query or clear went to
        // a potentially replaced device.
        assert_eq!(
            fake.writes.iter().map(|f| f[3]).collect::<Vec<_>>(),
            vec![0x10, 0x10, 0x11, 0x10]
        );
    }

    #[test]
    fn real_probe_failed_enable_already_original_and_preenabled_end_state_never_write_restore() {
        let mut fake = FakeTransport::new(safe_state());
        fake.enable_not_applied = true;
        let initial = fake.state.clone();
        let report = run_raw_observation(&mut fake, Duration::from_millis(4));
        assert!(!report.ok && !report.raw_changed && !report.set_write_submitted);
        assert!(
            !report.set_write_uncertain
                && !report.restore_attempted
                && !report.restore_write_attempted
        );
        assert!(!report.final_state_verified && !report.restore_uncertain);
        assert_eq!(fake.state, initial);
        assert_eq!(
            fake.writes.iter().map(|f| f[3]).collect::<Vec<_>>(),
            vec![0x10, 0x10]
        );

        let initial = RawTransportState {
            raw_data: true,
            ..safe_state()
        };
        let changed = RawTransportState {
            raw_data: true,
            holder: "other".into(),
            ..safe_state()
        };
        let mut fake = FakeTransport::new(initial);
        fake.change_on_observation = Some(changed.clone());
        fake.observation.push_back(ds_frame(0, 0, 1, 0, 0));
        let report = run_raw_observation(&mut fake, Duration::from_millis(4));
        assert!(!report.ok && report.raw_already_enabled && !report.raw_changed);
        assert!(
            !report.restore_attempted
                && !report.restore_write_attempted
                && !report.final_state_verified
        );
        assert_eq!(
            report.failure.unwrap().code(),
            "FLYDIGI_RAW_FINAL_STATE_UNVERIFIED"
        );
        assert_eq!(fake.state, changed);
        assert!(fake.writes.iter().all(|f| f[3] == 0x10));
    }

    #[test]
    fn real_probe_six_second_deadline_rechecks_after_identity_and_rejects_late_input() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut fake = FakeTransport::new(safe_state());
        // A valid sample at 5999ms is included, the following sample at
        // exactly 6000ms is excluded, even when the caller requested 9s.
        fake.observation.push_back(ds_frame(0, 0, 37, 0, 0));
        fake.observation
            .push_back(ds_frame(0x10, 0, 255, 255, 8192));
        let mut times = [0, 5900, 5998, 5998, 5999, 5999, 5999, 6000, 6000].into_iter();
        let report = run_raw_observation_with_clock(&mut fake, Duration::from_secs(9), || {
            at(times.next().expect("unexpected observation clock read"))
        });
        assert!(times.next().is_none());
        assert!(report.ok && report.final_state_verified);
        assert_eq!(
            fake.observation_waits,
            [Duration::from_millis(2), Duration::from_millis(1)]
        );
        assert_eq!(report.observation.valid_frames, 1);
        assert_eq!(report.observation.left_trigger_max, Some(37));
        assert_eq!(report.observation.right_trigger_max, Some(0));
        assert_eq!(report.observation.basic_buttons_single_seen, 0);
        assert_eq!(report.observation.axis_direction_frames, [[0, 1, 0]; 4]);
        assert_eq!(report.observation.elapsed_ms, 6000);

        // Identity verification itself used up the last 100ms. Not even a
        // new read is allowed after the 6000ms boundary.
        let mut fake = FakeTransport::new(safe_state());
        fake.observation.push_back(ds_frame(0x80, 0, 1, 1, -8192));
        let mut times = [0, 5900, 6000, 6000].into_iter();
        let report = run_raw_observation_with_clock(&mut fake, Duration::from_secs(6), || {
            at(times.next().expect("unexpected observation clock read"))
        });
        assert!(times.next().is_none());
        assert!(!report.ok && report.final_state_verified);
        assert!(fake.observation_waits.is_empty());
        assert_eq!(report.observation.valid_frames, 0);
        assert_eq!(report.observation.basic_buttons_single_seen, 0);
        assert_eq!(report.observation.axis_direction_frames, [[0; 3]; 4]);
        assert_eq!(fake.observation.len(), 1);
        assert_eq!(report.observation.elapsed_ms, 6000);
        assert_eq!(report.failure.unwrap().code(), "FLYDIGI_RAW_NO_INPUT");

        // A slow read returns after its own wait. We retain neither the
        // late sample nor a fictional 6-second wall-clock completion.
        let mut fake = FakeTransport::new(safe_state());
        fake.observation.push_back(ds_frame(0x80, 0, 1, 1, -8192));
        let mut times = [0, 5900, 5999, 5999, 6005, 6005].into_iter();
        let report = run_raw_observation_with_clock(&mut fake, Duration::from_secs(6), || {
            at(times.next().expect("unexpected observation clock read"))
        });
        assert!(times.next().is_none());
        assert!(!report.ok && report.final_state_verified);
        assert_eq!(fake.observation_waits, [Duration::from_millis(1)]);
        assert_eq!(report.observation.valid_frames, 0);
        assert_eq!(report.observation.basic_buttons_single_seen, 0);
        assert_eq!(report.observation.axis_direction_frames, [[0; 3]; 4]);
        assert_eq!(report.observation.elapsed_ms, 6005);
        assert_eq!(report.failure.unwrap().code(), "FLYDIGI_RAW_NO_INPUT");
    }

    #[test]
    fn raw_query_absolute_deadline_rejects_late_reply_and_expired_submission() {
        let t = Instant::now();
        let deadline = t + Duration::from_millis(500);
        let mut fake = FakeTransport::new(safe_state());
        let result = query_transport_with_clock(&mut fake, deadline, false, || deadline);
        assert_eq!(result.unwrap_err().code(), "FLYDIGI_RAW_TRANSPORT_TIMEOUT");
        assert!(fake.writes.is_empty());

        let mut fake = FakeTransport::new(safe_state());
        let mut times = [0, 0, 499, 500].into_iter();
        let result = query_transport_with_clock(&mut fake, deadline, true, || {
            t + Duration::from_millis(times.next().unwrap())
        });
        assert!(times.next().is_none());
        assert_eq!(result.unwrap_err().code(), "FLYDIGI_RAW_TRANSPORT_TIMEOUT");
        assert_eq!(fake.writes, [build_raw_transport_query()]);
    }

    #[test]
    fn raw_query_unresolved_reply_fences_same_owner_and_never_accepts_late_response() {
        let t = Instant::now();
        let mut fake = FakeTransport::new(safe_state());
        // The actual 0x10 has been submitted; the matching valid reply
        // arrives exactly at the deadline. It cannot be used or followed by
        // a new same-type query, even if an old reply remains queued.
        let mut times = [0, 0, 499, 500].into_iter();
        let failed =
            query_transport_with_clock(&mut fake, t + Duration::from_millis(500), false, || {
                t + Duration::from_millis(times.next().unwrap())
            });
        assert_eq!(failed.unwrap_err().code(), "FLYDIGI_RAW_TRANSPORT_TIMEOUT");
        assert_eq!(fake.writes, [build_raw_transport_query()]);
        fake.queue
            .push_back(transport_frame(true, false, true, false, false, ""));
        assert_eq!(
            query_transport(&mut fake, Instant::now() + RAW_QUERY_DEADLINE, true)
                .unwrap_err()
                .code(),
            "FLYDIGI_RAW_COMMAND_UNCERTAIN"
        );
        assert!(fake.write_set_raw(false).is_err());
        assert_eq!(fake.writes, [build_raw_transport_query()]);
        assert_eq!(
            fake.queue.len(),
            1,
            "no flush/re-query consumed the delayed reply"
        );

        // Malformed matching response and cancellation after submission
        // also leave the original owner unable to issue more commands.
        for cancel in [false, true] {
            let mut f = FakeTransport::new(safe_state());
            if cancel {
                f.cancel_after_reads = Some(1);
            } else {
                let mut malformed = transport_frame(true, false, true, false, false, "");
                malformed[6] = 9;
                f.next_query_override = Some(malformed);
            }
            assert!(query_transport(&mut f, Instant::now() + RAW_QUERY_DEADLINE, false).is_err());
            assert!(query_transport(&mut f, Instant::now() + RAW_QUERY_DEADLINE, true).is_err());
            assert!(f.write_set_raw(false).is_err());
            assert_eq!(f.writes, [build_raw_transport_query()]);
        }

        for code in [
            "FLYDIGI_GRIP_IO_SHORT_WRITE",
            "FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED",
        ] {
            let mut f = FakeTransport::new(safe_state());
            f.fail_query_after_submit = Some(code);
            assert_eq!(
                query_transport(&mut f, Instant::now() + RAW_QUERY_DEADLINE, false)
                    .unwrap_err()
                    .code(),
                code
            );
            assert!(query_transport(&mut f, Instant::now() + RAW_QUERY_DEADLINE, true).is_err());
            assert!(f.write_set_raw(false).is_err());
            assert_eq!(f.writes, [build_raw_transport_query()]);
        }

        // Rejection before a query was actually submitted is not ambiguous;
        // it does, however, invalidate an earlier one-shot grant.
        let mut f = FakeTransport::new(safe_state());
        assert!(query_transport(&mut f, Instant::now() + RAW_QUERY_DEADLINE, false).is_ok());
        f.reject_query_before_submit = true;
        assert!(query_transport(&mut f, Instant::now() + RAW_QUERY_DEADLINE, false).is_err());
        assert!(f.write_set_raw(true).is_err());
        assert_eq!(f.writes.len(), 1);
        f.reject_query_before_submit = false;
        assert!(query_transport(&mut f, Instant::now() + RAW_QUERY_DEADLINE, false).is_ok());
        assert_eq!(f.writes.len(), 2);
    }

    #[test]
    fn raw_enable_submitted_unknown_and_unconfirmed_delayed_application_never_retry_or_certify() {
        for complete_write in [false, true] {
            let mut fake = FakeTransport::new(safe_state());
            fake.fail_set = !complete_write;
            fake.delay_enable_effect = !complete_write;
            fake.full_write_without_apply = complete_write;
            let report = run_raw_observation(&mut fake, Duration::from_millis(2));
            assert!(!report.ok && report.raw_changed && report.set_write_submitted);
            assert_eq!(report.set_write_uncertain, !complete_write);
            assert_eq!(report.set_write_ok, complete_write);
            assert!(!report.readback_ok && report.restore_uncertain);
            assert!(
                !report.restore_attempted
                    && !report.restore_write_attempted
                    && !report.final_state_verified
            );
            assert!(!fake.state.raw_data && fake.delayed_enable);
            let writes = fake.writes.clone();
            assert_eq!(
                writes.iter().filter(|f| f[3] == 0x10).count(),
                if complete_write { 3 } else { 2 }
            );
            assert_eq!(writes.iter().filter(|f| f[3] == 0x11).count(), 1);
            // Reproduce the late application after the failure/original
            // readback; the owner is permanently fenced and no clear follows.
            fake.state.raw_data = true;
            assert!(query_transport(&mut fake, Instant::now() + RAW_QUERY_DEADLINE, true).is_err());
            assert!(fake.write_set_raw(false).is_err());
            assert_eq!(fake.writes, writes);
            assert!(fake.state.raw_data);
        }

        // A submitted enable which reported complete but never received a
        // matching status response also cannot start a restoration query.
        let mut f = FakeTransport::new(safe_state());
        f.fail_read_after = Some(3);
        let report = run_raw_observation(&mut f, Duration::from_millis(2));
        assert!(!report.ok && report.set_write_ok && !report.readback_ok);
        assert!(report.restore_uncertain && !report.restore_attempted);
        assert!(!report.final_state_verified);
        assert_eq!(
            f.writes.iter().map(|p| p[3]).collect::<Vec<_>>(),
            vec![0x10, 0x10, 0x11, 0x10]
        );
    }

    #[test]
    fn raw_pre_enable_rechecks_all_flags_and_fresh_grant_is_single_use() {
        for state in [
            RawTransportState {
                raw_data: true,
                ..safe_state()
            },
            RawTransportState {
                holder: "other".into(),
                ..safe_state()
            },
            RawTransportState {
                keyboard: false,
                ..safe_state()
            },
            RawTransportState {
                third_party: true,
                ..safe_state()
            },
        ] {
            let mut f = FakeTransport::new(safe_state());
            f.change_on_query = Some((2, state.clone()));
            let report = run_raw_observation(&mut f, Duration::from_millis(2));
            assert!(!report.ok && !report.raw_changed && !report.set_write_submitted);
            assert!(!report.restore_attempted && !report.final_state_verified);
            assert_eq!(f.writes, [build_raw_transport_query(); 2]);
            assert_eq!(f.state, state);
        }
        let t = Instant::now();
        for (age, allowed) in [(499, true), (500, false)] {
            let mut fence = RawCommandFence::default();
            fence.prepare_query().unwrap();
            fence.submit_query().unwrap();
            fence.confirm_query(t).unwrap();
            fence.prepare_set().unwrap();
            assert_eq!(
                fence.submit_set(t + Duration::from_millis(age)).is_ok(),
                allowed
            );
            fence.finish_set(allowed);
            assert_eq!(
                fence.set_outcome(),
                if allowed {
                    RawSetOutcome::FullWrite
                } else {
                    RawSetOutcome::NotSubmitted
                }
            );
            assert!(
                fence.prepare_set().is_err(),
                "confirmation is single-use even after a pre-submit expiration"
            );
        }
    }

    #[test]
    fn reusable_raw_session_unconfirmed_set_drop_never_queries_or_restores() {
        for full_write in [false, true] {
            let trace = Rc::new(RefCell::new(Vec::new()));
            let mut fake = FakeTransport::new(safe_state());
            fake.write_trace = Some(Rc::clone(&trace));
            fake.fail_set = !full_write;
            fake.delay_enable_effect = !full_write;
            fake.full_write_without_apply = full_write;
            let result = RawSession::start(fake);
            assert!(matches!(result, Err(e) if e.code() == "FLYDIGI_RAW_RESTORE_UNCERTAIN"));
            let commands: Vec<u8> = trace.borrow().iter().map(|f| f[3]).collect();
            assert_eq!(
                commands,
                if full_write {
                    vec![0x10, 0x10, 0x11, 0x10]
                } else {
                    vec![0x10, 0x10, 0x11]
                }
            );
        }
    }

    #[test]
    fn raw_completed_enable_cancel_before_or_during_confirmation_restores_once_without_ready() {
        // Cancel immediately on a known completed set, or during the first
        // post-enable status read. Necessary confirmation still completes;
        // no observation is authorized.
        for during_query in [false, true] {
            let mut fake = FakeTransport::new(safe_state());
            fake.cancel_on_completed_enable = !during_query;
            fake.cancel_after_reads = during_query.then_some(3);
            fake.observation.push_back(ds_frame(0, 0, 37, 0, 0));
            let initial = fake.state.clone();
            let report = run_raw_observation(&mut fake, Duration::from_secs(6));
            assert!(!report.ok && report.set_write_ok && report.readback_ok);
            assert_eq!(report.failure.unwrap().code(), "FLYDIGI_RAW_CANCELLED");
            assert!(report.restore_attempted && report.restore_write_submitted);
            assert!(report.restore_write_ok && report.restore_readback_ok);
            assert!(report.final_state_verified && !report.restore_uncertain);
            assert!(!fake.observing && fake.observation_waits.is_empty());
            assert_eq!(report.observation.valid_frames, 0);
            assert_eq!(fake.observation.len(), 1);
            assert_eq!(fake.state, initial);
            assert_eq!(
                fake.writes.iter().map(|p| p[3]).collect::<Vec<_>>(),
                vec![0x10, 0x10, 0x11, 0x10, 0x10, 0x11, 0x10]
            );
            assert_eq!(
                fake.writes
                    .iter()
                    .filter(|p| p[3] == 0x11 && p[6] == 0)
                    .count(),
                1
            );

            let trace = Rc::new(RefCell::new(Vec::new()));
            let mut fake = FakeTransport::new(safe_state());
            fake.write_trace = Some(Rc::clone(&trace));
            fake.cancel_on_completed_enable = !during_query;
            fake.cancel_after_reads = during_query.then_some(3);
            assert!(
                matches!(RawSession::start(fake), Err(e) if e.code() == "FLYDIGI_RAW_CANCELLED")
            );
            assert_eq!(
                trace.borrow().iter().map(|p| p[3]).collect::<Vec<_>>(),
                vec![0x10, 0x10, 0x11, 0x10, 0x10, 0x11, 0x10]
            );
        }

        // The initially enabled route receives no set/clear on cancellation.
        let mut fake = FakeTransport::new(RawTransportState {
            raw_data: true,
            ..safe_state()
        });
        fake.cancel_after_reads = Some(1);
        let report = run_raw_observation(&mut fake, Duration::from_secs(6));
        assert!(!report.ok && !report.raw_changed && !report.restore_attempted);
        assert_eq!(report.failure.unwrap().code(), "FLYDIGI_RAW_CANCELLED");
        assert!(!fake.observing && fake.writes.iter().all(|p| p[3] == 0x10));
    }

    #[test]
    fn raw_cancelled_completed_enable_unresolved_confirmation_never_requeries_or_clears() {
        // A completed set with a missing/malformed/late confirmation still
        // cannot be restored when ownership is unresolved.
        for failure in 0..5 {
            let mut fake = FakeTransport::new(safe_state());
            fake.cancel_on_completed_enable = true;
            match failure {
                0 => fake.fail_read_after = Some(3),
                1 => {
                    let mut malformed = transport_frame(true, true, true, false, false, "");
                    malformed[10] = 2;
                    fake.override_after_enable = Some(malformed);
                }
                2 => fake.delay_at_read = Some((3, Duration::from_millis(520))),
                3 => {
                    fake.override_after_enable =
                        Some(transport_frame(true, false, true, false, false, ""))
                }
                _ => {
                    fake.override_after_enable =
                        Some(transport_frame(true, true, true, false, true, "other"))
                }
            }
            let report = run_raw_observation(&mut fake, Duration::from_secs(6));
            assert!(!report.ok && report.set_write_ok && !report.readback_ok);
            assert!(report.restore_uncertain && !report.final_state_verified);
            assert!(!report.restore_attempted && !report.restore_write_submitted);
            assert!(!fake.observing && fake.observation_waits.is_empty());
            assert_eq!(report.observation.valid_frames, 0);
            assert!(fake.state.raw_data);
            let writes = fake.writes.clone();
            assert_eq!(
                writes.iter().map(|p| p[3]).collect::<Vec<_>>(),
                vec![0x10, 0x10, 0x11, 0x10]
            );
            assert!(query_transport(&mut fake, Instant::now() + RAW_QUERY_DEADLINE, true).is_err());
            assert!(fake.restore_raw().is_err());
            assert_eq!(fake.writes, writes);
        }
    }
}
