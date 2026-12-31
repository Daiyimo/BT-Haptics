// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! One-shot, explicitly confirmed Flydigi APEX 5 wired direct-vendor grip probe.
//!
//! Protocol facts were independently implemented from:
//! - OpenFlydigi `PROTOCOL.md` sections 2 and 7 at commit
//!   `94cb58e984a0718632a04d5b818b7b251edb47ca` (CC0-1.0): wired NewXInput
//!   framing `03 5A A5 <cmd> <len>`, info command `0x01`, grip command `0x12`,
//!   and the measured Apex 5 info/ACK examples.
//! - OpenFlydigi `flydigi/motion.py` at the same commit (MIT): command-1
//!   response fields (device type at raw index 6, connection at 7, main
//!   firmware at 16/17).
//! - SDL release-3.4.0 `SDL_hidapi_flydigi.c` (zlib): V2 haptic framing and
//!   the 16-bit-to-8-bit high-byte rumble conversion.
//!
//! No vendor binaries, proprietary APEXtoDS code, or vendor resources are
//! copied or embedded here. This module deliberately supports only the
//! bounded wired grip probe: typed info `0x01` and typed grip `0x12`.
//! Force-trigger `0x51`/`0x52`, raw enable/takeover, firmware/configuration
//! writes, and every other command are intentionally absent.

use super::{
    Result,
    flydigi_raw::{RawCommandFence, raw_cancel_requested},
    ipc::Handle,
};
use std::{
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Devices::{
        DeviceAndDriverInstallation::*,
        HumanInterfaceDevice::{
            HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS, HidD_FlushQueue,
            HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetPreparsedData, HidP_GetCaps,
            HidP_GetValueCaps, HidP_Input, HidP_Output, PHIDP_PREPARSED_DATA,
        },
        Properties::{
            DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID,
            DEVPROP_TYPE_STRING, DEVPROPTYPE,
        },
    },
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
    Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, WriteFile},
    System::{
        Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Threading::{CreateEventW, CreateMutexW, ReleaseMutex, ResetEvent, WaitForSingleObject},
    },
};
use windows::core::{BOOL, PCWSTR, w};

const VENDOR: u16 = 0x37d7;
const PRODUCT: u16 = 0x2501;
const HID_CLASS_GUID: &str = "#{4d1e55b2-f16f-11cf-88cb-001111000030}";
const HID_PATH_PREFIX: &str = r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#";
const WIRED_BUS_DESCRIPTION: &str = "Flydigi APEX5";
const RECEIVER_BUS_DESCRIPTION: &str = "Flydigi APEX5 Wireless";

#[cfg(any(test, feature = "receiver-runtime"))]
#[path = "receiver_grip.rs"]
pub(super) mod receiver_grip;

const REPORT_BYTES: usize = 32;
const REPORT_ID_OUT: u8 = 0x03;
const REPORT_ID_IN: u8 = 0x04;
const MAGIC1: u8 = 0x5a;
const MAGIC2: u8 = 0xa5;
const CMD_INFO: u8 = 0x01;
const CMD_GRIP: u8 = 0x12;
const GRIP_PAYLOAD_LEN: u8 = 6;
const INPUT_REPORT_ID: u8 = 0x04;
const OUTPUT_REPORT_ID: u8 = 0x03;

pub(super) const LOW_LEVEL: u8 = 26;
pub(super) const MAX_SESSION_LEVEL: u8 = 64;
pub(super) const PULSE: Duration = Duration::from_millis(200);
pub(super) const GAP: Duration = Duration::from_millis(100);
pub(super) const MIN_WRITE_GAP: Duration = Duration::from_millis(50);
#[allow(dead_code)]
pub(super) const MAX_HOLD: Duration = Duration::from_millis(200);
const WRITE_WAIT_MS: u32 = 100;
const CANCEL_GRACE_MS: u32 = 50;
const INFO_WAIT_MS: u32 = 500;
type Container = [u8; 16];

const MIN_FIRMWARE: [u8; 4] = [7, 0, 3, 1];
const MAX_INFO_FRAMES: usize = 256;
static PROBE_CANCELLED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn cancel_probe(event: u32) -> BOOL {
    let recognized = matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT);
    if recognized {
        PROBE_CANCELLED.store(true, Ordering::Release);
    }
    recognized.into()
}
struct CancelGuard;
impl CancelGuard {
    fn install() -> std::result::Result<Self, ProbeError> {
        PROBE_CANCELLED.store(false, Ordering::Release);
        unsafe { SetConsoleCtrlHandler(Some(cancel_probe), true) }
            .map_err(|e| error("FLYDIGI_GRIP_CANCEL_HANDLER", e.to_string()))?;
        Ok(Self)
    }
}
impl Drop for CancelGuard {
    fn drop(&mut self) {
        let _ = unsafe { SetConsoleCtrlHandler(Some(cancel_probe), false) };
    }
}
fn interruptible_sleep(duration: Duration) {
    let start = Instant::now();
    while !PROBE_CANCELLED.load(Ordering::Acquire) {
        let remaining = duration.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break;
        }
        thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProbeError {
    code: &'static str,
    detail: String,
}

impl ProbeError {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }

    #[allow(dead_code)]
    pub(super) fn code(&self) -> &'static str {
        self.code
    }
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.detail.is_empty() {
            write!(f, "{}", self.code)
        } else {
            write!(f, "{}: {}", self.code, self.detail)
        }
    }
}
impl std::error::Error for ProbeError {}

fn error(code: &'static str, detail: impl Into<String>) -> ProbeError {
    ProbeError::new(code, detail)
}

pub(super) fn session_error(code: &'static str, detail: impl Into<String>) -> ProbeError {
    error(code, detail)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct GripLevel {
    pub left: u8,
    pub right: u8,
}

impl GripLevel {
    pub const ZERO: Self = Self { left: 0, right: 0 };

    pub const fn new(left: u8, right: u8) -> Self {
        Self { left, right }
    }

    #[allow(dead_code)]
    pub const fn is_zero(self) -> bool {
        self.left == 0 && self.right == 0
    }
}

/// SDL's V2 conversion keeps the high byte of each 16-bit motor value. The
/// input is clamped before conversion so out-of-range callers cannot wrap.
#[allow(dead_code)]
pub(super) fn grip_dsp_level(value: i32) -> u8 {
    (value.clamp(0, u16::MAX as i32) as u16 >> 8) as u8
}

#[allow(dead_code)]
pub(super) fn grip_dsp_to_levels(left: u16, right: u16) -> GripLevel {
    GripLevel::new(
        grip_dsp_level(i32::from(left)),
        grip_dsp_level(i32::from(right)),
    )
}

pub(super) fn build_info_request() -> [u8; REPORT_BYTES] {
    let mut frame = [0u8; REPORT_BYTES];
    frame[0] = REPORT_ID_OUT;
    frame[1] = MAGIC1;
    frame[2] = MAGIC2;
    frame[3] = CMD_INFO;
    // OpenFlydigi motion.request_info builds the legacy info request with
    // payload length 2 and Crc(3, 5) = 0x01 + 0x02 = 0x03. The grip command
    // below is the measured raw-length/no-checksum V2 haptic form.
    frame[4] = 2;
    frame[5] = frame[3] + frame[4];
    frame
}

pub(super) fn build_grip_frame(level: GripLevel) -> [u8; REPORT_BYTES] {
    let mut frame = [0u8; REPORT_BYTES];
    frame[0] = REPORT_ID_OUT;
    frame[1] = MAGIC1;
    frame[2] = MAGIC2;
    frame[3] = CMD_GRIP;
    frame[4] = GRIP_PAYLOAD_LEN;
    frame[5] = level.left;
    frame[6] = level.right;
    frame
}

pub(super) fn build_raw_transport_query() -> [u8; REPORT_BYTES] {
    let mut frame = [0u8; REPORT_BYTES];
    frame[0] = REPORT_ID_OUT;
    frame[1] = MAGIC1;
    frame[2] = MAGIC2;
    frame[3] = 0x10;
    frame[4] = 2;
    frame[5] = 0x10 + 2;
    frame
}

pub(super) fn build_raw_transport_set(raw: bool) -> [u8; REPORT_BYTES] {
    let mut frame = [0u8; REPORT_BYTES];
    frame[0] = REPORT_ID_OUT;
    frame[1] = MAGIC1;
    frame[2] = MAGIC2;
    frame[3] = 0x11;
    frame[4] = 7;
    frame[5] = 0xff;
    frame[6] = u8::from(raw);
    frame[7] = 0xff;
    frame[8] = 0xff;
    frame[9] = 0xff;
    frame[10] = frame[3..10]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    frame
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DeviceInfo {
    pub device_type: u8,
    pub model: &'static str,
    pub firmware: [u8; 4],
}

impl DeviceInfo {
    pub(super) fn firmware_text(self) -> String {
        format!(
            "{}.{}.{}.{}",
            self.firmware[0], self.firmware[1], self.firmware[2], self.firmware[3]
        )
    }
}

fn apex5_model(device_type: u8) -> Option<&'static str> {
    match device_type {
        128 => Some("Apex 5"),
        129 => Some("Apex 5 EVA"),
        133 => Some("Apex 5 Wuchang"),
        134 => Some("Apex 5 Castorice"),
        135 => Some("Apex 5 Skirk - Void Star"),
        136 => Some("Apex 5 Dragon Ball Z"),
        _ => None,
    }
}

/// Strict single-frame command-1 reply: report 0x04, magic 5A A5, command 0x01,
/// fixed single-frame header, an allowed Apex 5 SKU, wired connection (1), and
/// a supported non-zero main firmware (major 7). Unknown SKUs, dongle replies,
/// malformed headers, and unsupported firmware are rejected without probing.
pub(super) fn parse_info(
    frame: &[u8; REPORT_BYTES],
) -> std::result::Result<DeviceInfo, ProbeError> {
    if frame[0] != REPORT_ID_IN
        || frame[1] != MAGIC1
        || frame[2] != MAGIC2
        || frame[3] != CMD_INFO
        || frame[4] != 1
        || frame[5] != 0
    {
        return Err(error(
            "FLYDIGI_GRIP_INFO_INVALID",
            "not a single-frame command-1 report 04/5A/A5 response",
        ));
    }
    let device_type = frame[6];
    let model = apex5_model(device_type).ok_or_else(|| {
        error(
            "FLYDIGI_GRIP_INFO_MODEL",
            "unknown or unsupported device type",
        )
    })?;
    if frame[7] != 1 {
        return Err(error(
            "FLYDIGI_GRIP_INFO_CONNECTION",
            "only wired Apex 5 (connection type 1) is supported",
        ));
    }
    let firmware = [
        frame[16] >> 4,
        frame[16] & 0x0f,
        frame[17] >> 4,
        frame[17] & 0x0f,
    ];
    if firmware[0] != MIN_FIRMWARE[0]
        || firmware.iter().any(|&digit| digit > 9)
        || firmware < MIN_FIRMWARE
    {
        return Err(error(
            "FLYDIGI_GRIP_INFO_FIRMWARE",
            format!(
                "unverified main firmware {}.{}.{}.{}; probe requires legacy 7.0.3.1+ within major 7",
                firmware[0], firmware[1], firmware[2], firmware[3]
            ),
        ));
    }
    Ok(DeviceInfo {
        device_type,
        model,
        firmware,
    })
}

// Public Windows HID parser proves the actual collection caps; there is no
// HidD_GetReportDescriptor export on Windows. The observed APEX5 COL01 has
// exactly one 31-byte value cap per direction, with numbered reports 04/03.
fn valid_top_caps(caps: &HIDP_CAPS) -> bool {
    caps.Usage == 1
        && caps.UsagePage == 0xffa0
        && caps.InputReportByteLength == 32
        && caps.OutputReportByteLength == 32
        && caps.FeatureReportByteLength == 0
        && caps.NumberInputButtonCaps == 0
        && caps.NumberInputValueCaps == 1
        && caps.NumberOutputButtonCaps == 0
        && caps.NumberOutputValueCaps == 1
        && caps.NumberFeatureButtonCaps == 0
        && caps.NumberFeatureValueCaps == 0
}
fn valid_value_cap(cap: &HIDP_VALUE_CAPS, report_id: u8) -> bool {
    cap.ReportID == report_id
        && cap.UsagePage == 0xffa0
        && cap.BitField == 2
        && cap.BitSize == 8
        && cap.ReportCount == 31
        && !cap.IsRange
        && !cap.IsAlias
        && cap.LogicalMin == -128
        && cap.LogicalMax == 127
}
fn info_candidate(frame: &[u8; REPORT_BYTES]) -> bool {
    frame[..4] == [REPORT_ID_IN, MAGIC1, MAGIC2, CMD_INFO]
}

/// Pure output pacing for a future continuous session. There is no queue: one
/// latest desired value is retained, duplicate values are merged, zero replaces
/// a pending non-zero value, and writes never occur closer than MIN_WRITE_GAP.
#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub(super) struct GripPacer {
    last_sent: Option<(Instant, GripLevel)>,
    desired: Option<GripLevel>,
}

