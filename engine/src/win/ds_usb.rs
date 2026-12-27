// SPDX-License-Identifier: GPL-3.0-only
//! Single-session USB/IP host. The parent exchanges ASB14 reports over inherited
//! pipes. Driver callbacks must never wait on the parent or leak native logs.
use super::Result;
use std::{
    ffi::CStr,
    io::{self, Read, Write},
    path::Path,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    },
    core::{HSTRING, s},
};

type Report = [u8; 33];
#[repr(C)]
struct Config {
    address: *const i8,
    connection_timeout_ms: u64,
    device_connect_timeout_ms: u64,
    write_flush_ms: u32,
}

type Log = unsafe extern "C" fn(i32, *const i8, usize);
type Feedback = extern "C" fn(usize, *const u8, u32);
type NewServer = unsafe extern "C" fn(&Config, &mut usize, Log) -> u8;
type NewBus = unsafe extern "C" fn(usize, &mut u32) -> u8;
type NewPad = unsafe extern "C" fn(usize, &mut usize, u32, u8, u16, u16, usize) -> u8;
type SendReport = unsafe extern "C" fn(usize, &Report, u32) -> u8;
type Callback = unsafe extern "C" fn(usize, Option<Feedback>, usize) -> u8;
type Close = unsafe extern "C" fn(usize) -> u8;
type CloseBus = unsafe extern "C" fn(usize, u32) -> u8;
struct Api {
    server: NewServer,
    bus: NewBus,
    pad: NewPad,
    send: SendReport,
    callback: Callback,
    remove_pad: Close,
    remove_bus: CloseBus,
    shutdown: Close,
}

fn bind(path: &str) -> Result<Api> {
    if !Path::new(path).is_absolute() {
        return Err("Absolute libVIIPER path required".into());
    }
    // The Go runtime and its callback entry points live until process exit.
    let module = unsafe {
        LoadLibraryExW(
            &HSTRING::from(path),
            None,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )?
    };
    macro_rules! resolve {
        ($name:literal, $ty:ty) => {{
            let Some(ptr) = (unsafe { GetProcAddress(module, s!($name)) }) else {
                return Err(concat!("Missing VIIPER export ", $name).into());
            };
            unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(ptr) }
        }};
    }
    let version = resolve!("GetVIIPERASBPatchVersion", extern "C" fn() -> u32)();
    if version != 14 {
        return Err(format!("ASB ABI 14 required, found {version}.").into());
    }
    Ok(Api {
        server: resolve!("NewUSBServerBTHLoopbackV1", NewServer),
        bus: resolve!("CreateUSBBus", NewBus),
        pad: resolve!("CreateDualSenseDevice", NewPad),
        send: resolve!("SetDualSenseASBInputState", SendReport),
        callback: resolve!("SetDualSenseASBRawOutputCallback", Callback),
        remove_pad: resolve!("RemoveDualSenseDevice", Close),
        remove_bus: resolve!("RemoveUSBBus", CloseBus),
        shutdown: resolve!("CloseUSBServer", Close),
    })
}

struct Session {
    api: Api,
    server: usize,
    bus: u32,
    pad: usize,
    generation: usize,
}

impl Session {
    fn start(&mut self, attach: u8) -> u8 {
        let api = &self.api;
        self.generation += 1;
        ISSUE.store(0, Ordering::Relaxed);
        ACTIVE.store(self.generation, Ordering::Release);
        let config = Config {
            address: c"127.0.0.1:0".as_ptr(),
            connection_timeout_ms: 30000,
            device_connect_timeout_ms: 5000,
            write_flush_ms: 1,
        };
        unsafe {
            if (api.server)(&config, &mut self.server, on_log) == 0 || self.server == 0 {
                return 1;
            }
            if (api.bus)(self.server, &mut self.bus) == 0 || self.bus == 0 {
                return 2;
            }
            if (api.pad)(self.server, &mut self.pad, self.bus, attach, 0, 0, 0) == 0
                || self.pad == 0
            {
                return if self.pad == 0 { 3 } else { 4 };
            }
            if (api.callback)(self.pad, Some(on_feedback), self.generation) == 0 {
                return 5;
            }
        }
        0
    }
    fn send(&self, report: &Report) -> Result<()> {
        if unsafe { (self.api.send)(self.pad, report, 33) } == 0 {
            return Err("VIIPER rejected DualSense input".into());
        }
        Ok(())
    }
    fn stop(&mut self) -> bool {
        ACTIVE.store(0, Ordering::Release);
        let api = &self.api;
        let mut ok = true;
        unsafe {
            if self.pad != 0 {
                ok &= (api.callback)(self.pad, None, 0) != 0;
                ok &= (api.remove_pad)(std::mem::take(&mut self.pad)) != 0;
            }
            if self.bus != 0 && self.server != 0 {
                ok &= (api.remove_bus)(self.server, std::mem::take(&mut self.bus)) != 0;
            }
            if self.server != 0 {
                ok &= (api.shutdown)(std::mem::take(&mut self.server)) != 0;
            }
        }
        ok
    }
}

