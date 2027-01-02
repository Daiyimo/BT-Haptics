// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Product worker path for the verified wired APEX 5 direct-HID grip route.
//! It is reachable only through the explicit `--flydigi-direct-grip-v1` host
//! route. The old `--flydigi-grip` XInput-slot worker remains hard-refused.
//!
//! The V2 worker validates a dedicated host lease, normal WASAPI capture,
//! settings/name, parent birth and strict INFO before READY or any 0x12 write.
//! A missing lease, stale host, capture failure, endpoint change or stop is
//! terminal for this owner: it zeroes the original handle and never reconnects
//! another path.

use super::apex_ring::ApexRing;
#[cfg(feature = "receiver-runtime")]
use super::direct_grip::OutputTransport;
use super::direct_grip::{
    DirectGripOwnerFactory, DirectGripSession, GripSessionConfig, GripTarget, SessionGate,
    SessionState,
};
use super::direct_vendor::{DirectHidOwner, GripLevel};
use super::flydigi_front::FlydigiFront;
#[cfg(feature = "receiver-runtime")]
#[path = "receiver_output.rs"]
mod receiver_output;
#[cfg(feature = "lab-receiver-grip")]
pub(super) fn receiver_output_software_self_test() {
    receiver_output::tests::software_self_test();
}
#[cfg(feature = "lab-receiver-grip")]
pub(super) fn receiver_host_ipc_software_test(
    name: &str,
    parent: u32,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
    mode: &str,
) -> super::Result<()> {
    receiver_output::tests::host_ipc_test(name, parent, lease_name, token, parent_birth, mode)
}
use super::ipc::{Handle, Session};
use crate::dsp::{FlydigiLayers, GripStyle};
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
};
use windows::core::PCWSTR;

pub(super) enum FlydigiSource {
    System,
    Process(String),
    Rear(String, u32),
    ApexRing(String, u32, u64),
    Telemetry(super::forza_telemetry::Format, u16, u16),
}

const APEX_MAX_SOURCE_AGE: Duration = Duration::from_millis(110);
// A WASAPI packet must be <50ms old when admitted. The owner may then
// wait one 50ms completion-paced slot; the final authorization is <100ms.
const WASAPI_MAX_SOURCE_AGE: Duration = Duration::from_millis(100);

fn source_fresh(source_at: Instant, now: Instant, max_age: Duration) -> bool {
    now.checked_duration_since(source_at)
        .is_some_and(|age| age < max_age)
}

fn validation_window_open(deadline: Option<Instant>, now: Instant) -> bool {
    deadline.is_none_or(|until| now < until)
}
enum ActiveCapture {
    Wasapi(super::audio::Capture, u8),
    Ring(ApexRing),
    Telemetry(super::forza_telemetry::Receiver),
}
impl ActiveCapture {
    fn rate(&self) -> u32 {
        match self {
            Self::Wasapi(c, _) => c.rate(),
            Self::Ring(_) | Self::Telemetry(_) => 48_000,
        }
    }
    fn id(&self) -> String {
        match self {
            Self::Wasapi(c, _) => c.id.clone(),
            Self::Ring(r) => r.mapping_id(),
            Self::Telemetry(_) => "forza-telemetry".into(),
        }
    }
    fn name(&self) -> String {
        match self {
            Self::Wasapi(c, _) => c.name.clone(),
            Self::Ring(_) => "ApexAudio realtimeMix".into(),
            Self::Telemetry(_) => "Forza 本机 UDP 遥测（非音频）".into(),
        }
    }
    fn ready_event(&self) -> Option<&Handle> {
        match self {
            Self::Wasapi(c, _) => c.ready_event.as_ref(),
            Self::Ring(_) | Self::Telemetry(_) => None,
        }
    }
    fn source_budget(&self) -> Duration {
        if matches!(self, Self::Ring(_)) {
            APEX_MAX_SOURCE_AGE
        } else {
            WASAPI_MAX_SOURCE_AGE
        }
    }

    fn barrier(&mut self, timeline: &mut super::audio::CaptureTimeline) -> super::Result<()> {
        match self {
            Self::Wasapi(..) => timeline.barrier(super::audio::checked_capture_now()?),
            Self::Ring(r) => r.barrier()?,
            Self::Telemetry(_) => return Err("Telemetry is not PCM".into()),
        }
        Ok(())
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeasePurpose {
    Legacy,
    #[cfg(feature = "receiver-runtime")]
    ReceiverProcess,
}
impl LeasePurpose {
    fn valid_name(self, name: &str) -> bool {
        use crate::flydigi_lease as schema;
        match self {
            Self::Legacy => schema::valid_name(name),
            #[cfg(feature = "receiver-runtime")]
            Self::ReceiverProcess => schema::valid_receiver_process_name(name),
        }
    }
    fn valid_pair(self, session: &str, lease: &str, token: u64) -> bool {
        use crate::flydigi_lease as schema;
        match self {
            Self::Legacy => schema::valid_pair(session, lease, token),
            #[cfg(feature = "receiver-runtime")]
            Self::ReceiverProcess => schema::valid_receiver_process_pair(session, lease, token),
        }
    }
}

// Scope is not a mutable host setting. The lab can exercise daily policy
// only through fixtures; real daily entry is absent from the lab build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReceiverPolicy {
    #[cfg(any(all(test, feature = "receiver-runtime"), feature = "lab-receiver-grip"))]
    Validation30s,
    #[cfg(feature = "receiver-runtime")]
    DailyProcess15m,
}
impl ReceiverPolicy {
    fn lease_purpose(self) -> LeasePurpose {
        match self {
            #[cfg(any(all(test, feature = "receiver-runtime"), feature = "lab-receiver-grip"))]
            Self::Validation30s => LeasePurpose::Legacy,
            #[cfg(feature = "receiver-runtime")]
            #[cfg(feature = "receiver-runtime")]
            Self::DailyProcess15m => LeasePurpose::ReceiverProcess,
        }
    }
    #[cfg(feature = "receiver-runtime")]
    fn duration(self) -> Duration {
        match self {
            #[cfg(any(all(test, feature = "receiver-runtime"), feature = "lab-receiver-grip"))]
            Self::Validation30s => {
                Duration::from_secs(crate::flydigi_lease::RECEIVER_VALIDATION_MAX_SECS)
            }
            Self::DailyProcess15m => {
                Duration::from_secs(crate::flydigi_lease::RECEIVER_PROCESS_MAX_SECS)
            }
        }
    }
    #[cfg(feature = "receiver-runtime")]
    fn ready_marker(self) -> &'static str {
        match self {
            #[cfg(any(all(test, feature = "receiver-runtime"), feature = "lab-receiver-grip"))]
            Self::Validation30s => "FLYDIGI_RECEIVER_VALIDATION_READY",
            Self::DailyProcess15m => "FLYDIGI_RECEIVER_PROCESS_READY",
        }
    }
    #[cfg(feature = "receiver-runtime")]
    fn permits_source(self, source: &FlydigiSource) -> bool {
        match self {
            #[cfg(any(all(test, feature = "receiver-runtime"), feature = "lab-receiver-grip"))]
            Self::Validation30s => {
                matches!(source, FlydigiSource::System | FlydigiSource::Process(_))
            }
            Self::DailyProcess15m => {
                matches!(source, FlydigiSource::Process(id) if valid_process_identity(id))
            }
        }
    }
    #[cfg(feature = "receiver-runtime")]
    fn permits_settings(self, settings: &crate::protocol::Settings) -> bool {
        // No external-source adapter nor unsupported physical channel can
        // acquire the daily process permit even if IPC is edited directly.
        match self {
            #[cfg(any(all(test, feature = "receiver-runtime"), feature = "lab-receiver-grip"))]
            Self::Validation30s => true,
            Self::DailyProcess15m => {
                !settings.sound.adapter
                    && !settings.needs_compatibility_worker
                    && !settings.enabled[0]
                    && !settings.enabled[1]
                    && !settings.enabled[4]
                    && !settings.enabled[5]
                    && settings.resistance == [0; 2]
            }
        }
    }
}
/// Only an explicit live-host stop signal can classify an exact authority
/// revocation as a normal stop, after the unique owner has safely finished.
/// Never infer this from timeout, process exit, UID or zero error.
#[cfg(feature = "receiver-runtime")]
fn expected_receiver_stop(
    policy: ReceiverPolicy,
    error: &str,
    stop_event: bool,
    process_alive: bool,
) -> bool {
    policy == ReceiverPolicy::DailyProcess15m
        && stop_event
        && process_alive
        && matches!(
            error,
            "FLYDIGI_RECEIVER_HOST_STOP" | "FLYDIGI_DIRECT_LEASE_REVOKED"
        )
}

