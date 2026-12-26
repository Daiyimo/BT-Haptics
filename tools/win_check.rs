// SPDX-License-Identifier: GPL-3.0-only
//! Build and test utilities. Never shipped in the desktop player.
use std::{env, ffi::c_void, io, ptr::null_mut};
type Handle = *mut c_void;
#[link(name = "urlmon")]
unsafe extern "system" {
    fn CoInternetCreateSecurityManager(
        provider: Handle,
        out: *mut *mut Manager,
        reserved: u32,
    ) -> i32;
}
#[repr(C)]
struct Manager {
    vt: *const SecurityVtable,
}
#[repr(C)]
struct SecurityVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut Manager) -> u32,
    set_site: usize,
    get_site: usize,
    map: unsafe extern "system" fn(*mut Manager, *const u16, *mut u32, u32) -> i32,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenThread(access: u32, inherit: i32, id: u32) -> Handle;
    fn GetProcessIdOfThread(thread: Handle) -> u32;
    fn SuspendThread(thread: Handle) -> u32;
    fn CloseHandle(h: Handle) -> i32;
}
fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("zone") if args.len() == 2 => {
            let url: Vec<u16> = args[1].encode_utf16().chain([0]).collect();
            let mut manager = null_mut();
            unsafe {
                if CoInternetCreateSecurityManager(null_mut(), &mut manager, 0) < 0
                    || manager.is_null()
                {
                    return Err(io::Error::other("Cannot create security manager"));
                }
                let vt = &*(*manager).vt;
                let mut zone = u32::MAX;
                let hr = (vt.map)(manager, url.as_ptr(), &mut zone, 0);
                (vt.release)(manager);
                if hr < 0 {
                    return Err(io::Error::other("Cannot map file URL to zone"));
                }
                println!("{zone}");
            }
        }
        Some("stall-owned") if args.len() > 2 => {
            // The harness checks the worker path and parent before handing off its thread list.
            let pid = args[1].parse::<u32>().unwrap_or(0);
            let mut count = 0;
            for arg in &args[2..] {
                let Ok(tid) = arg.parse() else { continue };
                unsafe {
                    let thread = OpenThread(0x802, 0, tid);
                    if !thread.is_null() {
                        if pid != 0
                            && GetProcessIdOfThread(thread) == pid
                            && SuspendThread(thread) != u32::MAX
                        {
                            count += 1
                        }
                        CloseHandle(thread);
                    }
                }
            }
            println!("{count}");
        }
        _ => return Err(io::Error::other("invalid check")),
    }
    Ok(())
}