// Codes are ordered by diagnostic specificity. Only a code crosses the pipe.
const MISSING_CLIENT: u8 = 4;
const DENIED: u8 = 6;
fn classify(message: &str) -> u8 {
    let s = message.to_ascii_lowercase();
    let any = |terms: &[&str]| terms.iter().any(|term| s.contains(term));
    if any(&[
        "access is denied",
        "permission denied",
        "拒绝访问",
        "elevation",
        "需要提升",
    ]) {
        DENIED
    } else if any(&[
        "used by another process",
        "sharing violation",
        "device is busy",
        "另一个程序",
        "设备忙",
    ]) {
        5
    } else if s.contains("usbip.exe was not found") {
        MISSING_CLIENT
    } else if any(&["discovery:", "failed to open usbip-win2"]) {
        3
    } else if any(&[
        "connection refused",
        "timed out",
        "超时",
        "actively refused",
    ]) {
        2
    } else if any(&["deviceiocontrol", "invalid usb port"]) {
        1
    } else {
        0
    }
}
static ISSUE: AtomicU8 = AtomicU8::new(0);
const MAX_LOG_BYTES: usize = 4096;

// SAFETY: NewUSBServerBTHLoopbackV1 borrows a C.CString allocation for this
// call only. Its byte count includes the terminator, unlike the ASB14 logger.
unsafe extern "C" fn on_log(level: i32, message: *const i8, size: usize) {
    if level < 4 || message.is_null() || !(1..=MAX_LOG_BYTES).contains(&size) {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(message.cast::<u8>(), size) };
    if let Some(issue) = log_issue(bytes) {
        ISSUE.fetch_max(issue, Ordering::Relaxed);
    }
}

fn log_issue(bytes: &[u8]) -> Option<u8> {
    let message = CStr::from_bytes_until_nul(bytes).ok()?;
    Some(classify(&message.to_string_lossy()))
}

struct Packet {
    generation: usize,
    time: Instant,
    len: u8,
    data: [u8; 128],
}
// Trigger effects latch. Never let an audio burst evict a one-shot change or
// release. Keep the latest update per side outside the lossy PCM queue. This
// lock protects two small copies only, never the pipe or a driver call.
const QUEUE: usize = 31; // reserve the 32nd response for the two trigger blocks
const SIDES: [(u8, usize); 2] = [(4, 8), (8, 19)];
#[derive(Default)]
struct Triggers {
    slots: [Option<(usize, Instant, [u8; 11])>; 2],
    // The latest lightbar command is latched by generation so a callback
    // flood cannot drop a single color change from the lossy PCM queue.
    light: Option<(usize, u8, [u8; 3])>,
    overwritten: u64,
}
static TRIGGERS: Mutex<Triggers> = Mutex::new(Triggers {
    slots: [None; 2],
    light: None,
    overwritten: 0,
});

impl Triggers {
    fn capture(&mut self, packet: &mut Packet) {
        for (slot, (bit, offset)) in self.slots.iter_mut().zip(SIDES) {
            if packet.data[3] & bit != 0 {
                let mut block = [0; 11];
                block.copy_from_slice(&packet.data[offset..offset + 11]);
                if slot.is_some() {
                    self.overwritten += 1;
                }
                *slot = Some((packet.generation, packet.time, block));
                packet.data[3] &= !bit;
            }
        }
        let flags = packet.data[4] & 0x0c;
        if flags != 0 {
            if self.light.is_some_and(|(owner, old, rgb)| {
                owner != packet.generation || old != flags || rgb != packet.data[30..33]
            }) {
                self.overwritten += 1;
            }
            self.light = Some((
                packet.generation,
                flags,
                [packet.data[30], packet.data[31], packet.data[32]],
            ));
            packet.data[4] &= !0x0c;
        }
    }

