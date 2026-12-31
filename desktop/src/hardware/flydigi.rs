// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! APEX 5 USB candidate discovery and exact typed IG_0x read-only mapping evidence.
//! A physical USB container and a matching XInput VID/PID slot are separate
//! observations, not proof of slot binding.
use super::{
    capabilities, catalog, discovery,
    mapped_input::{self, Descriptor, MappedIdentity},
    xinput,
};
use crate::capability;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
use windows_sys::Win32::Foundation::GENERIC_READ;

pub(super) const VENDOR: u16 = 0x37d7;
pub(super) const PRODUCT: u16 = 0x2501;
pub(super) const PID: &str = "2501";
const USB_PREFIX: &str = r"USB\VID_37D7&PID_2501";
const HID_CLASS_GUID: &str = "#{4d1e55b2-f16f-11cf-88cb-001111000030}";
type Container = [u8; 16];
const WIRELESS_BUS_DESCRIPTION: &str = "Flydigi APEX5 Wireless";
const WIRED_BUS_DESCRIPTION: &str = "Flydigi APEX5";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct IgGroup(u8);
impl IgGroup {
    pub(super) fn parse(token: &str) -> Option<Self> {
        let upper = token.to_ascii_uppercase();
        let digit = upper.strip_prefix("IG_0")?;
        if digit.len() != 1 {
            return None;
        }
        let value = match digit.as_bytes()[0] {
            b'0'..=b'9' => digit.as_bytes()[0] - b'0',
            b'A'..=b'F' => digit.as_bytes()[0] - b'A' + 10,
            _ => return None,
        };
        Some(Self(value))
    }
    pub(super) fn as_str(self) -> String {
        format!("IG_{:02X}", self.0)
    }
}

fn valid_instance_tail(tail: &str) -> bool {
    !tail.is_empty()
        && tail
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\' | b'/'))
}

pub(super) fn mi_of(path: &str) -> Option<u16> {
    let lower = path.to_ascii_lowercase();
    let rest = lower.strip_prefix(r"\\?\hid#vid_37d7&pid_2501&mi_")?;
    let (function, tail) = rest.split_once('#')?;
    if tail.is_empty() {
        return None;
    }
    let (mi, collection) = function
        .split_once('&')
        .map_or((function, None), |(mi, col)| (mi, Some(col)));
    if let Some(col) = collection {
        let suffix = col.strip_prefix("col")?;
        if suffix.len() != 2 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    match mi {
        "00" => Some(0),
        "01" => Some(1),
        "02" => Some(2),
        _ => None,
    }
}

pub(super) fn is_usb_parent(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    upper
        .strip_prefix(USB_PREFIX)
        .is_some_and(|rest| rest.strip_prefix('\\').is_some_and(valid_instance_tail))
}

fn is_usb_mi00(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    upper
        .strip_prefix(USB_PREFIX)
        .and_then(|rest| rest.strip_prefix("&MI_00\\"))
        .is_some_and(valid_instance_tail)
}

fn is_usb_mi02(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    upper
        .strip_prefix(USB_PREFIX)
        .and_then(|rest| rest.strip_prefix("&MI_02\\"))
        .is_some_and(valid_instance_tail)
}

fn direct_ffa0_instance(path: &str) -> Option<&str> {
    const PREFIX: &str = r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#";
    let lower = path.to_ascii_lowercase();
    let rest = lower.strip_prefix(PREFIX)?;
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
    let instance = path.get(PREFIX.len()..PREFIX.len() + tail.len())?;
    valid_instance_tail(instance).then_some(instance)
}

fn is_direct_ffa0_path(path: &str) -> bool {
    direct_ffa0_instance(path).is_some()
}

fn direct_hid_pnp_id(path: &str) -> Option<String> {
    let instance = direct_ffa0_instance(path)?;
    Some(format!(r"HID\VID_37D7&PID_2501&MI_02&COL01\{instance}"))
}

fn usb_ig_group(id: &str) -> Option<IgGroup> {
    let upper = id.to_ascii_uppercase();
    let rest = upper.strip_prefix(USB_PREFIX)?.strip_prefix('&')?;
    let (token, tail) = rest.split_once('\\')?;
    valid_instance_tail(tail)
        .then(|| IgGroup::parse(token))
        .flatten()
}

fn is_usb_ig(id: &str) -> bool {
    usb_ig_group(id).is_some()
}

#[allow(dead_code)]
fn is_usb_ig00(id: &str) -> bool {
    // Historical internal helper name; accepts any typed IG_00..IG_0F path.
    is_usb_ig(id)
}

fn hid_pnp_group(id: &str) -> Option<IgGroup> {
    let upper = id.to_ascii_uppercase();
    let rest = upper.strip_prefix(r"HID\VID_37D7&PID_2501&")?;
    let (token, tail) = rest.split_once('\\')?;
    valid_instance_tail(tail)
        .then(|| IgGroup::parse(token))
        .flatten()
}

#[allow(dead_code)]
fn is_hid_ig00_pnp_id(id: &str) -> bool {
    // Historical internal helper name; accepts any typed IG_00..IG_0F id.
    hid_pnp_group(id).is_some()
}

// CM_Get_Device_Interface_ListW returns canonical HID interface names with the
// HID class GUID suffix. Keep the exact VID/PID/IG_0x boundary and accept only
// that one optional suffix (the suffix-less form remains useful for fixtures).
fn ig_instance(path: &str) -> Option<(IgGroup, &str)> {
    const PREFIX: &str = r"\\?\hid#vid_37d7&pid_2501&";
    let lower = path.to_ascii_lowercase();
    let rest = lower.strip_prefix(PREFIX)?;
    let (token, rest) = rest.split_once('#')?;
    let group = IgGroup::parse(token)?;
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
    let start = PREFIX.len() + token.len() + 1;
    let instance = path.get(start..start + tail.len())?;
    valid_instance_tail(instance).then_some((group, instance))
}

pub(super) fn ig_group_of_path(path: &str) -> Option<IgGroup> {
    ig_instance(path).map(|(group, _)| group)
}

#[allow(dead_code)]
pub(super) fn is_ig_path(path: &str) -> bool {
    ig_instance(path).is_some()
}

#[allow(dead_code)]
pub(super) fn is_ig00_path(path: &str) -> bool {
    // Historical internal helper name; accepts any typed IG_00..IG_0F path.
    is_ig_path(path)
}

fn hid_pnp_parts(path: &str) -> Option<(IgGroup, String)> {
    let (group, instance) = ig_instance(path)?;
    Some((
        group,
        format!(r"HID\VID_37D7&PID_2501&{}\{}", group.as_str(), instance),
    ))
}

fn hid_pnp_id(path: &str) -> Option<String> {
    hid_pnp_parts(path).map(|(_, id)| id)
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

fn attributes(handle: &OwnedHandle) -> Option<(u16, u16)> {
    let mut attrs = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    unsafe { HidD_GetAttributes(handle.as_raw_handle(), &mut attrs) }
        .then_some((attrs.VendorID, attrs.ProductID))
}

#[derive(Clone, Copy, Debug)]
struct HidCaps {
    page: u16,
    usage: u16,
    input: u16,
    output: u16,
    feature: u16,
}
impl HidCaps {
    fn vendor_identity(self) -> bool {
        self.page == 0xffa0
            && self.usage == 1
            && self.input == 32
            && self.output == 32
            && self.feature == 0
    }
    fn ffee_diagnostic(self) -> bool {
        self.page == 0xffee
            && self.usage == 1
            && self.input == 0
            && self.output == 13
            && self.feature == 0
    }
}

fn caps(handle: &OwnedHandle) -> Option<HidCaps> {
    let mut descriptor = 0;
    let mut caps = HIDP_CAPS::default();
    unsafe {
        if !HidD_GetPreparsedData(handle.as_raw_handle(), &mut descriptor) {
            return None;
        }
        let status = HidP_GetCaps(descriptor, &mut caps);
        HidD_FreePreparsedData(descriptor);
        if status != HIDP_STATUS_SUCCESS {
            return None;
        }
    }
    Some(HidCaps {
        page: caps.UsagePage,
        usage: caps.Usage,
        input: caps.InputReportByteLength,
        output: caps.OutputReportByteLength,
        feature: caps.FeatureReportByteLength,
    })
}

fn direct_value_cap_ok(cap: &HIDP_VALUE_CAPS, report_id: u8) -> bool {
    !cap.IsRange
        && !cap.IsAlias
        && cap.ReportID == report_id
        && cap.UsagePage == 0xffa0
        && cap.BitField == 2
        && cap.BitSize == 8
        && cap.ReportCount == 31
        && cap.LogicalMin == -128
        && cap.LogicalMax == 127
}

// Metadata-only direct wired FFA0:0001 evidence. No INFO request, input read,
// queue flush or output write is performed during scan/start verification.
fn direct_ffa0_caps(handle: &OwnedHandle) -> bool {
    let mut preparsed = 0;
    let mut caps = HIDP_CAPS::default();
    unsafe {
        if !HidD_GetPreparsedData(handle.as_raw_handle(), &mut preparsed) {
            return false;
        }
        let status = HidP_GetCaps(preparsed, &mut caps);
        if status != HIDP_STATUS_SUCCESS {
            HidD_FreePreparsedData(preparsed);
            return false;
        }
        let valid_top = caps.UsagePage == 0xffa0
            && caps.Usage == 1
            && caps.InputReportByteLength == 32
            && caps.OutputReportByteLength == 32
            && caps.FeatureReportByteLength == 0
            && caps.NumberInputButtonCaps == 0
            && caps.NumberInputValueCaps == 1
            && caps.NumberOutputButtonCaps == 0
            && caps.NumberOutputValueCaps == 1
            && caps.NumberFeatureButtonCaps == 0
            && caps.NumberFeatureValueCaps == 0;
        let mut input = [HIDP_VALUE_CAPS::default(); 1];
        let mut output = [HIDP_VALUE_CAPS::default(); 1];
        let mut input_len = 1u16;
        let mut output_len = 1u16;
        let input_ok = HidP_GetValueCaps(HidP_Input, input.as_mut_ptr(), &mut input_len, preparsed)
            == HIDP_STATUS_SUCCESS
            && input_len == 1
            && direct_value_cap_ok(&input[0], 4);
        let output_ok =
            HidP_GetValueCaps(HidP_Output, output.as_mut_ptr(), &mut output_len, preparsed)
                == HIDP_STATUS_SUCCESS
                && output_len == 1
                && direct_value_cap_ok(&output[0], 3);
        HidD_FreePreparsedData(preparsed);
        valid_top && input_ok && output_ok
    }
}

fn direct_chain_ok(
    hid: &discovery::PnpNode,
    mi02: &discovery::PnpNode,
    usb: &discovery::PnpNode,
    container: Container,
    hid_id: &str,
    mi02_id: &str,
    usb_id: &str,
) -> bool {
    grip_chain_nodes_ok(
        hid,
        mi02,
        usb,
        container,
        [hid_id, mi02_id, usb_id],
        WIRED_BUS_DESCRIPTION,
    )
}

fn grip_chain_nodes_ok(
    hid: &discovery::PnpNode,
    mi02: &discovery::PnpNode,
    usb: &discovery::PnpNode,
    container: Container,
    ids: [&str; 3],
    expected_bus: &str,
) -> bool {
    let [hid_id, mi02_id, usb_id] = ids;
    hid.id.eq_ignore_ascii_case(hid_id)
        && mi02.id.eq_ignore_ascii_case(mi02_id)
        && usb.id.eq_ignore_ascii_case(usb_id)
        && hid
            .parent
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(mi02_id))
        && mi02
            .parent
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(usb_id))
        && [hid, mi02, usb]
            .iter()
            .all(|node| node.container == Some(container) && node.present && node.started)
        && usb.bus_description.as_deref().map(str::trim) == Some(expected_bus)
}

