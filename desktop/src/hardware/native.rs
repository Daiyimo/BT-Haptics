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
const RATE_SYNC: u8 = 0x11;
const RATE_SAVE: u8 = 0x13;
const RATE_READ: u8 = 0x52;
const RATE_WRITE: u8 = 0x62;
const EXCLUSIVE: u8 = 0xFE;
const RATE_FLAG_OFFSET: usize = 510;
const PROFILE_CHUNK: usize = 48;
const RATE_CHUNK_OFFSET: usize = RATE_FLAG_OFFSET / PROFILE_CHUNK * PROFILE_CHUNK;
const RATE_FLAG_INDEX: usize = RATE_FLAG_OFFSET - RATE_CHUNK_OFFSET;
const RATE_UNSUPPORTED: &str = "仅鲲鹏 70 6D 系列支持切换回报率。";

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
    let request = request_bytes(command);
    let min_len = if command == KEYS { 12 } else { 5 };
    let accepts = [command];
    let report = Report {
        request: &request,
        accepts: &accepts,
        min_len,
    };
    exchange_report(file, len, permit, report, ms, deadline)
}

struct Report<'a> {
    request: &'a [u8; 64],
    accepts: &'a [u8],
    min_len: usize,
}

fn exchange_report(
    file: &OwnedHandle,
    len: u16,
    permit: &Arc<Permit>,
    report: Report<'_>,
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
    write.data.copy_from_slice(report.request);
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
        if data.len() >= report.min_len
            && report
                .accepts
                .iter()
                .any(|command| data.starts_with(&[2, *command]))
        {
            return Ok(Some(data.to_vec()));
        }
        read.begin(false)?;
    }
    Ok(None)
}

fn profile_address(offset: usize) -> Result<(u16, u16)> {
    ensure!(offset.is_multiple_of(16), "配置块偏移未对齐。");
    let address = offset / 16;
    ensure!(address <= 0x3ff, "配置块偏移超出范围。");
    Ok((address as u16, (PROFILE_CHUNK / 16) as u16))
}

fn profile_position(offset: usize) -> Result<u16> {
    let (address, length) = profile_address(offset)?;
    Ok(address | (length << 10))
}

fn profile_request(offset: usize) -> Result<[u8; 64]> {
    let (address, length) = profile_address(offset)?;
    let mut report = [0; 64];
    report[..4].copy_from_slice(&[
        2,
        RATE_READ,
        (address & 0xff) as u8,
        (((address >> 8) & 3) as u8) | ((length as u8) << 2),
    ]);
    Ok(report)
}

fn profile_write_request(offset: usize, chunk: &[u8; PROFILE_CHUNK]) -> Result<[u8; 64]> {
    let position = profile_position(offset)?;
    let mut report = [0; 64];
    report[..4].copy_from_slice(&[
        2,
        RATE_WRITE,
        (position & 0xff) as u8,
        (position >> 8) as u8,
    ]);
    report[4..4 + PROFILE_CHUNK].copy_from_slice(chunk);
    Ok(report)
}

fn parse_profile_chunk(data: &[u8], offset: usize) -> Result<[u8; PROFILE_CHUNK]> {
    let position = profile_position(offset)?;
    ensure!(
        data.len() >= 4 + PROFILE_CHUNK && data.starts_with(&[2, RATE_READ]),
        "手柄返回的配置读取响应无效。"
    );
    ensure!(
        u16::from_le_bytes([data[2], data[3]]) == position,
        "手柄返回的配置块位置不匹配。"
    );
    let mut chunk = [0; PROFILE_CHUNK];
    chunk.copy_from_slice(&data[4..4 + PROFILE_CHUNK]);
    Ok(chunk)
}

fn profile_checksum(chunk: &[u8; PROFILE_CHUNK]) -> u16 {
    (chunk.iter().map(|byte| u32::from(*byte)).sum::<u32>() & 0xffff) as u16
}

