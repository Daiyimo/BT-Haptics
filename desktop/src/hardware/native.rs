// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{discovery, field, xinput};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::cell::UnsafeCell;
use std::collections::HashSet;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Devices::HumanInterfaceDevice::HidD_SetNumInputBuffers,
    Foundation::{
        ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Storage::FileSystem::{ReadFile, WriteFile},
    System::{IO::*, Threading::*},
};

// A request owns its event and borrows the file for its entire lifetime.
// The kernel can still be using both pointers after cancellation. Never free
// them until completion, even on a timeout or a failed second request.
pub(super) struct Request<'a> {
    file: &'a OwnedHandle,
    signal: OwnedHandle,
    op: Box<UnsafeCell<OVERLAPPED>>,
    data: Vec<u8>,
    pending: bool,
}
impl<'a> Request<'a> {
    pub fn new(file: &'a OwnedHandle, size: u16) -> Result<Self> {
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        ensure!(!event.is_null(), "无法创建输入事件。");
        Ok(Self {
            file,
            signal: unsafe { OwnedHandle::from_raw_handle(event) },
            op: Box::default(),
            data: vec![0; size as usize],
            pending: false,
        })
    }
    pub fn begin(&mut self, write: bool) -> Result<()> {
        ensure!(!self.pending, "上次输入查询尚未结束。");
        let event = self.signal.as_raw_handle();
        *self.op.get_mut() = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let file = self.file.as_raw_handle();
        let len = self.data.len() as u32;
        unsafe {
            ResetEvent(event);
            let ok = if write {
                WriteFile(file, self.data.as_ptr(), len, null_mut(), self.op.get())
            } else {
                ReadFile(file, self.data.as_mut_ptr(), len, null_mut(), self.op.get())
            };
            if ok == 0 && GetLastError() != ERROR_IO_PENDING {
                bail!("原生输入查询失败。")
            }
            self.pending = true;
            if ok != 0 {
                SetEvent(event);
            }
        }
        Ok(())
    }

    pub fn wait(&mut self, millis: u32) -> Result<Option<&[u8]>> {
        unsafe {
            match WaitForSingleObject(self.signal.as_raw_handle(), millis) {
                WAIT_TIMEOUT => return Ok(None),
                WAIT_OBJECT_0 => {}
                _ => bail!("等待原生输入失败。"),
            }
            let mut got = 0;
            let ok = GetOverlappedResult(self.file.as_raw_handle(), self.op.get(), &mut got, 0);
            ensure!(ok != 0, "原生输入读取失败。");
            self.pending = false;
            Ok(Some(&self.data[..(got as usize).min(self.data.len())]))
        }
    }
}
impl Drop for Request<'_> {
    fn drop(&mut self) {
        if self.pending {
            unsafe {
                let file = self.file.as_raw_handle();
                CancelIoEx(file, self.op.get());
                let mut done = 0;
                GetOverlappedResult(file, self.op.get(), &mut done, 1);
            }
        }
    }
}

const KEYS: u8 = 0x25;
const STATUS: u8 = 0x21;
const BATTERY: u8 = 0x15;

fn exchange(file: &OwnedHandle, len: u16, command: u8, ms: u64) -> Result<Option<Vec<u8>>> {
    let end = Instant::now() + Duration::from_millis(ms);
    let left = || end.saturating_duration_since(Instant::now()).as_millis() as u32;
    let mut read = Request::new(file, len)?;
    let mut write = Request::new(file, 64)?;
    write.data[0] = 2;
    write.data[1] = command;
    if command == STATUS {
        write.data[3] = 0x10;
    }
    read.begin(false)?;
    write.begin(true)?;
    let Some(sent) = write.wait(left())? else {
        return Ok(None);
    };
    ensure!(sent.len() == 64, "原生输入查询失败。");
    while left() > 0 {
        let Some(data) = read.wait(left())? else {
            break;
        };
        if data.starts_with(&[2, command]) && data.len() >= if command == KEYS { 12 } else { 5 } {
            return Ok(Some(data.to_vec()));
        }
        read.begin(false)?;
    }
    Ok(None)
}

fn read(device: &Value, command: u8) -> Result<Value> {
    let (pid, path) = (field(device, "pid"), field(device, "path"));
    ensure!(
        discovery::supported(path) == Some(pid)
            && super::catalog::model(pid).is_some_and(|m| m.six()),
        "当前型号尚未验证独立多功能键协议。"
    );
    let file = discovery::open(path, GENERIC_READ | GENERIC_WRITE, true)
        .context("无法打开原生按键接口，请检查手柄连接。")?;
    let caps = discovery::caps(&file, pid)?;
    ensure!(
        caps.Usage == 3 && caps.UsagePage == 0xff && caps.OutputReportByteLength == 64,
        "当前接口未提供已验证的北通原生按键报告。"
    );
    let len = caps.InputReportByteLength;
    ensure!(len >= 12, "原生按键报告的长度不足。");
    unsafe {
        HidD_SetNumInputBuffers(file.as_raw_handle(), 128);
    }
    if command == BATTERY {
        let report = exchange(&file, len, BATTERY, 180)?;
        return Ok(decode_battery(report.as_deref().unwrap_or_default()));
    }
    let mut report = exchange(&file, len, KEYS, 120)?;
    if report.is_none() {
        exchange(&file, len, STATUS, 120)?;
        report = exchange(&file, len, KEYS, 240)?;
    }
    Ok(decode(
        field(device, "id"),
        report.as_deref().unwrap_or_default(),
    ))
}

