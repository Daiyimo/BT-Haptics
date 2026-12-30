// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Read-only mapped input from an exact typed APEX 5 IG_0x HID gamepad collection.
//! The worker only ever opens GENERIC_READ handles and reads reports. It never
//! writes reports, features, queues, or vendor commands.
use super::{
    capabilities, catalog, discovery, flydigi,
    native::{Lease, Request},
};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::sync::{
    Arc, LazyLock, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::{Devices::HumanInterfaceDevice::*, Foundation::GENERIC_READ};

pub(super) const SOURCE: &str = "ig00-hid-mapped";
pub(super) const REPORT_BYTES: u16 = 15;
pub(super) const FRESH_MS: u64 = 250;
const REFRESH_MS: u64 = 8;
const READ_TIMEOUT_MS: u32 = 120;
const RETRY_MS: u64 = 120;
const DISCONNECTED_RETRY_MS: u64 = 250;
const DEMAND_IDLE: Duration = Duration::from_millis(350);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MappedValueCap {
    pub page: String,
    pub usage: String,
    pub bits: u16,
    pub logical_min: u32,
    pub logical_max: u32,
    pub has_null: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Descriptor {
    pub version: u8,
    pub usage_page: String,
    pub usage: String,
    pub input_report_bytes: u16,
    pub output_report_bytes: u16,
    pub feature_report_bytes: u16,
    pub report_id: u8,
    pub button_page: String,
    pub button_usage_min: u16,
    pub button_usage_max: u16,
    pub values: Vec<MappedValueCap>,
}

pub(super) fn expected_descriptor() -> Descriptor {
    let value = |usage: &str, bits, logical_min, logical_max, has_null| MappedValueCap {
        page: "0001".into(),
        usage: usage.into(),
        bits,
        logical_min,
        logical_max,
        has_null,
    };
    Descriptor {
        version: 1,
        usage_page: "0001".into(),
        usage: "0005".into(),
        input_report_bytes: REPORT_BYTES,
        output_report_bytes: 0,
        feature_report_bytes: 0,
        report_id: 0,
        button_page: "0009".into(),
        button_usage_min: 1,
        button_usage_max: 10,
        values: vec![
            value("0030", 16, 0, 65535, false),
            value("0031", 16, 0, 65535, false),
            value("0032", 16, 0, 65535, false),
            value("0033", 16, 0, 65535, false),
            value("0034", 16, 0, 65535, false),
            value("0039", 4, 1, 8, true),
        ],
    }
}

pub(super) fn valid_descriptor(descriptor: &Descriptor) -> bool {
    descriptor == &expected_descriptor()
}

#[derive(Clone, Debug, Default)]
pub(super) struct ButtonCapFact {
    pub page: u16,
    pub report_id: u8,
    pub is_range: bool,
    pub usage_min: u16,
    pub usage_max: u16,
    pub report_count: u16,
    pub link_collection: u16,
    pub link_usage_page: u16,
    pub link_usage: u16,
    pub is_alias: bool,
    pub bit_field: u16,
    pub is_absolute: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ValueCapFact {
    pub page: u16,
    pub report_id: u8,
    pub is_range: bool,
    pub usage_min: u16,
    pub usage_max: u16,
    pub report_count: u16,
    pub link_collection: u16,
    pub link_usage_page: u16,
    pub link_usage: u16,
    pub is_alias: bool,
    pub is_absolute: bool,
    pub bit_field: u16,
    pub bit_size: u16,
    pub logical_min: i32,
    pub logical_max: i32,
    pub has_null: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct CapFacts {
    pub usage_page: u16,
    pub usage: u16,
    pub input_report_bytes: u16,
    pub output_report_bytes: u16,
    pub feature_report_bytes: u16,
    pub button_caps: Vec<ButtonCapFact>,
    pub value_caps: Vec<ValueCapFact>,
    pub max_button_usages: u32,
}

fn width_max(bits: u16) -> i64 {
    (1i64 << bits) - 1
}

fn valid_report_len(len: usize) -> bool {
    len == REPORT_BYTES as usize
}

fn buttons_from_usages(usages: &[u16]) -> Option<u16> {
    let mut buttons = 0u16;
    for &usage in usages {
        if !(1..=10).contains(&usage) {
            return None;
        }
        let bit = 1u16 << (usage - 1);
        if buttons & bit != 0 {
            return None;
        }
        buttons |= bit;
    }
    Some(buttons)
}

// Outer None means the decoded value is invalid; Some(None) is the HID null
// state for the hat, which is a legal centred value.
fn hat_from_value(value: Option<u32>) -> Option<Option<u8>> {
    match value {
        None => Some(None),
        Some(value) if value <= 15 => Some(if (1..=8).contains(&value) {
            Some(value as u8)
        } else {
            None
        }),
        Some(_) => None,
    }
}

// Pure descriptor validation: the measured HIDP facts must be exactly the
// observed IG_00 shape. The -1 logical maximum is normalized by bit width.
pub(super) fn descriptor_from_facts(facts: &CapFacts) -> Option<Descriptor> {
    if facts.usage_page != 1
        || facts.usage != 5
        || facts.input_report_bytes != REPORT_BYTES
        || facts.output_report_bytes != 0
        || facts.feature_report_bytes != 0
        || facts.button_caps.len() != 1
        || facts.value_caps.len() != 6
        || facts.max_button_usages != 10
    {
        return None;
    }
    // Measured on the physical V_CXYUCAI-PC0 IG_00 descriptor: one range cap
    // with ReportCount=1 (not ten), BitField=0x0002, and link 0 / usage 5 /
    // page 1. The ten button usages are still the range 1..10.
    let button = &facts.button_caps[0];
    if button.page != 9
        || button.report_id != 0
        || !button.is_range
        || button.usage_min != 1
        || button.usage_max != 10
        || button.report_count != 1
        || button.link_collection != 0
        || button.link_usage_page != 1
        || button.link_usage != 5
        || button.is_alias
        || button.bit_field != 0x0002
        || !button.is_absolute
    {
        return None;
    }
    // Actual per-usage metadata: X/Y are in link collection 1, Rx/Ry in 2,
    // Z in 3, and Hat in link 0. Every axis has LinkUsage 0 / Page 1 and
    // BitField 0x0002; Hat has LinkUsage 5 / Page 1 and BitField 0x0042.
    let expected = [
        (0x30, 16, 1, 0, 0x0002),
        (0x31, 16, 1, 0, 0x0002),
        (0x32, 16, 3, 0, 0x0002),
        (0x33, 16, 2, 0, 0x0002),
        (0x34, 16, 2, 0, 0x0002),
        (0x39, 4, 0, 5, 0x0042),
    ];
    let mut values = Vec::with_capacity(6);
    for (usage, bits, link_collection, link_usage, bit_field) in expected {
        let mut matches = facts
            .value_caps
            .iter()
            .filter(|cap| cap.usage_min == usage && cap.usage_max == usage && cap.page == 1);
        let cap = matches.next()?;
        if matches.next().is_some()
            || cap.report_id != 0
            || cap.is_range
            || cap.report_count != 1
            || cap.link_collection != link_collection
            || cap.link_usage_page != 1
            || cap.link_usage != link_usage
            || cap.is_alias
            || !cap.is_absolute
            || cap.bit_field != bit_field
            || cap.bit_size != bits
        {
            return None;
        }
        let (logical_min, logical_max, has_null) = if usage == 0x39 {
            if cap.logical_min != 1 || cap.logical_max != 8 || !cap.has_null {
                return None;
            }
            (1u32, 8u32, true)
        } else {
            if cap.logical_min != 0
                || (i64::from(cap.logical_max) != width_max(bits) && cap.logical_max != -1)
                || cap.has_null
            {
                return None;
            }
            (0u32, width_max(bits) as u32, false)
        };
        values.push(MappedValueCap {
            page: "0001".into(),
            usage: format!("{usage:04X}"),
            bits,
            logical_min,
            logical_max,
            has_null,
        });
    }
    Some(Descriptor {
        version: 1,
        usage_page: "0001".into(),
        usage: "0005".into(),
        input_report_bytes: REPORT_BYTES,
        output_report_bytes: 0,
        feature_report_bytes: 0,
        report_id: 0,
        button_page: "0009".into(),
        button_usage_min: 1,
        button_usage_max: 10,
        values,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ZValue {
    pub raw: u16,
    pub normalized: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Sample {
    /// Standard Xbox diagram bit layout: A/B/X/Y, LB/RB, View/Menu, LS/RS,
    /// dpad at bits 12..15. Bits 6/7 (independent LT/RT) and Home are never set.
    pub buttons: u16,
    /// X, Y, Rx, Ry normalized directly to -1..1 in the measured IG raw
    /// coordinate convention: raw 0 -> -1, 32768 -> 0, 65535 -> +1. The
    /// physical IG raw stream already has +Y down (matching the standard
    /// Gamepad/Canvas diagram); do not apply a second XInput-style inversion.
    pub axes: [f64; 4],
    pub hat: Option<u8>,
    pub z: ZValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RawSample {
    pub buttons: u16,
    pub x: u16,
    pub y: u16,
    pub z: u16,
    pub rx: u16,
    pub ry: u16,
    pub hat: Option<u8>,
}

fn axis(value: u16) -> f64 {
    // Match the project's existing XInput normalization: -32768 maps to
    // -1.0 and +32767 maps to +1.0, with zero at the raw centre 32768.
    let signed = i32::from(value) - 32768;
    let scale = if signed < 0 { 32768.0 } else { 32767.0 };
    (f64::from(signed) / scale).clamp(-1.0, 1.0)
}

fn hat_bits(hat: Option<u8>) -> u16 {
    const UP: u16 = 1 << 12;
    const DOWN: u16 = 1 << 13;
    const LEFT: u16 = 1 << 14;
    const RIGHT: u16 = 1 << 15;
    match hat {
        Some(1) => UP,
        Some(2) => UP | RIGHT,
        Some(3) => RIGHT,
        Some(4) => DOWN | RIGHT,
        Some(5) => DOWN,
        Some(6) => DOWN | LEFT,
        Some(7) => LEFT,
        Some(8) => UP | LEFT,
        _ => 0,
    }
}

fn standard_buttons(hid: u16, hat: Option<u8>) -> u16 {
    // Usages 1..6 stay at standard bits 0..5; usages 7..10 (View, Menu,
    // LS, RS) move from HID bits 6..9 to standard bits 8..11. Bits 6/7
    // remain clear because IG_0x cannot report independent LT/RT.
    let buttons = (hid & 0x003f) | ((hid & 0x03c0) << 2);
    buttons | hat_bits(hat)
}

impl Sample {
    pub(super) fn from_raw(raw: RawSample) -> Option<Self> {
        if raw.hat.is_some_and(|hat| !(1..=8).contains(&hat)) {
            return None;
        }
        Some(Self {
            buttons: standard_buttons(raw.buttons, raw.hat),
            axes: [axis(raw.x), axis(raw.y), axis(raw.rx), axis(raw.ry)],
            hat: raw.hat,
            z: ZValue {
                raw: raw.z,
                normalized: f64::from(raw.z) / 65535.0,
            },
        })
    }
}

struct Preparsed {
    raw: isize,
}
impl Preparsed {
    fn new(file: &OwnedHandle) -> Result<Self> {
        let mut raw = 0isize;
        ensure!(
            unsafe { HidD_GetPreparsedData(file.as_raw_handle(), &mut raw) },
            "无法读取 IG_0x HID 描述。"
        );
        Ok(Self { raw })
    }

    fn caps(&self) -> Result<HIDP_CAPS> {
        let mut caps = HIDP_CAPS::default();
        let status = unsafe { HidP_GetCaps(self.raw, &mut caps) };
        ensure!(status == HIDP_STATUS_SUCCESS, "IG_0x HID 描述无效。");
        Ok(caps)
    }

    fn facts(&self, caps: &HIDP_CAPS) -> Result<CapFacts> {
        let mut buttons = vec![HIDP_BUTTON_CAPS::default(); caps.NumberInputButtonCaps as usize];
        let mut button_len = caps.NumberInputButtonCaps;
        let status = unsafe {
            HidP_GetButtonCaps(HidP_Input, buttons.as_mut_ptr(), &mut button_len, self.raw)
        };
        ensure!(
            status == HIDP_STATUS_SUCCESS && button_len == caps.NumberInputButtonCaps,
            "无法读取 IG_0x 按钮描述。"
        );
        let button_caps = buttons
            .into_iter()
            .map(|cap| {
                let (is_range, usage_min, usage_max) = if cap.IsRange {
                    unsafe {
                        (
                            true,
                            cap.Anonymous.Range.UsageMin,
                            cap.Anonymous.Range.UsageMax,
                        )
                    }
                } else {
                    let usage = unsafe { cap.Anonymous.NotRange.Usage };
                    (false, usage, usage)
                };
                ButtonCapFact {
                    page: cap.UsagePage,
                    report_id: cap.ReportID,
                    is_range,
                    usage_min,
                    usage_max,
                    report_count: cap.ReportCount,
                    link_collection: cap.LinkCollection,
                    link_usage_page: cap.LinkUsagePage,
                    link_usage: cap.LinkUsage,
                    is_alias: cap.IsAlias,
                    bit_field: cap.BitField,
                    is_absolute: cap.IsAbsolute,
                }
            })
            .collect::<Vec<_>>();

        let mut values = vec![HIDP_VALUE_CAPS::default(); caps.NumberInputValueCaps as usize];
        let mut value_len = caps.NumberInputValueCaps;
        let status =
            unsafe { HidP_GetValueCaps(HidP_Input, values.as_mut_ptr(), &mut value_len, self.raw) };
        ensure!(
            status == HIDP_STATUS_SUCCESS && value_len == caps.NumberInputValueCaps,
            "无法读取 IG_0x 轴描述。"
        );
        let value_caps = values
            .into_iter()
            .map(|cap| {
                let (is_range, usage_min, usage_max) = if cap.IsRange {
                    unsafe {
                        (
                            true,
                            cap.Anonymous.Range.UsageMin,
                            cap.Anonymous.Range.UsageMax,
                        )
                    }
                } else {
                    let usage = unsafe { cap.Anonymous.NotRange.Usage };
                    (false, usage, usage)
                };
                ValueCapFact {
                    page: cap.UsagePage,
                    report_id: cap.ReportID,
                    is_range,
                    usage_min,
                    usage_max,
                    report_count: cap.ReportCount,
                    link_collection: cap.LinkCollection,
                    link_usage_page: cap.LinkUsagePage,
                    link_usage: cap.LinkUsage,
                    is_alias: cap.IsAlias,
                    is_absolute: cap.IsAbsolute,
                    bit_field: cap.BitField,
                    bit_size: cap.BitSize,
                    logical_min: cap.LogicalMin,
                    logical_max: cap.LogicalMax,
                    has_null: cap.HasNull,
                }
            })
            .collect::<Vec<_>>();
        Ok(CapFacts {
            usage_page: caps.UsagePage,
            usage: caps.Usage,
            input_report_bytes: caps.InputReportByteLength,
            output_report_bytes: caps.OutputReportByteLength,
            feature_report_bytes: caps.FeatureReportByteLength,
            button_caps,
            value_caps,
            max_button_usages: unsafe { HidP_MaxUsageListLength(HidP_Input, 9, self.raw) },
        })
    }
}
impl Drop for Preparsed {
    fn drop(&mut self) {
        unsafe {
            HidD_FreePreparsedData(self.raw);
        }
    }
}

fn attributes(file: &OwnedHandle) -> Option<(u16, u16)> {
    let mut attrs = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    unsafe { HidD_GetAttributes(file.as_raw_handle(), &mut attrs) }
        .then_some((attrs.VendorID, attrs.ProductID))
}

fn inspect_preparsed(file: &OwnedHandle) -> Result<(Preparsed, Descriptor)> {
    ensure!(
        attributes(file) == Some((flydigi::VENDOR, flydigi::PRODUCT)),
        "IG_0x 接口不是精确的 37D7:2501。"
    );
    let preparsed = Preparsed::new(file)?;
    let caps = preparsed.caps()?;
    let facts = preparsed.facts(&caps)?;
    let descriptor = descriptor_from_facts(&facts)
        .ok_or_else(|| anyhow::anyhow!("IG_0x HID 描述与已实测的 15 字节 GamePad 形态不一致。"))?;
    ensure!(
        valid_descriptor(&descriptor),
        "IG_0x HID 描述不是受支持的映射输入形态。"
    );
    Ok((preparsed, descriptor))
}

pub(super) fn inspect_handle(file: &OwnedHandle) -> Result<Descriptor> {
    Ok(inspect_preparsed(file)?.1)
}

fn usage_value(
    preparsed: &Preparsed,
    usage: u16,
    link_collection: u16,
    report: &[u8],
) -> Result<Option<u32>> {
    let mut value = 0u32;
    let status = unsafe {
        HidP_GetUsageValue(
            HidP_Input,
            1,
            link_collection,
            usage,
            &mut value,
            preparsed.raw,
            report.as_ptr(),
            report.len() as u32,
        )
    };
    if status == HIDP_STATUS_SUCCESS {
        return Ok(Some(value));
    }
    if usage == 0x39 && status == HIDP_STATUS_NULL {
        return Ok(None);
    }
    bail!("无法按 HID usage 解码 IG_0x 数值。")
}

fn valid_report_header(report_id: u8, report: &[u8]) -> bool {
    report_id == 0 && valid_report_len(report.len()) && report.first() == Some(&0)
}

fn decode_report(preparsed: &Preparsed, report_id: u8, report: &mut [u8]) -> Result<Sample> {
    // Windows HID report buffers always include a leading report ID byte.
    // For a descriptor without report IDs, that byte is zero; the observed
    // 15-byte IG_0x input buffer includes it (HIDP_CAPS.InputReportByteLength).
    ensure!(
        valid_report_header(report_id, report),
        "IG_0x 输入报告不是 Report ID 0 / 15 字节。"
    );
    let mut usages = [0u16; 10];
    let mut usage_len = usages.len() as u32;
    let status = unsafe {
        HidP_GetUsages(
            HidP_Input,
            9,
            0,
            usages.as_mut_ptr(),
            &mut usage_len,
            preparsed.raw,
            report.as_mut_ptr(),
            report.len() as u32,
        )
    };
    ensure!(
        (status == HIDP_STATUS_SUCCESS || status == HIDP_STATUS_USAGE_NOT_FOUND) && usage_len <= 10,
        "无法读取 IG_0x 按钮 usage。"
    );
    ensure!(
        status != HIDP_STATUS_USAGE_NOT_FOUND || usage_len == 0,
        "IG_0x 无按钮报告包含多余 usage。"
    );
    let buttons = buttons_from_usages(&usages[..usage_len as usize])
        .ok_or_else(|| anyhow::anyhow!("IG_0x 按钮 usage 超出范围或重复。"))?;
    let axis_value = |usage, link_collection| -> Result<u16> {
        let value = usage_value(preparsed, usage, link_collection, report)?
            .ok_or_else(|| anyhow::anyhow!("IG_0x 轴 usage 不可为空。"))?;
        ensure!(value <= 0xffff, "IG_0x 轴值超出 16 位范围。");
        Ok(value as u16)
    };
    let x = axis_value(0x30, 1)?;
    let y = axis_value(0x31, 1)?;
    let z = axis_value(0x32, 3)?;
    let rx = axis_value(0x33, 2)?;
    let ry = axis_value(0x34, 2)?;
    let hat = hat_from_value(usage_value(preparsed, 0x39, 0, report)?)
        .ok_or_else(|| anyhow::anyhow!("IG_0x Hat 值超出 4 位范围。"))?;
    Sample::from_raw(RawSample {
        buttons,
        x,
        y,
        z,
        rx,
        ry,
        hat,
    })
    .ok_or_else(|| anyhow::anyhow!("IG_0x Hat 值无效。"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MappedIdentity {
    pub device_id: String,
    pub container: [u8; 16],
    pub path: String,
    pub hid_instance: String,
    pub usb_instance: String,
    pub arrival: Option<u64>,
    pub usb_arrival: Option<u64>,
    pub descriptor: Descriptor,
    pub interface_group: flydigi::IgGroup,
    pub bus: capabilities::FlydigiBus,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Status {
    #[default]
    None,
    Valid,
    Timeout,
    Disconnected,
    Invalid,
    Busy,
}

fn retry_ms(status: Status) -> u64 {
    match status {
        Status::Timeout | Status::Invalid => RETRY_MS,
        Status::Disconnected | Status::Busy => DISCONNECTED_RETRY_MS,
        Status::None | Status::Valid => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Lookup {
    Cached {
        sample: Sample,
        age_ms: u64,
        refresh: bool,
    },
    Stale(u64),
    Busy,
    Timeout {
        retry_after_ms: u64,
    },
    Disconnected {
        retry_after_ms: u64,
    },
    Invalid {
        retry_after_ms: u64,
    },
    Start,
}

#[derive(Clone)]
struct Cached {
    sample: Sample,
    sampled_at: Instant,
    sequence: u64,
}

#[derive(Clone, Copy)]
struct Flight {
    token: u64,
    generation: u64,
}

#[derive(Default)]
pub(super) struct TargetState {
    current: Option<MappedIdentity>,
    generation: u64,
    cached: Option<Cached>,
    flight: Option<Flight>,
    status: Status,
    status_at: Option<Instant>,
    last_demand: Option<Instant>,
}

impl TargetState {
    fn retry_lookup(&self, now: Instant) -> Option<Lookup> {
        let status = self.status;
        let retry = retry_ms(status);
        if retry == 0 {
            return None;
        }
        let age = self
            .status_at
            .map(|at| now.saturating_duration_since(at).as_millis() as u64)
            .unwrap_or(u64::MAX);
        if age >= retry {
            return None;
        }
        let remaining = retry - age;
        Some(match status {
            Status::Timeout => Lookup::Timeout {
                retry_after_ms: remaining,
            },
            Status::Disconnected => Lookup::Disconnected {
                retry_after_ms: remaining,
            },
            Status::Invalid => Lookup::Invalid {
                retry_after_ms: remaining,
            },
            Status::Busy => Lookup::Busy,
            Status::None | Status::Valid => return None,
        })
    }

    pub(super) fn lookup(&mut self, now: Instant) -> Lookup {
        if let Some(cached) = self.cached.as_ref() {
            let age = now.saturating_duration_since(cached.sampled_at).as_millis() as u64;
            if age < FRESH_MS {
                // Keep returning the still-fresh cache while a proactive
                // single-flight read refreshes it. No poll means no worker.
                let refresh =
                    age >= REFRESH_MS && self.flight.is_none() && self.retry_lookup(now).is_none();
                return Lookup::Cached {
                    sample: cached.sample.clone(),
                    age_ms: age,
                    refresh,
                };
            }
            self.cached = None;
            return Lookup::Stale(age);
        }
        if self.flight.is_some() {
            if let Some(retry) = self.retry_lookup(now) {
                return retry;
            }
            return Lookup::Busy;
        }
        self.retry_lookup(now).unwrap_or(Lookup::Start)
    }

    // A new container/path/instance/arrival/descriptor identity immediately
    // invalidates old samples and prevents an in-flight read from being
    // accepted as the new device.
    pub(super) fn observe_identity(&mut self, identity: &MappedIdentity) {
        if self.current.as_ref() != Some(identity) {
            self.current = Some(identity.clone());
            self.generation = self.generation.wrapping_add(1);
            self.cached = None;
            self.status = Status::None;
            self.status_at = None;
            self.last_demand = None;
        }
    }

    pub(super) fn begin(&mut self, token: u64, now: Instant) -> bool {
        if self.flight.is_some() {
            return false;
        }
        self.flight = Some(Flight {
            token,
            generation: self.generation,
        });
        self.status = Status::None;
        self.status_at = Some(now);
        self.last_demand = Some(now);
        true
    }

    pub(super) fn demand(&mut self, now: Instant) {
        self.last_demand = Some(now);
    }

    fn worker_allowed(
        &self,
        identity: &MappedIdentity,
        token: u64,
        generation: u64,
        now: Instant,
    ) -> bool {
        self.current.as_ref() == Some(identity)
            && self.generation == generation
            && self
                .flight
                .is_some_and(|flight| flight.token == token && flight.generation == generation)
            && self
                .last_demand
                .is_some_and(|at| now.saturating_duration_since(at) < DEMAND_IDLE)
    }

    pub(super) fn confirm(
        &mut self,
        token: u64,
        identity: &MappedIdentity,
        now: Instant,
    ) -> Option<u64> {
        if self
            .flight
            .is_none_or(|flight| flight.token != token || flight.generation != self.generation)
            || self.current.as_ref() != Some(identity)
        {
            return None;
        }
        let generation = self.generation;
        self.status = Status::None;
        self.status_at = Some(now);
        Some(generation)
    }

    pub(super) fn accept(
        &mut self,
        token: u64,
        identity: &MappedIdentity,
        generation: u64,
        sample: Sample,
        sampled_at: Instant,
        now: Instant,
    ) -> bool {
        if self
            .flight
            .is_none_or(|flight| flight.token != token || flight.generation != generation)
            || self.generation != generation
            || self.current.as_ref() != Some(identity)
        {
            return false;
        }
        if sampled_at > now
            || self
                .cached
                .as_ref()
                .is_some_and(|c| sampled_at < c.sampled_at)
        {
            return false;
        }
        // sampled_at is the instant the HID read actually completed, before
        // the slower post-read identity/descriptor checks. A sample that
        // reaches acceptance after its TTL is never reported as fresh.
        if now.saturating_duration_since(sampled_at).as_millis() as u64 >= FRESH_MS {
            self.cached = None;
            self.status = Status::Timeout;
            self.status_at = Some(now);
            return false;
        }
        self.cached = Some(Cached {
            sample,
            sampled_at,
            sequence: NEXT_SAMPLE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
        });
        self.status = Status::Valid;
        self.status_at = Some(now);
        true
    }

    fn accept_for_worker(
        &mut self,
        token: u64,
        identity: &MappedIdentity,
        generation: u64,
        sample: Sample,
        sampled_at: Instant,
        now: Instant,
    ) -> bool {
        self.worker_allowed(identity, token, generation, now)
            && self.accept(token, identity, generation, sample, sampled_at, now)
    }

    pub(super) fn fail_confirmed(
        &mut self,
        token: u64,
        generation: u64,
        status: Status,
        now: Instant,
    ) -> bool {
        if self
            .flight
            .is_none_or(|flight| flight.token != token || flight.generation != generation)
            || self.generation != generation
        {
            return false;
        }
        // A timeout does not extend or erase the original sample age: the
        // cached value may still be returned only until its existing TTL.
        // Known disconnects and malformed/error caps clear it immediately.
        if status != Status::Timeout {
            self.cached = None;
        }
        self.status = status;
        self.status_at = Some(now);
        if status == Status::Disconnected {
            self.generation = self.generation.wrapping_add(1);
        }
        true
    }

    pub(super) fn fail_before_confirm(&mut self, token: u64, now: Instant) -> bool {
        if self
            .flight
            .is_none_or(|flight| flight.token != token || flight.generation != self.generation)
        {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.cached = None;
        self.status = Status::Disconnected;
        self.status_at = Some(now);
        true
    }

    pub(super) fn forget(&mut self, now: Instant) {
        self.current = None;
        self.generation = self.generation.wrapping_add(1);
        self.cached = None;
        self.status = Status::Disconnected;
        self.status_at = Some(now);
        self.last_demand = None;
    }

    fn release(&mut self, token: u64) {
        if self.flight.is_some_and(|flight| flight.token == token) {
            self.flight = None;
        }
    }
}

static TARGETS: LazyLock<Mutex<HashMap<String, TargetState>>> = LazyLock::new(Default::default);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static NEXT_SAMPLE_SEQUENCE: AtomicU64 = AtomicU64::new(1);

struct FlightLease {
    target: String,
    token: u64,
}
impl Lease for FlightLease {}
impl Drop for FlightLease {
    fn drop(&mut self) {
        if let Some(state) = TARGETS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get_mut(&self.target)
        {
            state.release(self.token);
        }
    }
}

fn worker(
    target: String,
    path: String,
    expected_identity: MappedIdentity,
    token: u64,
    lease: Arc<FlightLease>,
) {
    let fail_before_confirm = || {
        if let Some(state) = TARGETS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get_mut(&target)
        {
            state.fail_before_confirm(token, Instant::now());
        }
    };
    let verified = match flydigi::verify_ig(&path) {
        Some(verified) if verified.identity == expected_identity => verified,
        None => {
            fail_before_confirm();
            return;
        }
        Some(_) => {
            fail_before_confirm();
            return;
        }
    };
    let identity = verified.identity.clone();
    let generation = {
        let mut targets = TARGETS.lock().unwrap_or_else(|error| error.into_inner());
        let Some(state) = targets.get_mut(&target) else {
            return;
        };
        let Some(generation) = state.confirm(token, &expected_identity, Instant::now()) else {
            return;
        };
        generation
    };
    let fail = |status: Status| {
        if let Some(state) = TARGETS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get_mut(&target)
        {
            state.fail_confirmed(token, generation, status, Instant::now());
        }
    };
    let file = match discovery::open(&path, GENERIC_READ, true) {
        Ok(file) => file,
        Err(_) => {
            fail(Status::Busy);
            return;
        }
    };
    let (preparsed, descriptor) = match inspect_preparsed(&file) {
        Ok((preparsed, descriptor)) if descriptor == verified.descriptor => (preparsed, descriptor),
        _ => {
            fail(Status::Invalid);
            return;
        }
    };
    // Bound per-handle queued input when supported; no manufacturer command
    // or persistent device setting is involved. Flush pre-observation data.
    unsafe {
        let _ = HidD_SetNumInputBuffers(file.as_raw_handle(), 8);
        let _ = HidD_FlushQueue(file.as_raw_handle());
    }
    let mut request = match Request::new(&file, REPORT_BYTES, lease.clone()) {
        Ok(request) => request,
        Err(_) => {
            fail(Status::Invalid);
            return;
        }
    };
    if request.begin(false).is_err() {
        fail(Status::Disconnected);
        return;
    }
    let mut last_begin = Instant::now();
    let mut last_metadata = Instant::now();
    let mut last_full = Instant::now();
    let mut timed_out = false;
    loop {
        let allowed = {
            let mut targets = TARGETS.lock().unwrap_or_else(|error| error.into_inner());
            targets.get_mut(&target).is_some_and(|state| {
                state.worker_allowed(&identity, token, generation, Instant::now())
            })
        };
        if !allowed {
            return;
        }
        let now = Instant::now();
        if now.saturating_duration_since(last_metadata) >= Duration::from_millis(100) {
            last_metadata = now;
            if inspect_handle(&file).is_ok_and(|current| current == descriptor) {
                // continue with the original preparsed data: exact descriptor
                // is independently reacquired and checked on this same handle.
            } else {
                fail(Status::Disconnected);
                return;
            }
        }
        if now.saturating_duration_since(last_full) >= Duration::from_millis(250) {
            last_full = now;
            match flydigi::verify_ig(&path) {
                Some(after)
                    if after.identity == identity && after.descriptor == verified.descriptor => {}
                _ => {
                    fail(Status::Disconnected);
                    return;
                }
            }
        }
        match request.wait_exact(20) {
            Ok(Some(data)) => {
                let completed = Instant::now();
                let mut report = [0u8; REPORT_BYTES as usize];
                report.copy_from_slice(data);
                let sample = match decode_report(&preparsed, descriptor.report_id, &mut report) {
                    Ok(sample) => sample,
                    Err(_) => {
                        fail(Status::Invalid);
                        return;
                    }
                };
                let accepted = {
                    let mut targets = TARGETS.lock().unwrap_or_else(|error| error.into_inner());
                    targets.get_mut(&target).is_some_and(|state| {
                        state.accept_for_worker(
                            token,
                            &identity,
                            generation,
                            sample,
                            completed,
                            Instant::now(),
                        )
                    })
                };
                if !accepted {
                    return;
                }
                timed_out = false;
                if request.begin(false).is_err() {
                    fail(Status::Disconnected);
                    return;
                }
                last_begin = Instant::now();
            }
            Ok(None) => {
                if !timed_out && last_begin.elapsed().as_millis() >= u128::from(READ_TIMEOUT_MS) {
                    timed_out = true;
                    fail(Status::Timeout);
                }
                // The same overlapped request remains pending. Never begin a
                // second request while this one has not completed.
            }
            Err(_) => {
                fail(Status::Invalid);
                return;
            }
        }
    }
}

fn message(state: &str, interface_group: &str) -> String {
    let text = match state {
        "valid" => "只读映射输入已连接（固件映射，不是物理原始按键）。",
        "waiting" => "正在等待只读输入报告。",
        "busy" => "读取或取消 drain 正在进行，请稍后重试。",
        "timeout" => "只读输入在限定时间内没有收到报告。",
        "disconnected" => "接口身份已变化、断开或不再通过严格实体校验。",
        "invalid" => "报告、长度或描述形态不符合已验证模型，样本已丢弃。",
        "stale" => "样本已超过 250ms，已清除。",
        _ => "只读输入不可用。",
    };
    format!("{interface_group} {text}")
}

fn response(
    device_id: &str,
    interface_group: &str,
    state: &str,
    sample: Option<(&Sample, u64)>,
    retry_after_ms: u64,
) -> Value {
    let available = sample.is_some();
    let mut report = json!({
        "deviceId": device_id,
        "source": SOURCE,
        "interfaceGroup": interface_group,
        "available": available,
        "state": state,
        "message": message(state, interface_group),
        "lastValidAgeMs": sample.map(|(_, age)| age),
        "retryAfterMs": retry_after_ms,
        "physicalBindingVerified": false,
        "mappedPhysicalBindingVerified": true,
        "outputVerified": false,
        "buttons": null,
        "axes": null,
        "hat": null,
        "z": null,
        "triggers": null,
        "extraButtons": null
    });
    if let Some((sample, _)) = sample {
        report["buttons"] = json!(sample.buttons);
        report["axes"] = json!(sample.axes);
        report["hat"] = json!(sample.hat);
        report["z"] = json!(sample.z.raw);
    }
    report
}

fn unavailable(device_id: &str, interface_group: &str, state: &str, retry_after_ms: u64) -> Value {
    response(device_id, interface_group, state, None, retry_after_ms)
}

fn mapped_transport_matches(device: &Value, bus: capabilities::FlydigiBus) -> bool {
    let transport = match bus {
        capabilities::FlydigiBus::Wired => "usb",
        capabilities::FlydigiBus::Wireless => "receiver",
        capabilities::FlydigiBus::Unknown => return false,
    };
    device["transport"] == transport
        && device["hardwareCapabilities"]["evidence"]["transport"] == transport
}

pub(super) fn read(device: &Value) -> Result<Value> {
    if device["brand"] != "flydigi"
        || device["provider"] != "flydigi"
        || device["access"] != "readonly"
        || device["pid"] != "2501"
        || device["vendorId"] != "37D7"
        || device["sessionAttached"] == true
        || device["outputVerified"] != false
        || device["mappedPhysicalBindingVerified"] != true
        || device["mappedInput"]["source"] != SOURCE
        || device["mappedInput"]["mappedPhysicalBindingVerified"] != true
        || device["hardwareCapabilities"]["model"]["brand"] != "flydigi"
        || device["hardwareCapabilities"]["model"]["code"] != "APEX5"
        || device["hardwareCapabilities"]["mappedInput"]["source"] != SOURCE
        || device["hardwareCapabilities"]["mappedInput"]["mappedPhysicalBindingVerified"] != true
        || device["hardwareCapabilities"]["output"]["applicationEligible"] != false
        || device["hardwareCapabilities"]["output"]["hardwareVerified"] != false
        || device["hardwareCapabilities"]["evidence"]["physicalBinding"] != "unverified"
        || device["hardwareCapabilities"]["evidence"]["sessionAttached"] == true
    {
        return Ok(Value::Null);
    }
    let Ok(evidence) =
        serde_json::from_value::<capabilities::MappedInputEvidence>(device["mappedInput"].clone())
    else {
        return Ok(Value::Null);
    };
    let Ok(capability_evidence) = serde_json::from_value::<capabilities::MappedInputEvidence>(
        device["hardwareCapabilities"]["mappedInput"].clone(),
    ) else {
        return Ok(Value::Null);
    };
    if !evidence.mapped_physical_binding_verified
        || evidence.source != SOURCE
        || capability_evidence != evidence
        || !evidence.descriptor.as_ref().is_some_and(valid_descriptor)
    {
        return Ok(Value::Null);
    }
    let Some(id) = device["id"].as_str() else {
        return Ok(Value::Null);
    };
    let Some(container) = device["containerId"]
        .as_str()
        .and_then(flydigi::parse_container)
    else {
        return Ok(Value::Null);
    };
    if catalog::flydigi_id(&container) != id {
        return Ok(Value::Null);
    }
    let Some(path) = device["mappedPath"].as_str() else {
        return Ok(Value::Null);
    };
    let Some(interface_group) = flydigi::ig_group_of_path(path) else {
        return Ok(Value::Null);
    };
    let group_text = interface_group.as_str();
    if evidence.interface_group.as_deref() != Some(group_text.as_str())
        || capability_evidence.interface_group.as_deref() != Some(group_text.as_str())
    {
        return Ok(Value::Null);
    }
    // A cache hit only needs the direct CM chain/arrival plus live HID
    // metadata, not a full USB/PnP enumeration on every 25ms HTTP poll.
    // Starting a new read still goes through the full worker verification.
    let known_identity = TARGETS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(id)
        .is_some_and(|state| state.current.is_some());
    let observed = if known_identity {
        flydigi::verify_ig_light(path)
    } else {
        flydigi::verify_ig(path)
    };
    let Some(observed) = observed else {
        forget(id);
        return Ok(unavailable(id, &group_text, "disconnected", 16));
    };
    if observed.identity.device_id != id
        || observed.identity.container != container
        || observed.identity.interface_group != interface_group
        || !mapped_transport_matches(device, observed.identity.bus)
        || !observed.identity.path.eq_ignore_ascii_case(path)
        || !evidence
            .descriptor
            .as_ref()
            .is_some_and(|descriptor| *descriptor == observed.descriptor)
    {
        forget(id);
        return Ok(Value::Null);
    }
    let now = Instant::now();
    let (lookup, start, sequence) = {
        let mut targets = TARGETS.lock().unwrap_or_else(|error| error.into_inner());
        let state = targets.entry(id.to_owned()).or_default();
        state.observe_identity(&observed.identity);
        state.demand(now);
        let result = match state.lookup(now) {
            Lookup::Cached {
                sample,
                age_ms,
                refresh,
            } => {
                let start = if refresh {
                    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
                    state
                        .begin(token, now)
                        .then(|| (token, observed.identity.clone()))
                } else {
                    None
                };
                (
                    Lookup::Cached {
                        sample,
                        age_ms,
                        refresh: false,
                    },
                    start,
                )
            }
            Lookup::Start => {
                let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
                if state.begin(token, now) {
                    (Lookup::Start, Some((token, observed.identity.clone())))
                } else {
                    (Lookup::Busy, None)
                }
            }
            other => (other, None),
        };
        (
            result.0,
            result.1,
            state.cached.as_ref().map(|c| c.sequence),
        )
    };
    if let Some((token, expected_identity)) = start
        && !spawn_worker(id, path, expected_identity, token)
        && matches!(&lookup, Lookup::Start)
    {
        return Ok(unavailable(id, &group_text, "busy", 16));
    }
    match lookup {
        Lookup::Cached { sample, age_ms, .. } => {
            let mut value = response(id, &group_text, "valid", Some((&sample, age_ms)), 16);
            value["sampleSequence"] = json!(sequence);
            Ok(value)
        }
        Lookup::Stale(age) => {
            let mut value = response(id, &group_text, "stale", None, 16);
            value["lastValidAgeMs"] = json!(age);
            Ok(value)
        }
        Lookup::Busy => Ok(unavailable(id, &group_text, "busy", 16)),
        Lookup::Timeout { retry_after_ms } => {
            Ok(unavailable(id, &group_text, "timeout", retry_after_ms))
        }
        Lookup::Disconnected { retry_after_ms } => {
            Ok(unavailable(id, &group_text, "disconnected", retry_after_ms))
        }
        Lookup::Invalid { retry_after_ms } => {
            Ok(unavailable(id, &group_text, "invalid", retry_after_ms))
        }
        Lookup::Start => Ok(unavailable(id, &group_text, "waiting", 16)),
    }
}

fn spawn_worker(id: &str, path: &str, expected_identity: MappedIdentity, token: u64) -> bool {
    let lease = Arc::new(FlightLease {
        target: id.to_owned(),
        token,
    });
    let target = id.to_owned();
    let path = path.to_owned();
    let lease_for_worker = lease.clone();
    if thread::Builder::new()
        .name("flydigi-ig".into())
        .spawn(move || worker(target, path, expected_identity, token, lease_for_worker))
        .is_err()
    {
        drop(lease);
        return false;
    }
    true
}

pub(super) fn forget(id: &str) {
    if let Some(state) = TARGETS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get_mut(id)
    {
        state.forget(Instant::now());
    }
}

pub(super) fn retain(active: &[String]) {
    TARGETS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retain(|id, state| {
            let live = active.contains(id);
            if !live {
                state.forget(Instant::now());
            }
            live || state.flight.is_some()
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_transport_must_match_both_device_evidence_layers() {
        let mut device =
            json!({"transport":"usb","hardwareCapabilities":{"evidence":{"transport":"usb"}}});
        assert!(mapped_transport_matches(
            &device,
            capabilities::FlydigiBus::Wired
        ));
        assert!(!mapped_transport_matches(
            &device,
            capabilities::FlydigiBus::Wireless
        ));
        device["transport"] = json!("receiver");
        assert!(!mapped_transport_matches(
            &device,
            capabilities::FlydigiBus::Wired
        ));
        assert!(!mapped_transport_matches(
            &device,
            capabilities::FlydigiBus::Wireless
        ));
        device["hardwareCapabilities"]["evidence"]["transport"] = json!("receiver");
        assert!(mapped_transport_matches(
            &device,
            capabilities::FlydigiBus::Wireless
        ));
        assert!(!mapped_transport_matches(
            &device,
            capabilities::FlydigiBus::Unknown
        ));
    }
    use serde_json::json;
    use std::time::Duration;

    fn identity(path: &str, container: [u8; 16], arrival: u64) -> MappedIdentity {
        MappedIdentity {
            device_id: catalog::flydigi_id(&container),
            container,
            path: path.into(),
            hid_instance: r"HID\VID_37D7&PID_2501&IG_00\test".into(),
            usb_instance: r"USB\VID_37D7&PID_2501\test".into(),
            arrival: Some(arrival),
            usb_arrival: Some(arrival),
            descriptor: expected_descriptor(),
            interface_group: flydigi::IgGroup::parse("IG_00").unwrap(),
            bus: capabilities::FlydigiBus::Wireless,
        }
    }

    fn raw() -> RawSample {
        RawSample {
            buttons: 0,
            x: 32768,
            y: 32768,
            z: 0,
            rx: 32768,
            ry: 32768,
            hat: None,
        }
    }

    fn sample() -> Sample {
        Sample::from_raw(raw()).unwrap()
    }

    #[test]
    fn canonical_descriptor_is_exact_and_width_aware() {
        let descriptor = expected_descriptor();
        assert!(valid_descriptor(&descriptor));
        assert_eq!(descriptor.input_report_bytes, 15);
        assert_eq!(descriptor.output_report_bytes, 0);
        assert_eq!(descriptor.report_id, 0);
        assert_eq!(descriptor.button_usage_min, 1);
        assert_eq!(descriptor.button_usage_max, 10);
        assert_eq!(descriptor.values.len(), 6);
        assert_eq!(descriptor.values[0].logical_max, 65535);
        assert_eq!(descriptor.values[5].usage, "0039");
        assert_eq!(descriptor.values[5].bits, 4);
        assert_eq!(descriptor.values[5].logical_max, 8);
        assert!(descriptor.values[5].has_null);
    }

    #[test]
    fn value_and_hat_mapping_follow_the_public_xusb_table() {
        let s = Sample::from_raw(RawSample {
            buttons: 0x3ff,
            x: 0,
            y: 65535,
            z: 65535,
            rx: 65535,
            ry: 0,
            hat: Some(1),
        })
        .unwrap();
        assert_eq!(s.buttons, 0x003f | (0x03c0 << 2) | 0x1000);
        assert_eq!(s.axes, [-1.0, 1.0, 1.0, -1.0]);
        assert_eq!(s.z.raw, 65535);
        assert_eq!(s.z.normalized, 1.0);
        for (hat, bits) in [
            (1, 0x1000),
            (2, 0x9000),
            (3, 0x8000),
            (4, 0xa000),
            (5, 0x2000),
            (6, 0x6000),
            (7, 0x4000),
            (8, 0x5000),
        ] {
            let s = Sample::from_raw(RawSample {
                hat: Some(hat),
                ..raw()
            })
            .unwrap();
            assert_eq!(s.buttons, bits, "hat {hat}");
        }
        let centered = Sample::from_raw(raw()).unwrap();
        assert_eq!(centered.buttons, 0);
        assert_eq!(centered.axes, [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(centered.hat, None);
        assert_eq!(centered.z.raw, 0);
        assert!(
            Sample::from_raw(RawSample {
                hat: Some(0),
                ..raw()
            })
            .is_none()
        );
        assert!(
            Sample::from_raw(RawSample {
                hat: Some(9),
                ..raw()
            })
            .is_none()
        );
    }

    #[test]
    fn z_is_a_combined_trigger_value_and_never_splits_into_lt_rt() {
        for z in [0, 1, 32768, 65535] {
            let s = Sample::from_raw(RawSample { z, ..raw() }).unwrap();
            assert_eq!(
                s.buttons & 0x00c0,
                0,
                "independent LT/RT bits must stay clear"
            );
            assert_eq!(s.z.raw, z);
            assert!((s.z.normalized - f64::from(z) / 65535.0).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn usage_hat_report_length_and_axis_boundaries_are_strict() {
        assert_eq!(buttons_from_usages(&[]), Some(0));
        assert_eq!(
            buttons_from_usages(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
            Some(0x3ff)
        );
        for bad in [&[0][..], &[11][..], &[1, 1][..], &[10, 10][..]] {
            assert_eq!(buttons_from_usages(bad), None, "{bad:?}");
        }
        assert_eq!(hat_from_value(None), Some(None));
        for hat in 1..=8 {
            assert_eq!(hat_from_value(Some(hat)), Some(Some(hat as u8)));
        }
        for hat in [0, 9, 10, 15] {
            assert_eq!(hat_from_value(Some(hat)), Some(None), "{hat}");
        }
        assert_eq!(hat_from_value(Some(16)), None);
        assert_eq!(hat_from_value(Some(u32::MAX)), None);
        assert!(valid_report_len(15));
        assert!(valid_report_header(0, &[0; 15]));
        assert!(!valid_report_header(1, &[0; 15]));
        assert!(!valid_report_header(0, &[0; 14]));
        let mut wrong_id = [0; 15];
        wrong_id[0] = 1;
        assert!(!valid_report_header(0, &wrong_id));
        let mut button_data = [0; 15];
        button_data[1] = 0xff;
        assert!(valid_report_header(0, &button_data));
        for len in [0, 14, 16, 255] {
            assert!(!valid_report_len(len), "{len}");
        }
        let low = Sample::from_raw(RawSample {
            buttons: 0,
            x: 0,
            y: 65535,
            z: 0,
            rx: 32768,
            ry: 32768,
            hat: None,
        })
        .unwrap();
        assert_eq!(low.axes, [-1.0, 1.0, 0.0, 0.0]);
        let high = Sample::from_raw(RawSample {
            buttons: 0,
            x: 65535,
            y: 0,
            z: 65535,
            rx: 0,
            ry: 65535,
            hat: Some(8),
        })
        .unwrap();
        assert_eq!(high.axes, [1.0, -1.0, -1.0, 1.0]);
        assert_eq!(high.z.raw, 65535);
        assert_eq!(high.z.normalized, 1.0);
    }

    #[test]
    fn wrong_report_lengths_buttons_values_and_caps_are_rejected() {
        let good = raw();
        assert!(Sample::from_raw(good).is_some());
        assert!(
            Sample::from_raw(RawSample {
                hat: Some(9),
                ..raw()
            })
            .is_none()
        );
        let mut report = vec![0u8; REPORT_BYTES as usize];
        assert_eq!(report.len(), 15);
        report.pop();
        assert_ne!(report.len(), 15);
        assert!(raw().buttons & !0x03ff == 0);
        assert!(standard_buttons(0x3ff, Some(5)) & 0x00c0 == 0);
        let mut facts = CapFacts {
            usage_page: 1,
            usage: 5,
            input_report_bytes: 15,
            output_report_bytes: 0,
            feature_report_bytes: 0,
            max_button_usages: 10,
            button_caps: vec![ButtonCapFact {
                page: 9,
                is_range: true,
                usage_min: 1,
                usage_max: 10,
                report_count: 1,
                link_usage_page: 1,
                link_usage: 5,
                bit_field: 0x0002,
                is_absolute: true,
                ..Default::default()
            }],
            value_caps: vec![],
        };
        for (
            usage,
            bits,
            logical_min,
            logical_max,
            has_null,
            link_collection,
            link_usage,
            bit_field,
        ) in [
            (0x30, 16, 0, -1, false, 1, 0, 0x0002),
            (0x31, 16, 0, 65535, false, 1, 0, 0x0002),
            (0x32, 16, 0, -1, false, 3, 0, 0x0002),
            (0x33, 16, 0, -1, false, 2, 0, 0x0002),
            (0x34, 16, 0, -1, false, 2, 0, 0x0002),
            (0x39, 4, 1, 8, true, 0, 5, 0x0042),
        ] {
            facts.value_caps.push(ValueCapFact {
                page: 1,
                usage_min: usage,
                usage_max: usage,
                report_count: 1,
                link_collection,
                link_usage_page: 1,
                link_usage,
                is_absolute: true,
                bit_field,
                bit_size: bits,
                logical_min,
                logical_max,
                has_null,
                ..Default::default()
            });
        }
        assert_eq!(descriptor_from_facts(&facts), Some(expected_descriptor()));
        for mutate in [
            (|f: &mut CapFacts| f.input_report_bytes = 16) as fn(&mut CapFacts),
            |f| f.output_report_bytes = 1,
            |f| f.usage = 4,
            |f| f.button_caps[0].report_id = 1,
            |f| f.button_caps[0].report_count = 10,
            |f| f.button_caps[0].bit_field = 0,
            |f| f.button_caps[0].link_collection = 1,
            |f| f.button_caps[0].usage_max = 11,
            |f| f.value_caps[0].bit_size = 8,
            |f| f.value_caps[0].logical_max = 32767,
            |f| f.value_caps[0].link_collection = 0,
            |f| f.value_caps[0].link_usage = 5,
            |f| f.value_caps[0].bit_field = 0,
            |f| f.value_caps[0].report_count = 10,
            |f| f.value_caps[5].has_null = false,
            |f| f.value_caps[5].logical_max = 7,
            |f| f.value_caps[2].report_id = 2,
            |f| f.max_button_usages = 11,
            |f| {
                f.value_caps.pop();
            },
        ] {
            let mut bad = facts.clone();
            mutate(&mut bad);
            assert!(descriptor_from_facts(&bad).is_none());
        }
    }

    #[test]
    fn cache_is_bounded_to_250ms_and_stale_is_explicit() {
        let now = Instant::now();
        let identity = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut state = TargetState::default();
        state.observe_identity(&identity);
        assert!(state.begin(1, now));
        let generation = state.confirm(1, &identity, now).unwrap();
        assert!(state.accept(1, &identity, generation, sample(), now, now));
        state.release(1);
        assert!(matches!(
            state.lookup(now + Duration::from_millis(249)),
            Lookup::Cached { age_ms: 249, .. }
        ));
        assert!(matches!(
            state.lookup(now + Duration::from_millis(250)),
            Lookup::Stale(250)
        ));
        assert_eq!(
            state.lookup(now + Duration::from_millis(250)),
            Lookup::Start
        );
    }

    #[test]
    fn cache_prefetches_after_refresh_window_and_keeps_single_flight() {
        let now = Instant::now();
        let identity = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut state = TargetState::default();
        state.observe_identity(&identity);
        assert!(state.begin(1, now));
        let generation = state.confirm(1, &identity, now).unwrap();
        assert!(state.accept(1, &identity, generation, sample(), now, now));
        state.release(1);

        let refresh_at = now + Duration::from_millis(50);
        assert!(matches!(
            state.lookup(refresh_at),
            Lookup::Cached {
                age_ms: 50,
                refresh: true,
                ..
            }
        ));
        assert!(state.begin(2, refresh_at));
        assert!(matches!(
            state.lookup(refresh_at + Duration::from_millis(25)),
            Lookup::Cached {
                age_ms: 75,
                refresh: false,
                ..
            }
        ));
        let generation = state.confirm(2, &identity, refresh_at).unwrap();
        let completed = now + Duration::from_millis(70);
        assert!(state.accept(
            2,
            &identity,
            generation,
            sample(),
            completed,
            now + Duration::from_millis(80)
        ));
        state.release(2);
        assert!(matches!(
            state.lookup(now + Duration::from_millis(80)),
            Lookup::Cached {
                age_ms: 10,
                refresh: true,
                ..
            }
        ));
    }

    #[test]
    fn timeout_preserves_the_original_ttl_and_never_extends_freshness() {
        let now = Instant::now();
        let identity = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut state = TargetState::default();
        state.observe_identity(&identity);
        assert!(state.begin(1, now));
        let generation = state.confirm(1, &identity, now).unwrap();
        assert!(state.accept(1, &identity, generation, sample(), now, now));
        state.release(1);
        let refresh_at = now + Duration::from_millis(50);
        assert!(state.begin(2, refresh_at));
        let generation = state.confirm(2, &identity, refresh_at).unwrap();
        assert!(state.fail_confirmed(
            2,
            generation,
            Status::Timeout,
            now + Duration::from_millis(170)
        ));
        assert!(matches!(
            state.lookup(now + Duration::from_millis(170)),
            Lookup::Cached { age_ms: 170, .. }
        ));
        assert!(matches!(
            state.lookup(now + Duration::from_millis(250)),
            Lookup::Stale(250)
        ));
        state.release(2);
        assert!(matches!(
            state.lookup(now + Duration::from_millis(251)),
            Lookup::Timeout { .. } | Lookup::Start
        ));
    }

    #[test]
    fn sample_that_reaches_acceptance_after_ttl_is_never_fresh() {
        let now = Instant::now();
        let identity = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut state = TargetState::default();
        state.observe_identity(&identity);
        assert!(state.begin(1, now));
        let generation = state.confirm(1, &identity, now).unwrap();
        assert!(!state.accept(
            1,
            &identity,
            generation,
            sample(),
            now,
            now + Duration::from_millis(250)
        ));
        assert!(matches!(
            state.lookup(now + Duration::from_millis(250)),
            Lookup::Timeout { .. }
        ));
        state.release(1);
    }

    #[test]
    fn descriptor_change_invalidates_cached_sample_and_late_confirm() {
        let now = Instant::now();
        let first = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut changed = first.clone();
        changed.descriptor.values[0].logical_max = 65534;
        let mut state = TargetState::default();
        state.observe_identity(&first);
        assert!(state.begin(1, now));
        let generation = state.confirm(1, &first, now).unwrap();
        assert!(state.accept(1, &first, generation, sample(), now, now));
        state.release(1);
        state.observe_identity(&changed);
        assert_eq!(state.lookup(now), Lookup::Start);
        assert!(state.begin(2, now));
        assert!(state.confirm(2, &first, now).is_none());
    }

    #[test]
    fn stale_worker_cannot_overwrite_a_newer_generation_status() {
        let now = Instant::now();
        let first = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let replug = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 8);
        let mut state = TargetState::default();
        state.observe_identity(&first);
        assert!(state.begin(1, now));
        state.observe_identity(&replug);
        assert!(!state.fail_before_confirm(1, now));
        assert!(matches!(state.lookup(now), Lookup::Busy));
        state.release(1);
        assert!(matches!(state.lookup(now), Lookup::Start));
    }

    #[test]
    fn single_flight_prevents_stacked_reads_and_keeps_drain_lease() {
        let now = Instant::now();
        let identity = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut state = TargetState::default();
        state.observe_identity(&identity);
        assert!(state.begin(1, now));
        assert!(!state.begin(2, now));
        let generation = state.confirm(1, &identity, now).unwrap();
        assert_eq!(state.lookup(now), Lookup::Busy);
        assert!(state.fail_confirmed(1, generation, Status::Timeout, now));
        assert!(matches!(
            state.lookup(now + Duration::from_millis(10)),
            Lookup::Timeout { .. }
        ));
        // The flight token stays until the lease drops, even after timeout.
        assert!(!state.begin(2, now));
        state.release(1);
        assert!(state.begin(2, now));
        assert!(matches!(state.lookup(now), Lookup::Busy));
    }

    #[test]
    fn path_or_instance_generation_changes_drop_late_results_and_old_samples() {
        let now = Instant::now();
        let first = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let replug = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 8);
        let moved = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#two", [1; 16], 8);
        let mut group_changed = first.clone();
        group_changed.interface_group = flydigi::IgGroup::parse("IG_02").unwrap();
        group_changed.path = r"\\?\hid#vid_37d7&pid_2501&ig_02#one".into();
        group_changed.hid_instance = r"HID\VID_37D7&PID_2501&IG_02\one".into();
        let mut state = TargetState::default();
        state.observe_identity(&first);
        assert!(state.begin(1, now));
        let generation = state.confirm(1, &first, now).unwrap();
        assert!(state.accept(1, &first, generation, sample(), now, now));
        state.release(1);

        // Same-ID replug and a changed path both discard the old sample.
        state.observe_identity(&replug);
        assert_eq!(state.lookup(now), Lookup::Start);
        state.observe_identity(&moved);
        assert_eq!(state.lookup(now), Lookup::Start);
        state.observe_identity(&group_changed);
        assert_eq!(state.lookup(now), Lookup::Start);
        state.observe_identity(&replug);
        assert!(state.begin(2, now));
        let generation = state.confirm(2, &replug, now).unwrap();
        state.forget(now);
        assert!(!state.accept(2, &replug, generation, sample(), now, now));
        assert!(state.lookup(now).is_stale_or_disconnected());
        state.release(2);
    }

    #[test]
    fn identity_change_or_forget_while_in_flight_rejects_old_generation() {
        let now = Instant::now();
        let first = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let replug = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 8);
        let mut state = TargetState::default();
        state.observe_identity(&first);
        assert!(state.begin(1, now));
        // A same-ID/same-path reinsertion changes the arrival generation.
        state.observe_identity(&replug);
        assert!(state.confirm(1, &replug, now).is_none());
        assert!(matches!(state.lookup(now), Lookup::Busy));
        state.release(1);
        assert!(state.begin(2, now));
        assert!(state.confirm(2, &replug, now).is_some());
        state.forget(now);
        assert!(state.confirm(2, &replug, now).is_none());
        assert!(matches!(state.lookup(now), Lookup::Disconnected { .. }));
    }

    #[test]
    fn busy_waiting_and_timeout_are_distinct_without_zero_data() {
        let now = Instant::now();
        let identity = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut state = TargetState::default();
        state.observe_identity(&identity);
        assert!(matches!(state.lookup(now), Lookup::Start));
        assert!(state.begin(1, now));
        assert!(matches!(state.lookup(now), Lookup::Busy));
        let generation = state.confirm(1, &identity, now).unwrap();
        assert!(state.fail_confirmed(1, generation, Status::Timeout, now));
        assert!(matches!(state.lookup(now), Lookup::Timeout { .. }));
        state.release(1);
        assert!(matches!(state.lookup(now), Lookup::Timeout { .. }));
        assert!(matches!(
            state.lookup(now + Duration::from_millis(120)),
            Lookup::Start
        ));
        let waiting = unavailable("device", "IG_00", "waiting", 25);
        assert_eq!(waiting["available"], false);
        assert_eq!(waiting["lastValidAgeMs"], Value::Null);
        assert_eq!(waiting["axes"], Value::Null);
    }

    #[test]
    fn valid_response_carries_the_sample_but_never_independent_triggers() {
        let sample = sample();
        let value = response("device", "IG_00", "valid", Some((&sample, 42)), 25);
        assert_eq!(value["available"], true);
        assert_eq!(value["state"], "valid");
        assert_eq!(value["interfaceGroup"], "IG_00");
        assert_eq!(value["lastValidAgeMs"], 42);
        assert_eq!(value["buttons"], sample.buttons);
        assert_eq!(value["axes"], json!(sample.axes));
        assert_eq!(value["hat"], json!(sample.hat));
        assert_eq!(value["z"], sample.z.raw);
        assert_eq!(value["triggers"], Value::Null);
        assert_eq!(value["extraButtons"], Value::Null);
        assert_eq!(value["outputVerified"], false);
        assert_eq!(value["physicalBindingVerified"], false);
        assert_eq!(value["mappedPhysicalBindingVerified"], true);
        let wired = response("device", "IG_02", "valid", Some((&sample, 42)), 25);
        assert_eq!(wired["interfaceGroup"], "IG_02");
        assert!(wired["message"].as_str().unwrap().contains("IG_02"));
        for state in [
            "waiting",
            "busy",
            "timeout",
            "disconnected",
            "invalid",
            "stale",
        ] {
            let value = unavailable("device", "IG_00", state, 25);
            assert_eq!(value["available"], false, "{state}");
            assert_eq!(value["lastValidAgeMs"], Value::Null, "{state}");
            assert_eq!(value["buttons"], Value::Null, "{state}");
            assert_eq!(value["axes"], Value::Null, "{state}");
            assert_eq!(value["hat"], Value::Null, "{state}");
            assert_eq!(value["z"], Value::Null, "{state}");
        }
    }

    trait LookupTest {
        fn is_stale_or_disconnected(&self) -> bool;
    }
    impl LookupTest for Lookup {
        fn is_stale_or_disconnected(&self) -> bool {
            matches!(self, Lookup::Disconnected { .. } | Lookup::Stale(_))
        }
    }

    #[test]
    fn disconnected_and_invalid_states_are_distinct_and_do_not_return_zero_data() {
        let now = Instant::now();
        let identity = identity(r"\\?\hid#vid_37d7&pid_2501&ig_00#one", [1; 16], 7);
        let mut state = TargetState::default();
        state.forget(now);
        assert!(matches!(state.lookup(now), Lookup::Disconnected { .. }));
        assert!(matches!(
            state.lookup(now + Duration::from_millis(300)),
            Lookup::Start
        ));
        state.observe_identity(&identity);
        assert!(state.begin(1, now));
        let generation = state.confirm(1, &identity, now).unwrap();
        assert!(state.fail_confirmed(1, generation, Status::Invalid, now));
        assert!(matches!(state.lookup(now), Lookup::Invalid { .. }));
        let value = unavailable("device", "IG_00", "invalid", 100);
        assert_eq!(value["available"], false);
        assert_eq!(value["buttons"], Value::Null);
        assert_eq!(value["axes"], Value::Null);
        assert_eq!(value["z"], Value::Null);
        assert_eq!(value["triggers"], Value::Null);
    }

    #[test]
    fn static_evidence_is_rejected_unless_verified() {
        let mut device = json!({
            "id":"x","containerId":"01".repeat(16),
            "brand":"flydigi","provider":"flydigi","access":"readonly","pid":"2501",
            "vendorId":"37D7","outputVerified":false,
            "input":true,"inputObserved":true,"sessionAttached":false,
            "mappedPath":r"\\?\hid#vid_37d7&pid_2501&ig_00#one",
            "mappedPhysicalBindingVerified":true,
            "mappedInput":{"source":SOURCE,"mappedPhysicalBindingVerified":true,"interfaceGroup":"IG_00","descriptor":expected_descriptor()},
            "hardwareCapabilities":{
                "model":{"brand":"flydigi","code":"APEX5"},
                "mappedInput":{"source":SOURCE,"mappedPhysicalBindingVerified":true,"interfaceGroup":"IG_00","descriptor":expected_descriptor()},
                "output":{"applicationEligible":false,"hardwareVerified":false},
                "evidence":{"physicalBinding":"unverified","inputObserved":true,"sessionAttached":false}
            }
        });
        device["mappedPhysicalBindingVerified"] = json!(false);
        assert_eq!(read(&device).unwrap(), Value::Null);
        device["mappedPhysicalBindingVerified"] = json!(true);
        device["id"] = json!("wrong");
        assert_eq!(read(&device).unwrap(), Value::Null);
        device["id"] = json!(catalog::flydigi_id(&[1; 16]));
        for mutate in [
            |d: &mut Value| d["brand"] = json!("beitong"),
            |d: &mut Value| d["provider"] = json!("beitong"),
            |d: &mut Value| d["access"] = json!("ready"),
            |d: &mut Value| d["pid"] = json!("2502"),
            |d: &mut Value| d["vendorId"] = json!("20BC"),
            |d: &mut Value| d["outputVerified"] = json!(true),
            |d: &mut Value| d["sessionAttached"] = json!(true),
            |d: &mut Value| d["mappedInput"]["source"] = json!("xinput"),
            |d: &mut Value| d["mappedInput"]["interfaceGroup"] = json!("IG_02"),
            |d: &mut Value| {
                d["mappedInput"]
                    .as_object_mut()
                    .unwrap()
                    .remove("interfaceGroup");
            },
            |d: &mut Value| d["mappedInput"]["mappedPhysicalBindingVerified"] = json!(false),
            |d: &mut Value| d["mappedInput"]["descriptor"] = Value::Null,
            |d: &mut Value| d["hardwareCapabilities"]["model"]["brand"] = json!("beitong"),
            |d: &mut Value| d["hardwareCapabilities"]["model"]["code"] = json!("KP70C"),
            |d: &mut Value| d["hardwareCapabilities"]["mappedInput"]["source"] = json!("xinput"),
            |d: &mut Value| {
                d["hardwareCapabilities"]["mappedInput"]["interfaceGroup"] = json!("IG_02");
            },
            |d: &mut Value| d["hardwareCapabilities"]["mappedInput"]["descriptor"] = Value::Null,
            |d: &mut Value| {
                d["hardwareCapabilities"]["output"]["applicationEligible"] = json!(true)
            },
            |d: &mut Value| {
                d["hardwareCapabilities"]["evidence"]["physicalBinding"] = json!("verified")
            },
            |d: &mut Value| d["hardwareCapabilities"]["output"]["hardwareVerified"] = json!(true),
            |d: &mut Value| d["hardwareCapabilities"]["evidence"]["sessionAttached"] = json!(true),
            |d: &mut Value| d["mappedPath"] = json!(r"\\?\hid#vid_20bc&pid_2501&ig_00#one"),
            |d: &mut Value| d["mappedPath"] = json!(r"\\?\hid#vid_37d7&pid_2501&ig_02#one"),
            |d: &mut Value| d["mappedPath"] = json!(r"\\?\hid#vid_37d7&pid_2501&ig_0g#one"),
            |d: &mut Value| d["containerId"] = json!("02".repeat(16)),
        ] {
            let mut bad = device.clone();
            mutate(&mut bad);
            assert_eq!(read(&bad).unwrap(), Value::Null);
        }
    }

    #[test]
    #[ignore = "live Windows read-only IG_0x probe; never run automatically and never prints raw input"]
    fn live_ig00_read_only_probe() {
        let devices = flydigi::scan().unwrap().0;
        let device = devices
            .iter()
            .find(|device| device["mappedPhysicalBindingVerified"] == true)
            .expect("strictly verified APEX 5 IG_0x receiver");
        assert_eq!(device["outputVerified"], false);
        let group = device["mappedInput"]["interfaceGroup"]
            .as_str()
            .expect("verified input group");
        assert!(flydigi::IgGroup::parse(group).is_some());
        if let Ok(expected) = std::env::var("BT_HAPTICS_EXPECT_LIVE_IG_GROUP") {
            assert_eq!(group, expected);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_valid = false;
        while Instant::now() < deadline {
            let response = read(device).unwrap();
            assert!(
                response.is_object(),
                "live IG_0x probe lost strict device evidence"
            );
            assert_eq!(response["source"], SOURCE);
            assert_eq!(response["interfaceGroup"], group);
            assert_eq!(response["outputVerified"], false);
            assert_eq!(response["mappedPhysicalBindingVerified"], true);
            if response["state"] == "valid" && response["available"] == true {
                assert_eq!(response["physicalBindingVerified"], false);
                assert_eq!(response["triggers"], Value::Null);
                assert_eq!(response["extraButtons"], Value::Null);
                let age = response["lastValidAgeMs"]
                    .as_u64()
                    .expect("valid live IG_0x sample must carry an integer age");
                assert!(age < FRESH_MS, "live IG_0x sample age exceeds TTL");
                let buttons = response["buttons"]
                    .as_u64()
                    .expect("valid live IG_0x sample must carry buttons");
                assert!(buttons <= 0xffff && buttons & 0x00c0 == 0);
                let axes = response["axes"]
                    .as_array()
                    .expect("valid live IG_0x sample must carry axes");
                assert_eq!(axes.len(), 4);
                assert!(axes.iter().all(|axis| {
                    axis.as_f64()
                        .is_some_and(|value| (-1.0..=1.0).contains(&value))
                }));
                assert!(
                    response["hat"].is_null()
                        || response["hat"]
                            .as_u64()
                            .is_some_and(|hat| (1..=8).contains(&hat))
                );
                assert!(
                    response["z"].as_u64().is_some_and(|z| z <= 0xffff),
                    "valid live IG_0x sample must carry a combined Z value"
                );
                saw_valid = true;
                break;
            }
            // Never print or persist report contents; only API status/shape
            // is inspected, and waiting/busy/timeout never counts as a pass.
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            saw_valid,
            "live IG_0x probe did not observe a fresh valid mapped sample within 2s"
        );
    }

    #[test]
    fn worker_completion_after_demand_expiry_cannot_publish_or_advance_sequence() {
        let now = Instant::now();
        let mut state = TargetState::default();
        let target = identity("path", [1; 16], 1);
        state.observe_identity(&target);
        assert!(state.begin(1, now));
        let generation = state.generation;
        assert!(state.accept_for_worker(1, &target, generation, sample(), now, now));
        let sequence = state.cached.as_ref().unwrap().sequence;
        assert!(!state.accept_for_worker(
            1,
            &target,
            generation,
            sample(),
            now + DEMAND_IDLE,
            now + DEMAND_IDLE
        ));
        assert_eq!(state.cached.as_ref().unwrap().sequence, sequence);
        assert_eq!(state.cached.as_ref().unwrap().sampled_at, now);
        state.demand(now + DEMAND_IDLE);
        assert!(state.accept_for_worker(
            1,
            &target,
            generation,
            sample(),
            now + DEMAND_IDLE,
            now + DEMAND_IDLE
        ));
        assert!(state.cached.as_ref().unwrap().sequence > sequence);
        assert!(!state.accept_for_worker(1, &target, generation, sample(), now, now + DEMAND_IDLE));
        assert!(!state.accept_for_worker(
            1,
            &target,
            generation,
            sample(),
            now + Duration::from_secs(2),
            now + DEMAND_IDLE
        ));
    }

    #[test]
    fn persistent_worker_demand_is_bounded_and_identity_scoped() {
        let now = Instant::now();
        let mut state = TargetState::default();
        let first = identity("path", [1; 16], 1);
        let token = 9;
        state.observe_identity(&first);
        assert!(state.begin(token, now));
        let generation = state.generation;
        assert!(state.worker_allowed(&first, token, generation, now));
        state.demand(now + Duration::from_millis(100));
        assert!(state.worker_allowed(&first, token, generation, now + Duration::from_millis(449)));
        assert!(!state.worker_allowed(&first, token, generation, now + Duration::from_millis(450)));
        state.demand(now);
        let other = identity("other", [2; 16], 2);
        state.observe_identity(&other);
        assert!(!state.worker_allowed(&first, token, generation, now));
        assert!(!state.worker_allowed(&other, token, generation, now));
    }
}
