// SPDX-License-Identifier: GPL-3.0-only
use crate::Result;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, FILETIME, GetLastError, HANDLE,
            INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Media::{timeBeginPeriod, timeEndPeriod},
        System::{Memory::*, SystemInformation::GetTickCount64, Threading::*},
    },
    core::HSTRING,
};

pub fn ticks() -> u64 {
    unsafe { GetTickCount64() }
}

pub fn current_pid() -> u32 {
    unsafe { GetCurrentProcessId() }
}

pub fn current_birth() -> Result<u64> {
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )?;
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
impl Handle {
    pub fn singleton(name: &str, msg: &str) -> Result<Self> {
        let name = HSTRING::from(name);
        let handle = Self(unsafe { CreateMutexW(None, false, &name)? });
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err(msg.to_owned().into());
        }
        Ok(handle)
    }
    pub fn lock(&self, ms: u32) -> Result<Lock<'_>> {
        match unsafe { WaitForSingleObject(self.0, ms) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Lock(self)),
            WAIT_TIMEOUT => Err("Native feedback lock timeout.".into()),
            _ => Err(io::Error::last_os_error().into()),
        }
    }
    pub fn host(pid: u32, birth: u64) -> Result<Self> {
        let handle = Self(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )?
        });
        let mut created = FILETIME::default();
        unsafe {
            GetProcessTimes(
                handle.0,
                &mut created,
                &mut FILETIME::default(),
                &mut FILETIME::default(),
                &mut FILETIME::default(),
            )?
        };
        let stamp = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        if stamp != birth {
            return Err("BTH_LOOPBACK_PARENT_MISMATCH".into());
        }
        Ok(handle)
    }
    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}
pub struct Lock<'a>(&'a Handle);
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.0.0) };
    }
}

pub struct Mapping<const SIZE: usize> {
    _handle: Handle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}
impl<const SIZE: usize> Drop for Mapping<SIZE> {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}
impl<const SIZE: usize> Mapping<SIZE> {
    fn map(handle: Handle, flags: FILE_MAP) -> Result<Self> {
        let view = unsafe { MapViewOfFile(handle.0, flags, 0, 0, SIZE) };
        if view.Value.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self {
            _handle: handle,
            view,
        })
    }
    pub fn open_read(name: &str) -> Result<Self> {
        let handle =
            Handle(unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, &HSTRING::from(name))? });
        Self::map(handle, FILE_MAP_READ)
    }
}
impl Mapping<128> {
    // This new snapshot ABI uses aligned atomic u32 words throughout. It
    // deliberately does not change the legacy mappings with other contracts.
    pub fn read_atomic_u32(&self, offset: usize) -> u32 {
        use std::sync::atomic::{AtomicU32, Ordering};
        assert!(offset + 4 <= 128 && offset.is_multiple_of(4));
        unsafe { (&*self.view.Value.byte_add(offset).cast::<AtomicU32>()).load(Ordering::SeqCst) }
    }
    pub fn atomic_bytes(&self) -> [u8; 128] {
        let mut bytes = [0u8; 128];
        for (i, chunk) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            chunk.copy_from_slice(&self.read_atomic_u32(i * 4).to_le_bytes());
        }
        bytes
    }
}
impl Mapping<32> {
    pub fn open(name: &str) -> Result<Self> {
        let handle =
            Handle(unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, &HSTRING::from(name))? });
        Self::map(handle, FILE_MAP_READ)
    }
    pub fn read(&self, offset: usize) -> i32 {
        assert!(offset <= 28 && offset.is_multiple_of(4));
        unsafe {
            self.view
                .Value
                .byte_add(offset)
                .cast::<i32>()
                .read_volatile()
        }
    }
}
impl Mapping<1552> {
    pub fn create(name: &str) -> Result<Self> {
        let name = HSTRING::from(name);
        let handle = Handle(unsafe {
            CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, 1552, &name)?
        });
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err("Feedback mapping already exists.".into());
        }
        Self::map(handle, FILE_MAP_WRITE)
    }
    pub fn publish(&mut self, frame: &[u8; 29], request: u64, _lock: &Lock<'_>) {
        unsafe {
            std::ptr::copy_nonoverlapping(
                frame.as_ptr(),
                self.view.Value.cast::<u8>(),
                frame.len(),
            );
            self.view
                .Value
                .byte_add(48)
                .cast::<u64>()
                .write_volatile(request);
        }
    }
    pub fn ack(&self, offset: usize) -> u64 {
        assert!(matches!(offset, 32 | 40));
        unsafe {
            self.view
                .Value
                .byte_add(offset)
                .cast::<u64>()
                .read_volatile()
        }
    }
}

