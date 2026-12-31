// SPDX-License-Identifier: GPL-3.0-only
//! Driverless Flydigi DS mock-only software loopback self-test.
//! It starts VIIPER with attach=false, feeds a fixed synthetic shared-map
//! producer into PadLink's existing DsInput/Pad/ASB path, and stops both.
//! No HID, XInput, device path or USB/IP attach is used. Synthetic ASB
//! feedback enters the actual parser/preview lifecycle of the same bridge;
//! no game/real feedback is produced and no physical output is authorized.

use crate::{
    Result,
    feedback::{Feedback, Lightbar},
    flydigi_ds_ipc as abi,
    flydigi_fusion::{self, FlydigiPreviewSession, ForceIntent, Preview, Source},
    flydigi_mock::MockSnapshotProvider,
    input::{FlydigiDsProvider, FlydigiSample, Report},
    ipc,
    viiper::Viiper,
};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write},
    path::Path,
    process::Stdio,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const EXPECTED_LIBRARY: &str = "6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3";

fn hex_upper(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(HEX[usize::from(byte >> 4)] as char);
        text.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    text
}

fn verify_library(path: &Path) -> Result<()> {
    if !path.is_absolute() || !path.is_file() {
        return Err("Flydigi loopback requires an absolute verified libVIIPER.dll.".into());
    }
    let bytes = std::fs::read(path)?;
    let digest = hex_upper(&Sha256::digest(&bytes));
    if digest != EXPECTED_LIBRARY {
        return Err("libVIIPER.dll SHA256 is not the verified driverless fixture.".into());
    }
    Ok(())
}

fn asb(fields: [u8; 9]) -> Report {
    let mut frame = [0u8; 33];
    frame[..9].copy_from_slice(&fields);
    frame[32] = 0xc0;
    frame
}

// Synthetic ASB14 envelopes, fed only to Viiper's actual Feedback parser
// in its attach=false session. No motor/force/lighting command is sent.
fn accept_feedback(feedback: &mut Feedback, frame: &[u8], now: Instant) -> Result<()> {
    if !feedback.accept(frame, now) {
        return Err("Flydigi integrated ASB feedback fixture rejected".into());
    }
    Ok(())
}

fn lightbar(flag: u8, rgb: [u8; 3]) -> Vec<u8> {
    let mut p = [0; 30];
    p[1] = flag;
    p[27..30].copy_from_slice(&rgb);
    flydigi_fusion::frame(1, &p)
}

fn complex_left_simple_right() -> Vec<u8> {
    let mut p = [0; 30];
    p[0] = 0x0c;
    p[5..8].copy_from_slice(&[1, 72, 5]);
    // Sparse, varying 0x21 force zones; must never become a simple wall.
    p[16..22].copy_from_slice(&[0x21, 0x05, 0, 0x41, 0, 0]);
    flydigi_fusion::frame(1, &p)
}

pub(crate) struct PreviewExchange {
    report: Report,
    armed: bool,
    sent_at: Instant,
    completed_at: Instant,
    neutral_confirmed: bool,
}

fn send_preview_exchange(
    lifecycle: &mut FlydigiPreviewSession,
    bridge: &mut Viiper,
) -> Result<PreviewExchange> {
    send_preview_exchange_with_clock(lifecycle, bridge, Instant::now)
}

/// Preview-only split exchange. The old North send_gated route is unchanged.
/// Recheck at the actual submission boundary *after* the potentially slow
/// pre-arm flush, not merely before the combined send.
pub(crate) fn send_preview_exchange_with_clock(
    lifecycle: &mut FlydigiPreviewSession,
    bridge: &mut Viiper,
    mut now: impl FnMut() -> Instant,
) -> Result<PreviewExchange> {
    let (_, prepare_arm) = lifecycle.exchange_report(now(), &mut bridge.feedback);
    if prepare_arm && let Err(error) = bridge.prepare_preview_arm() {
        lifecycle.stop(now(), &mut bridge.feedback);
        return Err(error);
    }
    let sent_at = now();
    let (report, armed) = lifecycle.exchange_report(sent_at, &mut bridge.feedback);
    // In this attach=false branch only, an active input owner permits
    // mechanical intent *parsing*, never rendering or physical torque.
    let result = bridge.submit_preview_input(&report, armed);
    let completed_at = now();
    let neutral_confirmed = lifecycle.exchange_complete(
        &report,
        armed,
        completed_at,
        result.is_ok(),
        &mut bridge.feedback,
    );
    result?;
    Ok(PreviewExchange {
        report,
        armed,
        sent_at,
        completed_at,
        neutral_confirmed,
    })
}

