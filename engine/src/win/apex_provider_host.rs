// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Public ApexAudio V1 host. Only a manually selected same-user process
//! connects to our ephemeral pipes; no adapter or game is launched here.
use super::{
    Result,
    apex_provider_core::{AdapterInfo, AdapterStatus, AudioHeader, Group, GroupTable, Mixer, Mode},
    apex_ring::{self, MAPPING_LEN},
    ipc::Handle,
};
use serde::de::{DeserializeOwned, Error as DeError, IgnoredAny, MapAccess, Visitor};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering, fence},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_ALREADY_EXISTS, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, HLOCAL,
            INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
            PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Memory::{
                CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
                PAGE_READWRITE, UnmapViewOfFile,
            },
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
                GetNamedPipeClientSessionId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                CreateEventW, GetCurrentProcess, GetCurrentProcessId, OpenProcess,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                QueryFullProcessImageNameW, WaitForSingleObject,
            },
        },
    },
    core::{BOOL, PCWSTR, PWSTR},
};
const MAX_JSON: usize = 4 * 1024 * 1024;
const AUDIO_LIMIT: usize = 256 * 1024;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn fail(s: &str) -> Box<dyn std::error::Error> {
    format!("APEX_PROVIDER: {s}").into()
}
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(algorithm: usize, buffer: *mut u8, length: u32, flags: u32) -> i32;
}
fn nonce() -> Result<String> {
    let mut bytes = [0u8; 24];
    if unsafe { BCryptGenRandom(0, bytes.as_mut_ptr(), bytes.len() as u32, 2) } < 0 {
        return Err(fail("secure nonce"));
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}
impl Descriptor {
    fn current() -> Result<Self> {
        let bytes = apex_ring::token_sid(unsafe { GetCurrentProcess() })?;
        if bytes.len() < 8 || bytes[0] != 1 || bytes.len() != 8 + bytes[1] as usize * 4 {
            return Err(fail("current user SID"));
        }
        let auth = bytes[2..8]
            .iter()
            .fold(0u64, |a, &b| (a << 8) | u64::from(b));
        let mut sid = format!("S-1-{auth}");
        for x in bytes[8..].as_chunks::<4>().0 {
            sid.push_str(&format!("-{}", u32::from_le_bytes(*x)));
        }
        let s = wide(&format!("D:P(A;;GA;;;{sid})"));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(s.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?;
        }
        Ok(Self(sd))
    }
    fn attrs(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: BOOL(0),
        }
    }
}
fn session_id(pid: u32) -> Result<u32> {
    let mut s = 0;
    unsafe {
        ProcessIdToSessionId(pid, &mut s)?;
    }
    Ok(s)
}
struct Peer {
    _handle: Handle,
    pid: u32,
    birth: u64,
    sid: Vec<u8>,
    session: u32,
    image: String,
}
fn peer_image(handle: windows::Win32::Foundation::HANDLE) -> Result<String> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )?;
    }
    if len == 0 || len as usize >= buf.len() {
        return Err(fail("peer image size"));
    }
    let image = String::from_utf16(&buf[..len as usize])?;
    if image.chars().any(char::is_control) {
        return Err(fail("peer image invalid"));
    }
    Ok(image)
}
impl Peer {
    fn open(pid: u32, expected_birth: Option<u64>) -> Result<Self> {
        if pid == 0 {
            return Err(fail("zero PID"));
        }
        let h = Handle(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )?
        });
        let birth = apex_ring::creation_time(h.0)?;
        let sid = apex_ring::token_sid(h.0)?;
        let session = session_id(pid)?;
        if expected_birth.is_some_and(|x| x != birth)
            || sid != apex_ring::token_sid(unsafe { GetCurrentProcess() })?
            || session != session_id(unsafe { GetCurrentProcessId() })?
            || unsafe { WaitForSingleObject(h.0, 0) } != WAIT_TIMEOUT
        {
            return Err(fail("peer identity, user or session changed"));
        }
        let image = peer_image(h.0)?;
        Ok(Self {
            _handle: h,
            pid,
            birth,
            sid,
            session,
            image,
        })
    }
    fn exact(s: &str) -> Result<Self> {
        if s.len() > 32 {
            return Err(fail("identity length"));
        }
        let (a, b) = s
            .split_once(':')
            .ok_or_else(|| fail("PID:birth required"))?;
        if !a.bytes().all(|x| x.is_ascii_digit()) || !b.bytes().all(|x| x.is_ascii_digit()) {
            return Err(fail("identity digits"));
        }
        Self::open(a.parse()?, Some(b.parse()?))
    }
    fn identity(&self) -> String {
        format!("{}:{}", self.pid, self.birth)
    }
    fn alive(&self) -> bool {
        (unsafe { WaitForSingleObject(self._handle.0, 0) }) == WAIT_TIMEOUT
    }
    fn verified(&self) -> bool {
        self.alive()
            && apex_ring::creation_time(self._handle.0) == Ok(self.birth)
            && apex_ring::token_sid(self._handle.0).ok().as_ref() == Some(&self.sid)
            && session_id(self.pid).ok() == Some(self.session)
            && peer_image(self._handle.0).ok().as_ref() == Some(&self.image)
    }
}
struct Pipe(Handle, AtomicBool, Arc<AtomicBool>);
// Unique owner; I/O owns its memory. Unconfirmed cancellation is terminal and
// retains the one in-flight allocation until this dedicated process exits.
unsafe impl Send for Pipe {}
impl Pipe {
    fn server(name: &str, control: bool, sd: &Descriptor, cancel: Arc<AtomicBool>) -> Result<Self> {
        let full = wide(&format!(r"\\.\pipe\{name}"));
        let flags = (if control {
            PIPE_ACCESS_DUPLEX
        } else {
            PIPE_ACCESS_INBOUND
        }) | FILE_FLAG_OVERLAPPED
            | FILE_FLAG_FIRST_PIPE_INSTANCE;
        let attrs = sd.attrs();
        let h = unsafe {
            CreateNamedPipeW(
                PCWSTR(full.as_ptr()),
                flags,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                0,
                Some(&attrs),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(fail("create private pipe"));
        }
        Ok(Self(Handle(h), AtomicBool::new(false), cancel))
    }
    fn owned_io(
        &self,
        deadline: Instant,
        connect: bool,
        mut buffer: Box<[u8]>,
        io: impl FnOnce(&mut [u8], &mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> Result<(u32, Box<[u8]>)> {
        if self.1.load(Ordering::Acquire)
            || self.2.load(Ordering::Acquire)
            || Instant::now() >= deadline
        {
            return Err(fail("pipe terminal or deadline"));
        }
        let event = Handle(unsafe { CreateEventW(None, true, false, None)? });
        let mut ov = Box::new(OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        });
        if let Err(e) = io(&mut buffer, &mut ov) {
            if connect && e.code() == ERROR_PIPE_CONNECTED.to_hresult() {
                return Ok((0, buffer));
            }
            if e.code() != ERROR_IO_PENDING.to_hresult() {
                self.1.store(true, Ordering::Release);
                return Err(fail("pipe I/O failed"));
            }
            let mut cancelled = false;
            loop {
                if self.2.load(Ordering::Acquire) {
                    cancelled = true;
                    break;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let ms = remaining.as_millis().clamp(1, 25) as u32;
                if unsafe { WaitForSingleObject(event.0, ms) } == WAIT_OBJECT_0 {
                    break;
                }
            }
            if unsafe { WaitForSingleObject(event.0, 0) } != WAIT_OBJECT_0 {
                self.1.store(true, Ordering::Release);
                unsafe {
                    let _ = CancelIoEx(self.0.0, Some(&*ov));
                    if WaitForSingleObject(event.0, 250) != WAIT_OBJECT_0 {
                        // The kernel may still reference these heap allocations.
                        // This relay is terminal, closes this handle, never retries,
                        // and retains only this one incomplete operation until exit.
                        std::mem::forget(event);
                        std::mem::forget(ov);
                        std::mem::forget(buffer);
                        return Err(fail("pipe cancellation unconfirmed"));
                    }
                }
                return Err(fail(if cancelled {
                    "pipe I/O cancelled"
                } else {
                    "pipe I/O deadline"
                }));
            }
        }
        let mut transferred = 0;
        if let Err(e) = unsafe { GetOverlappedResult(self.0.0, &*ov, &mut transferred, false) } {
            self.1.store(true, Ordering::Release);
            return Err(e.into());
        }
        Ok((transferred, buffer))
    }

    fn connect(&self, deadline: Instant) -> Result<()> {
        self.owned_io(
            deadline,
            true,
            Vec::new().into_boxed_slice(),
            |_, ov| unsafe { ConnectNamedPipe(self.0.0, Some(ov)) },
        )?;
        Ok(())
    }
    fn peer(&self) -> Result<(u32, u32)> {
        let (mut pid, mut session) = (0, 0);
        unsafe {
            GetNamedPipeClientProcessId(self.0.0, &mut pid)?;
            GetNamedPipeClientSessionId(self.0.0, &mut session)?;
        }
        Ok((pid, session))
    }
    fn read_exact(&self, mut bytes: &mut [u8], deadline: Instant) -> Result<()> {
        while !bytes.is_empty() {
            if Instant::now() >= deadline {
                return Err(fail("read deadline"));
            }
            let n = self.read_chunk(&mut bytes[..], deadline)? as usize;
            if n == 0 || n > bytes.len() {
                return Err(fail("pipe EOF"));
            }
            bytes = &mut bytes[n..];
        }
        Ok(())
    }
    fn read_chunk(&self, dst: &mut [u8], deadline: Instant) -> Result<u32> {
        let (n, buffer) = self.owned_io(
            deadline,
            false,
            vec![0; dst.len()].into_boxed_slice(),
            |bytes, ov| unsafe { ReadFile(self.0.0, Some(bytes), None, Some(ov)) },
        )?;
        if n as usize > dst.len() {
            return Err(fail("pipe read length"));
        }
        dst[..n as usize].copy_from_slice(&buffer[..n as usize]);
        Ok(n)
    }
    fn write_all(&self, mut bytes: &[u8], deadline: Instant) -> Result<()> {
        while !bytes.is_empty() {
            if Instant::now() >= deadline {
                return Err(fail("write deadline"));
            }
            let n = self.write_chunk(bytes, deadline)? as usize;
            if n == 0 || n > bytes.len() {
                return Err(fail("pipe write EOF"));
            }
            bytes = &bytes[n..];
        }
        Ok(())
    }
    fn write_chunk(&self, bytes: &[u8], deadline: Instant) -> Result<u32> {
        let (n, _) = self.owned_io(
            deadline,
            false,
            bytes.to_vec().into_boxed_slice(),
            |buf, ov| unsafe { WriteFile(self.0.0, Some(buf), None, Some(ov)) },
        )?;
        Ok(n)
    }
    fn available(&self) -> Result<usize> {
        let mut n = 0;
        unsafe {
            PeekNamedPipe(self.0.0, None, 0, None, Some(&mut n), None)?;
        }
        Ok(n as usize)
    }
}
struct Control {
    pipe: Pipe,
    id: u64,
    cancel: Arc<AtomicBool>,
    connected: bool,
    capturing: bool,
    poisoned: bool,
    cleaned: bool,
}
impl Control {
    fn cleanup(&mut self) -> bool {
        if self.cleaned {
            return true;
        }
        self.cleaned = true;
        let affected = self.capturing || self.connected;
        if !affected {
            return true;
        }
        // The stop/EOF cancel signal aborts waiting RPCs, but bounded cleanup
        // is explicitly allowed to use the still-known framing once.
        self.pipe.2 = Arc::new(AtomicBool::new(false));
        if !self.poisoned
            && self.capturing
            && let Ok(s) =
                self.call::<AdapterStatus>("StopCapture", Value::Null, Duration::from_millis(700))
        {
            self.capturing = s.capturing;
        }
        let confirmed = !self.poisoned
            && self
                .call::<AdapterStatus>("Disconnect", Value::Null, Duration::from_millis(700))
                .is_ok_and(|s| !s.connected && !s.capturing);
        if confirmed {
            self.capturing = false;
            self.connected = false;
        } else {
            let _ = publish_event(json!({"event":"cleanup-unknown"}));
        }
        confirmed
    }
    fn call<T: DeserializeOwned>(&mut self, method: &str, args: Value, dur: Duration) -> Result<T> {
        if self.poisoned {
            return Err(fail(
                "provider control framing is uncertain; no further command sent; manually stop the trusted provider",
            ));
        }
        if !self.cleaned && self.cancel.load(Ordering::Acquire) {
            return Err(fail("provider control cancelled before submission"));
        }
        self.id = self
            .id
            .checked_add(1)
            .ok_or_else(|| fail("request IDs exhausted"))?;
        let deadline = Instant::now() + dur;
        let payload =
            serde_json::to_vec(&json!({"version":1,"id":self.id,"method":method,"params":args}))?;
        if payload.len() > MAX_JSON {
            return Err(fail("JSON request limit"));
        }
        if let Err(error) = self
            .pipe
            .write_all(&(payload.len() as u32).to_le_bytes(), deadline)
        {
            self.poisoned = true;
            return Err(error);
        }
        if let Err(error) = self.pipe.write_all(&payload, deadline) {
            self.poisoned = true;
            return Err(error);
        }
        let mut size = [0; 4];
        if let Err(error) = self.pipe.read_exact(&mut size, deadline) {
            self.poisoned = true;
            return Err(error);
        }
        let n = u32::from_le_bytes(size) as usize;
        if !(2..=MAX_JSON).contains(&n) {
            self.poisoned = true;
            return Err(fail("response size"));
        }
        let mut data = vec![0; n];
        if let Err(error) = self.pipe.read_exact(&mut data, deadline) {
            self.poisoned = true;
            return Err(error);
        }
        let response: Value = match serde_json::from_slice(&data) {
            Ok(value) => value,
            Err(error) => {
                self.poisoned = true;
                return Err(error.into());
            }
        };
        if response["version"] != 1 || response["id"].as_u64() != Some(self.id) {
            self.poisoned = true;
            return Err(fail("provider response rejected/version/id mismatch"));
        }
        if !response["ok"].is_boolean() {
            self.poisoned = true;
            return Err(fail("provider response malformed"));
        }
        if response["ok"] == false {
            // A correctly framed negative response leaves framing intact.
            return Err(fail("provider rejected request"));
        }
        match serde_json::from_value(response["result"].clone()) {
            Ok(value) => Ok(value),
            Err(error) => {
                self.poisoned = true;
                Err(error.into())
            }
        }
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        let unfinished = !self.cleaned;
        let cancelled = self.cancel.load(Ordering::Acquire);
        if self.cleanup() && unfinished && cancelled {
            let _ = publish_event(json!({"event":"stopped"}));
        }
    }
}
struct RingWriter {
    _map: Handle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    name: String,
    freq: u64,
    writes: u32,
}
impl RingWriter {
    fn new(name: String, sd: &Descriptor, started: u64) -> Result<Self> {
        let w = wide(&name);
        let attrs = sd.attrs();
        let h = Handle(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&attrs),
                PAGE_READWRITE,
                0,
                MAPPING_LEN as u32,
                PCWSTR(w.as_ptr()),
            )?
        });
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err(fail("mapping collision"));
        }
        let view = unsafe { MapViewOfFile(h.0, FILE_MAP_WRITE, 0, 0, MAPPING_LEN) };
        if view.Value.is_null() {
            return Err(fail("private mapping"));
        }
        let freq = apex_ring::qpc_frequency()?;
        let mut r = Self {
            _map: h,
            view,
            name,
            freq,
            writes: 0,
        };
        r.u32(0, 0x3750_4341);
        r.u32(4, 1);
        r.u32(8, unsafe { GetCurrentProcessId() });
        r.u64(56, freq);
        r.u64(64, started);
        r.u32(96, 48000);
        r.u32(100, 0x3102);
        r.beat()?;
        r.u32(16, 1);
        Ok(r)
    }
    fn u32(&mut self, offset: usize, v: u32) {
        unsafe {
            (&*self.view.Value.cast::<u8>().add(offset).cast::<AtomicU32>())
                .store(v, Ordering::Release)
        }
    }
    fn u64(&mut self, offset: usize, v: u64) {
        unsafe {
            (&*self.view.Value.cast::<u8>().add(offset).cast::<AtomicU64>())
                .store(v, Ordering::Release)
        }
    }
    fn beat(&mut self) -> Result<()> {
        self.u64(72, apex_ring::qpc_now()?);
        Ok(())
    }
    fn publish(&mut self, tick: u64, block: &[[f32; 2]]) -> Result<()> {
        if block.is_empty()
            || block.len() > 2048
            || block
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 1.)
        {
            return Err(fail("invalid mix block"));
        }
        let off = 104 + (self.writes as usize % 64) * 16408;
        let seq = unsafe {
            (&*self.view.Value.cast::<u8>().add(off).cast::<AtomicU32>()).load(Ordering::Acquire)
        };
        self.u32(off, seq.wrapping_add(1) | 1);
        fence(Ordering::SeqCst);
        self.u32(off + 4, block.len() as u32);
        self.u32(off + 8, 2);
        self.u32(off + 12, 0x3102);
        self.u64(off + 16, tick);
        for (i, pair) in block.iter().enumerate() {
            self.u32(off + 24 + i * 4, pair[0].to_bits());
            self.u32(off + 8216 + i * 4, pair[1].to_bits());
        }
        fence(Ordering::SeqCst);
        self.u32(off, seq.wrapping_add(2) & !1);
        self.writes = self.writes.wrapping_add(1);
        unsafe {
            (&*self.view.Value.cast::<u8>().add(80).cast::<AtomicI32>())
                .store(self.writes as i32, Ordering::Release);
        }
        self.beat()
    }
}
impl Drop for RingWriter {
    fn drop(&mut self) {
        self.u32(16, 0);
        unsafe {
            let _ = UnmapViewOfFile(self.view);
        }
    }
}
struct AudioStream {
    pipe: Pipe,
    buffer: Vec<u8>,
    partial_since: Option<Instant>,
}
impl AudioStream {
    fn poll(&mut self, mix: &mut Mixer) -> Result<()> {
        let available = self.pipe.available()?.min(64 * 1024);
        if available > 0 {
            if self.buffer.len() + available > AUDIO_LIMIT {
                return Err(fail("PCM backlog"));
            }
            let start = self.buffer.len();
            self.buffer.resize(start + available, 0);
            self.pipe.read_exact(
                &mut self.buffer[start..],
                Instant::now() + Duration::from_millis(100),
            )?;
        }
        let mut consumed = 0;
        while self.buffer.len() - consumed >= 40 {
            let header = AudioHeader::parse(&self.buffer[consumed..consumed + 40]).map_err(fail)?;
            let size = 40 + header.payload_bytes();
            if self.buffer.len() - consumed < size {
                break;
            }
            mix.ingest(
                header,
                &self.buffer[consumed + 40..consumed + size],
                apex_ring::qpc_now()?,
            )
            .map_err(fail)?;
            consumed += size;
        }
        if consumed != 0 {
            self.buffer.drain(..consumed);
            self.partial_since = None;
        }
        if self.buffer.is_empty() {
            self.partial_since = None;
        } else if self
            .partial_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            > Duration::from_millis(250)
        {
            return Err(fail("incomplete PCM frame"));
        }
        Ok(())
    }
}
fn publish_event(value: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &value)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}
struct UniqueGainKeys;
impl<'de> serde::Deserialize<'de> for UniqueGainKeys {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Keys;
        impl<'de> Visitor<'de> for Keys {
            type Value = UniqueGainKeys;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a group gain object with unique keys")
            }
            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut seen = std::collections::HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !seen.insert(key) {
                        return Err(DeError::custom("duplicate group gain key"));
                    }
                    let _: IgnoredAny = map.next_value()?;
                }
                Ok(UniqueGainKeys)
            }
        }
        deserializer.deserialize_map(Keys)
    }
}
struct SelectCommandShape;
impl<'de> serde::Deserialize<'de> for SelectCommandShape {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Shape;
        impl<'de> Visitor<'de> for Shape {
            type Value = SelectCommandShape;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a select command object")
            }
            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut seen = std::collections::HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !seen.insert(key.clone()) {
                        return Err(DeError::custom("duplicate select command field"));
                    }
                    if key == "groupGains" {
                        map.next_value::<UniqueGainKeys>()?;
                    } else {
                        let _: IgnoredAny = map.next_value()?;
                    }
                }
                Ok(SelectCommandShape)
            }
        }
        deserializer.deserialize_map(Shape)
    }
}
fn read_commands() -> (mpsc::Receiver<Value>, Arc<AtomicBool>) {
    let (tx, rx) = mpsc::sync_channel(4);
    let cancel = Arc::new(AtomicBool::new(false));
    let thread_cancel = Arc::clone(&cancel);
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        loop {
            if thread_cancel.load(Ordering::Acquire) {
                break;
            }
            let mut line = Vec::new();
            let n = std::io::Read::by_ref(&mut stdin)
                .take(65_537)
                .read_until(b'\n', &mut line);
            let Ok(n) = n else {
                thread_cancel.store(true, Ordering::Release);
                break;
            };
            if n == 0 || n > 65_536 || line.last() != Some(&b'\n') {
                thread_cancel.store(true, Ordering::Release);
                break;
            }
            let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                thread_cancel.store(true, Ordering::Release);
                break;
            };
            if value["cmd"] == "select"
                && serde_json::from_slice::<SelectCommandShape>(&line).is_err()
            {
                thread_cancel.store(true, Ordering::Release);
                break;
            }
            if value["cmd"] == "stop" {
                thread_cancel.store(true, Ordering::Release);
                break;
            }
            if tx.try_send(value).is_err() {
                thread_cancel.store(true, Ordering::Release);
                break;
            }
        }
    });
    (rx, cancel)
}
fn await_cmd(rx: &mpsc::Receiver<Value>, command: &str, cancel: &AtomicBool) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let v = loop {
        ensure_not_cancelled(cancel)?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(fail("user command timeout/closed"));
        }
        match rx.recv_timeout(left.min(Duration::from_millis(25))) {
            Ok(v) => break v,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(fail("user command timeout/closed"));
            }
        }
    };
    ensure_not_cancelled(cancel)?;
    if v["cmd"] != command {
        return Err(fail("unexpected user command"));
    }
    Ok(v)
}
fn validate_info(info: &AdapterInfo) -> Result<()> {
    if info.protocol_version != 1
        || info.id.is_empty()
        || info.id.len() > 128
        || info.name.is_empty()
        || info.name.len() > 512
        || (!info.capabilities.independent_pcm && !info.capabilities.whole_mix)
    {
        return Err(fail("provider capabilities/identity"));
    }
    Ok(())
}
fn ensure_not_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(fail("provider session cancelled"))
    } else {
        Ok(())
    }
}
fn parse_group_gains(
    selection: &Value,
    requested: &[String],
    actual_ids: &[String],
) -> Result<Vec<u8>> {
    let mut gains = vec![100u8; actual_ids.len()];
    let Some(value) = selection.get("groupGains") else {
        return Ok(gains);
    };
    let Some(map) = value.as_object() else {
        return Err(fail("groupGains must be an object"));
    };
    for (id, gain) in map {
        let Some(value) = gain.as_u64().filter(|value| *value <= 100) else {
            return Err(fail("group gain must be an integer 0..100"));
        };
        if !requested.iter().any(|requested| requested == id) {
            return Err(fail("group gain refers to an unrequested group"));
        }
        let Some(index) = actual_ids.iter().position(|actual| actual == id) else {
            return Err(fail(
                "group gain refers to a group removed by parent selection",
            ));
        };
        gains[index] = value as u8;
    }
    Ok(gains)
}
pub(crate) fn run(game_identity: &str, parent_identity: &str) -> Result<()> {
    let game = Peer::exact(game_identity)?;
    let parent = Peer::exact(parent_identity)?;
    let (rx, cancel) = read_commands();
    let parent_watch = parent_identity.to_owned();
    let watchdog_cancel = Arc::clone(&cancel);
    std::thread::spawn(move || {
        let Ok(owner) = Peer::exact(&parent_watch) else {
            watchdog_cancel.store(true, Ordering::Release);
            return;
        };
        while !watchdog_cancel.load(Ordering::Acquire) {
            if !owner.alive() {
                watchdog_cancel.store(true, Ordering::Release);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    });
    let sd = Descriptor::current()?;
    let key = format!("BTHaptics-Apex-{}", nonce()?);
    let cn = format!("{key}-control");
    let an = format!("{key}-audio");
    let control = Pipe::server(&cn, true, &sd, Arc::clone(&cancel))?;
    let audio = Pipe::server(&an, false, &sd, Arc::clone(&cancel))?;
    publish_event(json!({"event":"pipes","control":cn,"audio":an}))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    if let Err(e) = control
        .connect(deadline)
        .and_then(|_| audio.connect(deadline))
    {
        if cancel.load(Ordering::Acquire) {
            publish_event(json!({"event":"stopped"}))?;
            return Ok(());
        }
        return Err(e);
    }
    let cp = control.peer()?;
    let ap = audio.peer()?;
    if cp != ap {
        return Err(fail("pipe peers differ"));
    }
    let peer = Peer::open(cp.0, None)?;
    if cp.1 != peer.session || !peer.verified() || control.peer()? != cp || audio.peer()? != cp {
        return Err(fail("pipe peer invalid"));
    }
    publish_event(json!({"event":"peer","identity":peer.identity(),"image":peer.image}))?;
    let approval = match await_cmd(&rx, "approve", &cancel) {
        Ok(v) => v,
        Err(_) if cancel.load(Ordering::Acquire) => {
            publish_event(json!({"event":"stopped"}))?;
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if approval["identity"] != peer.identity()
        || !peer.verified()
        || !game.verified()
        || control.peer()? != cp
        || audio.peer()? != cp
    {
        return Err(fail("peer approval mismatch"));
    }
    let mut control = Control {
        pipe: control,
        id: 0,
        cancel: Arc::clone(&cancel),
        connected: false,
        capturing: false,
        poisoned: false,
        cleaned: false,
    };
    let info: AdapterInfo = match control.call("GetInfo", Value::Null, Duration::from_secs(8)) {
        Ok(v) => v,
        Err(_) if cancel.load(Ordering::Acquire) => {
            // No external Connect was submitted: cancellation is clean.
            let _ = control.cleanup();
            publish_event(json!({"event":"stopped"}))?;
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    validate_info(&info)?;
    ensure_not_cancelled(&cancel)?;
    if !parent.alive() || !parent.verified() {
        return Err(fail("desktop parent ended before Connect"));
    }
    if !peer.verified() || !game.verified() || control.pipe.peer()? != cp || audio.peer()? != cp {
        return Err(fail("peer/game changed after provider info"));
    }
    // Even a negative or malformed response may follow a completed action;
    // the known framing path allows Disconnect, the uncertain one reports it.
    control.connected = true;
    let connected: AdapterStatus = control.call(
        "Connect",
        json!({"processId":game.pid,"gamePath":null}),
        Duration::from_secs(15),
    )?;
    control.capturing = connected.capturing;
    if !connected.connected || connected.capturing {
        return Err(fail("Connect returned invalid state"));
    }
    control.connected = true;
    ensure_not_cancelled(&cancel)?;
    if !parent.alive() || !parent.verified() {
        return Err(fail("desktop parent ended before capture"));
    }
    let groups: Vec<Group> = control.call("GetAudioGroups", Value::Null, Duration::from_secs(8))?;
    let table = GroupTable::new(groups).map_err(fail)?;
    publish_event(
        json!({"event":"groups","providerId":info.id,"providerName":info.name,"capabilities":info.capabilities,"groups":table.groups()}),
    )?;
    let selection = await_cmd(&rx, "select", &cancel)?;
    let mode = match selection["mode"].as_str() {
        Some("independent") => Mode::Independent,
        Some("whole") => Mode::Whole,
        _ => return Err(fail("explicit group mode required")),
    };
    let ids: Vec<String> = serde_json::from_value(selection["groupIds"].clone())?;
    let selected = table.select(&info.capabilities, mode, &ids).map_err(fail)?;
    let actual_ids: Vec<_> = selected
        .iter()
        .map(|&i| table.groups()[i].id.clone())
        .collect();
    let gains = parse_group_gains(&selection, &ids, &actual_ids)?;
    let actual_gains: std::collections::BTreeMap<_, _> = actual_ids
        .iter()
        .cloned()
        .zip(gains.iter().copied())
        .collect();
    ensure_not_cancelled(&cancel)?;
    if !peer.verified() || !game.verified() || control.pipe.peer()? != cp || audio.peer()? != cp {
        return Err(fail("peer or game ended before capture"));
    }
    if !parent.alive() || !parent.verified() {
        return Err(fail("desktop parent ended before StartCapture"));
    }
    ensure_not_cancelled(&cancel)?;
    // No local game opening, injection or adapter launch; only the approved
    // provider receives the explicit public Connect/StartCapture requests.
    let start_tick = apex_ring::qpc_now()?;
    control.capturing = true;
    let started: AdapterStatus = control.call(
        "StartCapture",
        json!({"groupIds":actual_ids}),
        Duration::from_secs(8),
    )?;
    if !started.connected || !started.capturing {
        return Err(fail("StartCapture returned invalid state"));
    }
    control.capturing = true;
    let mut ring = RingWriter::new(
        format!(r"Local\BTHaptics-Apex-{}-mix", nonce()?),
        &sd,
        start_tick,
    )?;
    // Both modes admit the same 2048-frame V1 block; direct external rings are unaffected.
    let playout_ms = 50;
    let mut mix =
        Mixer::new_with_playout_gains(table, selected, ring.freq, start_tick, playout_ms, &gains)
            .map_err(fail)?;
    let mut audio = AudioStream {
        pipe: audio,
        buffer: Vec::new(),
        partial_since: None,
    };
    // Active GetStatus is read-only and has a 2s protocol deadline. Once
    // submitted, let its known response finish even if the relay is stopping;
    // tearing it mid-frame poisons the pipe and prevents StopCapture/Disconnect.
    // Global cancellation still stops the ring immediately and forbids any
    // new RPC, while Connect/StartCapture above remain promptly cancellable.
    control.pipe.2 = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let healthy = Arc::new(AtomicBool::new(true));
    let producer_dropped = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let thread_dropped = Arc::clone(&producer_dropped);
    let thread_stop = Arc::clone(&stop);
    let thread_health = Arc::clone(&healthy);
    let monitor = std::thread::spawn(move || {
        let mut next = Instant::now() + Duration::from_secs(1);
        while !thread_stop.load(Ordering::Acquire) && !control.cancel.load(Ordering::Acquire) {
            if Instant::now() >= next {
                match control.call::<AdapterStatus>(
                    "GetStatus",
                    Value::Null,
                    Duration::from_secs(2),
                ) {
                    Ok(s) if s.connected && s.capturing && s.dropped_blocks >= 0 => {
                        thread_dropped.store(s.dropped_blocks as u64, Ordering::Release);
                    }
                    _ => {
                        thread_health.store(false, Ordering::Release);
                        return control.cleanup();
                    }
                }
                next = Instant::now() + Duration::from_secs(1);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        control.cleanup()
    });
    let result = (|| -> Result<()> {
        let host_pid = unsafe { GetCurrentProcessId() };
        let host_birth = apex_ring::creation_time(unsafe { GetCurrentProcess() })?;
        publish_event(
            json!({"event":"started","mapping":ring.name,"identity":format!("{host_pid}:{host_birth}"),"mode":selection["mode"],"selectedGroupIds":actual_ids,"groupGains":actual_gains}),
        )?;
        let mut status_at = Instant::now();
        let mut identity_at = Instant::now();
        let bind_deadline = Instant::now() + Duration::from_secs(120);
        let mut bound = false;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Ok(());
            }
            match rx.try_recv() {
                Ok(v) if v["cmd"] == "stop" => return Ok(()),
                Ok(v) if v["cmd"] == "bind" && !bound => {
                    bound = true;
                }

                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Ok(_) => return Err(fail("provider session command changed")),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if !bound && Instant::now() >= bind_deadline {
                return Err(fail("unbound capture expired"));
            }
            if !peer.alive() || !game.alive() || !parent.alive() || !healthy.load(Ordering::Acquire)
            {
                return Err(fail("provider or game ended / status unhealthy"));
            }
            if identity_at.elapsed() >= Duration::from_secs(1) {
                if !peer.verified() || !game.verified() || !parent.verified() {
                    return Err(fail("identity changed"));
                }
                identity_at = Instant::now();
            }
            audio.poll(&mut mix)?;
            let now = apex_ring::qpc_now()?;
            for _ in 0..4 {
                if let Some((tick, block)) = mix.render_timed(now).map_err(fail)? {
                    ring.publish(tick, &block)?
                } else {
                    break;
                }
            }
            ring.beat()?;
            if status_at.elapsed() >= Duration::from_millis(250) {
                let s = mix.stats();
                let (current_groups, pcm_phase) = mix.pcm_status(apex_ring::qpc_now()?);
                publish_event(
                    json!({"event":"status","receivedGroups":s.received_groups,"currentGroups":current_groups,"pcmPhase":pcm_phase,"validPackets":s.valid,"stalePackets":s.stale,"droppedSequence":s.skipped_seq,"overlapPackets":s.overlap,"renderedBlocks":s.emitted_blocks,"renderedFrames":s.consumed_frames,"overlapFrames":s.overlap_frames,"staleFrames":s.stale_frames,"windowDroppedFrames":s.window_dropped_frames,"expiredOutputFrames":s.expired_output_frames,"skippedTimelineFrames":s.skipped_timeline_frames,"producerDroppedBlocks":producer_dropped.load(Ordering::Acquire)}),
                )?;
                status_at = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    })();
    drop(ring);
    mix.close();
    stop.store(true, Ordering::Release);
    let cleanup_ok = monitor.join().unwrap_or(false);
    if !cleanup_ok {
        let _ = publish_event(json!({"event":"cleanup-unknown"}));
        let _ = publish_event(json!({"event":"error"}));
        return Err(fail(
            "provider state unknown; manually stop the trusted provider",
        ));
    }
    if result.is_ok() {
        publish_event(json!({"event":"stopped"}))?;
    } else {
        let _ =
            publish_event(json!({"event":"error","message":"Provider source closed; no fallback"}));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::OpenOptions,
        io::{BufReader, Read},
        process::{Child, Command, Stdio},
        thread,
    };
    #[test]
    #[ignore = "invoked only by isolated synthetic parent fixture"]
    fn synthetic_provider_host_child() {
        if let Ok(game) = std::env::var("BTH_SYNTHETIC_PROVIDER_GAME") {
            let parent =
                std::env::var("BTH_SYNTHETIC_PROVIDER_PARENT").unwrap_or_else(|_| game.clone());
            run(&game, &parent).unwrap();
        }
    }
    fn group(id: &str, parent: Option<&str>, contains_children: bool) -> Group {
        Group {
            id: id.into(),
            name: id.into(),
            parent_id: parent.map(str::to_owned),
            category: "fixture".into(),
            has_pcm: true,
            contains_children,
            name_source: "fixture".into(),
        }
    }
    fn parse_test_gains(selection: Value, requested: &[&str], actual: &[&str]) -> Result<Vec<u8>> {
        let requested: Vec<String> = requested.iter().map(|id| (*id).to_owned()).collect();
        let actual: Vec<String> = actual.iter().map(|id| (*id).to_owned()).collect();
        parse_group_gains(&selection, &requested, &actual)
    }
    #[test]
    fn group_gains_parse_defaults_bounds_and_selected_ids_only() {
        assert_eq!(
            parse_test_gains(json!({}), &["a", "b"], &["a", "b"]).unwrap(),
            [100, 100]
        );
        assert_eq!(
            parse_test_gains(json!({"groupGains":{}}), &["a", "b"], &["a", "b"]).unwrap(),
            [100, 100]
        );
        assert_eq!(
            parse_test_gains(
                json!({"groupGains":{"a":0,"b":100}}),
                &["a", "b"],
                &["a", "b"]
            )
            .unwrap(),
            [0, 100]
        );
        assert_eq!(
            parse_test_gains(json!({"groupGains":{"a":50}}), &["a", "b"], &["a", "b"]).unwrap(),
            [50, 100]
        );
        // Output gains follow the effective selected order, not JSON key order.
        assert_eq!(
            parse_test_gains(
                json!({"groupGains":{"a":25,"b":75}}),
                &["b", "a"],
                &["a", "b"]
            )
            .unwrap(),
            [25, 75]
        );
        for bad in [
            json!({"groupGains":null}),
            json!({"groupGains":[]}),
            json!({"groupGains":{"a":-1}}),
            json!({"groupGains":{"a":1.0}}),
            json!({"groupGains":{"a":"50"}}),
            json!({"groupGains":{"a":true}}),
            json!({"groupGains":{"a":101}}),
            json!({"groupGains":{"unknown":50}}),
        ] {
            assert!(
                parse_test_gains(bad.clone(), &["a", "b"], &["a", "b"]).is_err(),
                "accepted malformed selection {bad}"
            );
        }
        // A requested child removed by parent dedup cannot carry a custom gain.
        assert!(
            parse_test_gains(
                json!({"groupGains":{"a":50,"child":50}}),
                &["a", "child", "b"],
                &["a", "b"]
            )
            .is_err()
        );
        assert!(
            parse_test_gains(
                json!({"groupGains":{"unrequested":50}}),
                &["a", "b"],
                &["a", "b", "unrequested"]
            )
            .is_err()
        );
    }
    #[test]
    fn duplicate_group_gain_keys_and_duplicate_group_ids_are_rejected() {
        let valid = r#"{"cmd":"select","mode":"independent","groupIds":["a","b"],"groupGains":{"a":50,"b":100}}"#;
        assert!(serde_json::from_str::<SelectCommandShape>(valid).is_ok());
        let missing = r#"{"cmd":"select","mode":"independent","groupIds":["a","b"]}"#;
        assert!(serde_json::from_str::<SelectCommandShape>(missing).is_ok());
        for duplicate in [
            r#"{"cmd":"select","mode":"independent","groupIds":["a","b"],"groupGains":{"a":50,"a":100}}"#,
            r#"{"cmd":"select","mode":"independent","groupIds":["a","b"],"groupGains":{"a":50},"groupGains":{"b":100}}"#,
            r#"{"cmd":"select","mode":"independent","groupIds":["a"],"groupIds":["a","b"]}"#,
        ] {
            assert!(
                serde_json::from_str::<SelectCommandShape>(duplicate).is_err(),
                "accepted duplicate gain declaration {duplicate}"
            );
        }
        let table =
            GroupTable::new(vec![group("a", None, false), group("b", None, false)]).unwrap();
        let capabilities = super::super::apex_provider_core::Capabilities {
            groups: true,
            independent_pcm: true,
            activity: false,
            source_info: false,
            whole_mix: false,
            realtime_mix: false,
        };
        assert!(
            table
                .select(&capabilities, Mode::Independent, &["a".into(), "a".into()])
                .is_err()
        );
    }
    fn read_request(pipe: &mut std::fs::File) -> Value {
        let mut size = [0; 4];
        pipe.read_exact(&mut size).unwrap();
        let n = u32::from_le_bytes(size) as usize;
        assert!((2..=MAX_JSON).contains(&n));
        let mut data = vec![0; n];
        pipe.read_exact(&mut data).unwrap();
        serde_json::from_slice(&data).unwrap()
    }
    fn respond(pipe: &mut std::fs::File, req: &Value, value: Value) {
        let bytes =
            serde_json::to_vec(&json!({"version":1,"id":req["id"],"ok":true,"result":value}))
                .unwrap();
        // Protocol framing must survive deliberately split size/header.
        let len = (bytes.len() as u32).to_le_bytes();
        pipe.write_all(&len[..2]).unwrap();
        pipe.write_all(&len[2..]).unwrap();
        let mid = bytes.len() / 2;
        pipe.write_all(&bytes[..mid]).unwrap();
        pipe.write_all(&bytes[mid..]).unwrap();
    }
    fn packet(index: u32, tick: u64, seq: u64, l: i16, r: i16) -> Vec<u8> {
        let mut p = Vec::new();
        for x in [0x3150_4141, index, 48000, 2, 480, 1] {
            p.extend(x.to_le_bytes())
        }
        p.extend(tick.to_le_bytes());
        p.extend(seq.to_le_bytes());
        for _ in 0..480 {
            p.extend(l.to_le_bytes());
            p.extend(r.to_le_bytes());
        }
        p
    }
    fn mock_adapter(
        cn: String,
        an: String,
        status_started: Option<std::sync::mpsc::Sender<()>>,
    ) -> thread::JoinHandle<Vec<String>> {
        thread::spawn(move || {
            let mut c = OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!(r"\\.\pipe\{cn}"))
                .unwrap();
            let a = OpenOptions::new()
                .write(true)
                .open(format!(r"\\.\pipe\{an}"))
                .unwrap();
            let mut a = Some(a);
            let mut writer = None;
            let mut methods = vec![];
            loop {
                let req = read_request(&mut c);
                let method = req["method"].as_str().unwrap().to_owned();
                methods.push(method.clone());
                let status = |connected, capturing| json!({"connected":connected,"capturing":capturing,"detail":"synthetic","droppedBlocks":0});
                match method.as_str() {
                    "GetInfo" => respond(
                        &mut c,
                        &req,
                        json!({"id":"bt-mock","name":"BT synthetic provider","protocolVersion":1,"capabilities":{"groups":true,"independentPcm":true,"activity":false,"sourceInfo":false,"wholeMix":false,"realtimeMix":false}}),
                    ),
                    "Connect" => {
                        assert_eq!(req["params"]["processId"], std::process::id());
                        respond(&mut c, &req, status(true, false));
                    }
                    "GetAudioGroups" => respond(
                        &mut c,
                        &req,
                        json!([
                          {"id":"parent","name":"Synthetic left parent","parentId":null,"category":"effects","hasPcm":true,"containsChildren":true},
                          {"id":"child","name":"Contained child","parentId":"parent","category":"effects","hasPcm":true},
                          {"id":"right","name":"Synthetic right","parentId":null,"category":"effects","hasPcm":true}
                        ]),
                    ),
                    "StartCapture" => {
                        assert_eq!(req["params"]["groupIds"], json!(["parent", "right"]));
                        respond(&mut c, &req, status(true, true));
                        let mut pcm = a.take().unwrap();
                        let slow_status = status_started.is_some();
                        writer = Some(thread::spawn(move || {
                            let freq = apex_ring::qpc_frequency().unwrap();
                            for i in 0..30u64 {
                                thread::sleep(Duration::from_millis(10));
                                let tick = apex_ring::qpc_now().unwrap() - freq / 100;
                                for (j, index, l, r) in [(0, 0, 8192i16, 0i16), (1, 2, 0, 16384)] {
                                    let p = packet(index, tick, i * 2 + j, l, r);
                                    if pcm
                                        .write_all(&p[..19])
                                        .and_then(|_| pcm.write_all(&p[19..]))
                                        .is_err()
                                    {
                                        return;
                                    }
                                }
                            }
                            // Keep this channel alive during healthy silence until StopCapture.
                            thread::sleep(Duration::from_millis(if slow_status {
                                1600
                            } else {
                                700
                            }));
                        }));
                    }
                    "GetStatus" => {
                        if let Some(tx) = &status_started {
                            let _ = tx.send(());
                            thread::sleep(Duration::from_millis(1200));
                        }
                        respond(&mut c, &req, status(true, true))
                    }
                    "StopCapture" => respond(&mut c, &req, status(true, false)),
                    "Disconnect" => {
                        respond(&mut c, &req, status(false, false));
                        break;
                    }
                    other => panic!("unexpected mock method {other}"),
                }
            }
            if let Some(w) = writer {
                w.join().unwrap();
            }
            methods
        })
    }
    #[test]
    fn actual_cancel_after_connect_disconnects_without_starting_capture() {
        struct Cleanup(Child);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let owner = Peer::open(std::process::id(), None).unwrap();
        let mut child = Cleanup(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "win::apex_provider_host::tests::synthetic_provider_host_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("BTH_SYNTHETIC_PROVIDER_GAME", owner.identity())
                .env("BTH_SYNTHETIC_PROVIDER_PARENT", owner.identity())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let (tx, rx) = mpsc::channel::<Value>();
        let stdout = child.0.stdout.take().unwrap();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if let Some(i) = line.find('{')
                    && let Ok(v) = serde_json::from_str(&line[i..])
                    && tx.send(v).is_err()
                {
                    break;
                }
            }
        });
        let receive = |expected: &str| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while let Ok(v) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                if v["event"] == expected {
                    return v;
                }
            }
            panic!("missing synthetic host phase {expected}")
        };
        let pipes = receive("pipes");
        let adapter = mock_adapter(
            pipes["control"].as_str().unwrap().to_owned(),
            pipes["audio"].as_str().unwrap().to_owned(),
            None,
        );
        let peer = receive("peer");
        assert_eq!(peer["identity"], owner.identity());
        assert_eq!(peer["image"], owner.image);
        writeln!(
            child.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"cmd":"approve","identity":owner.identity()})
        )
        .unwrap();
        receive("groups");
        drop(child.0.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if child.0.try_wait().unwrap().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "synthetic relay did not stop");
            thread::sleep(Duration::from_millis(5));
        }
        let methods = adapter.join().unwrap();
        assert_eq!(
            methods,
            ["GetInfo", "Connect", "GetAudioGroups", "Disconnect"]
        );
        reader.join().unwrap();
    }

    #[test]
    fn actual_pipe_read_timeout_is_terminal_and_bounded() {
        let sd = Descriptor::current().unwrap();
        let name = format!("BTHaptics-Apex-{}-timeout", nonce().unwrap());
        let pipe = Pipe::server(&name, true, &sd, Arc::new(AtomicBool::new(false))).unwrap();
        let (tx, rx) = mpsc::channel();
        let peer = thread::spawn(move || {
            let _client = OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!(r"\\.\pipe\{name}"))
                .unwrap();
            let _ = rx.recv_timeout(Duration::from_secs(3));
        });
        pipe.connect(Instant::now() + Duration::from_secs(2))
            .unwrap();
        let start = Instant::now();
        assert!(
            pipe.read_exact(&mut [0; 1], start + Duration::from_millis(80))
                .is_err()
        );
        assert!(start.elapsed() < Duration::from_millis(750));
        assert!(pipe.1.load(Ordering::Acquire));
        let _ = tx.send(());
        peer.join().unwrap();
    }

    #[test]
    fn actual_public_dual_pipes_group_mixing_software_only() {
        struct Cleanup(Child);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let owner = Peer::open(std::process::id(), None).unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "win::apex_provider_host::tests::synthetic_provider_host_child",
                "--ignored",
                "--nocapture",
            ])
            .env("BTH_SYNTHETIC_PROVIDER_GAME", owner.identity())
            .env("BTH_SYNTHETIC_PROVIDER_PARENT", owner.identity())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut child = Cleanup(child);
        let stdout = child.0.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if let Some(i) = line.find('{')
                    && let Ok(v) = serde_json::from_str::<Value>(&line[i..])
                    && tx.send(v).is_err()
                {
                    break;
                }
            }
        });
        let receive = |expected: &str| -> Value {
            let deadline = Instant::now() + Duration::from_secs(5);
            while let Ok(v) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                if v["event"] == expected {
                    return v;
                }
                assert_ne!(v["event"], "error", "{v}");
            }
            panic!("missing host event {expected}")
        };
        let pipes = receive("pipes");
        let (status_tx, status_rx) = std::sync::mpsc::channel();
        let adapter = mock_adapter(
            pipes["control"].as_str().unwrap().to_owned(),
            pipes["audio"].as_str().unwrap().to_owned(),
            Some(status_tx),
        );
        let peer = receive("peer");
        assert_eq!(peer["identity"], owner.identity());
        writeln!(
            child.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"cmd":"approve","identity":owner.identity()})
        )
        .unwrap();
        let groups = receive("groups");
        assert_eq!(groups["groups"].as_array().unwrap().len(), 3);
        writeln!(
            child.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"cmd":"select","mode":"independent","groupIds":["parent","child","right"],"groupGains":{"right":50}})
        )
        .unwrap();
        let started = receive("started");
        assert_eq!(started["selectedGroupIds"], json!(["parent", "right"]));
        assert_eq!(started["groupGains"], json!({"parent":100,"right":50}));
        writeln!(child.0.stdin.as_mut().unwrap(), "{}", json!({"cmd":"bind"})).unwrap();
        let identity = started["identity"].as_str().unwrap();
        let (pid, birth) = identity.split_once(':').unwrap();
        let mut ring = apex_ring::ApexRing::open(
            started["mapping"].as_str().unwrap(),
            pid.parse().unwrap(),
            birth.parse().unwrap(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut paired = false;
        while Instant::now() < deadline && !paired {
            for p in ring.poll().unwrap() {
                if (p[0] - (0.25f32 / 2f32.sqrt()).tanh()).abs() < 1e-6
                    && (p[1] - (0.25f32 / 2f32.sqrt()).tanh()).abs() < 1e-6
                {
                    paired = true;
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            paired,
            "actual two selected independent PCM groups must make the documented headroom mix"
        );
        let stats = receive("status");
        assert_eq!(stats["receivedGroups"], 2);
        assert!(stats["validPackets"].as_u64().unwrap() > 0);
        status_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        // The provider has received GetStatus, but its valid reply is still pending.
        writeln!(child.0.stdin.as_mut().unwrap(), "{}", json!({"cmd":"stop"})).unwrap();
        receive("stopped");
        assert!(ring.poll().is_err());
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        let methods = adapter.join().unwrap();
        assert!(methods.contains(&"GetStatus".to_owned()));
        assert!(methods.ends_with(&["StopCapture".to_owned(), "Disconnect".to_owned()]));
        reader.join().unwrap();
    }
}