#[allow(dead_code)]
impl GripPacer {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn drive(&mut self, now: Instant, level: GripLevel) -> Option<GripLevel> {
        self.desired = Some(level);
        self.next(now)
    }

    pub(super) fn stop(&mut self, now: Instant) -> Option<GripLevel> {
        self.desired = Some(GripLevel::ZERO);
        self.next(now)
    }

    pub(super) fn next(&mut self, now: Instant) -> Option<GripLevel> {
        let desired = self.desired?;
        if let Some((at, last)) = self.last_sent {
            if last == desired {
                self.desired = None;
                return None;
            }
            if now.saturating_duration_since(at) < MIN_WRITE_GAP {
                return None;
            }
        }
        self.last_sent = Some((now, desired));
        self.desired = None;
        Some(desired)
    }

    pub(super) fn watchdog(&mut self, now: Instant) -> Option<GripLevel> {
        let (at, last) = self.last_sent?;
        if !last.is_zero() && now.saturating_duration_since(at) >= MAX_HOLD {
            self.desired = Some(GripLevel::ZERO);
            return self.next(now);
        }
        None
    }
}

pub(super) trait ProbeTransport {
    fn revalidate(&mut self) -> std::result::Result<(), ProbeError>;
    fn write(&mut self, frame: &[u8; REPORT_BYTES]) -> std::result::Result<(), ProbeError>;
    fn read(&mut self) -> std::result::Result<[u8; REPORT_BYTES], ProbeError>;
    fn emergency_zero(&mut self) -> std::result::Result<(), ProbeError>;
    fn cancelled(&mut self) -> bool {
        false
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ProbeReport {
    pub ok: bool,
    pub model: Option<&'static str>,
    pub firmware: Option<String>,
    pub info_written: bool,
    pub info_read: bool,
    pub pre_zero_written: bool,
    pub left_written: bool,
    pub left_zero_written: bool,
    pub right_written: bool,
    pub right_zero_written: bool,
    pub zero_write_success: bool,
    pub zero_ack_confirmed: bool,
    pub zero_uncertain: bool,
    pub output_may_have_occurred: bool,
    pub emergency_zero_attempted: bool,
    pub emergency_zero_written: bool,
    pub user_feel_verified: bool,
    pub failure: Option<ProbeError>,
    pub zero_failure: Option<ProbeError>,
}

fn finish_failure<T: ProbeTransport>(
    io: &mut T,
    mut report: ProbeReport,
    needs_zero: bool,
    failure: ProbeError,
) -> ProbeReport {
    report.ok = false;
    report.failure = Some(failure);
    if needs_zero {
        report.emergency_zero_attempted = true;
        match io.emergency_zero() {
            Ok(()) => {
                report.emergency_zero_written = true;
                report.zero_write_success = true;
                report.zero_uncertain = false;
            }
            Err(failure) => {
                report.emergency_zero_written = false;
                report.zero_write_success = false;
                report.zero_uncertain = true;
                report.zero_failure = Some(failure);
            }
        }
    }
    report.zero_ack_confirmed = false;
    report
}

fn cancelled<T: ProbeTransport>(
    io: &mut T,
    report: &ProbeReport,
    needs_zero: bool,
) -> Option<ProbeReport> {
    if io.cancelled() {
        let failure = error("FLYDIGI_GRIP_CANCELLED", "probe was cancelled");
        Some(finish_failure_from_ref(io, report, needs_zero, failure))
    } else {
        None
    }
}

fn finish_failure_from_ref<T: ProbeTransport>(
    io: &mut T,
    report: &ProbeReport,
    needs_zero: bool,
    failure: ProbeError,
) -> ProbeReport {
    finish_failure(io, report.clone(), needs_zero, failure)
}

/// The only probe sequence in this module. It sends typed info first, requires
/// a strictly parsed wired Apex 5 reply, then performs pre-zero, left low pulse
/// (26/255 for 200 ms), zero, >=100 ms gap, right low pulse, and final zero.
/// Any failure after a non-zero write attempt gets exactly one best-effort zero
/// on the same transport; there is no retry loop and no device rebinding.
pub(super) fn run_probe_sequence<T: ProbeTransport, S: FnMut(Duration)>(
    io: &mut T,
    mut sleep: S,
) -> ProbeReport {
    let mut report = ProbeReport::default();
    let mut needs_zero = false;

    if let Some(failure) = cancelled(io, &report, needs_zero) {
        return failure;
    }
    if let Err(failure) = io.revalidate() {
        return finish_failure(io, report, needs_zero, failure);
    }
    let info = build_info_request();
    if let Err(failure) = io.write(&info) {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.info_written = true;
    let reply = match io.read() {
        Ok(reply) => reply,
        Err(failure) => return finish_failure(io, report, needs_zero, failure),
    };
    report.info_read = true;
    let info = match parse_info(&reply) {
        Ok(info) => info,
        Err(failure) => return finish_failure(io, report, needs_zero, failure),
    };
    report.model = Some(info.model);
    report.firmware = Some(info.firmware_text());

    if let Some(failure) = cancelled(io, &report, needs_zero) {
        return failure;
    }
    if let Err(failure) = io.revalidate() {
        return finish_failure(io, report, needs_zero, failure);
    }
    if let Err(failure) = io.write(&build_grip_frame(GripLevel::ZERO)) {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.pre_zero_written = true;
    report.zero_write_success = true;
    sleep(MIN_WRITE_GAP);

    if let Some(failure) = cancelled(io, &report, needs_zero) {
        return failure;
    }
    if let Err(failure) = io.revalidate() {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.zero_write_success = false;
    report.output_may_have_occurred = true;
    needs_zero = true;
    if let Err(failure) = io.write(&build_grip_frame(GripLevel::new(LOW_LEVEL, 0))) {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.left_written = true;
    sleep(PULSE);

    if let Some(failure) = cancelled(io, &report, needs_zero) {
        return failure;
    }
    if let Err(failure) = io.revalidate() {
        return finish_failure(io, report, needs_zero, failure);
    }
    if let Err(failure) = io.write(&build_grip_frame(GripLevel::ZERO)) {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.left_zero_written = true;
    report.zero_write_success = true;
    needs_zero = false;
    sleep(GAP);

    if let Some(failure) = cancelled(io, &report, needs_zero) {
        return failure;
    }
    if let Err(failure) = io.revalidate() {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.zero_write_success = false;
    report.output_may_have_occurred = true;
    needs_zero = true;
    if let Err(failure) = io.write(&build_grip_frame(GripLevel::new(0, LOW_LEVEL))) {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.right_written = true;
    sleep(PULSE);

    if let Some(failure) = cancelled(io, &report, needs_zero) {
        return failure;
    }
    if let Err(failure) = io.revalidate() {
        return finish_failure(io, report, needs_zero, failure);
    }
    if let Err(failure) = io.write(&build_grip_frame(GripLevel::ZERO)) {
        return finish_failure(io, report, needs_zero, failure);
    }
    report.right_zero_written = true;
    report.zero_write_success = true;
    report.ok = true;
    report.zero_ack_confirmed = false;
    report.zero_uncertain = false;
    report.user_feel_verified = false;
    report
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(data: &[u16]) -> String {
    let end = data.iter().position(|c| *c == 0).unwrap_or(data.len());
    String::from_utf16_lossy(&data[..end])
}

fn valid_instance_tail(tail: &str) -> bool {
    !tail.is_empty()
        && tail
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\' | b'/'))
}

fn canonical_hid_instance(path: &str) -> Option<&str> {
    let lower = path.to_ascii_lowercase();
    let rest = lower.strip_prefix(HID_PATH_PREFIX)?;
    let tail = if let Some(stripped) = rest.strip_suffix(HID_CLASS_GUID) {
        stripped
    } else if rest.contains('#') {
        return None;
    } else {
        rest
    };
    if !valid_instance_tail(tail) {
        return None;
    }
    let instance = path.get(HID_PATH_PREFIX.len()..HID_PATH_PREFIX.len() + tail.len())?;
    valid_instance_tail(instance).then_some(instance)
}

pub(super) fn canonical_hid_pnp_id(path: &str) -> Option<String> {
    let instance = canonical_hid_instance(path)?;
    Some(format!(r"HID\VID_37D7&PID_2501&MI_02&COL01\{instance}"))
}

fn is_usb_parent(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    upper
        .strip_prefix(r"USB\VID_37D7&PID_2501\")
        .is_some_and(valid_instance_tail)
}

fn is_usb_mi02(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    upper
        .strip_prefix(r"USB\VID_37D7&PID_2501&MI_02\")
        .is_some_and(valid_instance_tail)
}

fn is_ffa0_pnp_id(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    upper
        .strip_prefix(r"HID\VID_37D7&PID_2501&MI_02&COL01\")
        .is_some_and(valid_instance_tail)
}

fn parse_container_hex(text: &str) -> Option<Container> {
    if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut container = [0u8; 16];
    for (i, byte) in container.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    (container != [0; 16]).then_some(container)
}

fn cm_property(
    node: u32,
    key: &windows::Win32::Foundation::DEVPROPKEY,
) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut kind = DEVPROPTYPE(0);
    let mut len = 0u32;
    let status = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, None, &mut len, 0) };
    if !matches!(status, CR_SUCCESS | CR_BUFFER_SMALL) || len == 0 || len > 65_536 {
        return None;
    }
    let mut data = vec![0u8; len as usize];
    let status = unsafe {
        CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(data.as_mut_ptr()), &mut len, 0)
    };
    (status == CR_SUCCESS && len as usize == data.len()).then_some((kind, data))
}

fn cm_device_id(node: u32) -> Option<String> {
    let mut len = 0u32;
    if unsafe { CM_Get_Device_ID_Size(&mut len, node, 0) } != CR_SUCCESS || len == 0 || len > 32_768
    {
        return None;
    }
    let mut data = vec![0u16; len as usize + 1];
    if unsafe { CM_Get_Device_IDW(node, &mut data, 0) } != CR_SUCCESS {
        return None;
    }
    Some(from_wide(&data))
}

fn cm_parent_id(node: u32) -> Option<String> {
    let mut parent = 0u32;
    if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
        return None;
    }
    cm_device_id(parent)
}

fn cm_list_ids(filter: PCWSTR) -> std::result::Result<Vec<String>, ProbeError> {
    let mut len = 0u32;
    let status = unsafe { CM_Get_Device_ID_List_SizeW(&mut len, filter, 0x101) };
    if status != CR_SUCCESS || len == 0 || len > 1_048_576 {
        return Err(error(
            "FLYDIGI_GRIP_ENUMERATION",
            "Configuration Manager device list is unavailable",
        ));
    }
    let mut data = vec![0u16; len as usize];
    let status = unsafe { CM_Get_Device_ID_ListW(filter, &mut data, 0x101) };
    if status != CR_SUCCESS {
        return Err(error(
            "FLYDIGI_GRIP_ENUMERATION",
            "Configuration Manager device list changed",
        ));
    }
    Ok(data
        .split(|c| *c == 0)
        .filter(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PnpNode {
    id: String,
    container: Option<Container>,
    present: bool,
    started: bool,
    parent: Option<String>,
    bus_description: Option<String>,
}

fn pnp_node(id: &str) -> Option<PnpNode> {
    let instance = wide(id);
    let mut node = 0u32;
    if unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            PCWSTR(instance.as_ptr()),
            CM_LOCATE_DEVNODE_NORMAL,
        )
    } != CR_SUCCESS
    {
        return None;
    }
    let mut status = CM_DEVNODE_STATUS_FLAGS(0);
    let mut problem = CM_PROB(0);
    if unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) } != CR_SUCCESS {
        return None;
    }
    let actual = cm_device_id(node)?;
    let container = cm_property(node, &DEVPKEY_Device_ContainerId)
        .filter(|(kind, data)| *kind == DEVPROP_TYPE_GUID && data.len() == 16)
        .and_then(|(_, data)| data.try_into().ok())
        .filter(|container| *container != [0u8; 16]);
    let bus_description = cm_property(node, &DEVPKEY_Device_BusReportedDeviceDesc)
        .filter(|(kind, data)| {
            *kind == DEVPROP_TYPE_STRING && data.len() >= 2 && data.len() % 2 == 0
        })
        .map(|(_, data)| {
            let units = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect::<Vec<_>>();
            from_wide(&units)
        });
    Some(PnpNode {
        id: actual,
        container,
        present: true,
        started: status.0 & DN_STARTED.0 != 0 && problem.0 == 0,
        parent: cm_parent_id(node),
        bus_description,
    })
}

#[allow(clippy::too_many_arguments)]
fn validate_chain(
    hid: &PnpNode,
    mi02: &PnpNode,
    usb: &PnpNode,
    expected_container: &Container,
    expected_hid: &str,
    expected_mi02: &str,
    expected_usb: &str,
    usb_parent_count: usize,
    ffa0_count: usize,
) -> std::result::Result<(), ProbeError> {
    validate_chain_bus(
        hid,
        mi02,
        usb,
        expected_container,
        expected_hid,
        expected_mi02,
        expected_usb,
        usb_parent_count,
        ffa0_count,
        WIRED_BUS_DESCRIPTION,
    )
}

#[allow(clippy::too_many_arguments)]
fn validate_chain_bus(
    hid: &PnpNode,
    mi02: &PnpNode,
    usb: &PnpNode,
    expected_container: &Container,
    expected_hid: &str,
    expected_mi02: &str,
    expected_usb: &str,
    usb_parent_count: usize,
    ffa0_count: usize,
    expected_bus: &str,
) -> std::result::Result<(), ProbeError> {
    if usb_parent_count != 1 || ffa0_count != 1 {
        return Err(error(
            "FLYDIGI_GRIP_AMBIGUOUS",
            "same-model USB parent or FFA0 collection is not unique",
        ));
    }
    if !hid.id.eq_ignore_ascii_case(expected_hid)
        || !is_ffa0_pnp_id(&hid.id)
        || !mi02.id.eq_ignore_ascii_case(expected_mi02)
        || !is_usb_mi02(&mi02.id)
        || !usb.id.eq_ignore_ascii_case(expected_usb)
        || !is_usb_parent(&usb.id)
        || hid.parent.as_deref() != Some(expected_mi02)
        || mi02.parent.as_deref() != Some(expected_usb)
    {
        return Err(error(
            "FLYDIGI_GRIP_IDENTITY",
            "HID/FFA0 -> USB MI_02 -> USB composite parent chain is not exact",
        ));
    }
    if !hid.present
        || !hid.started
        || !mi02.present
        || !mi02.started
        || !usb.present
        || !usb.started
    {
        return Err(error(
            "FLYDIGI_GRIP_NOT_READY",
            "HID, USB MI_02, or composite parent is not present/started",
        ));
    }
    if hid.container != Some(*expected_container)
        || mi02.container != Some(*expected_container)
        || usb.container != Some(*expected_container)
    {
        return Err(error(
            "FLYDIGI_GRIP_CONTAINER",
            "HID, USB MI_02, and composite parent do not share the expected nonzero container",
        ));
    }
    if usb.bus_description.as_deref().map(str::trim) != Some(expected_bus) {
        return Err(error(
            "FLYDIGI_GRIP_BUS",
            format!("composite BusReportedDeviceDesc is not exactly {expected_bus}"),
        ));
    }
    Ok(())
}

fn validate_cm_target(
    path: &str,
    expected_container: &Container,
) -> std::result::Result<(), ProbeError> {
    validate_cm_target_bus(path, expected_container, WIRED_BUS_DESCRIPTION)
}

fn validate_cm_target_bus(
    path: &str,
    expected_container: &Container,
    expected_bus: &str,
) -> std::result::Result<(), ProbeError> {
    let hid_id = canonical_hid_pnp_id(path).ok_or_else(|| {
        error(
            "FLYDIGI_GRIP_PATH",
            "path is not the canonical 37D7:2501 MI_02&COL01 HID interface",
        )
    })?;
    let hid = pnp_node(&hid_id).ok_or_else(|| {
        error(
            "FLYDIGI_GRIP_NODE",
            "HID FFA0 collection is not present in Configuration Manager",
        )
    })?;
    let mi02_id = hid.parent.clone().ok_or_else(|| {
        error(
            "FLYDIGI_GRIP_NODE",
            "HID collection has no USB MI_02 parent",
        )
    })?;
    if !is_usb_mi02(&mi02_id) {
        return Err(error(
            "FLYDIGI_GRIP_IDENTITY",
            "HID parent is not the exact USB MI_02 node",
        ));
    }
    let mi02 = pnp_node(&mi02_id)
        .ok_or_else(|| error("FLYDIGI_GRIP_NODE", "USB MI_02 node is not present"))?;
    let usb_id = mi02
        .parent
        .clone()
        .ok_or_else(|| error("FLYDIGI_GRIP_NODE", "USB MI_02 has no composite parent"))?;
    if !is_usb_parent(&usb_id) {
        return Err(error(
            "FLYDIGI_GRIP_IDENTITY",
            "USB MI_02 parent is not the exact 37D7:2501 composite",
        ));
    }
    let usb = pnp_node(&usb_id)
        .ok_or_else(|| error("FLYDIGI_GRIP_NODE", "USB composite parent is not present"))?;
    let usb_parents = cm_list_ids(w!("USB"))?
        .into_iter()
        .filter(|id| is_usb_parent(id))
        .collect::<Vec<_>>();
    if usb_parents.len() != 1 || !usb_parents[0].eq_ignore_ascii_case(&usb_id) {
        return Err(error(
            "FLYDIGI_GRIP_AMBIGUOUS",
            "same-model USB composite parent is missing or not unique",
        ));
    }
    let ffa0 = cm_list_ids(w!("HID"))?
        .into_iter()
        .filter(|id| is_ffa0_pnp_id(id))
        .collect::<Vec<_>>();
    if ffa0.len() != 1 || !ffa0[0].eq_ignore_ascii_case(&hid_id) {
        return Err(error(
            "FLYDIGI_GRIP_AMBIGUOUS",
            "FFA0 collection is missing or not unique",
        ));
    }
    if expected_bus == WIRED_BUS_DESCRIPTION {
        validate_chain(
            &hid,
            &mi02,
            &usb,
            expected_container,
            &hid_id,
            &mi02_id,
            &usb_id,
            1,
            1,
        )
    } else {
        if expected_bus != RECEIVER_BUS_DESCRIPTION {
            return Err(error("FLYDIGI_GRIP_BUS", "unrecognized transport"));
        }
        validate_chain_bus(
            &hid,
            &mi02,
            &usb,
            expected_container,
            &hid_id,
            &mi02_id,
            &usb_id,
            1,
            1,
            expected_bus,
        )
    }
}

fn validate_handle(file: &File) -> std::result::Result<(), ProbeError> {
    let handle = HANDLE(file.as_raw_handle());
    let mut attributes = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    if !unsafe { HidD_GetAttributes(handle, &mut attributes) }
        || attributes.VendorID != VENDOR
        || attributes.ProductID != PRODUCT
    {
        return Err(error(
            "FLYDIGI_GRIP_HID_IDENTITY",
            "HID attributes are not exactly 37D7:2501",
        ));
    }
    let mut preparsed = PHIDP_PREPARSED_DATA::default();
    if !unsafe { HidD_GetPreparsedData(handle, &mut preparsed) } {
        return Err(error(
            "FLYDIGI_GRIP_HID_CAPS",
            "HidD_GetPreparsedData failed",
        ));
    }
    let result = (|| {
        let mut caps = HIDP_CAPS::default();
        if unsafe { HidP_GetCaps(preparsed, &mut caps) } != HIDP_STATUS_SUCCESS
            || !valid_top_caps(&caps)
        {
            return Err(error(
                "FLYDIGI_GRIP_HID_CAPS",
                "HID caps are not the exact FFA0:0001, 32/32/0 APEX5 collection",
            ));
        }
        for (kind, report_id) in [
            (HidP_Input, INPUT_REPORT_ID),
            (HidP_Output, OUTPUT_REPORT_ID),
        ] {
            let mut value = HIDP_VALUE_CAPS::default();
            let mut count = 1u16;
            if unsafe { HidP_GetValueCaps(kind, &mut value, &mut count, preparsed) }
                != HIDP_STATUS_SUCCESS
                || count != 1
                || !valid_value_cap(&value, report_id)
            {
                return Err(error(
                    "FLYDIGI_GRIP_HID_DESCRIPTOR",
                    "HID value caps do not prove report 04 input and 03 output with 31 signed 8-bit data values",
                ));
            }
        }
        Ok(())
    })();
    let _ = unsafe { HidD_FreePreparsedData(preparsed) };
    result
}

struct Transfer {
    event: Handle,
    overlapped: OVERLAPPED,
    buffer: [u8; REPORT_BYTES],
}

struct OverlappedIo {
    transfer: Option<Box<Transfer>>,
}

fn is_win32(error: &windows::core::Error, code: windows::Win32::Foundation::WIN32_ERROR) -> bool {
    error.code().0 as u32 == (0x8007_0000 | code.0)
}

fn completion(handle: HANDLE, ov: *const OVERLAPPED) -> Option<windows::core::Result<u32>> {
    let mut bytes = 0u32;
    match unsafe { GetOverlappedResult(handle, ov, &mut bytes, false) } {
        Err(e)
            if is_win32(&e, windows::Win32::Foundation::ERROR_IO_INCOMPLETE)
                || is_win32(&e, windows::Win32::Foundation::ERROR_IO_PENDING) =>
        {
            None
        }
        result => Some(result.map(|_| bytes)),
    }
}

fn io_error(code: &'static str, detail: impl Into<String>) -> ProbeError {
    error(code, detail)
}

enum RawWriteGuard<'a> {
    Query {
        deadline: Instant,
        restoring: bool,
        fence: &'a mut RawCommandFence,
    },
    Set {
        restoring: bool,
        fence: &'a mut RawCommandFence,
    },
}

impl RawWriteGuard<'_> {
    fn before_write(
        self,
        now: Instant,
        wait_ms: u32,
        cancelled: bool,
    ) -> std::result::Result<Option<Instant>, ProbeError> {
        let restoring = match &self {
            Self::Query { restoring, .. } | Self::Set { restoring, .. } => *restoring,
        };
        if cancelled && !restoring {
            return Err(io_error(
                "FLYDIGI_RAW_CANCELLED",
                "raw operation cancelled before WriteFile",
            ));
        }
        match self {
            Self::Query {
                deadline, fence, ..
            } => {
                if raw_query_write_wait(deadline, now, wait_ms) == 0 {
                    return Err(io_error(
                        "FLYDIGI_RAW_TRANSPORT_TIMEOUT",
                        "raw query deadline before WriteFile",
                    ));
                }
                fence.submit_query()?;
                Ok(Some(deadline))
            }
            Self::Set { fence, .. } => {
                fence.submit_set(now)?;
                Ok(None)
            }
        }
    }
}

// Floor the remaining budget: never start a new query if its minimum
// millisecond wait is already outside the deadline.
fn raw_query_write_wait(deadline: Instant, now: Instant, maximum: u32) -> u32 {
    deadline
        .saturating_duration_since(now)
        .as_millis()
        .min(u128::from(maximum)) as u32
}

impl OverlappedIo {
    fn new() -> std::result::Result<Self, ProbeError> {
        let event = unsafe { CreateEventW(None, true, false, None) }
            .map_err(|e| io_error("FLYDIGI_GRIP_IO_EVENT", e.to_string()))?;
        Ok(Self {
            transfer: Some(Box::new(Transfer {
                event: Handle(event),
                overlapped: OVERLAPPED::default(),
                buffer: [0u8; REPORT_BYTES],
            })),
        })
    }

    fn write(
        &mut self,
        handle: HANDLE,
        report: &[u8; REPORT_BYTES],
        wait_ms: u32,
        grace_ms: u32,
    ) -> std::result::Result<(), ProbeError> {
        self.write_with_raw_guard(handle, report, wait_ms, grace_ms, None)
    }
    fn write_with_raw_guard(
        &mut self,
        handle: HANDLE,
        report: &[u8; REPORT_BYTES],
        wait_ms: u32,
        grace_ms: u32,
        raw_guard: Option<RawWriteGuard<'_>>,
    ) -> std::result::Result<(), ProbeError> {
        let Some(transfer) = self.transfer.as_mut() else {
            return Err(io_error(
                "FLYDIGI_GRIP_IO_POISONED",
                "previous overlapped cancellation was not confirmed",
            ));
        };
        let event = transfer.event.0;
        unsafe { ResetEvent(event) }
            .map_err(|e| io_error("FLYDIGI_GRIP_IO_RESET", e.to_string()))?;
        transfer.buffer = *report;
        transfer.overlapped = OVERLAPPED {
            hEvent: event,
            ..OVERLAPPED::default()
        };
        let ov = &raw mut transfer.overlapped;
        // Only raw commands opt in. Check after validation and transfer
        // preparation, immediately before an actual WriteFile can occur.
        let query_deadline = match raw_guard {
            Some(guard) => guard.before_write(Instant::now(), wait_ms, raw_cancel_requested())?,
            None => None,
        };
        let submitted = unsafe { WriteFile(handle, Some(&transfer.buffer), None, Some(ov)) };
        if let Err(e) = submitted {
            if !is_win32(&e, windows::Win32::Foundation::ERROR_IO_PENDING) {
                return Err(io_error("FLYDIGI_GRIP_IO_WRITE", e.to_string()));
            }
        } else if let Some(result) = completion(handle, ov) {
            let bytes = result.map_err(|e| io_error("FLYDIGI_GRIP_IO_WRITE", e.to_string()))?;
            return exact_write(bytes);
        }
        let wait_ms = query_deadline.map_or(wait_ms, |deadline| {
            raw_query_write_wait(deadline, Instant::now(), wait_ms)
        });
        if unsafe { WaitForSingleObject(event, wait_ms) } == WAIT_OBJECT_0
            && let Some(result) = completion(handle, ov)
        {
            let bytes = result.map_err(|e| io_error("FLYDIGI_GRIP_IO_WRITE", e.to_string()))?;
            return exact_write(bytes);
        }
        let _ = unsafe { CancelIoEx(handle, Some(ov)) };
        if completion(handle, ov).is_none() {
            let _ = unsafe { WaitForSingleObject(event, grace_ms) };
            if completion(handle, ov).is_none() {
                // Keep the single pending buffer/event/OVERLAPPED alive until
                // process exit. No subsequent write, including zero, is safe.
                let pending = self.transfer.take();
                std::mem::forget(pending);
                return Err(io_error(
                    "FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED",
                    "write cancellation was not confirmed; I/O poisoned",
                ));
            }
        }
        Err(io_error(
            "FLYDIGI_GRIP_IO_TIMEOUT",
            "write did not complete within the bounded wait",
        ))
    }

    fn read(
        &mut self,
        handle: HANDLE,
        wait_ms: u32,
        grace_ms: u32,
    ) -> std::result::Result<[u8; REPORT_BYTES], ProbeError> {
        self.read_len::<REPORT_BYTES>(handle, wait_ms, grace_ms)
    }

    fn read_len<const N: usize>(
        &mut self,
        handle: HANDLE,
        wait_ms: u32,
        grace_ms: u32,
    ) -> std::result::Result<[u8; N], ProbeError> {
        assert!(N <= REPORT_BYTES && N > 0);
        let Some(transfer) = self.transfer.as_mut() else {
            return Err(io_error(
                "FLYDIGI_GRIP_IO_POISONED",
                "previous overlapped cancellation was not confirmed",
            ));
        };
        let event = transfer.event.0;
        unsafe { ResetEvent(event) }
            .map_err(|e| io_error("FLYDIGI_GRIP_IO_RESET", e.to_string()))?;
        transfer.buffer = [0u8; REPORT_BYTES];
        transfer.overlapped = OVERLAPPED {
            hEvent: event,
            ..OVERLAPPED::default()
        };
        let ov = &raw mut transfer.overlapped;
        let submitted =
            unsafe { ReadFile(handle, Some(&mut transfer.buffer[..N]), None, Some(ov)) };
        if let Err(e) = submitted {
            if !is_win32(&e, windows::Win32::Foundation::ERROR_IO_PENDING) {
                return Err(io_error("FLYDIGI_GRIP_IO_READ", e.to_string()));
            }
        } else if let Some(result) = completion(handle, ov) {
            let bytes = result.map_err(|e| io_error("FLYDIGI_GRIP_IO_READ", e.to_string()))?;
            return exact_read_len::<N>(bytes, &transfer.buffer);
        }
        if unsafe { WaitForSingleObject(event, wait_ms) } == WAIT_OBJECT_0
            && let Some(result) = completion(handle, ov)
        {
            let bytes = result.map_err(|e| io_error("FLYDIGI_GRIP_IO_READ", e.to_string()))?;
            return exact_read_len::<N>(bytes, &transfer.buffer);
        }
        let _ = unsafe { CancelIoEx(handle, Some(ov)) };
        if completion(handle, ov).is_none() {
            let _ = unsafe { WaitForSingleObject(event, grace_ms) };
            if completion(handle, ov).is_none() {
                let pending = self.transfer.take();
                std::mem::forget(pending);
                return Err(io_error(
                    "FLYDIGI_GRIP_IO_CANCEL_UNCONFIRMED",
                    "read cancellation was not confirmed; I/O poisoned",
                ));
            }
        }
        Err(io_error(
            "FLYDIGI_GRIP_IO_TIMEOUT",
            "HID read did not complete within the bounded wait",
        ))
    }
}

fn exact_write(bytes: u32) -> std::result::Result<(), ProbeError> {
    if bytes == REPORT_BYTES as u32 {
        Ok(())
    } else {
        Err(io_error(
            "FLYDIGI_GRIP_IO_SHORT_WRITE",
            "short HID report write",
        ))
    }
}

fn exact_read_len<const N: usize>(
    bytes: u32,
    buffer: &[u8; REPORT_BYTES],
) -> std::result::Result<[u8; N], ProbeError> {
    if bytes == N as u32 {
        Ok(buffer[..N].try_into().expect("bounded read width"))
    } else {
        Err(io_error(
            "FLYDIGI_GRIP_IO_SHORT_READ",
            "short HID report read",
        ))
    }
}

struct ProbeLock {
    handle: Handle,
}

impl ProbeLock {
    fn acquire() -> std::result::Result<Self, ProbeError> {
        let handle =
            unsafe { CreateMutexW(None, true, w!(r"Local\BT-Haptics.FlydigiGripProbe.v1")) }
                .map_err(|e| io_error("FLYDIGI_GRIP_LOCK", e.to_string()))?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            return Err(error(
                "FLYDIGI_GRIP_LOCK_BUSY",
                "another Flydigi grip probe or dedicated owner is active; no write attempted",
            ));
        }
        Ok(Self {
            handle: Handle(handle),
        })
    }
}

impl Drop for ProbeLock {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.handle.0) };
    }
}

struct Win32Probe {
    file: File,
    io: OverlappedIo,
    path: String,
    container: Container,
}

/// Reusable exclusive owner for a future continuous grip session. It holds the
/// original handle and the same cross-process probe/session lock; it never
/// reopens a path, never uses XInput, and exposes only typed info/grip writes.
pub(super) struct DirectHidOwner {
    file: File,
    io: OverlappedIo,
    path: String,
    container: Container,
    _lock: ProbeLock,
    info_verified: bool,
    raw_info_verified: bool,
    raw_fence: RawCommandFence,
}

impl DirectHidOwner {
    pub(super) fn acquire(
        path: &str,
        container_hex: &str,
    ) -> std::result::Result<Self, ProbeError> {
        let container = parse_container_hex(container_hex).ok_or_else(|| {
            error(
                "FLYDIGI_GRIP_CONTAINER",
                "container must be 32 hex characters and nonzero",
            )
        })?;
        let _ = canonical_hid_pnp_id(path).ok_or_else(|| {
            error(
                "FLYDIGI_GRIP_PATH",
                "path must be the exact 37D7:2501 MI_02&COL01 HID interface",
            )
        })?;
        let lock = ProbeLock::acquire()?;
        validate_cm_target(path, &container)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OVERLAPPED.0)
            .open(path)
            .map_err(|e| {
                error(
                    "FLYDIGI_GRIP_OPEN",
                    format!(
                        "cannot open the HID interface exclusively ({e}); exit old BT-Haptics, Flydigi Space Station, Steam, or other owners first; no forced takeover"
                    ),
                )
            })?;
        let io = OverlappedIo::new()?;
        validate_handle(&file)?;
        Ok(Self {
            file,
            io,
            path: path.to_owned(),
            container,
            _lock: lock,
            info_verified: false,
            raw_info_verified: false,
            raw_fence: RawCommandFence::default(),
        })
    }

