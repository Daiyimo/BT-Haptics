#![allow(dead_code)]
// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Continuous direct-HID APEX 5 grip session used by the verified V2 worker.
//! The retired XInput-gated route remains hard-refused. Only a live host lease
//! and validated exclusive physical owner allow output.
//!
//! The core reuses `direct_vendor::DirectHidOwner` for exclusive handle/lock
//! ownership, strict typed metadata/INFO verification and typed 0x12 frames.
//! It adds only a bounded session state machine, a 64/255 hard cap, a 20 Hz
//! pacing floor, audio/host freshness watchdogs, and explicit dirty/zero
//! reporting. It never creates an owner for pure/no-grip/stopped sessions and
//! never reconnects another path.

use super::direct_vendor::{DeviceInfo, DirectHidOwner, GripLevel, MAX_SESSION_LEVEL, ProbeError};
use crate::dsp::soft_knee_level;
use std::time::{Duration, Instant};

const MAX_RATE_HZ: u32 = 20;
const MIN_SESSION_GAP: Duration = Duration::from_millis(50);
const DEFAULT_AUDIO_STALE_AFTER: Duration = Duration::from_millis(250);
const DEFAULT_HOST_STALE_AFTER: Duration = Duration::from_secs(1);
const IDENTITY_RECHECK: Duration = Duration::from_millis(250);

pub(super) trait OutputTransport {
    fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError>;
    fn revalidate(&mut self) -> std::result::Result<(), ProbeError>;
    /// Cheap, nonblocking owner liveness beyond the periodic identity check.
    /// Wireless monitor failure is terminal even for unchanged/steady output.
    fn health(&mut self, _now: Instant) -> std::result::Result<(), ProbeError> {
        Ok(())
    }
    /// Close a transport's background read-only work before terminal zero.
    /// Existing wired transports do not have a separate watchdog.
    fn terminal_stop(&mut self) {}
    /// Read the final transport verdict only AFTER original-handle zero.
    /// Wired output has no asynchronous read-only workers to settle.
    #[cfg(feature = "receiver-runtime")]
    fn terminal_result(&mut self) -> std::result::Result<(), ProbeError> {
        Ok(())
    }

    fn write_grip(
        &mut self,
        level: GripLevel,
        now: Instant,
    ) -> std::result::Result<Instant, ProbeError>;
    /// Same final authorization interface for every owner. Implementations
    /// that perform a blocking identity check must invoke `authorize` after it.
    fn write_grip_authorized(
        &mut self,
        level: GripLevel,
        now: Instant,
        authorize: &mut dyn FnMut() -> bool,
    ) -> std::result::Result<Instant, ProbeError> {
        self.revalidate()?;
        if !level.is_zero() && !authorize() {
            return Err(error(
                "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                "final owner/host authorization was revoked before non-zero write",
            ));
        }
        self.write_grip(level, now)
    }
    fn emergency_zero(&mut self) -> std::result::Result<(), ProbeError>;
}

impl OutputTransport for DirectHidOwner {
    fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError> {
        DirectHidOwner::verify_info(self)
    }