fn parse_write_ack(data: &[u8], offset: usize, chunk: &[u8; PROFILE_CHUNK]) -> Result<()> {
    let position = profile_position(offset)?;
    ensure!(
        data.len() >= 6 && data.starts_with(&[2, RATE_WRITE]),
        "手柄未确认配置写入。"
    );
    ensure!(
        u16::from_le_bytes([data[2], data[3]]) == position,
        "手柄确认的配置块位置不匹配。"
    );
    ensure!(
        u16::from_le_bytes([data[4], data[5]]) == profile_checksum(chunk),
        "手柄校验配置写入失败，请重试。"
    );
    Ok(())
}

fn sync_request(mode: u8, profile: u8) -> [u8; 64] {
    let mut report = [0; 64];
    report[..4].copy_from_slice(&[2, RATE_SYNC, mode & 0x0f, (profile & 0x0f) | 0x10]);
    report
}

fn parse_mode_profile(data: &[u8]) -> Result<(u8, u8)> {
    ensure!(
        data.len() >= 4 && data[0] == 2 && matches!(data[1], STATUS | RATE_SYNC),
        "手柄返回的状态响应无效。"
    );
    Ok((data[2] & 0x0f, data[3] & 0x0f))
}

fn save_request() -> [u8; 64] {
    let mut report = [0; 64];
    report[..2].copy_from_slice(&[2, RATE_SAVE]);
    report
}

fn parse_save_ack(data: &[u8]) -> Result<()> {
    ensure!(
        data.len() >= 3 && data.starts_with(&[2, RATE_SAVE]),
        "手柄未确认保存配置。"
    );
    ensure!(data[2] == 0, "手柄拒绝保存配置（错误码 {}）。", data[2]);
    Ok(())
}

fn decode_rate_flag(flag: u8) -> Result<u16> {
    match flag {
        0 => Ok(500),
        1 => Ok(1000),
        _ => bail!("手柄返回了未知的回报率配置值（{flag}）。"),
    }
}

fn encode_rate_flag(rate_hz: u16) -> Result<u8> {
    match rate_hz {
        500 => Ok(0),
        1000 => Ok(1),
        _ => Err(crate::config::invalid("回报率只能设置为 500Hz 或 1000Hz。")),
    }
}

