// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{catalog, field, from_wide, wide, xinput};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*, Properties::*},
    Foundation::{DEVPROPKEY, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::*,
    System::Diagnostics::ToolHelp::*,
};
use windows_sys::core::{GUID, w};

pub fn vendor_running() -> bool {
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return false;
        }
        let _snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(raw, &mut entry);
        while more != 0 {
            if matches!(
                from_wide(&entry.szExeFile).to_ascii_lowercase().as_str(),
                "aipan70.exe" | "newaipan.exe" | "betopgame.exe"
            ) {
                return true;
            }
            more = Process32NextW(raw, &mut entry);
        }
        false
    }
}

// With no class GUID request the USB enumerator's present device IDs.
pub(super) fn enumerate(class: Option<GUID>) -> Result<Vec<String>> {
    const USB: u32 = 0x101;
    for _ in 0..3 {
        let mut n = 0;
        let status = unsafe {
            match &class {
                Some(g) => CM_Get_Device_Interface_List_SizeW(&mut n, g, null(), 0),
                None => CM_Get_Device_ID_List_SizeW(&mut n, w!("USB"), USB),
            }
        };
        ensure!(
            status == 0 && n <= 1_048_576,
            "无法读取 Windows 设备列表 ({status:X})。"
        );
        if n <= 1 {
            return Ok(vec![]);
        }
        let mut data = vec![0u16; n as usize];
        let status = unsafe {
            match &class {
                Some(g) => CM_Get_Device_Interface_ListW(g, null(), data.as_mut_ptr(), n, 0),
                None => CM_Get_Device_ID_ListW(w!("USB"), data.as_mut_ptr(), n, USB),
            }
        };
        if status == CR_BUFFER_SMALL {
            continue;
        }
        ensure!(status == 0, "无法枚举 Windows 设备接口 ({status:X})。");
        return Ok(data
            .split(|v| *v == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect());
    }
    bail!("设备列表正在变化，请刷新重试。")
}

pub(super) fn open(path: &str, access: u32, asynchronous: bool) -> Result<OwnedHandle> {
    let flags = if asynchronous {
        FILE_FLAG_OVERLAPPED
    } else {
        0
    };
    unsafe {
        let raw = CreateFileW(
            wide(path).as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            flags,
            null_mut(),
        );
        if raw == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(OwnedHandle::from_raw_handle(raw))
    }
}

fn matches_id(handle: &OwnedHandle, pid: &str) -> bool {
    let mut attrs = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    unsafe {
        HidD_GetAttributes(handle.as_raw_handle(), &mut attrs)
            && attrs.VendorID == 0x20bc
            && Some(attrs.ProductID) == u16::from_str_radix(pid, 16).ok()
    }
}

pub(super) fn caps(handle: &OwnedHandle, pid: &str) -> Result<HIDP_CAPS> {
    ensure!(
        matches_id(handle, pid),
        "接口与所选手柄不匹配，请重新检测设备。"
    );
    let mut descriptor = 0;
    let mut caps = HIDP_CAPS::default();
    unsafe {
        ensure!(
            HidD_GetPreparsedData(handle.as_raw_handle(), &mut descriptor),
            "无法读取 HID 输入描述。"
        );
        let status = HidP_GetCaps(descriptor, &mut caps);
        HidD_FreePreparsedData(descriptor);
        ensure!(status == HIDP_STATUS_SUCCESS, "HID 输入描述无效。");
    }
    Ok(caps)
}

fn hid_string(handle: &OwnedHandle, serial: bool) -> Option<String> {
    let mut data = [0u16; 256];
    let get = if serial {
        HidD_GetSerialNumberString
    } else {
        HidD_GetProductString
    };
    unsafe {
        get(
            handle.as_raw_handle(),
            data.as_mut_ptr().cast(),
            if serial { 512 } else { 256 },
        )
    }
    .then(|| from_wide(&data))
}

pub fn serial(device: &Value) -> Result<Option<String>> {
    let pid = field(device, "pid");
    Ok(serial_from(device, |path| {
        let handle = open(path, 0, false).ok()?;
        if !matches_id(&handle, pid) {
            return None;
        }
        hid_string(&handle, true)
    }))
}

// A composite receiver may publish the string on its input collection only.
// Never probe another controller with the same PID, or invent a serial from
// the path when neither collection has a valid string.
fn serial_from(device: &Value, mut read: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let pid = field(device, "pid");
    let control = field(device, "path");
    let input = field(device, "reportPath");
    std::iter::once(control)
        .chain((!input.eq_ignore_ascii_case(control)).then_some(input))
        .filter(|path| supported(path) == Some(pid))
        .find_map(|path| {
            let value = read(path)?;
            let s = value.trim();
            (!s.chars().all(|c| c == '0') && !s.chars().any(char::is_control)).then(|| s.to_owned())
        })
}

fn pid_for(path: &str, prefix: &str) -> Option<&'static str> {
    if !path.get(..prefix.len())?.eq_ignore_ascii_case(prefix)
        || !matches!(path.as_bytes().get(prefix.len() + 4)?, b'&' | b'#')
    {
        return None;
    }
    let pid = path.get(prefix.len()..prefix.len() + 4)?;
    let m = catalog::model(pid)?;
    if !m.code.starts_with("KP") {
        return None;
    }
    m.pids.iter().copied().find(|s| s.eq_ignore_ascii_case(pid))
}