    pub(super) fn revalidate(&self) -> std::result::Result<(), ProbeError> {
        validate_cm_target(&self.path, &self.container)?;
        validate_handle(&self.file)
    }

    /// Verify the original owner and complete one strictly parsed typed info
    /// exchange. No 0x12 frame is sent here.
    pub(super) fn verify_info(&mut self) -> std::result::Result<DeviceInfo, ProbeError> {
        self.info_verified = false;
        self.raw_info_verified = false;
        self.revalidate()?;
        let handle = HANDLE(self.file.as_raw_handle());
        if !unsafe { HidD_FlushQueue(handle) } {
            return Err(error(
                "FLYDIGI_GRIP_INFO_QUEUE",
                "could not clear preexisting report queue",
            ));
        }
        self.io.write(
            handle,
            &build_info_request(),
            WRITE_WAIT_MS,
            CANCEL_GRACE_MS,
        )?;
        let begun = Instant::now();
        for _ in 0..MAX_INFO_FRAMES {
            let left =
                Duration::from_millis(u64::from(INFO_WAIT_MS)).saturating_sub(begun.elapsed());
            if left.is_zero() {
                break;
            }
            let frame = self.io.read(
                handle,
                left.as_millis().max(1).min(u128::from(INFO_WAIT_MS)) as u32,
                CANCEL_GRACE_MS,
            )?;
            if info_candidate(&frame) {
                let info = parse_info(&frame)?;
                self.info_verified = true;
                self.raw_info_verified = info.device_type == 128 && info.firmware == [7, 0, 4, 5];
                return Ok(info);
            }
        }
        Err(error(
            "FLYDIGI_GRIP_INFO_TIMEOUT",
            "no matching fresh info within bounded time/frame count; no grip write sent",
        ))
    }

