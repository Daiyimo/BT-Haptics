// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{catalog, discovery::enumerate, from_wide, wide};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, GetLastError, WAIT_OBJECT_0},
        System::{Registry::*, SystemInformation::GetSystemDirectoryW, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{GUID, w},
};

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
impl Key {
    fn open(parent: HKEY, sub: &str, view: u32) -> std::result::Result<Self, u32> {
        let mut key = null_mut();
        let rc = unsafe { RegOpenKeyExW(parent, wide(sub).as_ptr(), 0, KEY_READ | view, &mut key) };
        if rc == 0 { Ok(Key(key)) } else { Err(rc) }
    }

    fn string(&self, name: &str) -> Option<String> {
        let mut length = 65536;
        let mut value = vec![0u16; 32768];
        let status = unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                null_mut(),
                value.as_mut_ptr().cast(),
                &mut length,
            )
        };
        (status == 0).then(|| from_wide(&value))
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
fn command() -> Result<String> {
    Ok(format!(
        "\"{}\" --startup",
        std::env::current_exe()?.display()
    ))
}
pub fn login() -> bool {
    let Ok(cmd) = command() else { return false };
    Key::open(HKEY_CURRENT_USER, RUN, 0)
        .ok()
        .and_then(|k| k.string("BTHaptics"))
        .is_some_and(|s| s.trim().to_uppercase() == cmd.to_uppercase())
}
pub fn set_login(enabled: bool) -> Result<()> {
    let mut key = null_mut();
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(RUN).as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        )
    };
    ensure!(rc == 0, "无法打开 Windows 启动项。");
    let key = Key(key);
    if enabled {
        let value = wide(&command()?);
        ensure!(value.len() <= 261, "启动项路径过长。");
        let rc = unsafe {
            RegSetValueExW(
                key.0,
                w!("BTHaptics"),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        ensure!(rc == 0, "无法修改 Windows 启动项。");
    } else {
        let rc = unsafe { RegDeleteValueW(key.0, w!("BTHaptics")) };
        ensure!(
            rc == 0 || rc == ERROR_FILE_NOT_FOUND,
            "无法修改 Windows 启动项。"
        );
    }
    Ok(())
}

fn local(root: &str) -> bool {
    Path::new(root).is_absolute() && !root.starts_with(['\\', '/']) && !root.contains(';')
}
pub(super) fn photo_roots() -> impl Iterator<Item = PathBuf> {
    [KEY_WOW64_32KEY, KEY_WOW64_64KEY]
        .into_iter()
        .filter_map(|view| {
            let key = Key::open(
                HKEY_LOCAL_MACHINE,
                &format!(r"{UNINSTALL}\{{4BD3E357-C6EF-4673-813E-55990109A048}}_is1"),
                view,
            )
            .ok()?;
            key.string("InstallLocation")
                .filter(|s| local(s))
                .map(PathBuf::from)
        })
}
fn tool(product: &str, folder: &str, names: &[&str]) -> Option<PathBuf> {
    let find = |root: &str| -> Option<PathBuf> {
        if !local(root) {
            return None;
        }
        names
            .iter()
            .map(|p| Path::new(root).join(p))
            .find(|p| p.is_file())
    };
    for id in [CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILESX86] {
        let mut dir = [0u16; 260];
        if unsafe { SHGetFolderPathW(null_mut(), id as i32, null_mut(), 0, dir.as_mut_ptr()) } == 0
            && let Some(path) = find(&format!(r"{}\{}", from_wide(&dir), folder))
        {
            return Some(path);
        }
    }
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let Ok(apps) = Key::open(HKEY_LOCAL_MACHINE, UNINSTALL, view) else {
            continue;
        };
        for i in 0.. {
            let mut id = [0u16; 256];
            let mut len = id.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    apps.0,
                    i,
                    id.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if rc != 0 {
                break;
            }
            let Ok(key) = Key::open(apps.0, &from_wide(&id), view) else {
                continue;
            };
            let Some(name) = key.string("DisplayName") else {
                continue;
            };
            if name
                .split(' ')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(product))
                && let Some(location) = key.string("InstallLocation")
                && let Some(path) = find(location.trim().trim_matches('"'))
            {
                return Some(path);
            }
        }
    }
    None
}

