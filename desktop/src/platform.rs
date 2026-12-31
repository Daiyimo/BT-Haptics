// SPDX-License-Identifier: GPL-3.0-only
//! Owning wrappers for the kernel objects shared with the engine and the tray.
use anyhow::{Result, ensure};
use std::{
    io,
    ptr::null_mut,
    sync::atomic::{AtomicI32, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, Threading::*},
};
/// Read our own effective process integrity; never opens another process or changes a token.
pub(crate) fn integrity_rid() -> Option<u32> {
    use windows_sys::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, IsValidSid,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
    };
    let mut h = null_mut();
    // SAFETY: handle is owned after OpenProcessToken succeeds, and the aligned
    // buffer covers TOKEN_MANDATORY_LABEL and the embedded SECURITY_MAX_SID_SIZE.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut h) == 0 {
            return None;
        }
        let token = Object::check(h).ok()?;
        let mut words = [0usize; 32];
        let mut len = 0;
        if GetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            words.as_mut_ptr().cast(),
            size_of_val(&words) as u32,
            &mut len,
        ) == 0
            || (len as usize) < size_of::<TOKEN_MANDATORY_LABEL>()
        {
            return None;
        }
        let sid = (*words.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        if IsValidSid(sid) == 0 {
            return None;
        }
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, u32::from(count - 1)))
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub struct Object(HANDLE);
// SAFETY: Windows kernel handles are process-wide. MutexGuard below is thread-affine.
unsafe impl Send for Object {}
unsafe impl Sync for Object {}
impl Drop for Object {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Object {
    fn check(h: HANDLE) -> Result<Self> {
        if h.is_null() {
            Err(io::Error::last_os_error().into())
        } else {
            Ok(Self(h))
        }
    }
    pub fn mutex(name: &str) -> Result<(Self, bool)> {
        unsafe {
            let h = CreateMutexW(null_mut(), 0, wide(name).as_ptr());
            let fresh = GetLastError() != ERROR_ALREADY_EXISTS;
            Ok((Self::check(h)?, fresh))
        }
    }
    pub fn event(name: &str, manual: bool) -> Result<Self> {
        Self::check(unsafe { CreateEventW(null_mut(), manual.into(), 0, wide(name).as_ptr()) })
    }
    pub fn signal(&self) {
        unsafe {
            SetEvent(self.0);
        }
    }
    pub fn fired(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
    pub fn lock(&self) -> Result<Guard<'_>> {
        ensure!(
            matches!(
                unsafe { WaitForSingleObject(self.0, 40) },
                WAIT_OBJECT_0 | WAIT_ABANDONED
            ),
            "触觉引擎设置写入超时，配置未保存。"
        );
        Ok(Guard(self, std::marker::PhantomData))
    }
}
pub struct Guard<'a>(&'a Object, std::marker::PhantomData<*mut ()>);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.0);
        }
    }
}
pub struct Map {
    _owner: Object,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}
// SAFETY: aligned, mapped words are only accessed atomically. The view lives as long as self.
unsafe impl Send for Map {}
unsafe impl Sync for Map {}
impl Drop for Map {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view);
        }
    }
}
impl Map {
    pub fn new(name: &str, len: usize) -> Result<Self> {
        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null_mut(),
                PAGE_READWRITE,
                0,
                len as u32,
                wide(name).as_ptr(),
            );
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let owner = Object::check(handle)?;
            ensure!(!exists, "共享内存名称冲突。");
            let view = MapViewOfFile(owner.0, FILE_MAP_ALL_ACCESS, 0, 0, len);
            if view.Value.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            Ok(Self {
                _owner: owner,
                view,
                len,
            })
        }
    }
    pub fn put(&self, offset: usize, value: i32) {
        assert!(offset.is_multiple_of(4) && offset + 4 <= self.len);
        unsafe { &*self.view.Value.byte_add(offset).cast::<AtomicI32>() }
            .store(value, Ordering::Release)
    }
    #[cfg(test)]
    pub fn get(&self, offset: usize) -> i32 {
        assert!(offset.is_multiple_of(4) && offset + 4 <= self.len);
        unsafe { &*self.view.Value.byte_add(offset).cast::<AtomicI32>() }.load(Ordering::Acquire)
    }
}
pub fn start_time() -> Result<u64> {
    let mut t = [FILETIME::default(); 4];
    unsafe {
        if GetProcessTimes(
            GetCurrentProcess(),
            &mut t[0],
            &mut t[1],
            &mut t[2],
            &mut t[3],
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok((t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64)
}
