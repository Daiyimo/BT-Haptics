// SPDX-License-Identifier: GPL-3.0-only
//! Anchor all isolation changes to the exact live USB composite parent.
use super::{Result, contains, eq};
use crate::ipc::Handle;
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::GENERIC_WRITE,
        Storage::FileSystem::{
            CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
            OPEN_EXISTING,
        },
        System::IO::DeviceIoControl,
    },
    core::{GUID, HSTRING},
};

pub fn valid_id(id: &str, pid: &str) -> bool {
    if !id.is_ascii()
        || !matches!(
            pid,
            "5173" | "5174" | "518A" | "518B" | "518C" | "518D" | "519B" | "519C" | "519D" | "519E"
        )
    {
        return false;
    }
    let mut parts = id.split('\\');
    let (Some(bus), Some(hw), Some(instance), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let mut fields = hw.split('&');
    (eq(bus, "USB") || eq(bus, "HID"))
        && fields.next().is_some_and(|s| eq(s, "VID_20BC"))
        && fields.next().is_some_and(|s| eq(s, &format!("PID_{pid}")))
        && fields.all(|part| {
            !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
        && !instance.is_empty()
        && instance
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"&_.-".contains(&c))
}
pub fn receiver(id: &str, pid: &str) -> bool {
    valid_id(id, pid)
        && id
            .to_ascii_uppercase()
            .starts_with(&format!("USB\\VID_20BC&PID_{pid}\\"))
}
pub fn xusb(id: &str, pid: &str) -> bool {
    valid_id(id, pid)
        && id
            .to_ascii_uppercase()
            .starts_with(&format!("USB\\VID_20BC&PID_{pid}&MI_00\\"))
}
pub fn group(id: &str, pid: &str) -> bool {
    valid_id(id, pid)
        && id[..3].eq_ignore_ascii_case("hid")
        && id.split('\\').nth(1).unwrap().split('&').any(|s| {
            s.len() == 5 && eq(&s[..3], "IG_") && s[3..].bytes().all(|c| c.is_ascii_hexdigit())
        })
}
pub fn unambiguous(ids: &[String], pid: &str) -> bool {
    ids.iter().filter(|id| receiver(id, pid)).count() == 1
        && ids.iter().filter(|id| xusb(id, pid)).count() == 1
        && ids.iter().any(|id| group(id, pid))
}
pub fn select(tree: &[String], selected: &str, pid: &str) -> Result<Vec<String>> {
    if tree.is_empty()
        || !receiver(&tree[0], pid)
        || !unambiguous(tree, pid)
        || !valid_id(selected, pid)
        || tree.iter().filter(|id| eq(id, selected)).count() != 1
    {
        return Err("No unambiguous XInput interface.".into());
    }
    let mut result = Vec::new();
    for id in tree {
        if (group(id, pid) || xusb(id, pid)) && !contains(&result, id) {
            result.push(id.clone())
        }
    }
    result.push(tree[0].clone());
    Ok(result)
}

fn instance(node: u32) -> Result<String> {
    let mut units = [0; 256];
    if unsafe { CM_Get_Device_IDW(node, &mut units, 0) } != CR_SUCCESS {
        return Err("Controller changed during isolation.".into());
    }
    Ok(String::from_utf16(
        units.split(|&c| c == 0).next().unwrap(),
    )?)
}
fn locate(id: &str) -> Result<u32> {
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, &HSTRING::from(id), CM_LOCATE_DEVNODE_NORMAL) }
        != CR_SUCCESS
    {
        return Err("Selected interface missing.".into());
    }
    Ok(node)
}
fn visit(node: u32, tree: &mut Vec<String>) -> Result<()> {
    if tree.len() >= 128 {
        return Err("Unexpected controller tree.".into());
    }
    tree.push(instance(node)?);
    let mut child = 0;
    let mut status = unsafe { CM_Get_Child(&mut child, node, 0) };
    while status == CR_SUCCESS {
        visit(child, tree)?;
        let current = child;
        status = unsafe { CM_Get_Sibling(&mut child, current, 0) };
    }
    if status != CR_NO_SUCH_DEVNODE {
        return Err("Incomplete PnP enumeration.".into());
    }
    Ok(())
}
pub fn live(pid: &str, path: &str) -> Result<Vec<String>> {
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4 || !eq(parts[0], r"\\?\hid") {
        return Err("Invalid controller path.".into());
    }
    let selected = format!(r"HID\{}\{}", parts[1], parts[2]);
    if !valid_id(&selected, pid) {
        return Err("Selected interface missing.".into());
    }
    let mut node = locate(&selected)?;
    for _ in 0..5 {
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
            break;
        }
        let id = instance(parent)?;
        if !valid_id(&id, pid) {
            break;
        }
        if receiver(&id, pid) {
            let mut tree = Vec::new();
            visit(parent, &mut tree)?;
            return select(&tree, &selected, pid);
        }
        node = parent;
    }
    Err("Unexpected HID container.".into())
}
pub fn verify(allowed: &[String], current: &[String]) -> Result<()> {
    if current.is_empty() || current.iter().any(|id| !contains(allowed, id)) {
        return Err("接收器或输入接口已改变，已停止隔离。".into());
    }
    Ok(())
}
pub fn wait_return(
    allowed: &[String],
    scan: impl Fn() -> Result<Vec<String>>,
    timeout: u64,
) -> Result<()> {
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(timeout) {
        thread::sleep(Duration::from_millis(150));
        // Composite interfaces can appear one at a time after a port cycle.
        if let Ok(current) = scan() {
            return verify(allowed, &current);
        }
    }
    Err("接收器重连超时，请检查 USB 连接。".into())
}