    /// Typed 0x12 grip write only, with the formal-session 64/255 hard cap.
    pub(super) fn write_grip(&mut self, level: GripLevel) -> std::result::Result<(), ProbeError> {
        if !level.is_zero() {
            return Err(error(
                "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                "non-zero requires final authorized owner write",
            ));
        }
        self.write_grip_authorized(level, &mut || true)
    }

    /// Final non-zero authorization hook. The callback is invoked only after
    /// this owner's last identity revalidation and immediately before the
    /// potentially blocking 0x12 WriteFile. Zero recovery never depends on it.
    pub(super) fn write_grip_authorized(
        &mut self,
        level: GripLevel,
        authorize: &mut dyn FnMut() -> bool,
    ) -> std::result::Result<(), ProbeError> {
        if !self.info_verified {
            return Err(error(
                "FLYDIGI_GRIP_SESSION_INFO",
                "strict INFO not verified on this owner",
            ));
        }
        self.revalidate().map_err(|failure| {
            error(
                "FLYDIGI_GRIP_IDENTITY_PREREJECT",
                format!("identity denied before any 0x12 write: {failure}"),
            )
        })?;
        if level.left > MAX_SESSION_LEVEL || level.right > MAX_SESSION_LEVEL {
            return Err(error(
                "FLYDIGI_GRIP_SESSION_LEVEL",
                "formal session grip level exceeds the 64/255 hard cap",
            ));
        }
        if !level.is_zero() && !authorize() {
            return Err(error(
                "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                "final owner/host authorization was revoked before non-zero write",
            ));
        }
        self.io.write(
            HANDLE(self.file.as_raw_handle()),
            &build_grip_frame(level),
            WRITE_WAIT_MS,
            CANCEL_GRACE_MS,
        )
    }