pub fn command(path: impl AsRef<Path>) -> Command {
    let mut cmd = Command::new(path.as_ref());
    cmd.creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    cmd
}
pub fn lines(worker: &mut Child) -> Receiver<String> {
    let out = worker.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(out)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}
pub fn wait(worker: &mut Child, ms: u32) -> Result<Option<ExitStatus>> {
    match unsafe {
        WaitForSingleObject(
            HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(worker)),
            ms,
        )
    } {
        WAIT_OBJECT_0 => Ok(Some(worker.wait()?)),
        WAIT_TIMEOUT => Ok(None),
        _ => Err(io::Error::last_os_error().into()),
    }
}
pub fn terminate(worker: &mut Child, ms: u32) -> bool {
    let _ = worker.kill();
    matches!(wait(worker, ms), Ok(Some(_)))
}

pub fn wait_or_terminate(
    worker: &mut Child,
    timeout: u32,
    kill_timeout: u32,
    name: &str,
) -> Result<ExitStatus> {
    let reason = match wait(worker, timeout) {
        Ok(Some(status)) => return Ok(status),
        Ok(None) => "shutdown timeout".to_owned(),
        Err(e) => format!("wait failed: {e}"),
    };
    let outcome = if terminate(worker, kill_timeout) {
        "terminated"
    } else {
        "termination failed"
    };
    Err(format!("{name} cleanup unconfirmed: {reason}, {outcome}.").into())
}

// Preserve the first failure but always run every cleanup step.
pub fn cleanup<T>(primary: Result<T>, step: Result<()>) -> Result<T> {
    match (primary, step) {
        (Err(error), Err(other)) => {
            let _ = writeln!(io::stderr(), "Bridge cleanup after failure: {other}");
            Err(error)
        }
        (Ok(_), Err(error)) => Err(error),
        (primary, Ok(())) => primary,
    }
}

pub const FRAME: Duration = Duration::from_millis(4);
pub struct Cadence {
    deadline: Instant,
    acquired: bool,
}
impl Cadence {
    pub fn start() -> Self {
        Self {
            acquired: unsafe { timeBeginPeriod(1) == 0 },
            deadline: Instant::now(),
        }
    }
    pub fn next(&mut self, wake_by: Option<Instant>) {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.deadline);
        // Skip every missed slot without emitting a catch-up burst.
        self.deadline += Duration::from_millis((elapsed.as_millis() as u64 / 4 + 1) * 4);
        let target = wake_by.map_or(self.deadline, |deadline| deadline.min(self.deadline));
        thread::sleep(target.saturating_duration_since(Instant::now()));
    }
}
impl Drop for Cadence {
    fn drop(&mut self) {
        if self.acquired {
            unsafe { timeEndPeriod(1) };
        }
    }
}

#[derive(Default)]
pub struct Timing(Vec<Duration>);
impl Timing {
    pub fn add(&mut self, dt: Duration) {
        self.0.push(dt)
    }
    pub fn fields(&mut self, name: &str) -> String {
        self.0.sort_unstable();
        let n = self.0.len();
        let mut text = if n == 0 {
            String::new()
        } else {
            format!("{name}_n={n} ")
        };
        for (field, pct) in [("p50", 50), ("p95", 95), ("p99", 99), ("max", 100)] {
            let value = if n == 0 {
                0.0
            } else {
                self.0[(n * pct).div_ceil(100) - 1].as_secs_f64() * 1e6
            };
            text.push_str(&format!("{name}_{field}_us={value:.0} "));
        }
        self.0.clear();
        text.pop();
        text
    }
}
