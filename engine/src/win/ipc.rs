// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::io;
#[cfg(feature = "receiver-runtime")]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use windows::Win32::{
    Foundation::{
        CloseHandle, FILETIME, HANDLE, WAIT_ABANDONED, WAIT_ABANDONED_0, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    System::{
        Memory::{
            FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            OpenFileMappingW, UnmapViewOfFile,
        },
        Threading::{
            GetProcessTimes, MUTEX_MODIFY_STATE, OpenEventW, OpenMutexW, OpenProcess,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, ReleaseMutex,
            SYNCHRONIZATION_SYNCHRONIZE, WaitForMultipleObjects, WaitForSingleObject,
        },
    },
};
use windows::core::PCWSTR;

use crate::protocol::{SETTINGS_SIZE, Settings};

use super::Result;

// The host persists profile changes to disk while holding the settings mutex.
// Startup waits through a slow write instead of failing the worker like a poll read.
pub const STARTUP_SETTINGS_TIMEOUT_MS: u32 = 1000;

pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // The owner closes each handle exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct View(MEMORY_MAPPED_VIEW_ADDRESS);

impl Drop for View {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.0) };
    }
}

struct MutexGuard(HANDLE);

impl Drop for MutexGuard {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.0) };
    }
}

/// Two local readers of the same named host settings share any observed
/// abandonment. Consuming WAIT_ABANDONED in the PCM thread must not leave
/// the output owner unaware that the prior complete-writer proof was lost.
#[cfg(feature = "receiver-runtime")]
#[derive(Clone, Default)]
pub(super) struct ReceiverSettingsLatch(Arc<AtomicBool>);

pub struct Session {
    view: View,
    stop: Handle,
    parent: Handle,
    lock: Handle,
    previous: Option<([u8; SETTINGS_SIZE], Settings)>,
    writable: bool,
    #[cfg(feature = "receiver-runtime")]
    receiver_latch: Option<ReceiverSettingsLatch>,
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn writable_u64_offset(offset: usize) -> bool {
    offset
        .checked_add(8)
        .is_some_and(|end| end <= SETTINGS_SIZE)
}

impl Session {
    pub fn open(name: &str, parent: u32) -> Result<Self> {
        Self::open_with_access(name, parent, false, false)
    }

    pub fn open_for_feedback(name: &str, parent: u32) -> Result<Self> {
        Self::open_with_access(name, parent, true, false)
    }

    pub fn open_for_direct(name: &str, parent: u32, parent_birth: u64) -> Result<Self> {
        let session = Self::open_with_access(name, parent, false, true)?;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            GetProcessTimes(
                session.parent.0,
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )?;
        }
        let actual = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        if actual != parent_birth {
            return Err("PARENT_BIRTH_MISMATCH".into());
        }
        Ok(session)
    }

    fn open_with_access(
        name: &str,
        parent: u32,
        writable: bool,
        parent_query: bool,
    ) -> Result<Self> {
        let map_name = wide(name);
        let lock_name = wide(&format!("{name}_lock"));
        let stop_name = wide(&format!("{name}_stop"));
        // Audio and rhythm workers open the mapping read-only. The feedback worker
        // opts into a writable view for its acknowledgements; sync handles stay without write access.
        unsafe {
            let lock = Handle(OpenMutexW(
                SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
                false,
                PCWSTR(lock_name.as_ptr()),
            )?);
            let stop = Handle(OpenEventW(
                SYNCHRONIZATION_SYNCHRONIZE,
                false,
                PCWSTR(stop_name.as_ptr()),
            )?);
            let access = if parent_query {
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION
            } else {
                PROCESS_SYNCHRONIZE
            };
            let parent = Handle(OpenProcess(access, false, parent)?);
            let mapping = Handle(OpenFileMappingW(
                if writable {
                    FILE_MAP_WRITE.0
                } else {
                    FILE_MAP_READ.0
                },
                false,
                PCWSTR(map_name.as_ptr()),
            )?);
            let view = MapViewOfFile(
                mapping.0,
                if writable {
                    FILE_MAP_WRITE
                } else {
                    FILE_MAP_READ
                },
                0,
                0,
                SETTINGS_SIZE,
            );
            if view.Value.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            Ok(Self {
                view: View(view),
                stop,
                parent,
                lock,
                previous: None,
                writable,
                #[cfg(feature = "receiver-runtime")]
                receiver_latch: None,
            })
        }
    }