    /// Emergency zero on the already-owned original handle. It never reopens
    /// or selects another path, and never sends an info/other command.
    pub(super) fn emergency_zero(&mut self) -> std::result::Result<(), ProbeError> {
        if !self.info_verified {
            return Err(error(
                "FLYDIGI_GRIP_SESSION_INFO",
                "strict INFO not verified on this owner",
            ));
        }
        validate_handle(&self.file)?;
        self.io.write(
            HANDLE(self.file.as_raw_handle()),
            &build_grip_frame(GripLevel::ZERO),
            WRITE_WAIT_MS,
            CANCEL_GRACE_MS,
        )
    }

    fn require_raw_owner(&self, restoring: bool) -> std::result::Result<(), ProbeError> {
        if !self.raw_info_verified {
            return Err(error(
                "FLYDIGI_RAW_INFO_MODEL",
                "exact raw INFO was not verified on this owner",
            ));
        }
        if restoring {
            // A second device or stale enumeration must not redirect cleanup.
            // Only the original exclusive handle with exact descriptor may be
            // used; never reopen. A disconnected handle correctly fails.
            validate_handle(&self.file)
        } else {
            self.revalidate()
        }
    }

    pub(super) fn raw_command_fence(&mut self) -> &mut RawCommandFence {
        &mut self.raw_fence
    }
    pub(super) fn write_raw_transport_query(
        &mut self,
        restoring: bool,
        deadline: Instant,
    ) -> std::result::Result<(), ProbeError> {
        self.require_raw_owner(restoring)?;
        self.io.write_with_raw_guard(
            HANDLE(self.file.as_raw_handle()),
            &build_raw_transport_query(),
            WRITE_WAIT_MS,
            CANCEL_GRACE_MS,
            Some(RawWriteGuard::Query {
                deadline,
                restoring,
                fence: &mut self.raw_fence,
            }),
        )
    }

    pub(super) fn flush_input_queue(&mut self) -> std::result::Result<(), ProbeError> {
        self.require_raw_owner(true)?;
        if !unsafe { HidD_FlushQueue(HANDLE(self.file.as_raw_handle())) } {
            return Err(error(
                "FLYDIGI_RAW_QUEUE",
                "could not clear preexisting report queue on the original handle",
            ));
        }
        Ok(())
    }

    pub(super) fn write_raw_transport_set(
        &mut self,
        raw: bool,
        restoring: bool,
    ) -> std::result::Result<(), ProbeError> {
        self.raw_fence.prepare_set()?;
        let result = (|| {
            self.require_raw_owner(restoring)?;
            if restoring && raw {
                return Err(error(
                    "FLYDIGI_RAW_RESTORE_MODE",
                    "restore may only clear our previously disabled raw flag",
                ));
            }
            self.io.write_with_raw_guard(
                HANDLE(self.file.as_raw_handle()),
                &build_raw_transport_set(raw),
                WRITE_WAIT_MS,
                CANCEL_GRACE_MS,
                Some(RawWriteGuard::Set {
                    restoring,
                    fence: &mut self.raw_fence,
                }),
            )
        })();
        self.raw_fence.finish_set(result.is_ok());
        result
    }

    pub(super) fn read_raw_transport_report(
        &mut self,
        wait: Duration,
    ) -> std::result::Result<[u8; REPORT_BYTES], ProbeError> {
        if !self.raw_info_verified {
            return Err(error(
                "FLYDIGI_RAW_INFO_MODEL",
                "exact raw INFO was not verified on this owner",
            ));
        }
        let ms = wait.as_millis().clamp(1, 100) as u32;
        self.io
            .read(HANDLE(self.file.as_raw_handle()), ms, CANCEL_GRACE_MS)
    }
}

