// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::io;

use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Memory::{
            FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            OpenFileMappingW, UnmapViewOfFile,
        },
        Threading::{
            MUTEX_MODIFY_STATE, OpenEventW, OpenMutexW, OpenProcess, PROCESS_SYNCHRONIZE,
            ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForMultipleObjects, WaitForSingleObject,
        },
    },
};
use windows::core::PCWSTR;

use crate::protocol::{SETTINGS_SIZE, Settings};

use super::Result;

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

pub struct Session {
    view: View,
    stop: Handle,
    parent: Handle,
    lock: Handle,
    previous: Option<([u8; SETTINGS_SIZE], Settings)>,
    writable: bool,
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
        Self::open_with_access(name, parent, false)
    }

    pub fn open_for_feedback(name: &str, parent: u32) -> Result<Self> {
        Self::open_with_access(name, parent, true)
    }

    fn open_with_access(name: &str, parent: u32, writable: bool) -> Result<Self> {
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
            let parent = Handle(OpenProcess(PROCESS_SYNCHRONIZE, false, parent)?);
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
            })
        }
    }

    // A bounded wait protects the stop path even if the UI holds the settings mutex.
    pub fn settings(&mut self, timeout_ms: u32) -> Result<Settings> {
        match self.read_locked::<SETTINGS_SIZE>(timeout_ms)? {
            Some(bytes) => {
                if let Some((last, settings)) = self.previous
                    && last == bytes
                {
                    return Ok(settings);
                }
                let settings = Settings::decode(&bytes);
                self.previous = Some((bytes, settings));
                Ok(settings)
            }
            None => self.previous.map(|(_, settings)| settings).ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "Audio settings mutex timed out").into()
            }),
        }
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
#[cfg(test)]
mod tests {
    use super::*;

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
}
