// SPDX-License-Identifier: GPL-3.0-only
//! Strict wireless APEX5 receiver ownership. Pulse/diagnostic entrypoints are lab-only.
//! Independent implementation of V2 protocol facts: OpenFlydigi 94cb58e
//! PROTOCOL.md §7/11 and docs/research/devices.md (actual receiver INFO);
//! SDL release-3.4.0 V2 rumble; ApexSenseBridge #47 actual Windows receiver.
//! A command reply is not proof of physical output or physical neutralization.
use super::*;
use crate::win::direct_grip::OutputTransport;
#[cfg(any(test, feature = "lab-receiver-grip"))]
use crate::win::direct_grip::{DirectGripSession, GripSessionConfig, SessionGate, SessionState};
#[cfg(feature = "receiver-runtime")]
use crate::win::direct_grip::{GripOwnerFactory, GripTarget};

const CMD_UID: u8 = 4;
const INPUT_TTL: Duration = Duration::from_millis(250);
#[cfg(feature = "receiver-runtime")]
const STARTUP_MOTION_WINDOW: Duration = Duration::from_secs(3);
#[cfg(feature = "receiver-runtime")]
const MAX_ACK_WAIT: Duration = Duration::from_millis(65);
type Uid = [u8; 13];
type ProbeResult<T> = std::result::Result<T, ProbeError>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct ReceiverIdentity(Uid);

fn receiver_info(frame: &[u8; REPORT_BYTES]) -> ProbeResult<()> {
    if frame[..8] != [4, 0x5a, 0xa5, 1, 1, 0, 128, 2] || frame[16..18] != [0x70, 0x45] {
        return Err(error(
            "FLYDIGI_RECEIVER_INFO",
            "not exact connected APEX 5 type 128 wireless (2), FW 7.0.4.5",
        ));
    }
    Ok(())
}
fn uid_request() -> [u8; REPORT_BYTES] {
    let mut f = build_info_request();
    f[3] = CMD_UID;
    f[5] = CMD_UID + 2;
    f
}
fn uid_response(f: &[u8; REPORT_BYTES]) -> ProbeResult<ReceiverIdentity> {
    if f[..6] != [4, 0x5a, 0xa5, CMD_UID, 1, 0] {
        return Err(error("FLYDIGI_RECEIVER_UID", "not a single UID reply"));
    }
    let uid: Uid = f[6..19].try_into().expect("fixed UID size");
    if uid == [0; 13] || uid == [0xff; 13] {
        return Err(error("FLYDIGI_RECEIVER_UID", "missing controller UID"));
    }
    Ok(ReceiverIdentity(uid))
}
// APEX5 receiver zero-only observation: prefix 04 5A A5 12 01 00 00.
// The generic ParseAckData convention does not establish 0x12 semantics.
// Payload byte 0 is a receipt observation, never physical execution evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GripReceipt {
    PayloadZeroUnknown,
    PayloadOneGenericPositive,
    // Observed once for separately tested right-only 26 on this exact receiver.
    PayloadRight26Candidate,
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl GripReceipt {
    fn payload(self) -> u8 {
        match self {
            Self::PayloadZeroUnknown => 0,
            Self::PayloadOneGenericPositive => 1,
            Self::PayloadRight26Candidate => 26,
        }
    }
}
fn parse_grip_reply(f: &[u8; REPORT_BYTES], requested: GripLevel) -> ProbeResult<GripReceipt> {
    if f[..6] != [4, 0x5a, 0xa5, 0x12, 1, 0] {
        return Err(error(
            "FLYDIGI_RECEIVER_REPLY_SHAPE",
            "unexpected grip response header, frame count or index",
        ));
    }
    match f[6] {
        0 => Ok(GripReceipt::PayloadZeroUnknown),
        1 => Ok(GripReceipt::PayloadOneGenericPositive),
        26 if requested.left == 0 && requested.right == LOW_LEVEL => {
            Ok(GripReceipt::PayloadRight26Candidate)
        }
        _ => Err(error(
            "FLYDIGI_RECEIVER_REPLY_PAYLOAD",
            "unexpected grip reply payload byte 0",
        )),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(any(test, feature = "lab-receiver-grip"))]
enum ReplyPolicy {
    Strict,
    ExperimentalUnknown,
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl ReplyPolicy {
    fn validate(self, receipt: GripReceipt) -> ProbeResult<GripReceipt> {
        if self == Self::Strict && receipt != GripReceipt::PayloadOneGenericPositive {
            return Err(error(
                "FLYDIGI_RECEIVER_ACK",
                "matching grip reply payload0=0, execution unknown; strict pulse refused",
            ));
        }
        Ok(receipt)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(any(test, feature = "lab-receiver-grip"))]
struct PulseReceipts {
    prezero: GripReceipt,
    pulse: GripReceipt,
    zero: GripReceipt,
}

fn changed(a: [u16; 2], b: [u16; 2]) -> bool {
    a.iter().zip(b).any(|(a, b)| a.abs_diff(b) >= 2048)
}

#[cfg(feature = "receiver-runtime")]
#[derive(Default)]
struct MotionEvidence {
    first: Option<[u16; 2]>,
    reports: u32,
    timeouts: u32,
}
#[cfg(feature = "receiver-runtime")]
impl MotionEvidence {
    fn observed(&mut self, xy: [u16; 2]) -> bool {
        self.reports = self.reports.saturating_add(1);
        let moved = self.first.is_some_and(|first| changed(first, xy));
        self.first.get_or_insert(xy);
        moved
    }
    fn failure(&self) -> ProbeError {
        error(
            if self.reports == 0 {
                "FLYDIGI_RECEIVER_INPUT_NO_REPORT"
            } else {
                "FLYDIGI_RECEIVER_INPUT_NO_MOTION"
            },
            format!(
                "post-flush mapped reports={} timeouts={}; left-stick movement not verified",
                self.reports, self.timeouts
            ),
        )
    }
}

// Only the host's already authorized session can supply this callback. It is
// borrowed for the initial proof; the running owner retains no callback or new
// authority. The laboratory one-shot path remains independently bounded.
#[cfg(feature = "receiver-runtime")]
type StartupGuard<'a> = dyn FnMut() -> super::super::Result<()> + 'a;
#[cfg(feature = "receiver-runtime")]
fn startup_guard(check: &mut StartupGuard<'_>) -> ProbeResult<()> {
    check().map_err(|e| error("FLYDIGI_RECEIVER_STARTUP_REVOKED", e.to_string()))
}
#[cfg(feature = "receiver-runtime")]
pub(in crate::win) fn startup_stage(phase: &'static str) -> ProbeResult<()> {
    super::super::report::control(format!("FLYDIGI_RECEIVER_STARTUP_STAGE {phase}")).map_err(|_| {
        error(
            "FLYDIGI_RECEIVER_STARTUP_REPORT",
            "stage reporting unavailable",
        )
    })
}
#[cfg(feature = "receiver-runtime")]
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "GetTickCount"]
    fn receiver_startup_tick() -> u32;
}
#[cfg(feature = "receiver-runtime")]
fn startup_motion_stage(tick: u32) -> ProbeResult<()> {
    super::super::report::control(format!(
        "FLYDIGI_RECEIVER_STARTUP_STAGE motion-window {tick} 3000"
    ))
    .map_err(|_| {
        error(
            "FLYDIGI_RECEIVER_STARTUP_REPORT",
            "motion-window reporting unavailable",
        )
    })
}
#[cfg(feature = "receiver-runtime")]
fn startup_context(phase: &'static str, e: ProbeError) -> ProbeError {
    error(e.code(), format!("startup phase={phase}; {}", e.detail))
}

const RECEIVER_IDENTITY_TTL: Duration = Duration::from_millis(500);
#[cfg(feature = "receiver-runtime")]
const RECEIVER_IDENTITY_CHECK: Duration = Duration::from_millis(200);
const RECEIVER_PNP_TTL: Duration = Duration::from_millis(250);
#[cfg(feature = "receiver-runtime")]
const RECEIVER_PNP_CHECK: Duration = Duration::from_millis(100);
#[cfg(feature = "receiver-runtime")]
const RECEIVER_QUERY_WRITE_MS: u32 = 30;
#[cfg(feature = "receiver-runtime")]
const RECEIVER_QUERY_READ_MS: u32 = 65;
#[cfg(feature = "receiver-runtime")]
const RECEIVER_QUERY_CANCEL_MS: u32 = 15;
#[cfg(feature = "receiver-runtime")]
const RECEIVER_ZERO_LOCK: Duration = Duration::from_millis(130);

/// The paired UID is session-local. A stale input, expired identity, changed
/// pairing or revoked monitor permanently closes this session's proof.
struct ContinuityProof {
    uid: ReceiverIdentity,
    identity_at: Instant,
    live: bool,
}
impl ContinuityProof {
    fn new(uid: ReceiverIdentity, identity_at: Instant) -> Self {
        Self {
            uid,
            identity_at,
            live: true,
        }
    }
    fn check(&mut self, now: Instant, input_at: Option<Instant>) -> ProbeResult<()> {
        if !self.live {
            return Err(error(
                "FLYDIGI_RECEIVER_CONTINUITY",
                "receiver proof already terminal; never reopen",
            ));
        }
        let input_age = input_at.and_then(|at| now.checked_duration_since(at));
        let uid_age = now.checked_duration_since(self.identity_at);
        let problem = if !input_age.is_some_and(|age| age < INPUT_TTL) {
            Some(error(
                "FLYDIGI_RECEIVER_INPUT_STALE",
                format!(
                    "mapped input age ms={:?}, UID age ms={:?}; do not reopen",
                    input_age.map(|v| v.as_millis()),
                    uid_age.map(|v| v.as_millis())
                ),
            ))
        } else if !uid_age.is_some_and(|age| age < RECEIVER_IDENTITY_TTL) {
            Some(error(
                "FLYDIGI_RECEIVER_UID_STALE",
                format!(
                    "UID proof age ms={:?}, mapped input age ms={:?}; do not reopen",
                    uid_age.map(|v| v.as_millis()),
                    input_age.map(|v| v.as_millis())
                ),
            ))
        } else {
            None
        };
        if let Some(e) = problem {
            self.live = false;
            return Err(e);
        }
        Ok(())
    }
    fn renew(
        &mut self,
        uid: ReceiverIdentity,
        now: Instant,
        input_at: Option<Instant>,
    ) -> ProbeResult<()> {
        self.check(now, input_at)?;
        if uid != self.uid {
            self.live = false;
            return Err(error(
                "FLYDIGI_RECEIVER_REPAIRED",
                "same receiver now reports a different physical UID",
            ));
        }
        self.identity_at = now;
        Ok(())
    }
}

#[derive(Clone)]
struct MonitorSample {
    latest: Option<Instant>,
    reports: u64,
    timeouts: u64,
    terminal: Option<ProbeError>,
}
impl MonitorSample {
    fn new(at: Instant) -> Self {
        Self {
            latest: Some(at),
            reports: 0,
            timeouts: 0,
            terminal: None,
        }
    }
    fn accept_report(&mut self, now: Instant) -> ProbeResult<()> {
        if let Some(e) = &self.terminal {
            return Err(e.clone());
        }
        if !self
            .latest
            .and_then(|at| now.checked_duration_since(at))
            .is_some_and(|age| age < INPUT_TTL)
        {
            let e = error(
                "FLYDIGI_RECEIVER_INPUT_STALE",
                "mapped sample arrived after the previous 250ms lease had already expired; no rearm",
            );
            self.terminal = Some(e.clone());
            return Err(e);
        }
        self.latest = Some(now);
        self.reports = self.reports.saturating_add(1);
        Ok(())
    }
    fn timeout_is_still_fresh(&mut self, now: Instant) -> bool {
        self.timeouts = self.timeouts.saturating_add(1);
        let fresh = self.terminal.is_none()
            && self
                .latest
                .and_then(|at| now.checked_duration_since(at))
                .is_some_and(|age| age < INPUT_TTL);
        if !fresh && self.terminal.is_none() {
            self.terminal = Some(error(
                "FLYDIGI_RECEIVER_INPUT_STALE",
                "no real mapped report before 250ms; no rearm",
            ));
        }
        fresh
    }
}
struct WatchProof {
    continuity: ContinuityProof,
    pnp_at: Instant,
    terminal: Option<ProbeError>,
}
impl WatchProof {
    fn new(uid: ReceiverIdentity, identity_at: Instant, pnp_at: Instant) -> Self {
        Self {
            continuity: ContinuityProof::new(uid, identity_at),
            pnp_at,
            terminal: None,
        }
    }
    fn fail(&mut self, e: ProbeError) -> ProbeError {
        self.continuity.live = false;
        self.terminal.get_or_insert(e).clone()
    }
    fn check(&mut self, now: Instant, input: &MonitorSample) -> ProbeResult<()> {
        if let Some(e) = &self.terminal {
            return Err(e.clone());
        }
        if let Some(e) = &input.terminal {
            return Err(self.fail(error(
                "FLYDIGI_RECEIVER_MONITOR_STOP",
                format!("{e}; reports={} timeouts={}", input.reports, input.timeouts),
            )));
        }
        if let Err(e) = self.continuity.check(now, input.latest) {
            return Err(self.fail(e));
        }
        if !now
            .checked_duration_since(self.pnp_at)
            .is_some_and(|age| age < RECEIVER_PNP_TTL)
        {
            let e = error(
                "FLYDIGI_RECEIVER_PNP_STALE",
                format!(
                    "physical ancestry age ms={:?}; no reopen",
                    now.checked_duration_since(self.pnp_at)
                        .map(|v| v.as_millis())
                ),
            );
            return Err(self.fail(e));
        }
        Ok(())
    }
    #[cfg(feature = "receiver-runtime")]
    fn verify_observed_uid(&mut self, uid: ReceiverIdentity) -> ProbeResult<()> {
        // A genuine reply already received on the original handle belongs
        // to this session, even if STOP arrived before its parsing completed.
        if uid != self.continuity.uid {
            let e = error(
                "FLYDIGI_RECEIVER_REPAIRED",
                "same receiver now reports a different physical UID",
            );
            return Err(self.fail(e));
        }
        Ok(())
    }

    #[cfg(feature = "receiver-runtime")]
    fn check_terminal_cutoff(&mut self, cutoff: Instant, input: &MonitorSample) -> ProbeResult<()> {
        // No post-STOP idle time can artificially expire a healthy proof.
        // A successful observation racing the cutoff may be newer than it;
        // accepting/renewing it already checked continuity to that timestamp.
        // Clamping only for this final, non-rearming verdict cannot hide a
        // failed renewal or a sticky observed fault before/during teardown.
        let mut sample = input.clone();
        sample.latest = sample.latest.map(|at| at.min(cutoff));
        self.continuity.identity_at = self.continuity.identity_at.min(cutoff);
        self.pnp_at = self.pnp_at.min(cutoff);
        self.check(cutoff, &sample)
    }

    fn renew_uid(
        &mut self,
        uid: ReceiverIdentity,
        now: Instant,
        input: &MonitorSample,
    ) -> ProbeResult<()> {
        self.check(now, input)?;
        if let Err(e) = self.continuity.renew(uid, now, input.latest) {
            return Err(self.fail(e));
        }
        Ok(())
    }
    fn renew_pnp(&mut self, now: Instant, input: &MonitorSample) -> ProbeResult<()> {
        self.check(now, input)?;
        self.pnp_at = now;
        Ok(())
    }
}

/// Session-local, monotonic lease; expired/repaired/stopped sessions can never
/// rearm themselves. A fresh device read is distinct from a fresh audio block.
#[cfg(any(test, feature = "lab-receiver-grip"))]
struct Lease {
    identity: ReceiverIdentity,
    fresh_at: Instant,
    alive: bool,
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl Lease {
    fn new(identity: ReceiverIdentity, now: Instant) -> Self {
        Self {
            identity,
            fresh_at: now,
            alive: true,
        }
    }
    fn permits(&mut self, identity: ReceiverIdentity, now: Instant, level: GripLevel) -> bool {
        if !self.alive
            || identity != self.identity
            || now.saturating_duration_since(self.fresh_at) >= INPUT_TTL
        {
            self.alive = false;
            return false;
        }
        level.left <= LOW_LEVEL && level.right <= LOW_LEVEL && (level.left == 0 || level.right == 0)
    }
    // Retained for future continuous owner, not called by production.
    #[allow(dead_code)]
    fn refresh(&mut self, identity: ReceiverIdentity, now: Instant) -> bool {
        if !self.permits(identity, now, GripLevel::ZERO) {
            return false;
        }
        self.fresh_at = now;
        true
    }
    fn stop(&mut self) {
        self.alive = false
    }
}

#[cfg(any(test, feature = "lab-receiver-grip"))]
trait ReceiverIo {
    fn identity(&mut self) -> ProbeResult<ReceiverIdentity>;
    fn awake(&mut self, need_motion: bool) -> ProbeResult<Instant>;
    fn cancelled(&self) -> bool;
    // Real implementation calls authorizer immediately before WriteFile.
    fn grip(
        &mut self,
        level: GripLevel,
        authorize: &mut dyn FnMut(Instant) -> bool,
    ) -> ProbeResult<GripReceipt>;
    #[cfg(any(test, feature = "lab-receiver-grip"))]
    fn zero_original(&mut self) -> ProbeResult<GripReceipt>;
    #[cfg(any(test, feature = "lab-receiver-grip"))]
    fn wait_until(&mut self, deadline: Instant);
}

/// Fresh, independently observed physical controller. Never assume the
/// receiver's presence or cached data is proof that its pad is awake.
#[cfg(any(test, feature = "lab-receiver-grip"))]
fn prepare<T: ReceiverIo>(io: &mut T) -> ProbeResult<ReceiverIdentity> {
    let id = io.identity()?;
    io.awake(true)?;
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "cancelled before any motor report",
        ));
    }
    if io.identity()? != id {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed during wake check",
        ));
    }
    let fresh = io.awake(false)?;
    if Instant::now().saturating_duration_since(fresh) >= INPUT_TTL {
        return Err(error("FLYDIGI_RECEIVER_STALE", "mapped input is too old"));
    }
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "cancelled before any motor report",
        ));
    }
    Ok(id)
}
/// Separate zero-only stage to capture an actual receiver acknowledgement
/// before anyone authorizes a nonzero pulse. Same identity and awake guards.
#[cfg(any(test, feature = "lab-receiver-grip"))]
fn run_zero_check<T: ReceiverIo>(io: &mut T) -> ProbeResult<GripReceipt> {
    let id = prepare(io)?;
    let receipt = io.grip(GripLevel::ZERO, &mut |_| true)?;
    if io.identity()? != id {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed during zero check",
        ));
    }
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "zero-only check cancelled; physical stop unverified",
        ));
    }
    Ok(receipt)
}

