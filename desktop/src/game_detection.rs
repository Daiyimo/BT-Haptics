// SPDX-License-Identifier: GPL-3.0-only
//! Local, consent-scoped catalog recognition. Never start or load a game, open a
//! controller, probe audio, or publish non-matching processes and image paths.
use super::flydigi_catalog::{self, GameMetadata};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::{FILE_SHARE_READ, GetDriveTypeW},
    System::{
        Diagnostics::ToolHelp::*, LibraryLoader::*, RemoteDesktop::ProcessIdToSessionId,
        Threading::*,
    },
    UI::WindowsAndMessaging::{RT_GROUP_ICON, RT_ICON},
};

const BUILTIN: &[(&str, &str)] = &[
    ("b1-win64-shipping.exe", "黑神话：悟空"),
    ("forzahorizon5.exe", "极限竞速：地平线 5"),
    ("monsterhunterworld.exe", "怪物猎人：世界"),
    ("monsterhunterrise.exe", "怪物猎人：崛起"),
    ("monsterhunterwilds.exe", "怪物猎人：荒野"),
    ("wuthering waves.exe", "鸣潮"),
    ("streetfighter6.exe", "街头霸王 6"),
    ("mechabreak.exe", "解限机"),
    ("pbz.exe", "影之刃零"),
    ("deadcells.exe", "死亡细胞"),
    ("deadcells_gl.exe", "死亡细胞"),
];
type Names = BTreeMap<String, Vec<String>>;
fn names(rows: &[GameMetadata]) -> Names {
    let mut out = Names::new();
    for row in rows {
        for n in &row.matching_executables {
            if flydigi_catalog::safe_executable(n).as_deref() == Some(n.as_str()) {
                // Preserve even same-title/different-ID collisions.
                out.entry(n.clone()).or_default().push(row.name.clone());
            }
        }
    }
    for (name, title) in BUILTIN {
        out.entry((*name).into())
            .or_insert_with(|| vec![(*title).into()]);
    }
    out
}
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn process(pid: u32) -> Option<(Handle, PathBuf, u64)> {
    // Only a process in this logon session; no write, VM read or injection rights.
    unsafe {
        let mut mine = 0;
        let mut theirs = 0;
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut mine) == 0
            || ProcessIdToSessionId(pid, &mut theirs) == 0
            || mine != theirs
        {
            return None;
        }
        let h = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE_RIGHT,
            0,
            pid,
        );
        if h.is_null() {
            return None;
        }
        let h = Handle(h);
        let mut t = [FILETIME::default(); 4];
        if GetProcessTimes(h.0, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) == 0 {
            return None;
        }
        let mut p = vec![0u16; 32768];
        let mut len = p.len() as u32;
        if QueryFullProcessImageNameW(h.0, 0, p.as_mut_ptr(), &mut len) == 0
            || WaitForSingleObject(h.0, 0) != WAIT_TIMEOUT
        {
            return None;
        }
        let path = String::from_utf16(&p[..len as usize]).ok()?;
        let birth = (u64::from(t[0].dwHighDateTime) << 32) | u64::from(t[0].dwLowDateTime);
        (birth > 0).then(|| (h, PathBuf::from(path), birth))
    }
}
const SYNCHRONIZE_RIGHT: u32 = 0x0010_0000;
pub(crate) fn snapshot(root: &Path) -> Result<Value> {
    let rows = flydigi_catalog::load(root).map_err(super::config::invalid)?;
    let known = names(&rows);
    let mut result = Vec::new();
    let mut complete = true;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        ensure!(snap != INVALID_HANDLE_VALUE, "无法读取 Windows 进程快照。");
        let snap = Handle(snap);
        let mut p = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap.0, &mut p);
        let mut scanned = 0;
        while ok != 0 {
            scanned += 1;
            if scanned > 16384 || result.len() >= 32 {
                complete = false;
                break;
            }
            let end = p
                .szExeFile
                .iter()
                .position(|&x| x == 0)
                .unwrap_or(p.szExeFile.len());
            let name = String::from_utf16_lossy(&p.szExeFile[..end]).to_ascii_lowercase();
            if let Some(titles) = known.get(&name) {
                let pid = p.th32ProcessID;
                if let Some((_handle, path, birth)) = process(pid) {
                    // Check basename on the held process, not only the snapshot (PID reuse).
                    if path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                    {
                        result.push(json!({"id":format!("{pid}:{birth}"),"pid":pid,"name":name,"titles":titles}));
                    } else {
                        complete = false;
                    }
                } else {
                    complete = false;
                }
            }
            ok = Process32NextW(snap.0, &mut p);
        }
        if ok == 0 && GetLastError() != ERROR_NO_MORE_FILES {
            complete = false;
        }
    }
    Ok(json!({"matches":result,"complete":complete,"catalogCount":rows.len()}))
}
fn icon_entry(group: &[u8]) -> Option<&[u8]> {
    if group.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes(group.get(4..6)?.try_into().ok()?) as usize;
    if count == 0 || count > 256 {
        return None;
    }
    group
        .get(6..6 + count * 14)?
        .as_chunks::<14>()
        .0
        .iter()
        .map(|e| e.as_slice())
        .filter(|e| e[0] > 0 && e[0] <= 128 && e[1] == e[0] && e[3] == 0)
        .min_by_key(|e| {
            (
                u8::abs_diff(e[0], 32),
                u16::MAX - u16::from_le_bytes([e[6], e[7]]),
            )
        })
}
unsafe fn resource(m: HMODULE, ty: *const u16, id: *const u16, max: usize) -> Option<Vec<u8>> {
    unsafe {
        let r = FindResourceW(m, id, ty);
        if r.is_null() {
            return None;
        }
        let len = SizeofResource(m, r) as usize;
        if len == 0 || len > max {
            return None;
        }
        let h = LoadResource(m, r);
        if h.is_null() {
            return None;
        }
        let p = LockResource(h);
        if p.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(p.cast(), len).to_vec())
    }
}
unsafe extern "system" fn first_icon(
    m: HMODULE,
    ty: *const u16,
    id: *const u16,
    ctx: isize,
) -> i32 {
    let out = unsafe { &mut *(ctx as *mut Option<Vec<u8>>) };
    *out = (|| {
        let group = unsafe { resource(m, ty, id, 4096) }?;
        let e = icon_entry(&group)?;
        let n = u16::from_le_bytes([e[12], e[13]]);
        let pixels = unsafe { resource(m, RT_ICON, n as usize as _, 131072) }?;
        if u32::from_le_bytes(e[8..12].try_into().ok()?) as usize != pixels.len() {
            return None;
        }
        let mut ico = vec![0, 0, 1, 0, 1, 0];
        ico.extend_from_slice(&e[..12]);
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(&pixels);
        Some(ico)
    })();
    0 // One primary group, not an arbitrary other artwork.
}
fn local_icon(path: &Path) -> Option<Vec<u8>> {
    let s = path.to_str()?;
    let b = s.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || &b[1..3] != br":\" {
        return None;
    }
    if unsafe { GetDriveTypeW(super::platform::wide(&s[..3]).as_ptr()) } != 3 {
        return None;
    }
    flydigi_catalog::safe_components(path).ok()?;
    let pin = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .ok()?;
    flydigi_catalog::checked_final_name(&pin, path).ok()?;
    if !pin.metadata().ok()?.is_file() {
        return None;
    }
    let mut ico = None;
    unsafe {
        // Resource mapping, explicitly no imports, entry point, or executable code.
        let m = LoadLibraryExW(
            super::platform::wide(s).as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        );
        if m.is_null() {
            return None;
        }
        EnumResourceNamesW(
            m,
            RT_GROUP_ICON,
            Some(first_icon),
            (&mut ico as *mut Option<Vec<u8>>) as isize,
        );
        FreeLibrary(m);
    }
    ico
}
pub(crate) fn icon(root: &Path, id: &str) -> Result<Option<Vec<u8>>> {
    let Some((pid, wanted)) = super::session::parse_game_identity(id) else {
        return Ok(None);
    };
    if format!("{pid}:{wanted}") != id {
        return Ok(None);
    }
    // The caller cannot use the icon endpoint as an arbitrary PID inspector.
    // Snapshot opens only allow-listed executable names. Re-open the same live
    // PID/birth and verify its basename again before reading a resource.
    let snapshot = snapshot(root)?;
    if !snapshot["complete"].as_bool().unwrap_or(false) {
        return Ok(None);
    }
    let candidate = snapshot["matches"].as_array().and_then(|rows| {
        rows.iter().find(|r| {
            r["id"] == id
                && r["titles"]
                    .as_array()
                    .is_some_and(|titles| titles.len() == 1)
        })
    });
    let Some(name) = candidate.and_then(|r| r["name"].as_str()) else {
        return Ok(None);
    };
    let Some((h, path, birth)) = process(pid) else {
        return Ok(None);
    };
    if birth != wanted
        || !path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    {
        return Ok(None);
    }
    let result = local_icon(&path);
    Ok(if unsafe { WaitForSingleObject(h.0, 0) } == WAIT_TIMEOUT {
        result
    } else {
        None
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_icon_directory() {
        let mut g = vec![0, 0, 1, 0, 2, 0];
        let mut one = [0u8; 14];
        one[0] = 64;
        one[1] = 64;
        g.extend(one);
        one[0] = 32;
        one[1] = 32;
        g.extend(one);
        assert_eq!(icon_entry(&g).unwrap()[0], 32);
        assert!(icon_entry(&g[..10]).is_none());
        g[4] = 255;
        assert!(icon_entry(&g).is_none());
    }
    #[test]
    fn exact_titles_only() {
        let known = names(&[]);
        assert!(known.contains_key("forzahorizon5.exe"));
        assert!(!known.contains_key("ryujinx.exe"));
        assert!(!known.contains_key("launcher.exe"));
    }

    // The following helper is the same test harness under a unique, synthetic
    // filename. No real game, desktop app, audio output, HID or driver starts.
    #[test]
    #[ignore = "synthetic child owned by silent_instance_and_icon"]
    fn quiet_child() {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
    #[test]
    fn silent_instance_and_icon() {
        use std::{os::windows::process::CommandExt, process::Command};
        struct Child(std::process::Child);
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let root = std::env::temp_dir().join(format!("bth-game-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let exe_name = format!("bth-synth-{}.exe", uuid::Uuid::new_v4().simple());
        let exe = root.join(&exe_name);
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let data = json!([{"Id":1,"GameName":"合成游戏","EnGameName":"Synthetic","ExeName":exe_name,
              "IsMod":false,"IsPS5":false,"IsVibration":false,"IsNeedDownMod":false}]);
        let rows = flydigi_catalog::parse_catalog(&serde_json::to_vec(&data).unwrap()).unwrap();
        flydigi_catalog::save(&root, &rows).unwrap();
        let spawn = || {
            Child(
                Command::new(&exe)
                    .args(["--ignored", "--exact", "game_detection::tests::quiet_child"])
                    .creation_flags(0x08000000)
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap(),
            )
        };
        let one = spawn();
        let first = snapshot(&root).unwrap();
        let key = first["matches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pid"] == one.0.id())
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let bytes = icon(&root, key)
            .unwrap()
            .expect("local PE must supply a genuine icon");
        assert_eq!(&bytes[..6], &[0, 0, 1, 0, 1, 0]);
        let bad = format!("{}:1", one.0.id());
        assert!(icon(&root, &bad).unwrap().is_none());
        let two = spawn();
        let both = snapshot(&root).unwrap();
        assert_eq!(
            both["matches"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["name"] == exe_name)
                .count(),
            2
        );
        drop(one);
        assert!(icon(&root, key).unwrap().is_none());
        drop(two);
        assert!(
            !snapshot(&root).unwrap()["matches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["name"] == exe_name)
        );
        // Windows may retain a transient image/icon scanner handle after
        // the two owned synthetic children have been joined. Clean only
        // this uniquely allocated fixture, with a bounded sharing retry;
        // no behavior assertion or permanent leaked handle is ignored.
        let cleanup_deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            match std::fs::remove_file(&exe) {
                Ok(()) => break,
                Err(e)
                    if matches!(e.raw_os_error(), Some(32 | 33))
                        && std::time::Instant::now() < cleanup_deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(e) => panic!("synthetic PE cleanup failed: {e}"),
            }
        }
        std::fs::remove_file(root.join("flydigi-catalog.json")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