fn direct_chain_valid(path: &str, container: Container, nodes: &UsbNodes) -> bool {
    grip_chain_valid(path, container, nodes, capabilities::FlydigiBus::Wired)
}

fn grip_chain_valid(
    path: &str,
    container: Container,
    nodes: &UsbNodes,
    bus: capabilities::FlydigiBus,
) -> bool {
    let Some(hid_id) = direct_hid_pnp_id(path) else {
        return false;
    };
    let Some(hid) = discovery::pnp_node(&hid_id) else {
        return false;
    };
    let Some(mi02_id) = hid.parent.as_deref() else {
        return false;
    };
    if !is_usb_mi02(mi02_id) {
        return false;
    }
    let Some(mi02) = discovery::pnp_node(mi02_id) else {
        return false;
    };
    let Some(usb_id) = mi02.parent.as_deref() else {
        return false;
    };
    if !is_usb_parent(usb_id) {
        return false;
    }
    let Some(usb) = discovery::pnp_node(usb_id) else {
        return false;
    };
    nodes.complete
        && nodes.parents.len() == 1
        && nodes.parents[0].0 == container
        && nodes.parents[0].1.eq_ignore_ascii_case(usb_id)
        && match bus {
            capabilities::FlydigiBus::Wired => {
                nodes.wired_parents == nodes.parents
                    && nodes.wireless_parents.is_empty()
                    && direct_chain_ok(&hid, &mi02, &usb, container, &hid_id, mi02_id, usb_id)
            }
            capabilities::FlydigiBus::Wireless => {
                nodes.wireless_parents == nodes.parents
                    && nodes.wired_parents.is_empty()
                    && grip_chain_nodes_ok(
                        &hid,
                        &mi02,
                        &usb,
                        container,
                        [&hid_id, mi02_id, usb_id],
                        WIRELESS_BUS_DESCRIPTION,
                    )
            }
            capabilities::FlydigiBus::Unknown => false,
        }
}

pub(crate) fn direct_grip_ready(device: &Value) -> bool {
    if device["brand"] != "flydigi" || device["provider"] != "flydigi" {
        return false;
    }
    let Some(path) = device["path"].as_str() else {
        return false;
    };
    let Some(container) = device["containerId"].as_str().and_then(parse_container) else {
        return false;
    };
    if !is_direct_ffa0_path(path) {
        return false;
    }
    let Some(nodes) = usb_nodes() else {
        return false;
    };
    if !direct_chain_valid(path, container, &nodes) {
        return false;
    }
    let Ok(paths) = discovery::hid_paths() else {
        return false;
    };
    let direct: Vec<_> = paths
        .iter()
        .filter(|candidate| is_direct_ffa0_path(candidate))
        .collect();
    if direct.len() != 1 || !direct[0].eq_ignore_ascii_case(path) {
        return false;
    }
    let Ok(handle) = discovery::open(path, 0, false) else {
        return false;
    };
    attributes(&handle) == Some((VENDOR, PRODUCT)) && direct_ffa0_caps(&handle)
}

#[derive(Clone, Default)]
struct UsbNodes {
    parents: Vec<(Container, String)>,
    wireless_parents: Vec<(Container, String)>,
    wired_parents: Vec<(Container, String)>,
    mi00: Vec<(Container, String)>,
    ig: Vec<(Container, String)>,
    complete: bool,
}
fn usb_nodes() -> Option<UsbNodes> {
    let ids = discovery::enumerate(None).ok()?;
    let mut nodes = UsbNodes {
        complete: true,
        ..Default::default()
    };
    for id in ids {
        let parent = is_usb_parent(&id);
        let target = if parent {
            &mut nodes.parents
        } else if is_usb_mi00(&id) {
            &mut nodes.mi00
        } else if is_usb_ig(&id) {
            &mut nodes.ig
        } else {
            continue;
        };
        if let Some(container) = discovery::container_id(&id) {
            target.push((container, id.clone()));
            if parent
                && discovery::pnp_node(&id).is_some_and(|node| {
                    node.id.eq_ignore_ascii_case(&id)
                        && node.present
                        && node.started
                        && node.bus_description.as_deref().is_some_and(|value| {
                            value.trim().eq_ignore_ascii_case(WIRELESS_BUS_DESCRIPTION)
                        })
                })
            {
                nodes.wireless_parents.push((container, id));
            } else if parent
                && discovery::pnp_node(&id).is_some_and(|node| {
                    node.id.eq_ignore_ascii_case(&id)
                        && node.present
                        && node.started
                        && node.bus_description.as_deref().is_some_and(|value| {
                            value.trim().eq_ignore_ascii_case(WIRED_BUS_DESCRIPTION)
                        })
                })
            {
                nodes.wired_parents.push((container, id));
            }
        } else {
            nodes.complete = false;
        }
    }
    Some(nodes)
}

fn physical_present(container: &Container) -> bool {
    usb_nodes().is_some_and(|nodes| {
        nodes.complete
            && nodes.parents.len() == 1
            && nodes.parents[0].0 == *container
            && nodes.mi00.iter().filter(|(c, _)| c == container).count() == 1
    })
}

#[derive(Clone, Debug)]
pub(super) struct VerifiedIg {
    pub identity: MappedIdentity,
    pub descriptor: Descriptor,
}

fn valid_chain(nodes: &[discovery::PnpNode], container: Container, group: IgGroup) -> bool {
    nodes.len() == 4
        && nodes.iter().all(|node| {
            node.container == Some(container)
                && node.present
                && node.started
                && node.parent.is_some()
        })
        && hid_pnp_group(&nodes[0].id) == Some(group)
        && usb_ig_group(&nodes[1].id) == Some(group)
        && nodes[0].parent.as_deref().is_some_and(|parent| {
            usb_ig_group(parent) == Some(group) && parent.eq_ignore_ascii_case(&nodes[1].id)
        })
        && nodes[1]
            .parent
            .as_deref()
            .is_some_and(|parent| is_usb_mi00(parent) && parent.eq_ignore_ascii_case(&nodes[2].id))
        && nodes[2].parent.as_deref().is_some_and(|parent| {
            is_usb_parent(parent) && parent.eq_ignore_ascii_case(&nodes[3].id)
        })
}

// Strict physical chain: HID IG_0x -> USB IG_0x -> USB MI_00 -> USB composite.
// Every node must be present/started, share the same nonzero container, and
// the composite parent must report one of the two exact APEX5 descriptions.
fn verify_ig_impl(path: &str, full: bool) -> Option<VerifiedIg> {
    let (group, _) = ig_instance(path)?;
    let (hid_group, hid_id) = hid_pnp_parts(path)?;
    if hid_group != group {
        return None;
    }
    let hid = discovery::pnp_node(&hid_id)?;
    if hid_pnp_group(&hid.id) != Some(group) || !hid.id.eq_ignore_ascii_case(&hid_id) {
        return None;
    }
    let usb_ig_id = hid.parent.as_deref()?;
    if usb_ig_group(usb_ig_id) != Some(group) {
        return None;
    }
    let usb_ig = discovery::pnp_node(usb_ig_id)?;
    if !usb_ig.id.eq_ignore_ascii_case(usb_ig_id) || usb_ig_group(&usb_ig.id) != Some(group) {
        return None;
    }
    let mi00_id = usb_ig.parent.as_deref()?;
    if !is_usb_mi00(mi00_id) {
        return None;
    }
    let mi00 = discovery::pnp_node(mi00_id)?;
    if !mi00.id.eq_ignore_ascii_case(mi00_id) || !is_usb_mi00(&mi00.id) {
        return None;
    }
    let usb_id = mi00.parent.as_deref()?;
    if !is_usb_parent(usb_id) {
        return None;
    }
    let usb = discovery::pnp_node(usb_id)?;
    if !usb.id.eq_ignore_ascii_case(usb_id) || !is_usb_parent(&usb.id) {
        return None;
    }
    let container = hid.container?;
    if full {
        let nodes = usb_nodes()?;
        // The direct parent chain must be the same unique nodes found by the
        // full USB enumeration, not merely another same-container device.
        let listed = |entries: &[(Container, String)], id: &str| {
            entries
                .iter()
                .filter(|(c, value)| *c == container && value.eq_ignore_ascii_case(id))
                .count()
                == 1
        };
        if !nodes.complete
            || !listed(&nodes.parents, usb_id)
            || !listed(&nodes.mi00, mi00_id)
            || !listed(&nodes.ig, usb_ig_id)
            || nodes
                .parents
                .iter()
                .filter(|(c, _)| *c == container)
                .count()
                != 1
            || nodes.mi00.iter().filter(|(c, _)| *c == container).count() != 1
            || nodes.ig.iter().filter(|(c, _)| *c == container).count() != 1
        {
            return None;
        }
    }
    if !valid_chain(&[hid.clone(), usb_ig, mi00, usb.clone()], container, group) {
        return None;
    }
    let bus = match usb.bus_description.as_deref().map(str::trim) {
        Some(value) if value.eq_ignore_ascii_case(WIRELESS_BUS_DESCRIPTION) => {
            capabilities::FlydigiBus::Wireless
        }
        Some(value) if value.eq_ignore_ascii_case(WIRED_BUS_DESCRIPTION) => {
            capabilities::FlydigiBus::Wired
        }
        _ => return None,
    };
    if full {
        let paths = discovery::hid_paths().ok()?;
        let mut same_path = 0;
        let mut same_container = 0;
        for candidate in &paths {
            if ig_group_of_path(candidate).is_none() {
                continue;
            }
            if candidate.eq_ignore_ascii_case(path) {
                same_path += 1;
            }
            if discovery::container(candidate) == Some(container) {
                same_container += 1;
            }
        }
        if same_path != 1 || same_container != 1 {
            return None;
        }
    }
    let handle = discovery::open(path, GENERIC_READ, false).ok()?;
    if attributes(&handle) != Some((VENDOR, PRODUCT)) {
        return None;
    }
    let descriptor = mapped_input::inspect_handle(&handle).ok()?;
    if !mapped_input::valid_descriptor(&descriptor) {
        return None;
    }
    Some(VerifiedIg {
        identity: MappedIdentity {
            device_id: catalog::flydigi_id(&container),
            container,
            path: path.to_ascii_lowercase(),
            hid_instance: hid.id,
            arrival: hid.arrival.or(usb.arrival),
            usb_instance: usb.id,
            usb_arrival: usb.arrival,
            descriptor: descriptor.clone(),
            interface_group: group,
            bus,
        },
        descriptor,
    })
}

