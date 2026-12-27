// SPDX-License-Identifier: GPL-3.0-only
//! Exercise the real command-line worker. These checks use a private, short-lived
//! host mapping. No external drivers, physical devices or engine builds required.
use std::{os::windows::process::CommandExt, process::Command};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE},
        System::{
            Memory::{
                CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
            },
            SystemInformation::GetTickCount64,
            Threading::{CREATE_NO_WINDOW, GetCurrentProcess, GetProcessTimes},
        },
    },
    core::HSTRING,
};

fn worker() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_padlink"));
    cmd.creation_flags(CREATE_NO_WINDOW.0);
    cmd
}

#[test]
fn standalone_checks_including_unresponsive_guard() {
    let output = worker().arg("--self-test").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("simulated isolation recovery"));
}

#[test]
fn rejected_guard_parameters_do_not_report_cleanup_failure() {
    // A relative data directory is rejected before enumeration or driver access.
    let output = worker()
        .args([
            "--isolation-guard",
            "5173",
            "fixture",
            "fixture",
            "--data-dir",
            "relative",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "ISOLATION_REJECTED"
    );
    let reason = String::from_utf8_lossy(&output.stderr);
    assert!(!reason.contains("Cleanup failed") && !reason.contains("Isolation not confirmed"));
}

#[test]
fn host_contract_before_device_start() {
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )
        .unwrap()
    };
    let birth = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    for native in [false, true] {
        let kind = if native { "DsNative" } else { "DsLoopback" };
        let name = format!(
            r"Local\BTHaptics.{kind}.v1.{}",
            uuid::Uuid::new_v4().simple()
        );
        let map = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                32,
                &HSTRING::from(&name),
            )
            .unwrap()
        };
        let view = unsafe { MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, 32) };
        assert!(!view.Value.is_null());
        let start = |time: u64| {
            let mut cmd = worker();
            cmd.args([
                if native {
                    "--web-native-v1"
                } else {
                    "--web-loopback-v1"
                },
                &name,
                &std::process::id().to_string(),
                &time.to_string(),
                r"C:\missing\libVIIPER.dll",
            ]);
            if native {
                cmd.args([
                    "5173",
                    "-",
                    "-",
                    "--isolate-cycle",
                    "--sticks",
                    r#"{"Enabled":true,"Limit":50}"#,
                ]);
            } else {
                cmd.arg("-");
            }
            cmd.output().unwrap()
        };
        unsafe {
            view.Value
                .byte_add(24)
                .cast::<u32>()
                .write_volatile((GetTickCount64() as u32).wrapping_sub(2000));
        }
        let mismatch = start(birth + 1);
        let stale = start(birth);
        unsafe { view.Value.cast::<u32>().write_volatile(1) };
        let stop = start(birth);
        unsafe {
            UnmapViewOfFile(view).unwrap();
            CloseHandle(map).unwrap();
        }
        assert!(!mismatch.status.success());
        assert_eq!(
            String::from_utf8_lossy(&mismatch.stderr).trim(),
            "BTH_LOOPBACK_PARENT_MISMATCH"
        );
        assert!(!stale.status.success());
        assert_eq!(
            String::from_utf8_lossy(&stale.stderr).trim(),
            "BTH_LOOPBACK_LEASE_EXPIRED"
        );
        assert!(stop.status.success(), "{stop:?}");
        assert_eq!(
            String::from_utf8_lossy(&stop.stdout).trim(),
            "BTH_LOOPBACK_CLOSED v1"
        );
    }
}

#[test]
fn disconnected_stdout_is_a_reported_error_not_a_panic() {
    use std::process::Stdio;
    let mut child = worker()
        .arg("--self-test")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(!String::from_utf8_lossy(&result.stderr).contains("panicked"));
}

#[test]
fn malformed_cli_never_starts_a_device() {
    for (args, error) in [
        (
            &["--preview", "--pid", "0000", "--library", "invalid"][..],
            "Use --self-test",
        ),
        (
            &["--preview", "--pid", "0x5173", "--library", "invalid"][..],
            "Use --self-test",
        ),
        (
            &["--web-loopback-v1", "malformed", "1", "1", "-", "-"][..],
            "Invalid managed loopback arguments.",
        ),
        (
            &[
                "--web-native-v1",
                "malformed",
                "1",
                "1",
                "-",
                "-",
                "-",
                "-",
                "--unknown",
            ][..],
            "Invalid managed loopback arguments.",
        ),
        (
            &["--probe-library", "-", "--engine", "relative.exe"][..],
            "Missing Rust engine.",
        ),
        (
            &["--loopback-test", "-", "--engine", "relative.exe"][..],
            "Missing Rust engine.",
        ),
    ] {
        let result = worker().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(1), "{args:?} -> {result:?}");
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr).starts_with(error),
            "{args:?} -> {result:?}"
        );
    }
}
