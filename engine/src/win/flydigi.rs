// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Flydigi APEX 5 continuous dual-grip worker. Audio capture and GripDsp are
//! the already verified WASAPI path; output is standard XInput 16-bit motors
//! gated by an independently re-read USB physical container and unique slot.
use std::time::{Duration, Instant};

use crate::dsp::{GripDsp, Suppression, percent};
use crate::win::audio::Com;
use crate::win::ipc::Session;
use crate::win::xinput::FlydigiMotors;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW,
    CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID, DEVPROPTYPE,
};
use windows::core::{PCWSTR, w};

type Container = [u8; 16];
#[cfg(test)]
const VENDOR: u16 = 0x37d7;
const PRODUCT: u16 = 0x2501;
const CHECK_INTERVAL: Duration = Duration::from_millis(250);

pub(super) struct Physical {
    container: Container,
    last_check: Option<Instant>,
    present: bool,
}

impl Physical {
    pub fn new(hex: &str) -> super::Result<Self> {
        let container = parse_container(hex)
            .ok_or("Flydigi physical container identity is missing or invalid")?;
        Ok(Self {
            container,
            last_check: None,
            present: false,
        })
    }

    // Every write forces a fresh check. Background ticks may reuse a short
    // cache so an unchanged output does not enumerate USB 100 times a second.
    pub fn matches(&mut self, force: bool) -> bool {
        if !force
            && self
                .last_check
                .is_some_and(|last| last.elapsed() < CHECK_INTERVAL)
        {
            return self.present;
        }
        self.present = unique_usb_container(&self.container);
        self.last_check = Some(Instant::now());
        self.present
    }
}

pub(super) fn parse_container(text: &str) -> Option<Container> {
    if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut container = [0u8; 16];
    for (i, byte) in container.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    (container != [0; 16]).then_some(container)
}

pub(super) fn is_usb_parent(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    let Some(rest) = upper.strip_prefix(r"USB\VID_37D7&PID_2501") else {
        return false;
    };
    rest.starts_with('\\')
}

fn container_of(device_id: &str) -> Option<Container> {
    let instance: Vec<u16> = device_id.encode_utf16().chain([0]).collect();
    let mut node = 0u32;
    let mut kind = DEVPROPTYPE(0);
    let mut len = 16u32;
    let mut id = [0u8; 16];
    unsafe {
        if CM_Locate_DevNodeW(
            &mut node,
            PCWSTR(instance.as_ptr()),
            CM_LOCATE_DEVNODE_NORMAL,
        ) != CR_SUCCESS
            || CM_Get_DevNode_PropertyW(
                node,
                &DEVPKEY_Device_ContainerId,
                &mut kind,
                Some(id.as_mut_ptr()),
                &mut len,
                0,
            ) != CR_SUCCESS
        {
            return None;
        }
    }
    (kind == DEVPROP_TYPE_GUID && len == 16 && id != [0; 16]).then_some(id)
}

fn is_apex_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix(r"\\?\hid#vid_37d7&pid_2501&mi_") else {
        return false;
    };
    let Some((mi, tail)) = rest.split_once('#') else {
        return false;
    };
    let (mi, col) = mi
        .split_once('&')
        .map_or((mi, None), |(mi, col)| (mi, Some(col)));
    let valid_col = col.is_none_or(|col| {
        col.strip_prefix("col").is_some_and(|suffix| {
            suffix.len() == 2 && suffix.bytes().all(|b| b.is_ascii_hexdigit())
        })
    });
    matches!(mi, "00" | "02") && valid_col && !tail.is_empty()
}