/// Same orchestration for real lab entry and the offline software replay.
/// No retry, no alternate handle, no trigger/mod/config writes.
#[cfg(any(test, feature = "lab-receiver-grip"))]
fn run_probe<T: ReceiverIo>(io: &mut T, level: GripLevel) -> ProbeResult<PulseReceipts> {
    run_probe_with_policy(io, level, ReplyPolicy::Strict)
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
fn run_probe_with_policy<T: ReceiverIo>(
    io: &mut T,
    level: GripLevel,
    policy: ReplyPolicy,
) -> ProbeResult<PulseReceipts> {
    if level.is_zero()
        || level.left > LOW_LEVEL
        || level.right > LOW_LEVEL
        || (level.left != 0 && level.right != 0)
    {
        return Err(error(
            "FLYDIGI_RECEIVER_LEVEL",
            "one explicit low-amplitude grip side only",
        ));
    }
    let identity = prepare(io)?;
    let prezero = policy.validate(io.grip(GripLevel::ZERO, &mut |_| true)?)?;
    let current = io.identity()?;
    if current != identity {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed before output",
        ));
    }
    let fresh = io.awake(false)?;
    let mut lease = Lease::new(identity, fresh);
    if io.cancelled() || !lease.permits(current, Instant::now(), level) {
        return Err(error(
            "FLYDIGI_RECEIVER_STALE",
            "no current input/identity lease",
        ));
    }
    let begun = Instant::now();
    let write = io
        .grip(level, &mut |now| lease.permits(current, now, level))
        .and_then(|receipt| policy.validate(receipt));
    if write.is_ok() {
        io.wait_until(begun + PULSE);
    }
    lease.stop();
    // A failed WriteFile or uncertain/missing ACK can still have actuated.
    // Attempt one neutral command regardless of the nonzero result.
    let zero=io.zero_original().and_then(|receipt|policy.validate(receipt)).map_err(|reason|error(
        "FLYDIGI_RECEIVER_ZERO_UNCONFIRMED",
        format!("zero reply not accepted by mode; physical stop unverified, manually disconnect/power off if still vibrating: {reason}"),
    ))?;
    let pulse = write?;
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "cancelled and zero reply observed",
        ));
    }
    if io.identity()? != identity {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed; do not restart automatically",
        ));
    }
    Ok(PulseReceipts {
        prezero,
        pulse,
        zero,
    })
}

#[cfg(feature = "receiver-runtime")]
trait StartupTransport {
    fn identity_checked(
        &mut self,
        info: &'static str,
        uid: &'static str,
        check: &mut StartupGuard<'_>,
    ) -> ProbeResult<ReceiverIdentity>;
    fn awake_checked(
        &mut self,
        movement: bool,
        phase: &'static str,
        check: &mut StartupGuard<'_>,
    ) -> ProbeResult<Instant>;
    fn prezero_checked(&mut self, check: &mut StartupGuard<'_>) -> ProbeResult<()>;
}

#[cfg(feature = "receiver-runtime")]
fn qualify_continuous_startup<T: StartupTransport>(
    owner: &mut T,
    check: &mut StartupGuard<'_>,
) -> ProbeResult<(ReceiverIdentity, Instant, Instant)> {
    startup_guard(check)?;
    let uid = owner.identity_checked("info-initial", "uid-initial", check)?;
    startup_guard(check)?;
    owner.awake_checked(true, "motion-window", check)?;
    startup_guard(check)?;
    if owner.identity_checked("info-after-motion", "uid-after-motion", check)? != uid {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed during wake check",
        ));
    }
    startup_guard(check)?;
    let fresh = owner.awake_checked(false, "fresh-after-motion", check)?;
    if Instant::now().saturating_duration_since(fresh) >= INPUT_TTL {
        return Err(error("FLYDIGI_RECEIVER_STALE", "mapped input is too old"));
    }
    startup_guard(check)?;
    owner.prezero_checked(check)?;
    startup_guard(check)?;
    if owner.identity_checked("info-after-zero", "uid-after-zero", check)? != uid {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed after prezero",
        ));
    }
    let identity_at = Instant::now();
    startup_guard(check)?;
    let fresh = owner.awake_checked(false, "fresh-after-zero", check)?;
    startup_guard(check)?;
    Ok((uid, identity_at, fresh))
}

#[cfg(all(test, feature = "receiver-runtime"))]
mod startup_tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};
    struct Fixture {
        trace: Vec<&'static str>,
        revoked: Rc<Cell<bool>>,
        revoke_after: Option<&'static str>,
        fail: Option<&'static str>,
        re_pair: bool,
        identities: usize,
    }
    impl Fixture {
        fn new() -> Self {
            Self {
                trace: vec![],
                revoked: Rc::new(Cell::new(false)),
                revoke_after: None,
                fail: None,
                re_pair: false,
                identities: 0,
            }
        }
        fn step(&mut self, name: &'static str, check: &mut StartupGuard<'_>) -> ProbeResult<()> {
            startup_guard(check)?;
            self.trace.push(name);
            if self.revoke_after == Some(name) {
                self.revoked.set(true);
            }
            if self.fail == Some(name) {
                return Err(startup_context(
                    name,
                    error("FLYDIGI_GRIP_IO_TIMEOUT", "synthetic timeout"),
                ));
            }
            Ok(())
        }
    }
    impl StartupTransport for Fixture {
        fn identity_checked(
            &mut self,
            info: &'static str,
            uid: &'static str,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<ReceiverIdentity> {
            self.step(info, check)?;
            self.step(uid, check)?;
            self.identities += 1;
            Ok(ReceiverIdentity(if self.re_pair && self.identities > 1 {
                [8; 13]
            } else {
                [7; 13]
            }))
        }
        fn awake_checked(
            &mut self,
            _movement: bool,
            phase: &'static str,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<Instant> {
            self.step(phase, check)?;
            Ok(Instant::now())
        }
        fn prezero_checked(&mut self, check: &mut StartupGuard<'_>) -> ProbeResult<()> {
            self.step("prezero", check)
        }
    }
    const ORDER: [&str; 10] = [
        "info-initial",
        "uid-initial",
        "motion-window",
        "info-after-motion",
        "uid-after-motion",
        "fresh-after-motion",
        "prezero",
        "info-after-zero",
        "uid-after-zero",
        "fresh-after-zero",
    ];
    #[test]
    fn real_startup_orchestration_keeps_order_single_zero_and_no_future_operations_on_revocation() {
        let mut f = Fixture::new();
        qualify_continuous_startup(&mut f, &mut || Ok(())).unwrap();
        assert_eq!(f.trace, ORDER);
        for (i, phase) in ORDER.into_iter().enumerate() {
            let mut f = Fixture::new();
            f.revoke_after = Some(phase);
            let stop = Rc::clone(&f.revoked);
            let err = qualify_continuous_startup(&mut f, &mut || {
                if stop.get() {
                    Err("FLYDIGI_RECEIVER_HOST_STOP".into())
                } else {
                    Ok(())
                }
            })
            .err()
            .unwrap();
            assert_eq!(err.code(), "FLYDIGI_RECEIVER_STARTUP_REVOKED");
            assert_eq!(f.trace, &ORDER[..=i]);
        }
        let mut f = Fixture::new();
        assert!(
            qualify_continuous_startup(&mut f, &mut || Err("AUDIO_PROCESS_EXITED".into())).is_err()
        );
        assert!(f.trace.is_empty());
    }
    #[test]
    fn startup_failure_labels_exact_info_uid_and_mapped_phase_never_attempts_following_operation() {
        for (i, phase) in ORDER.into_iter().enumerate() {
            let mut f = Fixture::new();
            f.fail = Some(phase);
            let err = qualify_continuous_startup(&mut f, &mut || Ok(()))
                .err()
                .unwrap();
            assert_eq!(err.code(), "FLYDIGI_GRIP_IO_TIMEOUT");
            assert!(err.to_string().contains(&format!("phase={phase}")));
            assert_eq!(f.trace, &ORDER[..=i]);
        }
        let mut f = Fixture::new();
        f.re_pair = true;
        assert_eq!(
            qualify_continuous_startup(&mut f, &mut || Ok(()))
                .err()
                .unwrap()
                .code(),
            "FLYDIGI_RECEIVER_REPAIRED"
        );
        assert!(!f.trace.contains(&"prezero"));
    }
    #[test]
    fn actual_window_evidence_distinguishes_no_report_fixed_push_and_threshold() {
        let mut sample = MotionEvidence {
            timeouts: 2,
            ..Default::default()
        };
        assert_eq!(sample.failure().code(), "FLYDIGI_RECEIVER_INPUT_NO_REPORT");
        // Prior movement is outside the new post-flush window. First report
        // already at an extreme is the new fixed baseline, not an authorization.
        assert!(!sample.observed([60000, 32000]));
        for _ in 0..100 {
            assert!(!sample.observed([60000, 32000]));
        }
        assert_eq!(sample.failure().code(), "FLYDIGI_RECEIVER_INPUT_NO_MOTION");
        assert!(!sample.observed([57953, 32000]));
        assert!(sample.observed([57952, 32000]));
        assert_eq!(STARTUP_MOTION_WINDOW, Duration::from_secs(3));
    }
}