pub fn supported(path: &str) -> Option<&'static str> {
    pid_for(path, r"\\?\hid#vid_20bc&pid_")
}

pub(super) type Container = [u8; 16];

#[derive(Clone, Debug)]
pub(super) struct PnpNode {
    pub id: String,
    pub container: Option<Container>,
    pub present: bool,
    pub started: bool,
    pub parent: Option<String>,
    pub bus_description: Option<String>,
    pub arrival: Option<u64>,
}

unsafe fn property(node: u32, key: *const DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut kind = 0;
    let mut len = 0u32;
    let status = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, null_mut(), &mut len, 0) };
    if status != CR_BUFFER_SMALL || len == 0 || len > 4096 {
        return None;
    }
    let mut data = vec![0u8; len as usize];
    if unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, data.as_mut_ptr(), &mut len, 0) }
        != 0
    {
        return None;
    }
    Some((kind, data))
}

fn device_id(node: u32) -> Option<String> {
    let mut len = 0u32;
    if unsafe { CM_Get_Device_ID_Size(&mut len, node, 0) } != 0 || len == 0 || len > 32768 {
        return None;
    }
    let mut data = vec![0u16; len as usize + 1];
    if unsafe { CM_Get_Device_IDW(node, data.as_mut_ptr(), data.len() as u32, 0) } != 0 {
        return None;
    }
    Some(from_wide(&data))
}

fn parent_id(node: u32) -> Option<String> {
    let mut parent = 0u32;
    if unsafe { CM_Get_Parent(&mut parent, node, 0) } != 0 {
        return None;
    }
    device_id(parent)
}

// Present/started state, direct parent, container and bus-reported identity
// come from Configuration Manager. A HID path string alone is never treated as
// proof of a physical USB chain.
pub(super) fn pnp_node(id: &str) -> Option<PnpNode> {
    let instance = wide(id);
    let mut node = 0u32;
    unsafe {
        if CM_Locate_DevNodeW(&mut node, instance.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != 0 {
            return None;
        }
    }
    let mut status = 0u32;
    let mut problem = 0u32;
    if unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) } != 0 {
        return None;
    }
    let id = device_id(node)?;
    let container = unsafe { property(node, &DEVPKEY_Device_ContainerId) }
        .filter(|(kind, data)| *kind == DEVPROP_TYPE_GUID && data.len() == 16)
        .and_then(|(_, data)| data.try_into().ok())
        .filter(|container| *container != [0; 16]);
    let bus_description = unsafe { property(node, &DEVPKEY_Device_BusReportedDeviceDesc) }
        .filter(|(kind, data)| {
            *kind == DEVPROP_TYPE_STRING && data.len() >= 2 && data.len() % 2 == 0
        })
        .map(|(_, data)| {
            let utf16 = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect::<Vec<_>>();
            from_wide(&utf16)
        });
    let arrival = unsafe { property(node, &DEVPKEY_Device_LastArrivalDate) }
        .filter(|(kind, data)| {
            (*kind == DEVPROP_TYPE_UINT64 || *kind == DEVPROP_TYPE_FILETIME) && data.len() == 8
        })
        .map(|(_, data)| u64::from_le_bytes(data.try_into().unwrap()));
    Some(PnpNode {
        id,
        container,
        present: true,
        started: status & DN_STARTED != 0 && problem == 0,
        parent: parent_id(node),
        bus_description,
        arrival,
    })
}

