// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Opt-in wireless receiver owner (shared by validation and daily process candidate): the output thread owns the original exclusive
//! receiver handle/session. The WASAPI thread only replaces one timestamped
//! PCM permit. No COM operation, DSP, or producer lock is allowed to hold up
//! this owner. Windows scheduling/USB/RF are not hard real-time guarantees.

use super::*;
use crate::protocol::Settings;
use crate::win::direct_vendor::GripLevel;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64},
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
};

const TICK: Duration = Duration::from_millis(5);
const PRODUCER_TTL: Duration = WASAPI_MAX_SOURCE_AGE;
const PCM_GAP: Duration = Duration::from_millis(50);
const SETTINGS_BUSY_LIMIT: Duration = WASAPI_MAX_SOURCE_AGE;
const PRE_READY_LIMIT: Duration = Duration::from_secs(5);
const FINISH_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub(super) struct Permit {
    pub(super) levels: [u8; 2],
    pub(super) pcm_at: Option<Instant>,
    pub(super) produced_at: Instant,
    pub(super) source_at: Option<Instant>,
    pub(super) endpoint_at: Instant,
    pub(super) settings: Settings,
    pub(super) generation: u32,
}
impl Permit {
    fn producer_valid(self, now: Instant) -> bool {
        source_fresh(self.produced_at, now, PRODUCER_TTL)
            && source_fresh(self.endpoint_at, now, super::super::ENDPOINT_CHECK_PERIOD)
    }
    fn source_valid(self, now: Instant) -> bool {
        self.producer_valid(now)
            && self.source_at.is_some_and(|at| {
                at <= self.produced_at
                    && self
                        .pcm_at
                        .is_some_and(|pcm| at <= pcm && pcm <= self.produced_at)
                    && source_fresh(at, now, WASAPI_MAX_SOURCE_AGE)
            })
    }
}
/// Immutable READY origin and deadline. The producer cannot renew either,
/// and no-slot expiry is derived from origin, never from a hardcoded length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReadyWindow {
    started_at: Instant,
    pub(super) deadline: Instant,
    policy: ReceiverPolicy,
}
impl ReadyWindow {
    pub(super) fn new(started_at: Instant, policy: ReceiverPolicy) -> Self {
        Self {
            started_at,
            deadline: started_at + policy.duration(),
            policy,
        }
    }
}
#[derive(Clone, Copy, Default)]
struct Mailbox {
    ready: Option<ReadyWindow>, // immutable start and deadline; never extended
    seq: u64,
    barrier: u64,
    permit: Option<Permit>,
}
struct Shared {
    mailbox: Mutex<Mailbox>,
    stop: AtomicBool,
    state: AtomicU8,
    sent: AtomicU32,
    terminal_reported: AtomicBool,
    writes: AtomicU64,
    consumed: AtomicU64,
}
impl Default for Shared {
    fn default() -> Self {
        Self {
            mailbox: Mutex::new(Mailbox::default()),
            stop: AtomicBool::new(false),
            state: AtomicU8::new(0),
            sent: AtomicU32::new(0),
            terminal_reported: AtomicBool::new(false),
            writes: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
        }
    }
}
impl Shared {
    fn snapshot(&self) -> Option<Mailbox> {
        // If the producer is suspended while publishing, the old permit's
        // TTL still expires. Never wait for its lock, even for final stop.
        self.mailbox.try_lock().ok().map(|m| *m)
    }
    fn current(&self, seq: u64, barrier: u64, window: ReadyWindow, now: Instant) -> bool {
        !self.stop.load(Ordering::Acquire)
            && now < window.deadline
            && self.snapshot().is_some_and(|m| {
                m.seq == seq
                    && m.barrier == barrier
                    && m.ready == Some(window)
                    && m.permit.is_some_and(|p| p.source_valid(now))
            })
            && !self.stop.load(Ordering::Acquire)
    }
    fn ready(&self, window: ReadyWindow) -> bool {
        let Ok(mut m) = self.mailbox.lock() else {
            return false;
        };
        if self.stop.load(Ordering::Acquire) || m.ready.is_some() {
            return false;
        }
        m.ready = Some(window);
        true
    }
    fn offer(&self, permit: Permit) -> bool {
        let Ok(mut m) = self.mailbox.lock() else {
            return false;
        };
        if self.stop.load(Ordering::Acquire) || m.ready.is_none() {
            return false;
        }
        m.seq = m.seq.saturating_add(1);
        m.permit = Some(permit);
        true
    }
    fn barrier(&self) {
        if let Ok(mut m) = self.mailbox.lock() {
            m.barrier = m.barrier.saturating_add(1);
            m.permit = None;
        }
    }
    fn report_terminal(&self, marker: &str, error: Option<&str>) {
        if self.terminal_reported.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = super::super::report::control(marker.into());
        let _ =
            super::super::report::control("FLYDIGI_RECEIVER_STOP physical_rf_verified=no".into());
        if let Some(e) = error {
            let _ = super::super::report::control(format!(
                "FLYDIGI_RECEIVER_OUTPUT_END {}",
                super::super::field(e)
            ));
        }
    }
    fn publish_metrics<O: OutputTransport>(&self, grip: &mut DirectGripSession<O>) {
        let level = grip.last_confirmed_output();
        self.sent.store(
            u32::from(level.left) | (u32::from(level.right) << 8),
            Ordering::Release,
        );
        self.writes
            .fetch_add(grip.take_successful_writes(), Ordering::Relaxed);
    }
}

trait Authority {
    /// Every tick uses live host/settings/endpoint generation and process
    /// lifetime, independent of the capture thread. No COM in this owner.
    fn inspect(&mut self) -> super::super::Result<(Option<Settings>, u32)>;
    fn permits(&mut self, settings: Settings, generation: u32) -> bool;
    fn expected_stop(&self, _error: &str) -> bool {
        false
    }
}
struct HostAuthority {
    session: Session,
    lease: LeaseView,
    lease_name: String,
    token: u64,
    parent_birth: u64,
    process: Option<super::super::audio::ProcessTarget>,
    policy: ReceiverPolicy,
}
impl Authority for HostAuthority {
    fn inspect(&mut self) -> super::super::Result<(Option<Settings>, u32)> {
        if self.session.wait_for_stop(0)? {
            return Err("FLYDIGI_RECEIVER_HOST_STOP".into());
        }
        if self.process.as_ref().is_some_and(|p| p.exited()) {
            return Err("AUDIO_PROCESS_EXITED".into());
        }
        let snapshot = lease_checked(&self.lease, &self.lease_name, self.token, self.parent_birth)?;
        let settings = self.session.fresh_receiver_settings()?;
        if self.policy == ReceiverPolicy::DailyProcess15m && self.process.is_none() {
            return Err("FLYDIGI_RECEIVER_PROCESS_REQUIRED".into());
        }
        if settings.is_some_and(|s| !self.policy.permits_settings(&s)) {
            return Err("FLYDIGI_RECEIVER_PROCESS_SETTINGS".into());
        }
        Ok((settings, snapshot.endpoint_generation))
    }
    fn permits(&mut self, settings: Settings, generation: u32) -> bool {
        self.inspect()
            .is_ok_and(|(actual, current)| actual == Some(settings) && current == generation)
            && !self.session.wait_for_stop(0).unwrap_or(true)
    }
    fn expected_stop(&self, error: &str) -> bool {
        expected_receiver_stop(
            self.policy,
            error,
            self.session.explicit_stop_parent_alive(),
            self.process.as_ref().is_some_and(|p| !p.exited()),
        )
    }
}

