// SPDX-License-Identifier: GPL-3.0-only
use super::{Result, State};
use crate::ipc;
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    thread,
};
use windows::{
    Win32::System::Registry::*,
    core::{HSTRING, PCWSTR, PWSTR, w},
};

// Query machine installation folders, never the working directory or PATH.
#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFolderPathW(
        window: isize,
        folder: i32,
        token: isize,
        flags: u32,
        path: *mut u16,
    ) -> i32;
}
pub fn folder(id: i32) -> Option<PathBuf> {
    let mut units = [0; 260];
    if unsafe { SHGetFolderPathW(0, id, 0, 0, units.as_mut_ptr()) } != 0 {
        return None;
    }
    let path = String::from_utf16(units.split(|&c| c == 0).next()?).ok()?;
    Path::new(&path).is_absolute().then(|| PathBuf::from(path))
}
fn find(root: &Path) -> Option<PathBuf> {
    if !root.is_absolute()
        || root.to_string_lossy().starts_with(['\\', '/'])
        || root.to_string_lossy().contains(';')
    {
        return None;
    }
    [
        r"x64\HidHideCLI.exe",
        "HidHideCLI.exe",
        r"x86\HidHideCLI.exe",
    ]
    .iter()
    .map(|bin| root.join(bin))
    .find(|path| path.is_file())
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
impl Key {
    fn value(&self, sub: &HSTRING, name: PCWSTR) -> Option<String> {
        let mut units = vec![0u16; 32768];
        let mut size = (units.len() * 2) as u32;
        unsafe {
            RegGetValueW(
                self.0,
                sub,
                name,
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                None,
                Some(units.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        String::from_utf16(units.split(|&c| c == 0).next()?).ok()
    }
}
fn locate() -> Result<PathBuf> {
    for id in [0x26, 0x2a] {
        if let Some(root) = folder(id)
            && let Some(path) = find(&root.join(r"Nefarius Software Solutions\HidHide"))
        {
            return Ok(path);
        }
    }
    let uninstall = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let mut key = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                uninstall,
                None,
                KEY_READ | view,
                &mut key,
            )
        }
        .is_err()
        {
            continue;
        }
        let key = Key(key);
        for i in 0.. {
            let mut units = [0; 256];
            let mut n = units.len() as u32;
            if unsafe {
                RegEnumKeyExW(
                    key.0,
                    i,
                    Some(PWSTR(units.as_mut_ptr())),
                    &mut n,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .is_err()
            {
                break;
            }
            let sub = HSTRING::from_wide(&units[..n as usize]);
            let Some(name) = key.value(&sub, w!("DisplayName")) else {
                continue;
            };
            if !name
                .split(' ')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("HidHide"))
            {
                continue;
            }
            if let Some(location) = key.value(&sub, w!("InstallLocation"))
                && let Some(path) = find(Path::new(location.trim().trim_matches('"')))
            {
                return Ok(path);
            }
        }
    }
    Err("未找到 HidHideCLI.exe。请修复安装 HidHide，勾选命令行工具后重启托盘程序。".into())
}

fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;
        Ok(bytes)
    })
}
fn decode(data: Vec<u8>) -> Result<String> {
    let text = if data.len() > 1 && (data[1] == 0 || data[0] == 255) {
        if !data.len().is_multiple_of(2) {
            return Err("Truncated UTF-16 HidHide response.".into());
        }
        let units: Vec<_> = data
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        String::from_utf16(&units)?
    } else {
        String::from_utf8(data)?
    };
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

#[test]
fn cli_text_encodings_and_corrupt_data() {
    let text = "--cloak-off\r\n--inv-off\r\n--app-reg \"C:\\游戏\\例.exe\"\r\n";
    let mut wide: Vec<_> = format!("\u{feff}{text}")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(decode(wide.clone()).unwrap(), text);
    assert_eq!(decode(wide[2..].to_vec()).unwrap(), text);
    assert_eq!(decode(text.as_bytes().to_vec()).unwrap(), text);
    wide.pop();
    assert!(decode(wide).is_err());
    assert!(decode(vec![0xff, 0xfe, 0x00, 0xd8]).is_err());
}

pub fn invoke(args: &[&str]) -> Result<String> {
    let mut child = ipc::command(locate()?)
        .args(args)
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    drop(child.stdin.take());
    let stdout = drain(child.stdout.take().unwrap());
    let stderr = drain(child.stderr.take().unwrap());
    let Some(status) = ipc::wait(&mut child, 4000)? else {
        ipc::terminate(&mut child, 1000);
        return Err("HidHideCLI timeout.".into());
    };
    let data = stdout.join().map_err(|_| "HidHideCLI output failed.")??;
    let errors = stderr.join().map_err(|_| "HidHideCLI output failed.")??;
    if !status.success() || !decode(errors)?.trim().is_empty() {
        return Err("HidHideCLI failed. Close the configuration client and retry.".into());
    }
    match decode(data) {
        // Truncated localized names in the optional history must not invalidate live PnP data.
        Err(_) if args == ["--dev-gaming"] => Ok(String::new()),
        result => result,
    }
}
pub trait Driver {
    fn snapshot(&mut self) -> Result<State>;
    fn apply(&mut self, args: &[String]) -> Result<()>;
}
pub struct HidHide;
impl Driver for HidHide {
    fn snapshot(&mut self) -> Result<State> {
        State::parse(&invoke(&[
            "--cloak-state",
            "--inv-state",
            "--dev-list",
            "--app-list",
        ])?)
    }
    fn apply(&mut self, args: &[String]) -> Result<()> {
        invoke(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
        Ok(())
    }
}