pub fn run(library: &str, engine: &str) -> Result<()> {
    let library_path = Path::new(library);
    let engine_path = Path::new(engine);
    verify_library(library_path)?;
    if !engine_path.is_absolute() || !engine_path.is_file() {
        return Err("Flydigi loopback requires an absolute engine executable.".into());
    }
    let library_abs = std::path::absolute(library_path)?;
    let engine_abs = std::path::absolute(engine_path)?;
    let mut bridge = Viiper::start(
        &library_abs.to_string_lossy(),
        Some(&engine_abs.to_string_lossy()),
        false,
        || true,
    )?
    .ok_or("Flydigi mock software loopback did not start.")?;
    let neutral = FlydigiPreviewSession::neutral_report();
    let token = (Uuid::new_v4().as_u128() as u64).max(1);
    let mut lifecycle = FlydigiPreviewSession::new(token, Instant::now());
    let mut producer: Option<std::process::Child> = None;
    let result = (|| -> Result<()> {
        if !send_preview_exchange(&mut lifecycle, &mut bridge)?.neutral_confirmed {
            return Err("Flydigi initial disarmed neutral exchange was not confirmed".into());
        }
        let mut neutral_confirmations = 1;
        let name = format!("{}{}", abi::PREFIX, Uuid::new_v4().simple());
        let pid = ipc::current_pid();
        let birth = ipc::current_birth()?;
        let mut command = ipc::command(&engine_abs);
        command
            .args([
                "--flydigi-ds-mock-v1",
                &name,
                &pid.to_string(),
                &birth.to_string(),
                &format!("{token:016x}"),
                "--confirm-mock-only",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        producer = Some(command.spawn()?);
        let mut provider = None;
        for _ in 0..100 {
            if let Ok(open) = MockSnapshotProvider::open(&name, token, pid, birth) {
                provider = Some(open);
                break;
            }
            if producer
                .as_mut()
                .and_then(|child| child.try_wait().ok().flatten())
                .is_some()
            {
                return Err("Flydigi mock producer exited before publishing.".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut provider = provider.ok_or("Flydigi mock snapshot did not appear.")?;
        // Independent full 33-byte ASB oracles, not roundtrips through the
        // mapping under test. The extras in script_frame(1) must stay absent.
        let expected = [
            neutral,
            asb([128, 128, 128, 128, 0, 0, 1, 0xf0, 0xf3]),
            asb([128, 128, 128, 128, 37, 0, 0, 0, 4]),
            asb([128, 128, 128, 128, 0, 211, 0, 0, 8]),
            asb([0, 255, 0, 255, 255, 1, 0, 0, 4]),
            asb([128, 128, 128, 128, 119, 0, 0, 0x40, 4]),
            neutral, // expiration of the held B + LT above, not neutral input
            asb([128, 128, 128, 128, 0, 173, 0, 0, 0x18]),
            neutral, // explicit disconnect while the View + RT is still fresh
        ];
        let mut next = 0usize;
        let mut last_report = neutral;
        let mut held_arrival: Option<Instant> = None;
        let mut recovered_arrival: Option<Instant> = None;
        let mut disconnect_polls = 0;
        let mut pcm_sequence = 0;
        let mut native_zero = false;
        let mut independent_roles = false;
        let mut stale_cleared = false;
        let mut explicit_stale_seen = false;
        let mut resumed_zero = false;
        let mut resumed_fresh = false;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(4) {
            let sample = provider.sample();
            lifecycle.observe(sample, Instant::now(), &mut bridge.feedback);
            let exchange = send_preview_exchange(&mut lifecycle, &mut bridge)?;
            let report = exchange.report;
            let sampled_at = exchange.sent_at;
            let now = exchange.completed_at;
            neutral_confirmations += u32::from(exchange.neutral_confirmed);
            // Independent exact comparison makes every standard button/axis
            // and absence of unverified PS/touch/gyro bytes part of this test.
            if report != neutral && !expected.contains(&report) {
                return Err(format!("Unexpected Flydigi ASB report: {report:02x?}").into());
            }
            if let FlydigiSample::Frame { arrived, .. } = sample {
                if report == expected[5] {
                    held_arrival = Some(arrived);
                }
                if report == expected[7] {
                    recovered_arrival = Some(arrived);
                }
                if exchange.armed && (next < 6 || next == 7) && report == expected[next] {
                    next += 1;
                }
            }
            if next == 6
                && matches!(sample, FlydigiSample::NoFrame | FlydigiSample::Stale)
                && report == neutral
            {
                if !held_arrival.is_some_and(|at| {
                    sampled_at.saturating_duration_since(at) >= Duration::from_millis(120)
                }) {
                    return Err(
                        "Flydigi stale test reset before its held input actually expired.".into(),
                    );
                }
                next += 1;
            }
            if matches!(sample, FlydigiSample::Stale) {
                if next != 6 && next != 7 || report != neutral || exchange.armed {
                    return Err("Typed raw stale marker did not revoke the driverless input".into());
                }
                explicit_stale_seen = true;
            }
            if matches!(sample, FlydigiSample::Disconnected) {
                if next == 8 {
                    if report != neutral
                        || last_report != expected[7]
                        || !recovered_arrival.is_some_and(|at| {
                            sampled_at.saturating_duration_since(at) < Duration::from_millis(120)
                        })
                    {
                        return Err(
                            "Flydigi disconnect failed to neutralize a fresh held input.".into(),
                        );
                    }
                    next += 1;
                } else if next != expected.len() || report != neutral {
                    return Err(
                        format!("Unexpected Flydigi terminal disconnect at stage {next}.").into(),
                    );
                }
                disconnect_polls += 1;
            }
            if next == 6 && report == expected[5] && lifecycle.active(now) {
                // A live, held raw input and fresh rear-zero must take
                // precedence over nonzero native energy and HID rumble.
                if !native_zero {
                    accept_feedback(
                        &mut bridge.feedback,
                        &flydigi_fusion::hid(220, 200, true),
                        now,
                    )?;
                    accept_feedback(
                        &mut bridge.feedback,
                        &flydigi_fusion::energy(5000, 7000),
                        now,
                    )?;
                    pcm_sequence += 1;
                    accept_feedback(
                        &mut bridge.feedback,
                        &flydigi_fusion::pcm(pcm_sequence, 0, 0),
                        now,
                    )?;
                    accept_feedback(&mut bridge.feedback, &lightbar(4, [17, 83, 151]), now)?;
                    let p = lifecycle.feedback(now, &mut bridge.feedback, None);
                    if p.source != Source::RearPcm
                        || p.grips != [0; 2]
                        || p.force
                            != [
                                Some(ForceIntent {
                                    stroke: 42,
                                    resistance: 51,
                                }),
                                None,
                            ]
                        || p.lightbar != Lightbar::Rgb(17, 83, 151)
                    {
                        return Err(format!("Flydigi integrated native-zero preview: {p:?}").into());
                    }
                    native_zero = true;
                } else {
                    pcm_sequence += 1;
                    accept_feedback(
                        &mut bridge.feedback,
                        &flydigi_fusion::pcm(pcm_sequence, 16384, -8192),
                        now,
                    )?;
                    accept_feedback(&mut bridge.feedback, &complex_left_simple_right(), now)?;
                    accept_feedback(&mut bridge.feedback, &lightbar(4, [0; 3]), now)?;
                    let p = lifecycle.feedback(now, &mut bridge.feedback, None);
                    if p.source != Source::RearPcm
                        || p.grips != [32, 16]
                        || p.force
                            != [
                                None,
                                Some(ForceIntent {
                                    stroke: 72,
                                    resistance: 32,
                                }),
                            ]
                        || p.unsupported_force != [Some(0x21), None]
                        || p.lightbar != Lightbar::Rgb(0, 0, 0)
                    {
                        return Err(format!("Flydigi integrated independent roles: {p:?}").into());
                    }
                    independent_roles = true;
                }
            } else if next == 7 || next == 9 {
                // Even late, well-formed ASB feedback cannot reauthorize the
                // stale/terminal owner. Synthetic requests never reach a sink.
                accept_feedback(
                    &mut bridge.feedback,
                    &flydigi_fusion::pcm(pcm_sequence, 32767, 32767),
                    now,
                )?;
                accept_feedback(&mut bridge.feedback, &lightbar(4, [3, 5, 7]), now)?;
                if lifecycle.feedback(now, &mut bridge.feedback, None) != Preview::zero() {
                    return Err("Flydigi stale/terminal feedback was not revoked".into());
                }
                if next == 7 {
                    stale_cleared = true;
                }
            } else if next == 8 && lifecycle.active(now) {
                if !resumed_zero {
                    // Recovery alone cannot reinstate the old output or color.
                    if lifecycle.feedback(now, &mut bridge.feedback, None) != Preview::zero() {
                        return Err("Flydigi resumed input restored old feedback".into());
                    }
                    resumed_zero = true;
                } else {
                    pcm_sequence += 1;
                    accept_feedback(
                        &mut bridge.feedback,
                        &flydigi_fusion::pcm(pcm_sequence, 0, 16384),
                        now,
                    )?;
                    accept_feedback(&mut bridge.feedback, &lightbar(8, [0; 3]), now)?;
                    let p = lifecycle.feedback(now, &mut bridge.feedback, None);
                    // The known 50ms zero barrier may still be in force.
                    if p != Preview::zero() {
                        if p.source != Source::RearPcm
                            || p.grips != [0, 32]
                            || p.force != [None; 2]
                            || p.unsupported_force != [None; 2]
                            || p.lightbar != Lightbar::Released
                        {
                            return Err(format!("Flydigi integrated fresh recovery: {p:?}").into());
                        }
                        resumed_fresh = true;
                    }
                }
            } else {
                let _ = lifecycle.feedback(now, &mut bridge.feedback, None);
            }
            last_report = report;
            if lifecycle.needs_neutral() {
                // Expiry may have occurred during a slow armed exchange or
                // while processing its reply. Submit neutral immediately,
                // before polling/accepting any subsequent provider frame.
                let clear = send_preview_exchange(&mut lifecycle, &mut bridge)?;
                if clear.report != neutral || clear.armed || !clear.neutral_confirmed {
                    return Err("Flydigi disarmed neutral exchange was not confirmed".into());
                }
                neutral_confirmations += 1;
                last_report = neutral;
            }
            if next == expected.len() && disconnect_polls >= 3 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if next != expected.len() || disconnect_polls < 3 {
            return Err(format!("Flydigi mock loopback stages incomplete: {next}/{}; terminal polls={disconnect_polls}",expected.len()).into());
        }
        if !(native_zero
            && independent_roles
            && stale_cleared
            && explicit_stale_seen
            && resumed_zero
            && resumed_fresh)
        {
            return Err(format!("Flydigi integrated feedback incomplete: native_zero={native_zero} roles={independent_roles} stale={stale_cleared} typed_stale={explicit_stale_seen} resume_zero={resumed_zero} resume_fresh={resumed_fresh}").into());
        }
        if neutral_confirmations < 3 {
            return Err(
                "Flydigi startup, stale and terminal neutral exchanges were not confirmed".into(),
            );
        }
        writeln!(
            io::stdout(),
            "FLYDIGI_DS_NEUTRAL_BARRIER disarmed_confirmations={neutral_confirmations} require_ack_before_arm=true hardware_output=false"
        )?;
        writeln!(
            io::stdout(),
            "FLYDIGI_DS_INTEGRATED_PREVIEW input_owner=true rear_zero=true stereo=true complex_force_rejected=true lightbar_rgb_black_release=true stale_feedback_revoked=true fresh_recovery=true terminal_no_rearm=true hardware_output=false"
        )?;
        writeln!(
            io::stdout(),
            "FLYDIGI_MOCK_STAGE_CHECKS exact_asb=9 held_stale=true fresh_disconnect=true terminal_polls={disconnect_polls} native_feedback_roles=verified_fake zero_barriers=verified_fake raw_lifecycle=verified_fake typed_stale=verified_fake"
        )?;
        Ok(())
    })();
    lifecycle.stop(Instant::now(), &mut bridge.feedback);
    let result = ipc::cleanup(
        result,
        send_preview_exchange(&mut lifecycle, &mut bridge).map(|_| ()),
    );
    // Any late reply to the final neutral exchange is unowned.
    lifecycle.stop(Instant::now(), &mut bridge.feedback);
    let result = ipc::cleanup(result, bridge.stop());
    let producer_result = producer.map_or(Ok(()), |mut child| {
        let status = ipc::wait_or_terminate(&mut child, 2000, 1000, "Flydigi mock producer")?;
        if !status.success() {
            return Err(format!("Flydigi mock producer exited unsuccessfully: {status}").into());
        }
        Ok(())
    });
    ipc::cleanup(result, producer_result)?;
    writeln!(
        io::stdout(),
        "PASS: Flydigi mock-only DS software loopback (attach=false, no HID/XInput/device)"
    )?;
    Ok(())
}