    // A bounded wait protects the stop path even if the UI holds the settings mutex.
    pub fn settings(&mut self, timeout_ms: u32) -> Result<Settings> {
        let bytes = self.read_locked::<SETTINGS_SIZE>(timeout_ms)?;
        resolve_settings(&mut self.previous, bytes)
    }

    /// A final nonzero-output permit must observe complete current settings,
    /// not a cached snapshot while the host still holds the settings lock.
    pub(super) fn fresh_settings(&mut self) -> Result<Option<Settings>> {
        self.fresh_settings_inner(false)
    }

    /// Lab receiver can briefly hold zero across a busy settings mutex,
    /// but an abandoned writer means unknown/incomplete settings and is
    /// terminal. Keep the existing wired/other readers' behavior unchanged.
    #[cfg(feature = "receiver-runtime")]
    pub(super) fn bind_receiver_settings(&mut self, latch: ReceiverSettingsLatch) {
        self.receiver_latch = Some(latch);
    }

    #[cfg(feature = "receiver-runtime")]
    fn check_receiver_latch(&self) -> Result<()> {
        let latch = self
            .receiver_latch
            .as_ref()
            .ok_or("receiver settings latch unavailable")?;
        if latch.0.load(Ordering::Acquire) {
            return Err("FLYDIGI_RECEIVER_SETTINGS_ABANDONED".into());
        }
        Ok(())
    }

    #[cfg(feature = "receiver-runtime")]
    fn mark_receiver_abandoned(&self) {
        if let Some(latch) = &self.receiver_latch {
            latch.0.store(true, Ordering::Release);
        }
    }

    #[cfg(feature = "receiver-runtime")]
    pub(super) fn fresh_receiver_settings(&mut self) -> Result<Option<Settings>> {
        self.check_receiver_latch()?;
        let value = self.fresh_settings_inner(true)?;
        self.check_receiver_latch()?;
        Ok(value)
    }

    /// The PCM thread can decode a frame under a previous complete settings
    /// snapshot on ordinary lock contention, but may not consume an abandoned
    /// mutex unnoticed by the independent output owner. Only that owner can
    /// authorize actual motor writes under a freshly read snapshot.
    #[cfg(feature = "receiver-runtime")]
    pub(super) fn receiver_capture_settings(&mut self) -> Result<Settings> {
        match self.fresh_receiver_settings()? {
            Some(settings) => Ok(settings),
            None => resolve_settings(&mut self.previous, None),
        }
    }

    fn fresh_settings_inner(&mut self, reject_abandoned: bool) -> Result<Option<Settings>> {
        match unsafe { WaitForSingleObject(self.lock.0, 0) } {
            WAIT_OBJECT_0 => {
                let _guard = MutexGuard(self.lock.0);
                let bytes = unsafe {
                    self.view
                        .0
                        .Value
                        .cast::<[u8; SETTINGS_SIZE]>()
                        .read_unaligned()
                };
                resolve_settings(&mut self.previous, Some(bytes)).map(Some)
            }
            WAIT_ABANDONED => {
                let _guard = MutexGuard(self.lock.0);
                if reject_abandoned {
                    #[cfg(feature = "receiver-runtime")]
                    self.mark_receiver_abandoned();
                    Err("FLYDIGI_RECEIVER_SETTINGS_ABANDONED".into())
                } else {
                    Ok(None)
                }
            }
            WAIT_TIMEOUT => Ok(None),
            _ => Err(io::Error::last_os_error().into()),
        }
    }

    // Stop and parent exit are first in the wait set so shutdown wins over a
    // concurrent settings write. WAIT_TIMEOUT keeps settings()' cache-or-error
    // fallback, and the wait is bounded by STARTUP_SETTINGS_TIMEOUT_MS.
    // Returns Ok(None) when stop or parent exit should end the worker.
    pub fn startup_settings(&mut self) -> Result<Option<Settings>> {
        self.startup_settings_inner(false)
    }