#[cfg(feature = "receiver-runtime")]
fn valid_process_identity(id: &str) -> bool {
    id.split_once(':').is_some_and(|(pid, birth)| {
        !pid.is_empty()
            && !birth.is_empty()
            && pid.bytes().all(|b| b.is_ascii_digit())
            && birth.bytes().all(|b| b.is_ascii_digit())
            && pid.parse::<u32>().is_ok_and(|n| n != 0)
            && birth.parse::<u64>().is_ok_and(|n| n != 0)
    })
}

struct LeaseView {
    name: String,
    purpose: LeasePurpose,
    _mapping: Handle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}
impl Drop for LeaseView {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}
impl LeaseView {
    fn open(name: &str, purpose: LeasePurpose) -> super::Result<Self> {
        if !purpose.valid_name(name) {
            return Err("FLYDIGI_DIRECT_LEASE_NAME".into());
        }
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mapping =
            Handle(unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(wide.as_ptr()))? });
        let view =
            unsafe { MapViewOfFile(mapping.0, FILE_MAP_READ, 0, 0, crate::flydigi_lease::SIZE) };
        if view.Value.is_null() {
            return Err("FLYDIGI_DIRECT_LEASE_MAP".into());
        }
        Ok(Self {
            name: name.to_owned(),
            purpose,
            _mapping: mapping,
            view,
        })
    }
    fn snapshot(&self) -> std::result::Result<crate::flydigi_lease::LeaseSnapshot, &'static str> {
        use crate::flydigi_lease as schema;
        let word = |offset: usize| unsafe {
            (&*self.view.Value.cast::<u8>().add(offset).cast::<AtomicU32>()).load(Ordering::Acquire)
        };
        // Immutable identity/header; only tick changes between reads. Check
        // terminal revocation on both sides of the snapshot.
        if word(schema::STATE_OFFSET) != schema::STATE_ACTIVE {
            return Err("FLYDIGI_DIRECT_LEASE_REVOKED");
        }
        let mut bytes = [0u8; schema::SIZE];
        for (index, chunk) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            chunk.copy_from_slice(&word(index * 4).to_le_bytes());
        }
        if word(schema::STATE_OFFSET) != schema::STATE_ACTIVE {
            return Err("FLYDIGI_DIRECT_LEASE_REVOKED");
        }
        schema::LeaseSnapshot::decode(&bytes).ok_or("FLYDIGI_DIRECT_LEASE_SCHEMA")
    }
}

fn lease_checked(
    lease: &LeaseView,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
) -> std::result::Result<crate::flydigi_lease::LeaseSnapshot, &'static str> {
    use crate::flydigi_lease as schema;
    if lease.name != lease_name || !lease.purpose.valid_name(lease_name) {
        return Err("FLYDIGI_DIRECT_LEASE_NAME");
    }
    let snapshot = lease.snapshot()?;
    if snapshot.state != schema::STATE_ACTIVE {
        return Err("FLYDIGI_DIRECT_LEASE_REVOKED");
    }
    if snapshot.magic != schema::MAGIC || snapshot.version != schema::VERSION || snapshot.token == 0
    {
        return Err("FLYDIGI_DIRECT_LEASE_SCHEMA");
    }
    if snapshot.token != token {
        return Err("FLYDIGI_DIRECT_LEASE_TOKEN");
    }
    if snapshot.parent_birth != parent_birth {
        return Err("FLYDIGI_DIRECT_LEASE_PARENT_BIRTH");
    }
    // Preserve exact wrapping GetTickCount freshness and the existing 1s
    // TTL. Diagnostic classification never retries or renews a lease.
    if !snapshot.fresh(unsafe { GetTickCount() }) {
        return Err("FLYDIGI_DIRECT_LEASE_STALE");
    }
    Ok(snapshot)
}

fn lease_valid(
    lease: &LeaseView,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
) -> Option<crate::flydigi_lease::LeaseSnapshot> {
    lease_checked(lease, lease_name, token, parent_birth).ok()
}

fn gate(
    settings: &crate::protocol::Settings,
    lease_ok: bool,
    endpoint_generation: u64,
    session_name_ok: bool,
) -> SessionGate {
    SessionGate {
        audio_started: true,
        grip_enabled: settings.grip_enabled && !settings.needs_compatibility_worker,
        source_pure: false,
        session_name_valid: session_name_ok,
        parent_alive: true,
        host_lease_valid: lease_ok,
        endpoint_generation,
    }
}

fn telemetry_controls_equal(a: &crate::protocol::Settings, b: &crate::protocol::Settings) -> bool {
    a.grip_enabled == b.grip_enabled
        && a.needs_compatibility_worker == b.needs_compatibility_worker
        && a.enabled == b.enabled
        && a.grip[0].gain == b.grip[0].gain
        && a.grip[1].gain == b.grip[1].gain
}

#[allow(clippy::too_many_arguments)]
fn final_authority(
    session: &mut Session,
    lease: &LeaseView,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
    expected_generation: u32,
    expected_settings: crate::protocol::Settings,
    telemetry: bool,
) -> bool {
    // Called after potentially blocking physical/source identity validation.
    // Cache-on-timeout is appropriate for capture, not for a write permit.
    let Some(actual) = session.fresh_settings().ok().flatten() else {
        return false;
    };
    if !(if telemetry {
        telemetry_controls_equal(&actual, &expected_settings)
    } else {
        actual == expected_settings
    }) {
        return false;
    }
    if lease_valid(lease, lease_name, token, parent_birth)
        .is_none_or(|s| s.endpoint_generation != expected_generation)
    {
        return false;
    }
    !session.wait_for_stop(0).unwrap_or(true)
}

