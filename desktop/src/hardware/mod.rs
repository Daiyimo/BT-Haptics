// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Windows controller discovery, telemetry and diagnostics. Device values passed
//! here come from scan(), never from client-supplied JSON. The two HID paths
//! belong to the process and are omitted from the HTTP representation.
mod art;
mod capabilities;
mod catalog;
mod discovery;
mod flydigi;
mod keep_awake;
mod mapped_input;
mod monitor;
mod native;
mod system;
mod xinput;

pub use art::art;
pub use catalog::compatible_pids;
pub(crate) use catalog::mark_session_attached;
pub use discovery::{scan, scan_display, serial, supported, vendor_running};
pub(crate) use flydigi::direct_grip_ready;
#[cfg(any(
    feature = "wireless-receiver-lab",
    all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    )
))]
pub(crate) use flydigi::scan_receiver;
pub(crate) use keep_awake::KeepAwake;
pub use monitor::{note_activity, observe, rates};
pub(crate) use native::ensure_idle as ensure_device_idle;
pub(crate) use native::forget_buttons;
pub use native::{buttons, report_rate, report_rate_supported, set_report_rate};
#[cfg(test)]
pub(crate) fn hold_device_for_test(id: &str) -> native::TestHold {
    native::TestHold::new(id)
}
pub use system::{drivers, fresh_drivers, login, preview_drivers, recover, set_login, usbip};
pub use xinput::{can_grip, input};

/// User-requested read-only IG_0x mapped input. The HTTP layer chooses this
/// only for devices whose strict mapped evidence was verified during scan.
pub(crate) fn mapped_input_read(device: &Value) -> Result<Value> {
    mapped_input::read(device)
}

pub(crate) fn forget_mapped_input(id: &str) {
    mapped_input::forget(id);
}

pub(crate) fn retain_mapped_input(active: &[String]) {
    mapped_input::retain(active);
}

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn from_wide(s: &[u16]) -> String {
    String::from_utf16_lossy(s.split(|c| *c == 0).next().unwrap_or_default())
}

fn field<'a>(device: &'a Value, key: &str) -> &'a str {
    device[key].as_str().unwrap_or_default()
}

fn motor_target(device: &Value, channel: i32) -> Result<(&str, &str)> {
    ensure!(
        device["nativeRhythm"] == true,
        "当前型号尚未验证原生马达测试。"
    );
    ensure!(
        (0..6).contains(&channel),
        crate::config::invalid("马达通道编号必须在 0 到 5 之间。")
    );
    ensure!(
        device["access"] == "ready" && device["sessionAttached"] != true,
        "控制接口尚未就绪，请重新检测手柄后再测试。"
    );
    let (path, pid) = (field(device, "path"), field(device, "pid"));
    let capability = crate::capability::parse_pid(pid)
        .and_then(|pid| crate::capability::lookup_identity(pid, path))
        .ok_or_else(|| crate::config::invalid("控制接口与所选手柄不匹配。"))?;
    if !capability.supports_channel(channel as usize) {
        return Err(crate::config::invalid(format!(
            "当前设备的{}通道不可用，请重新检测手柄。",
            match channel {
                0 => "左肩键",
                1 => "右肩键",
                2 => "左握把",
                3 => "右握把",
                4 => "左扳机",
                _ => "右扳机",
            }
        )));
    }
    Ok((path, pid))
}

pub fn motor(device: &Value, channel: i32) -> Result<()> {
    let (path, pid) = motor_target(device, channel)?;
    ensure!(
        !vendor_running(),
        "请先从托盘退出北通智控，避免两个程序同时控制马达。"
    );
    let child = Command::new(crate::engine())
        .args(["--motor-test", path, pid, &channel.to_string()])
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .context("无法启动静音马达测试。")?;
    wait_motor(child)
}

// Drain both pipes during the test. Waiting for exit first can deadlock the
// engine on a full diagnostics pipe before it clears the motors.
fn wait_motor(mut child: Child) -> Result<()> {
    let mut out = child.stdout.take().expect("piped stdout");
    let mut err = child.stderr.take().expect("piped stderr");
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let success = std::thread::scope(|scope| -> Result<bool> {
        let output = scope.spawn(|| out.read_to_end(&mut stdout));
        let diagnostics = scope.spawn(|| err.read_to_end(&mut stderr));
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < Duration::from_secs(5) => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                pending => {
                    let _ = child.kill();
                    let _ = child.wait();
                    pending.context("无法确认马达测试是否完成。")?;
                    bail!("马达测试超时，请重新连接手柄后重试。");
                }
            }
        };
        for reader in [output, diagnostics] {
            reader
                .join()
                .map_err(|_| anyhow::anyhow!("无法读取马达测试输出。"))??;
        }
        Ok(status.success())
    })?;
    verify_motor(success, &stdout, &stderr)
}

fn verify_motor(success: bool, stdout: &[u8], stderr: &[u8]) -> Result<()> {
    let out = String::from_utf8_lossy(stdout);
    ensure!(
        !out.contains("NATIVE_HID_CLEAR_UNCONFIRMED"),
        "测试结束时未确认手柄停止震动和释放扳机，请重新连接手柄。"
    );
    ensure!(
        success && out.lines().any(|line| line.trim() == "MOTOR_TEST_COMPLETE"),
        "静音马达测试未完成。请检查手柄连接并退出北通智控。{}",
        crate::session::worker_error(stderr)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn motor_rejects_unsupported_channels_before_launch() {
        let mut device = json!({
            "access": "ready", "nativeRhythm": true,
            "shoulders": false, "sessionAttached": false,
            "path":r"\\?\hid#vid_20bc&pid_5126&mi_02#test","pid":"5126"
        });
        for channel in [-1, 0, 1, 4, 5, 6] {
            assert!(motor_target(&device, channel).is_err());
        }
        assert!(motor_target(&device, 2).is_ok());
        device["sessionAttached"] = json!(true);
        assert!(motor_target(&device, 2).is_err());
        device["sessionAttached"] = json!(false);
        device["pid"] = json!("5174");
        assert!(motor_target(&device, 2).is_err());
        for (pid, channels, allowed) in [("515f", [0, 1], [2, 4, 5]), ("5191", [0, 1], [2, 4, 5])] {
            let device = json!({
                "access": "ready", "nativeRhythm": true,
                "sessionAttached": false,
                "path": format!(r"\\?\hid#vid_20bc&pid_{pid}&mi_02#test"),
                "pid": pid
            });
            for channel in channels {
                assert!(motor_target(&device, channel).is_err(), "{pid}/{channel}");
            }
            for channel in allowed {
                assert!(motor_target(&device, channel).is_ok(), "{pid}/{channel}");
            }
        }
        let cross_vendor = json!({
            "access": "ready", "nativeRhythm": true, "sessionAttached": false,
            "path": r"\\?\hid#vid_20dd&pid_5191&mi_02#test", "pid": "5191"
        });
        assert!(motor_target(&cross_vendor, 2).is_err());
    }

    #[test]
    fn motor_requires_completion_and_confirmed_release() {
        let complete = b"MOTOR_TEST_COMPLETE\r\n";
        assert!(verify_motor(true, complete, b"").is_ok());
        assert!(verify_motor(false, complete, b"failure").is_err());
        assert!(verify_motor(true, b"", b"").is_err());
        let warning = b"MOTOR_TEST_COMPLETE\nNATIVE_HID_CLEAR_UNCONFIRMED write error\n";
        assert!(
            verify_motor(true, warning, b"")
                .unwrap_err()
                .to_string()
                .contains("释放扳机")
        );
    }
}