pub(super) fn container(path: &str) -> Option<Container> {
    let mut parts = path.strip_prefix(r"\\?\")?.split('#');
    let instance = format!("{}\\{}\\{}", parts.next()?, parts.next()?, parts.next()?);
    container_id(&instance)
}

// Read the physical container of a PnP device instance (USB parent or HID
// collection). Missing, zero and non-GUID values are never treated as identity.
pub(super) fn container_id(device_id: &str) -> Option<Container> {
    let instance = wide(device_id);
    let (mut node, mut kind, mut len, mut id) = (0, 0, 16, [0u8; 16]);
    unsafe {
        if CM_Locate_DevNodeW(&mut node, instance.as_ptr(), 0) != 0
            || CM_Get_DevNode_PropertyW(
                node,
                &DEVPKEY_Device_ContainerId,
                &mut kind,
                id.as_mut_ptr(),
                &mut len,
                0,
            ) != 0
        {
            return None;
        }
    }
    (kind == DEVPROP_TYPE_GUID && len == 16 && id != [0; 16]).then_some(id)
}

pub(super) struct Gamepad {
    pub path: String,
    pub pid: String,
    pub container: Option<Container>,
}
pub(super) enum InputMatch<'a> {
    Found(&'a str),
    Missing,
    Ambiguous,
}
pub(super) fn match_input_outcome<'a>(
    pads: &'a [Gamepad],
    pid: &str,
    owner: Option<Container>,
    unique: bool,
) -> InputMatch<'a> {
    let candidates: Vec<&Gamepad> = pads
        .iter()
        .filter(|p| p.pid.eq_ignore_ascii_case(pid))
        .collect();
    if candidates.is_empty() {
        return InputMatch::Missing;
    }
    if let Some(owner) = owner {
        let exact: Vec<&Gamepad> = candidates
            .iter()
            .copied()
            .filter(|p| p.container == Some(owner))
            .collect();
        if exact.len() > 1 {
            return InputMatch::Ambiguous;
        }
        if let Some(p) = exact.first() {
            return InputMatch::Found(&p.path);
        }
        let unknown: Vec<&Gamepad> = candidates
            .iter()
            .copied()
            .filter(|p| p.container.is_none())
            .collect();
        return if unknown.len() == 1 && unique {
            InputMatch::Found(&unknown[0].path)
        } else {
            InputMatch::Ambiguous
        };
    }
    if candidates.len() == 1 && unique {
        InputMatch::Found(&candidates[0].path)
    } else {
        InputMatch::Ambiguous
    }
}
pub(super) fn match_input<'a>(
    pads: &'a [Gamepad],
    pid: &str,
    owner: Option<Container>,
    unique: bool,
) -> Option<&'a str> {
    match match_input_outcome(pads, pid, owner, unique) {
        InputMatch::Found(path) => Some(path),
        InputMatch::Missing | InputMatch::Ambiguous => None,
    }
}

struct Device {
    path: String,
    pid: &'static str,
    direct: bool,
    product: Option<&'static str>,
    container: Option<Container>,
}

#[derive(Default)]
struct Scan {
    items: Vec<Device>,
    pads: Vec<Gamepad>,
    controls: HashSet<&'static str>,
    seen: bool,
    blocked: bool,
    wrong_length: bool,
    metadata: bool,
    sleeping: HashSet<&'static str>,
}
impl Scan {
    fn add(
        &mut self,
        path: String,
        pid: &'static str,
        caps: &HIDP_CAPS,
        writable: bool,
        product: Option<&'static str>,
        container: Option<Container>,
    ) {
        if caps.UsagePage == 1 && matches!(caps.Usage, 4 | 5) && caps.InputReportByteLength > 0 {
            self.pads.push(Gamepad {
                container,
                path,
                pid: pid.to_owned(),
            });
            return;
        }
        if caps.UsagePage != 0xff || caps.Usage != 3 {
            return;
        }
        // Keep the control marker even when this collection is unusable: a
        // broken vendor control interface must not silently fall back to XInput.
        self.controls.insert(pid);
        if caps.OutputReportByteLength != 64 {
            self.wrong_length = true;
            return;
        }
        if !writable {
            self.blocked = true;
            return;
        }
        self.items.push(Device {
            path,
            pid,
            direct: true,
            product,
            container,
        });
    }
    fn issue(&self) -> Option<&'static str> {
        match () {
            _ if !self.items.is_empty() || (!self.seen && self.sleeping.is_empty()) => None,
            _ if !self.seen
                && self.sleeping.len() == 1
                && self.sleeping.iter().all(|pid| catalog::receiver(pid)) =>
            {
                Some(
                    "已检测到 USB 接收器。请按 Home 键唤醒手柄。防休眠仅在连接后生效，重启接收器无法唤醒手柄。",
                )
            }
            _ if !self.seen => Some("请按 Home 键唤醒手柄，再刷新设备列表。"),
            _ if self.blocked => {
                Some("已发现北通鲲鹏，但控制接口被占用或拒绝访问。请退出北通智控后刷新。")
            }
            _ if self.wrong_length => {
                Some("已发现北通鲲鹏，但输出报告长度不匹配。请切换 XInput 模式后重新连接。")
            }
            _ if self.metadata => Some("已发现北通鲲鹏，无法读取接口信息。请检查占用并重新连接。"),
            _ => Some("已发现北通鲲鹏，但未找到匹配的控制接口。请检查连接和手柄模式。"),
        }
    }
    fn devices(&self) -> Vec<Value> {
        self.devices_with(xinput::count)
    }
    fn devices_with(&self, mut xinput_count: impl FnMut(&str) -> usize) -> Vec<Value> {
        self.items
            .iter()
            .map(|d| {
                let unique = self.items.iter().filter(|other| other.pid == d.pid).count() == 1;
                let outcome = match_input_outcome(&self.pads, d.pid, d.container, unique);
                let (report, association_conflict) = match outcome {
                    InputMatch::Found(path) => (Some(path), false),
                    InputMatch::Missing => (None, false),
                    InputMatch::Ambiguous => (None, true),
                };
                let xinput_count = xinput_count(d.pid);
                // The standard game HID collection is optional: XInput is the
                // bridge input source and reportPath is only used for monitoring.
                let input = unique && !association_conflict && xinput_count == 1;
                let facts = catalog::DsFacts {
                    unique_physical: unique,
                    association_conflict: association_conflict || xinput_count > 1,
                    session_attached: false,
                    standby: self.sleeping.contains(d.pid) && self.items.is_empty(),
                };
                catalog::info_with_facts(d.pid, &d.path, d.product, d.direct, input, report, facts)
            })
            .collect()
    }
}