    #[cfg(feature = "receiver-runtime")]
    pub(super) fn receiver_startup_settings(&mut self) -> Result<Option<Settings>> {
        self.check_receiver_latch()?;
        let value = self.startup_settings_inner(true)?;
        self.check_receiver_latch()?;
        Ok(value)
    }

    fn startup_settings_inner(&mut self, reject_abandoned: bool) -> Result<Option<Settings>> {
        let handles = [self.stop.0, self.parent.0, self.lock.0];
        let result =
            unsafe { WaitForMultipleObjects(&handles, false, STARTUP_SETTINGS_TIMEOUT_MS) };
        if result == WAIT_TIMEOUT {
            return resolve_settings(&mut self.previous, None).map(Some);
        }
        if result.0 == WAIT_OBJECT_0.0 + 2 || result.0 == WAIT_ABANDONED_0.0 + 2 {
            let _guard = MutexGuard(self.lock.0);
            if reject_abandoned && result.0 == WAIT_ABANDONED_0.0 + 2 {
                #[cfg(feature = "receiver-runtime")]
                self.mark_receiver_abandoned();
                return Err("FLYDIGI_RECEIVER_SETTINGS_ABANDONED".into());
            }
            let bytes = unsafe {
                self.view
                    .0
                    .Value
                    .cast::<[u8; SETTINGS_SIZE]>()
                    .read_unaligned()
            };
            return resolve_settings(&mut self.previous, Some(bytes)).map(Some);
        }
        if result.0 == WAIT_OBJECT_0.0 || result.0 == WAIT_OBJECT_0.0 + 1 {
            return Ok(None);
        }
        Err(io::Error::last_os_error().into())
    }

    pub(super) fn read_locked<const N: usize>(&self, timeout_ms: u32) -> Result<Option<[u8; N]>> {
        assert!(N <= SETTINGS_SIZE);
        match unsafe { WaitForSingleObject(self.lock.0, timeout_ms) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => {
                let _guard = MutexGuard(self.lock.0);
                Ok(Some(unsafe {
                    self.view.0.Value.cast::<[u8; N]>().read_unaligned()
                }))
            }
            WAIT_TIMEOUT => Ok(None),
            _ => Err(io::Error::last_os_error().into()),
        }
    }

    pub(super) fn write_u64(&self, offset: usize, value: u64) -> Result<()> {
        if !self.writable || !writable_u64_offset(offset) {
            return Err("Invalid writable feedback session".into());
        }
        unsafe {
            self.view
                .0
                .Value
                .cast::<u8>()
                .add(offset)
                .cast::<u64>()
                .write_unaligned(value);
        }
        Ok(())
    }

    /// Distinguish a real host STOP event from the parent-death condition
    /// collapsed by wait_for_stop. Nonblocking and used only after cleanup.
    #[cfg(feature = "receiver-runtime")]
    pub(super) fn explicit_stop_parent_alive(&self) -> bool {
        unsafe {
            WaitForSingleObject(self.stop.0, 0) == WAIT_OBJECT_0
                && WaitForSingleObject(self.parent.0, 0) == WAIT_TIMEOUT
        }
    }

    pub fn wait_for_stop(&self, timeout_ms: u32) -> Result<bool> {
        self.wait_for_audio_or_stop(None, timeout_ms)
    }

    // Stop and parent exit always have priority over a simultaneous audio event.
    // The timeout also ticks release envelopes when playback pauses.
    pub fn wait_for_audio_or_stop(&self, ready: Option<&Handle>, timeout_ms: u32) -> Result<bool> {
        let handles = [
            self.stop.0,
            self.parent.0,
            ready.map_or(HANDLE::default(), |h| h.0),
        ];
        let count = if ready.is_some() { 3 } else { 2 };
        let result = unsafe { WaitForMultipleObjects(&handles[..count], false, timeout_ms) };
        match result {
            WAIT_TIMEOUT => Ok(false),
            _ if result.0 <= WAIT_OBJECT_0.0 + 1 => Ok(true),
            _ if ready.is_some() && result.0 == WAIT_OBJECT_0.0 + 2 => Ok(false),
            _ => Err(io::Error::last_os_error().into()),
        }
    }
}