pub fn usbip() -> Option<PathBuf> {
    tool("USBip", "USBip", &["usbip.exe"])
}
fn registered(service: &str) -> Option<bool> {
    match Key::open(
        HKEY_LOCAL_MACHINE,
        &format!(r"SYSTEM\CurrentControlSet\Services\{service}"),
        0,
    ) {
        Ok(_) => Some(true),
        Err(ERROR_FILE_NOT_FOUND) => Some(false),
        _ => None,
    }
}

fn status(
    count: Option<usize>,
    isolated: bool,
    cli: bool,
    usb: Option<bool>,
    hide: Option<bool>,
) -> Value {
    let msg = match count {
        Some(1) => "已检测到 1 个 USB/IP 控制器".to_owned(),
        Some(0) => "USB/IP 虚拟控制器未启用。若刚安装驱动，请先重启 Windows。".into(),
        Some(n) => format!(
            "检测到 {n} 个 USB/IP 虚拟控制器，存在冲突。请在设备管理器中仅保留一个启用的 USBip 虚拟主控制器。"
        ),
        None => "无法读取 USB/IP 虚拟控制器状态，请检查设备管理器。".into(),
    };
    let label = if !isolated {
        "原生预览 · 实体手柄仍可见"
    } else if !cli {
        "隔离预览 · 未找到 HidHide CLI"
    } else if hide != Some(true) {
        "隔离预览 · 未确认 HidHide 驱动安装"
    } else {
        "隔离预览 · 启动时核验 HidHide 规则"
    };
    json!({"hidHideInstalled":hide,"hidHideLocation":null,
        "usbInstalled":if count.unwrap_or_default()>0{Some(true)}else{usb},
        "usbVersion":null,"usbUninstaller":null,"usbReady":count==Some(1),"canInstall":false,
        "usbUpgradeAvailable":false,"message":format!("{label} · {msg}"),"usbControllerCount":count,
        "usbMessage":msg,"previewReady":count==Some(1)&&(!isolated||(cli&&hide==Some(true))),"hidHideCliAvailable":cli})
}

pub fn preview_drivers(isolated: bool) -> Value {
    let vhci = GUID::from_u128(0xb4030c06_dc5f_4fcc_87eb_e5515a0935c0);
    let count = enumerate(Some(vhci)).ok().map(|paths| {
        paths
            .iter()
            .map(|s| s.to_uppercase())
            .collect::<HashSet<_>>()
            .len()
    });
    let cli = tool(
        "HidHide",
        r"Nefarius Software Solutions\HidHide",
        &[
            r"x64\HidHideCLI.exe",
            "HidHideCLI.exe",
            r"x86\HidHideCLI.exe",
        ],
    )
    .is_some();
    status(
        count,
        isolated,
        cli,
        registered("usbip2_ude"),
        registered("HidHide"),
    )
}
// The explicit drivers endpoint and session preflight must observe changes
// immediately. Only periodic status polling is allowed to reuse a snapshot.
pub fn fresh_drivers() -> Value {
    let has = |key: &str| std::env::args_os().any(|s| s == key);
    let software = has("--ds-loopback-preview");
    let isolated = has("--isolated") || has("--ds-isolated-preview");
    if !software && (cfg!(feature = "full") || has("--ds-native-preview") || isolated) {
        return preview_drivers(isolated);
    }
    json!({"hidHideInstalled":false,"hidHideLocation":null,"usbInstalled":false,"usbVersion":null,
        "usbUninstaller":null,"usbReady":false,"canInstall":false,"usbUpgradeAvailable":false,
        "message":if software{"软件回环无需驱动。"}else{"普通模式不使用虚拟手柄，无需安装驱动。"},
        "usbControllerCount":null,"usbMessage":"","previewReady":false,"hidHideCliAvailable":false})
}