pub(super) fn hid_paths() -> Result<Vec<String>> {
    let mut guid = GUID::from_u128(0);
    unsafe { HidD_GetHidGuid(&mut guid) };
    enumerate(Some(guid))
}

pub(super) fn receiver_paths() -> Result<Vec<String>> {
    Ok(hid_paths()?
        .into_iter()
        .filter(|p| supported(p) == Some("5174"))
        .collect())
}

fn probe() -> Result<Value> {
    let mut seen_paths = HashSet::new();
    let mut scan = Scan::default();
    for path in hid_paths()? {
        if !seen_paths.insert(path.to_uppercase()) {
            continue;
        }
        if let Some(pid) = pid_for(&path, r"\\?\hid#vid_20dd&pid_") {
            scan.sleeping.insert(pid);
            continue;
        }
        let Some(pid) = supported(&path) else {
            continue;
        };
        scan.seen = true;
        let rw = open(&path, GENERIC_READ | GENERIC_WRITE, false);
        let writable = rw.is_ok();
        let Ok(handle) = rw.or_else(|_| open(&path, 0, false)) else {
            scan.metadata = true;
            continue;
        };
        let Ok(c) = caps(&handle, pid) else {
            scan.metadata = true;
            continue;
        };
        let product = (c.UsagePage == 0xff
            && c.Usage == 3
            && writable
            && c.OutputReportByteLength == 64
            && matches!(pid, "5125" | "5127" | "5145" | "5146"))
        .then(|| hid_string(&handle, false).and_then(|s| catalog::product_code(pid, &s)))
        .flatten();
        let container = container(&path);
        scan.add(path, pid, &c, writable, product, container);
    }
    for pad in &scan.pads {
        let Some(pid) = supported(&pad.path) else {
            continue;
        };
        if !scan.controls.contains(pid)
            && !catalog::model(pid).unwrap().six()
            && scan.pads.iter().filter(|p| p.pid == pid).count() == 1
            && xinput::unique(pid)
        {
            scan.items.push(Device {
                path: pad.path.clone(),
                pid,
                direct: false,
                product: None,
                container: pad.container,
            });
        }
    }
    let mut devices = scan.devices();
    let (flydigi, flydigi_issue) = super::flydigi::scan()?;
    devices.extend(flydigi);
    // A read-only Flydigi candidate must not make a working BeiTong
    // device's global scan fail. Candidate status stays on its own card.
    let issue = if devices.is_empty() {
        flydigi_issue.or_else(|| scan.issue().map(str::to_owned))
    } else {
        None
    };
    Ok(json!({"devices":devices,"issue":issue}))
}

pub fn scan() -> Result<Value> {
    inspect(false)
}

pub fn scan_display() -> Result<Value> {
    inspect(true)
}

