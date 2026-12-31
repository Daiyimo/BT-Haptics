// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Read-only ApexAudio realtimeMix shared-ring consumer.
//! Independently implements the public MIT ApexAudio adapter protocol at
//! commit fc6a7af89fc12e351514d465b4c392ee9bbdc022. It never launches or
//! discovers a producer, never opens a pipe or device, and never writes the
//! mapping. The caller must supply an exact Local\ name and producer
//! pid:creation identity.

use std::{
    fmt,
    sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering, fence},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_TIMEOUT},
    Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
    System::{
        Memory::{
            FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
            UnmapViewOfFile,
        },
        Threading::{
            GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        },
    },
};
use windows::core::PCWSTR;

pub(crate) const MAPPING_LEN: usize = 3_150_488;
const FIRST_STREAM: usize = 104;
const SLOTS: usize = 64;
const STRIDE: usize = 16_408;
const MAGIC: u32 = 0x3750_4341;
const VERSION: u32 = 1;
const CONFIG: u32 = 0x3102;
const RATE: u32 = 48_000;
const HEARTBEAT_MS: u64 = 250;
const FRESH_MS: u64 = 75;
const MAX_FRESH_FRAMES: usize = 3600;
const MAX_SLOTS_PER_POLL: u32 = 8;
const MAX_FRAMES: usize = 2048;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(out: *mut i64) -> i32;
    fn QueryPerformanceFrequency(out: *mut i64) -> i32;
}

pub(crate) fn qpc_now() -> Result<u64, ApexError> {
    let mut value = 0i64;
    if unsafe { QueryPerformanceCounter(&mut value) } == 0 || value < 0 {
        return Err(ApexError::io("QueryPerformanceCounter"));
    }
    Ok(value as u64)
}

pub(crate) fn qpc_frequency() -> Result<u64, ApexError> {
    let mut value = 0i64;
    if unsafe { QueryPerformanceFrequency(&mut value) } == 0 || value <= 0 {
        return Err(ApexError::io("QueryPerformanceFrequency"));
    }
    Ok(value as u64)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApexError(String);
impl ApexError {
    fn io(what: &str) -> Self {
        Self(format!("APEX_RING_IO: {what}"))
    }
    fn protocol(what: &str) -> Self {
        Self(format!("APEX_RING_PROTOCOL: {what}"))
    }
}
impl fmt::Display for ApexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ApexError {}

pub(crate) fn creation_time(process: HANDLE) -> Result<u64, ApexError> {
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            process,
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )
        .map_err(|_| ApexError::io("GetProcessTimes"))?;
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

pub(crate) fn token_sid(process: HANDLE) -> Result<Vec<u8>, ApexError> {
    let mut token = HANDLE::default();
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token)
            .map_err(|_| ApexError::io("OpenProcessToken"))?;
    }
    let mut buf = [0usize; 64];
    let bytes = std::mem::size_of_val(&buf);
    let mut needed = 0;
    let result = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            bytes as u32,
            &mut needed,
        )
    };
    let _ = unsafe { CloseHandle(token) };
    result.map_err(|_| ApexError::io("GetTokenInformation"))?;
    if needed as usize > bytes || (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(ApexError::protocol("token user buffer"));
    }
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    let sid = user.User.Sid.0.cast::<u8>();
    let offset = (sid as usize)
        .checked_sub(buf.as_ptr() as usize)
        .ok_or_else(|| ApexError::protocol("token SID pointer"))?;
    if sid.is_null()
        || offset
            .checked_add(8)
            .is_none_or(|end| end > needed as usize)
    {
        return Err(ApexError::protocol("token SID bounds"));
    }
    let count = unsafe { *sid.add(1) };
    let len = 8 + usize::from(count) * 4;
    if offset
        .checked_add(len)
        .is_none_or(|end| end > needed as usize)
    {
        return Err(ApexError::protocol("token SID length"));
    }
    Ok(unsafe { std::slice::from_raw_parts(sid, len) }.to_vec())
}
pub(crate) fn valid_mapping_name(name: &str) -> bool {
    name.encode_utf16().count() <= 127
        && name.strip_prefix(r"Local\").is_some_and(|v| {
            !v.is_empty()
                && v.trim() == v
                && !v.chars().any(|c| c.is_control() || matches!(c, '\\' | '/'))
        })
}
fn load_u32(base: *const u8, offset: usize) -> u32 {
    unsafe { (&*base.add(offset).cast::<AtomicU32>()).load(Ordering::Acquire) }
}
fn load_u64(base: *const u8, offset: usize) -> u64 {
    unsafe { (&*base.add(offset).cast::<AtomicU64>()).load(Ordering::Acquire) }
}
fn load_i32(base: *const u8, offset: usize) -> i32 {
    unsafe { (&*base.add(offset).cast::<AtomicI32>()).load(Ordering::Acquire) }
}
fn load_f32(base: *const u8, offset: usize) -> f32 {
    f32::from_bits(load_u32(base, offset))
}