// Actual reads and the probe use the full enumeration and uniqueness proof.
// A short-lived cache hit may use this lighter CM-chain/arrival + live HID
// metadata check instead of enumerating every USB node on the HTTP thread.
// It never relaxes the typed path, direct parent, container, present/started,
// bus-description, HID attribute, or descriptor checks.
pub(super) fn verify_ig(path: &str) -> Option<VerifiedIg> {
    verify_ig_impl(path, true)
}

pub(super) fn verify_ig_light(path: &str) -> Option<VerifiedIg> {
    verify_ig_impl(path, false)
}

#[allow(dead_code)]
pub(super) fn verify_ig00(path: &str) -> Option<VerifiedIg> {
    // Historical internal name; verifies any typed IG_00..IG_0F path.
    verify_ig(path)
}

#[allow(dead_code)]
pub(super) fn verify_ig00_light(path: &str) -> Option<VerifiedIg> {
    // Historical internal name; verifies any typed IG_00..IG_0F path.
    verify_ig_light(path)
}

// This build has no direct physical-slot mapping, even if a caller supplies
// forged JSON or a fitting candidate is present. Do not enable output until
// a separately verified physical binding exists.
#[allow(dead_code)]
pub(super) fn output_verified(_device: &Value) -> bool {
    false
}

pub(super) fn identity_matches(device: &Value) -> bool {
    if device["brand"] != "flydigi"
        || device["provider"] != "flydigi"
        || device["access"] != "readonly"
        || device["inputObserved"] != true
        || !device["pid"]
            .as_str()
            .is_some_and(|pid| pid.eq_ignore_ascii_case(PID))
        || !device["vendorId"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case("37D7"))
    {
        return false;
    }
    let Some(container) = device["containerId"].as_str().and_then(parse_container) else {
        return false;
    };
    if !physical_present(&container) {
        return false;
    }
    let Some(path) = device["path"].as_str() else {
        return false;
    };
    if mi_of(path) != Some(2) || discovery::container(path) != Some(container) {
        return false;
    }
    discovery::open(path, 0, false).ok().is_some_and(|h| {
        attributes(&h) == Some((VENDOR, PRODUCT)) && caps(&h).is_some_and(HidCaps::vendor_identity)
    })
}

#[derive(Clone, Debug)]
struct Interface {
    path: String,
    mi: u16,
    container: Option<Container>,
    attributes: Option<(u16, u16)>,
    caps: Option<HidCaps>,
    direct_ffa0: bool,
    // Historical field name; now holds verified typed IG_00..IG_0F evidence.
    ig00: Option<VerifiedIg>,
}
fn wireless_validation_compiled() -> bool {
    #[cfg(feature = "wireless-receiver-lab")]
    {
        crate::session::receiver::embedded_engine_supports_validation()
    }
    #[cfg(not(feature = "wireless-receiver-lab"))]
    {
        false
    }
}
impl Interface {
    fn vendor_identity(&self) -> bool {
        self.mi == 2
            && self.attributes == Some((VENDOR, PRODUCT))
            && self.caps.is_some_and(HidCaps::vendor_identity)
    }
    fn ffee_diagnostic(&self) -> bool {
        self.mi == 2 && self.caps.is_some_and(HidCaps::ffee_diagnostic)
    }
    fn diagnostic(&self) -> Value {
        let mut value = json!({"mi":format!("{:02X}", self.mi), "attributesMatch":self.attributes.map(|v| v == (VENDOR, PRODUCT)),
            "usagePage":self.caps.map(|c| format!("{:04X}", c.page)),
            "usage":self.caps.map(|c| format!("{:04X}", c.usage)),
            "inputReportBytes":self.caps.map(|c| c.input),
            "outputReportBytes":self.caps.map(|c| c.output),
            "featureReportBytes":self.caps.map(|c| c.feature),
            "vendorIdentity":self.vendor_identity(),
            "ffeeDiagnosticOnly":self.ffee_diagnostic()});
        if let Some(group) = ig_group_of_path(&self.path) {
            value["interface"] = json!(group.as_str());
            value["mappedDescriptorValid"] = json!(
                self.ig00
                    .as_ref()
                    .is_some_and(|verified| mapped_input::valid_descriptor(&verified.descriptor))
            );
        }
        value
    }
}