    fn revalidate(&mut self) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::revalidate(self)
    }

    fn write_grip(
        &mut self,
        level: GripLevel,
        now: Instant,
    ) -> std::result::Result<Instant, ProbeError> {
        DirectHidOwner::write_grip(self, level)?;
        Ok(Instant::now().max(now)) // Pace from actual transfer completion, not scheduled start.
    }

    fn write_grip_authorized(
        &mut self,
        level: GripLevel,
        now: Instant,
        authorize: &mut dyn FnMut() -> bool,
    ) -> std::result::Result<Instant, ProbeError> {
        DirectHidOwner::write_grip_authorized(self, level, authorize)?;
        Ok(Instant::now().max(now))
    }

    fn emergency_zero(&mut self) -> std::result::Result<(), ProbeError> {
        DirectHidOwner::emergency_zero(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GripTarget {
    pub path: String,
    pub container_hex: String,
}

pub(super) trait GripOwnerFactory {
    type Owner: OutputTransport;
    fn open(&mut self, target: &GripTarget) -> std::result::Result<Self::Owner, ProbeError>;
}

/// Real factory for the V2 worker; using it requires the host to establish the
/// normal audio/parent/lease/name lifecycle and pass an allowing SessionGate.
pub(super) struct DirectGripOwnerFactory;

impl GripOwnerFactory for DirectGripOwnerFactory {
    type Owner = DirectHidOwner;

    fn open(&mut self, target: &GripTarget) -> std::result::Result<Self::Owner, ProbeError> {
        DirectHidOwner::acquire(&target.path, &target.container_hex)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SessionGate {
    pub audio_started: bool,
    pub grip_enabled: bool,
    pub source_pure: bool,
    pub session_name_valid: bool,
    pub parent_alive: bool,
    pub host_lease_valid: bool,
    pub endpoint_generation: u64,
}

impl SessionGate {
    pub(super) fn allows_grip(self) -> bool {
        self.audio_started
            && self.grip_enabled
            && !self.source_pure
            && self.session_name_valid
            && self.parent_alive
            && self.host_lease_valid
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GripSessionConfig {
    pub max_level: u8,
    pub min_write_gap: Duration,
    pub audio_stale_after: Duration,
    pub host_stale_after: Duration,
}

impl Default for GripSessionConfig {
    fn default() -> Self {
        Self {
            max_level: MAX_SESSION_LEVEL,
            min_write_gap: MIN_SESSION_GAP,
            audio_stale_after: DEFAULT_AUDIO_STALE_AFTER,
            host_stale_after: DEFAULT_HOST_STALE_AFTER,
        }
    }
}

impl GripSessionConfig {
    fn effective_max_level(self) -> u8 {
        self.max_level.min(MAX_SESSION_LEVEL)
    }

    fn effective_gap(self) -> Duration {
        self.min_write_gap.max(MIN_SESSION_GAP)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionState {
    Running,
    Stopped,
    Faulted,
}

/// Aggregate laboratory observations only; these never change pacing,
/// permissions, USB submission or cleanup behavior.
#[cfg(feature = "receiver-runtime")]
#[derive(Default)]
struct DispatchStats {
    paced_wait: u64,
    same_value: u64,
    deferred: u64,
    revoked: u64,
    nonzero_writes: u64,
    zero_writes: u64,
}
pub(super) struct DirectGripSession<O: OutputTransport> {
    owner: O,
    gate: SessionGate,
    config: GripSessionConfig,
    state: SessionState,
    info: DeviceInfo,
    desired: Option<GripLevel>,
    quantized_active: bool,
    quantized_waiting_zero: bool,
    last_write_at: Option<Instant>,
    last_validation_at: Instant,
    last_confirmed_output: GripLevel,
    successful_writes: u64,
    #[cfg(feature = "receiver-runtime")]
    dispatch_stats: DispatchStats,
    possible_dirty: bool,
    last_audio_at: Option<Instant>,
    last_host_at: Option<Instant>,
    fault: Option<ProbeError>,
    #[cfg(feature = "receiver-runtime")]
    terminal_checked: bool,
    #[cfg(feature = "receiver-runtime")]
    terminal_fault: Option<ProbeError>,
    zero_failure: Option<ProbeError>,
    zero_write_success: bool,
    zero_uncertain: bool,
}

impl<O: OutputTransport> DirectGripSession<O> {
    pub(super) fn start_with_factory<F: GripOwnerFactory<Owner = O>>(
        factory: &mut F,
        target: GripTarget,
        gate: SessionGate,
        config: GripSessionConfig,
        now: Instant,
    ) -> std::result::Result<Self, ProbeError> {
        if !gate.allows_grip() {
            return Err(error(
                "FLYDIGI_GRIP_SESSION_GATE",
                "pure/no-grip/stopped/parent-invalid host gate: owner was not opened",
            ));
        }
        let owner = factory.open(&target)?;
        Self::start_with_owner(owner, gate, config, now)
    }

    pub(super) fn start_with_owner(
        mut owner: O,
        gate: SessionGate,
        config: GripSessionConfig,
        now: Instant,
    ) -> std::result::Result<Self, ProbeError> {
        if !gate.allows_grip() {
            return Err(error(
                "FLYDIGI_GRIP_SESSION_GATE",
                "host gate does not allow a grip session",
            ));
        }
        // Exact typed INFO 0x01 and owner identity must succeed before this
        // session can expose any 0x12 write path.
        let info = owner.verify_info()?;
        // A probe may identify other legacy SKUs/versions, but production
        // continuous sessions are limited to the exact model/firmware whose
        // left/right output has been physically confirmed by the owner.
        if info.device_type != 128 || info.firmware != [7, 0, 4, 5] {
            return Err(error(
                "FLYDIGI_GRIP_SESSION_FIRMWARE",
                "continuous grip requires the exact APEX 5 type 128 firmware 7.0.4.5 and its independently verified transport",
            ));
        }
        Ok(Self {
            owner,
            gate,
            config,
            state: SessionState::Running,
            info,
            desired: None,
            quantized_active: false,
            quantized_waiting_zero: false,
            last_write_at: None,
            last_validation_at: now,
            last_confirmed_output: GripLevel::ZERO,
            successful_writes: 0,
            #[cfg(feature = "receiver-runtime")]
            dispatch_stats: DispatchStats::default(),
            possible_dirty: false,
            last_audio_at: None,
            last_host_at: Some(now),
            fault: None,
            #[cfg(feature = "receiver-runtime")]
            terminal_checked: false,
            #[cfg(feature = "receiver-runtime")]
            terminal_fault: None,
            zero_failure: None,
            zero_write_success: false,
            zero_uncertain: false,
        })
    }

    pub(super) fn state(&self) -> SessionState {
        self.state
    }

    pub(super) fn owner(&self) -> &O {
        &self.owner
    }

    pub(super) fn info(&self) -> DeviceInfo {
        self.info
    }

    pub(super) fn last_confirmed_output(&self) -> GripLevel {
        self.last_confirmed_output
    }
    pub(super) fn take_successful_writes(&mut self) -> u64 {
        std::mem::take(&mut self.successful_writes)
    }
    #[cfg(feature = "receiver-runtime")]
    pub(super) fn dispatch_diagnostic(&mut self) -> String {
        let d = std::mem::take(&mut self.dispatch_stats);
        format!(
            "paced_wait={} same_value={} vendor_deferred={} authorization_revoked={} nonzero_writes={} zero_writes={} last_nonzero={}",
            d.paced_wait,
            d.same_value,
            d.deferred,
            d.revoked,
            d.nonzero_writes,
            d.zero_writes,
            !self.last_confirmed_output.is_zero()
        )
    }

    pub(super) fn possible_dirty(&self) -> bool {
        self.possible_dirty
    }

    pub(super) fn zero_write_success(&self) -> bool {
        self.zero_write_success
    }

    pub(super) fn zero_uncertain(&self) -> bool {
        self.zero_uncertain
    }

    pub(super) fn zero_ack_confirmed(&self) -> bool {
        // This bounded path never reads/assumes a grip ACK or physical feel.
        false
    }

    pub(super) fn user_feel_verified(&self) -> bool {
        false
    }

    pub(super) fn fault(&self) -> Option<&ProbeError> {
        self.fault.as_ref()
    }

    #[cfg(feature = "receiver-runtime")]
    pub(super) fn terminal_fault(&self) -> Option<&ProbeError> {
        self.terminal_fault.as_ref()
    }

    pub(super) fn zero_failure(&self) -> Option<&ProbeError> {
        self.zero_failure.as_ref()
    }

    pub(super) fn host_heartbeat(&mut self, now: Instant) {
        self.last_host_at = Some(now);
    }

    pub(super) fn update_gate(&mut self, now: Instant, gate: SessionGate) {
        let endpoint_changed = gate.endpoint_generation != self.gate.endpoint_generation;
        self.gate = gate;
        if self.state == SessionState::Running && (endpoint_changed || !gate.allows_grip()) {
            self.stop(now);
        }
    }

    /// Feed the latest audio-derived grip value. `fresh` must reflect a new
    /// host/audio update, not a repeated stale value. Values are high-byte
    /// mapped and hard-capped; there is no automatic gain multiplication.
    pub(super) fn on_audio(&mut self, now: Instant, left: u16, right: u16, fresh: bool) {
        if self.state != SessionState::Running {
            return;
        }
        if !self.gate.allows_grip() {
            self.stop(now);
            return;
        }
        if !fresh {
            // A missing capture packet is not fresh audio. Do not extend the
            // watchdog or terminate a healthy owner; a sustained gap zeros it.
            self.tick(now);
            return;
        }
        self.quantized_active = false;
        self.quantized_waiting_zero = false;
        self.last_audio_at = Some(now);
        let max = self.config.effective_max_level();
        self.desired = Some(GripLevel::new(
            soft_knee_level(left, max),
            soft_knee_level(right, max),
        ));
        self.tick(now);
    }

    /// Invalidate old DSP/format/style data. A nonzero previous output is
    /// cleared at the normal protected output opportunity before rearming.
    /// No fresh-audio clock is advanced and no new physical owner is opened.
    pub(super) fn invalidate_quantized(&mut self, now: Instant) {
        if self.state != SessionState::Running {
            return;
        }
        self.quantized_active = true;
        self.quantized_waiting_zero = self.possible_dirty || !self.last_confirmed_output.is_zero();
        self.desired = self.quantized_waiting_zero.then_some(GripLevel::ZERO);
        self.tick(now);
    }

    /// The new layered DSP owns its ten-bin peak history; this session owns
    /// the single write slot, final cap, owner/lease/zero and completion-paced
    /// 50ms gate. True means consume/discard the software peak exactly once
    /// (including when the desired value is already confirmed).
    pub(super) fn on_quantized(&mut self, now: Instant, left: u8, right: u8, fresh: bool) -> bool {
        let mut authorize = || true;
        self.on_quantized_authorized(now, left, right, fresh, &mut authorize)
    }

    /// Quantized input with a final authorization callback invoked by the
    /// owner after its last blocking revalidation and before a non-zero write.
    pub(super) fn on_quantized_authorized(
        &mut self,
        now: Instant,
        left: u8,
        right: u8,
        fresh: bool,
        authorize: &mut dyn FnMut() -> bool,
    ) -> bool {
        if self.state != SessionState::Running {
            return false;
        }
        if !self.gate.allows_grip() {
            self.stop(now);
            return false;
        }
        self.quantized_active = true;
        if fresh {
            self.last_audio_at = Some(now);
        }
        let barrier = self.quantized_waiting_zero;
        if barrier {
            self.desired = Some(GripLevel::ZERO);
        } else if fresh || self.desired.is_some() {
            // A pending one-shot is recomputed against its actual age even
            // when no new audio arrived; no new slot is created by a gap.
            let cap = self.config.effective_max_level();
            self.desired = Some(GripLevel::new(left.min(cap), right.min(cap)));
        }
        // One already-pending fresh window may be completed; no newest
        // sample means no replacement, no replay, and no lease renewal.
        let pending = self.desired.is_some();
        self.tick_authorized(now, authorize);
        barrier || pending && self.desired.is_none()
    }

    /// Periodic worker tick. Stable audio keeps the watchdog alive through
    /// `last_audio_at`/`last_host_at`; last-sent age never by itself turns off
    /// a healthy continuous session. A missing fresh audio/host heartbeat does.
    pub(super) fn tick(&mut self, now: Instant) {
        let mut authorize = || true;
        self.tick_authorized(now, &mut authorize);
    }

    pub(super) fn tick_authorized(&mut self, now: Instant, authorize: &mut dyn FnMut() -> bool) {
        if self.state != SessionState::Running {
            return;
        }
        if !self.gate.allows_grip() {
            self.stop(now);
            return;
        }
        if self.last_host_at.is_some_and(|at| {
            now.saturating_duration_since(at)
                >= self.config.host_stale_after.min(DEFAULT_HOST_STALE_AFTER)
        }) {
            self.stop(now);
            return;
        }
        if self.last_audio_at.is_some_and(|at| {
            now.saturating_duration_since(at)
                >= self.config.audio_stale_after.min(DEFAULT_AUDIO_STALE_AFTER)
        }) {
            // Silence/paused capture is not a new physical owner. Clear once
            // and wait for fresh audio on the original still-verified handle.
            self.last_audio_at = None;
            self.desired = None;
            self.neutralize(now);
        }
        if self.state != SessionState::Running {
            return;
        }
        if let Err(failure) = self.owner.health(now) {
            self.fault_and_zero(failure);
            return;
        }
        if now.saturating_duration_since(self.last_validation_at) >= IDENTITY_RECHECK {
            if let Err(failure) = self.owner.revalidate() {
                self.fault_and_zero(failure);
                return;
            }
            self.last_validation_at = now;
        }
        if self.quantized_active
            && self
                .last_audio_at
                .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_millis(50))
        {
            // Missing packets must never resurrect a stale peak or bed. A
            // dirty output is cleared through the same completion-paced slot.
            self.desired = (self.possible_dirty || !self.last_confirmed_output.is_zero())
                .then_some(GripLevel::ZERO);
        }
        let Some(desired) = self.desired else {
            return;
        };
        if self
            .last_write_at
            .is_some_and(|at| now.saturating_duration_since(at) < self.config.effective_gap())
        {
            // Latest desired remains single-slot; there is no backlog.
            #[cfg(feature = "receiver-runtime")]
            {
                self.dispatch_stats.paced_wait += 1;
            }
            return;
        }
        if desired == self.last_confirmed_output {
            #[cfg(feature = "receiver-runtime")]
            {
                self.dispatch_stats.same_value += 1;
            }
            self.desired = None;
            if desired.is_zero() {
                self.quantized_waiting_zero = false;
            }
            return;
        }
        // The owner checks identity immediately before the final authorization.
        // A second full PnP scan here adds latency without another guarantee.
        self.last_validation_at = now;
        let nonzero = !desired.is_zero();
        let previously_dirty = self.possible_dirty;
        let previous_zero_success = self.zero_write_success;
        // The final callback runs after the owner's identity revalidation.
        // Mark possible output before the physical write, but never mark an
        // identity denial before any write as dirty. This also preserves the
        // old clean-owner no-output/zero behavior without duplicate PnP scans.
        let dirty = &mut self.possible_dirty;
        let zero_success = &mut self.zero_write_success;
        let mut before_submit = || {
            if !authorize() {
                return false;
            }
            if nonzero {
                *dirty = true;
                *zero_success = false;
            }
            true
        };
        let result = self
            .owner
            .write_grip_authorized(desired, now, &mut before_submit);
        match result {
            Ok(completed) => {
                #[cfg(feature = "receiver-runtime")]
                {
                    if desired.is_zero() {
                        self.dispatch_stats.zero_writes += 1;
                    } else {
                        self.dispatch_stats.nonzero_writes += 1;
                    }
                }
                self.successful_writes = self.successful_writes.saturating_add(1);
                self.last_write_at = Some(completed.max(now));
                self.last_confirmed_output = desired;
                if desired.is_zero() {
                    self.possible_dirty = false;
                    self.zero_write_success = true;
                    self.zero_uncertain = false;
                } else {
                    self.possible_dirty = true;
                }
                self.desired = None;
                if desired.is_zero() {
                    self.quantized_waiting_zero = false;
                }
            }
            Err(failure) if nonzero && failure.code() == "FLYDIGI_GRIP_WRITE_DEFERRED" => {
                #[cfg(feature = "receiver-runtime")]
                {
                    self.dispatch_stats.deferred += 1;
                }
                // The asynchronous device query holds the transport briefly.
                // This result certifies neither callback nor motor write was
                // attempted. Keep exactly the latest desired slot, and the
                // next tick must still prove fresh source/host authorization.
                self.possible_dirty = previously_dirty;
                self.zero_write_success = previous_zero_success;
            }
            Err(failure) if failure.code() == "FLYDIGI_GRIP_AUTHORIZATION_REVOKED" => {
                #[cfg(feature = "receiver-runtime")]
                {
                    self.dispatch_stats.revoked += 1;
                }
                // A revoked authorization guarantees no attempted new write.
                // Only clear previously-owned output. A concurrent settings
                // write is not a hardware fault; discard the old pending
                // value and let the worker re-evaluate all gates next loop.
                self.possible_dirty = previously_dirty;
                self.zero_write_success = previous_zero_success;
                self.desired = None;
                self.last_audio_at = None;
                self.neutralize(Instant::now().max(now));
            }
            Err(failure) => self.fault_and_zero(failure),
        }
    }

    /// Explicit stop: zero immediately if the session is possibly dirty or
    /// last-confirmed non-zero. Normal zero uses revalidation; if that fails,
    /// exactly one emergency zero is attempted on the already-owned handle.
    /// No path is reopened and no other device is selected.
    pub(super) fn stop(&mut self, now: Instant) {
        if self.state == SessionState::Running {
            // Revocation and the original-handle zero ALWAYS precede the
            // terminal observer verdict, even if a watchdog is outstanding.
            self.owner.terminal_stop();
            self.desired = None;
            self.quantized_waiting_zero = false;
            self.neutralize(now);
            if self.state == SessionState::Running {
                self.state = SessionState::Stopped;
            }
        }
        #[cfg(feature = "receiver-runtime")]
        if !self.terminal_checked {
            self.terminal_checked = true;
            if let Err(e) = self.owner.terminal_result() {
                // Preserve an independently observed monitor fault even if
                // an output/zero failure already gave the primary fault.
                self.terminal_fault = Some(e.clone());
                self.fault.get_or_insert(e);
                self.state = SessionState::Faulted;
            }
        }
    }

    // Silence or stop: clear only if this owner may have driven motors.
    fn neutralize(&mut self, now: Instant) {
        self.quantized_waiting_zero = false;
        if !self.possible_dirty && self.last_confirmed_output.is_zero() {
            return;
        }
        let result = match self.owner.write_grip(GripLevel::ZERO, now) {
            Err(failure) if failure.code() == "FLYDIGI_GRIP_IDENTITY_PREREJECT" => {
                self.owner.emergency_zero().map(|_| Instant::now().max(now))
            }
            other => other,
        };
        match result {
            Ok(completed) => {
                #[cfg(feature = "receiver-runtime")]
                {
                    self.dispatch_stats.zero_writes += 1;
                }
                self.successful_writes = self.successful_writes.saturating_add(1);
                self.last_write_at = Some(completed.max(now));
                self.last_confirmed_output = GripLevel::ZERO;
                self.possible_dirty = false;
                self.zero_write_success = true;
                self.zero_uncertain = false;
            }
            Err(failure) => {
                self.possible_dirty = true;
                self.zero_write_success = false;
                self.zero_uncertain = true;
                self.owner.terminal_stop();
                self.zero_failure = Some(failure.clone());
                self.fault = Some(failure);
                self.state = SessionState::Faulted;
            }
        }
    }

    fn fault_and_zero(&mut self, failure: ProbeError) {
        self.owner.terminal_stop();
        self.desired = None;
        self.quantized_waiting_zero = false;
        self.fault = Some(failure);
        let needs_zero = self.possible_dirty || !self.last_confirmed_output.is_zero();
        self.state = SessionState::Faulted;
        if !needs_zero {
            self.zero_uncertain = false;
            return;
        }
        // Exactly one emergency zero on the original handle. Do not retry and
        // do not fall back to another path or handle.
        match self.owner.emergency_zero() {
            Ok(()) => {
                #[cfg(feature = "receiver-runtime")]
                {
                    self.dispatch_stats.zero_writes += 1;
                }
                self.last_confirmed_output = GripLevel::ZERO;
                self.possible_dirty = false;
                self.zero_write_success = true;
                self.zero_uncertain = false;
            }
            Err(zero_failure) => {
                self.possible_dirty = true;
                self.zero_write_success = false;
                self.zero_uncertain = true;
                self.zero_failure = Some(zero_failure);
            }
        }
    }
}

impl<O: OutputTransport> Drop for DirectGripSession<O> {
    fn drop(&mut self) {
        // Explicit stop is primary. A forgotten/early-returning live session
        // gets exactly one original-handle zero attempt, never a rebind/retry.
        if self.state == SessionState::Running && self.possible_dirty {
            self.owner.terminal_stop();
            self.state = SessionState::Faulted;
            if self.owner.emergency_zero().is_err() {
                eprintln!(
                    "FLYDIGI_GRIP_DROP_ZERO_UNCONFIRMED: disconnect or power off the original controller"
                );
            }
        }
    }
}

fn error(code: &'static str, detail: impl Into<String>) -> ProbeError {
    super::direct_vendor::session_error(code, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::direct_vendor::session_error;

    fn valid_info() -> DeviceInfo {
        DeviceInfo {
            device_type: 128,
            model: "Apex 5",
            firmware: [7, 0, 4, 5],
        }
    }

    fn target() -> GripTarget {
        GripTarget {
            path: r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#test".into(),
            container_hex: "11".repeat(16),
        }
    }

    fn gate() -> SessionGate {
        SessionGate {
            audio_started: true,
            grip_enabled: true,
            source_pure: false,
            session_name_valid: true,
            parent_alive: true,
            host_lease_valid: true,
            endpoint_generation: 7,
        }
    }

    #[derive(Clone)]
    struct FakeOwner {
        info: std::result::Result<DeviceInfo, ProbeError>,
        verify_calls: usize,
        revalidate_calls: usize,
        fail_revalidate_at: Option<usize>,
        writes: Vec<GripLevel>,
        fail_write_at: Option<usize>,
        emergency_calls: usize,
        fail_emergency: bool,
        transfer_time: Duration,
        emergency_seen: std::rc::Rc<std::cell::Cell<usize>>,
        revoke_after_revalidate: bool,
        revoked: std::rc::Rc<std::cell::Cell<bool>>,
        prereject_zero: bool,
    }

    impl FakeOwner {
        fn new() -> Self {
            Self {
                info: Ok(valid_info()),
                verify_calls: 0,
                revalidate_calls: 0,
                fail_revalidate_at: None,
                writes: Vec::new(),
                fail_write_at: None,
                emergency_calls: 0,
                fail_emergency: false,
                transfer_time: Duration::ZERO,
                emergency_seen: Default::default(),
                revoke_after_revalidate: false,
                revoked: Default::default(),
                prereject_zero: false,
            }
        }
    }

    impl OutputTransport for FakeOwner {
        fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError> {
            self.verify_calls += 1;
            self.info.clone()
        }

        fn revalidate(&mut self) -> std::result::Result<(), ProbeError> {
            self.revalidate_calls += 1;
            if self.fail_revalidate_at == Some(self.revalidate_calls) {
                Err(session_error("MOCK_IDENTITY", "owner identity changed"))
            } else {
                if self.revoke_after_revalidate {
                    self.revoked.set(true);
                }
                Ok(())
            }
        }

        fn write_grip(
            &mut self,
            level: GripLevel,
            now: Instant,
        ) -> std::result::Result<Instant, ProbeError> {
            if level.is_zero() && (self.prereject_zero || self.revalidate().is_err()) {
                return Err(session_error(
                    "FLYDIGI_GRIP_IDENTITY_PREREJECT",
                    "zero identity denied before submission",
                ));
            }
            self.writes.push(level);
            if self.fail_write_at == Some(self.writes.len()) {
                Err(session_error(
                    "MOCK_WRITE",
                    "write timed out after possible output",
                ))
            } else {
                Ok(now + self.transfer_time)
            }
        }

        fn emergency_zero(&mut self) -> std::result::Result<(), ProbeError> {
            self.emergency_calls += 1;
            self.emergency_seen.set(self.emergency_seen.get() + 1);
            if self.fail_emergency {
                Err(session_error("MOCK_ZERO", "zero failed on original handle"))
            } else {
                self.writes.push(GripLevel::ZERO);
                Ok(())
            }
        }
    }

    struct FakeFactory {
        owner: Option<FakeOwner>,
        calls: usize,
    }

    impl FakeFactory {
        fn new(owner: FakeOwner) -> Self {
            Self {
                owner: Some(owner),
                calls: 0,
            }
        }
    }

    impl GripOwnerFactory for FakeFactory {
        type Owner = FakeOwner;

        fn open(&mut self, _target: &GripTarget) -> std::result::Result<FakeOwner, ProbeError> {
            self.calls += 1;
            self.owner
                .take()
                .ok_or_else(|| session_error("MOCK_OPEN", "no owner available"))
        }
    }

    fn start(
        owner: FakeOwner,
        gate: SessionGate,
        config: GripSessionConfig,
        now: Instant,
    ) -> (DirectGripSession<FakeOwner>, FakeFactory) {
        let mut factory = FakeFactory::new(owner);
        let session =
            DirectGripSession::start_with_factory(&mut factory, target(), gate, config, now)
                .unwrap();
        (session, factory)
    }

    #[test]
    fn gate_refuses_owner_open_and_verify_when_pure_no_grip_stopped_or_parent_invalid() {
        let mut cases = Vec::new();
        for mutate in [
            (|g: &mut SessionGate| g.audio_started = false) as fn(&mut SessionGate),
            |g| g.grip_enabled = false,
            |g| g.source_pure = true,
            |g| g.session_name_valid = false,
            |g| g.parent_alive = false,
            |g| g.host_lease_valid = false,
        ] {
            let mut g = gate();
            mutate(&mut g);
            cases.push(g);
        }
        for g in cases {
            let mut factory = FakeFactory::new(FakeOwner::new());
            let result = DirectGripSession::start_with_factory(
                &mut factory,
                target(),
                g,
                GripSessionConfig::default(),
                Instant::now(),
            );
            assert_eq!(result.err().unwrap().code(), "FLYDIGI_GRIP_SESSION_GATE");
            assert_eq!(factory.calls, 0, "no real owner may be opened before gate");
        }
        let owner = FakeOwner::new();
        let mut g = gate();
        g.source_pure = true;
        let result = DirectGripSession::start_with_owner(
            owner.clone(),
            g,
            GripSessionConfig::default(),
            Instant::now(),
        );
        assert!(result.is_err());
        assert_eq!(owner.verify_calls, 0);
    }

    #[test]
    fn start_requires_verified_info_and_sends_no_grip_before_audio() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.info = Err(session_error(
            "FLYDIGI_GRIP_INFO_FIRMWARE",
            "unsupported firmware",
        ));
        let mut factory = FakeFactory::new(owner);
        let result = DirectGripSession::start_with_factory(
            &mut factory,
            target(),
            gate(),
            GripSessionConfig::default(),
            now,
        );
        assert_eq!(result.err().unwrap().code(), "FLYDIGI_GRIP_INFO_FIRMWARE");
        assert_eq!(factory.calls, 1);
        assert!(factory.owner.is_none());
        // The failed owner was dropped by start; no session/0x12 exists.
        let (session, factory) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(session.info().firmware_text(), "7.0.4.5");
        assert_eq!(session.owner().verify_calls, 1);
        assert!(session.owner().writes.is_empty());
        assert_eq!(factory.calls, 1);
    }

    #[test]
    fn continuous_requires_exact_hardware_validated_model_and_firmware() {
        for (sku, fw) in [
            (129, [7, 0, 4, 5]),
            (128, [7, 0, 4, 6]),
            (128, [9, 0, 7, 6]),
        ] {
            let mut owner = FakeOwner::new();
            owner.info = Ok(DeviceInfo {
                device_type: sku,
                model: "Apex 5",
                firmware: fw,
            });
            let mut factory = FakeFactory::new(owner);
            let session = DirectGripSession::start_with_factory(
                &mut factory,
                target(),
                gate(),
                GripSessionConfig::default(),
                Instant::now(),
            );
            assert_eq!(
                session.err().unwrap().code(),
                "FLYDIGI_GRIP_SESSION_FIRMWARE"
            );
        }
    }

    #[test]
    fn audio_is_high_byte_mapped_hard_capped_20hz_and_only_latest_value_is_sent() {
        let now = Instant::now();
        let config = GripSessionConfig {
            max_level: 255,
            min_write_gap: Duration::from_millis(1),
            ..GripSessionConfig::default()
        };
        assert_eq!(config.effective_max_level(), 64);
        assert_eq!(config.effective_gap(), MIN_SESSION_GAP);
        let (mut session, _) = start(FakeOwner::new(), gate(), config, now);
        session.host_heartbeat(now);
        session.on_audio(now, 0xffff, 0x8000, true);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(64, 59)],
            "soft-knee mapping within 64/255 hard cap"
        );
        // Two newer values inside the 50ms window are not queued.
        session.on_audio(now + Duration::from_millis(10), 0x4000, 0, true);
        session.on_audio(now + Duration::from_millis(20), 0, 0x4000, true);
        assert_eq!(session.owner().writes.len(), 1);
        session.tick(now + Duration::from_millis(49));
        assert_eq!(session.owner().writes.len(), 1);
        session.tick(now + Duration::from_millis(50));
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(64, 59), GripLevel::new(0, 44)],
            "only the latest value is emitted, not the intermediate nonzero left"
        );
        // Duplicate latest value is merged, not resent.
        session.on_audio(now + Duration::from_millis(60), 0, 0x4000, true);
        session.tick(now + Duration::from_millis(100));
        session.tick(now + Duration::from_millis(200));
        assert_eq!(session.owner().writes.len(), 2);
        assert!(session.last_confirmed_output() == GripLevel::new(0, 44));
    }

    #[test]
    fn stable_audio_is_not_turned_off_by_last_sent_age_but_stale_audio_is() {
        let now = Instant::now();
        let (mut session, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        for ms in [0u64, 100, 200, 300, 400] {
            let at = now + Duration::from_millis(ms);
            session.host_heartbeat(at);
            session.on_audio(at, 0x4000, 0, true);
            session.tick(at);
        }
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0)],
            "stable duplicate audio must not produce periodic zeros"
        );
        session.tick(now + Duration::from_millis(700));
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0), GripLevel::ZERO]
        );
        assert!(!session.possible_dirty());
        assert!(session.zero_write_success());
        assert!(!session.zero_uncertain());
        assert!(!session.zero_ack_confirmed());
        assert!(!session.user_feel_verified());
        session.on_audio(now + Duration::from_millis(800), 0x4000, 0, true);
        assert_eq!(session.state(), SessionState::Running);
        assert!(
            !session.zero_write_success(),
            "new nonzero invalidates past zero status"
        );
        assert_eq!(session.owner().writes.last(), Some(&GripLevel::new(44, 0)));
    }

    #[test]
    fn stop_prioritizes_zero_and_is_idempotent_without_duplicate_writes() {
        let now = Instant::now();
        let (mut session, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        session.stop(now + Duration::from_millis(10));
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0), GripLevel::ZERO]
        );
        assert_eq!(session.state(), SessionState::Stopped);
        assert!(session.zero_write_success());
        assert!(!session.possible_dirty());
        session.stop(now + Duration::from_millis(20));
        session.tick(now + Duration::from_millis(30));
        assert_eq!(session.owner().writes.len(), 2);
        // A session that never wrote non-zero must not send a gratuitous zero.
        let (mut idle, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        idle.stop(now);
        assert!(idle.owner().writes.is_empty());
        assert_eq!(idle.state(), SessionState::Stopped);
    }

    #[test]
    fn non_zero_write_failure_marks_dirty_and_attempts_one_emergency_zero_then_faults() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.fail_write_at = Some(1);
        let (mut session, _) = start(owner, gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        assert_eq!(session.state(), SessionState::Faulted);
        assert_eq!(session.owner().emergency_calls, 1);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0), GripLevel::ZERO]
        );
        assert!(!session.possible_dirty());
        assert!(session.zero_write_success());
        assert!(!session.zero_uncertain());
        assert!(!session.zero_ack_confirmed());
        assert_eq!(session.fault().unwrap().code(), "MOCK_WRITE");
        session.on_audio(now + Duration::from_millis(100), 0, 0x4000, true);
        session.tick(now + Duration::from_millis(200));
        session.stop(now + Duration::from_millis(300));
        assert_eq!(session.owner().writes.len(), 2);
        assert_eq!(session.owner().emergency_calls, 1);
    }

    #[test]
    fn emergency_zero_failure_is_terminal_uncertain_and_never_retried() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.fail_write_at = Some(1);
        owner.fail_emergency = true;
        let (mut session, _) = start(owner, gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        assert_eq!(session.state(), SessionState::Faulted);
        assert!(session.possible_dirty());
        assert!(session.zero_uncertain());
        assert!(!session.zero_write_success());
        assert_eq!(session.owner().emergency_calls, 1);
        assert_eq!(session.fault().unwrap().code(), "MOCK_WRITE");
        assert_eq!(session.zero_failure().unwrap().code(), "MOCK_ZERO");
        session.stop(now + Duration::from_millis(100));
        session.tick(now + Duration::from_millis(200));
        assert_eq!(session.owner().emergency_calls, 1);
        assert_eq!(session.owner().writes.len(), 1);
    }

    #[test]
    fn identity_change_before_write_only_zeroes_if_dirty_and_never_reopens() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.fail_revalidate_at = Some(2);
        let (mut session, factory) = start(owner, gate(), GripSessionConfig::default(), now);
        session.host_heartbeat(now);
        session.on_audio(now, 0x4000, 0, true);
        assert_eq!(session.owner().writes, vec![GripLevel::new(44, 0)]);
        session.on_audio(now + Duration::from_millis(60), 0, 0x4000, true);
        assert_eq!(session.state(), SessionState::Faulted);
        assert_eq!(session.owner().emergency_calls, 1);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0), GripLevel::ZERO]
        );
        assert_eq!(session.fault().unwrap().code(), "MOCK_IDENTITY");
        assert_eq!(factory.calls, 1, "core never opens a replacement owner");
        session.tick(now + Duration::from_millis(120));
        assert_eq!(session.owner().emergency_calls, 1);
        // Identity failure before any non-zero write must not send a zero.
        let mut fresh = FakeOwner::new();
        fresh.fail_revalidate_at = Some(1);
        let (mut session, factory) = start(fresh, gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        assert_eq!(session.state(), SessionState::Faulted);
        assert!(session.owner().writes.is_empty());
        assert_eq!(session.owner().emergency_calls, 0);
        assert_eq!(factory.calls, 1);
    }

    #[test]
    fn disconnect_zero_failure_is_uncertain_and_does_not_retry() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.fail_revalidate_at = Some(2);
        owner.fail_emergency = true;
        let (mut session, factory) = start(owner, gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        session.stop(now + Duration::from_millis(100));
        assert_eq!(session.state(), SessionState::Faulted);
        assert!(session.possible_dirty());
        assert!(session.zero_uncertain());
        assert!(!session.zero_write_success());
        assert_eq!(session.owner().emergency_calls, 1);
        assert_eq!(session.owner().writes.len(), 1);
        assert_eq!(factory.calls, 1);
        session.stop(now + Duration::from_millis(200));
        session.tick(now + Duration::from_millis(300));
        assert_eq!(session.owner().emergency_calls, 1);
    }

    #[test]
    fn gate_pure_disabled_parent_host_endpoint_and_stale_audio_stop_with_zero() {
        let now = Instant::now();
        let cases = [
            (|g: &mut SessionGate| g.audio_started = false) as fn(&mut SessionGate),
            |g| g.grip_enabled = false,
            |g| g.source_pure = true,
            |g| g.parent_alive = false,
            |g| g.host_lease_valid = false,
            |g| g.endpoint_generation += 1,
        ];
        for mutate in cases {
            let (mut session, _) =
                start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
            session.host_heartbeat(now);
            session.on_audio(now, 0x4000, 0, true);
            let mut next_gate = gate();
            mutate(&mut next_gate);
            session.update_gate(now + Duration::from_millis(60), next_gate);
            assert_eq!(session.state(), SessionState::Stopped);
            assert_eq!(
                session.owner().writes,
                vec![GripLevel::new(44, 0), GripLevel::ZERO]
            );
        }
        // A single missing capture packet is normal; sustained gap clears once.
        let (mut session, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        session.on_audio(now + Duration::from_millis(60), 0, 0, false);
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(session.owner().writes.len(), 1);
        session.tick(now + Duration::from_millis(250));
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0), GripLevel::ZERO]
        );
        // Host freshness watchdog also stops and zeroes.
        let (mut session, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        session.host_heartbeat(now);
        session.on_audio(now, 0x4000, 0, true);
        session.tick(now + Duration::from_millis(1001));
        assert_eq!(session.state(), SessionState::Stopped);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0), GripLevel::ZERO]
        );
    }
    #[test]
    fn stable_nonzero_rechecks_identity_and_does_not_rebind() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.fail_revalidate_at = Some(2);
        let (mut session, factory) = start(owner, gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        session.host_heartbeat(now + Duration::from_millis(250));
        session.on_audio(now + Duration::from_millis(250), 0x4000, 0, true);
        assert_eq!(session.state(), SessionState::Faulted);
        assert_eq!(session.owner().emergency_calls, 1);
        assert_eq!(factory.calls, 1);
    }
    #[test]
    fn write_pacing_starts_at_completion_and_live_drop_zeros_once() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.transfer_time = Duration::from_millis(30);
        let emergency = owner.emergency_seen.clone();
        let (mut session, _) = start(owner, gate(), GripSessionConfig::default(), now);
        session.on_audio(now, 0x4000, 0, true);
        session.on_audio(now + Duration::from_millis(50), 0, 0x4000, true);
        assert_eq!(session.owner().writes.len(), 1);
        session.tick(now + Duration::from_millis(80));
        assert_eq!(session.owner().writes.len(), 2);
        drop(session);
        assert_eq!(emergency.get(), 1);
    }

    #[test]
    fn quantized_window_consumes_once_on_write_or_duplicate_and_expired_input_clears() {
        let now = Instant::now();
        let (mut session, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        assert!(session.on_quantized(now, 250, 0, true));
        assert_eq!(session.owner().writes, vec![GripLevel::new(64, 0)]);
        assert!(!session.on_quantized(now + Duration::from_millis(20), 0, 23, true));
        assert!(session.on_quantized(now + Duration::from_millis(55), 0, 17, false));
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(64, 0), GripLevel::new(0, 17)]
        );
        // No fresh packets cannot create or replay a new slot. After the
        // 50ms input budget, a pending nonzero is replaced by paced zero.
        session.on_quantized(now + Duration::from_millis(70), 0, 99, false);
        session.on_quantized(now + Duration::from_millis(105), 0, 99, false);
        assert_eq!(session.owner().writes.last(), Some(&GripLevel::ZERO));
        assert_eq!(session.owner().writes.len(), 3);
        assert!(session.on_quantized(now + Duration::from_millis(155), 0, 0, true));
        assert_eq!(
            session.owner().writes.len(),
            3,
            "confirmed duplicate consumes without a write"
        );
        session.on_quantized(now + Duration::from_millis(156), 40, 0, true);
        assert_eq!(session.owner().writes.last(), Some(&GripLevel::new(40, 0)));
        session.stop(now + Duration::from_millis(157));
        assert_eq!(session.owner().writes.last(), Some(&GripLevel::ZERO));
        assert_eq!(session.state(), SessionState::Stopped);
    }

    #[test]
    fn quantized_config_barrier_drops_prechange_peak_and_rearms_only_after_zero() {
        let now = Instant::now();
        let (mut session, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        assert!(session.on_quantized(now, 48, 0, true));
        session.invalidate_quantized(now + Duration::from_millis(10));
        assert!(session.on_quantized(now + Duration::from_millis(25), 60, 11, true));
        assert_eq!(session.owner().writes, [GripLevel::new(48, 0)]);
        assert!(session.on_quantized(now + Duration::from_millis(50), 60, 11, true));
        assert_eq!(
            session.owner().writes,
            [GripLevel::new(48, 0), GripLevel::ZERO]
        );
        assert!(!session.on_quantized(now + Duration::from_millis(60), 3, 9, true));
        assert!(session.on_quantized(now + Duration::from_millis(100), 2, 10, true));
        assert_eq!(session.owner().writes.last(), Some(&GripLevel::new(2, 10)));
        assert!(!session.owner().writes.contains(&GripLevel::new(60, 11)));
    }

    #[test]
    fn real_grip_dsp_iir_maintains_frequency_weighted_envelopes_at_zero_db() {
        use crate::{dsp::GripDsp, protocol::GripChannel};
        use std::f32::consts::TAU;
        let tuning = [GripChannel::default(); 2];
        let measure = |hz: f32, db: f32| {
            let mut dsp = GripDsp::new(48_000);
            let gain = 10f32.powf(db / 20.);
            let mut old = Vec::new();
            let mut mapped = Vec::new();
            for n in 0..96_000 {
                let x = 0.5 * (TAU * hz * n as f32 / 48_000.).sin();
                dsp.push([x, 0.], gain);
                if n >= 24_000 && n % 2400 == 0 {
                    let [left, right] = dsp.output(tuning);
                    assert_eq!(right, 0, "silent right must not receive left envelope");
                    old.push((left >> 8).min(64) as u8);
                    mapped.push(soft_knee_level(left, 64));
                }
            }
            let mean = |x: &[u8]| x.iter().map(|v| f32::from(*v)).sum::<f32>() / x.len() as f32;
            let clips = |x: &[u8]| x.iter().filter(|v| **v == 64).count() as f32 / x.len() as f32;
            let res = (mean(&old), mean(&mapped), clips(&old), clips(&mapped));
            println!(
                "IIR {hz}Hz {db}dB old_mean={:.2} new_mean={:.2} old_clip={:.3} new_clip={:.3} new_range={:?}..{:?}",
                res.0,
                res.1,
                res.2,
                res.3,
                mapped.iter().min(),
                mapped.iter().max()
            );
            for _ in 0..5760 {
                dsp.push([0., 0.], gain);
            }
            assert_eq!(dsp.output(tuning), [0, 0]);
            res
        };
        let zero = [40., 100., 250.].map(|hz| measure(hz, 0.));
        let lower = [40., 100., 250.].map(|hz| measure(hz, -6.));
        assert!(zero.iter().all(|v| v.2 > 0.8 && v.3 == 0. && v.1 > 20.));
        assert!(zero[1].1 > zero[0].1 && zero[1].1 > zero[2].1);
        assert!(zero[0].1 > zero[2].1);
        assert!(
            lower
                .iter()
                .zip(zero)
                .all(|(low, high)| low.1 < high.1 && low.3 == 0.)
        );
        // Reversing stereo must remain independent and exact zero at idle.
        let mut dsp = GripDsp::new(48_000);
        for n in 0..24_000 {
            dsp.push([0., 0.5 * (TAU * 100. * n as f32 / 48_000.).sin()], 1.);
        }
        let [left, right] = dsp.output(tuning);
        assert_eq!(soft_knee_level(left, 64), 0);
        assert!(soft_knee_level(right, 64) > 20);
    }

    #[test]
    fn soft_knee_is_monotone_full_range_and_preserves_low_level_differences() {
        let knots = [
            (0, 0),
            (16 * 257, 16),
            (32 * 257, 28),
            (64 * 257, 44),
            (96 * 257, 54),
            (128 * 257, 59),
            (192 * 257, 62),
            (255 * 257, 64),
        ];
        for (input, expected) in knots {
            assert_eq!(soft_knee_level(input, 64), expected, "knot {input}");
        }
        let mut previous = 0u8;
        let mut at_cap = 0usize;
        for value in 0..=u16::MAX {
            let output = soft_knee_level(value, 64);
            assert!(output >= previous && output <= 64);
            previous = output;
            if output == 64 {
                at_cap += 1;
            }
        }
        assert_eq!(
            at_cap, 4048,
            "soft knee saturates only the top ~6.2% of u16 inputs"
        );
        let zero_db =
            [70.2f32, 78.0, 66.0].map(|mean| soft_knee_level((mean * 257.0).round() as u16, 64));
        let minus_six =
            [46.8f32, 55.0, 43.0].map(|mean| soft_knee_level((mean * 257.0).round() as u16, 64));
        assert!(zero_db.iter().any(|v| *v != zero_db[0]));
        assert!(minus_six.iter().all(|v| *v < 64));
        assert!(minus_six.iter().any(|v| *v != minus_six[0]));
        for cap in [0u8, 1, 8, 32, 63, 64] {
            assert_eq!(soft_knee_level(u16::MAX, cap), cap);
            for value in [0u16, 100, 4112, 16448, 65535] {
                assert!(soft_knee_level(value, cap) <= cap);
            }
        }
    }

    #[test]
    fn final_authorization_revoked_after_owner_revalidate_prevents_nonzero_write() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.revoke_after_revalidate = true;
        let revoked = owner.revoked.clone();
        let (mut session, _) = start(owner, gate(), GripSessionConfig::default(), now);
        session.host_heartbeat(now);
        let mut authorize = || !revoked.get();
        let _ = session.on_quantized_authorized(now, 40, 0, true, &mut authorize);
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(session.owner().emergency_calls, 0);
        assert!(
            session.owner().writes.is_empty(),
            "never write zero over game-owned idle hardware"
        );
        assert!(!session.possible_dirty());
        assert!(!session.zero_uncertain());
        assert!(!session.user_feel_verified());
        assert_eq!(session.owner().revalidate_calls, 1);
    }

    #[test]
    fn revoked_new_output_only_clears_previous_dirty_on_original_owner() {
        let now = Instant::now();
        let (mut session, _) = start(FakeOwner::new(), gate(), GripSessionConfig::default(), now);
        session.host_heartbeat(now);
        session.on_quantized(now, 20, 0, true);
        assert!(session.possible_dirty());
        let at = now + Duration::from_millis(60);
        let mut deny = || false;
        session.on_quantized_authorized(at, 40, 0, true, &mut deny);
        assert_eq!(session.state(), SessionState::Running);
        assert_eq!(
            session.owner().writes,
            [GripLevel::new(20, 0), GripLevel::ZERO]
        );
        assert!(!session.possible_dirty());
        assert!(session.zero_write_success());
        assert!(!session.zero_uncertain());
        session.stop(at);
        assert_eq!(session.owner().writes.len(), 2);
    }

    #[test]
    fn zero_identity_prereject_uses_one_same_handle_emergency_zero() {
        let now = Instant::now();
        let mut owner = FakeOwner::new();
        owner.prereject_zero = true;
        let (mut session, factory) = start(owner, gate(), GripSessionConfig::default(), now);
        session.host_heartbeat(now);
        session.on_audio(now, 0x4000, 0, true);
        assert_eq!(session.owner().writes, vec![GripLevel::new(44, 0)]);
        session.stop(now + Duration::from_millis(10));
        assert_eq!(session.state(), SessionState::Stopped);
        assert_eq!(session.owner().emergency_calls, 1);
        assert_eq!(
            session.owner().writes,
            vec![GripLevel::new(44, 0), GripLevel::ZERO]
        );
        assert!(session.zero_write_success());
        assert!(!session.zero_uncertain());
        assert_eq!(factory.calls, 1);
    }
}
