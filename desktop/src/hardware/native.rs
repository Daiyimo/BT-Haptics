// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{discovery, field, xinput};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Devices::HumanInterfaceDevice::{HidD_FlushQueue, HidD_SetNumInputBuffers},
    Foundation::{
        ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Storage::FileSystem::{ReadFile, WriteFile},
    System::{IO::*, Threading::*},
};

// A request owns its event and borrows the file for its entire lifetime.
// The kernel can still be using both pointers after cancellation. Never free
// them until completion, even on a timeout or a failed second request.
pub(super) trait Lease: Send + Sync {
    fn draining(&self) {}
}

pub(super) struct Request<'a> {
    lease: Arc<dyn Lease>,
    file: &'a OwnedHandle,
    signal: Option<OwnedHandle>,
    op: Box<UnsafeCell<OVERLAPPED>>,
    data: Vec<u8>,
    pending: bool,
}
impl<'a> Request<'a> {
    pub fn new(file: &'a OwnedHandle, size: u16, lease: Arc<dyn Lease>) -> Result<Self> {
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        ensure!(!event.is_null(), "无法创建输入事件。");
        Ok(Self {
            lease,
            file,
            signal: Some(unsafe { OwnedHandle::from_raw_handle(event) }),
            op: Box::default(),
            data: vec![0; size as usize],
            pending: false,
        })
    }
    pub fn begin(&mut self, write: bool) -> Result<()> {
        ensure!(!self.pending, "上次输入查询尚未结束。");
        let event = self.signal.as_ref().unwrap().as_raw_handle();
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
            match WaitForSingleObject(self.signal.as_ref().unwrap().as_raw_handle(), millis) {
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
// A cancelled driver request may still refer to the event and both allocations.
// Only transfer ownership to the waiter, never inspect the in-flight buffers.
struct Cancelled {
    _lease: Arc<dyn Lease>,
    event: OwnedHandle,
    _op: Box<UnsafeCell<OVERLAPPED>>,
    _data: Vec<u8>,
}
// SAFETY: no thread accesses the OVERLAPPED or buffer until the kernel signals.
unsafe impl Send for Cancelled {}
impl Drop for Cancelled {
    fn drop(&mut self) {
        // If spawning the waiter fails its closure is dropped on the existing
        // HID worker. That worker (never the HTTP caller) must drain instead.
        while unsafe { WaitForSingleObject(self.event.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0
        {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
impl Drop for Request<'_> {
    fn drop(&mut self) {
        if self.pending {
            unsafe {
                let file = self.file.as_raw_handle();
                CancelIoEx(file, self.op.get());
                let event = self.signal.take().unwrap();
                if WaitForSingleObject(event.as_raw_handle(), 100) != WAIT_OBJECT_0 {
                    self.lease.draining();
                    let retired = Cancelled {
                        _lease: self.lease.clone(),
                        event,
                        _op: std::mem::take(&mut self.op),
                        _data: std::mem::take(&mut self.data),
                    };
                    let _ = std::thread::Builder::new()
                        .name("hid-drain".into())
                        .spawn(move || drop(retired));
                }
            }
        }
    }
}

const KEYS: u8 = 0x25;
const STATUS: u8 = 0x21;
const BATTERY: u8 = 0x15;

const DRAINING: &str = "正在等待手柄取消上次按键查询，请稍后重试。";

fn request_bytes(command: u8) -> [u8; 64] {
    let mut report = [0; 64];
    report[..2].copy_from_slice(&[2, command]);
    if command == STATUS {
        // KP70C assistant channel 1, sync ping only. No mode/profile write.
        report[3] = 0x10;
    }
    report
}

fn exchange(
    file: &OwnedHandle,
    len: u16,
    permit: &Arc<Permit>,
    command: u8,
    ms: u64,
    deadline: Instant,
) -> Result<Option<Vec<u8>>> {
    let end = deadline.min(Instant::now() + Duration::from_millis(ms));
    let left = || end.saturating_duration_since(Instant::now()).as_millis() as u32;
    // A timed-out attempt can still own a read or write. Do not retry
    // STATUS/KEYS on top of either pending operation.
    ensure!(Arc::strong_count(permit) == 1, DRAINING);
    let mut read = Request::new(file, len, permit.clone())?;
    let mut write = Request::new(file, 64, permit.clone())?;
    write.data.copy_from_slice(&request_bytes(command));
    ensure!(Instant::now() < end, DRAINING);
    read.begin(false)?;
    // A driver can stall even when submitting overlapped I/O. In particular,
    // never send a retry after the caller's timeout has released the session.
    ensure!(Instant::now() < end, DRAINING);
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

fn open_control(pid: &str, path: &str) -> Result<(OwnedHandle, u16)> {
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
    Ok((file, len))
}

pub(super) struct Receiver {
    file: OwnedHandle,
    len: u16,
    id: String,
}

impl Receiver {
    pub fn open(path: &str) -> Result<Self> {
        let (file, len) = open_control("5174", path)?;
        Ok(Self {
            file,
            len,
            id: super::catalog::device_id("5174", path),
        })
    }

    pub fn ping(&self) -> Result<bool> {
        let until = Instant::now() + Duration::from_millis(180);
        let permit = Arc::new(Permit::reserve(&self.id, STATUS, until)?);
        // This handle belongs only to the heartbeat thread. Discard old reports
        // before arming the read, without touching the game's input queue.
        ensure!(
            unsafe { HidD_FlushQueue(self.file.as_raw_handle()) },
            "无法清空心跳读取队列"
        );
        Ok(exchange(&self.file, self.len, &permit, STATUS, 180, until)?.is_some())
    }
}

fn read(device: &Value, command: u8, deadline: Instant, permit: &Arc<Permit>) -> Result<Value> {
    let (file, len) = open_control(field(device, "pid"), field(device, "path"))?;
    unsafe {
        HidD_SetNumInputBuffers(file.as_raw_handle(), 128);
    }
    let poll = |cmd, ms| exchange(&file, len, permit, cmd, ms, deadline);
    if command == BATTERY {
        let report = poll(BATTERY, 180)?;
        return Ok(decode_battery(report.as_deref().unwrap_or_default()));
    }
    read_keys(field(device, "id"), poll)
}

fn read_keys(id: &str, mut poll: impl FnMut(u8, u64) -> Result<Option<Vec<u8>>>) -> Result<Value> {
    let mut report = poll(KEYS, 120)?;
    if report.is_none() {
        poll(STATUS, 120)?;
        report = poll(KEYS, 240)?;
    }
    Ok(decode(id, report.as_deref().unwrap_or_default()))
}

// Battery and keys use different commands and independent per-handle queues.
// A battery refresh must neither suppress a live key sample nor be cached as
// unavailable for 15 seconds just because the tester is polling. Allow one of
// each, but once a request times out, block both until its kernel I/O drains.
type Flight = (String, u8);
static BUSY: LazyLock<Mutex<HashMap<Flight, Instant>>> = LazyLock::new(Default::default);
struct Permit(Flight);
impl Permit {
    fn reserve(id: &str, command: u8, deadline: Instant) -> Result<Self> {
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        ensure!(
            !busy
                .iter()
                .any(|((other, _), end)| other == id && *end <= now),
            DRAINING
        );
        let key = (id.to_owned(), command);
        ensure!(!busy.contains_key(&key), "正在进行其他设备操作。");
        busy.insert(key.clone(), deadline);
        Ok(Self(key))
    }
}
impl Lease for Permit {
    fn draining(&self) {
        BUSY.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.0.clone(), Instant::now());
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        BUSY.lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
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
    let timeout = if command == KEYS { 650 } else { 250 };
    let deadline = Instant::now() + Duration::from_millis(timeout);
    let permit = Arc::new(Permit::reserve(field(device, "id"), command, deadline)?);
    let device = device.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hid-control".into())
        .spawn(move || {
            let value = read(&device, command, deadline, &permit);
            drop(permit);
            let _ = tx.send(value);
        })?;
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .context(DRAINING)?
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
    fn receiver_ping_has_no_motor_or_profile_payload() {
        let ping = request_bytes(STATUS);
        assert_eq!(&ping[..4], &[2, 0x21, 0, 0x10]);
        assert_eq!(&ping[4..], &[0; 60]);
        assert_eq!(&request_bytes(BATTERY)[..4], &[2, 0x15, 0, 0]);
        assert_eq!(&request_bytes(KEYS)[..4], &[2, 0x25, 0, 0]);
    }

    #[test]
    fn battery_and_keys_have_separate_queues_but_stalled_io_blocks_both() {
        let end = Instant::now() + Duration::from_secs(60);
        let keys = Permit::reserve("pad", KEYS, end).unwrap();
        let battery = Permit::reserve("pad", BATTERY, end).unwrap();
        assert!(Permit::reserve("pad", KEYS, end).is_err());
        assert!(Permit::reserve("pad", BATTERY, end).is_err());
        drop((keys, battery));
        let stalled = Permit::reserve("pad", KEYS, Instant::now()).unwrap();
        assert_eq!(
            Permit::reserve("pad", BATTERY, end)
                .err()
                .unwrap()
                .to_string(),
            DRAINING
        );
        assert!(Permit::reserve("other", BATTERY, end).is_ok());
        drop(stalled);
        assert!(Permit::reserve("pad", BATTERY, end).is_ok());
    }

    #[test]
    fn key_timeout_polls_status_then_retries_once() {
        let mut commands = Vec::new();
        let value = read_keys("test", |cmd, ms| {
            commands.push((cmd, ms));
            Ok((ms == 240).then(|| vec![2, KEYS, 128, 128, 128, 128, 0, 0, 0, 0, 3, 0]))
        })
        .unwrap();
        assert_eq!(commands, [(KEYS, 120), (STATUS, 120), (KEYS, 240)]);
        assert_eq!(value["mask"], 3);
        assert_eq!(
            read_keys("test", |_, _| Ok(None)).unwrap()["available"],
            false
        );
    }

    #[test]
    fn pending_io_keeps_both_commands_and_reader_reserved_until_last_signal() {
        use super::super::monitor::Reading;
        let file =
            OwnedHandle::from(std::fs::File::open(std::env::current_exe().unwrap()).unwrap());
        let deadline = Instant::now() + Duration::from_secs(10);
        let permit = Arc::new(Permit::reserve("slow-cancel", KEYS, deadline).unwrap());
        let pending = |lease: Arc<dyn Lease>| {
            let mut request = Request::new(&file, 2, lease).unwrap();
            let signal = request.signal.as_ref().unwrap().try_clone().unwrap();
            // Simulate delayed kernel completion without submitting any HID I/O.
            request.pending = true;
            drop(request);
            signal
        };
        let read = pending(permit.clone());
        let write = pending(permit.clone());
        drop(permit);
        let reader = pending(Arc::new(Reading::try_start("slow-report").unwrap()));
        assert!(Reading::try_start("slow-report").is_none());
        assert!(Permit::reserve("slow-cancel", BATTERY, deadline).is_err());
        unsafe {
            SetEvent(read.as_raw_handle());
        }
        assert!(Permit::reserve("slow-cancel", KEYS, deadline).is_err());
        unsafe {
            SetEvent(write.as_raw_handle());
            SetEvent(reader.as_raw_handle());
        }
        let until = Instant::now() + Duration::from_secs(2);
        while Reading::try_start("slow-report").is_none()
            || Permit::reserve("slow-cancel", BATTERY, deadline).is_err()
        {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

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
        let mut request = Request::new(
            &handle,
            2,
            Arc::new(Permit::reserve("file", KEYS, Instant::now()).unwrap()),
        )
        .unwrap();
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