fn validate_active_endpoint(
    source: &FlydigiSource,
    active: &ActiveCapture,
    process_target: Option<&super::audio::ProcessTarget>,
) -> super::Result<()> {
    match source {
        FlydigiSource::System => match super::audio::Capture::default_endpoint_id() {
            Ok(id) if id == active.id() => (),
            _ => return Err("FLYDIGI_DIRECT_ENDPOINT".into()),
        },
        FlydigiSource::Process(_) => {
            if process_target.as_ref().is_none_or(|target| target.exited()) {
                return Err("AUDIO_PROCESS_EXITED".into());
            }
        }
        FlydigiSource::Rear(id, mask) => {
            if super::audio::Capture::validate_rear(id, *mask)
                .map_or(true, |rate| rate != active.rate())
            {
                return Err("FLYDIGI_DIRECT_REAR".into());
            }
        }
        FlydigiSource::Telemetry(..) => {
            return Err("Telemetry cannot enter PCM loop".into());
        }
        FlydigiSource::ApexRing(_, _, _) => {
            if let ActiveCapture::Ring(ring) = active {
                ring.check_identity()
                    .map_err(|_| "FLYDIGI_DIRECT_APEX_RING")?;
            }
        }
    }
    Ok(())
}

fn capture_settings(
    session: &mut Session,
    _validation: bool,
) -> super::Result<crate::protocol::Settings> {
    #[cfg(feature = "receiver-runtime")]
    if _validation {
        return session.receiver_capture_settings();
    }
    session.settings(0)
}

fn capture_startup_settings(
    session: &mut Session,
    _validation: bool,
) -> super::Result<Option<crate::protocol::Settings>> {
    #[cfg(feature = "receiver-runtime")]
    if _validation {
        return session.receiver_startup_settings();
    }
    session.startup_settings()
}