fn inspect(display: bool) -> Result<Value> {
    let mut result = probe()?;
    // Windows often enumerates the control collection before binding XInput.
    // A display refresh can return immediately, starts need the retry window.
    let ready = display
        && result["devices"]
            .as_array()
            .is_some_and(|items| !items.is_empty());
    for delay in [150, 300, 450] {
        if ready {
            break;
        }
        if result["issue"].is_null()
            && result["devices"]
                .as_array()
                .unwrap()
                .iter()
                .all(|d| d["input"] == true)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(delay));
        result = probe()?;
    }
    // Studio publishes the final list once, after merging a hidden active
    // device. Observing the intermediate list would tear down its reader.
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_fallback_only_probes_the_matched_distinct_input() {
        let path = r"\\?\hid#vid_20bc&pid_5174&mi_02#one";
        let report = r"\\?\hid#vid_20bc&pid_5174&mi_03#one";
        let mut device = json!({"pid":"5174","path":path,"reportPath":report});
        for bad in ["", "  ", " 00000 ", "A\nB"] {
            assert_eq!(
                serial_from(&device, |p| Some(
                    if p == path { bad } else { " serial " }.into()
                ))
                .as_deref(),
                Some("serial")
            );
        }
        assert_eq!(
            serial_from(&device, |p| {
                assert_eq!(p, path);
                Some("first".into())
            })
            .as_deref(),
            Some("first")
        );
        for alternate in [
            path.to_uppercase(),
            report.replace("5174", "5173"),
            String::new(),
        ] {
            device["reportPath"] = json!(alternate);
            let mut calls = 0;
            assert_eq!(
                serial_from(&device, |_| {
                    calls += 1;
                    None
                }),
                None
            );
            assert_eq!(calls, 1);
        }
    }

    #[test]
    #[ignore = "live Windows enumeration only, no HID writes or serial reads"]
    fn inspect_hardware() {
        let scan = probe().unwrap();
        let devices = scan["devices"].as_array().unwrap();
        eprintln!("controllers={}, issue={}", devices.len(), scan["issue"]);
        for d in devices {
            let pid = field(d, "pid");
            assert_eq!(supported(field(d, "path")), Some(pid));
            if let Some(path) = d["reportPath"].as_str() {
                assert_eq!(supported(path), Some(pid));
            }
            let sample = xinput::input(d).unwrap();
            eprintln!(
                "{}: {} XInput={}",
                d["modelCode"],
                d["access"],
                !sample.is_null()
            );
        }
        eprintln!(
            "USB parents={}, vendor app running={}",
            enumerate(None).unwrap().len(),
            vendor_running()
        );
    }
    #[test]
    fn hardware_prefix_and_separator_required() {
        assert_eq!(
            supported(r"\\?\HID#VID_20bc&PID_518b&mi_02#foo"),
            Some("518B")
        );
        for path in [
            r"\\?\hid#vid_20bc&pid_5174a",
            r"\\?\hid#vid_20bc&pid_5196#",
            r"\\?\hid#vid_20dd&pid_5174#",
            r"\\?\hid#vid_20bc&pid_5174",
        ] {
            assert_eq!(supported(path), None);
        }
    }
    #[test]
    fn known_different_container_is_never_fallback() {
        let pad = |id| Gamepad {
            path: "pad".into(),
            pid: "5173".into(),
            container: id,
        };
        let owner = Some([1; 16]);
        assert_eq!(
            match_input(&[pad(Some([2; 16]))], "5173", owner, true),
            None
        );
        assert_eq!(
            match_input(&[pad(owner), pad(owner)], "5173", owner, true),
            None
        );
        assert_eq!(match_input(&[pad(None)], "5173", owner, false), None);
        assert_eq!(match_input(&[pad(None)], "5173", owner, true), Some("pad"));
        assert_eq!(
            match_input(&[pad(None), pad(owner)], "5173", owner, false),
            Some("pad")
        );
        assert!(matches!(
            match_input_outcome(&[pad(Some([2; 16]))], "5173", owner, true),
            InputMatch::Ambiguous
        ));
        assert!(matches!(
            match_input_outcome(&[pad(None)], "5173", owner, false),
            InputMatch::Ambiguous
        ));
        assert!(matches!(
            match_input_outcome(&[], "5173", owner, true),
            InputMatch::Missing
        ));
    }
    fn caps(usage_page: u16, usage: u16, input: u16, output: u16) -> HIDP_CAPS {
        HIDP_CAPS {
            UsagePage: usage_page,
            Usage: usage,
            InputReportByteLength: input,
            OutputReportByteLength: output,
            ..Default::default()
        }
    }
    #[test]
    fn kp20_route_matrix() {
        let seen = || Scan {
            seen: true,
            ..Scan::default()
        };
        // Standard input collection only: recorded as a pad, no control marker.
        let mut scan = seen();
        scan.add("input".into(), "5126", &caps(1, 4, 64, 0), true, None, None);
        assert_eq!(scan.pads.len(), 1);
        assert!(scan.items.is_empty());
        assert!(scan.issue().unwrap().contains("未找到匹配的控制接口"));

        // Vendor control collection with the wrong report length and a blocked
        // collection both produce explicit guidance and never become XInput.
        let mut wrong = seen();
        wrong.add(
            "ctrl".into(),
            "5126",
            &caps(0xff, 3, 0, 32),
            true,
            None,
            None,
        );
        assert!(wrong.items.is_empty() && wrong.wrong_length);
        assert!(wrong.controls.contains("5126"));
        assert!(wrong.issue().unwrap().contains("输出报告长度不匹配"));
        let mut blocked = seen();
        blocked.add(
            "ctrl".into(),
            "5190",
            &caps(0xff, 3, 0, 64),
            false,
            None,
            None,
        );
        assert!(blocked.items.is_empty() && blocked.blocked);
        assert!(blocked.controls.contains("5190"));
        assert!(blocked.issue().unwrap().contains("控制接口被占用"));

        // Two controllers with the same PID stay distinct by container.
        let mut two = seen();
        two.add(
            "a".into(),
            "5191",
            &caps(0xff, 3, 0, 64),
            true,
            None,
            Some([1; 16]),
        );
        two.add(
            "b".into(),
            "5191",
            &caps(0xff, 3, 0, 64),
            true,
            None,
            Some([2; 16]),
        );
        assert_eq!(two.items.len(), 2);
        let pads = [
            Gamepad {
                path: "p1".into(),
                pid: "5191".into(),
                container: Some([1; 16]),
            },
            Gamepad {
                path: "p2".into(),
                pid: "5191".into(),
                container: Some([2; 16]),
            },
        ];
        assert_eq!(match_input(&pads, "5191", Some([2; 16]), false), Some("p2"));
        assert_eq!(match_input(&pads, "5191", Some([3; 16]), false), None);
        assert_eq!(match_input(&pads, "5191", None, true), None);
        assert_eq!(
            match_input(&pads[..1], "5191", Some([1; 16]), true),
            Some("p1")
        );

        // Shared product string: PID 5127 is only KP20A when the string says so.
        let mut shared = seen();
        shared.add(
            "ctrl".into(),
            "5127",
            &caps(0xff, 3, 0, 64),
            true,
            Some("KP20A"),
            Some([7; 16]),
        );
        shared.add(
            "in".into(),
            "5127",
            &caps(1, 4, 64, 0),
            true,
            None,
            Some([7; 16]),
        );
        let devices = shared.devices();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0]["modelCode"], "KP20A");
        assert_eq!(devices[0]["reportPath"], "in");
        let mut plain = seen();
        plain.add(
            "ctrl".into(),
            "5127",
            &caps(0xff, 3, 0, 64),
            true,
            None,
            None,
        );
        let candidate = &plain.devices()[0];
        assert_eq!(candidate["modelCode"], "PID-5127");
        assert_eq!(candidate["modelIdentityUncertain"], true);
        assert!(candidate["art"].is_null());

        // Residual slots: a sleeping receiver or an unknown device has its own hint.
        let mut sleeping = Scan::default();
        sleeping.sleeping.insert("5174");
        assert!(sleeping.issue().unwrap().contains("USB 接收器"));
        assert!(Scan::default().issue().is_none());
        let mut other = Scan::default();
        other.sleeping.insert("0001");
        assert!(other.issue().unwrap().contains("请按 Home 键"));
        let unknown = Scan {
            metadata: true,
            ..seen()
        };
        assert!(unknown.issue().unwrap().contains("无法读取接口信息"));
    }

    #[test]
    fn cap_04_duplicate_pid_and_mixed_devices_are_reported_per_device() {
        let valid = caps(0xff, 3, 0, 64);
        let mut scan = Scan {
            seen: true,
            ..Scan::default()
        };
        scan.add(
            r"\\?\hid#vid_20bc&pid_5191&mi_02#a".into(),
            "5191",
            &valid,
            true,
            None,
            Some([1; 16]),
        );
        scan.add(
            r"\\?\hid#vid_20bc&pid_5191&mi_02#b".into(),
            "5191",
            &valid,
            true,
            None,
            Some([2; 16]),
        );
        let devices = scan.devices();
        assert_eq!(devices.len(), 2);
        for device in &devices {
            assert_eq!(device["dsBridge"]["policy"], "R4");
            assert_eq!(device["dsBridge"]["eligible"], false);
            assert_eq!(device["dsBridge"]["reason"], "ambiguous_device");
            assert_eq!(device["input"], false);
        }

        let mut mixed = Scan {
            seen: true,
            ..Scan::default()
        };
        mixed.add(
            r"\\?\hid#vid_20bc&pid_515f&mi_02#a".into(),
            "515F",
            &valid,
            true,
            None,
            Some([1; 16]),
        );
        mixed.add(
            r"\\?\hid#vid_20bc&pid_5174&mi_02#b".into(),
            "5174",
            &valid,
            true,
            None,
            Some([2; 16]),
        );
        let devices = mixed.devices();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0]["dsBridge"]["policy"], "F4");
        assert_eq!(devices[1]["dsBridge"]["policy"], "S6");
        assert_eq!(devices[0]["dsBridge"]["isolation"], false);
        assert_eq!(devices[1]["dsBridge"]["isolation"], true);
        assert_eq!(devices[0]["dsBridge"]["motion"], false);
        assert_eq!(devices[1]["dsBridge"]["motion"], true);

        // Wrong control collection shape never becomes a device item.
        let mut wrong = Scan {
            seen: true,
            ..Scan::default()
        };
        wrong.add(
            r"\\?\hid#vid_20bc&pid_5191&mi_02#x".into(),
            "5191",
            &caps(0xff, 3, 0, 63),
            true,
            None,
            Some([1; 16]),
        );
        assert!(wrong.items.is_empty() && wrong.wrong_length);
        let mut read_only = Scan {
            seen: true,
            ..Scan::default()
        };
        read_only.add(
            r"\\?\hid#vid_20bc&pid_5191&mi_02#x".into(),
            "5191",
            &valid,
            false,
            None,
            Some([1; 16]),
        );
        assert!(read_only.items.is_empty() && read_only.blocked);
        let mut standard = Scan {
            seen: true,
            ..Scan::default()
        };
        standard.add(
            r"\\?\hid#vid_20bc&pid_5191&mi_02#x".into(),
            "5191",
            &caps(1, 4, 64, 0),
            true,
            None,
            Some([1; 16]),
        );
        assert_eq!(standard.pads.len(), 1);
        assert!(standard.items.is_empty());
    }

    #[test]
    fn r1_optional_monitor_collection_does_not_block_unique_xinput() {
        let control = caps(0xff, 3, 0, 64);
        for (pid, policy) in [("5191", "R4"), ("5174", "S6")] {
            let path = format!(r"\\?\hid#vid_20bc&pid_{pid}&mi_02#control");
            let mut scan = Scan {
                seen: true,
                ..Scan::default()
            };
            scan.add(path.clone(), pid, &control, true, None, Some([1; 16]));
            let devices = scan.devices_with(|_| 1);
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0]["dsBridge"]["policy"], policy);
            assert_eq!(devices[0]["input"], true, "{pid}");
            assert_eq!(devices[0]["dsBridge"]["eligible"], true, "{pid}");
            assert!(devices[0]["dsBridge"]["reason"].is_null(), "{pid}");
            assert!(devices[0]["reportPath"].is_null(), "{pid}");
            assert_eq!(
                crate::session::ds_device_error(&devices[0], false),
                None,
                "{pid} reaches host start validation without a monitor collection"
            );

            // A standard HID input collection remains an optional monitor path.
            let mut with_input = Scan {
                seen: true,
                ..Scan::default()
            };
            with_input.add(path.clone(), pid, &control, true, None, Some([1; 16]));
            with_input.add(
                format!(r"\\?\hid#vid_20bc&pid_{pid}&mi_03#input"),
                pid,
                &caps(1, 4, 64, 0),
                true,
                None,
                Some([1; 16]),
            );
            let devices = with_input.devices_with(|_| 1);
            assert_eq!(devices[0]["input"], true, "{pid}");
            assert_eq!(devices[0]["dsBridge"]["eligible"], true, "{pid}");
            assert!(devices[0]["reportPath"].is_string(), "{pid}");

            // A real container conflict still rejects the device.
            let mut conflict = Scan {
                seen: true,
                ..Scan::default()
            };
            conflict.add(path.clone(), pid, &control, true, None, Some([1; 16]));
            conflict.add(
                format!(r"\\?\hid#vid_20bc&pid_{pid}&mi_03#input"),
                pid,
                &caps(1, 4, 64, 0),
                true,
                None,
                Some([2; 16]),
            );
            let devices = conflict.devices_with(|_| 1);
            assert_eq!(devices[0]["input"], false, "{pid}");
            assert_eq!(devices[0]["dsBridge"]["eligible"], false, "{pid}");
            assert_eq!(
                devices[0]["dsBridge"]["reason"], "ambiguous_device",
                "{pid}"
            );

            // Missing or duplicate XInput slots keep their distinct reasons.
            let no_xinput = scan.devices_with(|_| 0);
            assert_eq!(
                no_xinput[0]["dsBridge"]["reason"], "input_unavailable",
                "{pid}"
            );
            let two_xinput = scan.devices_with(|_| 2);
            assert_eq!(
                two_xinput[0]["dsBridge"]["reason"], "ambiguous_device",
                "{pid}"
            );
            assert_eq!(two_xinput[0]["input"], false, "{pid}");
        }
    }

    #[test]
    fn hardware_capabilities_follow_discovery_evidence_without_promoting_fallback() {
        let control = caps(0xff, 3, 0, 64);
        let input = caps(1, 4, 64, 0);
        let direct_path = r"\\?\hid#vid_20bc&pid_5174&mi_02#control";
        let mut direct = Scan {
            seen: true,
            ..Scan::default()
        };
        direct.add(
            direct_path.into(),
            "5174",
            &control,
            true,
            None,
            Some([1; 16]),
        );
        let waiting = direct.devices_with(|_| 0);
        assert_eq!(waiting[0]["input"], false);
        assert_eq!(waiting[0]["dsBridge"]["reason"], "input_unavailable");
        assert_eq!(
            waiting[0]["hardwareCapabilities"]["audio"]["maxChannels"],
            0
        );
        assert_eq!(
            waiting[0]["hardwareCapabilities"]["output"]["reason"],
            "input_unavailable"
        );
        assert_eq!(
            waiting[0]["hardwareCapabilities"]["dsp"]["enabledOutput"],
            "none"
        );
        let ready = direct.devices_with(|_| 1);
        assert_eq!(ready[0]["input"], true);
        assert_eq!(ready[0]["hardwareCapabilities"]["audio"]["maxChannels"], 6);
        assert_eq!(
            ready[0]["hardwareCapabilities"]["dsp"]["enabledOutput"],
            "six"
        );

        // Standard game collection only: legacy fallback keeps grip-only audio
        // and the new DTO must not promote shoulders or triggers.
        for (pid, physical) in [("5191", 4), ("5126", 2)] {
            let path = format!(r"\\?\hid#vid_20bc&pid_{pid}&mi_03#input");
            let pad_path = path.clone();
            let mut fallback = Scan {
                seen: true,
                ..Scan::default()
            };
            fallback.add(path, pid, &input, true, None, Some([1; 16]));
            // Mirrors probe(): a standard game collection becomes a direct=false
            // fallback item only when the control marker is absent.
            fallback.items.push(Device {
                path: pad_path,
                pid,
                direct: false,
                product: None,
                container: Some([1; 16]),
            });
            let devices = fallback.devices_with(|_| 1);
            assert_eq!(devices.len(), 1, "{pid}");
            let device = &devices[0];
            assert_eq!(device["access"], "grip", "{pid}");
            assert_eq!(device["direct"], false, "{pid}");
            assert_eq!(device["channelCount"], 2, "{pid}");
            assert_eq!(device["dsBridge"]["reason"], "control_unavailable", "{pid}");
            let c = &device["hardwareCapabilities"];
            assert_eq!(c["audio"]["maxChannels"], 2, "{pid}");
            assert_eq!(c["dsp"]["enabledOutput"], "gripOnly", "{pid}");
            assert_eq!(c["output"]["applicationEligible"], true, "{pid}");
            assert_eq!(c["evidence"]["directControl"], false, "{pid}");
            assert_eq!(c["evidence"]["controllerConnection"], "confirmed", "{pid}");
            let present = c["physical"]["positions"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|position| position["presence"] == "present")
                .count();
            assert_eq!(present, physical, "{pid}");
            let available = c["audio"]["positions"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|position| position["availability"] == "available")
                .map(|position| position["id"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(available, vec!["leftGrip", "rightGrip"], "{pid}");
            let no_input = fallback.devices_with(|_| 0);
            assert_eq!(no_input[0]["input"], false, "{pid}");
            assert_eq!(
                no_input[0]["hardwareCapabilities"]["output"]["reason"], "control_unavailable",
                "{pid}"
            );
            assert_eq!(
                no_input[0]["hardwareCapabilities"]["audio"]["maxChannels"], 0,
                "{pid}"
            );
        }

        let mut duplicate = Scan {
            seen: true,
            ..Scan::default()
        };
        for suffix in ["a", "b"] {
            duplicate.add(
                format!(r"\\?\hid#vid_20bc&pid_5191&mi_02#{suffix}"),
                "5191",
                &control,
                true,
                None,
                Some([suffix.as_bytes()[0]; 16]),
            );
        }
        let devices = duplicate.devices_with(|_| 1);
        assert_eq!(devices.len(), 2);
        for device in &devices {
            assert_eq!(device["dsBridge"]["reason"], "ambiguous_device");
            let c = &device["hardwareCapabilities"];
            assert_eq!(c["evidence"]["physicalBinding"], "ambiguous");
            assert_eq!(c["evidence"]["controllerConnection"], "unknown");
            assert_eq!(c["audio"]["maxChannels"], 0);
            assert_eq!(c["output"]["applicationEligible"], false);
            assert_eq!(c["output"]["reason"], "ambiguous_device");
        }

        let mut active = ready[0].clone();
        crate::hardware::mark_session_attached(&mut active);
        assert_eq!(active["sessionAttached"], true);
        assert_eq!(
            active["hardwareCapabilities"]["evidence"]["sessionAttached"],
            true
        );
        assert_eq!(
            active["hardwareCapabilities"]["output"]["applicationEligible"],
            false
        );
        assert_eq!(
            active["hardwareCapabilities"]["output"]["reason"],
            "session_attached"
        );
        assert_eq!(active["hardwareCapabilities"]["audio"]["maxChannels"], 0);
    }
}
