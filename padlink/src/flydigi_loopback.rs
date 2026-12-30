// SPDX-License-Identifier: GPL-3.0-only
//! Driverless Flydigi DS mock-only software loopback self-test.
//! It starts VIIPER with attach=false, feeds a fixed synthetic shared-map
//! producer into PadLink's existing DsInput/Pad/ASB path, and stops both.
//! No HID, XInput, device path, USB/IP attach or real feedback is used.

use crate::{
    Result, flydigi_ds_ipc as abi,
    flydigi_mock::MockSnapshotProvider,
    input::{DsInput, FlydigiDsProvider, FlydigiSample, Pad, Report},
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
    let neutral = Pad::default().report();
    let mut producer: Option<std::process::Child> = None;
    let result = (|| -> Result<()> {
        bridge.send_gated(&neutral, false)?;
        let token = {
            let mut value = Uuid::new_v4().as_u128() as u64;
            if value == 0 {
                value = 1;
            }
            value
        };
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
        let mut input = DsInput::default();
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
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(4) {
            let sample = provider.sample();
            let sampled_at = Instant::now();
            match sample {
                FlydigiSample::Frame { decoded, arrived } => {
                    input.accept(decoded, arrived, sampled_at)
                }
                FlydigiSample::NoFrame => {}
                FlydigiSample::Disconnected => input.disconnect(sampled_at),
            }
            let report = input
                .sample(sampled_at, Duration::from_millis(120))
                .report();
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
                if (next < 6 || next == 7) && report == expected[next] {
                    next += 1;
                }
            }
            if next == 6 && matches!(sample, FlydigiSample::NoFrame) && report == neutral {
                if !held_arrival.is_some_and(|at| {
                    sampled_at.saturating_duration_since(at) >= Duration::from_millis(120)
                }) {
                    return Err(
                        "Flydigi stale test reset before its held input actually expired.".into(),
                    );
                }
                next += 1;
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
            bridge.send_gated(&report, false)?;
            last_report = report;
            if next == expected.len() && disconnect_polls >= 3 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if next != expected.len() || disconnect_polls < 3 {
            return Err(format!("Flydigi mock loopback stages incomplete: {next}/{}; terminal polls={disconnect_polls}",expected.len()).into());
        }
        crate::flydigi_fusion::software_feedback_selftest()
            .map_err(|e| format!("Flydigi feedback software: {e}"))?;
        writeln!(
            io::stdout(),
            "FLYDIGI_MOCK_STAGE_CHECKS exact_asb=9 held_stale=true fresh_disconnect=true terminal_polls={disconnect_polls} native_feedback_roles=verified_fake zero_barriers=verified_fake raw_lifecycle=verified_fake"
        )?;
        Ok(())
    })();
    let result = ipc::cleanup(result, bridge.send_gated(&neutral, false));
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