// Keep the unchanged single wired session inline (336 bytes), no extra heap.
#[allow(clippy::large_enum_variant)]
enum GripDriver {
    Wired(DirectGripSession<DirectHidOwner>),
    #[cfg(feature = "receiver-runtime")]
    Receiver(receiver_output::Driver),
}
impl GripDriver {
    fn state(&self) -> SessionState {
        match self {
            Self::Wired(s) => s.state(),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(s) => s.state(),
        }
    }
    fn update_gate(&mut self, now: Instant, gate: SessionGate) {
        match self {
            Self::Wired(s) => s.update_gate(now, gate),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(s) => {
                if !gate.allows_grip() {
                    s.revoke()
                }
            }
        }
    }
    fn host_heartbeat(&mut self, now: Instant) {
        match self {
            Self::Wired(s) => s.host_heartbeat(now),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(_) => (),
        }
    }
    fn invalidate_quantized(&mut self, now: Instant) {
        match self {
            Self::Wired(s) => s.invalidate_quantized(now),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(s) => s.invalidate(),
        }
    }
    #[cfg(feature = "receiver-runtime")]
    fn tick_authorized(&mut self, now: Instant, authorize: &mut dyn FnMut() -> bool) {
        match self {
            Self::Wired(s) => s.tick_authorized(now, authorize),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(_) => (),
        }
    }
    fn on_quantized_authorized(
        &mut self,
        now: Instant,
        left: u8,
        right: u8,
        fresh: bool,
        authorize: &mut dyn FnMut() -> bool,
    ) -> bool {
        match self {
            Self::Wired(s) => s.on_quantized_authorized(now, left, right, fresh, authorize),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(_) => false, // Receiver only uses timestamped PCM permits.
        }
    }
    fn last_confirmed_output(&self) -> GripLevel {
        match self {
            Self::Wired(s) => s.last_confirmed_output(),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(s) => s.last_confirmed_output(),
        }
    }
    fn take_successful_writes(&mut self) -> u64 {
        match self {
            Self::Wired(s) => s.take_successful_writes(),
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(s) => s.take_successful_writes(),
        }
    }
    fn finish(
        self,
        result: super::Result<()>,
        #[cfg(feature = "receiver-runtime")] expected_producer_stop: impl FnOnce(&str) -> bool,
    ) -> super::Result<()> {
        match self {
            Self::Wired(mut grip) => {
                grip.stop(Instant::now());
                if grip.zero_uncertain() {
                    let _ = super::report::control("FLYDIGI_GRIP_CLEAR_UNCONFIRMED".into());
                    return Err("FLYDIGI_GRIP_CLEAR_UNCONFIRMED: zero write could not be confirmed; disconnect or power off the original controller".into());
                }
                if grip.zero_write_success() {
                    super::report::control("FLYDIGI_GRIP_CLEAR_OK".into())?;
                } else {
                    super::report::control("FLYDIGI_GRIP_NO_OUTPUT".into())?;
                }
                if let Some(fault) = grip.fault() {
                    return Err(fault.clone().into());
                }
                result
            }
            #[cfg(feature = "receiver-runtime")]
            Self::Receiver(mut s) => s.finish(result, expected_producer_stop),
        }
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    container: &str,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
    source: FlydigiSource,
) -> super::Result<()> {
    run_common(
        name,
        parent,
        product,
        path,
        container,
        lease_name,
        token,
        parent_birth,
        source,
        |target, gate, config| {
            Ok(GripDriver::Wired(DirectGripSession::start_with_factory(
                &mut DirectGripOwnerFactory,
                target,
                gate,
                config,
                Instant::now(),
            )?))
        },
        GripSessionConfig::default(),
        None,
        #[cfg(feature = "receiver-runtime")]
        None,
    )
}

#[cfg(feature = "receiver-runtime")]
#[allow(clippy::too_many_arguments)]
pub(super) fn run_receiver(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    mapped: &str,
    container: &str,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
    source: FlydigiSource,
    policy: ReceiverPolicy,
) -> super::Result<()> {
    if !policy.permits_source(&source) {
        return Err("Wireless receiver source does not match the explicit session policy".into());
    }
    let process = match &source {
        FlydigiSource::Process(id) => Some(id.clone()),
        _ => None,
    };
    let latch = super::ipc::ReceiverSettingsLatch::default();
    let config = GripSessionConfig {
        max_level: super::direct_vendor::LOW_LEVEL,
        ..Default::default()
    };
    run_common(
        name,
        parent,
        product,
        path,
        container,
        lease_name,
        token,
        parent_birth,
        source,
        |target, gate, config| {
            Ok(GripDriver::Receiver(receiver_output::Driver::start(
                receiver_output::Start {
                    name,
                    parent,
                    lease_name,
                    token,
                    parent_birth,
                    mapped,
                    process: process.as_deref(),
                    policy,
                    settings_latch: latch.clone(),
                },
                target,
                gate,
                config,
            )?))
        },
        config,
        Some(policy),
        Some(latch.clone()),
    )
}

#[allow(clippy::too_many_arguments)]
fn run_common(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    container: &str,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
    source: FlydigiSource,
    start: impl FnOnce(GripTarget, SessionGate, GripSessionConfig) -> super::Result<GripDriver>,
    config: GripSessionConfig,
    receiver_policy: Option<ReceiverPolicy>,
    #[cfg(feature = "receiver-runtime")] receiver_latch: Option<super::ipc::ReceiverSettingsLatch>,
) -> super::Result<()> {
    let purpose = receiver_policy.map_or(LeasePurpose::Legacy, ReceiverPolicy::lease_purpose);
    if product != 0x2501 || !purpose.valid_pair(name, lease_name, token) || parent_birth == 0 {
        return Err("FLYDIGI_DIRECT_IDENTITY".into());
    }
    let mut session = Session::open_for_direct(name, parent, parent_birth)?;
    #[cfg(feature = "receiver-runtime")]
    if let Some(latch) = receiver_latch {
        session.bind_receiver_settings(latch);
    }
    let lease = LeaseView::open(lease_name, purpose)?;
    let Some(settings) = capture_startup_settings(&mut session, receiver_policy.is_some())? else {
        return Ok(());
    };
    #[cfg(feature = "receiver-runtime")]
    if receiver_policy.is_some_and(|p| !p.permits_settings(&settings)) {
        return Err("FLYDIGI_RECEIVER_PROCESS_SETTINGS".into());
    }
    if settings.needs_compatibility_worker || !settings.grip_enabled {
        return Err("FLYDIGI_DIRECT_SETTINGS".into());
    }
    lease_checked(&lease, lease_name, token, parent_birth)?;
    #[cfg(feature = "receiver-runtime")]
    if receiver_policy.is_some() {
        super::direct_vendor::receiver_grip::startup_stage("source-prepare")?;
    }
    let _com = if matches!(&source, FlydigiSource::Telemetry(..)) {
        None
    } else {
        Some(super::audio::Com::initialize()?)
    };
    let process_target = match &source {
        FlydigiSource::Process(id) => {
            Some(super::audio::ProcessTarget::open(id).map_err(|_| "AUDIO_PROCESS_EXITED")?)
        }
        _ => None,
    };
    let mut active = match &source {
        FlydigiSource::System => {
            let Some(capture) = super::open_capture(&session, None, None, None)? else {
                return Ok(());
            };
            ActiveCapture::Wasapi(capture, 0)
        }
        FlydigiSource::Process(_) => {
            let target = process_target.as_ref().ok_or("AUDIO_PROCESS_EXITED")?;
            ActiveCapture::Wasapi(
                super::audio::Capture::start_process(target).map_err(|failure| {
                    if receiver_policy.is_some()
                        && matches!(
                            failure.to_string().as_str(),
                            "AUDIO_PROCESS_ACTIVATION_TIMEOUT" | "AUDIO_PROCESS_EXITED"
                        )
                    {
                        failure
                    } else {
                        "FLYDIGI_DIRECT_PROCESS".into()
                    }
                })?,
                1,
            )
        }
        FlydigiSource::Rear(id, mask) => ActiveCapture::Wasapi(
            super::audio::Capture::start_rear(id, *mask).map_err(|_| "FLYDIGI_DIRECT_REAR")?,
            2,
        ),
        FlydigiSource::Telemetry(format, port, sender) => ActiveCapture::Telemetry(
            super::forza_telemetry::Receiver::bind(*format, *port, *sender)
                .map_err(|_| "FLYDIGI_DIRECT_TELEMETRY")?,
        ),
        FlydigiSource::ApexRing(name, pid, creation) => ActiveCapture::Ring(
            ApexRing::open(name, *pid, *creation).map_err(|_| "FLYDIGI_DIRECT_APEX_RING")?,
        ),
    };
    if session.wait_for_stop(0)? {
        return Ok(());
    }
    // Capture startup may take longer than a lease. Re-read after startup
    // before opening the only physical owner.
    let Some(settings) = capture_startup_settings(&mut session, receiver_policy.is_some())? else {
        return Ok(());
    };
    let snapshot = lease_checked(&lease, lease_name, token, parent_birth)?;
    if process_target
        .as_ref()
        .is_some_and(|target| target.exited())
    {
        return Err("AUDIO_PROCESS_EXITED".into());
    }
    if let ActiveCapture::Ring(ring) = &active {
        ring.check_identity()
            .map_err(|_| "FLYDIGI_DIRECT_APEX_RING")?;
    }
    let initial_gate = gate(
        &settings,
        true,
        u64::from(snapshot.endpoint_generation),
        true,
    );
    let mut grip = start(
        GripTarget {
            path: path.to_owned(),
            container_hex: container.to_owned(),
        },
        initial_gate,
        config,
    )?;
    let run_result = (|| -> super::Result<()> {
        // INFO verification also takes time; do not publish READY or send
        // nonzero after the owner lease/stop or settings have changed.
        if session.wait_for_stop(0)? {
            return Ok(());
        }
        let snapshot = lease_checked(&lease, lease_name, token, parent_birth)?;
        let settings = capture_settings(&mut session, receiver_policy.is_some())?;
        let now = Instant::now();
        let observed_gate = gate(
            &settings,
            true,
            u64::from(snapshot.endpoint_generation),
            true,
        );
        grip.update_gate(now, observed_gate);
        if grip.state() != SessionState::Running {
            return Ok(());
        }
        if process_target
            .as_ref()
            .is_some_and(|target| target.exited())
        {
            return Err("AUDIO_PROCESS_EXITED".into());
        }
        if let ActiveCapture::Ring(ring) = &active {
            ring.check_identity()
                .map_err(|_| "FLYDIGI_DIRECT_APEX_RING")?;
        }
        grip.host_heartbeat(now);
        let generation = 1i32;
        super::report::control(format!(
            "AUDIO_ENDPOINT {generation}\t{}\t{}",
            super::field(&active.id()),
            super::field(&active.name())
        ))?;
        super::report::control(format!(
            "AUDIO_WAKE {}",
            if active.ready_event().is_some() {
                "event"
            } else {
                "timer"
            }
        ))?;
        if let ActiveCapture::Telemetry(receiver) = &mut active {
            // Capture may have queued before the physical owner was ready.
            // Do not play a frame from before the current output epoch.
            receiver.clear().map_err(|_| "FLYDIGI_DIRECT_TELEMETRY")?;
        }
        // Wired and telemetry preserve their existing startup behavior. The
        // wireless READY is deferred until DSP/source watermark initialization
        // and real owner/host proof are both complete.
        if receiver_policy.is_none() {
            super::report::control("READY".into())?;
        }
        #[allow(unused_mut)] // wired-only build never receives a receiver policy
        let mut validation_deadline = None;
        #[cfg(feature = "receiver-runtime")]
        let mut endpoint_verified_at = Instant::now();
        if let ActiveCapture::Telemetry(receiver) = &mut active {
            let mut last = settings;
            let mut report_at = Instant::now();
            let mut rate_started = Instant::now();
            while !session.wait_for_stop(super::POLL_MS)? {
                let settings = capture_settings(&mut session, receiver_policy.is_some())?;
                let snapshot = lease_checked(&lease, lease_name, token, parent_birth)?;
                let now = Instant::now();
                grip.update_gate(
                    now,
                    gate(
                        &settings,
                        true,
                        u64::from(snapshot.endpoint_generation),
                        true,
                    ),
                );
                if grip.state() != SessionState::Running {
                    break;
                }
                if !telemetry_controls_equal(&last, &settings) {
                    receiver.clear().map_err(|_| "FLYDIGI_DIRECT_TELEMETRY")?;
                    grip.invalidate_quantized(now);
                    last = settings;
                }
                let reading = receiver
                    .poll(Instant::now())
                    .map_err(|_| "FLYDIGI_DIRECT_TELEMETRY")?;
                if session.wait_for_stop(0)? {
                    break;
                }
                let snapshot = lease_checked(&lease, lease_name, token, parent_birth)?;
                let after = capture_settings(&mut session, receiver_policy.is_some())?;
                let now = Instant::now();
                grip.update_gate(
                    now,
                    gate(&after, true, u64::from(snapshot.endpoint_generation), true),
                );
                grip.host_heartbeat(now);
                if !telemetry_controls_equal(&after, &last) || reading.lost {
                    grip.invalidate_quantized(now);
                    if !telemetry_controls_equal(&after, &last) {
                        receiver.clear().map_err(|_| "FLYDIGI_DIRECT_TELEMETRY")?;
                        last = after;
                    }
                } else {
                    let levels = std::array::from_fn::<_, 2, _>(|i| {
                        (f32::from(reading.levels[i]) * after.grip[i].gain.clamp(0., 1.))
                            .round()
                            .min(64.) as u8
                    });
                    let expected_generation = snapshot.endpoint_generation;
                    let expected_settings = after;
                    let mut authorize = || {
                        if !receiver.fresh_at(Instant::now()) {
                            return false;
                        }
                        final_authority(
                            &mut session,
                            &lease,
                            lease_name,
                            token,
                            parent_birth,
                            expected_generation,
                            expected_settings,
                            true,
                        )
                    };
                    grip.on_quantized_authorized(
                        now,
                        levels[0],
                        levels[1],
                        reading.fresh,
                        &mut authorize,
                    );
                }
                if grip.state() != SessionState::Running {
                    break;
                }
                if now >= report_at {
                    report_at = now + super::REPORT_PERIOD;
                    let confirmed = grip.last_confirmed_output();
                    super::report::level(format!(
                        "FLYDIGI_TELEMETRY {} {} {}",
                        reading.phase, reading.accepted, reading.rejected
                    ));
                    super::report::level(format!(
                        "STUDIO 1 0 0 0 {} {} 0 0 0 0",
                        u32::from(confirmed.left) * 100 / 255,
                        u32::from(confirmed.right) * 100 / 255
                    ));
                }
                let elapsed = now.duration_since(rate_started);
                if elapsed >= Duration::from_secs(1) {
                    let rate = grip.take_successful_writes() as f64 / elapsed.as_secs_f64();
                    super::report::level(format!("OUTPUT_RATE {rate:.1}"));
                    rate_started = now;
                }
            }
            return Ok(());
        }
        #[cfg(feature = "receiver-runtime")]
        let init_started = Instant::now();
        let mut layers = FlydigiLayers::new(active.rate());
        layers.set_focus_effects(settings.focus_effects);
        let mut front = FlydigiFront::new(active.rate(), &settings, true);
        let mut last_settings = settings;
        let mut capture_timeline = match &active {
            ActiveCapture::Wasapi(capture, _) => capture.checked_timeline(),
            _ => super::audio::CaptureTimeline::default(),
        };
        let mut capture_frames = Vec::new();
        active.barrier(&mut capture_timeline)?;
        #[cfg(feature = "receiver-runtime")]
        if let Some(policy) = receiver_policy {
            if session.wait_for_stop(0)? {
                return Ok(());
            }
            let snapshot = lease_checked(&lease, lease_name, token, parent_birth)?;
            let settings = capture_settings(&mut session, receiver_policy.is_some())?;
            let now = Instant::now();
            grip.update_gate(
                now,
                gate(
                    &settings,
                    true,
                    u64::from(snapshot.endpoint_generation),
                    true,
                ),
            );
            grip.host_heartbeat(now);
            grip.tick_authorized(now, &mut || false);
            if grip.state() != SessionState::Running {
                return Ok(());
            }
            #[cfg(feature = "receiver-runtime")]
            {
                validate_active_endpoint(&source, &active, process_target.as_ref())?;
                endpoint_verified_at = Instant::now();
            }
            super::direct_vendor::receiver_grip::startup_stage("source-ready")?;
            super::report::control(format!(
                "FLYDIGI_RECEIVER_PCM_INITIALIZED ms={}",
                init_started.elapsed().as_millis()
            ))?;
            let ready = receiver_output::ReadyWindow::new(Instant::now(), policy);
            validation_deadline = Some(ready.deadline);
            #[cfg(feature = "receiver-runtime")]
            if let GripDriver::Receiver(owner) = &grip
                && !owner.ready(ready)
            {
                return Err("FLYDIGI_RECEIVER_OUTPUT_READY_REVOKED".into());
            }
            #[cfg(feature = "receiver-runtime")]
            super::report::control(policy.ready_marker().into())?;
            super::report::control("READY".into())?;
        }
        let source_budget = active.source_budget();
        let mut last_capture = None;
        // Oldest source sample in the not-yet-consumed output window. A
        // newer packet may refresh capture but never extend an older peak.
        let mut pending_source_at: Option<Instant> = None;
        let mut last_source_at: Option<Instant> = None;
        // Receiver freshness proof must renew *before* its existing 1s
        // endpoint TTL; only the PCM thread performs potentially slow COM.
        let endpoint_period = if receiver_policy.is_some() {
            Duration::from_millis(750)
        } else {
            super::ENDPOINT_CHECK_PERIOD
        };
        let mut endpoint_check = Instant::now() + endpoint_period;
        let mut report_at = Instant::now();
        let mut rate_started = Instant::now();
        let mut capture_stats = super::audio::CaptureDrainStats::default();
        let mut diagnostic_fresh = 0u64;
        let mut diagnostic_processed = 0u64;
        let mut diagnostic_nonzero_requests = 0u64;
        let mut diagnostic_post_drain_stale = 0u64;
        let mut diagnostic_settings_resets = 0u64;
        let mut diagnostic_gap_resets = 0u64;
        let mut diagnostic_source_resets = 0u64;
        let mut diagnostic_max_loop_us = 0u128;
        let mut first_capture = receiver_policy.is_some();
        let mut first_fresh = receiver_policy.is_some();
        let mut loop_at = Instant::now();
        while !session.wait_for_audio_or_stop(active.ready_event(), super::POLL_MS)? {
            let loop_started = Instant::now();
            let wait_ms = loop_started.saturating_duration_since(loop_at).as_millis();
            if !validation_window_open(validation_deadline, Instant::now()) {
                break;
            }
            let settings = capture_settings(&mut session, receiver_policy.is_some())?;
            let snapshot = lease_checked(&lease, lease_name, token, parent_birth)?;
            let now = Instant::now();
            grip.update_gate(
                now,
                gate(
                    &settings,
                    true,
                    u64::from(snapshot.endpoint_generation),
                    true,
                ),
            );
            if grip.state() != SessionState::Running {
                break;
            }
            if process_target
                .as_ref()
                .is_some_and(|target| target.exited())
            {
                return Err("AUDIO_PROCESS_EXITED".into());
            }
            grip.host_heartbeat(now);
            if now >= endpoint_check {
                validate_active_endpoint(&source, &active, process_target.as_ref())?;
                // Preserve wired's original check cadence; the receiver's
                // explicit proof is timestamped only after a successful check.
                endpoint_check = now + endpoint_period;
                #[cfg(feature = "receiver-runtime")]
                {
                    endpoint_verified_at = Instant::now();
                    if receiver_policy.is_some() {
                        endpoint_check = endpoint_verified_at + endpoint_period;
                    }
                }
            }
            if last_settings != settings {
                diagnostic_settings_resets += 1;
                active.barrier(&mut capture_timeline)?;
                layers.reset();
                layers.set_focus_effects(settings.focus_effects);
                front.reset(&settings, true);
                grip.invalidate_quantized(now);
                last_settings = settings;
                last_capture = None;
                pending_source_at = None;
                last_source_at = None;
            }
            if last_capture
                .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_millis(50))
            {
                diagnostic_gap_resets += 1;
                layers.reset();
                layers.set_focus_effects(settings.focus_effects);
                // A capture gap is a fresh conditioning generation, not a
                // silent permanent bypass of the selected VAD/AGC.
                front.reset(&settings, true);
                grip.invalidate_quantized(now);
                last_capture = None;
                pending_source_at = None;
                last_source_at = None;
            }
            if grip.state() != SessionState::Running {
                break;
            }
            #[cfg(feature = "receiver-runtime")]
            if let GripDriver::Receiver(owner) = &mut grip
                && owner.take_consumed()
            {
                layers.consume_peaks();
                pending_source_at = None;
            }
            let capture_started = Instant::now();
            let ring_frames;
            let (frames, sampled_at, discontinuity) = match &mut active {
                ActiveCapture::Ring(ring) => {
                    let block = ring.poll_timed().map_err(|_| "FLYDIGI_DIRECT_APEX_RING")?;
                    let age_reference = Instant::now();
                    let at = block
                        .oldest_tick
                        .map(|tick| ring.age(tick))
                        .transpose()
                        .map_err(|_| "FLYDIGI_DIRECT_APEX_RING")?
                        .and_then(|age| age_reference.checked_sub(age));
                    ring_frames = block.frames;
                    (&ring_frames[..], at, block.discontinuity)
                }
                ActiveCapture::Wasapi(capture, route) => {
                    let block = capture
                        .drain_checked(*route == 2, &mut capture_timeline, &mut capture_frames)
                        .map_err(|e| {
                            let label=match *route {0=>"system",1=>"process",2=>"rear",_=>"unknown"};
                            if receiver_policy.is_some(){
                                let _=super::report::control(format!(
                                    "FLYDIGI_RECEIVER_PCM_END route={label} fresh_batches={diagnostic_fresh} processed_frames={diagnostic_processed} requested_nonzero_batches={diagnostic_nonzero_requests} prior_window {capture_stats} error {e}"
                                ));
                            }
                            format!("FLYDIGI_DIRECT_CAPTURE route={label} {e}")
                        })?;
                    capture_stats.merge(block.stats);
                    let age_reference = Instant::now();
                    let now_100ns = super::audio::checked_capture_now()
                        .map_err(|e| format!("FLYDIGI_DIRECT_CAPTURE_CLOCK {e}"))?;
                    let at = block
                        .oldest_packet_100ns
                        .filter(|&tick| super::audio::checked_source_fresh(tick, now_100ns))
                        .and_then(|tick| {
                            age_reference
                                .checked_sub(Duration::from_nanos((now_100ns - tick) * 100))
                        });
                    if block.oldest_packet_100ns.is_some() && at.is_none() {
                        diagnostic_post_drain_stale += 1;
                    }
                    (&capture_frames[..], at, block.reset)
                }
                ActiveCapture::Telemetry(_) => return Err("Telemetry is not PCM".into()),
            };
            let drain_ms = capture_started.elapsed().as_millis();
            let captured_count = frames.len();
            if first_capture {
                first_capture = false;
                super::report::control(format!(
                    "FLYDIGI_RECEIVER_PCM_FIRST wait_ms={wait_ms} drain_ms={drain_ms} frames={captured_count} source_timestamp={} discontinuity={discontinuity}",
                    sampled_at.is_some()
                ))?;
            }
            if discontinuity
                || pending_source_at
                    .is_some_and(|at| !source_fresh(at, Instant::now(), source_budget))
            {
                diagnostic_source_resets += 1;
                layers.reset();
                layers.set_focus_effects(settings.focus_effects);
                front.reset(&settings, true);
                grip.invalidate_quantized(Instant::now());
                pending_source_at = None;
                last_source_at = None;
                last_capture = None;
            }
            let before_settings = settings;
            let input_gain = settings.playback_gain(generation, false);
            let mut processed_frames = 0usize;
            let drained = !frames.is_empty()
                && sampled_at.is_some_and(|at| source_fresh(at, Instant::now(), source_budget));
            if drained {
                for &frame in frames {
                    processed_frames +=
                        front.push(frame, &before_settings, |raw, processed, muted| {
                            layers.push_protected(
                                raw,
                                processed,
                                input_gain,
                                before_settings.grip,
                                muted,
                            );
                        })?;
                }
            }
            let sampled_at = sampled_at.filter(|_| drained);
            if session.wait_for_stop(0)? {
                break;
            }
            // A slow audio drain must not extend a lease. Read freshness
            // immediately before the output call, not just before capture.
            let snapshot = lease_checked(&lease, lease_name, token, parent_birth)?;
            let settings = capture_settings(&mut session, receiver_policy.is_some())?;
            let now = Instant::now();
            grip.update_gate(
                now,
                gate(
                    &settings,
                    true,
                    u64::from(snapshot.endpoint_generation),
                    true,
                ),
            );
            if grip.state() != SessionState::Running {
                break;
            }
            grip.host_heartbeat(now);
            // Use the same after-drain settings that passed the output gate,
            // rather than a third independently-changing snapshot.
            let after_settings = settings;
            let fresh = if after_settings == before_settings {
                let fresh = drained && processed_frames > 0;
                if fresh {
                    last_capture = Some(now);
                    diagnostic_fresh += 1;
                    diagnostic_processed += processed_frames as u64;
                }
                // Retain the oldest age even for a partial conditioning block
                // that produced no sample yet; its later completion isn't fresh.
                if let Some(at) = sampled_at {
                    last_source_at = Some(at);
                    pending_source_at = Some(pending_source_at.map_or(at, |old| old.min(at)));
                }
                fresh
            } else {
                diagnostic_settings_resets += 1;
                active.barrier(&mut capture_timeline)?;
                layers.reset();
                layers.set_focus_effects(after_settings.focus_effects);
                front.reset(&after_settings, true);
                grip.invalidate_quantized(now);
                last_settings = after_settings;
                last_capture = None;
                pending_source_at = None;
                last_source_at = None;
                false
            };
            let style = if after_settings.sound.flydigi_rich {
                GripStyle::Rich
            } else {
                GripStyle::Clear
            };
            let source_at = pending_source_at.or(last_source_at);
            let source_expired = source_at.is_none_or(|at| !source_fresh(at, now, source_budget));
            let levels = layers.output_with_age(
                after_settings.grip,
                config.max_level,
                style,
                if source_expired {
                    Duration::from_millis(50)
                } else {
                    last_capture.map_or(Duration::from_millis(50), |at| {
                        now.saturating_duration_since(at)
                    })
                },
            );
            if fresh && levels != [0, 0] {
                diagnostic_nonzero_requests += 1;
            }
            diagnostic_max_loop_us = diagnostic_max_loop_us.max(loop_started.elapsed().as_micros());
            if first_fresh && fresh {
                first_fresh = false;
                super::report::control(format!(
                    "FLYDIGI_RECEIVER_PCM_FIRST_FRESH frames={captured_count} processed={processed_frames} source_age_ms={:?} loop_ms={} requested_grips={:?}",
                    source_at
                        .and_then(|at| Instant::now().checked_duration_since(at))
                        .map(|age| age.as_millis()),
                    loop_started.elapsed().as_millis(),
                    levels
                ))?;
            }
            let expected_generation = snapshot.endpoint_generation;
            let expected_settings = after_settings;
            let mut authorize = || {
                if !validation_window_open(validation_deadline, Instant::now()) {
                    return false;
                }
                if process_target
                    .as_ref()
                    .is_some_and(|target| target.exited())
                {
                    return false;
                }
                if let ActiveCapture::Ring(ring) = &active
                    && ring.check_identity().is_err()
                {
                    return false;
                }
                if source_at.is_none_or(|at| !source_fresh(at, Instant::now(), source_budget)) {
                    return false;
                }
                final_authority(
                    &mut session,
                    &lease,
                    lease_name,
                    token,
                    parent_birth,
                    expected_generation,
                    expected_settings,
                    false,
                ) && validation_window_open(validation_deadline, Instant::now())
                    && (validation_deadline.is_none()
                        || source_at
                            .is_some_and(|at| source_fresh(at, Instant::now(), source_budget)))
            };
            let consumed = match &mut grip {
                GripDriver::Wired(owner) => {
                    owner.on_quantized_authorized(now, levels[0], levels[1], fresh, &mut authorize)
                }
                #[cfg(feature = "receiver-runtime")]
                GripDriver::Receiver(owner) => {
                    owner.publish(receiver_output::Permit {
                        levels,
                        pcm_at: last_capture,
                        produced_at: now,
                        source_at,
                        endpoint_at: endpoint_verified_at,
                        generation: expected_generation,
                        settings: expected_settings,
                    });
                    false // A mailbox publish is not a physical output or DSP consume.
                }
            };
            if consumed {
                layers.consume_peaks();
                pending_source_at = None;
            }
            loop_at = Instant::now();
            if grip.state() != SessionState::Running {
                break;
            }
            if now >= report_at {
                report_at = now + super::REPORT_PERIOD;
                let confirmed = grip.last_confirmed_output();
                let pct = |v: u8| (u32::from(v) * 100 + 127) / 255;
                let z = front.analysis();
                super::report::level(format!(
                    "SOUND {} {} {} {} {} 0",
                    z.probability,
                    z.protected,
                    z.muted,
                    z.gain_db,
                    u8::from(z.unavailable)
                ));
                super::report::level(format!(
                    "STUDIO 1 {} 0 0 {} {} 0 0 0 0",
                    layers.level(),
                    pct(confirmed.left),
                    pct(confirmed.right)
                ));
            }
            let measured = Instant::now();
            let elapsed = measured.duration_since(rate_started);
            if elapsed >= Duration::from_secs(1) {
                let rate = grip.take_successful_writes() as f64 / elapsed.as_secs_f64();
                super::report::level(format!("OUTPUT_RATE {rate:.1}"));
                if receiver_policy.is_some() {
                    super::report::level(format!(
                        "FLYDIGI_RECEIVER_PCM_STATUS fresh_batches={diagnostic_fresh} processed_frames={diagnostic_processed} requested_nonzero_batches={diagnostic_nonzero_requests} post_drain_stale={diagnostic_post_drain_stale} settings_resets={diagnostic_settings_resets} gap_resets={diagnostic_gap_resets} source_resets={diagnostic_source_resets} max_loop_us={diagnostic_max_loop_us} {capture_stats}"
                    ));
                }
                capture_stats = Default::default();
                diagnostic_fresh = 0;
                diagnostic_processed = 0;
                diagnostic_nonzero_requests = 0;
                diagnostic_post_drain_stale = 0;
                diagnostic_settings_resets = 0;
                diagnostic_gap_resets = 0;
                diagnostic_source_resets = 0;
                diagnostic_max_loop_us = 0;
                rate_started = measured;
            }
        }
        Ok(())
    })();
    // The receiver worker must finish/zero even if this PCM thread is
    // suspended. Only the unique owner reports its real cleanup result.
    grip.finish(
        run_result,
        #[cfg(feature = "receiver-runtime")]
        |error| {
            receiver_policy.is_some_and(|policy| {
                expected_receiver_stop(
                    policy,
                    error,
                    session.explicit_stop_parent_alive(),
                    process_target
                        .as_ref()
                        .is_some_and(|target| !target.exited()),
                )
            })
        },
    )
}

