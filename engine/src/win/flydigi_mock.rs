// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Mock-only Flydigi DS producer. It never opens HID, XInput, a device path or
//! any real/virtual output. It publishes a fixed synthetic script into the
//! shared versioned snapshot for driverless PadLink tests.

use super::flydigi_raw::{RawSession, SyntheticRawTransport};
use super::ipc::Handle;
use crate::flydigi_ds_ipc as ipc;
use std::{
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, FILETIME, GetLastError, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    },
    System::{
        Memory::{
            CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
        },
        Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            WaitForSingleObject,
        },
    },
};
use windows::core::PCWSTR;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
}

struct MockMap {
    _mapping: Handle,
    view: windows::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS,
}
impl Drop for MockMap {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}
impl MockMap {
    fn create(name: &str) -> super::Result<Self> {
        if !ipc::valid_name(name) {
            return Err("Invalid Flydigi mock mapping name".into());
        }
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mapping = Handle(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                ipc::SIZE as u32,
                PCWSTR(wide.as_ptr()),
            )?
        });
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err("Flydigi mock mapping already exists".into());
        }
        let view = unsafe { MapViewOfFile(mapping.0, FILE_MAP_WRITE, 0, 0, ipc::SIZE) };
        if view.Value.is_null() {
            return Err("Flydigi mock mapping view failed".into());
        }
        Ok(Self {
            _mapping: mapping,
            view,
        })
    }
    fn publish(&mut self, snapshot: &ipc::Snapshot) {
        let bytes = snapshot.encode();
        let base = self.view.Value.cast::<u8>();
        let word = |offset| unsafe { &*base.add(offset).cast::<AtomicU32>() };
        // All participants use seq-cst atomic word accesses, including payload.
        // The final even sequence commits the complete immutable observation.
        word(ipc::SEQ_OFFSET).store(snapshot.seq.wrapping_sub(1) | 1, Ordering::SeqCst);
        for (i, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let offset = i * 4;
            if offset != ipc::SEQ_OFFSET {
                word(offset).store(u32::from_le_bytes(*chunk), Ordering::SeqCst);
            }
        }
        word(ipc::SEQ_OFFSET).store(snapshot.seq, Ordering::SeqCst);
    }
}

fn parent_alive(parent: &Handle) -> bool {
    unsafe { WaitForSingleObject(parent.0, 0) == WAIT_TIMEOUT }
}

pub(super) fn run(name: &str, parent: u32, parent_birth: u64, token: u64) -> super::Result<()> {
    if parent == 0 || token == 0 || !ipc::valid_name(name) {
        return Err("Invalid Flydigi mock-only arguments".into());
    }
    let parent_handle = Handle(unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            parent,
        )?
    });
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            parent_handle.0,
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )?;
    }
    let actual = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    if actual != parent_birth {
        return Err("Flydigi mock parent birth mismatch".into());
    }
    let mut map = MockMap::create(name)?;
    let mut raw = RawSession::start(SyntheticRawTransport::new())?;
    let start = Instant::now();
    let mut seq = 2u32;
    loop {
        let elapsed = start.elapsed().as_millis() as u64;
        let stage = if !parent_alive(&parent_handle) || elapsed >= ipc::SCRIPT_TOTAL_MS {
            Some(7)
        } else {
            ipc::script_stage(elapsed)
        };
        // Periodic fixed synthetic observations model a running HID source.
        // The intentional quiet phase preserves the last non-neutral sample
        // without renewing either input timestamp or sequence.
        if let Some(stage) = stage {
            let tick = unsafe { GetTickCount() };
            let disconnected = stage == 7;
            let frame = if disconnected {
                ipc::script_frame(stage)
            } else {
                raw.inject_synthetic(ipc::script_frame(stage))?
            };
            map.publish(&ipc::Snapshot {
                magic: ipc::MAGIC,
                version: ipc::VERSION,
                state: if disconnected {
                    ipc::STATE_DISCONNECTED
                } else {
                    ipc::STATE_ACTIVE
                },
                seq,
                host_tick: tick,
                arrival_tick: tick,
                token,
                parent_pid: parent,
                parent_birth,
                frame,
            });
            if disconnected {
                // Revoke input/feedback before any cleanup that could fail or
                // take time. Restoration remains on the original RawSession;
                // an uncertain restore is an error, never a resumed session.
                raw.stop()?;
                if !raw.synthetic_restored() {
                    return Err("Synthetic raw restore was not exact".into());
                }
                return Ok(());
            }
            seq = seq.wrapping_add(2);
            if seq == 0 {
                seq = 2;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}