// A timed-out read returns the last decoded snapshot; before the first successful
// read there is nothing safe to fall back to, so the caller gets a TimedOut error.
fn resolve_settings(
    previous: &mut Option<([u8; SETTINGS_SIZE], Settings)>,
    bytes: Option<[u8; SETTINGS_SIZE]>,
) -> Result<Settings> {
    match bytes {
        Some(bytes) => {
            if let Some((last, settings)) = *previous
                && last == bytes
            {
                return Ok(settings);
            }
            let settings = Settings::decode(&bytes);
            *previous = Some((bytes, settings));
            Ok(settings)
        }
        None => (*previous).map(|(_, settings)| settings).ok_or_else(|| {
            io::Error::new(io::ErrorKind::TimedOut, "Audio settings mutex timed out").into()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    };
    use std::{thread, time::Duration};
    use windows::Win32::System::{
        Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE},
        Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent},
    };

    fn unique_name() -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        format!(
            "KP70Studio_test_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }

    struct HostObjects {
        lock: Handle,
        stop: Handle,
        mapping: Handle,
    }

    // Mirrors the host: a named mutex, stop event and settings mapping, with a
    // separate release event so the holder stays in control of the lock.
    fn create_host_objects(name: &str, bytes: &[u8; SETTINGS_SIZE]) -> HostObjects {
        let lock_name = wide(&format!("{name}_lock"));
        let stop_name = wide(&format!("{name}_stop"));
        let map_name = wide(name);
        let objects = unsafe {
            HostObjects {
                lock: Handle(CreateMutexW(None, false, PCWSTR(lock_name.as_ptr())).unwrap()),
                stop: Handle(CreateEventW(None, true, false, PCWSTR(stop_name.as_ptr())).unwrap()),
                mapping: Handle(
                    CreateFileMappingW(
                        HANDLE::default(),
                        None,
                        PAGE_READWRITE,
                        0,
                        SETTINGS_SIZE as u32,
                        PCWSTR(map_name.as_ptr()),
                    )
                    .unwrap(),
                ),
            }
        };
        unsafe {
            let view = View(MapViewOfFile(
                objects.mapping.0,
                FILE_MAP_WRITE,
                0,
                0,
                SETTINGS_SIZE,
            ));
            assert!(!view.0.Value.is_null());
            view.0
                .Value
                .cast::<[u8; SETTINGS_SIZE]>()
                .write_unaligned(*bytes);
        }
        objects
    }

    fn hold_lock(lock: &Handle) -> (mpsc::Sender<()>, mpsc::Receiver<()>, thread::JoinHandle<()>) {
        let (acquired_tx, acquired_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let lock = lock.0.0 as usize;
        let host = thread::spawn(move || {
            let lock = HANDLE(lock as *mut _);
            assert_eq!(
                unsafe { WaitForSingleObject(lock, INFINITE) },
                WAIT_OBJECT_0
            );
            acquired_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            unsafe { ReleaseMutex(lock).unwrap() };
        });
        (release_tx, acquired_rx, host)
    }

    #[test]
    fn direct_parent_birth_uses_real_query_access_and_rejects_wrong_birth() {
        let name = unique_name();
        let objects = create_host_objects(&name, &[0; SETTINGS_SIZE]);
        let mut times = [FILETIME::default(); 4];
        // Separate output variables avoid overlapping mutable borrows.
        let [creation, exit, kernel, user] = &mut times;
        unsafe {
            GetProcessTimes(
                windows::Win32::System::Threading::GetCurrentProcess(),
                creation,
                exit,
                kernel,
                user,
            )
            .unwrap();
        }
        let birth = (u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime);
        assert!(Session::open_for_direct(&name, std::process::id(), birth).is_ok());
        assert!(Session::open_for_direct(&name, std::process::id(), birth ^ 1).is_err());
        drop(objects);
    }

    #[cfg(feature = "receiver-runtime")]
    #[test]
    fn receiver_explicit_stop_requires_real_event_and_live_parent() {
        let name = unique_name();
        let objects = create_host_objects(&name, &[0; SETTINGS_SIZE]);
        let owner = Session::open(&name, std::process::id()).unwrap();
        assert!(!owner.explicit_stop_parent_alive());
        assert!(!owner.wait_for_stop(0).unwrap());
        unsafe { windows::Win32::System::Threading::SetEvent(objects.stop.0).unwrap() };
        assert!(owner.wait_for_stop(0).unwrap());
        assert!(owner.explicit_stop_parent_alive());
    }

    #[test]
    fn writable_u64_offsets_are_bounded() {
        assert!(writable_u64_offset(0));
        assert!(writable_u64_offset(SETTINGS_SIZE - 8));
        assert!(!writable_u64_offset(SETTINGS_SIZE - 7));
        assert!(!writable_u64_offset(usize::MAX));
    }

    #[test]
    fn wide_is_nul_terminated_utf16() {
        assert_eq!(wide("A😀"), vec![0x41, 0xD83D, 0xDE00, 0]);
    }

    #[test]
    fn resolve_settings_uses_cache_only_after_a_successful_read() {
        let mut previous = None;
        let error = resolve_settings(&mut previous, None).unwrap_err();
        assert_eq!(error.to_string(), "Audio settings mutex timed out");
        assert_eq!(
            error.downcast_ref::<io::Error>().map(io::Error::kind),
            Some(io::ErrorKind::TimedOut)
        );

        let mut bytes = [0u8; SETTINGS_SIZE];
        bytes[4..8].copy_from_slice(&1_i32.to_le_bytes());
        let decoded = Settings::decode(&bytes);
        assert!(decoded.grip_enabled);
        assert_eq!(
            resolve_settings(&mut previous, Some(bytes)).unwrap(),
            decoded
        );
        assert_eq!(resolve_settings(&mut previous, None).unwrap(), decoded);
        assert_eq!(previous.map(|(cached, _)| cached), Some(bytes));
    }

    #[test]
    fn final_authority_never_uses_cached_settings_during_host_write() {
        let name = unique_name();
        let mut bytes = [0u8; SETTINGS_SIZE];
        bytes[4..8].copy_from_slice(&1_i32.to_le_bytes());
        let objects = create_host_objects(&name, &bytes);
        let mut session = Session::open(&name, std::process::id()).unwrap();
        let previous = session.settings(0).unwrap();
        let (release, acquired, host) = hold_lock(&objects.lock);
        acquired.recv().unwrap();
        assert_eq!(session.settings(0).unwrap(), previous);
        assert!(session.fresh_settings().unwrap().is_none());
        release.send(()).unwrap();
        host.join().unwrap();
        assert_eq!(session.fresh_settings().unwrap(), Some(previous));
    }

    #[cfg(feature = "receiver-runtime")]
    #[test]
    fn receiver_settings_busy_and_abandoned_are_distinct_and_shared_across_readers() {
        let name = unique_name();
        let mut bytes = [0u8; SETTINGS_SIZE];
        bytes[4..8].copy_from_slice(&1_i32.to_le_bytes());
        let objects = create_host_objects(&name, &bytes);
        let mut capture = Session::open(&name, std::process::id()).unwrap();
        let mut owner = Session::open(&name, std::process::id()).unwrap();
        let latch = ReceiverSettingsLatch::default();
        capture.bind_receiver_settings(latch.clone());
        owner.bind_receiver_settings(latch);
        let previous = capture.receiver_capture_settings().unwrap();
        assert_eq!(owner.fresh_receiver_settings().unwrap(), Some(previous));

        let (release, acquired, writer) = hold_lock(&objects.lock);
        acquired.recv().unwrap();
        assert!(
            owner.fresh_receiver_settings().unwrap().is_none(),
            "busy can't grant cached output"
        );
        assert_eq!(capture.receiver_capture_settings().unwrap(), previous);
        release.send(()).unwrap();
        writer.join().unwrap();
        assert_eq!(owner.fresh_receiver_settings().unwrap(), Some(previous));

        let lock = objects.lock.0.0 as usize;
        thread::spawn(move || {
            let lock = HANDLE(lock as *mut _);
            assert_eq!(
                unsafe { WaitForSingleObject(lock, INFINITE) },
                WAIT_OBJECT_0
            );
            // Intentionally exit while owning this synthetic mutex.
            // No external process or existing mutex participates.
        })
        .join()
        .unwrap();
        assert_eq!(
            capture.receiver_capture_settings().unwrap_err().to_string(),
            "FLYDIGI_RECEIVER_SETTINGS_ABANDONED"
        );
        // Capture consumed WAIT_ABANDONED; the other reader still denies
        // output through the permanently shared local validity latch.
        assert_eq!(
            owner.fresh_receiver_settings().unwrap_err().to_string(),
            "FLYDIGI_RECEIVER_SETTINGS_ABANDONED"
        );
        assert!(owner.receiver_startup_settings().is_err());
    }

    #[test]
    fn startup_settings_waits_out_a_slow_host_write() {
        let name = unique_name();
        let mut bytes = [0u8; SETTINGS_SIZE];
        bytes[4..8].copy_from_slice(&1_i32.to_le_bytes());
        let decoded = Settings::decode(&bytes);
        let objects = create_host_objects(&name, &bytes);
        let (release_tx, acquired_rx, host) = hold_lock(&objects.lock);
        acquired_rx.recv().unwrap();

        let worker_name = name.clone();
        let (waited_tx, waited_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut session = Session::open(&worker_name, std::process::id()).unwrap();
            let error = session.settings(0).unwrap_err();
            assert_eq!(error.to_string(), "Audio settings mutex timed out");
            let error = session.settings(40).unwrap_err();
            assert_eq!(error.to_string(), "Audio settings mutex timed out");
            waited_tx.send(()).unwrap();
            result_tx
                .send(session.startup_settings().expect("startup wait"))
                .unwrap();
        });

        // Keep the host lock held past the 40 ms poll timeout. The startup read
        // must still be waiting when the host finishes its disk write.
        if waited_rx.recv_timeout(Duration::from_secs(5)).is_err() {
            release_tx.send(()).unwrap();
            host.join().unwrap();
            worker.join().unwrap();
            panic!("worker did not reach the startup wait");
        }
        thread::sleep(Duration::from_millis(100));
        release_tx.send(()).unwrap();
        host.join().unwrap();
        let settings = result_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("startup read did not return")
            .expect("startup read must succeed");
        worker.join().unwrap();
        assert_eq!(settings, decoded);
    }

    #[test]
    fn settings_timeout_returns_cache_and_startup_stop_wins() {
        let name = unique_name();
        let mut bytes = [0u8; SETTINGS_SIZE];
        bytes[4..8].copy_from_slice(&1_i32.to_le_bytes());
        let decoded = Settings::decode(&bytes);
        let objects = create_host_objects(&name, &bytes);
        let mut session = Session::open(&name, std::process::id()).unwrap();

        // Before any successful read a timeout has no cache to return.
        let (release_tx, acquired_rx, host) = hold_lock(&objects.lock);
        acquired_rx.recv().unwrap();
        let error = session.settings(0).unwrap_err();
        assert_eq!(error.to_string(), "Audio settings mutex timed out");
        release_tx.send(()).unwrap();
        host.join().unwrap();

        // After a successful read a timeout serves the last decoded snapshot.
        assert_eq!(session.settings(0).unwrap(), decoded);
        let (release_tx, acquired_rx, host) = hold_lock(&objects.lock);
        acquired_rx.recv().unwrap();
        assert_eq!(session.settings(0).unwrap(), decoded);

        // Stop interrupts the startup wait while the host still holds the mutex.
        unsafe { SetEvent(objects.stop.0).unwrap() };
        assert_eq!(session.startup_settings().unwrap(), None);
        release_tx.send(()).unwrap();
        host.join().unwrap();
    }
}
