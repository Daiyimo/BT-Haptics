// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Product worker path for the verified wired APEX 5 direct-HID grip route.
//! It is reachable only through the explicit `--flydigi-direct-grip-v1` host
//! route. The old `--flydigi-grip` XInput-slot worker remains hard-refused.
//!
//! The worker validates a dedicated host lease, normal WASAPI capture,
//! settings/name, parent birth and strict INFO before READY or any 0x12 write.
//! A missing lease, stale host, capture failure, endpoint change or stop is
//! terminal for this owner: it zeroes the original handle and never reconnects
//! another path.

use super::direct_grip::{
    DirectGripOwnerFactory, DirectGripSession, GripSessionConfig, GripTarget, SessionGate,
    SessionState,
};
use super::ipc::{Handle, Session};
use crate::dsp::{FlydigiLayers, GripStyle, Suppression};
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
};
use windows::core::PCWSTR;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
}

struct LeaseView {
    _mapping: Handle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}
impl Drop for LeaseView {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}
impl LeaseView {
    fn open(name: &str) -> super::Result<Self> {
        if !crate::flydigi_lease::valid_name(name) {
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
            _mapping: mapping,
            view,
        })
    }
    fn snapshot(&self) -> Option<crate::flydigi_lease::LeaseSnapshot> {
        use crate::flydigi_lease as schema;
        let word = |offset: usize| unsafe {
            (&*self.view.Value.cast::<u8>().add(offset).cast::<AtomicU32>()).load(Ordering::Acquire)
        };
        // Immutable identity/header; only tick changes between reads. Check
        // terminal revocation on both sides of the snapshot.
        if word(schema::STATE_OFFSET) != schema::STATE_ACTIVE {
            return None;
        }
        let mut bytes = [0u8; schema::SIZE];
        for (index, chunk) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            chunk.copy_from_slice(&word(index * 4).to_le_bytes());
        }
        if word(schema::STATE_OFFSET) != schema::STATE_ACTIVE {
            return None;
        }
        schema::LeaseSnapshot::decode(&bytes)
    }
}