/// Deterministic owner-side state; this exact tick runs on the real output
/// thread and in synthetic-clock tests. An expired producer/host/endpoint is
/// terminal. Normal live-producer silence clears once and may later get *new*
/// PCM on the original owner; neither terminal faults nor stale packets rearm.
#[derive(Default)]
struct SchedulerStats {
    new_pcm: u64,
    no_slot: u64,
    invalid_source: u64,
    settings_busy: u64,
    settings_mismatch: u64,
}
struct Scheduler {
    stats: SchedulerStats,
    opened: Instant,
    initial_gen: u32,
    latest: Mailbox,
    seen_seq: u64,
    seen_barrier: u64,
    last_fresh: Option<Instant>,
    last_seen_pcm: Option<Instant>,
    last_publish: Option<Instant>,
    busy_since: Option<Instant>,
    require_source_after: Option<Instant>,
    window: Option<ReadyWindow>,
}
impl Scheduler {
    fn new(now: Instant, generation: u32) -> Self {
        Self {
            stats: SchedulerStats::default(),
            opened: now,
            initial_gen: generation,
            latest: Mailbox::default(),
            seen_seq: 0,
            seen_barrier: 0,
            last_fresh: None,
            last_seen_pcm: None,
            last_publish: None,
            busy_since: None,
            require_source_after: None,
            window: None,
        }
    }
    fn tick<O: OutputTransport, A: Authority>(
        &mut self,
        shared: &Shared,
        grip: &mut DirectGripSession<O>,
        authority: &mut A,
        now: Instant,
        clock: &mut dyn FnMut() -> Instant,
    ) -> super::super::Result<bool> {
        if grip.state() != SessionState::Running || shared.stop.load(Ordering::Acquire) {
            return Ok(false);
        }
        if let Some(snapshot) = shared.snapshot() {
            self.latest = snapshot;
        }
        if self.window.is_none() {
            self.window = self.latest.ready;
        }
        if self.window.is_some_and(|window| now >= window.deadline) {
            return Ok(false);
        }
        if self.window.is_none() && now.saturating_duration_since(self.opened) >= PRE_READY_LIMIT {
            return Err("FLYDIGI_RECEIVER_PRODUCER_PRE_READY_TIMEOUT".into());
        }
        if self
            .busy_since
            .is_some_and(|at| now.saturating_duration_since(at) >= SETTINGS_BUSY_LIMIT)
        {
            return Err("FLYDIGI_RECEIVER_SETTINGS_BUSY_TIMEOUT".into());
        }
        let (settings, generation) = authority.inspect()?;
        if generation != self.initial_gen {
            return Err("FLYDIGI_DIRECT_ENDPOINT".into());
        }
        let Some(settings) = settings else {
            self.stats.settings_busy += 1;
            // A transient host gain/settings publication cannot grant a
            // cached output or resurrect the last PCM. The finite busy
            // window also honors the independent producer/endpoint deadlines.
            if now.saturating_duration_since(*self.busy_since.get_or_insert(now))
                >= SETTINGS_BUSY_LIMIT
            {
                return Err("FLYDIGI_RECEIVER_SETTINGS_BUSY_TIMEOUT".into());
            }
            if let Some(window) = self.window {
                if let Some(p) = self.latest.permit {
                    if !source_fresh(p.produced_at, now, PRODUCER_TTL) {
                        return Err("FLYDIGI_RECEIVER_PCM_PRODUCER_STALE".into());
                    }
                    if !source_fresh(p.endpoint_at, now, super::super::ENDPOINT_CHECK_PERIOD) {
                        return Err("FLYDIGI_RECEIVER_ENDPOINT_STALE".into());
                    }
                    if p.generation != generation {
                        return Err("FLYDIGI_DIRECT_ENDPOINT".into());
                    }
                    self.last_publish = Some(p.produced_at);
                    if let Some(at) = p.pcm_at
                        && at <= p.produced_at
                        && self.last_seen_pcm.is_none_or(|old| old < at)
                    {
                        self.last_seen_pcm = Some(at);
                    }
                    shared
                        .consumed
                        .fetch_max(self.latest.seq, Ordering::Release);
                } else {
                    let ready_at = window.started_at;
                    if now.saturating_duration_since(self.last_publish.unwrap_or(ready_at))
                        >= PRODUCER_TTL
                    {
                        return Err("FLYDIGI_RECEIVER_PCM_PRODUCER_STALE".into());
                    }
                }
            }
            self.require_source_after = Some(now);
            self.seen_seq = self.latest.seq;
            self.seen_barrier = self.latest.barrier;
            self.last_fresh = None;
            grip.host_heartbeat(now);
            // invalidate_quantized drops nonzero desired values before tick.
            grip.invalidate_quantized(now);
            grip.tick_authorized(now, &mut || false);
            return Ok(grip.state() == SessionState::Running);
        };
        self.busy_since = None;
        let current_gate = gate(&settings, true, u64::from(generation), true);
        grip.update_gate(now, current_gate);
        if grip.state() != SessionState::Running {
            return Ok(false);
        }
        grip.host_heartbeat(now);
        if self.seen_barrier != self.latest.barrier {
            self.seen_barrier = self.latest.barrier;
            self.last_fresh = None;
            grip.invalidate_quantized(now);
        }
        let Some(window) = self.window else {
            grip.tick_authorized(now, &mut || false);
            return Ok(grip.state() == SessionState::Running);
        };
        let Some(permit) = self.latest.permit else {
            self.stats.no_slot += 1;
            let ready_at = window.started_at;
            if now.saturating_duration_since(self.last_publish.unwrap_or(ready_at)) >= PRODUCER_TTL
            {
                return Err("FLYDIGI_RECEIVER_PCM_PRODUCER_STALE".into());
            }
            grip.tick_authorized(now, &mut || false);
            return Ok(grip.state() == SessionState::Running);
        };
        if !source_fresh(permit.produced_at, now, PRODUCER_TTL) {
            return Err("FLYDIGI_RECEIVER_PCM_PRODUCER_STALE".into());
        }
        if !source_fresh(permit.endpoint_at, now, super::super::ENDPOINT_CHECK_PERIOD) {
            return Err("FLYDIGI_RECEIVER_ENDPOINT_STALE".into());
        }
        self.last_publish = Some(permit.produced_at);
        if permit.generation != generation {
            return Err("FLYDIGI_DIRECT_ENDPOINT".into());
        }
        let is_new = self.seen_seq != self.latest.seq;
        self.seen_seq = self.latest.seq;
        let new_observation = is_new
            && permit.pcm_at.is_some_and(|at| {
                at <= permit.produced_at && self.last_seen_pcm.is_none_or(|old| old < at)
            });
        if new_observation {
            self.last_seen_pcm = permit.pcm_at;
        }
        // Even a rejected observation cannot be replayed with a renewed
        // producer timestamp after settings change or an expired packet.
        if permit.settings != settings {
            self.stats.settings_mismatch += 1;
            self.require_source_after = Some(now);
            self.last_fresh = None;
            grip.invalidate_quantized(now);
            return Ok(grip.state() == SessionState::Running);
        }
        let post_barrier = self.require_source_after.is_none_or(|boundary| {
            permit.source_at.is_some_and(|at| at > boundary)
                && permit.pcm_at.is_some_and(|at| at > boundary)
        });
        let new_pcm = new_observation
            && post_barrier
            && permit.source_valid(now)
            && permit
                .pcm_at
                .is_some_and(|at| source_fresh(at, now, PCM_GAP));
        if new_pcm {
            self.stats.new_pcm += 1;
            self.last_fresh = permit.pcm_at;
        }
        if !post_barrier
            || !permit.source_valid(now)
            || self
                .last_fresh
                .is_none_or(|at| !source_fresh(at, now, PCM_GAP))
        {
            self.stats.invalid_source += 1;
            self.last_fresh = None;
            grip.invalidate_quantized(now);
            shared
                .consumed
                .fetch_max(self.latest.seq, Ordering::Release);
            return Ok(grip.state() == SessionState::Running);
        }
        let seq = self.latest.seq;
        let barrier = self.latest.barrier;
        let mut final_permit = || {
            shared.current(seq, barrier, window, clock())
                && authority.permits(permit.settings, permit.generation)
                && shared.current(seq, barrier, window, clock())
                && self
                    .last_fresh
                    .is_some_and(|at| source_fresh(at, clock(), PCM_GAP))
        };
        if grip.on_quantized_authorized(
            now,
            permit.levels[0],
            permit.levels[1],
            new_pcm,
            &mut final_permit,
        ) {
            shared.consumed.fetch_max(seq, Ordering::Release);
        }
        Ok(grip.state() == SessionState::Running)
    }
}
struct Finished {
    error: Option<String>,
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
fn finish<O: OutputTransport>(
    shared: &Shared,
    grip: &mut DirectGripSession<O>,
    result: super::super::Result<()>,
    report: bool,
) -> Finished {
    finish_with(shared, grip, result, report, |_| false)
}

fn finish_with<O: OutputTransport>(
    shared: &Shared,
    grip: &mut DirectGripSession<O>,
    result: super::super::Result<()>,
    report: bool,
    expected_stop: impl FnOnce(&str) -> bool,
) -> Finished {
    // Revoke *before* zero; producer cannot publish or auto-resume once the
    // unique original owner enters the final transfer/cancellation path.
    shared.stop.store(true, Ordering::Release);
    grip.stop(Instant::now());
    shared.publish_metrics(grip);
    let (marker, error) = if grip.zero_uncertain() {
        ("FLYDIGI_GRIP_CLEAR_UNCONFIRMED",
         Some("FLYDIGI_GRIP_CLEAR_UNCONFIRMED: original-handle zero USB submission uncertain; disconnect or power off the original controller; physical RF stop unverified".to_owned()))
    } else {
        (
            if grip.zero_write_success() {
                "FLYDIGI_GRIP_CLEAR_OK"
            } else {
                "FLYDIGI_GRIP_NO_OUTPUT"
            },
            grip.fault().map(ToString::to_string).or_else(|| {
                result
                    .err()
                    .map(|e| e.to_string())
                    .filter(|e| !expected_stop(e))
            }),
        )
    };
    if report {
        let _ = super::super::report::control(format!(
            "FLYDIGI_RECEIVER_OUTPUT_FINAL {}",
            grip.dispatch_diagnostic()
        ));
        if let Some(fault) = grip.terminal_fault() {
            // A late asynchronous observer failure must reach the host as a
            // sticky event, independently of stderr and the zero verdict.
            let _ = super::super::report::control(format!(
                "FLYDIGI_RECEIVER_TERMINAL_FAULT {}",
                fault.code()
            ));
        }
        shared.report_terminal(marker, error.as_deref());
    }
    shared
        .state
        .store(if error.is_some() { 2 } else { 1 }, Ordering::Release);
    Finished { error }
}
fn owner_loop<O: OutputTransport, A: Authority>(
    shared: &Shared,
    grip: &mut DirectGripSession<O>,
    authority: &mut A,
    generation: u32,
    report: bool,
) -> Finished {
    let mut scheduler = Scheduler::new(Instant::now(), generation);
    let mut report_at = Instant::now() + Duration::from_secs(1);
    let result = loop {
        match scheduler.tick(shared, grip, authority, Instant::now(), &mut Instant::now) {
            Ok(true) => {
                shared.publish_metrics(grip);
                if report && Instant::now() >= report_at {
                    let d = std::mem::take(&mut scheduler.stats);
                    super::super::report::level(format!(
                        "FLYDIGI_RECEIVER_OUTPUT_STATUS fresh_pcm={} no_slot={} invalid_source={} settings_busy={} settings_mismatch={} {}",
                        d.new_pcm,
                        d.no_slot,
                        d.invalid_source,
                        d.settings_busy,
                        d.settings_mismatch,
                        grip.dispatch_diagnostic()
                    ));
                    report_at = Instant::now() + Duration::from_secs(1);
                }
                thread::park_timeout(TICK);
            }
            Ok(false) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    finish_with(shared, grip, result, report, |error| {
        authority.expected_stop(error)
    })
}

pub(super) struct Start<'a> {
    pub(super) name: &'a str,
    pub(super) parent: u32,
    pub(super) lease_name: &'a str,
    pub(super) token: u64,
    pub(super) parent_birth: u64,
    pub(super) mapped: &'a str,
    pub(super) process: Option<&'a str>,
    pub(super) policy: ReceiverPolicy,
    pub(super) settings_latch: super::super::ipc::ReceiverSettingsLatch,
}
pub(super) struct Driver {
    policy: ReceiverPolicy,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    done: Receiver<Finished>,
    // Producer observes software peak consumption separately from USB writes.
    consumed: u64,
    completion: Option<Finished>,
}
impl Driver {
    pub(super) fn start(
        start: Start<'_>,
        target: GripTarget,
        initial_gate: SessionGate,
        config: GripSessionConfig,
    ) -> super::super::Result<Self> {
        let (name, lease_name, mapped, process) = (
            start.name.to_owned(),
            start.lease_name.to_owned(),
            start.mapped.to_owned(),
            start.process.map(str::to_owned),
        );
        let (parent, token, parent_birth) = (start.parent, start.token, start.parent_birth);
        let policy = start.policy;
        let purpose = policy.lease_purpose();
        if !purpose.valid_pair(&name, &lease_name, token)
            || (policy == ReceiverPolicy::DailyProcess15m
                && process
                    .as_deref()
                    .is_none_or(|id| !valid_process_identity(id)))
        {
            return Err("FLYDIGI_RECEIVER_OUTPUT_IDENTITY".into());
        }
        let settings_latch = start.settings_latch;
        let shared = Arc::new(Shared::default());
        let state = Arc::clone(&shared);
        let (opened, open_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let (finished, done) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("flydigi-receiver-output".into())
            .spawn(move || {
                let launch = || -> super::super::Result<_> {
                    // Re-open only same host named views and exact process identity;
                    // original vendor File/ProbeLock are created *here* once.
                    let mut session = Session::open_for_direct(&name, parent, parent_birth)?;
                    session.bind_receiver_settings(settings_latch);
                    let mut authority = HostAuthority {
                        session,
                        lease: LeaseView::open(&lease_name, purpose)?,
                        policy,
                        lease_name,
                        token,
                        parent_birth,
                        process: process
                            .as_deref()
                            .map(super::super::audio::ProcessTarget::open)
                            .transpose()?,
                    };
                    // A short host settings publication can also overlap
                    // startup. Do not create the physical owner until a fresh
                    // complete settings snapshot and lease are both available.
                    let started = Instant::now();
                    let (settings, generation) = loop {
                        let (settings, generation) = authority.inspect()?;
                        if generation != initial_gate.endpoint_generation as u32
                            || state.stop.load(Ordering::Acquire)
                        {
                            return Err("FLYDIGI_RECEIVER_OUTPUT_START_REVOKED".into());
                        }
                        if started.elapsed() >= SETTINGS_BUSY_LIMIT {
                            return Err("FLYDIGI_RECEIVER_SETTINGS_BUSY_TIMEOUT".into());
                        }
                        if let Some(settings) = settings {
                            break (settings, generation);
                        }
                        thread::park_timeout(TICK);
                    };
                    let owner_gate = gate(&settings, true, u64::from(generation), true);
                    // Recheck the exact, already granted physical+source
                    // authority before each *new* startup operation. No COM
                    // is opened here, no source/owner is ever rebound.
                    let mut check = || -> super::super::Result<()> {
                        let start = Instant::now();
                        loop {
                            if state.stop.load(Ordering::Acquire) {
                                return Err("FLYDIGI_RECEIVER_HOST_STOP".into());
                            }
                            let (actual, current) = authority.inspect()?;
                            if current != generation {
                                return Err("FLYDIGI_DIRECT_ENDPOINT".into());
                            }
                            match actual {
                                Some(actual) if actual == settings => return Ok(()),
                                Some(_) => return Err("FLYDIGI_RECEIVER_PROCESS_SETTINGS".into()),
                                None if start.elapsed() >= SETTINGS_BUSY_LIMIT => {
                                    return Err("FLYDIGI_RECEIVER_SETTINGS_BUSY_TIMEOUT".into());
                                }
                                None => thread::park_timeout(TICK),
                            }
                        }
                    };
                    let mut factory =
                        super::super::direct_vendor::receiver_grip::ReceiverFactory::new(
                            &mapped, &mut check,
                        );
                    let grip = DirectGripSession::start_with_factory(
                        &mut factory,
                        target,
                        owner_gate,
                        config,
                        Instant::now(),
                    )?;
                    Ok((grip, authority, generation))
                };
                match launch() {
                    Ok((mut grip, mut authority, generation)) => {
                        if opened.send(Ok(())).is_err() {
                            state.stop.store(true, Ordering::Release);
                        }
                        let end = owner_loop(&state, &mut grip, &mut authority, generation, true);
                        let _ = finished.send(end);
                    }
                    Err(error) => {
                        state.stop.store(true, Ordering::Release);
                        state.state.store(2, Ordering::Release);
                        let message = error.to_string();
                        // This branch never entered owner_loop: the only
                        // possible motor report was the initial ZERO. Report
                        // no nonzero output for this session, not CLEAR_OK or
                        // RF/physical-stop evidence for any earlier session.
                        state.report_terminal("FLYDIGI_GRIP_NO_OUTPUT", Some(&message));
                        let _ = opened.send(Err(message.clone()));
                        let _ = finished.send(Finished {
                            error: Some(message),
                        });
                    }
                }
            })?;
        let mut driver = Self {
            policy,
            shared,
            thread: Some(worker),
            done,
            consumed: 0,
            completion: None,
        };
        match open_rx.recv_timeout(PRE_READY_LIMIT + Duration::from_secs(2)) {
            Ok(Ok(())) => Ok(driver),
            Ok(Err(e)) => {
                driver.stop();
                Err(e.into())
            }
            Err(_) => {
                driver.stop();
                Err("FLYDIGI_RECEIVER_OUTPUT_START_TIMEOUT: no nonzero allowed".into())
            }
        }
    }
    pub(super) fn ready(&self, window: ReadyWindow) -> bool {
        window.policy == self.policy && self.shared.ready(window)
    }
    pub(super) fn state(&self) -> SessionState {
        match self.shared.state.load(Ordering::Acquire) {
            0 if !self.shared.stop.load(Ordering::Acquire) => SessionState::Running,
            2 => SessionState::Faulted,
            _ => SessionState::Stopped,
        }
    }
    pub(super) fn invalidate(&self) {
        self.shared.barrier();
    }
    pub(super) fn publish(&mut self, permit: Permit) {
        let _ = self.shared.offer(permit);
    }
    pub(super) fn take_consumed(&mut self) -> bool {
        let count = self.shared.consumed.load(Ordering::Acquire);
        let changed = count != self.consumed;
        self.consumed = count;
        changed
    }
    pub(super) fn last_confirmed_output(&self) -> GripLevel {
        let v = self.shared.sent.load(Ordering::Acquire);
        GripLevel::new(v as u8, (v >> 8) as u8)
    }
    pub(super) fn take_successful_writes(&self) -> u64 {
        self.shared.writes.swap(0, Ordering::Relaxed)
    }
    pub(super) fn revoke(&self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(worker) = &self.thread {
            worker.thread().unpark();
        }
    }
    pub(super) fn stop(&mut self) {
        self.revoke();
        if self.completion.is_none() {
            self.completion = Some(match self.done.recv_timeout(FINISH_LIMIT) {
                Ok(end) => end,
                Err(_) => {
                    let error="FLYDIGI_RECEIVER_OUTPUT_JOIN_TIMEOUT: owner terminal transfer unconfirmed; disconnect or power off controller; physical RF stop unverified".to_owned();
                    self.shared
                        .report_terminal("FLYDIGI_GRIP_CLEAR_UNCONFIRMED", Some(&error));
                    Finished { error: Some(error) }
                }
            });
        }
        if let Some(t) = self.thread.take()
            && t.is_finished()
        {
            let _ = t.join();
        }
    }
    pub(super) fn finish(
        &mut self,
        result: super::super::Result<()>,
        expected_producer_stop: impl FnOnce(&str) -> bool,
    ) -> super::super::Result<()> {
        self.stop();
        classify_final_result(self.completion.as_ref(), result, expected_producer_stop)
    }
}
/// Only a successful unique owner may allow classification of a producer
/// racing with the same STOP event. A prior owner fault can never be
/// reclassified by a STOP event that arrived later on the capture thread.
fn classify_final_result(
    owner: Option<&Finished>,
    producer: super::super::Result<()>,
    expected_producer_stop: impl FnOnce(&str) -> bool,
) -> super::super::Result<()> {
    match owner {
        Some(Finished { error: Some(error) }) => Err(error.clone().into()),
        Some(Finished { error: None }) => match producer {
            Err(error) if expected_producer_stop(&error.to_string()) => Ok(()),
            other => other,
        },
        None => Err("FLYDIGI_RECEIVER_OUTPUT_JOIN_TIMEOUT: no terminal owner result".into()),
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(any(test, feature = "lab-receiver-grip"))]
pub(super) mod tests {
    use super::*;
    use crate::win::direct_vendor::{DeviceInfo, LOW_LEVEL, ProbeError, session_error};

    struct Host {
        settings: Settings,
        generation: u32,
        alive: bool,
        lease_valid: bool,
        final_valid: bool,
        process_alive: bool,
        settings_busy: bool,
        replace_on_permit: Option<(Arc<Shared>, Permit)>,
    }
    impl Default for Host {
        fn default() -> Self {
            Self {
                settings: Settings {
                    grip_enabled: true,
                    ..Default::default()
                },
                generation: 1,
                alive: true,
                lease_valid: true,
                final_valid: true,
                process_alive: true,
                settings_busy: false,
                replace_on_permit: None,
            }
        }
    }
    impl Authority for Host {
        fn inspect(&mut self) -> super::super::super::Result<(Option<Settings>, u32)> {
            if !self.alive {
                return Err("fake parent exited".into());
            }
            if !self.lease_valid {
                return Err("fake host lease expired".into());
            }
            if !self.process_alive {
                return Err("fake process exited".into());
            }
            Ok((
                (!self.settings_busy).then_some(self.settings),
                self.generation,
            ))
        }
        fn permits(&mut self, settings: Settings, generation: u32) -> bool {
            let valid = self.final_valid
                && self
                    .inspect()
                    .is_ok_and(|v| v == (Some(settings), generation));
            if let Some((shared, next)) = self.replace_on_permit.take() {
                assert!(shared.offer(next));
            }
            valid
        }
    }

    #[derive(Default)]
    struct Radio {
        writes: Vec<(GripLevel, Instant, thread::ThreadId)>,
        expire_at: Option<Instant>,
        uncertain: bool,
        zero_attempts: u32,
        terminal: bool,
        // A vendor read-only query may defer a write; no backlog.
        busy: bool,
        notice: Option<mpsc::Sender<GripLevel>>,
        terminal_fault: Option<ProbeError>,
        zero_race: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
        after_zero_race: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
        terminal_checks: u32,
    }
    struct Fake(Arc<Mutex<Radio>>);
    impl OutputTransport for Fake {
        fn verify_info(&mut self) -> Result<DeviceInfo, ProbeError> {
            Ok(DeviceInfo {
                device_type: 128,
                model: "synthetic owner",
                firmware: [7, 0, 4, 5],
            })
        }
        fn revalidate(&mut self) -> Result<(), ProbeError> {
            Ok(())
        }
        fn health(&mut self, now: Instant) -> Result<(), ProbeError> {
            let radio = self.0.lock().unwrap();
            if radio.expire_at.is_some_and(|at| now >= at) {
                return Err(session_error(
                    "FLYDIGI_RECEIVER_UID_STALE",
                    "synthetic proof expired",
                ));
            }
            Ok(())
        }
        fn terminal_stop(&mut self) {
            self.0.lock().unwrap().terminal = true;
        }
        fn terminal_result(&mut self) -> Result<(), ProbeError> {
            let race = {
                let mut radio = self.0.lock().unwrap();
                assert!(radio.terminal);
                radio.terminal_checks += 1;
                radio.after_zero_race.take()
            };
            if let Some((start, done)) = race {
                start.send(()).unwrap();
                done.recv_timeout(Duration::from_secs(1)).unwrap();
            }
            self.0
                .lock()
                .unwrap()
                .terminal_fault
                .clone()
                .map_or(Ok(()), Err)
        }
        fn write_grip(&mut self, level: GripLevel, now: Instant) -> Result<Instant, ProbeError> {
            let race = if level.is_zero() {
                self.0.lock().unwrap().zero_race.take()
            } else {
                None
            };
            if let Some((start, done)) = race {
                start.send(()).unwrap();
                done.recv_timeout(Duration::from_secs(1)).unwrap();
            }
            let mut radio = self.0.lock().unwrap();
            if level.is_zero() {
                radio.zero_attempts += 1;
                if radio.uncertain {
                    return Err(session_error(
                        "FLYDIGI_RECEIVER_ZERO",
                        "unconfirmed cancellation; overlapping zero not attempted",
                    ));
                }
            } else {
                assert!(!radio.terminal, "terminal owner wrote nonzero");
            }
            radio.writes.push((level, now, thread::current().id()));
            if let Some(tx) = &radio.notice {
                let _ = tx.send(level);
            }
            if !level.is_zero() && radio.uncertain {
                return Err(session_error(
                    "FLYDIGI_HID_CANCEL_UNCONFIRMED",
                    "synthetic motor completion uncertain",
                ));
            }
            Ok(now)
        }
        fn write_grip_authorized(
            &mut self,
            level: GripLevel,
            now: Instant,
            auth: &mut dyn FnMut() -> bool,
        ) -> Result<Instant, ProbeError> {
            if !level.is_zero() {
                if self.0.lock().unwrap().busy {
                    return Err(session_error(
                        "FLYDIGI_GRIP_WRITE_DEFERRED",
                        "synthetic read-only query",
                    ));
                }
                self.health(now)?;
                if !auth() {
                    return Err(session_error(
                        "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                        "synthetic final authority denied",
                    ));
                }
            }
            self.write_grip(level, now)
        }
        fn emergency_zero(&mut self) -> Result<(), ProbeError> {
            self.write_grip(GripLevel::ZERO, Instant::now()).map(|_| ())
        }
    }
    fn session(radio: Arc<Mutex<Radio>>, host: &Host, now: Instant) -> DirectGripSession<Fake> {
        DirectGripSession::start_with_owner(
            Fake(radio),
            gate(&host.settings, true, u64::from(host.generation), true),
            GripSessionConfig {
                max_level: LOW_LEVEL,
                ..Default::default()
            },
            now,
        )
        .unwrap()
    }
    fn permit(host: &Host, now: Instant, levels: [u8; 2]) -> Permit {
        Permit {
            levels,
            pcm_at: Some(now),
            produced_at: now,
            source_at: Some(now),
            endpoint_at: now,
            settings: host.settings,
            generation: host.generation,
        }
    }
    fn tick(
        s: &mut Scheduler,
        shared: &Shared,
        grip: &mut DirectGripSession<Fake>,
        host: &mut Host,
        now: Instant,
    ) -> super::super::super::Result<bool> {
        s.tick(shared, grip, host, now, &mut || now)
    }
    fn levels(radio: &Arc<Mutex<Radio>>) -> Vec<GripLevel> {
        radio.lock().unwrap().writes.iter().map(|x| x.0).collect()
    }

    #[cfg_attr(test, test)]
    fn receiver_output_owner_real_thread_zeros_while_producer_frozen_950ms() {
        owner_freeze(ReceiverPolicy::Validation30s);
    }

    #[cfg_attr(test, test)]
    fn receiver_daily_owner_real_thread_zeros_while_producer_frozen_950ms() {
        owner_freeze(ReceiverPolicy::DailyProcess15m);
    }

    fn owner_freeze(policy: ReceiverPolicy) {
        let shared = Arc::new(Shared::default());
        let radio = Arc::new(Mutex::new(Radio::default()));
        let (writes, rx) = mpsc::channel();
        radio.lock().unwrap().notice = Some(writes);
        let now = Instant::now();
        let host = Host::default();
        assert!(shared.ready(ReadyWindow::new(now, policy)));
        assert!(shared.offer(permit(&host, now, [26, 3])));
        let (worker_shared, worker_radio) = (Arc::clone(&shared), Arc::clone(&radio));
        let (done, completed) = mpsc::sync_channel(1);
        let owner = thread::spawn(move || {
            let mut host = host;
            let mut grip = session(worker_radio, &host, Instant::now());
            let end = owner_loop(&worker_shared, &mut grip, &mut host, 1, false);
            done.send(end).unwrap();
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            GripLevel::new(26, 3)
        );
        // Worst case: capture/DSP producer is suspended while holding its
        // publication lock. The unique output owner must still clear and
        // terminate independently. Keep the producer frozen for 950ms.
        let guard = shared.mailbox.lock().unwrap();
        let began = Instant::now();
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(500)).unwrap(),
            GripLevel::ZERO
        );
        let end = completed.recv_timeout(Duration::from_millis(500)).unwrap();
        assert!(end.error.unwrap().contains("STALE"));
        assert!(began.elapsed() < Duration::from_millis(950));
        thread::sleep(Duration::from_millis(950).saturating_sub(began.elapsed()));
        drop(guard);
        owner.join().unwrap();
        let host = Host::default();
        assert!(!shared.offer(permit(&host, Instant::now(), [26, 26])));
        assert!(!shared.ready(ReadyWindow::new(
            Instant::now(),
            ReceiverPolicy::Validation30s
        )));
        let r = radio.lock().unwrap();
        assert_eq!(r.writes.len(), 2);
        assert_eq!(r.writes[0].2, r.writes[1].2);
        assert_ne!(r.writes[0].2, thread::current().id());
        assert_eq!(r.zero_attempts, 1);
        assert!(r.terminal);
    }

    #[cfg_attr(test, test)]
    fn receiver_output_owner_hard_deadline_and_host_device_loss_are_terminal() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for reason in 0..6 {
            let shared = Shared::default();
            let radio = Arc::new(Mutex::new(Radio::default()));
            let mut host = Host::default();
            let now = at(29_900);
            let mut grip = session(Arc::clone(&radio), &host, now);
            let mut s = Scheduler::new(now, 1);
            assert!(shared.ready(ReadyWindow::new(at(0), ReceiverPolicy::Validation30s)));
            assert!(shared.offer(permit(&host, now, [9, 26])));
            assert!(tick(&mut s, &shared, &mut grip, &mut host, now).unwrap());
            assert_eq!(levels(&radio), [GripLevel::new(9, 26)]);
            let boundary = if reason == 0 { at(30_000) } else { at(29_950) };
            assert!(shared.offer(permit(&host, boundary, [26, 26])));
            match reason {
                0 => (), // producer and host stay fresh; hard deadline wins.
                1 => host.alive = false,
                2 => host.lease_valid = false,
                3 => host.process_alive = false,
                4 => host.generation = 2,
                5 => radio.lock().unwrap().expire_at = Some(boundary),
                _ => unreachable!(),
            }
            let result = tick(&mut s, &shared, &mut grip, &mut host, boundary);
            assert!(
                !matches!(result, Ok(true)),
                "reason {reason} was not terminal"
            );
            let end = finish(&shared, &mut grip, result.map(|_| ()), false);
            if reason == 0 {
                assert!(end.error.is_none());
            } else {
                assert!(end.error.is_some());
            }
            assert_eq!(levels(&radio), [GripLevel::new(9, 26), GripLevel::ZERO]);
            assert_eq!(radio.lock().unwrap().zero_attempts, 1);
            assert!(!shared.offer(permit(&Host::default(), at(60_000), [26, 26])));
            assert!(!tick(&mut s, &shared, &mut grip, &mut host, at(60_000)).unwrap());
        }
    }

    #[cfg_attr(test, test)]
    fn receiver_output_owner_latest_slot_never_renews_stale_pcm_or_replays_revoked_settings() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let shared = Shared::default();
        let radio = Arc::new(Mutex::new(Radio::default()));
        let mut host = Host::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut s = Scheduler::new(t, 1);
        assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::Validation30s)));
        radio.lock().unwrap().busy = true;
        assert!(shared.offer(permit(&host, t, [26, 1])));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, t).unwrap());
        assert!(levels(&radio).is_empty());
        assert_eq!(shared.consumed.load(Ordering::Acquire), 0);
        // Latest only: the old pending value is not replayed after a query.
        assert!(shared.offer(permit(&host, at(10), [2, 26])));
        assert!(shared.offer(permit(&host, at(20), [255, 7])));
        radio.lock().unwrap().busy = false;
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(20)).unwrap());
        assert_eq!(levels(&radio), [GripLevel::new(LOW_LEVEL, 7)]);
        assert!(shared.consumed.load(Ordering::Acquire) > 0);
        let mut stale = permit(&host, at(70), [26, 26]);
        stale.source_at = Some(t);
        stale.pcm_at = Some(at(20));
        assert!(shared.offer(stale));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(70)).unwrap());
        assert_eq!(
            levels(&radio),
            [GripLevel::new(LOW_LEVEL, 7), GripLevel::ZERO]
        );
        // Renewed producer timestamp alone cannot revive the old PCM.
        stale.produced_at = at(90);
        stale.endpoint_at = at(90);
        assert!(shared.offer(stale));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(90)).unwrap());
        assert_eq!(levels(&radio).len(), 2);
        // A new settings generation is denied independently of producer.
        let rejected = permit(&host, at(120), [26, 26]);
        host.settings.grip[0].gain = 0.07;
        assert!(shared.offer(rejected));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(120)).unwrap());
        host.settings = rejected.settings;
        let mut replay = rejected;
        replay.produced_at = at(130);
        replay.endpoint_at = at(130);
        assert!(shared.offer(replay));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(130)).unwrap());
        assert_eq!(levels(&radio).len(), 2);
        // Unrelated mailbox barrier/idle heartbeat never create a motor
        // packet. A *genuinely* new PCM may resume a live silent session.
        shared.barrier();
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(135)).unwrap());
        // A producer can be healthy for far longer than the 100ms
        // freeze threshold without any valid PCM: silence is not a fault.
        for ms in (140..=1090).step_by(10) {
            let mut idle = permit(&host, at(ms), [26, 26]);
            idle.pcm_at = None;
            idle.source_at = None;
            idle.endpoint_at = if ms < 750 { t } else { at(750) };
            assert!(shared.offer(idle));
            assert!(tick(&mut s, &shared, &mut grip, &mut host, at(ms)).unwrap());
            assert_eq!(levels(&radio).len(), 2);
        }
        assert_eq!(radio.lock().unwrap().zero_attempts, 1);
        let mut resumed = permit(&host, at(1100), [3, 9]);
        resumed.endpoint_at = at(750);
        assert!(shared.offer(resumed));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(1100)).unwrap());
        assert_eq!(levels(&radio)[2], GripLevel::new(3, 9));
        shared.stop.store(true, Ordering::Release);
        let result = tick(&mut s, &shared, &mut grip, &mut host, at(1110));
        assert!(!result.unwrap());
        assert!(finish(&shared, &mut grip, Ok(()), false).error.is_none());
        assert_eq!(radio.lock().unwrap().zero_attempts, 2);
    }

    #[cfg_attr(test, test)]
    fn receiver_output_owner_uncertain_cancel_never_overlaps_zero_or_reopens() {
        let t = Instant::now();
        let shared = Shared::default();
        let radio = Arc::new(Mutex::new(Radio {
            uncertain: true,
            ..Default::default()
        }));
        let mut host = Host::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut s = Scheduler::new(t, 1);
        assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::Validation30s)));
        assert!(shared.offer(permit(&host, t, [26, 0])));
        assert!(!tick(&mut s, &shared, &mut grip, &mut host, t).unwrap());
        let end = finish(&shared, &mut grip, Ok(()), false);
        assert!(end.error.unwrap().contains("CLEAR_UNCONFIRMED"));
        assert!(grip.zero_uncertain());
        assert_eq!(levels(&radio), [GripLevel::new(26, 0)]);
        assert_eq!(radio.lock().unwrap().zero_attempts, 1);
        assert!(!shared.offer(permit(&host, t + Duration::from_millis(100), [0, 26])));
    }

    #[cfg_attr(test, test)]
    fn receiver_output_owner_final_permit_rechecks_absolute_deadline_endpoint_and_host() {
        let t = Instant::now();
        let shared = Shared::default();
        let radio = Arc::new(Mutex::new(Radio::default()));
        let mut host = Host::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut s = Scheduler::new(t, 1);
        let deadline = t + Duration::from_secs(30);
        assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::Validation30s)));
        let now = deadline - Duration::from_millis(5);
        assert!(shared.offer(permit(&host, now, [26, 26])));
        // A clock jump across the boundary during final auth never sends.
        assert!(
            s.tick(&shared, &mut grip, &mut host, now, &mut || deadline)
                .unwrap()
        );
        assert!(levels(&radio).is_empty());
        assert!(!tick(&mut s, &shared, &mut grip, &mut host, deadline).unwrap());
        let end = finish(&shared, &mut grip, Ok(()), false);
        assert!(end.error.is_none());
        assert!(levels(&radio).is_empty());
        assert_eq!(radio.lock().unwrap().zero_attempts, 0);
        // Endpoint proof remains absolute; producer heartbeats cannot renew it.
        let shared = Shared::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut s = Scheduler::new(t, 1);
        assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::Validation30s)));
        let mut p = permit(&host, t + Duration::from_secs(1), [26, 26]);
        p.endpoint_at = t;
        assert!(shared.offer(p));
        let result = tick(
            &mut s,
            &shared,
            &mut grip,
            &mut host,
            t + Duration::from_secs(1),
        );
        assert!(
            finish(&shared, &mut grip, result.map(|_| ()), false)
                .error
                .unwrap()
                .contains("ENDPOINT_STALE")
        );
        assert!(levels(&radio).is_empty());
        // Final host reads can revoke after a scheduler tick's earlier
        // successful inspect. No same-slot replay after revocation.
        let shared = Shared::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut s = Scheduler::new(t, 1);
        assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::Validation30s)));
        assert!(shared.offer(permit(&host, t, [26, 26])));
        host.final_valid = false;
        assert!(tick(&mut s, &shared, &mut grip, &mut host, t).unwrap());
        assert!(levels(&radio).is_empty());
        host.final_valid = true;
        assert!(
            tick(
                &mut s,
                &shared,
                &mut grip,
                &mut host,
                t + Duration::from_millis(5)
            )
            .unwrap()
        );
        assert!(levels(&radio).is_empty());
        assert!(finish(&shared, &mut grip, Ok(()), false).error.is_none());
    }
    #[cfg_attr(test, test)]
    fn receiver_output_owner_settings_contention_holds_zero_with_fresh_pcm_only_recovery() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let shared = Shared::default();
        let radio = Arc::new(Mutex::new(Radio::default()));
        let mut host = Host::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut s = Scheduler::new(t, 1);
        assert!(shared.ready(ReadyWindow::new(at(0), ReceiverPolicy::Validation30s)));
        assert!(shared.offer(permit(&host, t, [26, 0])));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, t).unwrap());
        host.settings_busy = true;
        let rejected = permit(&host, at(50), [0, 26]);
        assert!(shared.offer(rejected));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(50)).unwrap());
        assert_eq!(levels(&radio), [GripLevel::new(26, 0), GripLevel::ZERO]);
        host.settings_busy = false;
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(55)).unwrap());
        let mut replay = rejected;
        replay.produced_at = at(65);
        assert!(shared.offer(replay));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(65)).unwrap());
        assert_eq!(levels(&radio).len(), 2);
        // An old packet finishing processing after the busy interval is not
        // genuinely new source PCM even with a newer PCM/producer timestamp.
        let mut old_source = permit(&host, at(90), [26, 26]);
        old_source.source_at = Some(at(49));
        assert!(shared.offer(old_source));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(90)).unwrap());
        assert_eq!(levels(&radio).len(), 2);
        assert!(shared.offer(permit(&host, at(105), [3, 9])));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(105)).unwrap());
        assert_eq!(levels(&radio)[2], GripLevel::new(3, 9));

        host.settings_busy = true;
        assert!(shared.offer(permit(&host, at(155), [9, 3])));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(155)).unwrap());
        // An otherwise-live producer cannot extend the original busy limit.
        assert!(shared.offer(permit(&host, at(250), [26, 26])));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, at(250)).unwrap());
        host.settings_busy = false;
        assert!(shared.offer(permit(&host, at(255), [26, 26])));
        let outcome = tick(&mut s, &shared, &mut grip, &mut host, at(255));
        assert!(
            finish(&shared, &mut grip, outcome.map(|_| ()), false)
                .error
                .unwrap()
                .contains("SETTINGS_BUSY_TIMEOUT")
        );
        assert_eq!(
            levels(&radio),
            [
                GripLevel::new(26, 0),
                GripLevel::ZERO,
                GripLevel::new(3, 9),
                GripLevel::ZERO
            ]
        );
        assert!(!shared.offer(permit(&host, at(256), [26, 26])));
    }

    #[cfg_attr(test, test)]
    fn receiver_output_owner_high_rate_publication_does_not_starve_paced_latest_output() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let shared = Arc::new(Shared::default());
        let radio = Arc::new(Mutex::new(Radio::default()));
        let mut host = Host::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut s = Scheduler::new(t, 1);
        assert!(shared.ready(ReadyWindow::new(at(0), ReceiverPolicy::Validation30s)));
        assert!(shared.offer(permit(&host, t, [26, 0])));
        host.replace_on_permit = Some((Arc::clone(&shared), permit(&host, at(5), [0, 26])));
        assert!(tick(&mut s, &shared, &mut grip, &mut host, t).unwrap());
        assert!(
            levels(&radio).is_empty(),
            "superseded slot must not be written"
        );
        // Replacement remains the newest only; 10ms updates while the
        // read-only vendor transaction is busy must still progress later.
        for ms in (10..=300).step_by(5) {
            if ms % 10 == 0 {
                let value = (ms / 10 % 25 + 1) as u8;
                assert!(shared.offer(permit(&host, at(ms), [value, 26 - value])));
            }
            radio.lock().unwrap().busy = matches!(ms, 0..=25 | 95..=125 | 200..=220);
            assert!(tick(&mut s, &shared, &mut grip, &mut host, at(ms)).unwrap());
        }
        {
            let r = radio.lock().unwrap();
            let writes: Vec<_> = r
                .writes
                .iter()
                .filter(|(level, _, _)| !level.is_zero())
                .collect();
            assert!(
                writes.len() >= 4,
                "live 10ms producer with temporary vendor contention must not starve"
            );
            for window in writes.windows(2) {
                assert!(window[1].1.duration_since(window[0].1) >= Duration::from_millis(50));
            }
            for (level, when, _) in writes {
                let latest = (when.duration_since(t).as_millis() / 10 % 25 + 1) as u8;
                assert_eq!(*level, GripLevel::new(latest, 26 - latest));
            }
        }
        shared.stop.store(true, Ordering::Release);
        let result = tick(&mut s, &shared, &mut grip, &mut host, at(305));
        assert!(!result.unwrap());
        assert!(finish(&shared, &mut grip, Ok(()), false).error.is_none());
        assert_eq!(radio.lock().unwrap().zero_attempts, 1);
    }

    /// Cross-process fixture for the real desktop monitor. No Capture,
    /// receiver paths, vendor/IG handles, or real hardware factory appear in
    /// this route. The only transport is Fake; both host IPC readers, the
    /// scheduler, DSP, reporting pipe and lease checks are production code.
    #[cfg(feature = "lab-receiver-grip")]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::win::flydigi_direct) fn host_ipc_test(
        name: &str,
        parent: u32,
        lease_name: &str,
        token: u64,
        parent_birth: u64,
        mode: &str,
    ) -> super::super::super::Result<()> {
        use super::super::super::{ipc::ReceiverSettingsLatch, report};
        let (policy, failure) = match mode {
            "normal" => (ReceiverPolicy::Validation30s, false),
            "failure" => (ReceiverPolicy::Validation30s, true),
            "daily-normal" => (ReceiverPolicy::DailyProcess15m, false),
            "daily-failure" => (ReceiverPolicy::DailyProcess15m, true),
            _ => return Err("FLYDIGI_RECEIVER_HOST_IPC_TEST_INVALID_ARGS".into()),
        };
        let purpose = policy.lease_purpose();
        if !purpose.valid_pair(name, lease_name, token) || parent_birth == 0 {
            return Err("FLYDIGI_RECEIVER_HOST_IPC_TEST_INVALID_ARGS".into());
        }
        let latch = ReceiverSettingsLatch::default();
        let mut producer = Session::open_for_direct(name, parent, parent_birth)?;
        producer.bind_receiver_settings(latch.clone());
        let lease = LeaseView::open(lease_name, purpose)?;
        let first = lease_checked(&lease, lease_name, token, parent_birth)?;
        let Some(_) = producer.startup_settings()? else {
            return Err("host IPC fixture stopped before startup".into());
        };
        let shared = Arc::new(Shared::default());
        let radio = Arc::new(Mutex::new(Radio::default()));
        let worker_shared = Arc::clone(&shared);
        let worker_radio = Arc::clone(&radio);
        let (opened, open_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let (finished, done) = mpsc::sync_channel::<Finished>(1);
        let name = name.to_owned();
        let worker_lease_name = lease_name.to_owned();
        let owner = thread::Builder::new()
            .name("synthetic-receiver-output".into())
            .spawn(move || {
                let setup = || -> super::super::super::Result<_> {
                    let mut session = Session::open_for_direct(&name, parent, parent_birth)?;
                    session.bind_receiver_settings(latch);
                    let mut authority = HostAuthority {
                        session,
                        lease: LeaseView::open(&worker_lease_name, purpose)?,
                        policy,
                        lease_name: worker_lease_name,
                        token,
                        parent_birth,
                        // The host process itself is a known synthetic target.
                        // Merely verify its exact PID+creation time, never capture it.
                        process: Some(super::super::super::audio::ProcessTarget::open(&format!(
                            "{parent}:{parent_birth}"
                        ))?),
                    };
                    let began = Instant::now();
                    let (settings, generation) = loop {
                        let (settings, generation) = authority.inspect()?;
                        if generation != first.endpoint_generation {
                            return Err("host IPC fixture endpoint changed".into());
                        }
                        if let Some(settings) = settings {
                            break (settings, generation);
                        }
                        if began.elapsed() >= SETTINGS_BUSY_LIMIT {
                            return Err("host IPC fixture startup settings busy".into());
                        }
                        thread::park_timeout(TICK);
                    };
                    let grip = DirectGripSession::start_with_owner(
                        Fake(worker_radio),
                        gate(&settings, true, u64::from(generation), true),
                        GripSessionConfig {
                            max_level: LOW_LEVEL,
                            ..Default::default()
                        },
                        Instant::now(),
                    )?;
                    // Exactly the same healthy event emitter as the real
                    // IdentityWatchdog::start. Reverting it to stderr reproduces
                    // RC22 against the actual Desktop monitor.
                    super::super::super::direct_vendor::receiver_grip::report_watchdog_started()?;
                    Ok((grip, authority, generation))
                };
                match setup() {
                    Ok((mut grip, mut authority, generation)) => {
                        if opened.send(Ok(())).is_err() {
                            worker_shared.stop.store(true, Ordering::Release);
                        }
                        let end = owner_loop(
                            &worker_shared,
                            &mut grip,
                            &mut authority,
                            generation,
                            false,
                        );
                        let _ = finished.send(end);
                    }
                    Err(e) => {
                        worker_shared.stop.store(true, Ordering::Release);
                        let _ = opened.send(Err(e.to_string()));
                        let _ = finished.send(Finished {
                            error: Some(e.to_string()),
                        });
                    }
                }
            })?;
        let run = (|| -> super::super::super::Result<(bool, bool)> {
            open_rx
                .recv_timeout(Duration::from_secs(2))?
                .map_err(|e| format!("host IPC fixture start: {e}"))?;
            // Use actual stdout report pump and playback generation handoff.
            report::control("AUDIO_ENDPOINT 1\tsynthetic-process:test.exe\tSynthetic".into())?;
            report::control("AUDIO_WAKE event".into())?;
            let start = Instant::now();
            if !shared.ready(ReadyWindow::new(start, policy)) {
                return Err("host IPC fixture ready revoked".into());
            }
            report::control(policy.ready_marker().into())?;
            report::control("READY".into())?;
            report::flush();
            // No input/capture APIs: deterministic synthetic 92Hz stereo
            // samples enter the real FlydigiLayers and lease-stamped slot.
            let mut dsp = FlydigiLayers::new(48_000);
            let mut sample = 0u64;
            let mut consumed = 0u64;
            let mut last_settings = None;
            let mut handoff = false;
            let mut heartbeat = false;
            let mut sent_failure = false;
            loop {
                let snapshot = match lease_checked(&lease, lease_name, token, parent_birth) {
                    Ok(s) => s,
                    Err("FLYDIGI_DIRECT_LEASE_REVOKED") if failure && sent_failure => {
                        break Ok((true, heartbeat));
                    }
                    Err(e) => return Err(e.into()),
                };
                if snapshot.endpoint_generation != first.endpoint_generation {
                    return Err("host IPC fixture lease generation changed".into());
                }
                heartbeat |= snapshot.host_tick != first.host_tick;
                if producer.wait_for_stop(0)? {
                    // Daily host invalidates lease before signaling stop.
                    // Observe actual revocation even when the event wins the
                    // scheduling race; a stop by itself is not this evidence.
                    if failure
                        && sent_failure
                        && matches!(
                            lease_checked(&lease, lease_name, token, parent_birth),
                            Err("FLYDIGI_DIRECT_LEASE_REVOKED")
                        )
                    {
                        break Ok((true, heartbeat));
                    }
                    return Err("host IPC fixture unexpected host stop".into());
                }
                if start.elapsed() >= Duration::from_secs(2) {
                    return Err(
                        "host IPC fixture timed out before expected handoff/revocation".into(),
                    );
                }
                let settings = producer.receiver_capture_settings()?;
                if last_settings != Some(settings) {
                    dsp.reset();
                    dsp.set_focus_effects(settings.focus_effects);
                    shared.barrier();
                    last_settings = Some(settings);
                }
                let ack = shared.consumed.load(Ordering::Acquire);
                if ack != consumed {
                    dsp.consume_peaks();
                    consumed = ack;
                }
                let now = Instant::now();
                let pcm = settings.playback_generation == 1;
                handoff |= pcm;
                if pcm {
                    for _ in 0..480 {
                        let x = (sample as f32 * (std::f32::consts::TAU * 92.0 / 48_000.0)).sin()
                            * 0.85;
                        sample += 1;
                        dsp.push_protected(
                            [x, x * 0.45],
                            [x, x * 0.45],
                            settings.playback_gain(1, false),
                            settings.grip,
                            0,
                        );
                    }
                }
                let requested = if pcm {
                    dsp.output_with_age(settings.grip, LOW_LEVEL, GripStyle::Clear, Duration::ZERO)
                } else {
                    [0, 0]
                };
                if !shared.offer(Permit {
                    levels: requested,
                    pcm_at: pcm.then_some(now),
                    produced_at: now,
                    source_at: pcm.then_some(now),
                    endpoint_at: now,
                    settings,
                    generation: snapshot.endpoint_generation,
                }) {
                    // On injected failure the owner may observe lease
                    // revocation before the PCM reader. Independently read
                    // the same real Windows mapping once more, not reopen.
                    if failure
                        && sent_failure
                        && matches!(
                            lease_checked(&lease, lease_name, token, parent_birth),
                            Err("FLYDIGI_DIRECT_LEASE_REVOKED")
                        )
                    {
                        break Ok((true, heartbeat));
                    }
                    return Err("host IPC fixture output owner stopped early".into());
                }
                let active = radio
                    .lock()
                    .unwrap()
                    .writes
                    .last()
                    .is_some_and(|v| !v.0.is_zero());
                if handoff && heartbeat && active && start.elapsed() >= Duration::from_millis(500) {
                    if failure && !sent_failure {
                        // Deliberate, synthetic *fatal* stderr, unlike the
                        // healthy STARTED event. Require actual host lease
                        // INVALID and original synthetic-owner zero, never
                        // set or fake INVALID from the child.
                        eprintln!(
                            "FLYDIGI_RECEIVER_WATCHDOG_STOP: FLYDIGI_RECEIVER_HOST_IPC_SYNTHETIC_FATAL"
                        );
                        sent_failure = true;
                    } else if !failure {
                        break Ok((false, heartbeat));
                    }
                }
                thread::sleep(Duration::from_millis(10));
            }
        })();
        // Normal fixture stops the fake owner only after observed endpoint
        // generation handoff, heartbeat and nonzero. For a fault, let the
        // independent owner observe *actual* host revocation first.
        if !matches!(run, Ok((true, _))) {
            shared.stop.store(true, Ordering::Release);
            owner.thread().unpark();
        }
        let outcome = done.recv_timeout(FINISH_LIMIT)?;
        owner
            .join()
            .map_err(|_| "host IPC fixture owner panicked")?;
        let (revoked, heartbeat) = run?;
        let r = radio.lock().unwrap();
        let nonzero = r.writes.iter().filter(|v| !v.0.is_zero()).count();
        let zero = r.writes.iter().filter(|v| v.0.is_zero()).count();
        if !heartbeat
            || nonzero == 0
            || zero == 0
            || !r.terminal
            || !r.writes.last().is_some_and(|v| v.0.is_zero())
            || r.writes
                .windows(2)
                .any(|v| v[0].2 != v[1].2 || v[0].0.is_zero() && v[1].0.is_zero())
            || r.zero_attempts as usize != zero
            || if revoked {
                // The producer independently observed INVALID above. Daily
                // host can signal its stop event before the owner's next
                // inspect; both terminal paths clear the original fake radio.
                let error = outcome.error.as_deref();
                error != Some("FLYDIGI_DIRECT_LEASE_REVOKED")
                    && !(policy == ReceiverPolicy::DailyProcess15m
                        && matches!(error, None | Some("FLYDIGI_RECEIVER_HOST_STOP")))
            } else {
                outcome.error.is_some()
            }
        {
            return Err(format!("host IPC fixture failed: nonzero={nonzero} zero={zero} heartbeat={heartbeat} revoked={revoked} owner={:?}",outcome.error).into());
        }
        // No physical output occurred, regardless of fake transport activity.
        report::control("FLYDIGI_GRIP_NO_OUTPUT".into())?;
        report::control(format!(
            "FLYDIGI_RECEIVER_HOST_IPC_TEST mode={mode} hardware=false synthetic_nonzero={nonzero} synthetic_zero={zero} lease_revoked={} terminal_zero=1 same_owner=true",
            if revoked { "yes" } else { "no" }
        ))?;
        report::flush();
        if revoked {
            // Allow the real monitor to observe INVALID and drain the summary
            // before child exit. This wait has no real transport/actuator.
            thread::sleep(Duration::from_millis(100));
            return Err("FLYDIGI_RECEIVER_HOST_IPC_SYNTHETIC_FATAL".into());
        }
        Ok(())
    }

    #[cfg_attr(test, test)]
    fn receiver_checked_process_pcm_dynamic_ten_seconds_without_replay() {
        checked_process_pcm_dynamic_model(false, false);
    }
    #[cfg_attr(test, test)]
    fn receiver_zero_position_checked_process_pcm_dynamic_until_thirty_second_deadline() {
        checked_process_pcm_dynamic_model(true, false);
    }
    #[cfg_attr(test, test)]
    fn receiver_zero_position_process_pcm_silence_then_late_dynamic_and_deadline() {
        checked_process_pcm_dynamic_model(true, true);
    }
    fn checked_process_pcm_dynamic_model(zero_position: bool, silence_window: bool) {
        const QUIET_START: u64 = 3_000;
        const QUIET_END: u64 = 5_000;
        use super::super::super::audio::{
            CaptureTimeline, SyntheticPacket, synthetic_process_batch,
        };
        use std::collections::HashSet;
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let shared = Shared::default();
        let radio = Arc::new(Mutex::new(Radio::default()));
        let mut host = Host::default();
        host.settings.playback_generation = 1;
        let mut grip = session(Arc::clone(&radio), &host, start);
        let mut scheduler = Scheduler::new(start, 1);
        assert!(shared.ready(ReadyWindow::new(start, ReceiverPolicy::Validation30s)));
        let mut timeline = if zero_position {
            CaptureTimeline::for_process_loopback()
        } else {
            CaptureTimeline::default()
        };
        let duration_ms = if zero_position { 29_995 } else { 10_500 };
        let mut front = FlydigiFront::new(44_100, &host.settings, true);
        let mut dsp = FlydigiLayers::new(44_100);
        let mut frames = Vec::new();
        const BASE_QPC: u64 = 10_000_000;
        timeline.barrier(BASE_QPC - 1);
        let mut last_capture = None::<Instant>;
        let mut pending = None::<Instant>;
        let mut consumed = 0u64;
        let mut fresh_batches = 0u32;
        let mut samples = 0u64;
        let mut requested = 0u32;
        let mut quiet_batches = 0u32;
        let mut fresh_pcm_at = Vec::new();
        let mut fresh_nonquiet_at = Vec::new();
        let amplitudes = [
            0.12, 0.30, 0.95, 0.18, 0.75, 0.45, 0.10, 0.85, 0.55, 0.23, 0.68,
        ];
        let jitter = [0i64, 1800, -2200, 3200, -3000, 1000];
        for ms in (0..=duration_ms).step_by(5) {
            let now = at(ms);
            if ms % 10 == 0 {
                // Mirror real PCM producer's ack/age handling: one latest
                // slot, oldest source timestamp persists until consume.
                let ack = shared.consumed.load(Ordering::Acquire);
                if ack != consumed {
                    dsp.consume_peaks();
                    pending = None;
                    consumed = ack;
                }
                if pending.is_some_and(|at| !source_fresh(at, now, WASAPI_MAX_SOURCE_AGE)) {
                    dsp.reset();
                    front.reset(&host.settings, true);
                    shared.barrier();
                    pending = None;
                    last_capture = None;
                }
                let idx = (ms / 100) as usize % amplitudes.len();
                let quiet = silence_window && (QUIET_START..QUIET_END).contains(&ms);
                let qpc = (BASE_QPC as i64
                    + ms as i64 * 10_000
                    + if zero_position {
                        jitter[(ms / 10) as usize % jitter.len()]
                    } else {
                        0
                    }) as u64;
                let qpc_now = BASE_QPC + ms * 10_000 + 100_000;
                let block = synthetic_process_batch(
                    SyntheticPacket {
                        frames: 441,
                        position: if zero_position { 0 } else { (ms / 10) * 441 },
                        sample_offset: (ms / 10) * 441,
                        qpc,
                        flags: if quiet {
                            windows::Win32::Media::Audio::AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
                        } else {
                            0
                        },
                        amplitude: [amplitudes[idx], amplitudes[(idx + 4) % amplitudes.len()]],
                    },
                    qpc_now,
                    &mut timeline,
                    &mut frames,
                )
                .unwrap();
                if zero_position && ms < 30 {
                    assert!(block.reset);
                    assert_eq!(block.stats.reject_position_qualification, 1);
                    assert!(frames.is_empty());
                    dsp.reset();
                    front.reset(&host.settings, true);
                    shared.barrier();
                    last_capture = None;
                    pending = None;
                } else {
                    assert!(
                        !block.reset,
                        "fresh contiguous 44.1kHz stream discarded at {ms}ms"
                    );
                    assert_eq!(block.stats.accepted_frames, 441);
                    assert_eq!(block.oldest_packet_100ns, Some(qpc));
                    if quiet {
                        assert_eq!(block.stats.silent_packets, 1);
                        assert!(frames.iter().all(|f| *f == [0., 0.]));
                        quiet_batches += 1;
                    }
                }
                let source_at = block
                    .oldest_packet_100ns
                    .and_then(|v| now.checked_sub(Duration::from_nanos((qpc_now - v) * 100)));

                let mut processed = 0usize;
                for &frame in &frames {
                    processed += front
                        .push(frame, &host.settings, |raw, output, muted| {
                            dsp.push_protected(raw, output, 1., host.settings.grip, muted)
                        })
                        .unwrap();
                }
                if processed > 0 {
                    fresh_batches += 1;
                    samples += processed as u64;
                    last_capture = Some(now);
                    fresh_pcm_at.push(now);
                    if !quiet {
                        fresh_nonquiet_at.push(now);
                    }
                }
                if let Some(source_at) = source_at {
                    pending = Some(pending.map_or(source_at, |old| old.min(source_at)));
                }
                let source_at = pending;
                let expired =
                    source_at.is_none_or(|at| !source_fresh(at, now, WASAPI_MAX_SOURCE_AGE));
                let levels = dsp.output_with_age(
                    host.settings.grip,
                    LOW_LEVEL,
                    GripStyle::Clear,
                    if expired {
                        Duration::from_millis(50)
                    } else {
                        last_capture.map_or(Duration::from_millis(50), |at| {
                            now.saturating_duration_since(at)
                        })
                    },
                );
                if levels != [0, 0] {
                    requested += 1;
                }
                assert!(shared.offer(Permit {
                    levels,
                    pcm_at: last_capture,
                    produced_at: now,
                    source_at,
                    endpoint_at: at(ms / 750 * 750),
                    generation: 1,
                    settings: host.settings
                }));
            }
            // Model the independently observed ~20ms INFO/UID transaction
            // each 200ms; no write retry/backlog or bypass of authority.
            radio.lock().unwrap().busy = ms % 200 < 20;
            assert!(tick(&mut scheduler, &shared, &mut grip, &mut host, now).unwrap());
        }
        let expected_min = if zero_position { 2995 } else { 1000 };
        assert!(
            fresh_batches >= expected_min,
            "fresh_batches={fresh_batches}"
        );
        assert!(
            samples >= u64::from(expected_min) * 441
                && requested >= expected_min - if silence_window { 250 } else { 0 },
            "samples={samples} requested={requested}"
        );
        let r = radio.lock().unwrap();
        let writes: Vec<_> = r.writes.iter().filter(|v| !v.0.is_zero()).collect();
        let distinct: HashSet<_> = writes.iter().map(|v| (v.0.left, v.0.right)).collect();
        let buckets: HashSet<_> = writes
            .iter()
            .map(|v| v.1.duration_since(start).as_secs())
            .collect();
        let quiet_clear = r.writes.iter().position(|w| {
            w.0.is_zero() && (at(QUIET_START)..=at(QUIET_START + 250)).contains(&w.1)
        });
        let has_fresh_pcm =
            |times: &[Instant], stamp: Instant| {
                times.iter().rev().find(|&&t| t <= stamp).is_some_and(|&t| {
                    stamp.saturating_duration_since(t) < Duration::from_millis(50)
                })
            };
        let max_gap = writes
            .windows(2)
            // Exempt only the exact pair straddling a real quiet clear and
            // the declared silence window, with fresh accepted PCM at both
            // ends. A missing early/late active span is not silence.
            .filter(|w| {
                !(silence_window
                    && quiet_clear.is_some_and(|i| w[0].1 <= r.writes[i].1)
                    && w[0].1 >= at(QUIET_START - 250)
                    && (at(QUIET_END)..=at(QUIET_END + 250)).contains(&w[1].1)
                    && has_fresh_pcm(&fresh_pcm_at, w[0].1)
                    && has_fresh_pcm(&fresh_nonquiet_at, w[1].1))
            })
            .map(|w| w[1].1.duration_since(w[0].1))
            .max()
            .unwrap_or_default();
        let span = writes
            .last()
            .zip(writes.first())
            .map_or(Duration::ZERO, |(last, first)| {
                last.1.duration_since(first.1)
            });
        assert!(
            writes.len() >= if zero_position { 200 } else { 75 }
                && distinct.len() >= 8
                && buckets.len()
                    >= if silence_window {
                        27
                    } else if zero_position {
                        29
                    } else {
                        10
                    }
                && span >= Duration::from_secs(if zero_position { 29 } else { 10 })
                && max_gap <= Duration::from_millis(250),
            "synthetic dynamic model starved: writes={} distinct={} buckets={} span_ms={} max_gap_ms={}",
            writes.len(),
            distinct.len(),
            buckets.len(),
            span.as_millis(),
            max_gap.as_millis()
        );
        assert!(
            writes
                .windows(2)
                .all(|v| v[1].1.duration_since(v[0].1) >= Duration::from_millis(50))
        );
        assert!(
            writes
                .iter()
                .all(|v| v.0.left <= LOW_LEVEL && v.0.right <= LOW_LEVEL)
        );
        let late_changes = writes.iter().filter(|w| w.1 >= at(21_000)).count();
        if silence_window {
            // Mirror the accepted real case's quiet interval and later
            // dynamic output, without using any of its recorded PCM.
            assert_eq!(quiet_batches, (QUIET_END - QUIET_START) as u32 / 10);
            let quiet_zero_index = quiet_clear.expect("silent PCM must clear the original owner");
            // Once the zero is written, forbid *any* later nonzero through
            // the entire quiet interval, including the release window.
            assert!(
                !r.writes[quiet_zero_index + 1..]
                    .iter()
                    .any(|w| { !w.0.is_zero() && w.1 < at(QUIET_END) }),
                "silent owner replayed nonzero after clear"
            );
            assert!(writes.iter().any(|w| {
                (at(QUIET_END)..=at(QUIET_END + 250)).contains(&w.1)
                    && has_fresh_pcm(&fresh_nonquiet_at, w.1)
            }));
            let late_distinct: HashSet<_> = writes
                .iter()
                .filter(|w| w.1 >= at(21_000))
                .map(|w| (w.0.left, w.0.right))
                .collect();
            assert!(late_changes >= 100 && late_distinct.len() >= 8);
            assert_eq!(
                r.zero_attempts, 1,
                "silence should clear the owned output once"
            );
        }
        let write_count = writes.len();
        let distinct_count = distinct.len();
        let previous_zero_attempts = r.zero_attempts;
        drop(r);
        // Normal stop, no rearm, no physical evidence implied.
        if zero_position {
            // Actual 30s owner deadline, fresh source still available;
            // deadline wins and does not extend to a new generation.
            assert!(!tick(&mut scheduler, &shared, &mut grip, &mut host, at(30_000)).unwrap());
        } else {
            shared.stop.store(true, Ordering::Release);
            assert!(!tick(&mut scheduler, &shared, &mut grip, &mut host, at(10_510)).unwrap());
        }
        assert!(finish(&shared, &mut grip, Ok(()), false).error.is_none());
        let r = radio.lock().unwrap();
        assert_eq!(r.writes.last().unwrap().0, GripLevel::ZERO);
        assert_eq!(previous_zero_attempts, u32::from(silence_window));
        assert_eq!(r.zero_attempts, previous_zero_attempts + 1);
        assert!(r.terminal);
        assert!(r.writes.iter().all(|w| w.2 == r.writes[0].2));
        assert!(!shared.offer(permit(&host, at(30_001), [26, 26])));
        let marker = if silence_window {
            "receiver_zero_position_silence_process_pcm_selftest"
        } else if zero_position {
            "receiver_zero_position_process_pcm_selftest"
        } else {
            "receiver_dynamic_process_pcm_selftest"
        };
        println!(
            "{marker}=passed hardware=false fresh_batches={fresh_batches} processed_frames={samples} nonzero_changes={write_count} distinct={distinct_count} span_ms={} max_gap_ms={}",
            span.as_millis(),
            max_gap.as_millis()
        );
        if silence_window {
            println!(
                "receiver_zero_position_silence_evidence hardware=false quiet_batches={quiet_batches} late_changes={late_changes} quiet_zero=1 final_zero=1"
            );
        }
    }

    #[cfg_attr(test, test)]
    fn receiver_daily_ready_origin_never_delays_no_producer_timeout_or_renews() {
        let t = Instant::now();
        for busy in [false, true] {
            let shared = Shared::default();
            let radio = Arc::new(Mutex::new(Radio::default()));
            let mut host = Host::default();
            let mut grip = session(Arc::clone(&radio), &host, t);
            let mut scheduler = Scheduler::new(t, 1);
            let window =
                ReadyWindow::new(t + Duration::from_secs(2), ReceiverPolicy::DailyProcess15m);
            assert_eq!(
                window.deadline - window.started_at,
                Duration::from_secs(900)
            );
            assert!(shared.ready(window));
            assert!(!shared.ready(ReadyWindow::new(
                t + Duration::from_secs(3),
                ReceiverPolicy::DailyProcess15m
            )));
            assert!(!shared.ready(ReadyWindow::new(t, ReceiverPolicy::Validation30s)));
            let at = |ms| window.started_at + Duration::from_millis(ms);
            assert!(tick(&mut scheduler, &shared, &mut grip, &mut host, at(0)).unwrap());
            // Busy can arise after READY; it must never permit old PCM.
            host.settings_busy = busy;
            assert!(tick(&mut scheduler, &shared, &mut grip, &mut host, at(99)).unwrap());
            let result = tick(&mut scheduler, &shared, &mut grip, &mut host, at(100));
            assert!(matches!(&result,Err(e) if e.to_string().contains("PCM_PRODUCER_STALE")));
            let done = finish(&shared, &mut grip, result.map(|_| ()), false);
            assert!(done.error.is_some());
            assert!(levels(&radio).is_empty());
            assert_eq!(radio.lock().unwrap().zero_attempts, 0);
            assert!(!shared.offer(permit(&host, at(101), [26, 26])));
        }
    }

    #[cfg_attr(test, test)]
    fn receiver_daily_owner_virtual_full_fifteen_minutes_preserves_pacing_cap_and_terminal_zero() {
        let t = Instant::now();
        let shared = Shared::default();
        let radio = Arc::new(Mutex::new(Radio::default()));
        let mut host = Host::default();
        let mut grip = session(Arc::clone(&radio), &host, t);
        let mut scheduler = Scheduler::new(t, 1);
        let window = ReadyWindow::new(t, ReceiverPolicy::DailyProcess15m);
        assert!(shared.ready(window));
        // Fresh synthetic producer permits at the actual 10ms PCM cadence.
        // The same 50ms completion-paced scheduler covers the whole 900s.
        // Deliberately include >26 requested levels and changing L/R output.
        for ms in (0u64..900_000).step_by(10) {
            let now = t + Duration::from_millis(ms);
            let k = (ms / 50) % 24;
            let levels = [(3 + k * 3) as u8, (73 - k * 3) as u8];
            assert!(shared.offer(permit(&host, now, levels)));
            assert!(
                tick(&mut scheduler, &shared, &mut grip, &mut host, now).unwrap(),
                "{ms}ms"
            );
            if ms == 31_000 {
                assert!(grip.last_confirmed_output().left > 0);
                assert!(!shared.ready(ReadyWindow::new(now, ReceiverPolicy::DailyProcess15m)));
            }
        }
        // Even a perfectly fresh host/PCM cannot renew the absolute owner boundary.
        assert!(shared.offer(permit(&host, window.deadline, [26, 26])));
        assert!(
            !tick(
                &mut scheduler,
                &shared,
                &mut grip,
                &mut host,
                window.deadline
            )
            .unwrap()
        );
        assert!(finish(&shared, &mut grip, Ok(()), false).error.is_none());
        let r = radio.lock().unwrap();
        let nonzero = &r.writes[..r.writes.len() - 1];
        assert!(nonzero.len() > 8000);
        assert!(nonzero.last().unwrap().1 > t + Duration::from_secs(899));
        assert!(
            nonzero
                .iter()
                .all(|w| !w.0.is_zero() && w.0.left <= LOW_LEVEL && w.0.right <= LOW_LEVEL)
        );
        assert!(
            nonzero
                .windows(2)
                .all(|w| w[1].1 - w[0].1 >= Duration::from_millis(50))
        );
        assert!(r.writes.iter().all(|w| w.2 == r.writes[0].2));
        assert_eq!(r.writes.last().unwrap().0, GripLevel::ZERO);
        assert_eq!(r.zero_attempts, 1);
        assert!(r.terminal);
        assert!(!shared.offer(permit(
            &host,
            window.deadline + Duration::from_millis(10),
            [26, 26]
        )));
        assert!(!shared.ready(ReadyWindow::new(
            window.deadline,
            ReceiverPolicy::DailyProcess15m
        )));
        println!(
            "receiver_daily_virtual_fifteen_minute_selftest=passed hardware=false nonzero_writes={} max_level={} hard_deadline_secs=900 terminal_zero=1",
            nonzero.len(),
            LOW_LEVEL
        );
    }

    #[cfg_attr(test, test)]
    fn receiver_daily_owner_after_thirty_seconds_lost_authority_stops_without_rearm() {
        let t = Instant::now();
        for reason in 0..7 {
            let shared = Shared::default();
            let radio = Arc::new(Mutex::new(Radio::default()));
            let mut host = Host::default();
            let now = t + Duration::from_secs(31);
            let mut grip = session(Arc::clone(&radio), &host, now);
            let mut scheduler = Scheduler::new(now, 1);
            assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::DailyProcess15m)));
            assert!(shared.offer(permit(&host, now, [26, 5])));
            assert!(tick(&mut scheduler, &shared, &mut grip, &mut host, now).unwrap());
            let next = now + Duration::from_millis(50);
            assert!(shared.offer(permit(&host, next, [5, 26])));
            match reason {
                0 => host.alive = false,
                1 => host.lease_valid = false,
                2 => host.process_alive = false,
                3 => host.generation = 2,
                4 => radio.lock().unwrap().expire_at = Some(next),
                5 => shared.stop.store(true, Ordering::Release),
                6 => host.settings.grip_enabled = false,
                _ => unreachable!(),
            }
            let result = tick(&mut scheduler, &shared, &mut grip, &mut host, next);
            assert!(!matches!(result, Ok(true)), "{reason}");
            let _ = finish(&shared, &mut grip, result.map(|_| ()), false);
            assert_eq!(levels(&radio), [GripLevel::new(26, 5), GripLevel::ZERO]);
            assert_eq!(radio.lock().unwrap().zero_attempts, 1);
            assert!(!shared.offer(permit(
                &Host::default(),
                next + Duration::from_millis(50),
                [26, 26]
            )));
        }
    }

    #[cfg_attr(test, test)]
    fn receiver_daily_explicit_stop_finishes_only_after_original_zero_and_never_masks_uncertainty()
    {
        let t = Instant::now();
        for uncertain in [false, true] {
            let shared = Shared::default();
            let radio = Arc::new(Mutex::new(Radio::default()));
            let mut host = Host::default();
            let mut grip = session(Arc::clone(&radio), &host, t);
            let mut scheduler = Scheduler::new(t, 1);
            assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::DailyProcess15m)));
            assert!(shared.offer(permit(&host, t, [26, 5])));
            assert!(tick(&mut scheduler, &shared, &mut grip, &mut host, t).unwrap());
            radio.lock().unwrap().uncertain = uncertain;
            let end = finish_with(
                &shared,
                &mut grip,
                Err("FLYDIGI_DIRECT_LEASE_REVOKED".into()),
                false,
                |e| {
                    // Classification runs after terminal stop/zero, not before.
                    let r = radio.lock().unwrap();
                    assert!(r.terminal);
                    assert_eq!(r.zero_attempts, 1);
                    expected_receiver_stop(ReceiverPolicy::DailyProcess15m, e, true, true)
                },
            );
            assert!(end.error.is_some() == uncertain);
            if uncertain {
                assert!(end.error.unwrap().contains("CLEAR_UNCONFIRMED"));
            } else {
                assert_eq!(levels(&radio), [GripLevel::new(26, 5), GripLevel::ZERO]);
            }
            assert!(!shared.offer(permit(&host, t + Duration::from_millis(10), [26, 26])));
        }
    }

    #[cfg_attr(test, test)]
    fn receiver_terminal_stop_concurrent_observer_fault_cannot_be_normalized_and_zero_remains_unique()
     {
        // Active owner, explicit live-host stop, actual concurrent synthetic
        // read-only watcher. Exercise fault before zero, during zero, and
        // after zero but before the terminal verdict is published.
        for case in 0..6 {
            let t = Instant::now();
            let shared = Shared::default();
            let radio = Arc::new(Mutex::new(Radio::default()));
            let mut host = Host::default();
            let mut grip = session(Arc::clone(&radio), &host, t);
            let mut scheduler = Scheduler::new(t, 1);
            assert!(shared.ready(ReadyWindow::new(t, ReceiverPolicy::DailyProcess15m)));
            if case != 5 {
                assert!(shared.offer(permit(&host, t, [26, 5])));
                assert!(tick(&mut scheduler, &shared, &mut grip, &mut host, t).unwrap());
            }
            let mut worker = None;
            let code = match case {
                0 => None,
                1 => Some("FLYDIGI_RECEIVER_REPAIRED"),
                2 => Some("FLYDIGI_RECEIVER_PNP_STALE"),
                3 => Some("FLYDIGI_RECEIVER_MONITOR_STOP"),
                4 => Some("FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED"),
                5 => Some("FLYDIGI_RECEIVER_UID_STALE"),
                _ => unreachable!(),
            };
            if let Some(code) = code {
                let (start, go) = mpsc::channel();
                let (done, ack) = mpsc::channel();
                let thread_radio = Arc::clone(&radio);
                worker = Some(thread::spawn(move || {
                    go.recv().unwrap();
                    let mut r = thread_radio.lock().unwrap();
                    if case == 1 {
                        assert!(!r.terminal);
                        assert_eq!(r.zero_attempts, 0);
                    }
                    if case >= 2 {
                        assert!(r.terminal);
                    }
                    if case == 2 {
                        assert_eq!(r.zero_attempts, 0);
                    }
                    if case == 3 {
                        assert_eq!(r.writes.last().unwrap().0, GripLevel::ZERO);
                    }
                    if case == 4 {
                        assert_eq!(r.zero_attempts, 1);
                    }
                    if case == 5 {
                        assert!(r.writes.is_empty());
                    }
                    r.terminal_fault =
                        Some(session_error(code, "synthetic asynchronous terminal fault"));
                    drop(r);
                    done.send(()).unwrap();
                }));
                match case {
                    1 => {
                        start.send(()).unwrap();
                        ack.recv_timeout(Duration::from_secs(1)).unwrap();
                    }
                    2 => radio.lock().unwrap().zero_race = Some((start, ack)),
                    3..=5 => radio.lock().unwrap().after_zero_race = Some((start, ack)),
                    _ => unreachable!(),
                }
                if case == 4 {
                    radio.lock().unwrap().uncertain = true;
                }
            }
            let end = finish_with(
                &shared,
                &mut grip,
                Err("FLYDIGI_DIRECT_LEASE_REVOKED".into()),
                false,
                |e| expected_receiver_stop(ReceiverPolicy::DailyProcess15m, e, true, true),
            );
            if let Some(worker) = worker {
                worker.join().unwrap();
            }
            if let Some(code) = code {
                assert_eq!(grip.terminal_fault().unwrap().code(), code);
                if case == 4 {
                    assert!(end.error.unwrap().contains("CLEAR_UNCONFIRMED"));
                    assert!(grip.zero_uncertain());
                } else {
                    assert!(end.error.unwrap().starts_with(code));
                }
                assert_eq!(grip.state(), SessionState::Faulted);
            } else {
                assert!(end.error.is_none());
                assert_eq!(grip.state(), SessionState::Stopped);
            }
            // Calling stop a second time cannot reopen, re-read or re-zero.
            grip.stop(t + Duration::from_millis(1));
            let r = radio.lock().unwrap();
            assert_eq!(r.terminal_checks, 1);
            assert_eq!(r.zero_attempts, u32::from(case != 5));
            if case == 4 {
                assert_eq!(r.writes.len(), 1);
            } else if case == 5 {
                assert!(r.writes.is_empty());
            } else {
                assert_eq!(
                    r.writes.iter().map(|w| w.0).collect::<Vec<_>>(),
                    [GripLevel::new(26, 5), GripLevel::ZERO]
                );
            }
            assert!(!shared.offer(permit(&host, t + Duration::from_millis(10), [26, 26])));
        }
        println!(
            "receiver_terminal_stop_race_selftest=passed hardware=false zero_priority=true fault_preserved=true"
        );
    }

    #[cfg_attr(test, test)]
    fn receiver_late_producer_stop_cannot_reclassify_prior_owner_fault() {
        let owner_err = Finished {
            error: Some("FLYDIGI_DIRECT_LEASE_REVOKED".into()),
        };
        let error = classify_final_result(
            Some(&owner_err),
            Err("FLYDIGI_DIRECT_LEASE_REVOKED".into()),
            |_| panic!("late producer must not classify owner failure"),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "FLYDIGI_DIRECT_LEASE_REVOKED");
        let watchdog = Finished {
            error: Some("FLYDIGI_RECEIVER_REPAIRED".into()),
        };
        assert!(
            classify_final_result(Some(&watchdog), Ok(()), |_| true)
                .unwrap_err()
                .to_string()
                .contains("REPAIRED")
        );
        let owner_ok = Finished { error: None };
        assert!(
            classify_final_result(
                Some(&owner_ok),
                Err("FLYDIGI_RECEIVER_HOST_STOP".into()),
                |e| expected_receiver_stop(ReceiverPolicy::DailyProcess15m, e, true, true)
            )
            .is_ok()
        );
        assert!(
            classify_final_result(Some(&owner_ok), Err("AUDIO_PROCESS_EXITED".into()), |e| {
                expected_receiver_stop(ReceiverPolicy::DailyProcess15m, e, true, true)
            })
            .is_err()
        );
        assert!(classify_final_result(None, Ok(()), |_| true).is_err());
    }

    // Compiled only into the explicitly gated lab executable. This invokes
    // exactly the same synthetic scheduler/transport tests as cargo test,
    // including a real concurrent freeze. It never opens a Windows device.
    #[cfg(feature = "lab-receiver-grip")]
    pub(in crate::win::flydigi_direct) fn software_self_test() {
        receiver_output_owner_real_thread_zeros_while_producer_frozen_950ms();
        receiver_output_owner_hard_deadline_and_host_device_loss_are_terminal();
        receiver_output_owner_latest_slot_never_renews_stale_pcm_or_replays_revoked_settings();
        receiver_output_owner_uncertain_cancel_never_overlaps_zero_or_reopens();
        receiver_output_owner_final_permit_rechecks_absolute_deadline_endpoint_and_host();
        receiver_output_owner_settings_contention_holds_zero_with_fresh_pcm_only_recovery();
        receiver_output_owner_high_rate_publication_does_not_starve_paced_latest_output();
        receiver_checked_process_pcm_dynamic_ten_seconds_without_replay();
        receiver_zero_position_checked_process_pcm_dynamic_until_thirty_second_deadline();
        receiver_zero_position_process_pcm_silence_then_late_dynamic_and_deadline();
        receiver_daily_owner_real_thread_zeros_while_producer_frozen_950ms();
        receiver_daily_ready_origin_never_delays_no_producer_timeout_or_renews();
        receiver_daily_owner_virtual_full_fifteen_minutes_preserves_pacing_cap_and_terminal_zero();
        receiver_daily_owner_after_thirty_seconds_lost_authority_stops_without_rearm();
        receiver_daily_explicit_stop_finishes_only_after_original_zero_and_never_masks_uncertainty(
        );
        receiver_terminal_stop_concurrent_observer_fault_cannot_be_normalized_and_zero_remains_unique();
        receiver_late_producer_stop_cannot_reclassify_prior_owner_fault();
    }
}
