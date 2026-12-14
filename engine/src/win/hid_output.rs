// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::{fs::File, io, os::windows::io::AsRawHandle};

use windows::Win32::{
    Foundation::{ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0, WIN32_ERROR},
    Storage::FileSystem::WriteFile,
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
    },
};

use super::{Result, ipc::Handle};

const WRITE_WAIT: u32 = 25;
const CANCEL_WAIT: u32 = 20;

struct Transfer {
    event: Handle,
    overlapped: OVERLAPPED,
    report: [u8; 64],
}

pub(super) struct BoundedHid {
    file: File,
    transfer: Option<Box<Transfer>>,
}

fn is_win32(error: &windows::core::Error, code: WIN32_ERROR) -> bool {
    error.code().0 as u32 == (0x8007_0000 | code.0)
}

fn completion(handle: HANDLE, ov: *const OVERLAPPED) -> Option<windows::core::Result<u32>> {
    let mut bytes = 0;
    match unsafe { GetOverlappedResult(handle, ov, &mut bytes, false) } {
        Err(e) if is_win32(&e, ERROR_IO_INCOMPLETE) || is_win32(&e, ERROR_IO_PENDING) => None,
        result => Some(result.map(|_| bytes)),
    }
}

impl BoundedHid {
    pub(super) fn new(file: File) -> Result<Self> {
        let event = Handle(unsafe { CreateEventW(None, true, false, None)? });
        Ok(Self {
            file,
            transfer: Some(Box::new(Transfer {
                event,
                overlapped: OVERLAPPED::default(),
                report: [0; 64],
            })),
        })
    }

    pub(super) fn poisoned(&self) -> bool {
        self.transfer.is_none()
    }

    pub(super) fn write(&mut self, report: &[u8; 64]) -> Result<()> {
        self.write_with_budget(report, WRITE_WAIT, CANCEL_WAIT)
    }

    fn write_with_budget(&mut self, report: &[u8; 64], wait: u32, grace: u32) -> Result<()> {
        let handle = HANDLE(self.file.as_raw_handle());
        let Some(transfer) = self.transfer.as_mut() else {
            return Err("NATIVE_HID_CANCEL_UNCONFIRMED".into());
        };
        let event = transfer.event.0;
        unsafe { ResetEvent(event)? };
        transfer.report = *report;
        transfer.overlapped = OVERLAPPED {
            hEvent: event,
            ..OVERLAPPED::default()
        };
        let ov = &raw mut transfer.overlapped;
        // This buffer, OVERLAPPED and event remain live until Windows confirms
        // completion, including after CancelIoEx. Only one report is outstanding.
        let submitted = unsafe { WriteFile(handle, Some(&transfer.report), None, Some(ov)) };
        if let Err(error) = submitted {
            if !is_win32(&error, ERROR_IO_PENDING) {
                return Err(error.into());
            }
        } else if let Some(result) = completion(handle, ov) {
            return exact_report(result?);
        }
        if unsafe { WaitForSingleObject(event, wait) } == WAIT_OBJECT_0
            && let Some(result) = completion(handle, ov)
        {
            return exact_report(result?);
        }

        // ERROR_NOT_FOUND can mean completion raced with cancellation. The
        // subsequent result, not the cancellation return code, owns the lifetime.
        let _ = unsafe { CancelIoEx(handle, Some(ov)) };
        if completion(handle, ov).is_none() {
            let _ = unsafe { WaitForSingleObject(event, grace) };
            if completion(handle, ov).is_none() {
                // Keep the single pending buffer and event alive until worker
                // process exit. No additional writes (even zeroes) are safe.
                std::mem::forget(self.transfer.take());
                return Err("NATIVE_HID_CANCEL_UNCONFIRMED".into());
            }
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "NATIVE_HID_WRITE_TIMEOUT").into())
    }
}

fn exact_report(written: u32) -> Result<()> {
    if written != 64 {
        Err(io::Error::new(io::ErrorKind::WriteZero, "NATIVE_HID_SHORT_REPORT").into())
    } else {
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_64_byte_reports_are_accepted() {
        assert!(exact_report(64).is_ok());
        for written in [0u32, 1, 63, 65, u32::MAX] {
            assert_eq!(
                exact_report(written).unwrap_err().to_string(),
                "NATIVE_HID_SHORT_REPORT"
            );
        }
    }
}