type Snapshot = Mutex<Option<(Instant, Value)>>;

fn polling_status(cache: &Snapshot, now: Instant, probe: impl FnOnce() -> Value) -> Value {
    if let Some((at, value)) = &*cache.lock().unwrap_or_else(|e| e.into_inner())
        && now.duration_since(*at) < Duration::from_secs(2)
    {
        return value.clone();
    }
    // A slow registry walk must not hold the cache lock or overwrite a newer
    // result obtained by a concurrent request.
    let fresh = probe();
    let mut cached = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, value)) = &*cached
        && *at >= now
    {
        return value.clone();
    }
    *cached = Some((now, fresh.clone()));
    fresh
}

pub fn drivers() -> Value {
    static CACHE: Snapshot = Mutex::new(None);
    polling_status(&CACHE, Instant::now(), fresh_drivers)
}

fn select(ids: Vec<String>) -> Result<String> {
    let mut candidates = HashSet::new();
    for id in ids {
        let id = id.to_ascii_uppercase();
        let Some(tail) = id
            .strip_prefix(r"USB\VID_20BC&PID_")
            .or_else(|| id.strip_prefix(r"USB\VID_20DD&PID_"))
        else {
            continue;
        };
        let Some((pid, instance)) = tail.split_once('\\') else {
            continue;
        };
        if catalog::receiver(pid)
            && (1..=180).contains(&instance.len())
            && instance
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"&_.-".contains(&b))
        {
            candidates.insert(id);
        }
    }
    ensure!(
        candidates.len() <= 1,
        "检测到多个接收器，无法确定目标。请只保留需要重启的接收器。"
    );
    candidates.into_iter().next().context(
        "未找到支持重启的 USB 接收器。请先按手柄的 Home 键，若仍无法连接，请检查接收器或重新插拔。",
    )
}

fn restart_arguments(confirmed: &str, current: Vec<String>) -> Result<String> {
    let target = select(current)?;
    ensure!(
        target.eq_ignore_ascii_case(confirmed),
        "接收器已改变，请重新确认。"
    );
    Ok(format!("/restart-device \"{target}\""))
}