#[derive(PartialEq)]
pub struct Port {
    receiver: String,
    hub: String,
    number: u32,
}
impl Port {
    pub fn resolve(receiver: &str) -> Result<Self> {
        const HUB: GUID = GUID::from_u128(0xf18a0e88_c30c_11d0_8815_00a0c906bed8);
        let node = locate(receiver)?;
        let (mut number, mut parent, mut kind, mut size) = (0u32, 0, 0, 4);
        if !eq(&instance(node)?, receiver)
            || unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS
            || unsafe {
                CM_Get_DevNode_Registry_PropertyW(
                    node,
                    CM_DRP_ADDRESS,
                    Some(&mut kind),
                    Some((&raw mut number).cast()),
                    &mut size,
                    0,
                )
            } != CR_SUCCESS
            || kind != 4
            || size != 4
            || !(1..=255).contains(&number)
        {
            return Err("无法定位接收器 USB 端口。".into());
        }
        let id = HSTRING::from(instance(parent)?);
        let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
        let mut len = 0;
        if unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, &HUB, &id, flags) } != CR_SUCCESS
            || !(2..=32768).contains(&len)
        {
            return Err("无法定位接收器 USB 集线器。".into());
        }
        let mut units = vec![0; len as usize];
        if unsafe { CM_Get_Device_Interface_ListW(&HUB, &id, &mut units, flags) } != CR_SUCCESS {
            return Err("无法定位接收器 USB 集线器。".into());
        }
        let paths: Vec<_> = units.split(|&v| v == 0).filter(|s| !s.is_empty()).collect();
        if paths.len() != 1 {
            return Err("接收器 USB 集线器不唯一。".into());
        }
        Ok(Self {
            receiver: receiver.into(),
            hub: String::from_utf16(paths[0])?,
            number,
        })
    }
    pub fn cycle(&self) -> Result<()> {
        let handle = Handle(
            unsafe {
                CreateFileW(
                    &HSTRING::from(&self.hub),
                    GENERIC_WRITE.0,
                    FILE_SHARE_WRITE | FILE_SHARE_READ,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                )
            }
            .map_err(|_| "无法打开 USB 集线器，请检查管理员权限。")?,
        );
        if Self::resolve(&self.receiver)? != *self {
            return Err("接收器端口已改变。".into());
        }
        let request = [self.number, 0];
        let mut response = [0u32; 2];
        let mut bytes = 0;
        const CYCLE_PORT: u32 = 0x00220444;
        unsafe {
            DeviceIoControl(
                handle.0,
                CYCLE_PORT,
                Some(request.as_ptr().cast()),
                8,
                Some(response.as_mut_ptr().cast()),
                8,
                Some(&mut bytes),
                None,
            )
        }
        .map_err(|_| "端口重连失败。")?;
        if response[1] != 0 {
            return Err("USB 集线器未确认端口重连。".into());
        }
        Ok(())
    }
}