fn decide(
    interfaces: &[Interface],
    nodes: Option<&UsbNodes>,
    slots: &[xinput::SlotProbe],
) -> Vec<Value> {
    decide_with_chain(interfaces, nodes, slots, grip_chain_valid)
}
fn decide_with_chain(
    interfaces: &[Interface],
    nodes: Option<&UsbNodes>,
    slots: &[xinput::SlotProbe],
    chain: impl Fn(&str, Container, &UsbNodes, capabilities::FlydigiBus) -> bool,
) -> Vec<Value> {
    let mut grouped: BTreeMap<Container, Vec<&Interface>> = BTreeMap::new();
    let mut containers = BTreeSet::new();
    for interface in interfaces {
        if let Some(container) = interface.container {
            containers.insert(container);
            grouped.entry(container).or_default().push(interface);
        }
    }
    if let Some(nodes) = nodes {
        containers.extend(nodes.parents.iter().map(|(c, _)| *c));
        containers.extend(nodes.mi00.iter().map(|(c, _)| *c));
        containers.extend(nodes.ig.iter().map(|(c, _)| *c));
    }
    let exact = slots
        .iter()
        .filter(|s| s.online && s.vendor == Some(VENDOR) && s.product == Some(PRODUCT))
        .count();
    let slots = slots.iter().map(|s| json!({"slot":s.slot,"online":s.online,
        "vendorId":s.vendor.map(|v|format!("{v:04X}")), "productId":s.product.map(|v|format!("{v:04X}"))})).collect::<Vec<_>>();
    let mut devices = Vec::new();
    for container in &containers {
        let group = grouped.get(container).map(Vec::as_slice).unwrap_or(&[]);
        let parent_count = nodes.map_or(0, |n| {
            n.parents.iter().filter(|(c, _)| c == container).count()
        });
        let mi00_count = nodes.map_or(0, |n| n.mi00.iter().filter(|(c, _)| c == container).count());
        let ig_count = nodes.map_or(0, |n| n.ig.iter().filter(|(c, _)| c == container).count());
        let wireless_parent_count = nodes.map_or(0, |n| {
            n.wireless_parents
                .iter()
                .filter(|(c, _)| c == container)
                .count()
        });
        let wired_parent_count = nodes.map_or(0, |n| {
            n.wired_parents
                .iter()
                .filter(|(c, _)| c == container)
                .count()
        });
        let bus = if nodes.is_some_and(|n| n.complete && parent_count == 1) {
            match (wireless_parent_count, wired_parent_count) {
                (1, 0) => capabilities::FlydigiBus::Wireless,
                (0, 1) => capabilities::FlydigiBus::Wired,
                _ => capabilities::FlydigiBus::Unknown,
            }
        } else {
            capabilities::FlydigiBus::Unknown
        };
        let receiver = matches!(bus, capabilities::FlydigiBus::Wireless);
        let wired = matches!(bus, capabilities::FlydigiBus::Wired);
        let vendor: Vec<_> = group.iter().filter(|i| i.vendor_identity()).collect();
        // Additional MI02 collections with different usages are not evidence
        // against the correct FFA0 collection. MI00 is a PnP USB function, not
        // assumed to expose a HID game collection. This is only correlation.
        let observed = nodes.is_some_and(|n| n.complete && n.parents.len() == 1)
            && containers.len() == 1
            && parent_count == 1
            && mi00_count == 1
            && !vendor.is_empty()
            && exact == 1;
        let ig_present = group
            .iter()
            .filter(|i| ig_group_of_path(&i.path).is_some())
            .count();
        let ig00_verified: Vec<_> = group.iter().filter_map(|i| i.ig00.as_ref()).collect();
        let ig00_path = group
            .iter()
            .find(|i| i.ig00.is_some())
            .map(|i| i.path.as_str())
            .unwrap_or("");
        let interface_group = ig00_verified
            .first()
            .map(|verified| verified.identity.interface_group)
            .or_else(|| {
                group
                    .iter()
                    .find_map(|interface| ig_group_of_path(&interface.path))
            });
        let mapped = nodes.is_some_and(|n| {
            n.complete
                && parent_count == 1
                && mi00_count == 1
                && ig_count == 1
                && ig_present == 1
                && ig00_verified.len() == 1
                && n.ig
                    .iter()
                    .filter(|(c, id)| {
                        *c == *container
                            && usb_ig_group(id) == Some(ig00_verified[0].identity.interface_group)
                    })
                    .count()
                    == 1
                && bus != capabilities::FlydigiBus::Unknown
                && ig00_verified[0].identity.container == *container
                && ig00_verified[0].identity.device_id == catalog::flydigi_id(container)
                && ig00_verified[0].identity.bus == bus
                && ig_group_of_path(ig00_path) == Some(ig00_verified[0].identity.interface_group)
                && ig00_verified[0]
                    .identity
                    .path
                    .eq_ignore_ascii_case(ig00_path)
                && hid_pnp_id(ig00_path).is_some_and(|id| {
                    id.eq_ignore_ascii_case(&ig00_verified[0].identity.hid_instance)
                })
                && mapped_input::valid_descriptor(&ig00_verified[0].descriptor)
        });
        let direct_interfaces: Vec<_> = interfaces
            .iter()
            .filter(|interface| is_direct_ffa0_path(&interface.path))
            .collect();
        let exact_ffa0 = direct_interfaces.len() == 1
            && direct_interfaces[0].container == Some(*container)
            && direct_interfaces[0].attributes == Some((VENDOR, PRODUCT))
            && direct_interfaces[0]
                .caps
                .is_some_and(HidCaps::vendor_identity)
            && direct_interfaces[0].direct_ffa0
            && parent_count == 1;
        let direct_ok = exact_ffa0
            && wired
            && nodes.is_some_and(|nodes| chain(&direct_interfaces[0].path, *container, nodes, bus));
        // This is identity evidence, never a writable wired candidate. The lab
        // owner still needs a fresh receiver INFO + live mapped stick challenge.
        let receiver_candidate = receiver
            && mapped
            && containers.len() == 1
            && vendor.len() == 1
            && interfaces
                .iter()
                .filter(|i| ig_group_of_path(&i.path).is_some())
                .count()
                == 1
            && nodes.is_some_and(|n| n.parents.len() == 1 && n.mi00.len() == 1 && n.ig.len() == 1)
            && exact_ffa0
            && nodes.is_some_and(|nodes| chain(&direct_interfaces[0].path, *container, nodes, bus));
        // Only a unique online XInput slot is legacy `input/inputObserved`.
        // Verified IG_0x evidence is deliberately separate and never implies
        // that a wireless controller is awake or that a slot is bound.
        let input = observed;
        let mapped_evidence = capabilities::MappedInputEvidence {
            source: mapped_input::SOURCE.into(),
            mapped_physical_binding_verified: mapped,
            descriptor: mapped.then(|| ig00_verified[0].descriptor.clone()),
            interface_group: mapped.then(|| ig00_verified[0].identity.interface_group.as_str()),
        };
        let path = if direct_ok || receiver_candidate {
            direct_interfaces[0].path.as_str()
        } else {
            vendor.first().map(|i| i.path.as_str()).unwrap_or("")
        };
        let usb_identity = nodes.is_some_and(|nodes| {
            nodes.parents.iter().any(|(c, _)| c == container)
                || nodes.mi00.iter().any(|(c, _)| c == container)
                || nodes.ig.iter().any(|(c, _)| c == container)
        });
        let path_identity = vendor.first().is_some_and(|interface| {
            !interface.path.is_empty()
                && interface.container == Some(*container)
                && capability::path_identity(&interface.path) == Some((VENDOR, PRODUCT))
                && mi_of(&interface.path) == Some(2)
        });
        let mut device = catalog::flydigi_info(
            container,
            path,
            None,
            input,
            usb_identity || path_identity,
            mapped_evidence,
            bus,
        );
        device["mappedPath"] = json!(if mapped { ig00_path } else { "" });
        // A matching vendor/PID alone is not a uniquely identified model;
        // unknown/ambiguous USB ancestry must not receive a guessed photo.
        device["modelIdentityUncertain"] = json!(bus == capabilities::FlydigiBus::Unknown);
        #[cfg(any(
            feature = "wireless-receiver-lab",
            feature = "wireless-receiver-process"
        ))]
        if receiver_candidate {
            let identity = &ig00_verified[0].identity;
            device["receiverArrival"] = json!([identity.arrival, identity.usb_arrival]);
        }
        device["receiverGrip"] = json!({
            "version":1, "route":"receiverGripValidationV1", "identityCandidate":receiver_candidate,
            "shortPulseEvidence": if receiver_candidate {"type128-fw7.0.4.5-left-right-stopped"} else {"none"},
            "continuousVerified":false, "labAvailable":receiver_candidate && wireless_validation_compiled(),
            "maxLevel":26, "maxSeconds":30
        });
        #[cfg(all(
            feature = "wireless-receiver-process",
            not(feature = "wireless-receiver-lab")
        ))]
        if let Some(dto) = receiver_process_dto(
            &device,
            receiver_candidate,
            crate::session::receiver::embedded_engine_supports_process(),
        ) {
            device["receiverProcessGrip"] = dto;
        }
        device["directGripCandidate"] = json!(direct_ok);
        device["directGrip"] = json!({
            "version": 1,
            "route": "wiredHidGripV1",
            "candidate": direct_ok,
            "transport": if direct_ok { "wired" } else { "unknown" },
            "collection": "FFA0:0001",
            "reportInputId": 4,
            "reportOutputId": 3,
            "reportBytes": 32,
            "maxLevel": 64,
            "requiresRuntimeInfo": true,
            "continuousVerified": false
        });
        device["channelCount"] = json!(if direct_ok { 2 } else { 0 });
        device["independentAudioChannels"] = device["channelCount"].clone();
        if direct_ok {
            device["status"] = json!(
                "有线直接 HID 双握把候选；短脉冲左右已真机验收，连续音频需主动启动校验固件。"
            );
        }
        if receiver_candidate {
            device["status"] = json!(if device["receiverProcessGrip"]["candidate"] == true {
                "2.4G 无线双握把 · 指定进程日用候选，15 分钟 / 26 限幅；启动时验证当前手柄，长期与扳机、DS 尚待验证。"
            } else {
                "2.4G 接收器：历史 RC24 同型固件已确认 30 秒指定进程双握把与停止；普通版未开放连续输出，扳机及 DS 仍锁定。"
            });
        }
        let ffa0_count = vendor.len();
        let ffee_count = group.iter().filter(|i| i.ffee_diagnostic()).count();
        let group_label = interface_group
            .map(|group| group.as_str())
            .unwrap_or_default();
        device["flydigiDiagnostics"] = json!({
            "usbParentPresent": parent_count == 1, "mi00Present": mi00_count == 1,
            "usbParentCount": parent_count, "mi00Count": mi00_count,
            // Legacy diagnostic key names retained for existing readers; values
            // describe all typed IG_0x groups, with the actual group below.
            "ig00Present": ig_present == 1, "ig00Count": ig_present,
            "usbIg00Count": ig_count,
            "igPresent": ig_present == 1, "igCount": ig_present, "usbIgCount": ig_count,
            "interfaceGroup": group_label,
            "usbEnumerationComplete": nodes.is_some_and(|n| n.complete),
            "ffa0Collections": ffa0_count, "ffeeDiagnosticCollections": ffee_count,
            "collections": group.iter().map(|i|i.diagnostic()).collect::<Vec<_>>(),
            "xinputSlots": slots, "exactOnlineSlots": exact,
            "physicalBindingVerified": false, "outputVerified": false,
            "mappedPhysicalBindingVerified": mapped,
            "wirelessReceiverPresent": receiver,
            "wiredUsbPresent": wired,
            "controllerFreshSample": false,
            "slotObservation": observed,
            "xinputSlotBindingVerified": false,
            "transport": match bus {
                capabilities::FlydigiBus::Wireless => "receiver",
                capabilities::FlydigiBus::Wired => "usb",
                capabilities::FlydigiBus::Unknown => "unknown",
            },
            "connection": match bus {
                capabilities::FlydigiBus::Wireless => "receiver-present-controller-unconfirmed",
                capabilities::FlydigiBus::Wired => "usb-wired-present",
                capabilities::FlydigiBus::Unknown => "usb-or-2.4g-unconfirmed",
            }
        });
        devices.push(device);
    }
    devices
}

pub(super) fn scan() -> Result<(Vec<Value>, Option<String>)> {
    let nodes = usb_nodes();
    let mut interfaces = Vec::new();
    for path in discovery::hid_paths().unwrap_or_default() {
        if ig_group_of_path(&path).is_some() {
            let container = discovery::container(&path);
            let handle = discovery::open(&path, GENERIC_READ, false).ok();
            let attributes = handle.as_ref().and_then(attributes);
            let caps = handle.as_ref().and_then(caps);
            let ig00 = verify_ig(&path);
            interfaces.push(Interface {
                path,
                mi: 0,
                container,
                attributes,
                caps,
                direct_ffa0: false,
                ig00,
            });
            continue;
        }
        let Some(mi) = mi_of(&path) else { continue };
        let container = discovery::container(&path);
        // Keyboard/mouse collection is recorded without opening it.
        let handle = if mi == 1 {
            None
        } else {
            discovery::open(&path, 0, false).ok()
        };
        let attributes = handle.as_ref().and_then(attributes);
        let caps = handle.as_ref().and_then(caps);
        let direct_ffa0 =
            is_direct_ffa0_path(&path) && handle.as_ref().is_some_and(direct_ffa0_caps);
        interfaces.push(Interface {
            path,
            mi,
            container,
            attributes,
            caps,
            direct_ffa0,
            ig00: None,
        });
    }
    let slots = xinput::probe_slots();
    let devices = decide(&interfaces, nodes.as_ref(), &slots);
    let seen = !devices.is_empty()
        || !interfaces.is_empty()
        || slots
            .iter()
            .any(|s| s.online && s.vendor == Some(VENDOR) && s.product == Some(PRODUCT));
    let issue = seen.then(|| "飞智 APEX 5（37D7:2501）只读诊断：IG0x 固件映射不等同 XInput 槽位绑定，禁止软件马达输出。".to_owned());
    Ok((devices, issue))
}

#[cfg(all(
    feature = "wireless-receiver-process",
    not(feature = "wireless-receiver-lab")
))]
fn receiver_process_dto(d: &Value, candidate: bool, compiled: bool) -> Option<Value> {
    if !candidate || !compiled || !valid_receiver_arrival(d) {
        return None;
    }
    let revision = crate::digest(
        json!([
            d["id"],
            d["containerId"],
            d["path"],
            d["mappedPath"],
            d["receiverArrival"]
        ])
        .to_string()
        .as_bytes(),
    );
    Some(
        json!({"version":1,"route":"receiverProcessV1","candidate":true,"transport":"receiver","source":"process",
        "bindingRevision":revision,"maxLevel":26,"maxSeconds":crate::flydigi_lease::RECEIVER_PROCESS_MAX_SECS,
        "requiresFreshGesture":true,"sampleEvidence":"rc24-30s-process-left-right-stop","dailyVerified":false}),
    )
}

#[cfg(any(
    feature = "wireless-receiver-lab",
    feature = "wireless-receiver-process"
))]
fn valid_receiver_arrival(d: &Value) -> bool {
    d["receiverArrival"].as_array().is_some_and(|stamps| {
        stamps.len() == 2
            && stamps
                .iter()
                .all(|val| val.as_u64().is_some_and(|n| n != 0))
    })
}