impl Win32Probe {
    fn open(path: &str, container: Container) -> std::result::Result<Self, ProbeError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OVERLAPPED.0)
            .open(path)
            .map_err(|e| {
                error(
                    "FLYDIGI_GRIP_OPEN",
                    format!(
                        "cannot open the HID interface exclusively ({e}); exit old BT-Haptics, Flydigi Space Station, Steam, or other owners first; no forced takeover"
                    ),
                )
            })?;
        let io = OverlappedIo::new()?;
        let probe = Self {
            file,
            io,
            path: path.to_owned(),
            container,
        };
        validate_handle(&probe.file)?;
        Ok(probe)
    }

    fn validate_target(&self) -> std::result::Result<(), ProbeError> {
        validate_cm_target(&self.path, &self.container)
    }
}

impl ProbeTransport for Win32Probe {
    fn revalidate(&mut self) -> std::result::Result<(), ProbeError> {
        self.validate_target()?;
        validate_handle(&self.file)
    }

    fn write(&mut self, frame: &[u8; REPORT_BYTES]) -> std::result::Result<(), ProbeError> {
        let handle = HANDLE(self.file.as_raw_handle());
        if frame == &build_info_request() {
            // Clear only queued input for our original handle, never resend the info request.
            if !unsafe { HidD_FlushQueue(handle) } {
                return Err(error(
                    "FLYDIGI_GRIP_INFO_QUEUE",
                    "could not clear preexisting report queue",
                ));
            }
        } else if frame != &build_grip_frame(GripLevel::new(frame[5], frame[6]))
            || frame[5] > LOW_LEVEL
            || frame[6] > LOW_LEVEL
            || (frame[5] != 0 && frame[6] != 0)
        {
            return Err(error(
                "FLYDIGI_GRIP_FRAME",
                "only one fixed bounded grip pulse or zero is allowed",
            ));
        }
        if PROBE_CANCELLED.load(Ordering::Acquire) && *frame != build_grip_frame(GripLevel::ZERO) {
            return Err(error(
                "FLYDIGI_GRIP_CANCELLED",
                "probe was cancelled before a write",
            ));
        }
        self.io.write(handle, frame, WRITE_WAIT_MS, CANCEL_GRACE_MS)
    }

    fn read(&mut self) -> std::result::Result<[u8; REPORT_BYTES], ProbeError> {
        let begun = Instant::now();
        let handle = HANDLE(self.file.as_raw_handle());
        for _ in 0..MAX_INFO_FRAMES {
            let left =
                Duration::from_millis(u64::from(INFO_WAIT_MS)).saturating_sub(begun.elapsed());
            if left.is_zero() || PROBE_CANCELLED.load(Ordering::Acquire) {
                break;
            }
            let frame = self.io.read(
                handle,
                left.as_millis().max(1).min(u128::from(INFO_WAIT_MS)) as u32,
                CANCEL_GRACE_MS,
            )?;
            if info_candidate(&frame) {
                return Ok(frame);
            }
        }
        Err(error(
            "FLYDIGI_GRIP_INFO_TIMEOUT",
            "no matching fresh info within bounded time/frame count; no other request sent",
        ))
    }

    fn emergency_zero(&mut self) -> std::result::Result<(), ProbeError> {
        // Stop only the already-owned original handle, never a reopened target.
        validate_handle(&self.file)?;
        self.io.write(
            HANDLE(self.file.as_raw_handle()),
            &build_grip_frame(GripLevel::ZERO),
            WRITE_WAIT_MS,
            CANCEL_GRACE_MS,
        )
    }