// This operation is tray-only. Detect again after user confirmation and pass
// the validated USB parent directly to the system utility without a shell.
pub fn recover(app: &crate::App) -> Result<()> {
    let build = Key::open(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        KEY_WOW64_64KEY,
    )
    .ok()
    .and_then(|k| k.string("CurrentBuildNumber"))
    .and_then(|s| s.parse::<u32>().ok())
    .unwrap_or_default();
    ensure!(build >= 19041, "此功能需要 Windows 10 2004 或更新版本。");
    let target = select(enumerate(None)?)?;
    let prompt = wide(&format!(
        "请先按 Home 键唤醒手柄。若手柄仍无法连接，可尝试重启电脑端的 USB 接收器。此操作不能直接唤醒手柄。\n\n{target}\n\n连接到它的设备会短暂离线。此操作需要管理员权限，确认后 Windows 可能弹出 UAC 授权窗口。继续吗？"
    ));
    let title = w!("重启 USB 接收器");
    if unsafe {
        MessageBoxW(
            null_mut(),
            prompt.as_ptr(),
            title,
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    } != IDYES
    {
        return Ok(());
    }
    // The session can change while the confirmation dialog is open.
    let operation = app.begin_operation()?;
    let device_io = app.claim_device();
    ensure!(!app.session().active(), "请先停止当前会话。");
    let params = wide(&restart_arguments(&target, enumerate(None)?)?);
    let mut system = [0u16; 32768];
    let len = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
    ensure!(
        len > 0 && len < system.len() as u32,
        "无法读取 Windows 系统目录。"
    );
    let exe = wide(&format!(r"{}\pnputil.exe", from_wide(&system)));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: exe.as_ptr(),
        lpParameters: params.as_ptr(),
        lpDirectory: system.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info) == 0 {
            if GetLastError() == ERROR_CANCELLED {
                return Ok(());
            }
            bail!("无法启动 Windows 设备管理工具。")
        }
        ensure!(!info.hProcess.is_null(), "无法确认接收器重启状态。");
        let _child = OwnedHandle::from_raw_handle(info.hProcess);
        let mut code = 0;
        ensure!(
            WaitForSingleObject(info.hProcess, 30_000) == WAIT_OBJECT_0
                && GetExitCodeProcess(info.hProcess, &mut code) != 0,
            "无法确认接收器重启状态。"
        );
        ensure!(
            code == 0,
            "Windows 未确认接收器重启（代码 {code}）。请关闭占用手柄的应用后重试。"
        );
        drop(device_io);
        drop(operation);
        MessageBoxW(
            null_mut(),
            w!("Windows 已重启 USB 接收器。请按手柄的 Home 键，再到配置页刷新并确认连接。"),
            title,
            MB_OK,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn polling_expires_after_two_seconds_and_older_probe_cannot_overwrite_newer() {
        let cache = Snapshot::default();
        let start = Instant::now();
        assert_eq!(polling_status(&cache, start, || json!(1)), 1);
        assert_eq!(
            polling_status(&cache, start + Duration::from_millis(1999), || panic!(
                "cache miss"
            )),
            1
        );
        let now = start + Duration::from_secs(2);
        let result = polling_status(&cache, now, || {
            assert_eq!(
                polling_status(&cache, now + Duration::from_millis(1), || json!(3)),
                3
            );
            json!(2)
        });
        assert_eq!(result, 3);
    }
    #[test]
    fn recovery_rechecks_the_exact_usb_parent_after_confirmation() {
        let id = r"USB\VID_20DD&PID_518B\A&1";
        assert_eq!(
            restart_arguments(id, vec![id.to_lowercase()]).unwrap(),
            format!("/restart-device \"{id}\"")
        );
        for current in [
            vec![],
            vec![id.replace("20DD", "20BC")],
            vec![id.replace("A&1", "A&2")],
            vec![id.to_owned(), id.replace("A&1", "A&2")],
            vec![format!("{id}\" /remove-device \"X")],
        ] {
            assert!(restart_arguments(id, current).is_err());
        }
    }

    #[test]
    fn parent_only_and_no_ambiguity() {
        let ok = r"USB\VID_20BC&PID_5174\8&83B98&0&6";
        let standby = r"USB\VID_20DD&PID_5127\ABC-._";
        assert_eq!(select(vec![ok.into(), ok.to_lowercase()]).unwrap(), ok);
        assert_eq!(select(vec![standby.into()]).unwrap(), standby);
        assert!(select(vec![standby.into(), ok.into()]).is_err());
        for bad in [
            r"USB\VID_20BC&PID_5173\X",
            r"USB\VID_20BC&PID_5174&MI_01\X",
            r"HID\VID_20BC&PID_5174\X",
            r"USB\VID_20BC&PID_5174\X /remove-device",
        ] {
            assert!(select(vec![bad.into()]).is_err());
        }
    }
    #[test]
    fn isolated_needs_cli_and_service() {
        assert_eq!(
            status(Some(1), true, true, None, None)["previewReady"],
            false
        );
        assert_eq!(
            status(Some(1), true, true, None, Some(true))["previewReady"],
            true
        );
        assert_eq!(
            status(Some(2), false, false, None, None)["previewReady"],
            false
        );
        assert_eq!(
            status(None, false, false, None, None)["usbInstalled"],
            Value::Null
        );
        assert!(!local("."));
        assert!(!local(r"\\network\bin"));
        assert!(local(r"C:\Program Files"));
    }
}
