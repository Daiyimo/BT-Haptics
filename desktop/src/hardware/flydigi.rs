// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! APEX 5 USB candidate discovery, read-only. A physical USB container and a
//! matching XInput VID/PID slot are separate observations, not proof of binding.
use super::{catalog, discovery, xinput};
use crate::capability;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;

pub(super) const VENDOR: u16 = 0x37d7;
pub(super) const PRODUCT: u16 = 0x2501;
pub(super) const PID: &str = "2501";
const USB_PREFIX: &str = r"USB\VID_37D7&PID_2501";
type Container = [u8; 16];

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
        .is_some_and(|rest| rest.starts_with('\\') && rest.len() > 1)
}

fn is_usb_mi00(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    upper
        .strip_prefix(USB_PREFIX)
        .and_then(|rest| rest.strip_prefix("&MI_00\\"))
        .is_some_and(|tail| !tail.is_empty())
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
        self.page == 0xffa0 && self.input > 0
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

#[derive(Default)]
struct UsbNodes {
    parents: Vec<(Container, String)>,
    mi00: Vec<(Container, String)>,
    complete: bool,
}
fn usb_nodes() -> Option<UsbNodes> {
    let ids = discovery::enumerate(None).ok()?;
    let mut nodes = UsbNodes {
        complete: true,
        ..Default::default()
    };
    for id in ids {
        let target = if is_usb_parent(&id) {
            &mut nodes.parents
        } else if is_usb_mi00(&id) {
            &mut nodes.mi00
        } else {
            continue;
        };
        if let Some(container) = discovery::container_id(&id) {
            target.push((container, id));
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

// This build has no direct physical-slot mapping, even if a caller supplies
// forged JSON or a fitting candidate is present. Do not enable output until
// a separately verified physical binding exists.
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
}
impl Interface {
    fn vendor_identity(&self) -> bool {
        self.mi == 2
            && self.attributes == Some((VENDOR, PRODUCT))
            && self.caps.is_some_and(HidCaps::vendor_identity)
    }
    fn diagnostic(&self) -> Value {
        json!({"mi":format!("{:02X}", self.mi), "attributesMatch":self.attributes.map(|v| v == (VENDOR, PRODUCT)),
            "usagePage":self.caps.map(|c| format!("{:04X}", c.page)),
            "usage":self.caps.map(|c| format!("{:04X}", c.usage)),
            "inputReportBytes":self.caps.map(|c| c.input),
            "outputReportBytes":self.caps.map(|c| c.output),
            "featureReportBytes":self.caps.map(|c| c.feature),
            "vendorIdentity":self.vendor_identity()})
    }
}

fn decide(
    interfaces: &[Interface],
    nodes: Option<&UsbNodes>,
    slots: &[xinput::SlotProbe],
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
        let path = vendor.first().map(|i| i.path.as_str()).unwrap_or("");
        let usb_identity = nodes.is_some_and(|nodes| {
            nodes.parents.iter().any(|(c, _)| c == container)
                || nodes.mi00.iter().any(|(c, _)| c == container)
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
            observed,
            usb_identity || path_identity,
        );
        device["flydigiDiagnostics"] = json!({
            "usbParentPresent": parent_count == 1, "mi00Present": mi00_count == 1,
            "usbParentCount": parent_count, "mi00Count": mi00_count,
            "usbEnumerationComplete": nodes.is_some_and(|n| n.complete),
            "ffa0Collections": vendor.len(), "collections": group.iter().map(|i|i.diagnostic()).collect::<Vec<_>>(),
            "xinputSlots": slots, "exactOnlineSlots": exact,
            "physicalBindingVerified": false, "outputVerified": false,
            "connection":"usb-or-2.4g-unconfirmed"
        });
        devices.push(device);
    }
    devices
}

pub(super) fn scan() -> Result<(Vec<Value>, Option<String>)> {
    let nodes = usb_nodes();
    let mut interfaces = Vec::new();
    for path in discovery::hid_paths().unwrap_or_default() {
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
        interfaces.push(Interface {
            path,
            mi,
            container,
            attributes,
            caps,
        });
    }
    let slots = xinput::probe_slots();
    let devices = decide(&interfaces, nodes.as_ref(), &slots);
    let seen = !devices.is_empty()
        || !interfaces.is_empty()
        || slots
            .iter()
            .any(|s| s.online && s.vendor == Some(VENDOR) && s.product == Some(PRODUCT));
    let issue = seen.then(|| "飞智 APEX 5（37D7:2501）仅候选只读诊断：XInput 槽位与物理容器尚未直接绑定验证，禁止软件马达输出。".to_owned());
    Ok((devices, issue))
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
        }
    }
    fn nodes(container: Container) -> UsbNodes {
        UsbNodes {
            parents: vec![(container, r"USB\VID_37D7&PID_2501\abc".into())],
            mi00: vec![(container, r"USB\VID_37D7&PID_2501&MI_00\abc".into())],
            complete: true,
        }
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
        assert!(!is_usb_mi00(r"USB\VID_37D7&PID_2501&MI_01\abc"));
        assert!(!is_usb_mi00(r"USB\VID_20BC&PID_2501&MI_00\abc"));
        assert_eq!(parse_container(&"AB".repeat(16)), Some([0xab; 16]));
        assert_eq!(parse_container(&"00".repeat(16)), None);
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
        assert_eq!(d["channelCount"], 2);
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
        assert_eq!(caps["physical"]["positions"][4]["presence"], "unknown");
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