fn lease_valid(
    lease: &LeaseView,
    lease_name: &str,
    token: u64,
    parent_birth: u64,
) -> Option<crate::flydigi_lease::LeaseSnapshot> {
    let snapshot = lease.snapshot()?;
    (snapshot.fresh(unsafe { GetTickCount() })
        && snapshot.token == token
        && snapshot.parent_birth == parent_birth
        && crate::flydigi_lease::valid_name(lease_name))
    .then_some(snapshot)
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
) -> super::Result<()> {
    if product != 0x2501
        || !crate::flydigi_lease::valid_pair(name, lease_name, token)
        || parent_birth == 0
    {
        return Err("FLYDIGI_DIRECT_IDENTITY".into());
    }
    let mut session = Session::open_for_direct(name, parent, parent_birth)?;
    let lease = LeaseView::open(lease_name)?;
    let Some(settings) = session.startup_settings()? else {
        return Ok(());
    };
    if settings.needs_compatibility_worker || !settings.grip_enabled {
        return Err("FLYDIGI_DIRECT_SETTINGS".into());
    }
    if lease_valid(&lease, lease_name, token, parent_birth).is_none() {
        return Err("FLYDIGI_DIRECT_LEASE".into());
    }
    let _com = super::audio::Com::initialize()?;
    let Some(capture) = super::open_capture(&session, None, None)? else {
        return Ok(());
    };
    if session.wait_for_stop(0)? {
        return Ok(());
    }
    // Capture startup may take longer than a lease. Re-read after startup
    // before opening the only physical owner.
    let Some(settings) = session.startup_settings()? else {
        return Ok(());
    };
    let Some(snapshot) = lease_valid(&lease, lease_name, token, parent_birth) else {
        return Err("FLYDIGI_DIRECT_LEASE".into());
    };
    let initial_gate = gate(
        &settings,
        true,
        u64::from(snapshot.endpoint_generation),
        true,
    );
    let mut grip = DirectGripSession::start_with_factory(
        &mut DirectGripOwnerFactory,
        GripTarget {
            path: path.to_owned(),
            container_hex: container.to_owned(),
        },
        initial_gate,
        GripSessionConfig::default(),
        Instant::now(),
    )?;
    let run_result = (|| -> super::Result<()> {
        // INFO verification also takes time; do not publish READY or send
        // nonzero after the owner lease/stop or settings have changed.
        if session.wait_for_stop(0)? {
            return Ok(());
        }
        let Some(snapshot) = lease_valid(&lease, lease_name, token, parent_birth) else {
            return Err("FLYDIGI_DIRECT_LEASE".into());
        };
        let settings = session.settings(0)?;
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
        grip.host_heartbeat(now);
        let generation = 1i32;
        super::report::control(format!(
            "AUDIO_ENDPOINT {generation}\t{}\t{}",
            super::field(&capture.id),
            super::field(&capture.name)
        ))?;
        super::report::control(format!(
            "AUDIO_WAKE {}",
            if capture.ready_event.is_some() {
                "event"
            } else {
                "timer"
            }
        ))?;
        super::report::control("READY".into())?;
        let mut layers = FlydigiLayers::new(capture.rate());
        let mut filter = Suppression::new(capture.rate());
        let mut last_settings: Option<crate::protocol::Settings> = None;
        let mut last_capture = None;
        let mut endpoint_check = Instant::now() + super::ENDPOINT_CHECK_PERIOD;
        let mut report_at = Instant::now();
        let mut rate_started = Instant::now();
        while !session.wait_for_audio_or_stop(capture.ready_event.as_ref(), super::POLL_MS)? {
            let settings = session.settings(0)?;
            let Some(snapshot) = lease_valid(&lease, lease_name, token, parent_birth) else {
                return Err("FLYDIGI_DIRECT_LEASE".into());
            };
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
            if now >= endpoint_check {
                endpoint_check = now + super::ENDPOINT_CHECK_PERIOD;
                match super::audio::Capture::default_endpoint_id() {
                    Ok(id) if id == capture.id => (),
                    _ => return Err("FLYDIGI_DIRECT_ENDPOINT".into()),
                }
            }
            if last_settings.as_ref() != Some(&settings) {
                layers.reset();
                filter = Suppression::new(capture.rate());
                grip.invalidate_quantized(now);
                last_settings = Some(settings);
            }
            if last_capture
                .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_millis(50))
            {
                layers.reset();
                filter = Suppression::new(capture.rate());
                grip.invalidate_quantized(now);
                last_capture = None;
            }
            let before_settings = settings;
            let input_gain = settings.playback_gain(generation, false);
            let drained = capture
                .drain(|frame| {
                    let processed = filter.apply(frame, &before_settings);
                    layers.push(frame, processed, input_gain, before_settings.grip);
                })
                .map_err(|_| "FLYDIGI_DIRECT_CAPTURE")?;
            if session.wait_for_stop(0)? {
                break;
            }
            // A slow audio drain must not extend a lease. Read freshness
            // immediately before the output call, not just before capture.
            let Some(snapshot) = lease_valid(&lease, lease_name, token, parent_birth) else {
                return Err("FLYDIGI_DIRECT_LEASE".into());
            };
            let settings = session.settings(0)?;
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
                if drained {
                    last_capture = Some(now);
                }
                drained
            } else {
                layers.reset();
                filter = Suppression::new(capture.rate());
                grip.invalidate_quantized(now);
                last_settings = Some(after_settings);
                last_capture = None;
                false
            };
            let style = if after_settings.sound.flydigi_rich {
                GripStyle::Rich
            } else {
                GripStyle::Clear
            };
            let levels = layers.output_with_age(
                after_settings.grip,
                super::direct_vendor::MAX_SESSION_LEVEL,
                style,
                last_capture.map_or(Duration::from_millis(50), |at| {
                    now.saturating_duration_since(at)
                }),
            );
            if grip.on_quantized(now, levels[0], levels[1], fresh) {
                layers.consume_peaks();
            }
            if grip.state() != SessionState::Running {
                break;
            }
            if now >= report_at {
                report_at = now + super::REPORT_PERIOD;
                let confirmed = grip.last_confirmed_output();
                let pct = |v: u8| (u32::from(v) * 100 + 127) / 255;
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
                rate_started = measured;
            }
        }
        Ok(())
    })();
    // One cleanup exit for stop, errors, lease loss and failed telemetry.
    // A dirty output whose zero write cannot be confirmed is never success.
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
    run_result
}