fn rate_json(supported: bool, rate_hz: Option<u16>, message: &str) -> Value {
    json!({"supported": supported, "rateHz": rate_hz, "message": message})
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
        ensure!(
            !busy.contains_key(&key) && !busy.contains_key(&(id.to_owned(), EXCLUSIVE)),
            "正在进行其他设备操作。"
        );
        busy.insert(key.clone(), deadline);
        Ok(Self(key))
    }
    fn reserve_exclusive(id: &str, deadline: Instant) -> Result<Self> {
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        ensure!(
            !busy
                .iter()
                .any(|((other, _), end)| other == id && *end <= now),
            DRAINING
        );
        ensure!(
            !busy.keys().any(|(other, _)| other == id),
            "正在进行其他设备操作。"
        );
        let key = (id.to_owned(), EXCLUSIVE);
        busy.insert(key.clone(), deadline);
        Ok(Self(key))
    }
}
pub(crate) fn ensure_idle(id: &str) -> Result<()> {
    let busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(
        !busy.keys().any(|(other, _)| other == id),
        "手柄正在执行其他操作，请稍后重试。"
    );
    Ok(())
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
#[cfg(test)]
#[allow(dead_code)]
pub(crate) struct TestHold(Permit);
#[cfg(test)]
impl TestHold {
    pub(crate) fn new(id: &str) -> Self {
        Self(Permit::reserve_exclusive(id, Instant::now() + Duration::from_secs(60)).unwrap())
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

pub fn report_rate_supported(device: &Value) -> bool {
    super::catalog::model(field(device, "pid")).is_some_and(|m| m.six())
}

fn open_rate(device: &Value) -> Result<(OwnedHandle, u16)> {
    let (file, len) = open_control(field(device, "pid"), field(device, "path"))?;
    ensure!(
        len >= (4 + PROFILE_CHUNK) as u16,
        "当前控制接口无法读取完整配置块。"
    );
    unsafe {
        HidD_SetNumInputBuffers(file.as_raw_handle(), 128);
    }
    Ok((file, len))
}

fn select_profile(
    file: &OwnedHandle,
    len: u16,
    permit: &Arc<Permit>,
    deadline: Instant,
) -> Result<()> {
    let ping_request = request_bytes(STATUS);
    let status_accepts = [STATUS];
    let ping = exchange_report(
        file,
        len,
        permit,
        Report {
            request: &ping_request,
            accepts: &status_accepts,
            min_len: 5,
        },
        300,
        deadline,
    )?
    .context("手柄未响应状态查询。")?;
    let (mode, profile) = parse_mode_profile(&ping)?;
    let sync = sync_request(mode, profile);
    let sync_accepts = [RATE_SYNC, STATUS];
    let response = exchange_report(
        file,
        len,
        permit,
        Report {
            request: &sync,
            accepts: &sync_accepts,
            min_len: 4,
        },
        300,
        deadline,
    )?
    .context("手柄未确认当前配置。")?;
    let (actual_mode, actual_profile) = parse_mode_profile(&response)?;
    ensure!(
        actual_mode == mode && actual_profile == profile,
        "手柄未切换到当前基础配置。"
    );
    Ok(())
}

fn read_profile_chunk(
    file: &OwnedHandle,
    len: u16,
    permit: &Arc<Permit>,
    deadline: Instant,
) -> Result<[u8; PROFILE_CHUNK]> {
    let request = profile_request(RATE_CHUNK_OFFSET)?;
    let accepts = [RATE_READ];
    let response = exchange_report(
        file,
        len,
        permit,
        Report {
            request: &request,
            accepts: &accepts,
            min_len: 4 + PROFILE_CHUNK,
        },
        300,
        deadline,
    )?
    .context("手柄未返回回报率配置。")?;
    parse_profile_chunk(&response, RATE_CHUNK_OFFSET)
}

fn read_rate(device: &Value, deadline: Instant, permit: &Arc<Permit>) -> Result<Value> {
    let (file, len) = open_rate(device)?;
    select_profile(&file, len, permit, deadline)?;
    let chunk = read_profile_chunk(&file, len, permit, deadline)?;
    let rate = decode_rate_flag(chunk[RATE_FLAG_INDEX])?;
    Ok(rate_json(
        true,
        Some(rate),
        &format!("当前基础配置：{rate}Hz。"),
    ))
}

fn restore_chunk(
    file: &OwnedHandle,
    len: u16,
    permit: &Arc<Permit>,
    deadline: Instant,
    chunk: &[u8; PROFILE_CHUNK],
) -> Result<()> {
    let request = profile_write_request(RATE_CHUNK_OFFSET, chunk)?;
    let accepts = [RATE_WRITE];
    let response = exchange_report(
        file,
        len,
        permit,
        Report {
            request: &request,
            accepts: &accepts,
            min_len: 6,
        },
        300,
        deadline,
    )?
    .context("手柄未确认恢复原配置。")?;
    parse_write_ack(&response, RATE_CHUNK_OFFSET, chunk)
}

fn uncertain(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("{error} 手柄当前配置状态不确定，请重新连接手柄并核实回报率。")
}

fn finish_write(
    ack: Result<Option<Vec<u8>>>,
    offset: usize,
    chunk: &[u8; PROFILE_CHUNK],
) -> Result<()> {
    let ack = ack
        .map_err(uncertain)?
        .ok_or_else(|| uncertain("手柄未确认回报率写入。"))?;
    parse_write_ack(&ack, offset, chunk).map_err(uncertain)
}

fn finish_save(saved: Result<Option<Vec<u8>>>, restore: impl FnOnce() -> Result<()>) -> Result<()> {
    let saved = saved
        .map_err(uncertain)?
        .ok_or_else(|| uncertain("手柄未确认保存回报率配置。"))?;
    match parse_save_ack(&saved) {
        Ok(()) => Ok(()),
        // 仅手柄返回明确错误码时才视为拒绝保存并尝试恢复原块。
        Err(error) if saved.len() >= 3 && saved.starts_with(&[2, RATE_SAVE]) && saved[2] != 0 => {
            match restore() {
                Ok(()) => Err(error),
                Err(restore) => Err(anyhow::anyhow!(
                    "{error} 恢复原配置块失败（{restore}），请重新连接手柄并核实回报率。"
                )),
            }
        }
        Err(error) => Err(uncertain(error)),
    }
}

fn verify_saved(
    verified: &[u8; PROFILE_CHUNK],
    expected: &[u8; PROFILE_CHUNK],
    rate_hz: u16,
) -> Result<u16> {
    let stored = decode_rate_flag(verified[RATE_FLAG_INDEX]).map_err(uncertain)?;
    ensure!(
        stored == rate_hz,
        "回报率写入后回读为 {stored}Hz，与目标 {rate_hz}Hz 不一致。"
    );
    ensure!(
        verified == expected,
        "保存后回读的配置块与写入内容不一致，其他配置可能被意外改动，请重新连接手柄核实。"
    );
    Ok(stored)
}

fn write_rate(
    device: &Value,
    rate_hz: u16,
    deadline: Instant,
    permit: &Arc<Permit>,
) -> Result<Value> {
    let target = encode_rate_flag(rate_hz)?;
    let (file, len) = open_rate(device)?;
    select_profile(&file, len, permit, deadline)?;
    let original = read_profile_chunk(&file, len, permit, deadline)?;
    let current = decode_rate_flag(original[RATE_FLAG_INDEX])?;
    if current == rate_hz {
        return Ok(rate_json(
            true,
            Some(rate_hz),
            &format!("当前基础配置已是 {rate_hz}Hz，无需修改。"),
        ));
    }
    let mut updated = original;
    updated[RATE_FLAG_INDEX] = target;
    let write_request = profile_write_request(RATE_CHUNK_OFFSET, &updated)?;
    let write_accepts = [RATE_WRITE];
    let ack = exchange_report(
        &file,
        len,
        permit,
        Report {
            request: &write_request,
            accepts: &write_accepts,
            min_len: 6,
        },
        400,
        deadline,
    );
    finish_write(ack, RATE_CHUNK_OFFSET, &updated)?;
    let save = save_request();
    let save_accepts = [RATE_SAVE];
    let saved = exchange_report(
        &file,
        len,
        permit,
        Report {
            request: &save,
            accepts: &save_accepts,
            min_len: 3,
        },
        400,
        deadline,
    );
    finish_save(saved, || {
        restore_chunk(&file, len, permit, deadline, &original)
    })?;
    let verified = read_profile_chunk(&file, len, permit, deadline).map_err(uncertain)?;
    let stored = verify_saved(&verified, &updated, rate_hz)?;
    Ok(rate_json(
        true,
        Some(stored),
        &format!("已写入并保存当前基础配置：{stored}Hz。"),
    ))
}

pub fn report_rate(device: &Value) -> Result<Value> {
    if !report_rate_supported(device) {
        return Ok(rate_json(false, None, RATE_UNSUPPORTED));
    }
    if device["access"] != "ready" || device["sessionAttached"] == true {
        return Ok(rate_json(
            true,
            None,
            "请确认手柄以有线或接收器直连，并先停止音频触觉或 DS 兼容，再读取手柄回报率。",
        ));
    }
    if discovery::vendor_running() {
        return Ok(rate_json(
            true,
            None,
            "北通智控正在运行，请从托盘退出后读取手柄回报率。",
        ));
    }
    let deadline = Instant::now() + Duration::from_millis(2500);
    let permit = Arc::new(Permit::reserve_exclusive(field(device, "id"), deadline)?);
    let device = device.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hid-rate".into())
        .spawn(move || {
            let value = read_rate(&device, deadline, &permit);
            drop(permit);
            let _ = tx.send(value);
        })?;
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .context(DRAINING)?
}

pub fn set_report_rate(device: &Value, rate_hz: u16) -> Result<Value> {
    encode_rate_flag(rate_hz)?;
    if !report_rate_supported(device) {
        return Err(crate::config::invalid(RATE_UNSUPPORTED));
    }
    ensure!(
        device["access"] == "ready" && device["sessionAttached"] != true,
        "请确认手柄以有线或接收器直连，并先停止音频触觉或 DS 兼容，再修改手柄回报率。"
    );
    ensure!(
        !discovery::vendor_running(),
        "北通智控正在运行，请从托盘退出后再修改回报率。"
    );
    let deadline = Instant::now() + Duration::from_millis(4000);
    let permit = Arc::new(Permit::reserve_exclusive(field(device, "id"), deadline)?);
    let device = device.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hid-rate".into())
        .spawn(move || {
            let value = write_rate(&device, rate_hz, deadline, &permit);
            drop(permit);
            let _ = tx.send(value);
        })?;
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| uncertain("未收到回报率写入结果。"))?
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

    #[test]
    fn rate_profile_protocol_encodes_kp70c_offset_and_checksum() {
        assert_eq!(RATE_CHUNK_OFFSET, 480);
        assert_eq!(RATE_FLAG_INDEX, 30);
        let read = profile_request(RATE_CHUNK_OFFSET).unwrap();
        assert_eq!(&read[..4], &[2, RATE_READ, 0x1e, 0x0c]);
        assert_eq!(&read[4..], &[0; 60]);
        let sync = sync_request(0xf2, 0x23);
        assert_eq!(&sync[..4], &[2, RATE_SYNC, 2, 0x13]);
        assert_eq!(&sync[4..], &[0; 60]);
        assert_eq!(&save_request()[..3], &[2, RATE_SAVE, 0]);
        assert_eq!(&save_request()[3..], &[0; 61]);

        let mut chunk = [0; PROFILE_CHUNK];
        for (index, byte) in chunk.iter_mut().enumerate() {
            *byte = index as u8;
        }
        let write = profile_write_request(RATE_CHUNK_OFFSET, &chunk).unwrap();
        assert_eq!(&write[..4], &[2, RATE_WRITE, 0x1e, 0x0c]);
        assert_eq!(&write[4..52], &chunk);
        assert_eq!(&write[52..], &[0; 12]);

        let mut response = vec![0u8; 64];
        response[..4].copy_from_slice(&[2, RATE_READ, 0x1e, 0x0c]);
        response[4..52].copy_from_slice(&chunk);
        assert_eq!(
            parse_profile_chunk(&response, RATE_CHUNK_OFFSET).unwrap(),
            chunk
        );
        response[2] = 0x1f;
        assert!(parse_profile_chunk(&response, RATE_CHUNK_OFFSET).is_err());
        assert!(parse_profile_chunk(&response[..51], RATE_CHUNK_OFFSET).is_err());

        let checksum = profile_checksum(&chunk);
        let ack = [
            2,
            RATE_WRITE,
            0x1e,
            0x0c,
            (checksum & 0xff) as u8,
            (checksum >> 8) as u8,
        ];
        assert!(parse_write_ack(&ack, RATE_CHUNK_OFFSET, &chunk).is_ok());
        let mut bad = ack;
        bad[5] ^= 1;
        assert!(parse_write_ack(&bad, RATE_CHUNK_OFFSET, &chunk).is_err());
        assert!(parse_write_ack(&[2, RATE_WRITE, 0x1e, 0x0c], RATE_CHUNK_OFFSET, &chunk).is_err());

        assert!(parse_save_ack(&[2, RATE_SAVE, 0]).is_ok());
        assert!(parse_save_ack(&[2, RATE_SAVE, 1]).is_err());
        assert!(parse_save_ack(&[2, RATE_SAVE]).is_err());
    }

    #[test]
    fn rate_flag_mapping_and_chunk_preservation_are_exact() {
        assert_eq!(decode_rate_flag(0).unwrap(), 500);
        assert_eq!(decode_rate_flag(1).unwrap(), 1000);
        assert!(decode_rate_flag(2).is_err());
        assert_eq!(encode_rate_flag(500).unwrap(), 0);
        assert_eq!(encode_rate_flag(1000).unwrap(), 1);
        assert!(encode_rate_flag(750).is_err());

        let ping = [2, STATUS, 0x52, 0x13, 0, 0];
        assert_eq!(parse_mode_profile(&ping).unwrap(), (2, 3));
        let sync = [2, RATE_SYNC, 0x02, 0x13];
        assert_eq!(parse_mode_profile(&sync).unwrap(), (2, 3));
        assert!(parse_mode_profile(&[2, 0x99, 2, 3]).is_err());
        assert!(parse_mode_profile(&[2, STATUS, 2]).is_err());

        let mut chunk = [0x5a; PROFILE_CHUNK];
        chunk[RATE_FLAG_INDEX] = 1;
        let write = profile_write_request(RATE_CHUNK_OFFSET, &chunk).unwrap();
        assert_eq!(&write[4..4 + RATE_FLAG_INDEX], &[0x5a; RATE_FLAG_INDEX]);
        assert_eq!(write[4 + RATE_FLAG_INDEX], 1);
        assert_eq!(
            &write[4 + RATE_FLAG_INDEX + 1..4 + PROFILE_CHUNK],
            &[0x5a; PROFILE_CHUNK - RATE_FLAG_INDEX - 1]
        );
    }

    #[test]
    fn exclusive_rate_permit_blocks_battery_keys_and_other_rates() {
        let end = Instant::now() + Duration::from_secs(60);
        let rate = Permit::reserve_exclusive("rate-pad", end).unwrap();
        assert!(Permit::reserve("rate-pad", KEYS, end).is_err());
        assert!(Permit::reserve("rate-pad", BATTERY, end).is_err());
        assert!(Permit::reserve_exclusive("rate-pad", end).is_err());
        assert!(Permit::reserve("other-rate-pad", BATTERY, end).is_ok());
        drop(rate);
        let keys = Permit::reserve("rate-pad", KEYS, end).unwrap();
        assert!(Permit::reserve_exclusive("rate-pad", end).is_err());
        drop(keys);
        let battery = Permit::reserve("rate-pad", BATTERY, end).unwrap();
        assert!(Permit::reserve_exclusive("rate-pad", end).is_err());
        drop(battery);
        assert!(Permit::reserve_exclusive("rate-pad", end).is_ok());
    }

    #[test]
    fn pending_rate_permit_blocks_same_device_until_released() {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _permit =
                Permit::reserve_exclusive("rate-drain", Instant::now() + Duration::from_secs(60))
                    .unwrap();
            ready_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        ready_rx.recv().unwrap();
        assert!(ensure_idle("rate-drain").is_err());
        assert!(ensure_idle("other-drain").is_ok());
        assert!(
            Permit::reserve_exclusive("rate-drain", Instant::now() + Duration::from_secs(60))
                .is_err()
        );
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        assert!(ensure_idle("rate-drain").is_ok());

        // A timed-out request keeps its expired permit until the background
        // kernel I/O has actually drained.
        let stalled = Permit::reserve_exclusive("rate-stalled", Instant::now()).unwrap();
        assert!(ensure_idle("rate-stalled").is_err());
        assert!(ensure_idle("other-drain").is_ok());
        drop(stalled);
        assert!(ensure_idle("rate-stalled").is_ok());
    }

    #[test]
    fn report_rate_rejects_unsupported_models_and_invalid_targets() {
        assert!(report_rate_supported(&json!({"pid": "5174"})));
        assert!(report_rate_supported(&json!({"pid": "519E"})));
        assert!(!report_rate_supported(&json!({"pid": "5126"})));
        let value = report_rate(&json!({"pid": "5126", "id": "x", "access": "ready"})).unwrap();
        assert_eq!(value["supported"], false);
        assert!(value["rateHz"].is_null());
        assert!(value["message"].as_str().unwrap().contains("鲲鹏 70 6D"));
        let attached = report_rate(&json!({
            "pid": "5174", "id": "x", "access": "ready", "sessionAttached": true
        }))
        .unwrap();
        assert_eq!(attached["supported"], true);
        assert!(attached["rateHz"].is_null());
        assert!(attached["message"].as_str().unwrap().contains("停止"));
        assert!(set_report_rate(&json!({"pid": "5174"}), 750).is_err());
        assert!(set_report_rate(&json!({"pid": "5126"}), 500).is_err());
        assert!(
            set_report_rate(&json!({"pid": "5174", "id": "x", "access": "grip"}), 500).is_err()
        );
    }

    #[test]
    fn save_rejection_restores_once_and_reports_restore_failure() {
        let mut called = 0;
        let error = finish_save(Ok(Some(vec![2, RATE_SAVE, 1])), || {
            called += 1;
            Ok(())
        })
        .unwrap_err();
        assert_eq!(called, 1);
        assert!(error.to_string().contains("错误码 1"));
        assert!(!error.to_string().contains("恢复原配置块失败"));

        called = 0;
        let error = finish_save(Ok(Some(vec![2, RATE_SAVE, 2])), || {
            called += 1;
            bail!("恢复写入超时")
        })
        .unwrap_err();
        assert_eq!(called, 1);
        let text = format!("{error:#}");
        assert!(text.contains("错误码 2"));
        assert!(text.contains("恢复原配置块失败"));
        assert!(text.contains("恢复写入超时"));
        assert!(text.contains("重新连接"));
    }

    #[test]
    fn uncertain_acknowledgements_never_retry_writes() {
        for response in [
            Ok(None),
            Err(anyhow::anyhow!("原生输入读取失败。")),
            Ok(Some(vec![2, RATE_SAVE])),
            Ok(Some(vec![2, 0x99, 0])),
        ] {
            let text = finish_save(response, || panic!("unexpected restore"))
                .unwrap_err()
                .to_string();
            assert!(text.contains("状态不确定"));
            assert!(text.contains("重新连接手柄并核实"));
        }
        let chunk = [0x5a; PROFILE_CHUNK];
        let acks: [Result<Option<Vec<u8>>>; 2] =
            [Ok(None), Ok(Some(vec![2, RATE_WRITE, 0x1e, 0x0c, 0, 0]))];
        for ack in acks {
            let error = finish_write(ack, RATE_CHUNK_OFFSET, &chunk)
                .unwrap_err()
                .to_string();
            assert!(error.contains("状态不确定"));
        }
        assert!(
            finish_save(Ok(Some(vec![2, RATE_SAVE, 0])), || {
                panic!("confirmed save must not restore")
            })
            .is_ok()
        );
    }

    #[test]
    fn readback_checks_all_48_bytes_without_overwriting() {
        let mut original = [0x5a; PROFILE_CHUNK];
        original[RATE_FLAG_INDEX] = 0;
        let mut updated = original;
        updated[RATE_FLAG_INDEX] = 1;
        assert_eq!(verify_saved(&updated, &updated, 1000).unwrap(), 1000);

        let mut changed = updated;
        changed[0] ^= 0x01;
        let error = verify_saved(&changed, &updated, 1000)
            .unwrap_err()
            .to_string();
        assert!(error.contains("意外改动"));
        assert!(!error.contains("与目标"));

        let mut changed = updated;
        changed[PROFILE_CHUNK - 1] ^= 0x80;
        assert!(verify_saved(&changed, &updated, 1000).is_err());

        let mut slow = updated;
        slow[RATE_FLAG_INDEX] = 0;
        let error = verify_saved(&slow, &updated, 1000).unwrap_err().to_string();
        assert!(error.contains("回读为 500Hz"));
        assert!(error.contains("与目标 1000Hz 不一致"));
    }
}