/// Fresh contiguous PCM and the original timestamp of its oldest sample.
#[derive(Default)]
pub(crate) struct TimedPcm {
    pub frames: Vec<[f32; 2]>,
    pub oldest_tick: Option<u64>,
    pub discontinuity: bool,
}

pub(crate) struct ApexRing {
    _mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    process: HANDLE,
    pid: u32,
    creation: u64,
    qpc_freq: u64,
    started: u64,
    cursor: i32,
    attached_tick: u64,
    last_tick: u64,
    last_end_sample: Option<u64>,
    sid: Vec<u8>,
    checked_at: Instant,
    closed: bool,
}
impl Drop for ApexRing {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
        let _ = unsafe { CloseHandle(self._mapping) };
        let _ = unsafe { CloseHandle(self.process) };
    }
}
impl ApexRing {
    pub(crate) fn open(name: &str, pid: u32, creation: u64) -> Result<Self, ApexError> {
        if !valid_mapping_name(name) || pid == 0 || creation == 0 {
            return Err(ApexError::protocol(
                "exact Local\\ mapping and pid:creation required",
            ));
        }
        let process = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
            .map_err(|_| ApexError::io("OpenProcess"))?
        };
        let close_process = |handle: HANDLE| {
            let _ = unsafe { CloseHandle(handle) };
        };
        if creation_time(process) != Ok(creation)
            || unsafe { WaitForSingleObject(process, 0) } != WAIT_TIMEOUT
        {
            close_process(process);
            return Err(ApexError::protocol("producer pid creation mismatch"));
        }
        let sid = match token_sid(process) {
            Ok(sid) => sid,
            Err(e) => {
                close_process(process);
                return Err(e);
            }
        };
        let current = match token_sid(unsafe { GetCurrentProcess() }) {
            Ok(sid) => sid,
            Err(e) => {
                close_process(process);
                return Err(e);
            }
        };
        if sid != current {
            close_process(process);
            return Err(ApexError::protocol("producer is not the same Windows user"));
        }
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mapping =
            match unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(wide.as_ptr())) } {
                Ok(h) => h,
                Err(_) => {
                    close_process(process);
                    return Err(ApexError::io("OpenFileMappingW"));
                }
            };
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, MAPPING_LEN) };
        if view.Value.is_null() {
            let _ = unsafe { CloseHandle(mapping) };
            close_process(process);
            return Err(ApexError::io("MapViewOfFile"));
        }
        let base = view.Value.cast::<u8>();
        let header = (|| -> Result<(u64, u64, i32), ApexError> {
            if load_u32(base, 0) != MAGIC
                || load_u32(base, 4) != VERSION
                || load_u32(base, 8) != pid
                || load_u32(base, 16) != 1
                || load_u32(base, 96) != RATE
                || load_u32(base, 100) != CONFIG
            {
                return Err(ApexError::protocol("header identity/format"));
            }
            let qpc_freq = load_u64(base, 56);
            let started = load_u64(base, 64);
            if qpc_freq == 0 || started == 0 || qpc_freq != qpc_frequency()? {
                return Err(ApexError::protocol("QPC frequency/started epoch"));
            }
            Ok((qpc_freq, started, load_i32(base, 80)))
        })();
        let (qpc_freq, started, cursor) = match header {
            Ok(v) => v,
            Err(e) => {
                let _ = unsafe { UnmapViewOfFile(view) };
                let _ = unsafe { CloseHandle(mapping) };
                close_process(process);
                return Err(e);
            }
        };
        let attached_tick = match qpc_now() {
            Ok(v) => v,
            Err(e) => {
                unsafe {
                    let _ = UnmapViewOfFile(view);
                    let _ = CloseHandle(mapping);
                }
                close_process(process);
                return Err(e);
            }
        };
        let ring = Self {
            _mapping: mapping,
            view,
            process,
            pid,
            creation,
            qpc_freq,
            started,
            cursor,
            attached_tick,
            last_tick: 0,
            last_end_sample: None,
            sid,
            checked_at: Instant::now(),
            closed: false,
        };
        ring.check_identity()?;
        Ok(ring)
    }

    fn header_valid(&self) -> Result<(), ApexError> {
        if self.closed || unsafe { WaitForSingleObject(self.process, 0) } != WAIT_TIMEOUT {
            return Err(ApexError::protocol("producer ended or epoch closed"));
        }
        let base = self.view.Value.cast::<u8>();
        if load_u32(base, 0) != MAGIC
            || load_u32(base, 4) != VERSION
            || load_u32(base, 8) != self.pid
            || load_u32(base, 16) != 1
            || load_u32(base, 96) != RATE
            || load_u32(base, 100) != CONFIG
            || load_u64(base, 56) != self.qpc_freq
            || load_u64(base, 64) != self.started
        {
            return Err(ApexError::protocol("producer header/epoch changed"));
        }
        // Read the producer's timestamp before host now so a valid concurrent
        // heartbeat cannot appear to come from the future.
        let heartbeat = load_u64(base, 72);
        let now = qpc_now()?;
        if self.started > heartbeat
            || heartbeat > now
            || now - heartbeat > self.qpc_freq.saturating_mul(HEARTBEAT_MS) / 1000
        {
            return Err(ApexError::protocol("heartbeat stale/future"));
        }
        Ok(())
    }

    pub(crate) fn check_identity(&self) -> Result<(), ApexError> {
        self.header_valid()?;
        if creation_time(self.process) != Ok(self.creation)
            || token_sid(self.process).ok().as_ref() != Some(&self.sid)
        {
            return Err(ApexError::protocol("producer identity changed"));
        }
        Ok(())
    }

    pub(crate) fn mapping_id(&self) -> String {
        "apex-realtime-mix".into()
    }

    fn poll_inner(&mut self) -> Result<TimedPcm, ApexError> {
        self.header_valid()?;
        if self.checked_at.elapsed() >= Duration::from_secs(1) {
            self.check_identity()?;
            self.checked_at = Instant::now();
        }
        let base = self.view.Value.cast::<u8>();
        let writes = load_i32(base, 80);
        let delta = (writes as u32).wrapping_sub(self.cursor as u32);
        if delta == 0 {
            return Ok(TimedPcm::default());
        }
        if delta > i32::MAX as u32 {
            return Err(ApexError::protocol("published counter reversed"));
        }
        if delta > SLOTS as u32 {
            self.cursor = writes;
            return Ok(TimedPcm {
                discontinuity: true,
                ..Default::default()
            });
        }
        let mut cursor = if delta > MAX_SLOTS_PER_POLL {
            writes.wrapping_sub(MAX_SLOTS_PER_POLL as i32)
        } else {
            self.cursor
        };
        let mut output = TimedPcm {
            discontinuity: delta > MAX_SLOTS_PER_POLL,
            ..Default::default()
        };
        let mut last_tick = self.last_tick;
        let mut last_end_sample = self.last_end_sample;
        while cursor != writes {
            let slot = base.wrapping_add(FIRST_STREAM + (cursor as u32 as usize % SLOTS) * STRIDE);
            let seq = load_i32(slot, 0);
            if seq & 1 != 0 {
                output.frames.clear();
                output.oldest_tick = None;
                output.discontinuity = true;
                cursor = cursor.wrapping_add(1);
                continue;
            }
            let frames = load_u32(slot, 4) as usize;
            let shape = frames > 0
                && frames <= MAX_FRAMES
                && load_u32(slot, 8) == 2
                && load_u32(slot, 12) == CONFIG;
            let tick = load_u64(slot, 16);
            let mut block = Vec::new();
            if shape {
                block.reserve_exact(frames);
                for i in 0..frames {
                    block.push([load_f32(slot, 24 + i * 4), load_f32(slot, 8216 + i * 4)]);
                }
            }
            fence(Ordering::SeqCst);
            let seq_after = load_i32(slot, 0);
            let published = load_i32(base, 80);
            let distance = (published as u32).wrapping_sub(cursor as u32);
            if seq != seq_after || seq_after & 1 != 0 || distance == 0 || distance > SLOTS as u32 {
                // Writer overtook this slot. Do not retry old data.
                output.frames.clear();
                output.oldest_tick = None;
                output.discontinuity = true;
                cursor = cursor.wrapping_add(1);
                continue;
            }
            if !shape {
                return Err(ApexError::protocol("slot shape"));
            }
            let now = qpc_now()?;
            if tick > now || tick < self.started {
                return Err(ApexError::protocol("slot QPC future/epoch"));
            }
            if tick < self.attached_tick
                || now - tick > self.qpc_freq.saturating_mul(FRESH_MS) / 1000
            {
                output.frames.clear();
                output.oldest_tick = None;
                output.discontinuity = true;
                cursor = cursor.wrapping_add(1);
                continue;
            }
            if tick < last_tick {
                return Err(ApexError::protocol("slot QPC reversal"));
            }
            last_tick = tick;
            for pair in &mut block {
                if !pair[0].is_finite() || !pair[1].is_finite() {
                    return Err(ApexError::protocol("non-finite PCM"));
                }
                *pair = pair.map(|v| v.clamp(-1., 1.));
            }
            let start_sample = u64::try_from(
                (tick as u128 * RATE as u128 + self.qpc_freq as u128 / 2) / self.qpc_freq as u128,
            )
            .map_err(|_| ApexError::protocol("sample range"))?;
            let end_sample = start_sample
                .checked_add(frames as u64)
                .ok_or_else(|| ApexError::protocol("sample range"))?;
            if last_end_sample.is_some_and(|end| end_sample <= end) {
                cursor = cursor.wrapping_add(1);
                continue;
            }
            if let Some(end) = last_end_sample
                && start_sample < end
            {
                let overlap = usize::try_from(end - start_sample).unwrap_or(usize::MAX);
                if overlap >= block.len() {
                    cursor = cursor.wrapping_add(1);
                    continue;
                }
                block.drain(..overlap);
            }
            if last_end_sample.is_some_and(|end| start_sample > end) {
                output.frames.clear();
                output.oldest_tick = None;
                output.discontinuity = true;
            }
            // Convert only the accepted time interval. Quantization can round the
            // timestamp forward by <1 sample; the original first tick is safer.
            if output.oldest_tick.is_none() {
                output.oldest_tick = Some(tick);
            }
            output.frames.extend(block);
            last_end_sample = Some(end_sample);
            if output.frames.len() > MAX_FRESH_FRAMES {
                let extra = output.frames.len() - MAX_FRESH_FRAMES;
                output.frames.drain(..extra);
                output.discontinuity = true;
                // Keep the conservative original tick rather than extend freshness.
            }
            cursor = cursor.wrapping_add(1);
        }
        // Identity was checked before copying and again after full publication
        // validation. Return no PCM at all on a terminal error.
        self.header_valid()?;
        self.cursor = writes;
        self.last_tick = last_tick;
        self.last_end_sample = last_end_sample;
        Ok(output)
    }

    pub(crate) fn poll_timed(&mut self) -> Result<TimedPcm, ApexError> {
        let r = self.poll_inner();
        if r.is_err() {
            self.closed = true;
        }
        r
    }

    /// A changed source/profile must not renew any pre-change queued sample.
    pub(crate) fn barrier(&mut self) -> Result<(), ApexError> {
        self.header_valid()?;
        self.attached_tick = qpc_now()?;
        self.cursor = load_i32(self.view.Value.cast::<u8>(), 80);
        Ok(())
    }

    pub(crate) fn age(&self, tick: u64) -> Result<Duration, ApexError> {
        let now = qpc_now()?;
        let elapsed = now
            .checked_sub(tick)
            .ok_or_else(|| ApexError::protocol("future sample"))?;
        Ok(Duration::from_nanos(
            u64::try_from(u128::from(elapsed) * 1_000_000_000 / u128::from(self.qpc_freq))
                .map_err(|_| ApexError::protocol("sample age"))?,
        ))
    }

    #[cfg(test)]
    pub(crate) fn poll(&mut self) -> Result<Vec<[f32; 2]>, ApexError> {
        Ok(self.poll_timed()?.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE},
        System::{
            Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE},
            Threading::GetCurrentProcessId,
        },
    };
    struct Mock {
        _map: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
        name: String,
        pid: u32,
        birth: u64,
        freq: u64,
    }
    impl Drop for Mock {
        fn drop(&mut self) {
            unsafe {
                let _ = UnmapViewOfFile(self.view);
                let _ = CloseHandle(self._map);
            }
        }
    }
    impl Mock {
        fn new() -> Self {
            Self::named(format!(
                r"Local\BTHaptics.ApexRingTest.{}.{}",
                std::process::id(),
                qpc_now().unwrap()
            ))
        }
        fn named(name: String) -> Self {
            let pid = unsafe { GetCurrentProcessId() };
            let birth = creation_time(unsafe { GetCurrentProcess() }).unwrap();
            let freq = qpc_frequency().unwrap();
            let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
            let map = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    None,
                    PAGE_READWRITE,
                    0,
                    MAPPING_LEN as u32,
                    PCWSTR(wide.as_ptr()),
                )
                .unwrap()
            };
            assert_ne!(unsafe { GetLastError() }, ERROR_ALREADY_EXISTS);
            let view = unsafe { MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, MAPPING_LEN) };
            assert!(!view.Value.is_null());
            let m = Self {
                _map: map,
                view,
                name,
                pid,
                birth,
                freq,
            };
            m.put32(0, MAGIC);
            m.put32(4, VERSION);
            m.put32(8, pid);
            m.put32(16, 1);
            m.put64(56, freq);
            m.put64(64, qpc_now().unwrap() - freq / 2);
            m.beat();
            m.put32(96, RATE);
            m.put32(100, CONFIG);
            m
        }
        fn base(&self) -> *mut u8 {
            self.view.Value.cast()
        }
        fn put32(&self, offset: usize, value: u32) {
            unsafe {
                (&*self.base().add(offset).cast::<AtomicU32>()).store(value, Ordering::Release)
            }
        }
        fn put64(&self, offset: usize, value: u64) {
            unsafe {
                (&*self.base().add(offset).cast::<AtomicU64>()).store(value, Ordering::Release)
            }
        }
        fn beat(&self) {
            self.put64(72, qpc_now().unwrap())
        }
        fn publish(&self, write: u32, tick: u64, sample: [f32; 2]) {
            let offset = FIRST_STREAM + (write as usize % SLOTS) * STRIDE;
            let previous = load_u32(self.base(), offset);
            self.put32(offset, previous.wrapping_add(1) | 1);
            self.put32(offset + 4, 2);
            self.put32(offset + 8, 2);
            self.put32(offset + 12, CONFIG);
            self.put64(offset + 16, tick);
            for i in 0..2 {
                self.put32(offset + 24 + i * 4, sample[0].to_bits());
                self.put32(offset + 8216 + i * 4, sample[1].to_bits());
            }
            self.put32(offset, previous.wrapping_add(2) & !1);
            self.put32(80, write.wrapping_add(1));
            self.beat();
        }
        fn open(&self) -> ApexRing {
            ApexRing::open(&self.name, self.pid, self.birth).unwrap()
        }
    }
    #[test]
    fn strict_names_reject_local_object_aliases_and_pid_birth_errors() {
        assert!(valid_mapping_name(r"Local\x"));
        assert!(valid_mapping_name(r"Local\中文 名"));
        for name in [
            "Local\\",
            "Global\\x",
            "Local\\x\\y",
            "Local\\x/y",
            "Local\\x\0suffix",
            "Local\\ x",
        ] {
            assert!(!valid_mapping_name(name), "{name:?}");
        }
        assert!(!valid_mapping_name(&format!(r"Local\{}", "x".repeat(122))));
        let m = Mock::new();
        assert!(ApexRing::open(&m.name, m.pid, m.birth + 1).is_err());
    }
    #[test]
    fn actual_mapping_fresh_pcm_and_epoch_never_rearms() {
        let m = Mock::new();
        m.publish(0, qpc_now().unwrap(), [0.9, 0.9]);
        let mut r = m.open();
        assert!(r.poll().unwrap().is_empty());
        m.publish(1, qpc_now().unwrap(), [0.25, -0.75]);
        assert_eq!(r.poll().unwrap(), [[0.25, -0.75]; 2]);
        assert!(r.poll().unwrap().is_empty());
        m.publish(2, qpc_now().unwrap() - m.freq / 8, [0.9, 0.9]);
        assert!(r.poll().unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(1));
        m.publish(3, qpc_now().unwrap(), [2., -2.]);
        assert_eq!(r.poll().unwrap(), [[1., -1.]; 2]);
        std::thread::sleep(Duration::from_millis(1));
        m.publish(4, qpc_now().unwrap(), [f32::NAN, 0.]);
        assert!(r.poll().is_err());
        m.publish(5, qpc_now().unwrap(), [0.5, 0.5]);
        assert!(r.poll().is_err());
    }
    #[test]
    fn actual_mapping_counter_wrap_lap_and_torn_slot() {
        let m = Mock::new();
        m.put32(80, u32::MAX);
        let mut r = m.open();
        m.publish(u32::MAX, qpc_now().unwrap(), [0.2, 0.3]);
        assert_eq!(r.poll().unwrap(), [[0.2, 0.3]; 2]);
        m.put32(80, 65);
        assert!(r.poll().unwrap().is_empty());
        let offset = FIRST_STREAM + (65usize % SLOTS) * STRIDE;
        m.put32(offset, 1);
        m.put32(80, 66);
        assert!(r.poll().unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(1));
        m.publish(66, qpc_now().unwrap(), [0.3, 0.4]);
        assert_eq!(r.poll().unwrap(), [[0.3, 0.4]; 2]);
        m.put32(16, 0);
        assert!(r.poll().is_err());
        m.put32(16, 1);
        m.beat();
        assert!(r.poll().is_err());
    }
    #[test]
    fn same_tick_scoped_duplicate_and_partial_overlap_are_not_replayed() {
        let m = Mock::new();
        let mut r = m.open();
        // Match the production nearest-sample mapping, not a rounded
        // *interval*: at 10 MHz / 48 kHz the old 208-tick interval
        // from phase 521 lands on the same sample, not the next sample.
        let sample_of = |tick: u64, freq: u64| {
            u64::try_from(
                (u128::from(tick) * u128::from(RATE) + u128::from(freq / 2)) / u128::from(freq),
            )
            .unwrap()
        };
        let sample_begin = |sample: u64, freq: u64| {
            u64::try_from(
                (u128::from(sample) * u128::from(freq) - u128::from(freq / 2))
                    .div_ceil(u128::from(RATE)),
            )
            .unwrap()
        };
        let model_freq = 10_000_000;
        assert_eq!(sample_begin(3, model_freq), 521);
        assert_eq!(sample_begin(4, model_freq), 730);
        assert_eq!(sample_of(521 + 208, model_freq), sample_of(521, model_freq));

        // Select a fresh sample using the machine's actual QPC frequency.
        // Prefer a window where the old rounded step is still inside the
        // sample, so the real mapped-ring path exercises that counterexample
        // without relying on a fixed timing phase on another Windows host.
        let candidate = sample_of(qpc_now().unwrap(), m.freq) + 1;
        let old_step = (m.freq + u64::from(RATE) / 2) / u64::from(RATE);
        let sample = (candidate..candidate + 16)
            .find(|&s| sample_begin(s, m.freq) + old_step < sample_begin(s + 1, m.freq))
            .unwrap_or(candidate);
        let tick = sample_begin(sample, m.freq);
        let next_tick = sample_begin(sample + 1, m.freq);
        let replay_tick = (tick + old_step).min(next_tick - 1);
        assert!(tick < replay_tick && replay_tick < next_tick);
        assert_eq!(sample_of(tick, m.freq), sample);
        assert_eq!(sample_of(replay_tick, m.freq), sample);
        assert_eq!(sample_of(next_tick, m.freq), sample + 1);
        // All three mapped positions become valid within a bounded fraction
        // of a millisecond. No 1ms sleep or stale-timestamp substitution.
        while qpc_now().unwrap() < next_tick {
            std::hint::spin_loop();
        }
        println!(
            "synthetic overlap fixture qpc_freq={} rounded_step={} duplicate_delta={} next_delta={}",
            m.freq,
            old_step,
            replay_tick - tick,
            next_tick - tick
        );
        m.publish(0, tick, [0.1, 0.2]);
        m.publish(1, tick, [0.1, 0.2]);
        m.publish(2, tick, [0.3, 0.4]);
        let first = r.poll_timed().unwrap();
        assert_eq!(first.frames, [[0.1, 0.2]; 2]);
        assert_eq!(first.oldest_tick, Some(tick));
        m.publish(3, replay_tick, [0.3, 0.4]);
        assert!(
            r.poll_timed().unwrap().frames.is_empty(),
            "a later QPC value mapping to the same sample must still be dropped"
        );
        m.publish(4, next_tick, [0.3, 0.4]);
        let second = r.poll_timed().unwrap();
        assert_eq!(second.frames, [[0.3, 0.4]; 1]);
        assert!(r.age(second.oldest_tick.unwrap()).unwrap() < Duration::from_millis(75));
        assert!(r.poll_timed().unwrap().frames.is_empty());
    }

    #[test]
    #[ignore = "only invoked with a synthetic child mapping by the parent test"]
    fn synthetic_ring_child() {
        use std::io::{BufRead, Write};
        let Ok(name) = std::env::var("BTH_TEST_RING_CHILD_NAME") else {
            return;
        };
        let m = Mock::named(name);
        println!("BTH_APEX_CHILD_READY {}:{}", m.pid, m.birth);
        std::io::stdout().flush().unwrap();
        let mut input = std::io::stdin().lock();
        let mut cmd = String::new();
        input.read_line(&mut cmd).unwrap();
        assert_eq!(cmd.trim(), "GO");
        m.publish(0, qpc_now().unwrap(), [0.4, -0.6]);
        println!("BTH_APEX_CHILD_PUBLISHED");
        std::io::stdout().flush().unwrap();
        cmd.clear();
        input.read_line(&mut cmd).unwrap();
        assert_eq!(cmd.trim(), "EXIT");
    }
    #[test]
    fn actual_other_process_producer_identity_data_and_exit() {
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Child, Command, Stdio},
            sync::mpsc,
        };
        struct Cleanup(Child);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let name = format!(
            r"Local\BTHaptics.ApexChild.{}.{}",
            std::process::id(),
            qpc_now().unwrap()
        );
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "win::apex_ring::tests::synthetic_ring_child",
                "--ignored",
                "--nocapture",
            ])
            .env("BTH_TEST_RING_CHILD_NAME", &name)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut child = Cleanup(child);
        let (tx, rx) = mpsc::channel();
        let stdout = child.0.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let receive = |prefix: &str| -> String {
            let deadline = Instant::now() + Duration::from_secs(3);
            while let Ok(line) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                if let Some(s) = line.trim().strip_prefix(prefix) {
                    return s.to_owned();
                }
            }
            panic!("synthetic provider response missing: {prefix}");
        };
        let identity = receive("BTH_APEX_CHILD_READY ");
        let (pid, birth) = identity.split_once(':').unwrap();
        let pid = pid.parse::<u32>().unwrap();
        let birth = birth.parse::<u64>().unwrap();
        assert_eq!(pid, child.0.id());
        let mut ring = ApexRing::open(&name, pid, birth).unwrap();
        assert!(ring.poll().unwrap().is_empty());
        writeln!(child.0.stdin.as_mut().unwrap(), "GO").unwrap();
        receive("BTH_APEX_CHILD_PUBLISHED");
        assert_eq!(ring.poll().unwrap(), [[0.4, -0.6]; 2]);
        writeln!(child.0.stdin.as_mut().unwrap(), "EXIT").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(status.success());
        assert!(ring.poll().is_err());
        reader.join().unwrap();
    }
}
