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
    Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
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
    for path in [field(device, "path"), field(device, "reportPath")] {
        if supported(path) != Some(pid) {
            continue;
        }
        let Ok(handle) = open(path, 0, false) else {
            continue;
        };
        if !matches_id(&handle, pid) {
            continue;
        }
        if let Some(value) = hid_string(&handle, true) {
            let s = value.trim();
            if !s.chars().all(|c| c == '0') && !s.chars().any(char::is_control) {
                return Ok(Some(s.to_owned()));
            }
        }
    }
    Ok(None)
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

type Container = [u8; 16];

pub(super) fn container(path: &str) -> Option<Container> {
    let mut parts = path.strip_prefix(r"\\?\")?.split('#');
    let instance = wide(&format!(
        "{}\\{}\\{}",
        parts.next()?,
        parts.next()?,
        parts.next()?
    ));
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
pub(super) fn match_input<'a>(
    pads: &'a [Gamepad],
    pid: &str,
    owner: Option<Container>,
    unique: bool,
) -> Option<&'a str> {
    let candidates = pads.iter().filter(|p| p.pid.eq_ignore_ascii_case(pid));
    if owner.is_some() {
        let mut exact = candidates.clone().filter(|p| p.container == owner);
        if let Some(p) = exact.next() {
            return exact.next().is_none().then_some(&p.path);
        }
    }
    let mut possible = candidates.filter(|p| owner.is_none() || p.container.is_none());
    let first = possible.next()?;
    (unique && possible.next().is_none()).then_some(&first.path)
}

struct Device {
    path: String,
    pid: &'static str,
    direct: bool,
    product: Option<&'static str>,
}

fn probe() -> Result<Value> {
    let mut guid = GUID::from_u128(0);
    unsafe { HidD_GetHidGuid(&mut guid) };
    let (mut controls, mut sleeping, mut seen_paths) =
        (HashSet::new(), HashSet::new(), HashSet::new());
    let (mut seen, mut blocked, mut wrong_length, mut metadata) = (false, false, false, false);
    let (mut pads, mut items) = (vec![], vec![]);
    for path in enumerate(Some(guid))? {
        if !seen_paths.insert(path.to_uppercase()) {
            continue;
        }
        if let Some(pid) = pid_for(&path, r"\\?\hid#vid_20dd&pid_") {
            sleeping.insert(pid);
            continue;
        }
        let Some(pid) = supported(&path) else {
            continue;
        };
        seen = true;
        let rw = open(&path, GENERIC_READ | GENERIC_WRITE, false);
        let writable = rw.is_ok();
        let Ok(handle) = rw.or_else(|_| open(&path, 0, false)) else {
            metadata = true;
            continue;
        };
        let Ok(c) = caps(&handle, pid) else {
            metadata = true;
            continue;
        };
        if c.UsagePage == 1 && matches!(c.Usage, 4 | 5) && c.InputReportByteLength > 0 {
            pads.push(Gamepad {
                container: container(&path),
                path,
                pid: pid.to_owned(),
            });
            continue;
        }
        if c.UsagePage != 0xff || c.Usage != 3 {
            continue;
        }
        controls.insert(pid);
        if c.OutputReportByteLength != 64 {
            wrong_length = true;
            continue;
        }
        if !writable {
            blocked = true;
            continue;
        }
        let product = if matches!(pid, "5125" | "5127" | "5145" | "5146") {
            hid_string(&handle, false).and_then(|s| catalog::product_code(pid, &s))
        } else {
            None
        };
        items.push(Device {
            path,
            pid,
            direct: true,
            product,
        });
    }
    for pad in &pads {
        let Some(pid) = supported(&pad.path) else {
            continue;
        };
        if !controls.contains(pid)
            && !catalog::model(pid).unwrap().six()
            && pads.iter().filter(|p| p.pid == pid).count() == 1
            && xinput::unique(pid)
        {
            items.push(Device {
                path: pad.path.clone(),
                pid,
                direct: false,
                product: None,
            });
        }
    }
    let issue = match () {
        _ if !items.is_empty() || (!seen && sleeping.is_empty()) => None,
        _ if !seen && sleeping.len() == 1 && sleeping.iter().all(|pid| catalog::receiver(pid)) => {
            Some(
                "已检测到 USB 接收器。请按 Home 键唤醒手柄，再刷新设备列表。若仍无法连接，可在托盘菜单中尝试重启 USB 接收器（需管理员授权）。",
            )
        }
        _ if !seen => Some("请按 Home 键唤醒手柄，再刷新设备列表。"),
        _ if blocked => Some("已发现北通鲲鹏，但控制接口被占用或拒绝访问。请退出北通智控后刷新。"),
        _ if wrong_length => {
            Some("已发现北通鲲鹏，但输出报告长度不匹配。请切换 XInput 模式后重新连接。")
        }
        _ if metadata => Some("已发现北通鲲鹏，无法读取接口信息。请检查占用并重新连接。"),
        _ => Some("已发现北通鲲鹏，但未找到匹配的控制接口。请检查连接和手柄模式。"),
    };
    let devices: Vec<_> = items
        .iter()
        .map(|d| {
            let unique = items.iter().filter(|other| other.pid == d.pid).count() == 1;
            let report = match_input(&pads, d.pid, container(&d.path), unique);
            catalog::info(
                d.pid,
                &d.path,
                d.product,
                d.direct,
                unique && xinput::unique(d.pid),
                report,
            )
        })
        .collect();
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
    super::observe(result["devices"].as_array().unwrap());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