    fn take(&mut self, generation: usize, now: Instant) -> Option<[u8; 33]> {
        let mut frame = [0; 33];
        frame[..3].copy_from_slice(&[1, 30, 0]);
        for (slot, (bit, offset)) in self.slots.iter_mut().zip(SIDES) {
            if let Some((owner, time, block)) = slot.take()
                && generation == owner
            {
                frame[3] |= bit;
                // Explicitly release a previous effect instead of playing stale input.
                if now.saturating_duration_since(time) < Duration::from_millis(120) {
                    frame[offset..offset + 11].copy_from_slice(&block);
                }
            }
        }
        if let Some((owner, flags, rgb)) = self.light.take()
            && generation == owner
        {
            frame[4] |= flags;
            frame[30..33].copy_from_slice(&rgb);
        }
        (frame[3] != 0 || frame[4] & 0x0c != 0).then_some(frame)
    }
}

static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static OUTPUT: OnceLock<SyncSender<Packet>> = OnceLock::new();
fn enqueue(tx: &SyncSender<Packet>, packet: Packet) {
    if tx.try_send(packet).is_err() {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}
extern "C" fn on_feedback(generation: usize, data: *const u8, len: u32) {
    if data.is_null()
        || !(3..=128).contains(&len)
        || generation == 0
        || generation != ACTIVE.load(Ordering::Acquire)
    {
        return;
    }
    if let Some(tx) = OUTPUT.get() {
        let mut packet = Packet {
            generation,
            time: Instant::now(),
            len: len as u8,
            data: [0; 128],
        };
        unsafe { std::ptr::copy_nonoverlapping(data, packet.data.as_mut_ptr(), len as usize) };
        if len == 33
            && packet.data[..3] == [1, 30, 0]
            && (packet.data[3] & 12 != 0 || packet.data[4] & 12 != 0)
        {
            let Ok(mut latest) = TRIGGERS.lock() else {
                return;
            };
            if generation != ACTIVE.load(Ordering::Acquire) {
                return;
            }
            latest.capture(&mut packet);
        }
        enqueue(tx, packet);
    }
}

fn retryable(code: u8, issue: u8, elapsed: Duration) -> bool {
    code == 3 && !matches!(issue, DENIED | MISSING_CLIENT) && elapsed < Duration::from_secs(6)
}

fn exchange(
    session: &Session,
    rx: &Receiver<Packet>,
    input: &mut impl Read,
    out: &mut impl Write,
) -> Result<()> {
    let mut neutral = [0; 33];
    neutral[..4].fill(128);
    neutral[32] = 0xc0;
    session.send(&neutral)?;
    let result = (|| -> Result<()> {
        out.write_all(&[0])?; // ready
        out.flush()?;
        let mut frame = [0; 33];
        while input.read(&mut frame[..1])? != 0 {
            input.read_exact(&mut frame[1..])?;
            session.send(&frame)?;
            // One acknowledgment per input. Bound work even under callback floods.
            for packet in rx.try_iter().take(QUEUE) {
                if packet.generation == session.generation
                    && packet.time.elapsed() < Duration::from_millis(40)
                {
                    out.write_all(&[packet.len])?;
                    out.write_all(&packet.data[..packet.len as usize])?;
                }
            }
            let update = TRIGGERS
                .lock()
                .map_err(|_| "Trigger buffer unavailable")?
                .take(session.generation, Instant::now());
            if let Some(frame) = update {
                out.write_all(&[33])?;
                out.write_all(&frame)?;
            }
            out.write_all(&[0])?;
            out.flush()?;
        }
        Ok(())
    })();
    session.send(&neutral)?;
    result
}

pub(super) fn run(path: &str, mode: &str) -> Result<()> {
    let api = bind(path)?;
    let attach = match mode {
        "--probe" => {
            println!("libVIIPER ASB ABI 14; no USB device created");
            return Ok(());
        }
        "--attach" => true,
        "--loopback" => false,
        _ => return Err("Invalid DS mode".into()),
    };
    let (tx, rx) = sync_channel(QUEUE);
    OUTPUT.set(tx).map_err(|_| "Duplicate USB session")?;
    let mut session = Session {
        api,
        server: 0,
        bus: 0,
        pad: 0,
        generation: 0,
    };
    let mut input = io::stdin().lock();
    let mut out = io::BufWriter::new(io::stdout().lock());
    serve(&mut session, attach, &rx, &mut input, &mut out)
}

fn serve(
    session: &mut Session,
    attach: bool,
    rx: &Receiver<Packet>,
    input: &mut impl Read,
    out: &mut impl Write,
) -> Result<()> {
    for attempt in 0..2 {
        let start = Instant::now();
        let code = session.start(u8::from(attach));
        let issue = ISSUE.load(Ordering::Relaxed);
        let result = if code == 0 {
            exchange(session, rx, input, out)
        } else {
            Ok(())
        };
        // Close even partially created buses before allowing a retry.
        if !session.stop() {
            return Err("VIIPER did not confirm USB cleanup".into());
        }
        if code == 0 {
            return result;
        }
        if !attach || attempt != 0 || !retryable(code, issue, start.elapsed()) {
            out.write_all(&[code, issue])?;
            out.flush()?;
            return Err("VIIPER startup failed".into());
        }
        out.write_all(&[6])?;
        out.flush()?;
        let mut confirm = [0];
        if input.read(&mut confirm)? == 0 || confirm != [1] {
            return Ok(());
        }
    }
    Err("USB retry limit".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trigger_updates_are_independent_and_cannot_replay_across_sessions() {
        let now = Instant::now();
        let mut pending = Triggers::default();
        let mut p = Packet {
            generation: 1,
            time: now,
            len: 33,
            data: [0; 128],
        };
        p.data[3] = 13;
        p.data[8] = 0x27;
        p.data[19] = 0x21;
        pending.capture(&mut p);
        assert_eq!(p.data[3], 1);
        p.data[3] = 4;
        p.data[8] = 5;
        pending.capture(&mut p);
        let f = pending.take(1, now).unwrap();
        assert_eq!((f[3], f[8], f[19]), (12, 5, 0x21));
        assert!(pending.take(1, now).is_none());
        p.data[3] = 8;
        pending.capture(&mut p);
        assert_eq!(
            pending.take(1, now + Duration::from_millis(120)).unwrap()[19],
            0
        );
        p.data[3] = 8;
        pending.capture(&mut p);
        assert!(pending.take(2, now).is_none());
    }
    #[test]
    fn lightbar_is_latched_merged_and_not_replayed_across_generations() {
        let now = Instant::now();
        let mut pending = Triggers::default();
        let mut p = Packet {
            generation: 1,
            time: now,
            len: 33,
            data: [0; 128],
        };
        p.data[..4].copy_from_slice(&[1, 30, 0, 0]);
        p.data[4] = 0x04;
        p.data[30..33].copy_from_slice(&[12, 34, 56]);
        pending.capture(&mut p);
        assert_eq!(p.data[4] & 0x0c, 0);
        p.data[3] = 0x08;
        p.data[19] = 0x21;
        pending.capture(&mut p);
        let frame = pending.take(1, now).unwrap();
        assert_eq!(
            (frame[3], frame[4], frame[30], frame[31], frame[32]),
            (8, 0x04, 12, 34, 56)
        );
        assert!(pending.take(1, now).is_none());

        // A color change while the previous one is still pending counts as an
        // overwrite, and a different generation never receives the old latch.
        p.data[3] = 0;
        p.data[4] = 0x04;
        p.data[30..33].copy_from_slice(&[1, 2, 3]);
        pending.capture(&mut p);
        p.data[30..33].copy_from_slice(&[0, 0, 0]);
        p.data[4] = 0x04;
        pending.capture(&mut p);
        assert_eq!(pending.overwritten, 1);
        assert!(pending.take(2, now).is_none());
        assert!(pending.take(1, now).is_none());
        p.data[4] = 0x08;
        pending.capture(&mut p);
        let released = pending.take(1, now).unwrap();
        assert_eq!(released[4], 0x08);
        assert_eq!(&released[30..33], &[0, 0, 0]);

        let before = DROPPED.load(Ordering::Relaxed);
        let (tx, _rx) = sync_channel(1);
        for _ in 0..2 {
            enqueue(
                &tx,
                Packet {
                    generation: 1,
                    time: now,
                    len: 3,
                    data: [0; 128],
                },
            );
        }
        assert!(DROPPED.load(Ordering::Relaxed) > before);
    }

    #[test]
    fn log_callback_checks_length_and_requires_a_terminator() {
        assert_eq!(log_issue(b"permission denied"), None);
        assert_eq!(log_issue(b"timed out\0permission denied\0"), Some(2));
        assert_eq!(log_issue("拒绝访问\0".as_bytes()), Some(DENIED));
        let mut boundary = [b'x'; MAX_LOG_BYTES];
        boundary[MAX_LOG_BYTES - 1] = 0;
        assert_eq!(log_issue(&boundary), Some(0));
        // Invalid inputs must be rejected before dereferencing anything.
        unsafe {
            on_log(4, std::ptr::null(), 1);
            on_log(4, std::ptr::dangling(), 0);
            on_log(4, std::ptr::dangling(), MAX_LOG_BYTES + 1);
        }
    }

    #[test]
    fn abi_and_attach_errors() {
        assert_eq!(size_of::<Config>(), 32);
        assert_eq!(
            classify("DeviceIoControl failed: Access is denied."),
            DENIED
        );
        assert_eq!(classify("USB/IP 设备忙"), 5);
        assert_eq!(classify("discovery: no controller"), 3);
        assert_eq!(classify("usbip.exe was not found in PATH"), MISSING_CLIENT);
        assert!(!retryable(3, DENIED, Duration::ZERO));
        assert!(!retryable(3, MISSING_CLIENT, Duration::ZERO));
        assert!(!retryable(4, 0, Duration::ZERO));
        assert!(!retryable(3, 2, Duration::from_secs(6)));
        assert!(retryable(3, 2, Duration::ZERO));
    }

    #[test]
    fn retry_only_after_cleanup_and_parent_confirmation() {
        use std::sync::atomic::AtomicBool;
        static OPEN: AtomicBool = AtomicBool::new(false);
        static CLEAN: AtomicBool = AtomicBool::new(true);
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn server(config: &Config, handle: &mut usize, _: Log) -> u8 {
            CALLS.fetch_add(1, Ordering::Relaxed);
            if OPEN.swap(true, Ordering::Relaxed)
                || unsafe { CStr::from_ptr(config.address) } != c"127.0.0.1:0"
            {
                return 0;
            }
            *handle = 1;
            1
        }
        unsafe extern "C" fn bus(_: usize, handle: &mut u32) -> u8 {
            *handle = 1;
            1
        }
        unsafe extern "C" fn pad(
            _: usize,
            _: &mut usize,
            _: u32,
            _: u8,
            _: u16,
            _: u16,
            _: usize,
        ) -> u8 {
            0
        }
        unsafe extern "C" fn send(_: usize, _: &Report, _: u32) -> u8 {
            0
        }
        unsafe extern "C" fn callback(_: usize, _: Option<Feedback>, _: usize) -> u8 {
            0
        }
        unsafe extern "C" fn remove_bus(_: usize, _: u32) -> u8 {
            1
        }
        unsafe extern "C" fn close(_: usize) -> u8 {
            OPEN.store(false, Ordering::Relaxed);
            u8::from(CLEAN.load(Ordering::Relaxed))
        }
        let api = Api {
            server,
            bus,
            pad,
            send,
            callback,
            remove_pad: close,
            remove_bus,
            shutdown: close,
        };
        let mut session = Session {
            api,
            server: 0,
            bus: 0,
            pad: 0,
            generation: 0,
        };
        let (_, rx) = sync_channel(1);
        let mut out = Vec::new();
        assert!(serve(&mut session, true, &rx, &mut &[1][..], &mut out).is_err());
        assert_eq!(out, [6, 3, 0]);
        assert_eq!(CALLS.swap(0, Ordering::Relaxed), 2);
        assert!(!OPEN.load(Ordering::Relaxed));
        out.clear();
        assert!(serve(&mut session, true, &rx, &mut io::empty(), &mut out).is_ok());
        assert_eq!(out, [6]);
        assert_eq!(CALLS.swap(0, Ordering::Relaxed), 1);
        CLEAN.store(false, Ordering::Relaxed);
        out.clear();
        assert!(serve(&mut session, true, &rx, &mut &[1][..], &mut out).is_err());
        assert!(out.is_empty());
        assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    }
}