    fn cancelled(&mut self) -> bool {
        PROBE_CANCELLED.load(Ordering::Acquire)
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn print_report(report: &ProbeReport) {
    println!("FLYDIGI_GRIP_PROBE_V1");
    println!("result={}", if report.ok { "OK" } else { "FAILED" });
    if let Some(model) = report.model {
        println!("model={model}");
    }
    if let Some(firmware) = &report.firmware {
        println!("firmware={firmware}");
    }
    println!("info_written={}", yes_no(report.info_written));
    println!("info_read={}", yes_no(report.info_read));
    println!("pre_zero_written={}", yes_no(report.pre_zero_written));
    println!("left_written={}", yes_no(report.left_written));
    println!("left_zero_written={}", yes_no(report.left_zero_written));
    println!("right_written={}", yes_no(report.right_written));
    println!("right_zero_written={}", yes_no(report.right_zero_written));
    println!("zero_write_success={}", yes_no(report.zero_write_success));
    println!("zero_ack_confirmed={}", yes_no(report.zero_ack_confirmed));
    println!("zero_uncertain={}", yes_no(report.zero_uncertain));
    println!(
        "output_may_have_occurred={}",
        yes_no(report.output_may_have_occurred)
    );
    println!(
        "emergency_zero_attempted={}",
        yes_no(report.emergency_zero_attempted)
    );
    println!(
        "emergency_zero_written={}",
        yes_no(report.emergency_zero_written)
    );
    println!("user_feel_verified=no");
    if let Some(failure) = &report.failure {
        println!("failure={failure}");
    }
    if let Some(failure) = &report.zero_failure {
        println!("zero_failure={failure}");
    }
}

fn run_real(path: &str, container_hex: &str) -> std::result::Result<ProbeReport, ProbeError> {
    let container = parse_container_hex(container_hex).ok_or_else(|| {
        error(
            "FLYDIGI_GRIP_CONTAINER",
            "container must be 32 hex characters and nonzero",
        )
    })?;
    let _ = canonical_hid_pnp_id(path).ok_or_else(|| {
        error(
            "FLYDIGI_GRIP_PATH",
            "path must be the exact 37D7:2501 MI_02&COL01 HID interface",
        )
    })?;
    let _lock = ProbeLock::acquire()?;
    let _cancel = CancelGuard::install()?;
    validate_cm_target(path, &container)?;
    let mut probe = Win32Probe::open(path, container)?;
    Ok(run_probe_sequence(&mut probe, interruptible_sleep))
}

/// Metadata-only preflight. Does not request read or write permissions or send
/// any HID reports. It exercises the same Windows identity/cap checks as the probe.
pub(super) fn preflight_cli(path: &str, container_hex: &str) -> Result<()> {
    let container = parse_container_hex(container_hex)
        .ok_or_else(|| error("FLYDIGI_GRIP_CONTAINER", "invalid container"))?;
    validate_cm_target(path, &container)?;
    let handle = OpenOptions::new()
        .read(true)
        .access_mode(0)
        .share_mode(3)
        .open(path)?;
    validate_handle(&handle)?;
    println!("FLYDIGI_GRIP_PREFLIGHT_V1 result=OK metadata_only=yes input_output_reports_sent=0");
    Ok(())
}

/// Real CLI entry. The caller must have already matched the exact
/// `--confirm-wired-low-pulse` argument; this function never reopens a handle
/// or selects another device after a failure.
pub(super) fn run_cli(path: &str, container_hex: &str) -> Result<()> {
    match run_real(path, container_hex) {
        Ok(report) => {
            print_report(&report);
            if report.ok {
                Ok(())
            } else {
                Err(report
                    .failure
                    .unwrap_or_else(|| error("FLYDIGI_GRIP_FAILED", "probe failed"))
                    .into())
            }
        }
        Err(failure) => {
            println!("FLYDIGI_GRIP_PROBE_V1");
            println!("result=FAILED");
            println!("failure={failure}");
            println!("zero_ack_confirmed=no");
            println!("user_feel_verified=no");
            Err(failure.into())
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn raw_query_final_writefile_guard_rejects_expired_identity_check_and_bounds_wait() {
        let t = Instant::now();
        let deadline = t + Duration::from_millis(500);
        for (age, allowed) in [(499, true), (500, false), (501, false)] {
            let mut fence = RawCommandFence::default();
            fence.prepare_query().unwrap();
            let result = RawWriteGuard::Query {
                deadline,
                restoring: false,
                fence: &mut fence,
            }
            .before_write(t + Duration::from_millis(age), WRITE_WAIT_MS, false);
            assert_eq!(result.is_ok(), allowed);
            if allowed {
                assert_eq!(result.unwrap(), Some(deadline));
                assert_eq!(
                    raw_query_write_wait(deadline, t + Duration::from_millis(age), WRITE_WAIT_MS),
                    1
                );
                assert!(
                    fence.submit_query().is_err(),
                    "one actual submission was already reserved"
                );
            } else {
                assert_eq!(result.unwrap_err().code(), "FLYDIGI_RAW_TRANSPORT_TIMEOUT");
                // The checked submission callback did not mark pending.
                assert!(fence.submit_query().is_ok());
            }
        }
        let mut fence = RawCommandFence::default();
        fence.prepare_query().unwrap();
        let cancelled = RawWriteGuard::Query {
            deadline,
            restoring: false,
            fence: &mut fence,
        }
        .before_write(t, WRITE_WAIT_MS, true);
        assert_eq!(cancelled.unwrap_err().code(), "FLYDIGI_RAW_CANCELLED");
        // No query was submitted. Cancellation alone does not suppress a
        // permitted cleanup query on the original owner.
        let restoring = RawWriteGuard::Query {
            deadline,
            restoring: true,
            fence: &mut fence,
        }
        .before_write(t, WRITE_WAIT_MS, true);
        assert!(restoring.is_ok());
        assert_eq!(
            raw_query_write_wait(deadline, t, WRITE_WAIT_MS),
            WRITE_WAIT_MS
        );
        assert_eq!(raw_query_write_wait(deadline, deadline, WRITE_WAIT_MS), 0);
        assert_eq!(
            raw_query_write_wait(
                deadline,
                deadline - Duration::from_micros(500),
                WRITE_WAIT_MS
            ),
            0
        );
    }

    use super::*;

    fn info_frame(model: u8) -> [u8; REPORT_BYTES] {
        let mut frame = [0u8; REPORT_BYTES];
        frame[0] = REPORT_ID_IN;
        frame[1] = MAGIC1;
        frame[2] = MAGIC2;
        frame[3] = CMD_INFO;
        frame[4] = 1;
        frame[5] = 0;
        frame[6] = model;
        frame[7] = 1;
        frame[16] = 0x70;
        frame[17] = 0x45;
        frame
    }

    fn zero_frame() -> [u8; REPORT_BYTES] {
        build_grip_frame(GripLevel::ZERO)
    }

    #[test]
    fn typed_frames_are_exact_and_contain_no_free_raw_payload() {
        let info = build_info_request();
        assert_eq!(&info[..6], &[0x03, 0x5a, 0xa5, 0x01, 2, 3]);
        assert!(info[6..].iter().all(|b| *b == 0));
        let left = build_grip_frame(GripLevel::new(26, 7));
        assert_eq!(&left[..8], &[0x03, 0x5a, 0xa5, 0x12, 6, 26, 7, 0]);
        assert!(left[8..].iter().all(|b| *b == 0));
        assert_eq!(build_grip_frame(GripLevel::ZERO), zero_frame());
        for frame in [info, left] {
            assert_eq!(frame.len(), REPORT_BYTES);
            assert!(matches!(frame[3], CMD_INFO | CMD_GRIP));
        }
    }

    #[test]
    fn info_parser_accepts_only_supported_wired_apex5_models_and_firmware() {
        let models = [
            (128, "Apex 5"),
            (129, "Apex 5 EVA"),
            (133, "Apex 5 Wuchang"),
            (134, "Apex 5 Castorice"),
            (135, "Apex 5 Skirk - Void Star"),
            (136, "Apex 5 Dragon Ball Z"),
        ];
        for (model, name) in models {
            let info = parse_info(&info_frame(model)).unwrap();
            assert_eq!(info.model, name);
            assert_eq!(info.firmware_text(), "7.0.4.5");
        }
        for model in [0, 1, 127, 130, 131, 132, 137, 255] {
            assert_eq!(
                parse_info(&info_frame(model)).unwrap_err().code(),
                "FLYDIGI_GRIP_INFO_MODEL"
            );
        }
        let mut dongle = info_frame(128);
        dongle[7] = 2;
        assert_eq!(
            parse_info(&dongle).unwrap_err().code(),
            "FLYDIGI_GRIP_INFO_CONNECTION"
        );
        for major in [0, 6, 8, 15] {
            let mut frame = info_frame(128);
            frame[16] = major << 4;
            assert_eq!(
                parse_info(&frame).unwrap_err().code(),
                "FLYDIGI_GRIP_INFO_FIRMWARE"
            );
        }
        for mutate in [
            (|f: &mut [u8; REPORT_BYTES]| f[0] = 5) as fn(&mut [u8; REPORT_BYTES]),
            |f| f[1] = 0,
            |f| f[2] = 0,
            |f| f[3] = 2,
            |f| f[4] = 2,
            |f| f[5] = 1,
        ] {
            let mut frame = info_frame(128);
            mutate(&mut frame);
            assert_eq!(
                parse_info(&frame).unwrap_err().code(),
                "FLYDIGI_GRIP_INFO_INVALID"
            );
        }
    }

    #[test]
    fn grip_dsp_conversion_uses_high_byte_and_clamps() {
        assert_eq!(grip_dsp_level(-1), 0);
        assert_eq!(grip_dsp_level(0), 0);
        assert_eq!(grip_dsp_level(0x00ff), 0);
        assert_eq!(grip_dsp_level(0x0100), 1);
        assert_eq!(grip_dsp_level(0x8000), 128);
        assert_eq!(grip_dsp_level(0xffff), 255);
        assert_eq!(grip_dsp_level(0x1_0000), 255);
        assert_eq!(grip_dsp_to_levels(0x8000, 0xffff), GripLevel::new(128, 255));
    }

    #[test]
    fn windows_report_caps_match_actual_numbered_col01_and_reject_mismatch() {
        let mut caps = HIDP_CAPS {
            Usage: 1,
            UsagePage: 0xffa0,
            InputReportByteLength: 32,
            OutputReportByteLength: 32,
            NumberInputValueCaps: 1,
            NumberOutputValueCaps: 1,
            ..Default::default()
        };
        assert!(valid_top_caps(&caps));
        caps.Usage = 0xffa0;
        caps.UsagePage = 1;
        assert!(!valid_top_caps(&caps));
        caps.Usage = 1;
        caps.UsagePage = 0xffa0;
        caps.NumberOutputValueCaps = 2;
        assert!(!valid_top_caps(&caps));
        let mut cap = HIDP_VALUE_CAPS {
            UsagePage: 0xffa0,
            ReportID: 4,
            BitField: 2,
            BitSize: 8,
            ReportCount: 31,
            LogicalMin: -128,
            LogicalMax: 127,
            ..Default::default()
        };
        assert!(valid_value_cap(&cap, 4));
        assert!(!valid_value_cap(&cap, 3));
        cap.ReportID = 3;
        assert!(valid_value_cap(&cap, 3));
        cap.ReportCount = 30;
        assert!(!valid_value_cap(&cap, 3));
        cap.ReportCount = 31;
        cap.UsagePage = 0xffee;
        assert!(!valid_value_cap(&cap, 3));
    }

    #[test]
    fn info_candidates_ignore_raw_and_other_ack_and_strictly_bound_firmware() {
        let mut frame = info_frame(128);
        assert!(info_candidate(&frame));
        frame[3] = 0xef;
        assert!(!info_candidate(&frame));
        frame[3] = 0x12;
        assert!(!info_candidate(&frame));
        frame[3] = CMD_INFO;
        for fw in [(0x70, 0x30), (0x7a, 0x45), (0x90, 0x76)] {
            frame[16] = fw.0;
            frame[17] = fw.1;
            assert_eq!(
                parse_info(&frame).unwrap_err().code(),
                "FLYDIGI_GRIP_INFO_FIRMWARE"
            );
        }
        frame[16] = 0x70;
        frame[17] = 0x31;
        assert!(parse_info(&frame).is_ok());
    }

    #[test]
    fn pacer_merges_duplicates_throttles_zero_priority_and_watchdog() {
        let t0 = Instant::now();
        let mut pacer = GripPacer::new();
        let left = GripLevel::new(26, 0);
        let right = GripLevel::new(0, 26);
        assert_eq!(pacer.drive(t0, left), Some(left));
        assert_eq!(pacer.drive(t0 + Duration::from_millis(10), right), None);
        assert_eq!(pacer.stop(t0 + Duration::from_millis(20)), None);
        assert_eq!(pacer.next(t0 + Duration::from_millis(49)), None);
        assert_eq!(
            pacer.next(t0 + Duration::from_millis(50)),
            Some(GripLevel::ZERO)
        );
        assert_eq!(pacer.drive(t0 + Duration::from_millis(60), right), None);
        assert_eq!(pacer.next(t0 + Duration::from_millis(100)), Some(right));
        assert_eq!(pacer.drive(t0 + Duration::from_millis(110), right), None);
        assert_eq!(pacer.next(t0 + Duration::from_millis(200)), None);
        assert_eq!(
            pacer.watchdog(t0 + Duration::from_millis(300)),
            Some(GripLevel::ZERO)
        );
        assert_eq!(pacer.stop(t0 + Duration::from_millis(310)), None);
    }

    #[derive(Clone)]
    struct MockTransport {
        info: std::result::Result<[u8; REPORT_BYTES], ProbeError>,
        writes: Vec<[u8; REPORT_BYTES]>,
        emergency: Vec<[u8; REPORT_BYTES]>,
        revalidates: usize,
        fail_revalidate_at: Option<usize>,
        fail_write_at: Option<usize>,
        fail_emergency: bool,
        cancel_after_write: Option<usize>,
        cancelled: bool,
    }

    impl MockTransport {
        fn new() -> Self {
            Self {
                info: Ok(info_frame(128)),
                writes: Vec::new(),
                emergency: Vec::new(),
                revalidates: 0,
                fail_revalidate_at: None,
                fail_write_at: None,
                fail_emergency: false,
                cancel_after_write: None,
                cancelled: false,
            }
        }
    }

    impl ProbeTransport for MockTransport {
        fn revalidate(&mut self) -> std::result::Result<(), ProbeError> {
            self.revalidates += 1;
            if self.fail_revalidate_at == Some(self.revalidates) {
                Err(error("MOCK_IDENTITY", "identity changed"))
            } else {
                Ok(())
            }
        }

        fn write(&mut self, frame: &[u8; REPORT_BYTES]) -> std::result::Result<(), ProbeError> {
            self.writes.push(*frame);
            let index = self.writes.len();
            if self.cancel_after_write == Some(index) {
                self.cancelled = true;
            }
            if self.fail_write_at == Some(index) {
                Err(error("MOCK_WRITE", "write failed after possible output"))
            } else {
                Ok(())
            }
        }

        fn read(&mut self) -> std::result::Result<[u8; REPORT_BYTES], ProbeError> {
            self.info.clone()
        }

        fn emergency_zero(&mut self) -> std::result::Result<(), ProbeError> {
            self.emergency.push(zero_frame());
            if self.fail_emergency {
                Err(error("MOCK_ZERO", "zero failed"))
            } else {
                Ok(())
            }
        }

        fn cancelled(&mut self) -> bool {
            self.cancelled
        }
    }

    fn run_mock(io: &mut MockTransport) -> (ProbeReport, Vec<Duration>) {
        let mut sleeps = Vec::new();
        let report = run_probe_sequence(io, |duration| sleeps.push(duration));
        (report, sleeps)
    }

    #[test]
    fn mock_success_sequence_is_bounded_and_never_claims_ack_or_feel() {
        let mut io = MockTransport::new();
        let (report, sleeps) = run_mock(&mut io);
        assert!(report.ok);
        assert_eq!(report.model, Some("Apex 5"));
        assert_eq!(report.firmware.as_deref(), Some("7.0.4.5"));
        assert!(report.info_written && report.info_read);
        assert!(report.pre_zero_written && report.left_written && report.left_zero_written);
        assert!(report.right_written && report.right_zero_written);
        assert!(report.zero_write_success);
        assert!(!report.zero_ack_confirmed);
        assert!(!report.zero_uncertain);
        assert!(report.output_may_have_occurred);
        assert!(!report.emergency_zero_attempted);
        assert!(!report.user_feel_verified);
        assert_eq!(sleeps, vec![MIN_WRITE_GAP, PULSE, GAP, PULSE]);
        assert_eq!(
            io.writes.iter().map(|frame| frame[3]).collect::<Vec<_>>(),
            vec![CMD_INFO, CMD_GRIP, CMD_GRIP, CMD_GRIP, CMD_GRIP, CMD_GRIP]
        );
        assert_eq!(io.writes[2][5], LOW_LEVEL);
        assert_eq!(io.writes[2][6], 0);
        assert_eq!(io.writes[4][5], 0);
        assert_eq!(io.writes[4][6], LOW_LEVEL);
        for frame in &io.writes[1..] {
            assert_eq!(frame[4], GRIP_PAYLOAD_LEN);
            assert!(frame[7..].iter().all(|b| *b == 0));
        }
        assert!(io.emergency.is_empty());
        assert_eq!(io.revalidates, 6);
    }

    #[test]
    fn mock_info_failure_never_sends_nonzero_or_emergency_zero() {
        for reply in [
            Err(error("MOCK_READ", "read failed")),
            Ok([0u8; REPORT_BYTES]),
            Ok({
                let mut frame = info_frame(128);
                frame[0] = 5;
                frame
            }),
        ] {
            let mut io = MockTransport::new();
            io.info = reply;
            let (report, _) = run_mock(&mut io);
            assert!(!report.ok);
            assert!(!report.output_may_have_occurred);
            assert!(!report.emergency_zero_attempted);
            assert_eq!(io.writes.len(), 1);
            assert_eq!(io.writes[0][3], CMD_INFO);
            assert!(io.emergency.is_empty());
        }
    }

    #[test]
    fn mock_prezero_failure_never_sends_nonzero() {
        let mut io = MockTransport::new();
        io.fail_write_at = Some(2);
        let (report, _) = run_mock(&mut io);
        assert!(!report.ok);
        assert!(!report.output_may_have_occurred);
        assert!(!report.emergency_zero_attempted);
        assert!(!report.zero_write_success);
        assert_eq!(io.writes.len(), 2);
        assert_eq!(io.writes[1][3], CMD_GRIP);
    }

    #[test]
    fn mock_left_write_failure_attempts_one_zero_on_same_transport() {
        let mut io = MockTransport::new();
        io.fail_write_at = Some(3);
        let (report, _) = run_mock(&mut io);
        assert!(!report.ok);
        assert!(report.output_may_have_occurred);
        assert!(report.emergency_zero_attempted);
        assert!(report.emergency_zero_written);
        assert!(report.zero_write_success);
        assert!(!report.zero_ack_confirmed);
        assert!(!report.zero_uncertain);
        assert_eq!(io.emergency, vec![zero_frame()]);
        assert_eq!(
            io.writes.iter().map(|frame| frame[3]).collect::<Vec<_>>(),
            vec![CMD_INFO, CMD_GRIP, CMD_GRIP]
        );
        assert_eq!(report.failure.as_ref().unwrap().code(), "MOCK_WRITE");
    }

    #[test]
    fn mock_final_zero_failure_attempts_emergency_zero_and_reports_uncertainty() {
        let mut io = MockTransport::new();
        io.fail_write_at = Some(6);
        io.fail_emergency = true;
        let (report, _) = run_mock(&mut io);
        assert!(!report.ok);
        assert!(report.right_written);
        assert!(report.emergency_zero_attempted);
        assert!(!report.emergency_zero_written);
        assert!(!report.zero_write_success);
        assert!(report.zero_uncertain);
        assert!(!report.zero_ack_confirmed);
        assert_eq!(io.emergency, vec![zero_frame()]);
        assert_eq!(report.zero_failure.as_ref().unwrap().code(), "MOCK_ZERO");
    }

    #[test]
    fn mock_identity_change_and_cancel_zero_only_on_original_transport() {
        let mut io = MockTransport::new();
        io.fail_revalidate_at = Some(4);
        let (report, _) = run_mock(&mut io);
        assert!(!report.ok);
        assert!(report.left_written);
        assert!(!report.right_written);
        assert!(report.emergency_zero_attempted);
        assert_eq!(io.emergency, vec![zero_frame()]);
        assert_eq!(report.failure.as_ref().unwrap().code(), "MOCK_IDENTITY");

        let mut io = MockTransport::new();
        io.cancel_after_write = Some(3);
        let (report, _) = run_mock(&mut io);
        assert!(!report.ok);
        assert!(report.left_written);
        assert!(!report.right_written);
        assert!(report.emergency_zero_attempted);
        assert_eq!(io.emergency, vec![zero_frame()]);
        assert_eq!(
            report.failure.as_ref().unwrap().code(),
            "FLYDIGI_GRIP_CANCELLED"
        );
    }

    #[test]
    fn mock_disconnect_zero_failure_is_uncertain_and_never_retries() {
        let mut io = MockTransport::new();
        io.fail_revalidate_at = Some(4);
        io.fail_emergency = true;
        let (report, _) = run_mock(&mut io);
        assert!(!report.ok);
        assert!(report.output_may_have_occurred);
        assert!(report.emergency_zero_attempted);
        assert!(!report.emergency_zero_written);
        assert!(!report.zero_write_success);
        assert!(report.zero_uncertain);
        assert_eq!(io.emergency.len(), 1);
        assert_eq!(io.writes.len(), 3);
    }

    #[test]
    fn path_parser_rejects_ig_ffee_other_collections_bad_vid_pid_and_malicious_tails() {
        let valid = r"\\?\HID#VID_37D7&PID_2501&MI_02&COL01#7&abc&0&0000#{4D1E55B2-F16F-11CF-88CB-001111000030}";
        assert_eq!(
            canonical_hid_pnp_id(valid).as_deref(),
            Some(r"HID\VID_37D7&PID_2501&MI_02&COL01\7&abc&0&0000")
        );
        assert!(canonical_hid_pnp_id(r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#inst").is_some());
        for path in [
            r"\\?\hid#vid_37d7&pid_2501&ig_02#inst",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col02#inst",
            r"\\?\hid#vid_37d7&pid_2501&mi_ffa0#inst",
            r"\\?\hid#vid_20bc&pid_2501&mi_02&col01#inst",
            r"\\?\hid#vid_37d7&pid_2502&mi_02&col01#inst",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col01&foo#inst",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#inst#extra",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#inst\extra",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#",
        ] {
            assert!(canonical_hid_pnp_id(path).is_none(), "{path}");
        }
    }

    fn pnp(
        id: &str,
        parent: Option<&str>,
        container: Container,
        present: bool,
        started: bool,
        bus: Option<&str>,
    ) -> PnpNode {
        PnpNode {
            id: id.to_owned(),
            container: Some(container),
            present,
            started,
            parent: parent.map(str::to_owned),
            bus_description: bus.map(str::to_owned),
        }
    }

    #[test]
    fn receiver_chain_requires_unique_exact_nodes_and_does_not_unlock_wired_path() {
        let c = [0x11; 16];
        let h = r"HID\VID_37D7&PID_2501&MI_02&COL01\x";
        let m = r"USB\VID_37D7&PID_2501&MI_02\x";
        let u = r"USB\VID_37D7&PID_2501\x";
        let hid = pnp(h, Some(m), c, true, true, None);
        let mi = pnp(m, Some(u), c, true, true, None);
        let receiver = pnp(u, None, c, true, true, Some(RECEIVER_BUS_DESCRIPTION));
        assert!(
            validate_chain_bus(
                &hid,
                &mi,
                &receiver,
                &c,
                h,
                m,
                u,
                1,
                1,
                RECEIVER_BUS_DESCRIPTION
            )
            .is_ok()
        );
        assert!(validate_chain(&hid, &mi, &receiver, &c, h, m, u, 1, 1).is_err());
        for (parents, collections) in [(2, 1), (1, 2), (0, 1)] {
            assert!(
                validate_chain_bus(
                    &hid,
                    &mi,
                    &receiver,
                    &c,
                    h,
                    m,
                    u,
                    parents,
                    collections,
                    RECEIVER_BUS_DESCRIPTION
                )
                .is_err()
            );
        }
        let wrong = pnp(
            u,
            None,
            [0x22; 16],
            true,
            true,
            Some(RECEIVER_BUS_DESCRIPTION),
        );
        assert!(
            validate_chain_bus(
                &hid,
                &mi,
                &wrong,
                &c,
                h,
                m,
                u,
                1,
                1,
                RECEIVER_BUS_DESCRIPTION
            )
            .is_err()
        );
    }

    #[test]
    fn pnp_chain_requires_exact_group_present_started_container_bus_and_uniqueness() {
        let container = [0x11; 16];
        let hid_id = r"HID\VID_37D7&PID_2501&MI_02&COL01\x";
        let mi_id = r"USB\VID_37D7&PID_2501&MI_02\x";
        let usb_id = r"USB\VID_37D7&PID_2501\x";
        let hid = pnp(hid_id, Some(mi_id), container, true, true, None);
        let mi = pnp(mi_id, Some(usb_id), container, true, true, None);
        let usb = pnp(
            usb_id,
            Some(r"USB\ROOT_HUB30\hub"),
            container,
            true,
            true,
            Some(" Flydigi APEX5 "),
        );
        assert!(validate_chain(&hid, &mi, &usb, &container, hid_id, mi_id, usb_id, 1, 1).is_ok());
        for (h, m, u, parents, ffa0, code) in [
            (
                hid.clone(),
                mi.clone(),
                usb.clone(),
                2,
                1,
                "FLYDIGI_GRIP_AMBIGUOUS",
            ),
            (
                hid.clone(),
                mi.clone(),
                usb.clone(),
                1,
                2,
                "FLYDIGI_GRIP_AMBIGUOUS",
            ),
            (
                hid.clone(),
                mi.clone(),
                usb.clone(),
                1,
                1,
                "FLYDIGI_GRIP_CONTAINER",
            ),
            (
                hid.clone(),
                mi.clone(),
                usb.clone(),
                1,
                1,
                "FLYDIGI_GRIP_BUS",
            ),
            (
                hid.clone(),
                mi.clone(),
                usb.clone(),
                1,
                1,
                "FLYDIGI_GRIP_BUS",
            ),
            (
                hid.clone(),
                mi.clone(),
                usb.clone(),
                1,
                1,
                "FLYDIGI_GRIP_IDENTITY",
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (h, m, u, p, f, c))| {
            let mut h = h;
            let mut u = u;
            match i {
                2 => h.container = Some([0x22; 16]),
                3 => u.bus_description = Some("Flydigi APEX5 Wireless".into()),
                4 => u.bus_description = Some("Flydigi APEX5x".into()),
                5 => h.id = hid_id.replace("COL01", "COL02"),
                _ => {}
            }
            (h, m, u, p, f, c)
        }) {
            let result =
                validate_chain(&h, &m, &u, &container, hid_id, mi_id, usb_id, parents, ffa0);
            assert_eq!(result.unwrap_err().code(), code);
        }
        for mutate in [
            (|h: &mut PnpNode| h.present = false) as fn(&mut PnpNode),
            |h| h.started = false,
        ] {
            let mut bad = hid.clone();
            mutate(&mut bad);
            assert_eq!(
                validate_chain(&bad, &mi, &usb, &container, hid_id, mi_id, usb_id, 1, 1)
                    .unwrap_err()
                    .code(),
                "FLYDIGI_GRIP_NOT_READY"
            );
        }
        let mut wrong_parent = hid.clone();
        wrong_parent.parent = Some(r"USB\VID_37D7&PID_2501&MI_02\other".into());
        assert_eq!(
            validate_chain(
                &wrong_parent,
                &mi,
                &usb,
                &container,
                hid_id,
                mi_id,
                usb_id,
                1,
                1
            )
            .unwrap_err()
            .code(),
            "FLYDIGI_GRIP_IDENTITY"
        );
        let mut wrong_bus = usb.clone();
        wrong_bus.bus_description = Some("Flydigi APEX5 Wireless".into());
        assert_eq!(
            validate_chain(
                &hid, &mi, &wrong_bus, &container, hid_id, mi_id, usb_id, 1, 1
            )
            .unwrap_err()
            .code(),
            "FLYDIGI_GRIP_BUS"
        );
    }
}