#[cfg(test)]
mod source_age_tests {
    use super::*;
    #[test]
    fn direct_lease_named_mapping_reports_revocation_expiry_and_identity_without_rearming() {
        test_lease_named_mapping(LeasePurpose::Legacy);
    }

    #[cfg(feature = "receiver-runtime")]
    #[test]
    fn receiver_process_lease_named_mapping_rejects_legacy_and_cross_namespace() {
        test_lease_named_mapping(LeasePurpose::ReceiverProcess);
    }

    fn test_lease_named_mapping(purpose: LeasePurpose) {
        use crate::flydigi_lease as schema;
        use windows::Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            System::Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE},
        };
        // Unique, isolated Windows named mapping, not any user's session.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64;
        let prefix = match purpose {
            LeasePurpose::Legacy => schema::PREFIX,
            #[cfg(feature = "receiver-runtime")]
            LeasePurpose::ReceiverProcess => schema::RECEIVER_PROCESS_LEASE_PREFIX,
        };
        let name = format!("{}{:016x}{:016x}", prefix, std::process::id(), nonce);
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mapping = Handle(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                schema::SIZE as u32,
                PCWSTR(wide.as_ptr()),
            )
            .unwrap()
        });
        let view = unsafe { MapViewOfFile(mapping.0, FILE_MAP_WRITE, 0, 0, schema::SIZE) };
        assert!(!view.Value.is_null());
        let writer = LeaseView {
            name: name.clone(),
            purpose,
            _mapping: mapping,
            view,
        }; // RAII only; writes below are isolated test data.
        let put = |offset: usize, value: u32| unsafe {
            (&*writer
                .view
                .Value
                .cast::<u8>()
                .add(offset)
                .cast::<AtomicU32>())
                .store(value, Ordering::Release);
        };
        let token = 0x1020_3040_5060_7080u64;
        let birth = 0x1122_3344_5566_7788u64;
        put(schema::MAGIC_OFFSET, schema::MAGIC);
        put(schema::VERSION_OFFSET, schema::VERSION);
        put(schema::TOKEN_OFFSET, token as u32);
        put(schema::TOKEN_OFFSET + 4, (token >> 32) as u32);
        put(schema::PARENT_BIRTH_OFFSET, birth as u32);
        put(schema::PARENT_BIRTH_OFFSET + 4, (birth >> 32) as u32);
        put(schema::ENDPOINT_GENERATION_OFFSET, 1);
        put(schema::HOST_TICK_OFFSET, unsafe { GetTickCount() });
        put(schema::STATE_OFFSET, schema::STATE_ACTIVE);
        let reader = LeaseView::open(&name, purpose).unwrap();
        #[cfg(feature = "receiver-runtime")]
        {
            let other = match purpose {
                LeasePurpose::Legacy => LeasePurpose::ReceiverProcess,
                LeasePurpose::ReceiverProcess => LeasePurpose::Legacy,
            };
            // Refuse even an otherwise-readable existing mapping on the wrong scope.
            assert!(
                matches!(LeaseView::open(&name, other), Err(e) if e.to_string()=="FLYDIGI_DIRECT_LEASE_NAME")
            );
        }
        assert_eq!(
            lease_checked(&reader, &name, token, birth)
                .unwrap()
                .endpoint_generation,
            1
        );
        assert_eq!(
            lease_checked(&reader, &name, token + 1, birth),
            Err("FLYDIGI_DIRECT_LEASE_TOKEN")
        );
        assert_eq!(
            lease_checked(&reader, &name, token, birth + 1),
            Err("FLYDIGI_DIRECT_LEASE_PARENT_BIRTH")
        );
        assert_eq!(
            lease_checked(&reader, "unrelated", token, birth),
            Err("FLYDIGI_DIRECT_LEASE_NAME")
        );
        put(schema::VERSION_OFFSET, schema::VERSION + 1);
        assert_eq!(
            lease_checked(&reader, &name, token, birth),
            Err("FLYDIGI_DIRECT_LEASE_SCHEMA")
        );
        put(schema::VERSION_OFFSET, schema::VERSION);
        put(
            schema::HOST_TICK_OFFSET,
            unsafe { GetTickCount() }.wrapping_sub(schema::MAX_AGE_MS + 100),
        );
        assert_eq!(
            lease_checked(&reader, &name, token, birth),
            Err("FLYDIGI_DIRECT_LEASE_STALE")
        );
        put(schema::HOST_TICK_OFFSET, unsafe { GetTickCount() });
        // Terminal revocation is never repaired by a fresh host tick.
        put(schema::STATE_OFFSET, schema::STATE_INVALID);
        put(schema::HOST_TICK_OFFSET, unsafe { GetTickCount() });
        assert_eq!(
            lease_checked(&reader, &name, token, birth),
            Err("FLYDIGI_DIRECT_LEASE_REVOKED")
        );
        assert!(lease_valid(&reader, &name, token, birth).is_none());
    }

    #[test]
    fn telemetry_controls_ignore_audio_only_settings_but_not_gain_or_gate() {
        let a = crate::protocol::Settings::default();
        let mut b = a;
        b.sound.voice = 2;
        b.sound.auto_gain = true;
        b.grip[0].threshold = 0.5;
        assert!(telemetry_controls_equal(&a, &b));
        b.grip[0].gain += 0.1;
        assert!(!telemetry_controls_equal(&a, &b));
        b = a;
        b.grip_enabled = !a.grip_enabled;
        assert!(!telemetry_controls_equal(&a, &b));
    }

    #[test]
    fn receiver_validation_deadline_is_terminal_at_boundary() {
        let start = Instant::now();
        let end = start + Duration::from_secs(30);
        assert!(validation_window_open(None, end));
        assert!(validation_window_open(
            Some(end),
            end - Duration::from_millis(1)
        ));
        assert!(!validation_window_open(Some(end), end));
        assert!(!validation_window_open(
            Some(end),
            end + Duration::from_millis(1)
        ));
    }
    #[test]
    fn absolute_source_window_not_extended_by_latest_arrival() {
        let t = Instant::now();
        let old = t.checked_sub(Duration::from_millis(100)).unwrap();
        assert!(source_fresh(old, t, APEX_MAX_SOURCE_AGE));
        assert!(!source_fresh(
            old,
            t + Duration::from_millis(10),
            APEX_MAX_SOURCE_AGE
        ));
        assert!(source_fresh(
            t,
            t + Duration::from_millis(10),
            APEX_MAX_SOURCE_AGE
        ));
        assert!(!source_fresh(
            t + Duration::from_millis(1),
            t,
            WASAPI_MAX_SOURCE_AGE
        ));
    }
    #[cfg(feature = "receiver-runtime")]
    #[test]
    fn receiver_process_policy_requires_exact_process_and_grip_only_settings() {
        let daily = ReceiverPolicy::DailyProcess15m;
        let lab = ReceiverPolicy::Validation30s;
        assert_eq!(daily.duration(), Duration::from_secs(900));
        assert_eq!(lab.duration(), Duration::from_secs(30));
        assert_ne!(daily.lease_purpose(), lab.lease_purpose());
        assert_ne!(daily.ready_marker(), lab.ready_marker());
        assert!(!daily.permits_source(&FlydigiSource::System));
        assert!(lab.permits_source(&FlydigiSource::System));
        assert!(!daily.permits_source(&FlydigiSource::Rear("rear".into(), 0x33)));
        assert!(!daily.permits_source(&FlydigiSource::ApexRing("ring".into(), 3, 4)));
        for bad in [
            "",
            "system",
            "123",
            "0:1",
            "1:0",
            "-1:2",
            "+1:2",
            "1:2:3",
            "1: 2",
            "4294967296:1",
            "1:18446744073709551616",
        ] {
            assert!(
                !daily.permits_source(&FlydigiSource::Process(bad.into())),
                "{bad}"
            );
        }
        assert!(daily.permits_source(&FlydigiSource::Process("123:134429212737731239".into())));
        let base = crate::protocol::Settings {
            grip_enabled: true,
            enabled: [false, false, true, true, false, false],
            ..Default::default()
        };
        assert!(daily.permits_settings(&base));
        for index in [0, 1, 4, 5] {
            let mut s = base;
            s.enabled[index] = true;
            assert!(!daily.permits_settings(&s));
        }
        let mut s = base;
        s.needs_compatibility_worker = true;
        assert!(!daily.permits_settings(&s));
        let mut s = base;
        s.sound.adapter = true;
        assert!(!daily.permits_settings(&s));
        let mut s = base;
        s.resistance = [1, 0];
        assert!(!daily.permits_settings(&s));
    }
    #[cfg(feature = "receiver-runtime")]
    #[test]
    fn receiver_daily_explicit_stop_classification_never_masks_real_faults() {
        let daily = ReceiverPolicy::DailyProcess15m;
        for revoked in ["FLYDIGI_DIRECT_LEASE_REVOKED", "FLYDIGI_RECEIVER_HOST_STOP"] {
            assert!(expected_receiver_stop(daily, revoked, true, true));
            assert!(!expected_receiver_stop(daily, revoked, false, true));
            assert!(!expected_receiver_stop(daily, revoked, true, false));
            assert!(!expected_receiver_stop(
                ReceiverPolicy::Validation30s,
                revoked,
                true,
                true
            ));
        }
        for error in [
            "FLYDIGI_GRIP_CLEAR_UNCONFIRMED",
            "FLYDIGI_DIRECT_LEASE_STALE",
            "FLYDIGI_RECEIVER_UID_STALE",
            "FLYDIGI_RECEIVER_INPUT_STALE",
            "FLYDIGI_RECEIVER_PCM_PRODUCER_STALE",
            "FLYDIGI_DIRECT_CAPTURE",
            "FLYDIGI_DIRECT_ENDPOINT",
            "AUDIO_PROCESS_EXITED",
            "FLYDIGI_RECEIVER_OUTPUT_JOIN_TIMEOUT",
        ] {
            assert!(!expected_receiver_stop(daily, error, true, true), "{error}");
        }
    }
}