#[cfg(feature = "receiver-runtime")]
mod hardware {
    use super::*;
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HIDP_BUTTON_CAPS, HidP_GetButtonCaps, HidP_GetUsageValue, HidP_MaxUsageListLength,
    };

    const IG_PREFIX: &str = r"\\?\hid#vid_37d7&pid_2501&";
    fn ig_token(v: &str) -> bool {
        let b = v.as_bytes();
        b.len() == 5 && &b[..4] == b"ig_0" && b[4].is_ascii_hexdigit()
    }
    fn ig_id(path: &str) -> Option<(String, String)> {
        let lower = path.to_ascii_lowercase();
        let rest = lower.strip_prefix(IG_PREFIX)?;
        let (group, last) = rest.split_once('#')?;
        if !ig_token(group) {
            return None;
        }
        let tail = last.strip_suffix(HID_CLASS_GUID)?;
        if !valid_instance_tail(tail) {
            return None;
        }
        Some((
            format!(
                r"HID\VID_37D7&PID_2501&{}\{}",
                group.to_ascii_uppercase(),
                tail
            ),
            group.to_owned(),
        ))
    }
    #[cfg(test)]
    #[test]
    fn exact_ig_path_parser_does_not_accept_vendor_or_virtual_collection() {
        let path = format!(r"\\?\hid#vid_37d7&pid_2501&ig_00#example{HID_CLASS_GUID}");
        let (id, group) = ig_id(&path).expect("exact mapped path");
        assert_eq!(id, r"HID\VID_37D7&PID_2501&IG_00\example");
        assert_eq!(group, "ig_00");
        for different in [
            path.replace("ig_00", "ig_10"),
            path.replace("pid_2501", "pid_2502"),
            path.replace("ig_00", "mi_02&col01"),
            path.replace("ig_00", "ig_00&col01"),
            path.replace("#example", "#../other"),
        ] {
            assert!(ig_id(&different).is_none());
        }
    }
    fn node_matches(n: &PnpNode, id: &str, container: Container) -> bool {
        n.id.eq_ignore_ascii_case(id) && n.present && n.started && n.container == Some(container)
    }
    fn open_node(id: &str, container: Container) -> ProbeResult<PnpNode> {
        pnp_node(id)
            .filter(|n| node_matches(n, id, container))
            .ok_or_else(|| {
                error(
                    "FLYDIGI_RECEIVER_PNP",
                    "missing, stopped or mismatched PnP node",
                )
            })
    }
    fn parent(n: &PnpNode) -> ProbeResult<&str> {
        n.parent
            .as_deref()
            .ok_or_else(|| error("FLYDIGI_RECEIVER_PNP", "missing physical parent"))
    }
    fn unique_group(id: &str, prefix: &str) -> bool {
        id.to_ascii_lowercase()
            .strip_prefix(prefix)
            .and_then(|s| s.split_once('\\'))
            .is_some_and(|(g, t)| ig_token(g) && valid_instance_tail(t))
    }
    fn validate_pair(vendor: &str, ig: &str, container: Container) -> ProbeResult<()> {
        validate_cm_target_bus(vendor, &container, RECEIVER_BUS_DESCRIPTION)?;
        let vendor_id = canonical_hid_pnp_id(vendor)
            .ok_or_else(|| error("FLYDIGI_RECEIVER_PATH", "invalid vendor path"))?;
        let v = open_node(&vendor_id, container)?;
        let v_mi = open_node(parent(&v)?, container)?;
        let usb_id = parent(&v_mi)?;
        let (hid_id, group) =
            ig_id(ig).ok_or_else(|| error("FLYDIGI_RECEIVER_IG", "invalid mapped input path"))?;
        // A virtual/same PID or a second IG collection is not a substitute.
        let ids = cm_list_ids(w!("HID"))?
            .into_iter()
            .filter(|id| unique_group(id, r"hid\vid_37d7&pid_2501&"))
            .collect::<Vec<_>>();
        if ids.len() != 1 || !ids[0].eq_ignore_ascii_case(&hid_id) {
            return Err(error("FLYDIGI_RECEIVER_IG", "mapped collection not unique"));
        }
        let hid = open_node(&hid_id, container)?;
        let ig_parent = parent(&hid)?;
        let ig_prefix = format!(r"usb\vid_37d7&pid_2501&{}\{}", group, "");
        if !ig_parent
            .to_ascii_lowercase()
            .strip_prefix(&ig_prefix)
            .is_some_and(valid_instance_tail)
        {
            return Err(error("FLYDIGI_RECEIVER_IG", "wrong USB IG ancestor"));
        }
        let usb_ig = open_node(ig_parent, container)?;
        let mi_id = parent(&usb_ig)?;
        if !mi_id
            .to_ascii_lowercase()
            .strip_prefix(r"usb\vid_37d7&pid_2501&mi_00\")
            .is_some_and(valid_instance_tail)
        {
            return Err(error("FLYDIGI_RECEIVER_IG", "wrong USB MI00 ancestor"));
        }
        let mi = open_node(mi_id, container)?;
        if !parent(&mi)?.eq_ignore_ascii_case(usb_id) {
            return Err(error(
                "FLYDIGI_RECEIVER_IG",
                "mapped and vendor collections are not on same composite parent",
            ));
        }
        let _ = open_node(usb_id, container)?;
        Ok(())
    }
    struct MappedCaps(PHIDP_PREPARSED_DATA);
    impl Drop for MappedCaps {
        fn drop(&mut self) {
            unsafe { HidD_FreePreparsedData(self.0) };
        }
    }
    impl MappedCaps {
        fn inspect(file: &File) -> ProbeResult<Self> {
            let handle = HANDLE(file.as_raw_handle());
            let denied = || {
                error(
                    "FLYDIGI_RECEIVER_IG_CAPS",
                    "not exact previously observed APEX 5 IG report layout",
                )
            };
            let mut attrs = HIDD_ATTRIBUTES {
                Size: size_of::<HIDD_ATTRIBUTES>() as u32,
                ..Default::default()
            };
            if !unsafe { HidD_GetAttributes(handle, &mut attrs) }
                || (attrs.VendorID, attrs.ProductID) != (VENDOR, PRODUCT)
            {
                return Err(denied());
            }
            let mut p = PHIDP_PREPARSED_DATA::default();
            if !unsafe { HidD_GetPreparsedData(handle, &mut p) } {
                return Err(denied());
            }
            let descriptor = Self(p);
            let mut caps = HIDP_CAPS::default();
            if unsafe { HidP_GetCaps(p, &mut caps) } != HIDP_STATUS_SUCCESS
                || (
                    caps.UsagePage,
                    caps.Usage,
                    caps.InputReportByteLength,
                    caps.OutputReportByteLength,
                    caps.FeatureReportByteLength,
                ) != (1, 5, 15, 0, 0)
                || caps.NumberInputButtonCaps != 1
                || caps.NumberInputValueCaps != 6
                || caps.NumberOutputButtonCaps != 0
                || caps.NumberOutputValueCaps != 0
                || caps.NumberFeatureButtonCaps != 0
                || caps.NumberFeatureValueCaps != 0
            {
                return Err(denied());
            }
            let mut b = HIDP_BUTTON_CAPS::default();
            let mut n = 1;
            if unsafe { HidP_GetButtonCaps(HidP_Input, &mut b, &mut n, p) } != HIDP_STATUS_SUCCESS
                || n != 1
                || b.UsagePage != 9
                || b.ReportID != 0
                || !b.IsRange
                || b.IsAlias
                || !b.IsAbsolute
                || b.BitField != 2
                || b.ReportCount != 1
                || b.LinkCollection != 0
                || b.LinkUsage != 5
                || b.LinkUsagePage != 1
                || unsafe { (b.Anonymous.Range.UsageMin, b.Anonymous.Range.UsageMax) } != (1, 10)
                || unsafe { HidP_MaxUsageListLength(HidP_Input, Some(9), p) } != 10
            {
                return Err(denied());
            }
            let mut v = [HIDP_VALUE_CAPS::default(); 6];
            let mut n = 6;
            if unsafe { HidP_GetValueCaps(HidP_Input, v.as_mut_ptr(), &mut n, p) }
                != HIDP_STATUS_SUCCESS
                || n != 6
            {
                return Err(denied());
            }
            for (usage, bits, link, wanted_link_usage, field) in [
                (0x30, 16, 1, 0, 2),
                (0x31, 16, 1, 0, 2),
                (0x32, 16, 3, 0, 2),
                (0x33, 16, 2, 0, 2),
                (0x34, 16, 2, 0, 2),
                (0x39, 4, 0, 5, 0x42),
            ] {
                let mut matches = v
                    .iter()
                    .filter(|c| !c.IsRange && unsafe { c.Anonymous.NotRange.Usage } == usage);
                let c = matches.next().ok_or_else(denied)?;
                if matches.next().is_some()
                    || c.UsagePage != 1
                    || c.ReportID != 0
                    || c.IsAlias
                    || !c.IsAbsolute
                    || c.ReportCount != 1
                    || c.BitSize != bits
                    || c.LinkCollection != link
                    || c.LinkUsagePage != 1
                    || c.LinkUsage != wanted_link_usage
                    || c.BitField != field
                    || (if usage == 0x39 {
                        !c.HasNull || c.LogicalMin != 1 || c.LogicalMax != 8
                    } else {
                        c.HasNull || c.LogicalMin != 0 || !matches!(c.LogicalMax, -1 | 65535)
                    })
                {
                    return Err(denied());
                }
            }
            Ok(descriptor)
        }
        fn axes(&self, report: &[u8; 15]) -> ProbeResult<[u16; 2]> {
            if report[0] != 0 {
                return Err(error(
                    "FLYDIGI_RECEIVER_IG_REPORT",
                    "wrong mapped report ID",
                ));
            }
            let mut axes = [0u16; 2];
            for (i, usage) in [0x30, 0x31].into_iter().enumerate() {
                let mut value = 0u32;
                if unsafe {
                    HidP_GetUsageValue(HidP_Input, 1, Some(1), usage, &mut value, self.0, report)
                } != HIDP_STATUS_SUCCESS
                    || value > u16::MAX as u32
                {
                    return Err(error(
                        "FLYDIGI_RECEIVER_IG_REPORT",
                        "invalid mapped stick value",
                    ));
                }
                axes[i] = value as u16;
            }
            Ok(axes)
        }
    }
    pub(super) struct Owner {
        vendor: File,
        mapped: File,
        vendor_io: OverlappedIo,
        mapped_io: OverlappedIo,
        vendor_path: String,
        mapped_path: String,
        container: Container,
        _lock: ProbeLock,
        last_write: Option<Instant>,
        dirty: bool,
        zero_attempted: bool,
    }
    impl Owner {
        pub(super) fn acquire(path: &str, ig: &str, container: &str) -> ProbeResult<Self> {
            let container = parse_container_hex(container)
                .ok_or_else(|| error("FLYDIGI_RECEIVER_CONTAINER", "invalid nonzero container"))?;
            let lock = ProbeLock::acquire()?;
            validate_pair(path, ig, container)?;
            let vendor = OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(path)
                .map_err(|e| error("FLYDIGI_RECEIVER_OWNER", e.to_string()))?;
            let mapped = OpenOptions::new()
                .read(true)
                .share_mode(3)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(ig)
                .map_err(|e| error("FLYDIGI_RECEIVER_INPUT", e.to_string()))?;
            validate_handle(&vendor)?;
            MappedCaps::inspect(&mapped)?;
            validate_pair(path, ig, container)?;
            Ok(Self {
                vendor,
                mapped,
                vendor_io: OverlappedIo::new()?,
                mapped_io: OverlappedIo::new()?,
                vendor_path: path.into(),
                mapped_path: ig.into(),
                container,
                _lock: lock,
                last_write: None,
                dirty: false,
                zero_attempted: false,
            })
        }
        fn revalidate(&self) -> ProbeResult<()> {
            validate_pair(&self.vendor_path, &self.mapped_path, self.container)?;
            validate_handle(&self.vendor)?;
            MappedCaps::inspect(&self.mapped)?;
            Ok(())
        }
        fn flush_vendor(&self) -> ProbeResult<()> {
            if unsafe { HidD_FlushQueue(HANDLE(self.vendor.as_raw_handle())) } {
                Ok(())
            } else {
                Err(error(
                    "FLYDIGI_RECEIVER_QUEUE",
                    "cannot drain queued controller replies",
                ))
            }
        }
        fn response_checked(
            &mut self,
            cmd: u8,
            wait: Duration,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<[u8; REPORT_BYTES]> {
            let start = Instant::now();
            for _ in 0..256 {
                startup_guard(check)?;
                let remaining = wait.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    break;
                }
                let f = self.vendor_io.read(
                    HANDLE(self.vendor.as_raw_handle()),
                    remaining.as_millis().max(1) as u32,
                    CANCEL_GRACE_MS,
                )?;
                if f[..4] == [4, 0x5a, 0xa5, cmd] {
                    return Ok(f);
                }
            }
            Err(error(
                "FLYDIGI_RECEIVER_REPLY",
                "no matching command reply in bounded window",
            ))
        }
        #[cfg(any(test, feature = "lab-receiver-grip"))]
        fn query(&mut self, frame: [u8; REPORT_BYTES]) -> ProbeResult<[u8; REPORT_BYTES]> {
            self.query_with_budget(frame, Duration::from_millis(500))
        }
        #[cfg(any(test, feature = "lab-receiver-grip"))]
        fn query_with_budget(
            &mut self,
            frame: [u8; REPORT_BYTES],
            budget: Duration,
        ) -> ProbeResult<[u8; REPORT_BYTES]> {
            self.query_checked(frame, budget, &mut || Ok(()))
        }
        fn query_checked(
            &mut self,
            frame: [u8; REPORT_BYTES],
            budget: Duration,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<[u8; REPORT_BYTES]> {
            startup_guard(check)?;
            self.flush_vendor()?;
            startup_guard(check)?;
            self.vendor_io.write(
                HANDLE(self.vendor.as_raw_handle()),
                &frame,
                WRITE_WAIT_MS,
                CANCEL_GRACE_MS,
            )?;
            self.response_checked(frame[3], budget, check)
        }
        fn gap(&self) {
            if let Some(at) = self.last_write {
                thread::sleep(MIN_WRITE_GAP.saturating_sub(at.elapsed()));
            }
        }
        fn transmit(&mut self, level: GripLevel) -> ProbeResult<()> {
            let r = self.vendor_io.write(
                HANDLE(self.vendor.as_raw_handle()),
                &build_grip_frame(level),
                WRITE_WAIT_MS,
                CANCEL_GRACE_MS,
            );
            self.last_write = Some(Instant::now());
            r
        }
        fn grip_reply(&mut self, requested: GripLevel) -> ProbeResult<GripReceipt> {
            self.grip_reply_checked(requested, &mut || Ok(()))
        }
        fn grip_reply_checked(
            &mut self,
            requested: GripLevel,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<GripReceipt> {
            let reply = self.response_checked(CMD_GRIP, MAX_ACK_WAIT, check)?;
            // Only reply frame metadata, never UID or mapped controller input.
            println!(
                "receiver_grip_reply_frames={} index={} payload_byte0={} execution_unknown=yes",
                reply[4], reply[5], reply[6]
            );
            parse_grip_reply(&reply, requested)
        }
        fn identity_checked(
            &mut self,
            info_phase: &'static str,
            uid_phase: &'static str,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<ReceiverIdentity> {
            startup_stage(info_phase)?;
            (|| {
                startup_guard(check)?;
                self.revalidate()?;
                receiver_info(&self.query_checked(
                    build_info_request(),
                    Duration::from_millis(500),
                    check,
                )?)
            })()
            .map_err(|e| startup_context(info_phase, e))?;
            startup_stage(uid_phase)?;
            (|| {
                startup_guard(check)?;
                uid_response(&self.query_checked(
                    uid_request(),
                    Duration::from_millis(500),
                    check,
                )?)
            })()
            .map_err(|e| startup_context(uid_phase, e))
        }
        fn awake_checked(
            &mut self,
            need_motion: bool,
            phase: &'static str,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<Instant> {
            // Do not show the gesture timer during PnP/caps/flush work.
            let preparing = if need_motion { "motion-prepare" } else { phase };
            startup_stage(preparing)?;
            let (caps, h) = (|| {
                startup_guard(check)?;
                self.revalidate()?;
                let caps = MappedCaps::inspect(&self.mapped)?;
                let h = HANDLE(self.mapped.as_raw_handle());
                startup_guard(check)?;
                if !unsafe { HidD_FlushQueue(h) } {
                    return Err(error(
                        "FLYDIGI_RECEIVER_INPUT",
                        "cannot clear old mapped samples",
                    ));
                }
                Ok((caps, h))
            })()
            .map_err(|e| startup_context(preparing, e))?;
            (|| {
                // Earlier *real* movement does not count. Start the original
                // monotonic 3s window after flush; first fresh report is baseline.
                let start = Instant::now();
                let timeout = if need_motion { STARTUP_MOTION_WINDOW } else { Duration::from_millis(150) };
                if need_motion {
                    startup_motion_stage(unsafe { receiver_startup_tick() })?;
                }
                let mut evidence = MotionEvidence::default();
                for _ in 0..4096 {
                    startup_guard(check)?;
                    let remaining = timeout.saturating_sub(start.elapsed());
                    if remaining.is_zero() { break; }
                    // Read slices within the *same* original deadline. A
                    // confirmed timeout is not evidence or an automatic retry
                    // of an INFO/UID/zero command or entire session.
                    let wait = remaining.min(Duration::from_millis(100));
                    match self.mapped_io.read_len::<15>(h, wait.as_millis().max(1) as u32, CANCEL_GRACE_MS) {
                        Ok(report) => {
                            let arrived = Instant::now();
                            startup_guard(check)?;
                            if arrived.saturating_duration_since(start) >= timeout || start.elapsed() >= timeout { break; }
                            let xy = caps.axes(&report)?;
                            if !need_motion || evidence.observed(xy) {
                                if need_motion {
                                    super::super::super::report::control(format!(
                                        "FLYDIGI_RECEIVER_STARTUP_MOTION reports={} timeouts={} moved=yes", evidence.reports, evidence.timeouts
                                    )).map_err(|_| error("FLYDIGI_RECEIVER_STARTUP_REPORT", "motion reporting unavailable"))?;
                                }
                                return Ok(arrived);
                            }
                        }
                        Err(e) if e.code() == "FLYDIGI_GRIP_IO_TIMEOUT" => evidence.timeouts = evidence.timeouts.saturating_add(1),
                        Err(e) => return Err(e),
                    }
                }
                startup_guard(check)?;
                Err(evidence.failure())
            })().map_err(|e| startup_context(phase, e))
        }
        fn prezero_checked(&mut self, check: &mut StartupGuard<'_>) -> ProbeResult<()> {
            startup_stage("prezero")?;
            (|| {
                startup_guard(check)?;
                self.gap();
                self.revalidate()?;
                startup_guard(check)?;
                self.flush_vendor()?;
                startup_guard(check)?;
                self.transmit(GripLevel::ZERO)?;
                // One original zero only. A positive receipt does not prove
                // physical RF stop; cancellation prevents any follow-up query.
                self.grip_reply_checked(GripLevel::ZERO, check)?;
                Ok(())
            })()
            .map_err(|e| startup_context("prezero", e))
        }
        fn clear_once(&mut self) -> ProbeResult<GripReceipt> {
            if self.zero_attempted {
                return Err(error("FLYDIGI_RECEIVER_ZERO", "zero already attempted"));
            }
            self.zero_attempted = true;
            // Original handle only. A queue failure must not suppress the zero
            // attempt, but it precludes attributing any subsequent ACK.
            self.gap();
            validate_handle(&self.vendor)?;
            let drained = self.flush_vendor().is_ok();
            self.transmit(GripLevel::ZERO)?;
            if !drained {
                return Err(error(
                    "FLYDIGI_RECEIVER_ZERO",
                    "zero written, reply correlation unavailable",
                ));
            }
            let reply = self.grip_reply(GripLevel::ZERO)?;
            // No reply proves physical zero, and never retry the original handle.
            // Dirty stays true for an ambiguous receipt; zero_attempted guards Drop.
            if reply == GripReceipt::PayloadOneGenericPositive {
                self.dirty = false;
            }
            Ok(reply)
        }
    }
    impl StartupTransport for Owner {
        fn identity_checked(
            &mut self,
            info: &'static str,
            uid: &'static str,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<ReceiverIdentity> {
            Owner::identity_checked(self, info, uid, check)
        }
        fn awake_checked(
            &mut self,
            movement: bool,
            phase: &'static str,
            check: &mut StartupGuard<'_>,
        ) -> ProbeResult<Instant> {
            Owner::awake_checked(self, movement, phase, check)
        }
        fn prezero_checked(&mut self, check: &mut StartupGuard<'_>) -> ProbeResult<()> {
            Owner::prezero_checked(self, check)
        }
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            if self.dirty && !self.zero_attempted {
                let _ = self.clear_once();
            }
        }
    }
    #[cfg(any(test, feature = "lab-receiver-grip"))]
    impl ReceiverIo for Owner {
        fn identity(&mut self) -> ProbeResult<ReceiverIdentity> {
            self.revalidate()?;
            receiver_info(&self.query(build_info_request())?)?;
            uid_response(&self.query(uid_request())?)
        }
        fn awake(&mut self, need_motion: bool) -> ProbeResult<Instant> {
            self.revalidate()?;
            let caps = MappedCaps::inspect(&self.mapped)?;
            let h = HANDLE(self.mapped.as_raw_handle());
            if !unsafe { HidD_FlushQueue(h) } {
                return Err(error(
                    "FLYDIGI_RECEIVER_INPUT",
                    "cannot clear old mapped samples",
                ));
            }
            let start = Instant::now();
            let timeout = if need_motion {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(150)
            };
            let mut initial = None;
            for _ in 0..4096 {
                if PROBE_CANCELLED.load(Ordering::Acquire) {
                    break;
                }
                let remaining = timeout.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    break;
                }
                let report = self.mapped_io.read_len::<15>(
                    h,
                    remaining.as_millis().max(1) as u32,
                    CANCEL_GRACE_MS,
                )?;
                let xy = caps.axes(&report)?;
                if !need_motion || initial.is_some_and(|v| changed(v, xy)) {
                    return Ok(Instant::now());
                }
                initial.get_or_insert(xy);
            }
            Err(error(
                "FLYDIGI_RECEIVER_INPUT",
                "no fresh mapped controller input/movement in bounded window",
            ))
        }
        fn cancelled(&self) -> bool {
            PROBE_CANCELLED.load(Ordering::Acquire)
        }
        fn grip(
            &mut self,
            level: GripLevel,
            authorize: &mut dyn FnMut(Instant) -> bool,
        ) -> ProbeResult<GripReceipt> {
            self.gap();
            self.revalidate()?;
            self.flush_vendor()?;
            if !level.is_zero() {
                if self.cancelled()
                    || !authorize(Instant::now())
                    || level.left > LOW_LEVEL
                    || level.right > LOW_LEVEL
                    || (level.left != 0 && level.right != 0)
                {
                    return Err(error(
                        "FLYDIGI_RECEIVER_STALE",
                        "final output authorization expired",
                    ));
                }
                self.dirty = true;
            }
            self.transmit(level)?;
            self.grip_reply(level)
        }
        #[cfg(any(test, feature = "lab-receiver-grip"))]
        fn zero_original(&mut self) -> ProbeResult<GripReceipt> {
            self.clear_once()
        }
        #[cfg(any(test, feature = "lab-receiver-grip"))]
        fn wait_until(&mut self, deadline: Instant) {
            interruptible_sleep(deadline.saturating_duration_since(Instant::now()))
        }
    }
    struct InputMonitor {
        last: Arc<Mutex<MonitorSample>>,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl InputMonitor {
        fn start(
            file: File,
            initial: Instant,
            cutoff: Arc<OnceLock<Instant>>,
        ) -> ProbeResult<Self> {
            let last = Arc::new(Mutex::new(MonitorSample::new(initial)));
            let stop = Arc::new(AtomicBool::new(false));
            let out = Arc::clone(&last);
            let finish = Arc::clone(&stop);
            let t = thread::Builder::new()
                .name("apex5-wireless-readonly".into())
                .spawn(move || {
                    let run = (|| -> ProbeResult<()> {
                        let caps = MappedCaps::inspect(&file)?;
                        let mut io = OverlappedIo::new()?;
                        let h = HANDLE(file.as_raw_handle());
                        while !finish.load(Ordering::Acquire) && cutoff.get().is_none() {
                            if !unsafe { HidD_FlushQueue(h) } {
                                return Err(error(
                                    "FLYDIGI_RECEIVER_INPUT",
                                    "mapped monitor queue unavailable",
                                ));
                            }
                            if finish.load(Ordering::Acquire) || cutoff.get().is_some() {
                                break;
                            }
                            let sample = match io.read_len::<15>(h, 100, CANCEL_GRACE_MS) {
                                Ok(sample) => sample,
                                Err(e) if e.code() == "FLYDIGI_GRIP_IO_TIMEOUT" => {
                                    // Confirmed cancellation, not evidence of a new
                                    // sample. Permit only the remainder of the
                                    // original 250ms window; do not renew TTL.
                                    let mut evidence = out.lock().map_err(|_| {
                                        error("FLYDIGI_RECEIVER_INPUT", "monitor state unavailable")
                                    })?;
                                    let now = Instant::now();
                                    // Confirmed timeout during intentional STOP
                                    // is not new stale-input evidence. Final
                                    // cutoff freshness is still checked after zero.
                                    if finish.load(Ordering::Acquire) || cutoff.get().is_some() {
                                        break;
                                    }
                                    if evidence.timeout_is_still_fresh(now) {
                                        continue;
                                    }
                                    return Err(error(
                                        "FLYDIGI_RECEIVER_INPUT_STALE",
                                        "no post-flush mapped report before 250ms deadline",
                                    ));
                                }
                                Err(e) => return Err(e),
                            };
                            caps.axes(&sample)?;
                            let mut evidence = out.lock().map_err(|_| {
                                error("FLYDIGI_RECEIVER_INPUT", "monitor state unavailable")
                            })?;
                            let now = Instant::now();
                            if finish.load(Ordering::Acquire) || cutoff.get().is_some() {
                                break;
                            }
                            evidence.accept_report(now)?;
                            drop(evidence);
                            thread::sleep(Duration::from_millis(10));
                        }
                        Ok(())
                    })();
                    if let Err(e) = run {
                        // Make live output ineligible before waiting to
                        // publish the fault details under the state mutex.
                        finish.store(true, Ordering::Release);
                        let stats = out.lock().ok().map(|mut sample| {
                            sample.terminal.get_or_insert(e.clone());
                            (sample.reports, sample.timeouts)
                        });
                        eprintln!("FLYDIGI_RECEIVER_MONITOR_STOP: {e}; reports/timeouts={stats:?}");
                    }
                })
                .map_err(|e| error("FLYDIGI_RECEIVER_MONITOR", e.to_string()))?;
            Ok(Self {
                last,
                stop,
                thread: Some(t),
            })
        }
        fn stop(&self) {
            self.stop.store(true, Ordering::Release);
        }
    }
    impl Drop for InputMonitor {
        fn drop(&mut self) {
            self.stop();
            // Never delay motor cleanup or process exit on a blocked read.
            if let Some(t) = self.thread.take()
                && t.is_finished()
            {
                let _ = t.join();
            }
        }
    }

    /// Vendor transactions share the original independently held exclusive
    /// handle via a duplicate, with one serialized exchange at a time. Neither
    /// background task may reopen a route or hold the cross-process mutex.
    struct VendorArbiter {
        tx: Mutex<()>,
        stop: AtomicBool,
        zero_pending: AtomicBool,
        poisoned: AtomicBool,
    }
    impl VendorArbiter {
        fn new() -> Self {
            Self {
                tx: Mutex::new(()),
                stop: AtomicBool::new(false),
                zero_pending: AtomicBool::new(false),
                poisoned: AtomicBool::new(false),
            }
        }
        fn background_paused(&self) -> bool {
            self.stop.load(Ordering::Acquire) || self.zero_pending.load(Ordering::Acquire)
        }
        fn poison_if_needed(&self, e: &ProbeError) {
            if matches!(
                e.code(),
                "FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED" | "FLYDIGI_GRIP_IO_POISONED"
            ) {
                self.poisoned.store(true, Ordering::Release)
            }
        }
        // Call while the output still owns tx. If an overlapped motor write
        // could remain pending, the cloned watchdog IO must not issue another
        // query in the gap before the outer session observes the error.
        // Even confirmed output failures are terminal for future background
        // exchanges; only the already-owned zero path may proceed afterward.
        fn output_result<T>(&self, result: ProbeResult<T>) -> ProbeResult<T> {
            if let Err(ref e) = result {
                self.poison_if_needed(e);
                self.stop.store(true, Ordering::Release);
            }
            result
        }
    }
    struct ZeroPriority<'a>(&'a VendorArbiter);
    impl<'a> ZeroPriority<'a> {
        fn enter(a: &'a VendorArbiter) -> Self {
            a.zero_pending.store(true, Ordering::Release);
            Self(a)
        }
    }
    impl Drop for ZeroPriority<'_> {
        fn drop(&mut self) {
            self.0.zero_pending.store(false, Ordering::Release);
        }
    }
    fn bounded_zero_lock(a: &VendorArbiter) -> ProbeResult<std::sync::MutexGuard<'_, ()>> {
        let start = Instant::now();
        loop {
            match a.tx.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(error(
                        "FLYDIGI_RECEIVER_ZERO",
                        "vendor transaction lock poisoned",
                    ));
                }
                Err(std::sync::TryLockError::WouldBlock)
                    if start.elapsed() < RECEIVER_ZERO_LOCK =>
                {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(_) => {
                    return Err(error(
                        "FLYDIGI_RECEIVER_ZERO",
                        "watchdog transaction did not release in 130ms; physical stop unverified",
                    ));
                }
            }
        }
    }
    #[cfg(test)]
    #[test]
    fn receiver_watchdog_zero_priority_is_independent_of_metadata_and_terminal_stop() {
        let arb = VendorArbiter::new();
        {
            let _intent = ZeroPriority::enter(&arb);
            assert!(arb.background_paused());
            let _tx = bounded_zero_lock(&arb).unwrap();
        }
        assert!(!arb.background_paused());
        let held = arb.tx.lock().unwrap();
        let at = Instant::now();
        let intent = ZeroPriority::enter(&arb);
        assert!(bounded_zero_lock(&arb).is_err());
        assert!(at.elapsed() >= RECEIVER_ZERO_LOCK);
        arb.stop.store(true, Ordering::Release);
        drop(held);
        drop(intent);
        assert!(arb.background_paused(), "terminal stop can never unpause");
    }
    #[cfg(test)]
    #[test]
    fn receiver_output_failure_closes_arbiter_before_releasing_transaction() {
        for (code, poisoned) in [
            ("FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED", true),
            ("FLYDIGI_GRIP_IO_POISONED", true),
            ("FLYDIGI_GRIP_IO_TIMEOUT", false),
            ("FLYDIGI_GRIP_IO_SHORT_WRITE", false),
        ] {
            let a = VendorArbiter::new();
            let tx = a.tx.lock().unwrap();
            assert!(!a.background_paused());
            a.output_result::<()>(Ok(())).unwrap();
            assert!(!a.background_paused());
            assert!(
                a.output_result::<()>(Err(error(code, "synthetic output failure")))
                    .is_err()
            );
            // State is already visible before the output guard releases.
            assert!(a.background_paused());
            assert_eq!(a.poisoned.load(Ordering::Acquire), poisoned);
            drop(tx);
            assert!(a.background_paused(), "no watchdog query may resume");
            // The original-handle zero path can obtain tx, but checks the
            // poisoned bit and refuses an overlapping write if uncertain.
            let _zero = bounded_zero_lock(&a).unwrap();
            assert_eq!(a.poisoned.load(Ordering::Acquire), poisoned);
        }
    }
    fn state_sample(input: &Arc<Mutex<MonitorSample>>) -> ProbeResult<MonitorSample> {
        input.lock().map(|m| m.clone()).map_err(|_| {
            error(
                "FLYDIGI_RECEIVER_MONITOR_STOP",
                "input monitor state unavailable",
            )
        })
    }
    /// One short read/query transaction. Metadata enumeration is kept outside
    /// this lock; no output is ever queued by the watchdog. Stop/zero wins
    /// before acquiring it and before sending any subsequent query.
    fn watch_query(
        a: &VendorArbiter,
        cutoff: &OnceLock<Instant>,
        file: &File,
        io: &mut OverlappedIo,
        frame: [u8; REPORT_BYTES],
    ) -> ProbeResult<Option<[u8; REPORT_BYTES]>> {
        if a.background_paused() || cutoff.get().is_some() {
            return Ok(None);
        }
        let _guard = match a.tx.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(None),
            Err(_) => {
                return Err(error(
                    "FLYDIGI_RECEIVER_WATCHDOG",
                    "vendor transaction lock poisoned",
                ));
            }
        };
        if a.background_paused() || cutoff.get().is_some() {
            return Ok(None);
        }
        let result = (|| -> ProbeResult<[u8; REPORT_BYTES]> {
            let h = HANDLE(file.as_raw_handle());
            if !unsafe { HidD_FlushQueue(h) } {
                return Err(error(
                    "FLYDIGI_RECEIVER_QUEUE",
                    "watchdog could not drain old vendor replies",
                ));
            }
            if a.background_paused() || cutoff.get().is_some() {
                return Err(error(
                    "FLYDIGI_RECEIVER_QUERY_PAUSED",
                    "zero/stop before query submission",
                ));
            }
            io.write(h, &frame, RECEIVER_QUERY_WRITE_MS, RECEIVER_QUERY_CANCEL_MS)?;
            let started = Instant::now();
            for _ in 0..256 {
                let remaining = Duration::from_millis(u64::from(RECEIVER_QUERY_READ_MS))
                    .saturating_sub(started.elapsed());
                if remaining.is_zero() {
                    break;
                }
                let reply = io.read(
                    h,
                    remaining.as_millis().max(1) as u32,
                    RECEIVER_QUERY_CANCEL_MS,
                )?;
                if reply[..4] == [4, 0x5a, 0xa5, frame[3]] {
                    return Ok(reply);
                }
            }
            Err(error(
                "FLYDIGI_RECEIVER_REPLY",
                "watchdog identity response missing within bounded transaction",
            ))
        })();
        match result {
            Ok(reply) => Ok(Some(reply)),
            Err(e) if e.code() == "FLYDIGI_RECEIVER_QUERY_PAUSED" => Ok(None),
            Err(e) => {
                // Still holding the original transaction: never let another
                // nonzero write race ahead of the detailed fault publication.
                a.poison_if_needed(&e);
                a.stop.store(true, Ordering::Release);
                Err(e)
            }
        }
    }
    struct IdentityWatchdog {
        state: Arc<Mutex<WatchProof>>,
        arb: Arc<VendorArbiter>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl IdentityWatchdog {
        #[allow(clippy::too_many_arguments)]
        fn start(
            vendor: File,
            mapped: File,
            paths: (String, String),
            container: Container,
            input: Arc<Mutex<MonitorSample>>,
            uid: ReceiverIdentity,
            identity_at: Instant,
            cutoff: Arc<OnceLock<Instant>>,
        ) -> ProbeResult<Self> {
            let state = Arc::new(Mutex::new(WatchProof::new(
                uid,
                identity_at,
                Instant::now(),
            )));
            let arb = Arc::new(VendorArbiter::new());
            let shared = Arc::clone(&state);
            let ctl = Arc::clone(&arb);
            let thread=thread::Builder::new().name("apex5-wireless-identity".into()).spawn(move||{
                let run=(||->ProbeResult<()>{
                    let mut io=OverlappedIo::new()?;
                    let mut info_at=None::<Instant>;
                    let mut rounds=0u64;
                    let mut pnp_ms=0u128;
                    let mut query_ms=0u128;
                    let mut report_at=Instant::now()+Duration::from_secs(1);
                    super::report_watchdog_started().map_err(|e|error("FLYDIGI_RECEIVER_WATCHDOG_REPORT",e.to_string()))?;
                    while !ctl.stop.load(Ordering::Acquire) && cutoff.get().is_none(){
                        let sample=state_sample(&input)?;
                        let (pnp_due,uid_due)={
                            let mut w=shared.lock().map_err(|_|error("FLYDIGI_RECEIVER_WATCHDOG","watchdog state unavailable"))?;
                            let now=Instant::now();
                            if cutoff.get().is_some(){break}
                            w.check(now,&sample)?;
                            (now.saturating_duration_since(w.pnp_at)>=RECEIVER_PNP_CHECK,
                             now.saturating_duration_since(w.continuity.identity_at)>=RECEIVER_IDENTITY_CHECK)
                        };
                        if pnp_due {
                            // Slow CM/HID metadata probes cannot hold the vendor
                            // transaction or delay the original-handle zero.
                            let began=Instant::now();
                            if cutoff.get().is_some(){break}
                            validate_pair(&paths.0,&paths.1,container)?;
                            if cutoff.get().is_some(){break}
                            validate_handle(&vendor)?;
                            if cutoff.get().is_some(){break}
                            MappedCaps::inspect(&mapped)?;
                            if ctl.stop.load(Ordering::Acquire){break}
                            pnp_ms=began.elapsed().as_millis();
                            let sample=state_sample(&input)?;
                            let mut w=shared.lock().map_err(|_|error("FLYDIGI_RECEIVER_WATCHDOG","watchdog state unavailable"))?;
                            let now=Instant::now();
                            if cutoff.get().is_some(){break}
                            w.renew_pnp(now,&sample)?;
                        }
                        if uid_due&&!ctl.background_paused(){
                            if let Some(at)=info_at{
                                let began=Instant::now();
                                if cutoff.get().is_some(){break}
                                if began.saturating_duration_since(at)>=Duration::from_millis(150){
                                    return Err(error("FLYDIGI_RECEIVER_UID_STALE","INFO/UID exchange interrupted before completion; no retry"))
                                }
                                if let Some(reply)=watch_query(&ctl,&cutoff,&vendor,&mut io,uid_request())?{
                                    let current=uid_response(&reply)?;
                                    let sample=state_sample(&input)?;
                                    let mut w=shared.lock().map_err(|_|error("FLYDIGI_RECEIVER_WATCHDOG","watchdog state unavailable"))?;
                                    // Never discard an already-observed bad UID
                                    // just because STOP won the outer race.
                                    w.verify_observed_uid(current)?;
                                    let now=Instant::now();
                                    if ctl.stop.load(Ordering::Acquire)||cutoff.get().is_some(){break}
                                    query_ms+=began.elapsed().as_millis();
                                    w.renew_uid(current,now,&sample)?;
                                    info_at=None;rounds=rounds.saturating_add(1);
                                }
                            } else {
                                let began=Instant::now();
                                if let Some(reply)=watch_query(&ctl,&cutoff,&vendor,&mut io,build_info_request())?{
                                    receiver_info(&reply)?;
                                    query_ms=began.elapsed().as_millis();
                                    info_at=Some(Instant::now());
                                }
                            }
                        }
                        if Instant::now()>=report_at{
                            let sample=state_sample(&input)?;
                            let (uid_at,pnp_at)={
                                let w=shared.lock().map_err(|_|error("FLYDIGI_RECEIVER_WATCHDOG","watchdog state unavailable"))?;
                                (w.continuity.identity_at,w.pnp_at)
                            };
                            let now=Instant::now();
                            super::super::super::report::level(format!("FLYDIGI_RECEIVER_WATCHDOG_STATUS reports={} timeouts={} input_age_ms={:?} uid_age_ms={} pnp_age_ms={} rounds={} last_pnp_ms={} last_uid_exchange_ms={}",
                                sample.reports,sample.timeouts,sample.latest.and_then(|at|now.checked_duration_since(at)).map(|age|age.as_millis()),
                                now.saturating_duration_since(uid_at).as_millis(),now.saturating_duration_since(pnp_at).as_millis(),rounds,pnp_ms,query_ms));
                            report_at=now+Duration::from_secs(1);
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Ok(())
                })();
                if let Err(e)=run{
                    ctl.stop.store(true, Ordering::Release);
                    if let Ok(mut w)=shared.lock(){let _=w.fail(e.clone());}
                    eprintln!("FLYDIGI_RECEIVER_WATCHDOG_STOP: {e}");
                }
            }).map_err(|e|error("FLYDIGI_RECEIVER_WATCHDOG",e.to_string()))?;
            Ok(Self {
                state,
                arb,
                thread: Some(thread),
            })
        }
        fn stop(&self) {
            self.arb.stop.store(true, Ordering::Release);
        }
    }
    impl Drop for IdentityWatchdog {
        fn drop(&mut self) {
            self.stop();
            // ProbeLock stays thread-affine in the original Owner, never
            // duplicated. The clone retains the same exclusive file object
            // until an already-submitted read-only INFO/UID operation or slow
            // metadata call unwinds. An old disconnected handle cannot retarget
            // a replacement device. Subsequent queries test stop before and
            // after acquiring the short transaction guard. Drop must not wait
            // before original-handle zero; neither collection is reopened.
            if let Some(t) = self.thread.take()
                && t.is_finished()
            {
                let _ = t.join();
            }
        }
    }

    const TERMINAL_OBSERVER_SETTLE: Duration = Duration::from_millis(300);

    /// Called only after the owner has attempted its one required zero (or
    /// established no output). Pending read-only operations can unwind, but
    /// never delay zero, acquire a new device, or submit another transaction.
    /// A missing/poisoned/unsettled verdict cannot be a successful STOP.
    fn settle_terminal_observers(
        cutoff: Instant,
        input: &Mutex<MonitorSample>,
        watch: &Mutex<WatchProof>,
        monitor_thread: &mut Option<thread::JoinHandle<()>>,
        watchdog_thread: &mut Option<thread::JoinHandle<()>>,
        budget: Duration,
    ) -> ProbeResult<()> {
        let began = Instant::now();
        while [monitor_thread.as_ref(), watchdog_thread.as_ref()]
            .into_iter()
            .flatten()
            .any(|t| !t.is_finished())
        {
            if began.elapsed() >= budget {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        let mut settled = true;
        for slot in [monitor_thread, watchdog_thread] {
            if slot.as_ref().is_some_and(|t| !t.is_finished()) {
                settled = false;
            } else if let Some(t) = slot.take() {
                settled &= t.join().is_ok();
            }
        }
        // Nonblocking independent snapshots: one busy/poisoned observer
        // cannot conceal a concrete fault already recorded by the other.
        let input = input.try_lock();
        let watch = watch.try_lock();
        if let Ok(proof) = &watch
            && let Some(fault) = &proof.terminal
        {
            return Err(fault.clone());
        }
        if let Ok(sample) = &input
            && let Some(fault) = &sample.terminal
        {
            return Err(error(
                "FLYDIGI_RECEIVER_MONITOR_STOP",
                format!(
                    "{fault}; reports={} timeouts={}",
                    sample.reports, sample.timeouts
                ),
            ));
        }
        let sample = input.map_err(|_| {
            error(
                "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED",
                "terminal mapped input verdict unavailable",
            )
        })?;
        let mut proof = watch.map_err(|_| {
            error(
                "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED",
                "terminal identity verdict unavailable",
            )
        })?;
        proof.check_terminal_cutoff(cutoff, &sample)?;
        if !settled {
            return Err(error(
                "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED",
                "read-only receiver observers did not settle cleanly within the bounded post-zero window",
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn receiver_terminal_observers_preserve_inflight_faults_and_bound_unsettled_workers() {
        use std::sync::mpsc;
        // Real concurrent background threads and the actual terminal
        // collector; the fake task body never opens a controller or audio.
        for case in 0..6 {
            let t = Instant::now();
            let input = Arc::new(Mutex::new(MonitorSample::new(t)));
            let proof = Arc::new(Mutex::new(WatchProof::new(ReceiverIdentity([7; 13]), t, t)));
            let (start, go) = mpsc::channel();
            let (latched, observed) = mpsc::channel();
            let worker_input = Arc::clone(&input);
            let worker_proof = Arc::clone(&proof);
            let worker = thread::spawn(move || {
                go.recv().unwrap();
                match case {
                    0 => (), // healthy monitor shutdown, cutoff freshness only
                    1 => {
                        worker_proof
                            .lock()
                            .unwrap()
                            .verify_observed_uid(ReceiverIdentity([8; 13]))
                            .unwrap_err();
                    }
                    2 => {
                        worker_proof.lock().unwrap().fail(error(
                            "FLYDIGI_RECEIVER_PNP_STALE",
                            "synthetic PnP failure in flight",
                        ));
                    }
                    3 => {
                        worker_input.lock().unwrap().terminal = Some(error(
                            "FLYDIGI_RECEIVER_INPUT_STALE",
                            "synthetic mapped input failure",
                        ));
                    }
                    4 => {
                        worker_proof.lock().unwrap().fail(error(
                            "FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED",
                            "synthetic uncertain read-only query cancellation",
                        ));
                    }
                    5 => {} // deliberately leave worker pending through cutoff collection
                    _ => unreachable!(),
                }
                latched.send(()).unwrap();
            });
            let mut monitor = None;
            let mut watchdog = Some(worker);
            // Fake completed zero preceding all actual collection work.
            if case != 5 {
                start.send(()).unwrap();
            }
            let verdict = settle_terminal_observers(
                t,
                &input,
                &proof,
                &mut monitor,
                &mut watchdog,
                if case == 5 {
                    Duration::from_millis(10)
                } else {
                    TERMINAL_OBSERVER_SETTLE
                },
            );
            match case {
                0 => assert!(verdict.is_ok()),
                1 => assert_eq!(verdict.unwrap_err().code(), "FLYDIGI_RECEIVER_REPAIRED"),
                2 => assert_eq!(verdict.unwrap_err().code(), "FLYDIGI_RECEIVER_PNP_STALE"),
                3 => assert_eq!(verdict.unwrap_err().code(), "FLYDIGI_RECEIVER_MONITOR_STOP"),
                4 => assert_eq!(
                    verdict.unwrap_err().code(),
                    "FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED"
                ),
                5 => {
                    assert_eq!(
                        verdict.unwrap_err().code(),
                        "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED"
                    );
                    assert!(watchdog.as_ref().is_some_and(|t| !t.is_finished()));
                    start.send(()).unwrap();
                    watchdog.take().unwrap().join().unwrap();
                }
                _ => unreachable!(),
            }
            observed.recv_timeout(Duration::from_secs(1)).unwrap();
            assert!(watchdog.is_none());
        }
    }

    #[cfg(test)]
    #[test]
    fn receiver_terminal_cutoff_distinguishes_real_expiry_from_stop_idle_and_retains_observed_faults()
     {
        let t = Instant::now();
        let cutoff = t + Duration::from_secs(1);
        let fresh = cutoff - Duration::from_millis(1);
        // Intentional STOP has no further samples. Valid proof at the cutoff
        // must not expire just because terminal collection takes time.
        let sample = MonitorSample::new(fresh);
        let mut proof = WatchProof::new(ReceiverIdentity([7; 13]), fresh, fresh);
        assert!(proof.check_terminal_cutoff(cutoff, &sample).is_ok());
        for (input_at, uid_at, pnp_at, code) in [
            (
                cutoff - INPUT_TTL,
                fresh,
                fresh,
                "FLYDIGI_RECEIVER_INPUT_STALE",
            ),
            (
                fresh,
                cutoff - RECEIVER_IDENTITY_TTL,
                fresh,
                "FLYDIGI_RECEIVER_UID_STALE",
            ),
            (
                fresh,
                fresh,
                cutoff - RECEIVER_PNP_TTL,
                "FLYDIGI_RECEIVER_PNP_STALE",
            ),
        ] {
            let sample = MonitorSample::new(input_at);
            let mut proof = WatchProof::new(ReceiverIdentity([7; 13]), uid_at, pnp_at);
            assert_eq!(
                proof
                    .check_terminal_cutoff(cutoff, &sample)
                    .unwrap_err()
                    .code(),
                code
            );
        }
        // Genuine successful observations spanning the cutoff do not produce
        // a false future timestamp fault; an already failed renewal still does.
        let mut sample = MonitorSample::new(fresh);
        let mut proof = WatchProof::new(ReceiverIdentity([7; 13]), fresh, fresh);
        let after = cutoff + Duration::from_millis(1);
        sample.accept_report(after).unwrap();
        proof.renew_pnp(after, &sample).unwrap();
        proof
            .renew_uid(ReceiverIdentity([7; 13]), after, &sample)
            .unwrap();
        assert!(proof.check_terminal_cutoff(cutoff, &sample).is_ok());
        assert!(
            proof
                .verify_observed_uid(ReceiverIdentity([8; 13]))
                .is_err()
        );
        assert_eq!(
            proof
                .check_terminal_cutoff(cutoff, &sample)
                .unwrap_err()
                .code(),
            "FLYDIGI_RECEIVER_REPAIRED"
        );
    }

    #[cfg(test)]
    #[test]
    fn receiver_terminal_known_fault_outweighs_other_observer_lock_contention() {
        let t = Instant::now();
        let input = Arc::new(Mutex::new(MonitorSample::new(t)));
        let proof = Mutex::new(WatchProof::new(ReceiverIdentity([7; 13]), t, t));
        proof.lock().unwrap().fail(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "synthetic late UID mismatch",
        ));
        let busy = Arc::clone(&input);
        let (locked, ready) = std::sync::mpsc::channel();
        let (release, go) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let _lock = busy.lock().unwrap();
            locked.send(()).unwrap();
            go.recv().unwrap();
        });
        ready.recv().unwrap();
        let mut monitor = Some(worker);
        let mut watchdog = None;
        let result = settle_terminal_observers(
            t,
            &input,
            &proof,
            &mut monitor,
            &mut watchdog,
            Duration::from_millis(10),
        );
        assert_eq!(result.unwrap_err().code(), "FLYDIGI_RECEIVER_REPAIRED");
        release.send(()).unwrap();
        monitor.take().unwrap().join().unwrap();
    }

    #[cfg(test)]
    #[test]
    fn receiver_terminal_observer_panic_is_unconfirmed_not_clean_stop() {
        let t = Instant::now();
        let input = Mutex::new(MonitorSample::new(t));
        let proof = Mutex::new(WatchProof::new(ReceiverIdentity([7; 13]), t, t));
        let mut monitor = Some(thread::spawn(|| {
            panic!("synthetic receiver observer panic")
        }));
        let mut watchdog = None;
        let error = settle_terminal_observers(
            t,
            &input,
            &proof,
            &mut monitor,
            &mut watchdog,
            TERMINAL_OBSERVER_SETTLE,
        )
        .unwrap_err();
        assert_eq!(error.code(), "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED");
        assert!(monitor.is_none());
    }

    /// Same physical receiver owner as the one-pulse lab; audio never waits
    /// for a per-grip response. Fresh input is monitored on a cloned read-only
    /// handle, while vendor identity exchanges/timed writes remain serialized.
    pub(in crate::win) struct ContinuousOwner {
        owner: Owner,
        monitor: Option<InputMonitor>,
        watch: Option<IdentityWatchdog>,
        cutoff: Arc<OnceLock<Instant>>,
        startup_verified: bool,
    }
    impl ContinuousOwner {
        pub(super) fn new(owner: Owner) -> Self {
            Self {
                owner,
                monitor: None,
                watch: None,
                cutoff: Arc::new(OnceLock::new()),
                startup_verified: false,
            }
        }
        fn basic_health(&self) -> ProbeResult<()> {
            let input = self
                .monitor
                .as_ref()
                .ok_or_else(|| error("FLYDIGI_RECEIVER_INPUT_STALE", "no input monitor"))?;
            let watch = self
                .watch
                .as_ref()
                .ok_or_else(|| error("FLYDIGI_RECEIVER_CONTINUITY", "no owner watchdog"))?;
            let sample = state_sample(&input.last)?;
            let mut proof = watch
                .state
                .lock()
                .map_err(|_| error("FLYDIGI_RECEIVER_WATCHDOG", "watchdog state unavailable"))?;
            proof.check(Instant::now(), &sample)?;
            if input.stop.load(Ordering::Acquire)
                || watch.arb.stop.load(Ordering::Acquire)
                || input.thread.as_ref().is_some_and(|t| t.is_finished())
                || watch.thread.as_ref().is_some_and(|t| t.is_finished())
            {
                return Err(error(
                    "FLYDIGI_RECEIVER_WATCHDOG_STOP",
                    "receiver observer stopped or fault publication pending",
                ));
            }
            Ok(())
        }
        fn final_device_health(&self) -> ProbeResult<()> {
            // After the host final-authority callback, take no blocking lock.
            // An unavailable/changed snapshot denies the write before submit.
            let input = self.monitor.as_ref().ok_or_else(|| {
                error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver monitor unavailable",
                )
            })?;
            let watch = self.watch.as_ref().ok_or_else(|| {
                error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver watchdog unavailable",
                )
            })?;
            let sample = input
                .last
                .try_lock()
                .map_err(|_| {
                    error(
                        "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                        "receiver monitor snapshot busy",
                    )
                })?
                .clone();
            let mut proof = watch.state.try_lock().map_err(|_| {
                error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver watchdog snapshot busy",
                )
            })?;
            if watch.arb.background_paused()
                || watch.arb.poisoned.load(Ordering::Acquire)
                || input.stop.load(Ordering::Acquire)
                || input.thread.as_ref().is_some_and(|t| t.is_finished())
                || watch.thread.as_ref().is_some_and(|t| t.is_finished())
            {
                return Err(error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver stopped or zero pending",
                ));
            }
            proof
                .check(Instant::now(), &sample)
                .map_err(|e| error("FLYDIGI_GRIP_AUTHORIZATION_REVOKED", format!("{e}")))
        }
        fn zero_original_handle(&mut self) -> ProbeResult<()> {
            if self.owner.zero_attempted {
                return Err(error(
                    "FLYDIGI_RECEIVER_ZERO",
                    "original owner zero already attempted; physical stop unverified",
                ));
            }
            self.owner.zero_attempted = true;
            let watch = self
                .watch
                .as_ref()
                .ok_or_else(|| error("FLYDIGI_RECEIVER_ZERO", "no original receiver watchdog"))?;
            let arb = Arc::clone(&watch.arb);
            let _priority = ZeroPriority::enter(&arb);
            self.owner.gap();
            let _transaction = arb.output_result(bounded_zero_lock(&arb))?;
            if arb.poisoned.load(Ordering::Acquire) {
                return Err(error(
                    "FLYDIGI_RECEIVER_ZERO",
                    "watchdog I/O cancellation uncertain; no overlapping zero; physical stop unverified",
                ));
            }
            arb.output_result(validate_handle(&self.owner.vendor))?;
            arb.output_result(self.owner.transmit(GripLevel::ZERO))?;
            self.owner.dirty = false;
            Ok(())
        }
        fn stop_background(&self) {
            // First stop wins. Never refresh a deliberately ended proof.
            self.cutoff.get_or_init(Instant::now);
            if let Some(w) = &self.watch {
                w.stop();
            }
            if let Some(m) = &self.monitor {
                m.stop();
            }
        }
    }
    impl Drop for ContinuousOwner {
        fn drop(&mut self) {
            self.stop_background();
            if self.owner.dirty && !self.owner.zero_attempted {
                let _ = self.zero_original_handle();
            }
        }
    }
    impl ContinuousOwner {
        pub(super) fn prepare_startup(&mut self, check: &mut StartupGuard<'_>) -> ProbeResult<()> {
            if self.watch.is_some() {
                return Err(error(
                    "FLYDIGI_RECEIVER_CONTINUITY",
                    "owner cannot be rearmed",
                ));
            }
            let (uid, identity_at, fresh) = qualify_continuous_startup(&mut self.owner, check)?;
            startup_guard(check)?;
            startup_stage("observers")?;
            let map = self
                .owner
                .mapped
                .try_clone()
                .map_err(|e| error("FLYDIGI_RECEIVER_MONITOR", e.to_string()))?;
            startup_guard(check)?;
            let input = InputMonitor::start(map, fresh, Arc::clone(&self.cutoff))?;
            let vendor_watch = self
                .owner
                .vendor
                .try_clone()
                .map_err(|e| error("FLYDIGI_RECEIVER_WATCHDOG", e.to_string()))?;
            let mapped_watch = self
                .owner
                .mapped
                .try_clone()
                .map_err(|e| error("FLYDIGI_RECEIVER_WATCHDOG", e.to_string()))?;
            startup_guard(check)?;
            let watch = IdentityWatchdog::start(
                vendor_watch,
                mapped_watch,
                (
                    self.owner.vendor_path.clone(),
                    self.owner.mapped_path.clone(),
                ),
                self.owner.container,
                Arc::clone(&input.last),
                uid,
                identity_at,
                Arc::clone(&self.cutoff),
            )?;
            self.monitor = Some(input);
            self.watch = Some(watch);
            startup_guard(check)?;
            self.basic_health()?;
            self.startup_verified = true;
            Ok(())
        }
    }
    impl OutputTransport for ContinuousOwner {
        fn verify_info(&mut self) -> ProbeResult<DeviceInfo> {
            if !std::mem::take(&mut self.startup_verified) {
                return Err(error(
                    "FLYDIGI_RECEIVER_CONTINUITY",
                    "owner has no single-use startup proof",
                ));
            }
            self.basic_health()?;
            Ok(DeviceInfo {
                device_type: 128,
                model: "Apex 5 wireless validation",
                firmware: [7, 0, 4, 5],
            })
        }
        fn revalidate(&mut self) -> ProbeResult<()> {
            self.basic_health()
        }
        fn health(&mut self, _now: Instant) -> ProbeResult<()> {
            self.basic_health()
        }
        fn terminal_stop(&mut self) {
            self.stop_background();
        }
        fn terminal_result(&mut self) -> ProbeResult<()> {
            let cutoff = *self.cutoff.get().ok_or_else(|| {
                error(
                    "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED",
                    "receiver terminal cutoff missing",
                )
            })?;
            let monitor = self.monitor.as_mut().ok_or_else(|| {
                error(
                    "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED",
                    "receiver mapped observer missing",
                )
            })?;
            let watch = self.watch.as_mut().ok_or_else(|| {
                error(
                    "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED",
                    "receiver identity observer missing",
                )
            })?;
            settle_terminal_observers(
                cutoff,
                &monitor.last,
                &watch.state,
                &mut monitor.thread,
                &mut watch.thread,
                TERMINAL_OBSERVER_SETTLE,
            )
        }

        fn write_grip(&mut self, level: GripLevel, now: Instant) -> ProbeResult<Instant> {
            if !level.is_zero() {
                return Err(error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver nonzero requires final source and host authorization",
                ));
            }
            self.zero_original_handle()?;
            Ok(Instant::now().max(now))
        }
        fn write_grip_authorized(
            &mut self,
            level: GripLevel,
            now: Instant,
            authorize: &mut dyn FnMut() -> bool,
        ) -> ProbeResult<Instant> {
            if level.is_zero() {
                return self.write_grip(level, now);
            }
            if level.left > LOW_LEVEL || level.right > LOW_LEVEL {
                return Err(error(
                    "FLYDIGI_RECEIVER_LEVEL",
                    "wireless validation cap exceeded",
                ));
            }
            self.owner.gap();
            self.basic_health()?;
            let arb = Arc::clone(&self.watch.as_ref().expect("verified watchdog").arb);
            let _transaction = match arb.tx.try_lock() {
                Ok(g) => g,
                Err(std::sync::TryLockError::WouldBlock) => {
                    return Err(error(
                        "FLYDIGI_GRIP_WRITE_DEFERRED",
                        "identity transaction in progress; hold latest only",
                    ));
                }
                Err(_) => {
                    return Err(error(
                        "FLYDIGI_RECEIVER_WATCHDOG",
                        "vendor transaction lock poisoned",
                    ));
                }
            };
            self.basic_health()?;
            // All potentially blocking locks precede source/host permission.
            if arb.background_paused() || arb.poisoned.load(Ordering::Acquire) || !authorize() {
                return Err(error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver final source/host authority revoked",
                ));
            }
            self.final_device_health()?;
            self.owner.dirty = true;
            self.owner.zero_attempted = false;
            arb.output_result(self.owner.transmit(level))?;
            Ok(Instant::now().max(now))
        }
        fn emergency_zero(&mut self) -> ProbeResult<()> {
            self.zero_original_handle()
        }
    }
}