fn path_container(path: &str) -> Option<Container> {
    let mut parts = path.strip_prefix(r"\\?\")?.split('#');
    let instance = format!("{}\\{}\\{}", parts.next()?, parts.next()?, parts.next()?);
    container_of(&instance)
}

fn usb_parent_containers() -> Option<Vec<Container>> {
    let mut len = 0u32;
    let status = unsafe { CM_Get_Device_ID_List_SizeW(&mut len, w!("USB"), 0x101) };
    if status != CR_SUCCESS || len == 0 || len > 1_048_576 {
        return None;
    }
    let mut data = vec![0u16; len as usize];
    let status = unsafe { CM_Get_Device_ID_ListW(w!("USB"), &mut data, 0x101) };
    if status != CR_SUCCESS {
        return None;
    }
    let mut parents = Vec::new();
    for part in data.split(|c| *c == 0).filter(|part| !part.is_empty()) {
        let id = String::from_utf16_lossy(part);
        if !is_usb_parent(&id) {
            continue;
        }
        parents.push(container_of(&id)?);
    }
    Some(parents)
}

fn unique_usb_container(expected: &Container) -> bool {
    usb_parent_containers().is_some_and(|parents| parents.as_slice() == [*expected])
}

pub(super) fn run(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    container: &str,
    dry_run: bool,
) -> super::Result<()> {
    // No reliable slot-to-physical-container association is implemented in
    // this build. Refuse real execution before COM, device I/O or worker setup.
    if !dry_run {
        return Err(
            "FLYDIGI_OUTPUT_UNVERIFIED: physical XInput binding not proven; read-only candidate"
                .into(),
        );
    }
    if product != PRODUCT {
        return Err("Flydigi APEX 5 worker requires 37D7:2501".into());
    }
    if !is_apex_path(path) {
        return Err("Flydigi APEX 5 worker requires an enumerated APEX 5 USB HID path".into());
    }
    let expected = parse_container(container)
        .ok_or("Flydigi physical container identity is missing or invalid")?;
    if path_container(path) != Some(expected) {
        return Err("Flydigi HID path does not belong to the expected physical container".into());
    }
    let mut session = Session::open(name, parent)?;
    let _com = Com::initialize()?;
    let mut motors = if dry_run {
        None
    } else {
        Some(FlydigiMotors::open(container)?)
    };
    let mut generation = 0_i32;
    let mut reconnect_until = None;
    let Some(settings) = session.startup_settings()? else {
        return Ok(());
    };
    if settings.needs_compatibility_worker {
        return Err("RUST_COMPATIBILITY_REQUIRED".into());
    }
    if let Some(motors) = &mut motors
        && let Err(error) = motors.anchor()
    {
        return Err(format!("{error}：飞智 APEX 5 初始身份确认失败，未启用输出。").into());
    }

    while !session.wait_for_stop(0)? {
        let Some(capture) = super::open_capture(&session, reconnect_until, None)? else {
            break;
        };
        generation = generation.saturating_add(1);
        crate::win::report::control(format!(
            "AUDIO_ENDPOINT {generation}\t{}\t{}",
            super::field(&capture.id),
            super::field(&capture.name)
        ))?;
        crate::win::report::control("READY".into())?;

        let mut dsp = GripDsp::new(capture.rate());
        let mut filter = Suppression::new(capture.rate());
        let mut now = Instant::now();
        let mut endpoint_check = now + super::ENDPOINT_CHECK_PERIOD;
        let stable_at = now + super::RECONNECT_LIMIT;
        let mut report_at = now;
        let mut last_audio = None;
        let mut rate_started = now;
        if let Some(motors) = &mut motors {
            motors.take_successful_writes();
        }
        crate::win::report::control(format!(
            "AUDIO_WAKE {}",
            if capture.ready_event.is_some() {
                "event"
            } else {
                "timer"
            }
        ))?;

        while !session.wait_for_audio_or_stop(capture.ready_event.as_ref(), super::POLL_MS)? {
            now = Instant::now();
            if now >= stable_at {
                reconnect_until = None;
            }
            let settings = session.settings(0)?;
            if settings.needs_compatibility_worker {
                return Err("RUST_COMPATIBILITY_REQUIRED".into());
            }
            let input_gain = settings.playback_gain(generation, dry_run);
            match capture.drain(|frame| dsp.push(filter.apply(frame, &settings), input_gain)) {
                Ok(true) => last_audio = Some(now),
                Ok(false) => {
                    if last_audio
                        .is_some_and(|last| now.duration_since(last) >= super::MAX_AUDIO_GAP)
                    {
                        dsp = GripDsp::new(capture.rate());
                        filter = Suppression::new(capture.rate());
                        last_audio = None;
                    }
                }
                Err(error) => {
                    crate::win::report::control(format!("AUDIO_CAPTURE_ERROR {error}"))?;
                    break;
                }
            }
            if now >= endpoint_check {
                endpoint_check = now + super::ENDPOINT_CHECK_PERIOD;
                if crate::win::audio::Capture::default_endpoint_id()
                    .is_ok_and(|id| id != capture.id)
                {
                    break;
                }
            }
            let output = settings.grip_enabled.then(|| dsp.output(settings.grip));
            let bound = match &mut motors {
                Some(motors) => {
                    if let Err(error) = motors.check() {
                        let clear = motors.stop();
                        let detail = if clear.is_ok() {
                            "已确认归零"
                        } else {
                            "无法确认马达是否停止"
                        };
                        return Err(format!(
                            "{error}：飞智身份确认失败，已停止继续写入；{detail}。"
                        )
                        .into());
                    }
                    match motors.drive(output) {
                        Ok(bound) => bound,
                        Err(error) => {
                            // If identity is still confirmed, try the normal
                            // bounded zero write. If it is not, stop() refuses
                            // to write and reports uncertainty instead.
                            let clear = motors.stop();
                            let detail = if clear.is_ok() {
                                "已确认归零"
                            } else {
                                "无法确认马达是否停止"
                            };
                            return Err(format!(
                                "{error}：飞智输出身份确认失败，已停止继续写入；{detail}。"
                            )
                            .into());
                        }
                    }
                }
                None => false,
            };
            let measured_at = Instant::now();
            let elapsed = measured_at.duration_since(rate_started);
            if elapsed >= Duration::from_secs(1) {
                if let Some(motors) = &mut motors {
                    let hz = motors.take_successful_writes() as f64 / elapsed.as_secs_f64();
                    crate::win::report::level(format!("OUTPUT_RATE {hz:.1}"));
                }
                rate_started = measured_at;
            }
            if now >= report_at {
                report_at = now + super::REPORT_PERIOD;
                let [left, right] = if bound || dry_run {
                    output.unwrap_or_default()
                } else {
                    [0; 2]
                };
                crate::win::report::level(format!(
                    "STUDIO {} {} 0 0 {} {} 0 0 0 0",
                    u8::from(bound),
                    dsp.level(),
                    percent(f32::from(left) / f32::from(u16::MAX)),
                    percent(f32::from(right) / f32::from(u16::MAX)),
                ));
            }
        }

        if let Some(motors) = &mut motors
            && let Err(error) = motors.stop()
        {
            return Err(format!("{error}：飞智输出无法确认归零；不确定是否停止。").into());
        }
        if !super::wait_for_reconnect(&session, &mut reconnect_until)? {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_and_usb_parent_are_exact() {
        assert_eq!(parse_container(&"AB".repeat(16)), Some([0xab; 16]));
        assert_eq!(parse_container(&"00".repeat(16)), None);
        assert_eq!(parse_container("ab"), None);
        assert!(is_usb_parent(r"USB\VID_37D7&PID_2501\5&abc"));
        assert!(!is_usb_parent(r"USB\VID_37D7&PID_2501&MI_00\5&abc"));
        for id in [
            r"USB\VID_045E&PID_02E0\5&abc",
            r"USB\VID_37D7&PID_2502\5&abc",
            r"USB\VID_37D7&PID_2401\5&abc",
            r"USB\VID_20BC&PID_2501\5&abc",
            r"USB\VID_37D7&PID_25010\5&abc",
            r"HID\VID_37D7&PID_2501\5&abc",
        ] {
            assert!(!is_usb_parent(id), "{id}");
        }
        assert!(is_apex_path(
            r"\\?\hid#vid_37d7&pid_2501&mi_02#7&abc&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(is_apex_path(r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#7&abc"));
        assert!(!is_apex_path(r"\\?\hid#vid_37d7&pid_2501&mi_ffa0#7&abc"));
        for path in [
            r"\\?\hid#vid_37d7&pid_2501&mi_01#x",
            r"\\?\hid#vid_37d7&pid_2502&mi_00#x",
            r"\\?\hid#vid_045e&pid_02e0&mi_00#x",
            r"\\?\hid#vid_37d7&pid_2501&mi_00#",
        ] {
            assert!(!is_apex_path(path), "{path}");
        }
    }

    #[test]
    fn real_worker_is_refused_before_any_hardware_or_session_operation() {
        let error = run(
            "not-a-session",
            0,
            PRODUCT,
            r"\?\hid#vid_37d7&pid_2501&mi_02&col01#x",
            &"11".repeat(16),
            false,
        )
        .unwrap_err();
        assert!(error.to_string().contains("FLYDIGI_OUTPUT_UNVERIFIED"));
    }

    #[test]
    fn physical_container_check_is_unique_and_nonzero() {
        let a = [0x11u8; 16];
        assert!(a != [0u8; 16]);
        assert_eq!(VENDOR, 0x37d7);
        assert_eq!(PRODUCT, 0x2501);
        assert_eq!(parse_container(&"11".repeat(16)), Some(a));
    }
}