// Bound cancellation to one background worker per physical control path. A
// stalled driver cannot block a later session start or accumulate new requests.
static BUSY: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
struct Permit(String);
impl Drop for Permit {
    fn drop(&mut self) {
        BUSY.lock().unwrap().remove(&self.0);
    }
}
fn query(device: &Value, command: u8) -> Result<Value> {
    ensure!(
        device["nativeButtons"] == true,
        "当前型号尚未验证独立多功能键协议。"
    );
    ensure!(
        device["access"] == "ready" && device["sessionAttached"] != true,
        "请先停止音频触觉或 DS 兼容，读取映射前的物理多功能键。"
    );
    ensure!(
        !discovery::vendor_running(),
        "北通智控正在运行，请从托盘退出后读取原生物理按键。"
    );
    let id = field(device, "id").to_owned();
    ensure!(
        BUSY.lock().unwrap().insert(id.clone()),
        "正在进行其他设备操作。"
    );
    let permit = Permit(id);
    let device = device.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hid-control".into())
        .spawn(move || {
            let value = read(&device, command);
            drop(permit);
            let _ = tx.send(value);
        })?;
    let timeout = if command == KEYS { 650 } else { 250 };
    rx.recv_timeout(Duration::from_millis(timeout))
        .context("正在等待手柄取消上次按键查询，请稍后重试。")?
}
pub fn buttons(device: &Value) -> Result<Value> {
    Ok(query(device, KEYS).unwrap_or_else(|e| unavailable(field(device, "id"), &e.to_string())))
}
pub(super) fn battery(device: &Value) -> Value {
    query(device, BATTERY).unwrap_or_default()
}
fn decode_battery(data: &[u8]) -> Value {
    match data {
        [2, BATTERY, pct @ 0..=100, _, mode @ (0x50 | 0x51), ..] => {
            json!({"percent":pct,"charging":*mode==0x51})
        }
        _ => Value::Null,
    }
}
fn unavailable(id: &str, why: &str) -> Value {
    json!({"deviceId":id,"available":false,"mask":0,"message":why,"buttons":null,"axes":null,"triggers":null,"extraButtons":null})
}
fn decode(id: &str, data: &[u8]) -> Value {
    if !data.starts_with(&[2, KEYS]) || data.len() < 12 {
        return unavailable(id, "未收到映射前的物理按键报告。");
    }
    fn axis(value: i16) -> f64 {
        f64::from(value - 128) / if value < 128 { 128. } else { 127. }
    }
    fn x(raw: u8) -> f64 {
        let value = 256 - i16::from(raw);
        axis(value - i16::from(value <= 64 || value >= 192))
    }
    let standard = xinput::diagram_bits(data[8] as u16)
        | u16::from(((data[9] & 3) << 4) | (data[9] >> 4))
        | (u16::from(data[6] >= 10) << 6)
        | (u16::from(data[7] >= 10) << 7);
    let extra = ((data[9] & 12) >> 2) | ((data[10] & 192) >> 4) | ((data[11] & 12) << 2);
    json!({"deviceId":id,"available":true,"message":"映射前物理输入已连接。","mask":data[10]&63,
        "buttons":standard,"extraButtons":extra,
        "axes":[x(data[2]),axis(data[3].into()),x(data[4]),axis(data[5].into())],
        "triggers":[data[6],data[7]]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapped_read_keeps_storage_until_completion() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;
        // Exercise the same event and completion path without opening a pad.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .open(std::env::current_exe().unwrap())
            .unwrap();
        let handle = OwnedHandle::from(file);
        let mut request = Request::new(&handle, 2).unwrap();
        for _ in 0..2 {
            request.begin(false).unwrap();
            assert_eq!(request.wait(2000).unwrap().unwrap(), b"MZ");
        }
        request.begin(false).unwrap();
        // Drop must drain the third request before releasing the file.
    }

    #[test]
    fn battery_preserves_zero_and_checks_flag() {
        assert_eq!(
            decode_battery(&[2, 21, 0, 0, 81]),
            json!({"percent":0,"charging":true})
        );
        assert_eq!(decode_battery(&[2, 21, 100, 0, 80, 0])["charging"], false);
        for bad in [
            [2, 21, 101, 0, 80],
            [2, 21, 42, 0, 1],
            [2, 37, 0, 0, 81],
            [0, 21, 1, 0, 80],
        ] {
            assert!(decode_battery(&bad).is_null());
        }
        assert!(decode_battery(&[]).is_null());
    }
    #[test]
    fn physical_data_excludes_mapped_output() {
        let mut report = [
            2, 37, 0, 0, 255, 255, 9, 10, 0xff, 0xff, 0xfc, 0xc, 1, 2, 3, 4,
        ];
        let v = decode("id", &report);
        assert_eq!(v["mask"], 60);
        assert_eq!(v["extraButtons"], 63);
        assert_eq!(v["axes"], json!([1., -1., -1., 1.]));
        assert_eq!(v["buttons"], 0xffbf);
        assert_eq!(decode("id", &report[..11])["available"], false);
        report[2] = 128;
        assert_eq!(decode("id", &report)["axes"][0], 0.);
    }
}