#[cfg(any(
    feature = "wireless-receiver-lab",
    feature = "wireless-receiver-process"
))]
pub(crate) fn scan_receiver(id: &str) -> Result<Value> {
    let (devices, _) = scan()?;
    anyhow::ensure!(devices.len() == 1, "无线实验仅支持唯一的已识别 APEX 5。");
    let d = devices.into_iter().next().unwrap();
    anyhow::ensure!(
        d["id"] == id
            && d["receiverGrip"]["identityCandidate"] == true
            && valid_receiver_arrival(&d),
        "接收器身份、连接代次或唯一物理路径未确认，禁止输出。"
    );
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(n: u8) -> Container {
        [n; 16]
    }
    fn iface(mi: u16, container: Container, page: u16, col: u16) -> Interface {
        Interface {
            path: format!(r"\\?\hid#vid_37d7&pid_2501&mi_{mi:02x}&col{col:02x}#x"),
            mi,
            container: Some(container),
            attributes: Some((VENDOR, PRODUCT)),
            caps: Some(HidCaps {
                page,
                usage: 1,
                input: 32,
                output: 32,
                feature: 0,
            }),
            direct_ffa0: false,
            ig00: None,
        }
    }
    fn nodes(container: Container) -> UsbNodes {
        UsbNodes {
            parents: vec![(container, r"USB\VID_37D7&PID_2501\abc".into())],
            mi00: vec![(container, r"USB\VID_37D7&PID_2501&MI_00\abc".into())],
            ig: vec![(container, r"USB\VID_37D7&PID_2501&IG_00\abc".into())],
            wireless_parents: vec![],
            wired_parents: vec![],
            complete: true,
        }
    }
    fn wireless(mut nodes: UsbNodes) -> UsbNodes {
        nodes.wireless_parents = nodes.parents.clone();
        nodes
    }
    fn slot(vendor: u16, product: u16, online: bool, slot: u32) -> xinput::SlotProbe {
        xinput::SlotProbe {
            slot,
            online,
            vendor: Some(vendor),
            product: Some(product),
        }
    }
    #[test]
    fn strict_interface_and_usb_pnp_parsing() {
        for (path, mi) in [
            (r"\\?\HID#VID_37D7&PID_2501&MI_02&COL01#7&abc&0&0000", 2),
            (r"\\?\hid#vid_37d7&pid_2501&mi_02#x", 2),
            (r"\\?\hid#vid_37d7&pid_2501&mi_00#x", 0),
        ] {
            assert_eq!(mi_of(path), Some(mi));
        }
        for path in [
            r"\\?\hid#vid_37d7&pid_2501&mi_ffa0#x",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col1#x",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col01&foo#x",
            r"\\?\hid#vid_37d7&pid_2502&mi_02#x",
            r"\\?\hid#vid_20bc&pid_2501&mi_02#x",
            r"\\?\hid#vid_045e&pid_02e0&mi_00#x",
            r"\\?\hid#vid_37d7&pid_25010&mi_02#x",
        ] {
            assert_eq!(mi_of(path), None, "{path}");
        }
        assert!(is_usb_parent(r"USB\VID_37D7&PID_2501\abc"));
        assert!(is_usb_mi00(r"USB\VID_37D7&PID_2501&MI_00\abc"));
        assert!(!is_usb_parent(r"USB\VID_37D7&PID_2501&MI_00\abc"));
        assert!(!is_usb_parent(r"USB\VID_37D7&PID_2501"));
        assert!(!is_usb_parent(r"USB\VID_37D7&PID_2501\abc\def"));
        assert!(!is_usb_parent(r"ROOT\USB\VID_37D7&PID_2501\abc"));
        assert!(!is_usb_parent(r"USB\VID_37D7&PID_2502\abc"));
        assert!(!is_usb_mi00(r"USB\VID_37D7&PID_2501&MI_01\abc"));
        assert!(!is_usb_mi00(r"USB\VID_20BC&PID_2501&MI_00\abc"));
        assert_eq!(parse_container(&"AB".repeat(16)), Some([0xab; 16]));
        assert_eq!(parse_container(&"00".repeat(16)), None);
        let canonical =
            r"\\?\HID#VID_37D7&PID_2501&IG_00#7&abc&0&0000#{4D1E55B2-F16F-11CF-88CB-001111000030}";
        assert!(is_ig00_path(canonical));
        // Match the HID interface class provided by Windows, not a guessed GUID.
        let mut guid = windows_sys::core::GUID::from_u128(0);
        unsafe { HidD_GetHidGuid(&mut guid) };
        let suffix = format!(
            "#{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
            guid.data1,
            guid.data2,
            guid.data3,
            guid.data4[0],
            guid.data4[1],
            guid.data4[2],
            guid.data4[3],
            guid.data4[4],
            guid.data4[5],
            guid.data4[6],
            guid.data4[7]
        );
        assert_eq!(HID_CLASS_GUID, suffix);
        assert_eq!(
            hid_pnp_id(canonical).as_deref(),
            Some(r"HID\VID_37D7&PID_2501&IG_00\7&abc&0&0000")
        );
        for path in [
            r"\\?\hid#vid_37d7&pid_2501&ig_00#x#y",
            r"\\?\hid#vid_37d7&pid_2501&ig_00#x#{00000000-0000-0000-0000-000000000000}",
            r"\\?\hid#vid_37d7&pid_2501&ig_00#x\y",
            r"\\?\hid#vid_37d7&pid_2501&ig_00#",
            r"\\?\hid#vid_37d7&pid_2501&ig_00#x#{4D1E55B2-F16F-11CF-88CB-001111000030}extra",
            r"\\?\hid#vid_37d7&pid_25010&ig_00#x",
            r"\\?\hid#vid_20bc&pid_2501&ig_00#x",
        ] {
            assert!(!is_ig00_path(path), "{path}");
            assert_eq!(hid_pnp_id(path), None, "{path}");
        }
        for (token, canonical_group) in [("ig_02", "IG_02"), ("IG_0f", "IG_0F")] {
            let path = format!(r"\\?\hid#vid_37d7&pid_2501&{token}#inst");
            let group = IgGroup::parse(canonical_group).unwrap();
            assert_eq!(ig_group_of_path(&path), Some(group));
            assert!(is_ig_path(&path));
            let expected_hid = format!(r"HID\VID_37D7&PID_2501&{canonical_group}\inst");
            assert_eq!(hid_pnp_id(&path).as_deref(), Some(expected_hid.as_str()));
            let usb = format!(r"USB\VID_37D7&PID_2501&{canonical_group}\abc");
            assert_eq!(usb_ig_group(&usb), Some(group));
            assert!(is_usb_ig(&usb));
        }
        for path in [
            r"\\?\hid#vid_37d7&pid_2501&ig_10#inst",
            r"\\?\hid#vid_37d7&pid_2501&ig_0g#inst",
            r"\\?\hid#vid_37d7&pid_2501&ig_020#inst",
            r"\\?\hid#vid_37d7&pid_2501&ig_02&mi_00#inst",
            r"\\?\hid#vid_37d7&pid_2501&ig_02#inst#extra",
            r"\\?\hid#vid_37d7&pid_2501&ig_02#inst\extra",
            r"\\?\hid#vid_20bc&pid_2501&ig_02#inst",
            r"\\?\hid#vid_37d7&pid_2502&ig_02#inst",
        ] {
            assert_eq!(ig_group_of_path(path), None, "{path}");
            assert!(!is_ig_path(path), "{path}");
        }
        for usb in [
            r"USB\VID_37D7&PID_2501&IG_10\abc",
            r"USB\VID_37D7&PID_2501&IG_0G\abc",
            r"USB\VID_37D7&PID_2501&IG_020\abc",
            r"USB\VID_37D7&PID_2501&IG_02&MI_00\abc",
            r"USB\VID_37D7&PID_2501&IG_02\abc\def",
            r"USB\VID_20BC&PID_2501&IG_02\abc",
            r"USB\VID_37D7&PID_2502&IG_02\abc",
        ] {
            assert_eq!(usb_ig_group(usb), None, "{usb}");
        }
    }
    #[test]
    fn true_ffa0_and_mi00_distinguish_observation_from_binding() {
        let a = c(1);
        let interfaces = [
            iface(2, a, 0xffa0, 1),
            iface(2, a, 0xff, 2),
            iface(1, a, 1, 1),
        ];
        let s = [
            slot(VENDOR, PRODUCT, true, 1),
            slot(0x045e, 0x02e0, true, 2),
        ];
        let devices = decide(&interfaces, Some(&nodes(a)), &s);
        let d = &devices[0];
        assert_eq!(d["inputObserved"], true);
        assert_eq!(d["input"], true);
        assert_eq!(d["candidate"], true);
        assert_eq!(d["verified"], false);
        assert_eq!(d["outputVerified"], false);
        assert_eq!(d["access"], "readonly");
        assert_eq!(d["capabilities"]["gripAudio"], false);
        assert_eq!(d["capabilities"]["gripContinuous"], false);
        assert_eq!(d["capabilities"]["input"], true);
        assert_eq!(d["channelCount"], 0, "read-only candidate");
        assert_eq!(d["access"], "readonly");
        assert_eq!(d["candidate"], true);
        assert_eq!(d["outputVerified"], false);
        assert_eq!(d["settingsKey"], d["id"]);
        let caps = &d["hardwareCapabilities"];
        assert_eq!(caps["version"], 1);
        assert_eq!(caps["model"]["brand"], "flydigi");
        assert_eq!(caps["model"]["code"], "APEX5");
        assert_eq!(caps["model"]["vendorId"], "37D7");
        assert_eq!(caps["model"]["productId"], "2501");
        assert_eq!(caps["model"]["identity"], "flydigiVendorPid");
        assert_eq!(caps["evidence"]["inputObserved"], true);
        assert_eq!(caps["evidence"]["controllerConnection"], "unknown");
        assert_eq!(caps["evidence"]["physicalBinding"], "unverified");
        assert_eq!(caps["evidence"]["transport"], "unknown");
        assert_eq!(caps["evidence"]["receiver"], "unknown");
        assert_eq!(caps["output"]["applicationEligible"], false);
        assert_eq!(caps["output"]["hardwareVerified"], false);
        assert_eq!(caps["output"]["reason"], "readonly_candidate");
        assert_eq!(caps["audio"]["maxChannels"], 0);
        assert_eq!(caps["dsp"]["nominalShape"], "dualGripContinuous");
        assert_eq!(caps["dsp"]["enabledOutput"], "none");
        assert_eq!(caps["triggers"]["vibration"], "unknown");
        assert_eq!(caps["triggers"]["mechanicalResistance"], "documentedIntent");
        assert_eq!(caps["triggers"]["gamePulseEnabled"], false);
        assert_eq!(caps["triggers"]["gamePulseDefaultEnabled"], false);
        assert_eq!(caps["physical"]["positions"].as_array().unwrap().len(), 6);
        assert_eq!(caps["physical"]["positions"][0]["id"], "leftShoulder");
        assert_eq!(caps["physical"]["positions"][0]["presence"], "absent");
        assert_eq!(caps["physical"]["positions"][2]["id"], "leftGrip");
        assert_eq!(caps["physical"]["positions"][2]["presence"], "present");
        assert_eq!(caps["physical"]["positions"][4]["id"], "leftTrigger");
        assert_eq!(caps["physical"]["positions"][4]["presence"], "present");
        assert_eq!(caps["native"]["input"], false);
        assert_eq!(caps["native"]["rawM"], false);
        assert_eq!(caps["native"]["gyro"], false);
        assert_eq!(caps["native"]["dualSense"], false);
        assert_eq!(caps["native"]["driver"], false);
        assert_eq!(d["flydigiDiagnostics"]["ffa0Collections"], 1);
        assert_eq!(d["flydigiDiagnostics"]["mi00Present"], true);
        assert_eq!(
            d["flydigiDiagnostics"]["xinputSlots"][1]["vendorId"],
            "045E"
        );
        assert!(!output_verified(
            &json!({"brand":"flydigi","outputVerified":true})
        ));
        let other = c(2);
        assert_ne!(
            d["id"],
            decide(&[iface(2, other, 0xffa0, 1)], Some(&nodes(other)), &s)[0]["id"]
        );
    }
    #[test]
    fn path_identity_uses_grouped_interface_evidence_without_extra_pnp_lookup() {
        let a = c(1);
        let devices = decide(&[iface(2, a, 0xffa0, 1)], None, &[]);
        assert_eq!(devices.len(), 1);
        let caps = &devices[0]["hardwareCapabilities"];
        assert_eq!(caps["model"]["brand"], "flydigi");
        assert_eq!(caps["model"]["code"], "APEX5");
        assert_eq!(caps["model"]["vendorId"], "37D7");
        assert_eq!(caps["model"]["productId"], "2501");
        assert_eq!(caps["model"]["policy"], Value::Null);
        assert_eq!(caps["evidence"]["inputObserved"], false);
        assert_eq!(caps["evidence"]["physicalDevice"], "present");
        assert_eq!(caps["evidence"]["physicalBinding"], "unverified");
        assert_eq!(caps["output"]["applicationEligible"], false);
        assert_eq!(caps["output"]["hardwareVerified"], false);
        assert_eq!(caps["output"]["reason"], "readonly_candidate");
    }
    #[test]
    fn wireless_receiver_presence_is_independent_of_verified_mapped_input() {
        let a = c(1);
        let devices = decide(
            &[iface(2, a, 0xffa0, 1)],
            Some(&wireless(nodes(a))),
            &[slot(VENDOR, PRODUCT, true, 1)],
        );
        let d = &devices[0];
        let caps = &d["hardwareCapabilities"];
        assert_eq!(caps["evidence"]["receiver"], "present");
        assert_eq!(caps["evidence"]["transport"], "receiver");
        // A receiver description never confirms that a wireless controller is
        // awake, nor does it bind an XInput slot to this container.
        assert_eq!(caps["evidence"]["controllerConnection"], "unknown");
        assert_eq!(caps["evidence"]["physicalBinding"], "unverified");
        assert_eq!(caps["evidence"]["inputObserved"], true);
        assert_eq!(caps["mappedInput"]["mappedPhysicalBindingVerified"], false);
        assert_eq!(caps["mappedInput"]["descriptor"], Value::Null);
        assert_eq!(d["mappedPhysicalBindingVerified"], false);
        assert_eq!(d["flydigiDiagnostics"]["wirelessReceiverPresent"], true);
        assert_eq!(d["flydigiDiagnostics"]["controllerFreshSample"], false);
        assert_eq!(caps["output"]["applicationEligible"], false);
        assert_eq!(caps["output"]["hardwareVerified"], false);
        assert_eq!(caps["native"]["input"], false);
    }

    fn mapped_iface_with(
        container: Container,
        instance: &str,
        group: IgGroup,
        bus: capabilities::FlydigiBus,
        descriptor: Descriptor,
    ) -> Interface {
        let path = format!(
            r"\\?\hid#vid_37d7&pid_2501&{}#{instance}",
            group.as_str().to_ascii_lowercase()
        );
        let usb_instance = r"USB\VID_37D7&PID_2501\abc".to_owned();
        let identity = MappedIdentity {
            device_id: catalog::flydigi_id(&container),
            container,
            path: path.to_ascii_lowercase(),
            hid_instance: format!(r"HID\VID_37D7&PID_2501&{}\{}", group.as_str(), instance),
            usb_instance,
            arrival: Some(1),
            usb_arrival: Some(1),
            descriptor: descriptor.clone(),
            interface_group: group,
            bus,
        };
        Interface {
            path,
            mi: 0,
            container: Some(container),
            attributes: Some((VENDOR, PRODUCT)),
            caps: Some(HidCaps {
                page: 1,
                usage: 5,
                input: 15,
                output: 0,
                feature: 0,
            }),
            direct_ffa0: false,
            ig00: Some(VerifiedIg {
                identity,
                descriptor,
            }),
        }
    }

    fn mapped_iface(container: Container, instance: &str, descriptor: Descriptor) -> Interface {
        mapped_iface_with(
            container,
            instance,
            IgGroup::parse("IG_00").unwrap(),
            capabilities::FlydigiBus::Wireless,
            descriptor,
        )
    }

    fn wired(mut nodes: UsbNodes) -> UsbNodes {
        nodes.wired_parents = nodes.parents.clone();
        nodes
    }

    #[test]
    fn direct_grip_path_and_chain_require_exact_wired_unique_collection() {
        let container = c(9);
        let hid_id = r"HID\VID_37D7&PID_2501&MI_02&COL01\abc";
        let mi_id = r"USB\VID_37D7&PID_2501&MI_02\abc";
        let usb_id = r"USB\VID_37D7&PID_2501\abc";
        let node =
            |id: &str, parent: Option<&str>, bus: Option<&str>, started: bool| discovery::PnpNode {
                id: id.to_owned(),
                container: Some(container),
                present: true,
                started,
                parent: parent.map(str::to_owned),
                bus_description: bus.map(str::to_owned),
                arrival: Some(1),
            };
        let hid = node(hid_id, Some(mi_id), None, true);
        let mi = node(mi_id, Some(usb_id), None, true);
        let usb = node(
            usb_id,
            Some(r"USB\ROOT_HUB30\hub"),
            Some(" Flydigi APEX5 "),
            true,
        );
        assert!(direct_chain_ok(
            &hid, &mi, &usb, container, hid_id, mi_id, usb_id
        ));
        let mut bad_bus = usb.clone();
        bad_bus.bus_description = Some("Flydigi APEX5 Wireless".into());
        assert!(!direct_chain_ok(
            &hid, &mi, &bad_bus, container, hid_id, mi_id, usb_id
        ));
        let mut bad_container = mi.clone();
        bad_container.container = Some(c(10));
        assert!(!direct_chain_ok(
            &hid,
            &bad_container,
            &usb,
            container,
            hid_id,
            mi_id,
            usb_id
        ));
        let not_started = node(mi_id, Some(usb_id), None, false);
        assert!(!direct_chain_ok(
            &hid,
            &not_started,
            &usb,
            container,
            hid_id,
            mi_id,
            usb_id
        ));
        let mut wrong_parent = hid.clone();
        wrong_parent.parent = Some(r"USB\VID_37D7&PID_2501&MI_02\other".into());
        assert!(!direct_chain_ok(
            &wrong_parent,
            &mi,
            &usb,
            container,
            hid_id,
            mi_id,
            usb_id
        ));
        for path in [
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col02#abc",
            r"\\?\hid#vid_37d7&pid_2501&ig_00#abc",
            r"\\?\hid#vid_20bc&pid_2501&mi_02&col01#abc",
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#abc#extra",
        ] {
            assert!(!is_direct_ffa0_path(path), "{path}");
        }
        let path =
            r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#abc#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert!(is_direct_ffa0_path(path));
        assert_eq!(
            direct_hid_pnp_id(path).as_deref(),
            Some(r"HID\VID_37D7&PID_2501&MI_02&COL01\abc")
        );
    }

    fn pnp(
        id: &str,
        parent: Option<&str>,
        container: Container,
        present: bool,
        started: bool,
    ) -> discovery::PnpNode {
        discovery::PnpNode {
            id: id.to_owned(),
            container: Some(container),
            present,
            started,
            parent: parent.map(str::to_owned),
            bus_description: None,
            arrival: Some(1),
        }
    }

    #[test]
    fn direct_hid_usb_parent_chain_must_be_present_started_and_same_container() {
        let a = c(1);
        const HID: &str = r"HID\VID_37D7&PID_2501&IG_00\x";
        const USB_IG: &str = r"USB\VID_37D7&PID_2501&IG_00\x";
        const MI00: &str = r"USB\VID_37D7&PID_2501&MI_00\x";
        const USB: &str = r"USB\VID_37D7&PID_2501\x";
        const ROOT: &str = r"USB\ROOT_HUB30\hub";
        let valid = [
            pnp(HID, Some(USB_IG), a, true, true),
            pnp(USB_IG, Some(MI00), a, true, true),
            pnp(MI00, Some(USB), a, true, true),
            pnp(USB, Some(ROOT), a, true, true),
        ];
        let group = IgGroup::parse("IG_00").unwrap();
        assert!(valid_chain(&valid, a, group));
        for mutate in [
            (|n: &mut [discovery::PnpNode]| n[0].parent = Some(MI00.into()))
                as fn(&mut [discovery::PnpNode]),
            |n| n[1].parent = Some(USB.into()),
            |n| n[2].parent = Some(USB_IG.into()),
            |n| n[3].parent = None,
            |n| n[0].parent = Some(r"USB\VID_37D7&PID_2501&IG_00\other".into()),
            |n| n[1].parent = Some(r"USB\VID_37D7&PID_2501&MI_00\other".into()),
            |n| n[2].parent = Some(r"USB\VID_37D7&PID_2501\other".into()),
            |n| n[0].container = Some([2; 16]),
            |n| n[1].present = false,
            |n| n[2].started = false,
            |n| n[3].started = false,
        ] {
            let mut bad = valid.clone();
            mutate(&mut bad);
            assert!(!valid_chain(&bad, a, group));
        }
        assert!(!valid_chain(&[], a, group));
        assert!(!valid_chain(&valid[..3], a, group));
        let group02 = IgGroup::parse("IG_02").unwrap();
        let valid02 = [
            pnp(
                r"HID\VID_37D7&PID_2501&IG_02\x",
                Some(r"USB\VID_37D7&PID_2501&IG_02\x"),
                a,
                true,
                true,
            ),
            pnp(r"USB\VID_37D7&PID_2501&IG_02\x", Some(MI00), a, true, true),
            pnp(MI00, Some(USB), a, true, true),
            pnp(USB, Some(ROOT), a, true, true),
        ];
        assert!(valid_chain(&valid02, a, group02));
        assert!(!valid_chain(&valid02, a, group));
        let mut mixed = valid02.clone();
        mixed[0].parent = Some(r"USB\VID_37D7&PID_2501&IG_03\other".into());
        assert!(!valid_chain(&mixed, a, group02));
    }

    #[test]
    fn verified_mapped_input_is_independent_per_container_and_never_output() {
        let a = c(1);
        let b = c(2);
        let descriptor = mapped_input::expected_descriptor();
        let mut nodes = UsbNodes {
            parents: vec![
                (a, r"USB\VID_37D7&PID_2501\abc".into()),
                (b, r"USB\VID_37D7&PID_2501\def".into()),
            ],
            wireless_parents: vec![
                (a, r"USB\VID_37D7&PID_2501\abc".into()),
                (b, r"USB\VID_37D7&PID_2501\def".into()),
            ],
            wired_parents: vec![],
            mi00: vec![
                (a, r"USB\VID_37D7&PID_2501&MI_00\abc".into()),
                (b, r"USB\VID_37D7&PID_2501&MI_00\def".into()),
            ],
            ig: vec![
                (a, r"USB\VID_37D7&PID_2501&IG_00\abc".into()),
                (b, r"USB\VID_37D7&PID_2501&IG_00\def".into()),
            ],
            complete: true,
        };
        nodes.parents.sort();
        let devices = decide(
            &[
                mapped_iface(a, "one", descriptor.clone()),
                mapped_iface(b, "two", descriptor),
            ],
            Some(&nodes),
            &[],
        );
        assert_eq!(devices.len(), 2);
        for device in &devices {
            let caps = &device["hardwareCapabilities"];
            assert_eq!(device["mappedPhysicalBindingVerified"], true);
            assert_eq!(device["mappedInput"]["mappedPhysicalBindingVerified"], true);
            assert_eq!(device["mappedInput"]["source"], mapped_input::SOURCE);
            assert!(device["mappedInput"]["descriptor"].is_object());
            // No XInput slot is online: mapped evidence is still independently
            // readable, but legacy input/inputObserved must stay false.
            assert_eq!(device["input"], false);
            assert_eq!(device["inputObserved"], false);
            assert_eq!(caps["mappedInput"], device["mappedInput"]);
            assert_eq!(caps["mappedInput"]["mappedPhysicalBindingVerified"], true);
            assert_eq!(caps["evidence"]["inputObserved"], false);
            assert_eq!(caps["evidence"]["physicalBinding"], "unverified");
            assert_eq!(caps["evidence"]["receiver"], "present");
            assert_eq!(caps["evidence"]["transport"], "receiver");
            assert_eq!(caps["evidence"]["controllerConnection"], "unknown");
            assert_eq!(caps["output"]["applicationEligible"], false);
            assert_eq!(caps["output"]["hardwareVerified"], false);
            assert_eq!(caps["output"]["reason"], "readonly_candidate");
            assert_eq!(caps["native"]["input"], false);
            assert_eq!(device["flydigiDiagnostics"]["slotObservation"], false);
            assert_eq!(device["flydigiDiagnostics"]["controllerFreshSample"], false);
            assert_eq!(
                device["flydigiDiagnostics"]["mappedPhysicalBindingVerified"],
                true
            );
            assert_eq!(device["flydigiDiagnostics"]["exactOnlineSlots"], 0);
            assert_eq!(device["access"], "readonly");
            assert!(device["mappedPath"].as_str().is_some_and(is_ig00_path));
        }
        assert_ne!(devices[0]["id"], devices[1]["id"]);
    }

    fn nodes_group(container: Container, group: IgGroup) -> UsbNodes {
        let mut nodes = nodes(container);
        nodes.ig = vec![(
            container,
            format!(r"USB\VID_37D7&PID_2501&{}\abc", group.as_str()),
        )];
        nodes
    }

    #[test]
    fn typed_ig02_and_other_groups_preserve_bus_and_readonly_boundaries() {
        let a = c(1);
        let descriptor = mapped_input::expected_descriptor();
        for (token, bus, graph) in [
            (
                "IG_02",
                capabilities::FlydigiBus::Wired,
                wired(nodes_group(a, IgGroup::parse("IG_02").unwrap())),
            ),
            (
                "IG_01",
                capabilities::FlydigiBus::Wireless,
                wireless(nodes_group(a, IgGroup::parse("IG_01").unwrap())),
            ),
            (
                "IG_0F",
                capabilities::FlydigiBus::Wired,
                wired(nodes_group(a, IgGroup::parse("IG_0F").unwrap())),
            ),
        ] {
            let group = IgGroup::parse(token).unwrap();
            let devices = decide(
                &[mapped_iface_with(a, "one", group, bus, descriptor.clone())],
                Some(&graph),
                &[],
            );
            assert_eq!(devices.len(), 1, "{token}");
            let d = &devices[0];
            let caps = &d["hardwareCapabilities"];
            assert_eq!(d["mappedPhysicalBindingVerified"], true, "{token}");
            assert_eq!(d["mappedInput"]["interfaceGroup"], group.as_str());
            assert_eq!(caps["mappedInput"]["interfaceGroup"], group.as_str());
            assert_eq!(
                d["mappedPath"]
                    .as_str()
                    .and_then(ig_group_of_path)
                    .map(IgGroup::as_str)
                    .as_deref(),
                Some(group.as_str().as_str())
            );
            assert_eq!(d["outputVerified"], false);
            assert_eq!(caps["output"]["applicationEligible"], false);
            assert_eq!(caps["output"]["hardwareVerified"], false);
            assert_eq!(caps["audio"]["maxChannels"], 0);
            assert_eq!(caps["evidence"]["physicalBinding"], "unverified");
            assert_eq!(caps["physical"]["positions"][0]["presence"], "absent");
            assert_eq!(caps["physical"]["positions"][2]["presence"], "present");
            assert_eq!(caps["physical"]["positions"][4]["presence"], "present");
            assert_eq!(caps["physical"]["positions"][5]["presence"], "present");
            assert_eq!(caps["native"]["input"], false);
            assert_eq!(caps["native"]["rawM"], false);
            assert_eq!(caps["native"]["gyro"], false);
            assert_eq!(d["input"], false);
            let (transport, receiver, connection) = match bus {
                capabilities::FlydigiBus::Wireless => (
                    "receiver",
                    "present",
                    "receiver-present-controller-unconfirmed",
                ),
                capabilities::FlydigiBus::Wired => ("usb", "absent", "usb-wired-present"),
                capabilities::FlydigiBus::Unknown => {
                    ("unknown", "unknown", "usb-or-2.4g-unconfirmed")
                }
            };
            assert_eq!(d["transport"], transport);
            assert_eq!(caps["evidence"]["transport"], transport);
            assert_eq!(caps["evidence"]["receiver"], receiver);
            assert_eq!(d["flydigiDiagnostics"]["transport"], transport);
            assert_eq!(d["flydigiDiagnostics"]["connection"], connection);
            assert_eq!(d["flydigiDiagnostics"]["interfaceGroup"], group.as_str());
            assert_eq!(
                d["flydigiDiagnostics"]["mappedPhysicalBindingVerified"],
                true
            );
        }
    }

    #[test]
    fn mixed_groups_duplicate_groups_and_bus_mismatch_fail_mapped() {
        let a = c(1);
        let group = IgGroup::parse("IG_02").unwrap();
        let descriptor = mapped_input::expected_descriptor();
        let iface = mapped_iface_with(
            a,
            "one",
            group,
            capabilities::FlydigiBus::Wired,
            descriptor.clone(),
        );
        let plain = wired(nodes_group(a, group));
        let mut unknown_bus = plain.clone();
        unknown_bus.wired_parents.clear();
        let mut both_buses = plain.clone();
        both_buses.wireless_parents = both_buses.parents.clone();
        let mut mixed_parent = plain.clone();
        mixed_parent.ig = vec![(a, r"USB\VID_37D7&PID_2501&IG_03\abc".into())];
        let mut duplicate_group = plain.clone();
        duplicate_group
            .ig
            .push((a, r"USB\VID_37D7&PID_2501&IG_03\second".into()));
        let mut missing_parent = plain.clone();
        missing_parent.mi00.clear();
        let mut wrong_bus_identity = iface.clone();
        wrong_bus_identity.ig00.as_mut().unwrap().identity.bus = capabilities::FlydigiBus::Wireless;
        let mut wrong_group = iface.clone();
        wrong_group.ig00.as_mut().unwrap().identity.interface_group =
            IgGroup::parse("IG_03").unwrap();
        for (interfaces, graph) in [
            (vec![iface.clone()], Some(&unknown_bus)),
            (vec![iface.clone()], Some(&both_buses)),
            (vec![iface.clone()], Some(&mixed_parent)),
            (vec![iface.clone()], Some(&duplicate_group)),
            (vec![iface.clone()], Some(&missing_parent)),
            (vec![wrong_bus_identity], Some(&plain)),
            (vec![wrong_group], Some(&plain)),
        ] {
            let devices = decide(&interfaces, graph, &[slot(VENDOR, PRODUCT, true, 1)]);
            assert!(!devices.is_empty());
            assert!(
                devices.iter().all(|d| {
                    d["mappedPhysicalBindingVerified"] == false
                        && d["mappedInput"]["mappedPhysicalBindingVerified"] == false
                        && d["mappedInput"]["descriptor"].is_null()
                        && d["mappedInput"].get("interfaceGroup").is_none()
                        && d["hardwareCapabilities"]["mappedInput"]
                            .get("interfaceGroup")
                            .is_none()
                        && d["mappedPath"] == ""
                        && d["outputVerified"] == false
                        && d["hardwareCapabilities"]["output"]["applicationEligible"] == false
                        && d["hardwareCapabilities"]["output"]["hardwareVerified"] == false
                }),
                "{devices:?}"
            );
        }
        let unknown = decide(&[iface], Some(&unknown_bus), &[]);
        assert_eq!(unknown[0]["transport"], "unknown");
        assert_eq!(
            unknown[0]["hardwareCapabilities"]["evidence"]["receiver"],
            "unknown"
        );
        assert_eq!(
            unknown[0]["hardwareCapabilities"]["evidence"]["transport"],
            "unknown"
        );
    }

    #[test]
    fn receiver_validation_scanner_separates_transport_uniqueness_and_pulse_history() {
        let a = c(1);
        let bus = capabilities::FlydigiBus::Wireless;
        let group = IgGroup::parse("IG_01").unwrap();
        let graph = wireless(nodes_group(a, group));
        let mut vendor = iface(2, a, 0xffa0, 1);
        vendor.direct_ffa0 = true;
        let mapped = mapped_iface_with(a, "one", group, bus, mapped_input::expected_descriptor());
        let evidence = |items: &[Interface], graph: &UsbNodes, chain_pass| {
            decide_with_chain(items, Some(graph), &[], |_, _, _, bus| {
                bus == capabilities::FlydigiBus::Wireless && chain_pass
            })[0]
                .clone()
        };
        let devices = [mapped.clone(), vendor.clone()];
        let d = evidence(&devices, &graph, true);
        assert_eq!(d["receiverGrip"]["identityCandidate"], true);
        assert_eq!(d["directGripCandidate"], false);
        assert_eq!(
            d["hardwareCapabilities"]["output"]["applicationEligible"],
            false
        );
        assert_eq!(d["receiverGrip"]["continuousVerified"], false);
        assert_eq!(d["channelCount"], 0);
        assert_eq!(
            d["receiverGrip"]["shortPulseEvidence"],
            "type128-fw7.0.4.5-left-right-stopped"
        );
        let mut broken = vendor.clone();
        broken.direct_ffa0 = false;
        let mut unidentified = mapped.clone();
        unidentified.container = None;
        let mut spoofed = graph.clone();
        spoofed.wired_parents = spoofed.parents.clone();
        for x in [
            evidence(&devices, &graph, false),
            evidence(&devices, &spoofed, true),
            evidence(&[mapped.clone(), broken], &graph, true),
            evidence(
                &[mapped.clone(), vendor.clone(), vendor.clone()],
                &graph,
                true,
            ),
            evidence(
                &[mapped.clone(), vendor.clone(), unidentified],
                &graph,
                true,
            ),
            evidence(&[mapped, vendor], &wired(nodes_group(a, group)), true),
        ] {
            assert_eq!(x["receiverGrip"]["identityCandidate"], false);
            assert_eq!(x["receiverGrip"]["labAvailable"], false);
        }
    }

    #[test]
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    fn receiver_daily_dto_requires_real_scanner_proof_and_nonzero_arrival() {
        let a = c(1);
        let group = IgGroup::parse("IG_01").unwrap();
        let mut vendor = iface(2, a, 0xffa0, 1);
        vendor.direct_ffa0 = true;
        let mapped = mapped_iface_with(
            a,
            "one",
            group,
            capabilities::FlydigiBus::Wireless,
            mapped_input::expected_descriptor(),
        );
        let graph = wireless(nodes_group(a, group));
        let d = decide_with_chain(&[mapped, vendor], Some(&graph), &[], |_, _, _, bus| {
            bus == capabilities::FlydigiBus::Wireless
        })[0]
            .clone();
        assert_eq!(d["receiverGrip"]["identityCandidate"], true);
        let candidate = receiver_process_dto(&d, true, true).unwrap();
        assert_eq!(candidate["source"], "process");
        assert_eq!(candidate["maxSeconds"], 900);
        assert_eq!(candidate["dailyVerified"], false);
        assert!(receiver_process_dto(&d, true, false).is_none());
        assert!(receiver_process_dto(&d, false, true).is_none());
        let mut bad = d.clone();
        bad["receiverArrival"] = json!([1, 0]);
        assert!(receiver_process_dto(&bad, true, true).is_none());
        for key in ["containerId", "path", "mappedPath", "receiverArrival"] {
            let mut changed = d.clone();
            changed[key] = if key == "receiverArrival" {
                json!([2, 3])
            } else {
                json!("different")
            };
            assert_ne!(
                receiver_process_dto(&changed, true, true).unwrap()["bindingRevision"],
                candidate["bindingRevision"]
            );
        }
    }

    #[test]
    fn duplicate_collection_wrong_identity_bad_descriptor_and_incomplete_graph_fail_mapped() {
        let a = c(1);
        let descriptor = mapped_input::expected_descriptor();
        let good = mapped_iface(a, "one", descriptor.clone());
        let mut duplicate = nodes(a);
        duplicate
            .ig
            .push((a, r"USB\VID_37D7&PID_2501&IG_00\second".into()));
        let duplicate_interfaces = [good.clone(), mapped_iface(a, "two", descriptor.clone())];
        let plain = nodes(a);
        for (interfaces, graph) in [
            (&duplicate_interfaces[..], &duplicate),
            (&duplicate_interfaces[..], &plain),
        ] {
            let devices = decide(interfaces, Some(graph), &[slot(VENDOR, PRODUCT, true, 1)]);
            assert!(!devices.is_empty());
            assert!(devices.iter().all(|d| {
                d["mappedPhysicalBindingVerified"] == false
                    && d["mappedInput"]["mappedPhysicalBindingVerified"] == false
                    && d["mappedInput"]["descriptor"].is_null()
                    && d["hardwareCapabilities"]["mappedInput"]["descriptor"].is_null()
                    && d["mappedPath"] == ""
                    && d["outputVerified"] == false
                    && d["hardwareCapabilities"]["output"]["applicationEligible"] == false
            }));
        }
        let mut wrong_container = good.clone();
        wrong_container.ig00.as_mut().unwrap().identity.container = c(2);
        let mut wrong_path = good.clone();
        wrong_path.ig00.as_mut().unwrap().identity.path =
            r"\\?\hid#vid_37d7&pid_2501&ig_00#other".into();
        let mut bad_descriptor = good.clone();
        bad_descriptor
            .ig00
            .as_mut()
            .unwrap()
            .descriptor
            .input_report_bytes = 16;
        let mut wrong_id = good.clone();
        wrong_id.ig00.as_mut().unwrap().identity.device_id = "forged".into();
        let mut incomplete = nodes(a);
        incomplete.complete = false;
        let mut duplicate_parent = nodes(a);
        duplicate_parent
            .parents
            .push((a, r"USB\VID_37D7&PID_2501\second".into()));
        for (interfaces, graph) in [
            (vec![wrong_container], Some(&plain)),
            (vec![wrong_path], Some(&plain)),
            (vec![bad_descriptor], Some(&plain)),
            (vec![wrong_id], Some(&plain)),
            (vec![good.clone()], Some(&incomplete)),
            (vec![good.clone()], Some(&duplicate_parent)),
            (vec![good.clone()], None),
        ] {
            let devices = decide(&interfaces, graph, &[slot(VENDOR, PRODUCT, true, 1)]);
            assert!(!devices.is_empty());
            assert!(
                devices
                    .iter()
                    .all(|d| d["mappedPhysicalBindingVerified"] == false
                        && d["mappedInput"]["descriptor"].is_null()
                        && d["mappedPath"] == ""
                        && d["outputVerified"] == false
                        && d["hardwareCapabilities"]["output"]["applicationEligible"] == false),
                "{devices:?}"
            );
        }
    }

    #[test]
    fn incomplete_or_ambiguous_evidence_still_shows_candidate_without_input() {
        let a = c(1);
        let valid = [iface(2, a, 0xffa0, 1)];
        let s = [slot(VENDOR, PRODUCT, true, 1)];
        let mut missing = nodes(a);
        missing.mi00.clear();
        let mut repeated = nodes(a);
        repeated.parents.push((c(2), "other".into()));
        let mut wrong = nodes(a);
        wrong.mi00[0].0 = c(2);
        let bad_page = [iface(2, a, 0xff, 1)];
        let mut bad_attrs = iface(2, a, 0xffa0, 1);
        bad_attrs.attributes = Some((0x20bc, PRODUCT));
        for ds in [
            decide(&valid, Some(&missing), &s),
            decide(&valid, Some(&repeated), &s),
            decide(&valid, Some(&wrong), &s),
            decide(&bad_page, Some(&nodes(a)), &s),
            decide(&[bad_attrs], Some(&nodes(a)), &s),
            decide(&valid, None, &s),
            decide(&[], Some(&nodes(a)), &s),
            decide(
                &valid,
                Some(&nodes(a)),
                &[
                    slot(VENDOR, PRODUCT, true, 0),
                    slot(VENDOR, PRODUCT, true, 1),
                ],
            ),
            decide(
                &valid,
                Some(&nodes(a)),
                &[
                    slot(VENDOR, PRODUCT, false, 0),
                    slot(0x045e, 0x02e0, true, 1),
                ],
            ),
        ] {
            assert!(!ds.is_empty());
            assert!(ds.iter().all(|d| d["inputObserved"] == false
                && d["candidate"] == true
                && d["outputVerified"] == false
                && d["hardwareCapabilities"]["output"]["applicationEligible"] == false
                && d["hardwareCapabilities"]["output"]["hardwareVerified"] == false
                && d["hardwareCapabilities"]["audio"]["maxChannels"] == 0
                && d["hardwareCapabilities"]["evidence"]["inputObserved"] == false));
        }
        let a = c(1);
        let observed = decide(
            &[iface(2, a, 0xffa0, 1)],
            Some(&nodes(a)),
            &[slot(VENDOR, PRODUCT, true, 1)],
        );
        assert_eq!(
            observed[0]["hardwareCapabilities"]["model"]["code"],
            "APEX5"
        );
        assert_eq!(
            observed[0]["hardwareCapabilities"]["evidence"]["inputObserved"],
            true
        );
        assert_eq!(
            observed[0]["hardwareCapabilities"]["output"]["applicationEligible"],
            false
        );
        assert_eq!(
            observed[0]["hardwareCapabilities"]["output"]["reason"],
            "readonly_candidate"
        );
        assert_eq!(
            observed[0]["hardwareCapabilities"]["triggers"]["mechanicalResistance"],
            "documentedIntent"
        );
        // A valid USB parent still identifies the model, but without the FFA0
        // collection input is not observed and output stays forbidden.
        let usb_only = decide(&[], Some(&nodes(a)), &[slot(VENDOR, PRODUCT, true, 1)]);
        assert_eq!(
            usb_only[0]["hardwareCapabilities"]["model"]["code"],
            "APEX5"
        );
        assert_eq!(
            usb_only[0]["hardwareCapabilities"]["evidence"]["inputObserved"],
            false
        );
        assert_eq!(
            usb_only[0]["hardwareCapabilities"]["output"]["reason"],
            "readonly_candidate"
        );
    }

    #[test]
    fn dto_rejects_vid_collision_and_never_authorizes_output() {
        let a = c(1);
        let other = c(2);
        let mut forged = iface(2, a, 0xffa0, 1);
        forged.path = r"\\?\hid#vid_20bc&pid_2501&mi_02&col01#x".into();
        let devices = decide(
            &[forged],
            Some(&nodes(other)),
            &[slot(VENDOR, PRODUCT, true, 1)],
        );
        assert_eq!(devices.len(), 2);
        let d = &devices[0];
        assert_eq!(d["hardwareCapabilities"]["model"]["brand"], "unknown");
        assert_eq!(d["hardwareCapabilities"]["model"]["vendorId"], "20BC");
        assert_eq!(d["hardwareCapabilities"]["model"]["productId"], "2501");
        assert_eq!(
            d["hardwareCapabilities"]["output"]["reason"],
            "unsupported_product"
        );
        assert_eq!(d["hardwareCapabilities"]["audio"]["maxChannels"], 0);
        assert_eq!(
            d["hardwareCapabilities"]["output"]["applicationEligible"],
            false
        );
        assert_eq!(
            d["hardwareCapabilities"]["output"]["hardwareVerified"],
            false
        );
        assert!(
            d["hardwareCapabilities"]["physical"]["positions"]
                .as_array()
                .unwrap()
                .iter()
                .all(|position| position["presence"] == "unknown")
        );
    }
}