#[cfg(feature = "receiver-runtime")]
pub(in crate::win) struct ReceiverFactory<'a> {
    mapped: &'a str,
    check: &'a mut StartupGuard<'a>,
}
#[cfg(feature = "receiver-runtime")]
impl<'a> ReceiverFactory<'a> {
    pub(in crate::win) fn new(mapped: &'a str, check: &'a mut StartupGuard<'a>) -> Self {
        Self { mapped, check }
    }
}
#[cfg(feature = "receiver-runtime")]
impl GripOwnerFactory for ReceiverFactory<'_> {
    type Owner = hardware::ContinuousOwner;
    fn open(&mut self, target: &GripTarget) -> ProbeResult<Self::Owner> {
        startup_guard(self.check)?;
        startup_stage("owner")?;
        let mut owner = hardware::ContinuousOwner::new(hardware::Owner::acquire(
            &target.path,
            self.mapped,
            &target.container_hex,
        )?);
        startup_guard(self.check)?;
        owner.prepare_startup(self.check)?;
        startup_guard(self.check)?;
        Ok(owner)
    }
}

/// Pure transport underneath the actual production DSP/grip-session state
/// machine. No Windows HID, audio capture or real host lease is opened here.
#[cfg(any(test, feature = "lab-receiver-grip"))]
struct MockContinuous {
    shared: std::sync::Arc<std::sync::Mutex<MockRadio>>,
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
struct MockRadio {
    proof: WatchProof,
    uid: ReceiverIdentity,
    now: Instant,
    input_at: Option<Instant>,
    busy: bool,
    writes: Vec<GripLevel>,
    zero_attempts: usize,
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl MockRadio {
    fn sample(&self) -> MonitorSample {
        MonitorSample {
            latest: self.input_at,
            reports: 1,
            timeouts: 0,
            terminal: None,
        }
    }
    fn observe(&mut self, now: Instant, pnp: bool, uid: bool) -> ProbeResult<()> {
        self.input_at = Some(now);
        let sample = self.sample();
        if pnp {
            self.proof.renew_pnp(now, &sample)?;
        }
        if uid {
            self.proof.renew_uid(self.uid, now, &sample)?;
        }
        Ok(())
    }
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl MockContinuous {
    fn new(now: Instant) -> Self {
        let uid = ReceiverIdentity([42; 13]);
        Self {
            shared: std::sync::Arc::new(std::sync::Mutex::new(MockRadio {
                proof: WatchProof::new(uid, now, now),
                uid,
                now,
                input_at: Some(now),
                busy: false,
                writes: vec![],
                zero_attempts: 0,
            })),
        }
    }
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl OutputTransport for MockContinuous {
    fn verify_info(&mut self) -> ProbeResult<DeviceInfo> {
        Ok(DeviceInfo {
            device_type: 128,
            model: "synthetic receiver",
            firmware: [7, 0, 4, 5],
        })
    }
    fn health(&mut self, now: Instant) -> ProbeResult<()> {
        let mut radio = self.shared.lock().expect("fake receiver");
        radio.now = now;
        let sample = radio.sample();
        radio.proof.check(now, &sample)
    }
    fn revalidate(&mut self) -> ProbeResult<()> {
        let mut radio = self.shared.lock().expect("fake receiver");
        let (now, sample) = (radio.now, radio.sample());
        radio.proof.check(now, &sample)
    }
    fn write_grip(&mut self, level: GripLevel, now: Instant) -> ProbeResult<Instant> {
        let mut radio = self.shared.lock().expect("fake receiver");
        radio.writes.push(level);
        if level.is_zero() {
            radio.zero_attempts += 1;
        }
        Ok(now)
    }
    fn write_grip_authorized(
        &mut self,
        level: GripLevel,
        now: Instant,
        authorize: &mut dyn FnMut() -> bool,
    ) -> ProbeResult<Instant> {
        if !level.is_zero() && self.shared.lock().unwrap().busy {
            return Err(error(
                "FLYDIGI_GRIP_WRITE_DEFERRED",
                "synthetic vendor query holds transaction",
            ));
        }
        self.revalidate()?;
        if !level.is_zero() && !authorize() {
            return Err(error(
                "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                "synthetic stale source",
            ));
        }
        self.write_grip(level, now)
    }
    fn emergency_zero(&mut self) -> ProbeResult<()> {
        let mut radio = self.shared.lock().expect("fake receiver");
        radio.zero_attempts += 1;
        radio.writes.push(GripLevel::ZERO);
        Ok(())
    }
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
fn offline_continuous_self_test() -> ProbeResult<()> {
    let fail = || {
        error(
            "FLYDIGI_RECEIVER_SELFTEST",
            "synthetic receiver/session invariant failed",
        )
    };
    let gate = SessionGate {
        audio_started: true,
        grip_enabled: true,
        source_pure: false,
        session_name_valid: true,
        parent_alive: true,
        host_lease_valid: true,
        endpoint_generation: 1,
    };
    let config = GripSessionConfig {
        max_level: LOW_LEVEL,
        ..Default::default()
    };
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let make = || -> ProbeResult<_> {
        let mock = MockContinuous::new(t);
        let state = mock.shared.clone();
        let grip = DirectGripSession::start_with_owner(mock, gate, config, t)?;
        Ok((grip, state))
    };
    let (mut s, radio) = make()?;
    // Synthetic quantized left/right DSP output reaches the same paced
    // session as real audio. Cap, overwrite latest, stop priority, no rearm.
    s.on_quantized_authorized(at(0), 255, 8, true, &mut || true);
    s.on_quantized_authorized(at(10), 7, 255, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(LOW_LEVEL, 8)] {
        return Err(fail());
    }
    radio.lock().unwrap().input_at = Some(at(50));
    s.host_heartbeat(at(50));
    s.on_quantized_authorized(at(50), 5, 100, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(LOW_LEVEL, 8), GripLevel::new(5, LOW_LEVEL)]
    {
        return Err(fail());
    }
    radio.lock().unwrap().input_at = None;
    s.on_quantized_authorized(at(51), 255, 255, true, &mut || true);
    if s.state() != SessionState::Faulted || radio.lock().unwrap().zero_attempts != 1 {
        return Err(fail());
    }
    radio.lock().unwrap().input_at = Some(at(60));
    s.on_quantized_authorized(at(60), 26, 26, true, &mut || true);
    s.stop(at(70));
    if radio.lock().unwrap().writes
        != [
            GripLevel::new(LOW_LEVEL, 8),
            GripLevel::new(5, LOW_LEVEL),
            GripLevel::ZERO,
        ]
    {
        return Err(fail());
    }

    let (mut s, radio) = make()?;
    s.on_quantized_authorized(t, 26, 0, true, &mut || true);
    radio.lock().unwrap().input_at = Some(at(50));
    s.on_quantized_authorized(at(50), 0, 26, true, &mut || false);
    let mut revoked = gate;
    revoked.host_lease_valid = false;
    s.update_gate(at(51), revoked);
    s.on_quantized_authorized(at(60), 26, 26, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(26, 0), GripLevel::ZERO]
        || s.state() != SessionState::Stopped
    {
        return Err(fail());
    }

    let (mut s, radio) = make()?;
    s.on_quantized_authorized(t, 0, 26, true, &mut || true);
    {
        let mut radio = radio.lock().unwrap();
        radio.uid = ReceiverIdentity([43; 13]);
        if radio.observe(at(50), true, true).is_ok() {
            return Err(fail());
        }
    }
    s.on_quantized_authorized(at(50), 26, 26, true, &mut || true);
    if s.state() != SessionState::Faulted
        || radio.lock().unwrap().writes != [GripLevel::new(0, 26), GripLevel::ZERO]
    {
        return Err(fail());
    }

    let (mut s, radio) = make()?;
    s.on_quantized_authorized(t, 26, 26, true, &mut || true);
    radio.lock().unwrap().input_at = Some(at(501));
    s.host_heartbeat(at(501));
    s.on_quantized_authorized(at(501), 26, 26, true, &mut || true);
    if s.state() != SessionState::Faulted || radio.lock().unwrap().zero_attempts != 1 {
        return Err(fail());
    }

    // Reproduce the incident's >900ms audio/first-loop stall. A physically
    // fresh input/UID/PnP watchdog advances independently, even when no PCM
    // is yet being rendered. Generate original synthetic PCM, and prove a
    // stale captured block still cannot use that healthy device proof.
    // RC21's old audio-loop-only proof: even with a genuine recent input,
    // without an independent UID poll a 950ms audio pause revokes the owner.
    let mut old = ContinuityProof::new(ReceiverIdentity([42; 13]), t);
    if old.check(at(950), Some(at(950))).err().map(|e| e.code())
        != Some("FLYDIGI_RECEIVER_UID_STALE")
    {
        return Err(fail());
    }
    let (mut s, radio) = make()?;
    for ms in (50..=950).step_by(50) {
        radio
            .lock()
            .unwrap()
            .observe(at(ms), ms % 100 == 0, ms % 200 == 0)?;
    }
    let profile = [crate::protocol::GripChannel {
        gain: 1.0,
        threshold: 0.05,
        ..Default::default()
    }; 2];
    let mut layers = crate::dsp::FlydigiLayers::new(48_000);
    for i in 0..4800 {
        let x = (std::f32::consts::TAU * 92.0 * i as f32 / 48000.0).sin() * 0.65;
        layers.push_protected([x, 0.0], [x, 0.0], 1.0, profile, 0);
    }
    let levels = layers.output_with_age(
        profile,
        LOW_LEVEL,
        crate::dsp::GripStyle::Rich,
        Duration::ZERO,
    );
    if levels[0] == 0 || levels[0] > LOW_LEVEL || levels[1] != 0 {
        return Err(fail());
    }
    if layers.output_with_age(
        profile,
        LOW_LEVEL,
        crate::dsp::GripStyle::Rich,
        Duration::from_millis(50),
    ) != [0, 0]
    {
        return Err(fail());
    }
    s.host_heartbeat(at(950));
    s.on_quantized_authorized(at(950), levels[0], levels[1], true, &mut || false);
    if s.state() != SessionState::Running || !radio.lock().unwrap().writes.is_empty() {
        return Err(fail());
    }
    radio.lock().unwrap().observe(at(1000), true, true)?;
    s.host_heartbeat(at(1000));
    s.on_quantized_authorized(at(1000), levels[0], levels[1], true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(levels[0], 0)] {
        return Err(fail());
    }
    s.stop(at(1010));
    if radio.lock().unwrap().zero_attempts != 1 {
        return Err(fail());
    }

    // Busy read-only vendor transaction defers the latest frame without
    // actuating, flushing the current output, or renewing stale audio.
    let (mut s, radio) = make()?;
    radio.lock().unwrap().busy = true;
    s.on_quantized_authorized(t, 26, 0, true, &mut || true);
    if !radio.lock().unwrap().writes.is_empty() {
        return Err(fail());
    }
    radio.lock().unwrap().busy = false;
    radio.lock().unwrap().observe(at(50), false, false)?;
    s.on_quantized_authorized(at(50), 0, 10, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(0, 10)] {
        return Err(fail());
    }
    radio.lock().unwrap().busy = true;
    s.on_quantized_authorized(at(100), 26, 0, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(0, 10)] {
        return Err(fail());
    }
    s.stop(at(105));
    if radio.lock().unwrap().writes != [GripLevel::new(0, 10), GripLevel::ZERO] {
        return Err(fail());
    }

    // PnP worker blocked while input and UID are still fresh: terminal at
    // the PnP age boundary and exactly one original-owner zero. Metadata
    // read does not own the vendor transaction lock; no reopening.
    let (mut s, radio) = make()?;
    s.on_quantized_authorized(t, 10, 20, true, &mut || true);
    radio.lock().unwrap().observe(at(200), false, true)?;
    radio.lock().unwrap().observe(at(250), false, false)?;
    s.host_heartbeat(at(250));
    s.on_quantized_authorized(at(250), 26, 26, true, &mut || true);
    if s.state() != SessionState::Faulted
        || s.fault().map(|e| e.code()) != Some("FLYDIGI_RECEIVER_PNP_STALE")
        || radio.lock().unwrap().writes != [GripLevel::new(10, 20), GripLevel::ZERO]
    {
        return Err(fail());
    }
    let mut radio = radio.lock().unwrap();
    if radio.observe(at(251), true, true).is_ok() {
        return Err(fail());
    }
    drop(radio);

    // A bounded cancelled read never refreshes sample time; stationary but
    // genuinely new samples are valid, missing reports do not pass the TTL.
    let mut sample = MonitorSample::new(t);
    if !sample.timeout_is_still_fresh(at(100))
        || !sample.timeout_is_still_fresh(at(200))
        || sample.timeout_is_still_fresh(at(250))
        || sample.latest != Some(t)
    {
        return Err(fail());
    }
    if sample.accept_report(at(249)).is_ok() {
        return Err(fail());
    }
    let mut proof = WatchProof::new(ReceiverIdentity([7; 13]), t, t);
    if proof.check(at(250), &sample).err().map(|e| e.code())
        != Some("FLYDIGI_RECEIVER_MONITOR_STOP")
    {
        return Err(fail());
    }
    let mut late = MonitorSample::new(t);
    if late.accept_report(at(250)).is_ok() || late.accept_report(at(100)).is_ok() {
        return Err(fail());
    }
    let mut stationary = MonitorSample::new(t);
    if !stationary.timeout_is_still_fresh(at(100)) {
        return Err(fail());
    }
    stationary.accept_report(at(200))?;
    stationary.accept_report(at(400))?;
    if stationary.reports != 2 || stationary.timeouts != 1 || stationary.latest != Some(at(400)) {
        return Err(fail());
    }
    // No nonzero output already attempted: stop must not emit redundant zero.
    let (mut clean, radio) = make()?;
    clean.stop(t);
    if !radio.lock().unwrap().writes.is_empty() {
        return Err(fail());
    }
    Ok(())
}

/// The host's worker stderr is a terminal fault channel. A healthy
/// watchdog transition must share the ordered stdout control stream with
/// AUDIO_ENDPOINT and READY, not accidentally invalidate the host lease.
/// The physical watchdog and the cross-process software fixture use this
/// exact emitter. Real MONITOR_STOP/WATCHDOG_STOP errors still use stderr.
#[cfg(feature = "receiver-runtime")]
pub(in crate::win) fn report_watchdog_started() -> super::super::Result<()> {
    super::super::report::control(
        "FLYDIGI_RECEIVER_WATCHDOG_STARTED input_ttl_ms=250 uid_ttl_ms=500 pnp_ttl_ms=250".into(),
    )
}

#[cfg(feature = "lab-receiver-grip")]
pub(in crate::win) fn continuous_software_self_test() -> super::super::Result<()> {
    offline_continuous_self_test()?;
    super::super::flydigi_direct::receiver_output_software_self_test();
    println!("receiver_continuous_selftest=passed hardware=false");
    Ok(())
}

/// Software fake is exercised by the same CLI dispatch and orchestration as
/// the real feature build. No fake DTO can ever reach the hardware path.
#[cfg(any(test, feature = "lab-receiver-grip"))]
struct Fake {
    uid: ReceiverIdentity,
    ids: u32,
    repair: bool,
    stale: bool,
    no_motion: bool,
    fail_pre: bool,
    fail_pulse: bool,
    fail_zero: bool,
    pre_receipt: GripReceipt,
    pulse_receipt: GripReceipt,
    zero_receipt: GripReceipt,
    cancelled: bool,
    writes: Vec<GripLevel>,
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl Default for Fake {
    fn default() -> Self {
        Self {
            uid: ReceiverIdentity([7; 13]),
            ids: 0,
            repair: false,
            stale: false,
            no_motion: false,
            fail_pre: false,
            fail_pulse: false,
            fail_zero: false,
            pre_receipt: GripReceipt::PayloadOneGenericPositive,
            pulse_receipt: GripReceipt::PayloadOneGenericPositive,
            zero_receipt: GripReceipt::PayloadOneGenericPositive,
            cancelled: false,
            writes: vec![],
        }
    }
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
impl ReceiverIo for Fake {
    fn identity(&mut self) -> ProbeResult<ReceiverIdentity> {
        self.ids += 1;
        Ok(if self.repair && self.ids > 1 {
            ReceiverIdentity([8; 13])
        } else {
            self.uid
        })
    }
    fn awake(&mut self, need_motion: bool) -> ProbeResult<Instant> {
        if need_motion && self.no_motion {
            return Err(error("MOCK_NO_MOTION", ""));
        }
        Ok(if !need_motion && self.stale {
            Instant::now() - INPUT_TTL
        } else {
            Instant::now()
        })
    }
    fn cancelled(&self) -> bool {
        self.cancelled
    }
    fn grip(
        &mut self,
        l: GripLevel,
        allow: &mut dyn FnMut(Instant) -> bool,
    ) -> ProbeResult<GripReceipt> {
        if !allow(Instant::now()) {
            return Err(error("MOCK_AUTH", ""));
        }
        self.writes.push(l);
        if l.is_zero() && self.fail_pre || !l.is_zero() && self.fail_pulse {
            return Err(error("MOCK_ACK", ""));
        }
        Ok(if l.is_zero() {
            self.pre_receipt
        } else {
            self.pulse_receipt
        })
    }
    #[cfg(any(test, feature = "lab-receiver-grip"))]
    fn zero_original(&mut self) -> ProbeResult<GripReceipt> {
        self.writes.push(GripLevel::ZERO);
        if self.fail_zero {
            Err(error("MOCK_ZERO", ""))
        } else {
            Ok(self.zero_receipt)
        }
    }
    #[cfg(any(test, feature = "lab-receiver-grip"))]
    fn wait_until(&mut self, _: Instant) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(any(test, feature = "lab-receiver-grip"))]
enum LabAction {
    Zero,
    Strict(GripLevel),
    Experimental(GripLevel),
}
#[cfg(any(test, feature = "lab-receiver-grip"))]
fn parse_action(args: &[String]) -> ProbeResult<LabAction> {
    let action = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["zero", "--confirm-wireless-zero-check"] => LabAction::Zero,
        ["left", "--confirm-wireless-low-pulse"] => LabAction::Strict(GripLevel::new(LOW_LEVEL, 0)),
        ["right", "--confirm-wireless-low-pulse"] => {
            LabAction::Strict(GripLevel::new(0, LOW_LEVEL))
        }
        [
            "experimental-left",
            "--acknowledge-unknown-reply",
            "--confirm-wireless-experimental-low-pulse",
        ] => LabAction::Experimental(GripLevel::new(LOW_LEVEL, 0)),
        [
            "experimental-right",
            "--acknowledge-unknown-reply",
            "--confirm-wireless-experimental-low-pulse",
        ] => LabAction::Experimental(GripLevel::new(0, LOW_LEVEL)),
        _ => {
            return Err(error(
                "FLYDIGI_RECEIVER_AUTHORIZATION",
                "exact zero, strict one-side, or experimental one-side with both independent confirmations required",
            ));
        }
    };
    Ok(action)
}

#[cfg(feature = "lab-receiver-grip")]
pub(in crate::win) fn cli(args: &[String]) -> super::super::Result<()> {
    if args == ["--software-self-test"] {
        let mut io = Fake::default();
        let left = GripLevel::new(LOW_LEVEL, 0);
        let mut unknown = Fake {
            pre_receipt: GripReceipt::PayloadZeroUnknown,
            pulse_receipt: GripReceipt::PayloadZeroUnknown,
            zero_receipt: GripReceipt::PayloadZeroUnknown,
            ..Default::default()
        };
        let mut zero_only = Fake {
            pre_receipt: GripReceipt::PayloadZeroUnknown,
            ..Default::default()
        };
        if run_probe(&mut io, left).is_ok()
            && io.writes == [GripLevel::ZERO, left, GripLevel::ZERO]
            && run_probe_with_policy(&mut unknown, left, ReplyPolicy::ExperimentalUnknown).is_ok()
            && unknown.writes == [GripLevel::ZERO, left, GripLevel::ZERO]
            && run_zero_check(&mut zero_only) == Ok(GripReceipt::PayloadZeroUnknown)
            && zero_only.writes == [GripLevel::ZERO]
        {
            println!("receiver_lab_selftest=passed hardware=false");
            return Ok(());
        }
        return Err("wireless lab self-test failure".into());
    }
    let [path, ig, container, mode @ ..] = args else {
        return Err("Usage: --flydigi-receiver-grip-probe-v1 <vendor path> <mapped IG path> <container hex> zero --confirm-wireless-zero-check OR left|right --confirm-wireless-low-pulse OR experimental-left|experimental-right --acknowledge-unknown-reply --confirm-wireless-experimental-low-pulse".into());
    };
    let action = parse_action(mode)?;
    let _cancel = CancelGuard::install()?;
    let mut io = hardware::Owner::acquire(path, ig, container)?;
    println!(
        "Wireless lab: move the left stick now and keep moving until this check finishes. No trigger writes."
    );
    match action {
        LabAction::Zero => {
            let r = run_zero_check(&mut io)?;
            println!(
                "receiver_lab_zero_only=yes matching_reply=yes reply_payload_byte0={} execution_unknown=yes physical_stop_verified=no nonzero_sent=no",
                r.payload()
            );
        }
        LabAction::Strict(level) | LabAction::Experimental(level) => {
            let (receipts, mode) = match action {
                LabAction::Strict(_) => (run_probe(&mut io, level)?, "strict"),
                LabAction::Experimental(_) => (
                    run_probe_with_policy(&mut io, level, ReplyPolicy::ExperimentalUnknown)?,
                    "experimental_unknown_reply",
                ),
                LabAction::Zero => unreachable!(),
            };
            println!(
                "receiver_lab_mode={} matching_replies=yes prezero_payload_byte0={} pulse_payload_byte0={} zero_payload_byte0={} execution_unknown=yes physical_output_verified=no physical_stop_verified=no automatic_restart=no",
                mode,
                receipts.prezero.payload(),
                receipts.pulse.payload(),
                receipts.zero.payload()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn continuous_receiver_session_latest_only_rejects_loss_and_revocation() {
        offline_continuous_self_test().unwrap();
    }
    #[test]
    fn exact_receiver_info_uid_ack_and_motion() {
        let mut info = [0u8; 32];
        info[..8].copy_from_slice(&[4, 0x5a, 0xa5, 1, 1, 0, 128, 2]);
        info[16..18].copy_from_slice(&[0x70, 0x45]);
        receiver_info(&info).unwrap();
        for (at, byte) in [(7, 1), (7, 0), (6, 149), (17, 0x46), (4, 2)] {
            let mut bad = info;
            bad[at] = byte;
            assert!(receiver_info(&bad).is_err());
        }
        assert!(
            parse_info(&info).is_err(),
            "wired route must still reject receiver"
        );
        assert_eq!(&uid_request()[..6], &[3, 0x5a, 0xa5, 4, 2, 6]);
        let mut uid = [0u8; 32];
        uid[..6].copy_from_slice(&[4, 0x5a, 0xa5, 4, 1, 0]);
        assert!(uid_response(&uid).is_err());
        uid[8] = 77;
        assert!(uid_response(&uid).is_ok());
        let mut a = [0u8; 32];
        a[..7].copy_from_slice(&[4, 0x5a, 0xa5, 0x12, 1, 0, 1]);
        assert_eq!(
            parse_grip_reply(&a, GripLevel::ZERO).unwrap(),
            GripReceipt::PayloadOneGenericPositive
        );
        a[6] = 0;
        let unknown = parse_grip_reply(&a, GripLevel::ZERO).unwrap();
        assert_eq!(unknown, GripReceipt::PayloadZeroUnknown);
        assert_eq!(unknown.payload(), 0);
        assert!(ReplyPolicy::Strict.validate(unknown).is_err());
        assert_eq!(
            ReplyPolicy::ExperimentalUnknown.validate(unknown),
            Ok(unknown)
        );
        for (at, value) in [
            (0, 3),
            (1, 0),
            (2, 0),
            (3, 0xef),
            (4, 2),
            (5, 1),
            (6, 2),
            (6, 255),
        ] {
            let mut wrong = a;
            wrong[at] = value;
            assert!(parse_grip_reply(&wrong, GripLevel::ZERO).is_err());
        }
        a[6] = 26;
        assert_eq!(
            parse_grip_reply(&a, GripLevel::new(0, LOW_LEVEL)),
            Ok(GripReceipt::PayloadRight26Candidate)
        );
        assert!(parse_grip_reply(&a, GripLevel::ZERO).is_err());
        assert!(parse_grip_reply(&a, GripLevel::new(LOW_LEVEL, 0)).is_err());
        assert!(parse_grip_reply(&a, GripLevel::new(0, 25)).is_err());
        let to_args = |a: &[&str]| a.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        let flags = [
            "experimental-left",
            "--acknowledge-unknown-reply",
            "--confirm-wireless-experimental-low-pulse",
        ];
        assert_eq!(
            parse_action(&to_args(&flags)),
            Ok(LabAction::Experimental(GripLevel::new(LOW_LEVEL, 0)))
        );
        assert!(parse_action(&to_args(&flags[..2])).is_err());
        assert!(parse_action(&to_args(&[flags[0], flags[2]])).is_err());
        assert!(parse_action(&to_args(&["left", flags[1], flags[2]])).is_err());
        assert!(parse_action(&to_args(&["experimental-both", flags[1], flags[2]])).is_err());
        assert_eq!(
            parse_action(&to_args(&["zero", "--confirm-wireless-zero-check"])),
            Ok(LabAction::Zero)
        );
        assert!(!changed([100, 100], [101, 99]));
        assert!(changed([100, 100], [5000, 100]));
    }
    #[test]
    fn lease_rejects_stale_identity_and_never_rearms() {
        let identity = ReceiverIdentity([1; 13]);
        let now = Instant::now();
        let mut lease = Lease::new(identity, now);
        assert!(lease.permits(identity, now, GripLevel::new(LOW_LEVEL, 0)));
        assert!(!lease.permits(identity, now, GripLevel::new(LOW_LEVEL + 1, 0)));
        assert!(!lease.permits(identity, now, GripLevel::new(1, 1)));
        assert!(lease.refresh(identity, now + Duration::from_millis(100)));
        assert!(!lease.permits(
            identity,
            now + Duration::from_millis(350),
            GripLevel::new(0, 1)
        ));
        assert!(!lease.refresh(identity, now + Duration::from_millis(351)));
        let mut lease = Lease::new(identity, now);
        assert!(!lease.refresh(ReceiverIdentity([2; 13]), now));
        assert!(!lease.refresh(identity, now));
        let mut lease = Lease::new(identity, now);
        lease.stop();
        assert!(!lease.permits(identity, now, GripLevel::new(0, 1)));
    }
    #[test]
    fn offline_latest_grip_pacing_and_receiver_lease_expiry_neutralize_once() {
        let id = ReceiverIdentity([1; 13]);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut lease = Lease::new(id, start);
        let mut pacer = GripPacer::new();
        let left = GripLevel::new(LOW_LEVEL, 0);
        let right = GripLevel::new(0, LOW_LEVEL);
        assert!(lease.permits(id, at(0), left));
        assert_eq!(pacer.drive(at(0), left), Some(left));
        assert_eq!(pacer.drive(at(10), right), None);
        assert!(lease.refresh(id, at(45)));
        assert_eq!(pacer.next(at(50)), Some(right));
        assert_eq!(pacer.drive(at(55), left), None);
        assert!(!lease.permits(id, at(295), left));
        assert_eq!(pacer.stop(at(295)), Some(GripLevel::ZERO));
        assert_eq!(pacer.next(at(345)), None);
        assert!(!lease.refresh(id, at(345)));
        assert!(!lease.permits(ReceiverIdentity([2; 13]), at(400), right));
    }
    #[test]
    fn same_receiver_lab_flow_handles_both_sides_and_failures() {
        let left = GripLevel::new(LOW_LEVEL, 0);
        let mut zero_only = Fake::default();
        run_zero_check(&mut zero_only).unwrap();
        assert_eq!(zero_only.writes, [GripLevel::ZERO]);
        let unknown = GripReceipt::PayloadZeroUnknown;
        let mut zero_unknown = Fake {
            pre_receipt: unknown,
            ..Default::default()
        };
        assert_eq!(run_zero_check(&mut zero_unknown), Ok(unknown));
        assert_eq!(zero_unknown.writes, [GripLevel::ZERO]);
        let mut strict_pre = Fake {
            pre_receipt: unknown,
            ..Default::default()
        };
        assert!(run_probe(&mut strict_pre, left).is_err());
        assert_eq!(
            strict_pre.writes,
            [GripLevel::ZERO],
            "strict path never writes nonzero after ambiguous prezero"
        );
        for mut strict in [
            Fake {
                pulse_receipt: unknown,
                ..Default::default()
            },
            Fake {
                zero_receipt: unknown,
                ..Default::default()
            },
        ] {
            assert!(run_probe(&mut strict, left).is_err());
            assert_eq!(strict.writes, [GripLevel::ZERO, left, GripLevel::ZERO]);
        }
        for level in [left, GripLevel::new(0, LOW_LEVEL)] {
            let mut experimental = Fake {
                pre_receipt: unknown,
                pulse_receipt: unknown,
                zero_receipt: unknown,
                ..Default::default()
            };
            assert_eq!(
                run_probe_with_policy(&mut experimental, level, ReplyPolicy::ExperimentalUnknown),
                Ok(PulseReceipts {
                    prezero: unknown,
                    pulse: unknown,
                    zero: unknown
                })
            );
            assert_eq!(
                experimental.writes,
                [GripLevel::ZERO, level, GripLevel::ZERO]
            );
        }
        for mut fail in [
            Fake {
                no_motion: true,
                ..Default::default()
            },
            Fake {
                stale: true,
                ..Default::default()
            },
            Fake {
                repair: true,
                ..Default::default()
            },
            Fake {
                cancelled: true,
                ..Default::default()
            },
            Fake {
                fail_pre: true,
                ..Default::default()
            },
        ] {
            assert!(
                run_probe_with_policy(&mut fail, left, ReplyPolicy::ExperimentalUnknown).is_err()
            );
            assert!(fail.writes.iter().all(|l| l.is_zero()));
        }
        for mut fail in [
            Fake {
                fail_pulse: true,
                ..Default::default()
            },
            Fake {
                fail_zero: true,
                ..Default::default()
            },
        ] {
            assert!(
                run_probe_with_policy(&mut fail, left, ReplyPolicy::ExperimentalUnknown).is_err()
            );
            assert_eq!(fail.writes, [GripLevel::ZERO, left, GripLevel::ZERO]);
        }
        let mut repaired = Fake {
            repair: true,
            ..Default::default()
        };
        assert!(run_zero_check(&mut repaired).is_err());
        assert!(repaired.writes.is_empty());
        let mut bad_ack = Fake {
            fail_pre: true,
            ..Default::default()
        };
        assert!(run_zero_check(&mut bad_ack).is_err());
        assert_eq!(bad_ack.writes, [GripLevel::ZERO]);
        for level in [left, GripLevel::new(0, LOW_LEVEL)] {
            let mut io = Fake::default();
            run_probe(&mut io, level).unwrap();
            assert_eq!(io.writes, [GripLevel::ZERO, level, GripLevel::ZERO]);
        }
        for mut io in [
            Fake {
                no_motion: true,
                ..Default::default()
            },
            Fake {
                stale: true,
                ..Default::default()
            },
            Fake {
                repair: true,
                ..Default::default()
            },
            Fake {
                cancelled: true,
                ..Default::default()
            },
            Fake {
                fail_pre: true,
                ..Default::default()
            },
        ] {
            assert!(run_probe(&mut io, left).is_err());
            assert!(io.writes.iter().all(|l| l.is_zero()));
        }
        for mut io in [
            Fake {
                fail_pulse: true,
                ..Default::default()
            },
            Fake {
                fail_zero: true,
                ..Default::default()
            },
        ] {
            assert!(run_probe(&mut io, left).is_err());
            assert_eq!(io.writes, [GripLevel::ZERO, left, GripLevel::ZERO]);
        }
    }
}
