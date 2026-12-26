// SPDX-License-Identifier: GPL-3.0-only
use super::{Device, DualSense, Options, Presets, Profile, canonicalize};
use crate::hardware::{compatible_pids, supported};
use anyhow::{Result, anyhow, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    env, fs,
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    Storage::FileSystem::{MoveFileW, ReplaceFileW},
    System::SystemInformation::GetSystemTime,
};

pub fn data_dir() -> PathBuf {
    if let Some(path) = env::var_os("BT_HAPTICS_DATA_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return std::path::absolute(&path).unwrap_or(path);
    }
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData/Local")))
        .unwrap_or_else(env::temp_dir)
        .join("BT-Haptics-Public")
}

pub fn port(directory: &Path) -> u16 {
    let Ok(contents) = fs::read_to_string(directory.join("BT-Haptics.ini")) else {
        return 18821;
    };
    contents
        .trim_start_matches('\u{feff}')
        .lines()
        .rev()
        .find_map(|line| {
            let (key, val) = line.split_once('=')?;
            if !key.trim().eq_ignore_ascii_case("port") {
                return None;
            }
            val.trim().parse::<u16>().ok().filter(|p| *p >= 1024)
        })
        .unwrap_or(18821)
}

#[derive(PartialEq, Eq)]
pub(super) enum Kind {
    Profile,
    DualSense,
    Presets,
    Options,
}
pub(super) struct Paths {
    pub kind: Kind,
    pub own: PathBuf,
    model: PathBuf,
    others: Vec<PathBuf>,
    legacy: Option<PathBuf>,
    direct: bool,
}

fn newest(paths: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    paths
        .filter_map(|path| {
            let meta = path.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((meta.modified().ok()?, std::cmp::Reverse(path)))
        })
        .max()
        .map(|(_, p)| p.0)
}

fn append(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

impl Paths {
    pub fn new(root: &Path, device: &Value, kind: &str) -> Result<Self> {
        let (kind, suffix) = match kind {
            "profile" => (Kind::Profile, ".json"),
            "dualsense" => (Kind::DualSense, ".dualsense.json"),
            "presets" => (Kind::Presets, ".presets.json"),
            "options" => {
                return Ok(Self {
                    kind: Kind::Options,
                    own: root.join("app-options.json"),
                    model: root.join("app-options.json"),
                    others: vec![],
                    legacy: None,
                    direct: false,
                });
            }
            _ => bail!("未知配置类型。"),
        };
        let pid = device["pid"].as_str().unwrap_or("");
        ensure!(
            pid.len() == 4 && pid.bytes().all(|c| c.is_ascii_hexdigit()),
            "无效的设备型号。"
        );
        let model = root.join(format!("{pid}{suffix}"));
        let own = if supported(device["path"].as_str().unwrap_or("")) == Some(pid) {
            let id = device["id"].as_str().unwrap_or("");
            ensure!(
                id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
                "无效的设备标识。"
            );
            root.join(format!("{pid}-{id}{suffix}"))
        } else {
            model.clone()
        };
        let others = compatible_pids(pid)
            .iter()
            .filter(|p| !p.eq_ignore_ascii_case(pid))
            .map(|p| root.join(format!("{p}{suffix}")))
            .collect();
        let legacy = (kind == Kind::Profile).then(|| root.join("profile.json"));
        Ok(Self {
            kind,
            own,
            model,
            others,
            legacy,
            direct: Device::from(device).direct,
        })
    }
    fn primary(&self) -> PathBuf {
        if self.own.is_file() {
            self.own.clone()
        } else if self.model.is_file() {
            self.model.clone()
        } else {
            newest(self.others.iter().cloned()).unwrap_or_else(|| self.model.clone())
        }
    }
    pub fn existing(&self) -> PathBuf {
        let primary = self.primary();
        if self.direct
            && !primary.is_file()
            && let Some(legacy) = &self.legacy
        {
            return legacy.clone();
        }
        primary
    }
    pub fn backup(&self) -> PathBuf {
        let primary = append(&self.primary(), ".bak");
        if primary.is_file() {
            return primary;
        }
        if let Some(legacy) = &self.legacy {
            let file = append(legacy, ".bak");
            if file.is_file() {
                return file;
            }
        }
        newest(
            [&self.own, &self.model]
                .into_iter()
                .chain(&self.others)
                .map(|p| append(p, ".bak")),
        )
        .unwrap_or(primary)
    }
}

static WARNING: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

pub fn warning() -> Option<String> {
    WARNING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|(_, message)| message.clone())
}
fn now() -> SYSTEMTIME {
    let mut time = SYSTEMTIME::default();
    unsafe { GetSystemTime(&mut time) }
    time
}
fn warn(path: &Path, message: &str) -> String {
    let message = format!(
        "{}：{message}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    *WARNING.lock().unwrap_or_else(|e| e.into_inner()) = Some((path.into(), message.clone()));
    let log = path.with_file_name("configuration.log");
    if log.metadata().is_ok_and(|m| m.len() >= 256 * 1024) {
        let _ = fs::rename(&log, append(&log, ".1"));
    }
    if let Ok(mut out) = fs::OpenOptions::new().append(true).create(true).open(&log) {
        let t = now();
        let _ = writeln!(
            out,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z {message}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        );
    }
    message
}

pub(super) trait Document: DeserializeOwned + Serialize {
    const LIST: bool = false;
}
impl Document for Profile {}
impl Document for Options {}
impl Document for DualSense {}
impl Document for Presets {
    const LIST: bool = true;
}

enum Loaded<T> {
    Missing,
    Corrupt,
    Valid(T, Vec<u8>),
}

fn load<T: Document>(path: &Path) -> Result<Loaded<T>> {
    let mut attempts = 0;
    let bytes = loop {
        match fs::read(path) {
            Ok(data) => break data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Loaded::Missing),
            Err(_) if attempts < 2 => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => {
                return Err(anyhow!(e).context(warn(
                    path,
                    "暂时无法读取，已保留原文件。请检查占用和访问权限后重试。",
                )));
            }
        }
    };
    let Ok(mut value) =
        serde_json::from_slice::<Value>(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
    else {
        return Ok(Loaded::Corrupt);
    };
    let valid_root = if T::LIST {
        value.is_array()
    } else {
        value.is_object()
    };
    if !valid_root || canonicalize(&mut value).is_err() {
        return Ok(Loaded::Corrupt);
    }
    Ok(match serde_json::from_value(value) {
        Ok(document) => Loaded::Valid(document, bytes),
        Err(_) => Loaded::Corrupt,
    })
}

pub(super) fn read<T: Document>(path: &Path) -> Result<Option<T>> {
    match load(path)? {
        Loaded::Missing => Ok(None),
        Loaded::Valid(v, _) => Ok(Some(v)),
        Loaded::Corrupt => {
            // Read the backup *before* touching the original. A sharing
            // violation here is recoverable and must leave both files intact.
            let previous = load(&append(path, ".bak"))?;
            let t = now();
            let bad = append(
                path,
                &format!(
                    ".{:04}{:02}{:02}{:02}{:02}{:02}{:03}-{}.corrupt",
                    t.wYear,
                    t.wMonth,
                    t.wDay,
                    t.wHour,
                    t.wMinute,
                    t.wSecond,
                    t.wMilliseconds,
                    Uuid::new_v4().simple()
                ),
            );
            let (value, message) = match previous {
                Loaded::Valid(v, bytes) => {
                    replace(path, &bytes, Some(&bad))?;
                    (Some(v), "已自动恢复上一次保存的配置。")
                }
                _ => {
                    fs::rename(path, &bad)?;
                    (None, "没有可用备份，已载入默认值。")
                }
            };
            warn(
                path,
                &format!(
                    "损坏文件已保存在 {}。{message}",
                    bad.file_name().unwrap().to_string_lossy()
                ),
            );
            Ok(value)
        }
    }
}

pub(super) fn backup<T: Document>(path: &Path) -> Result<T> {
    match load(path)? {
        Loaded::Valid(v, _) => Ok(v),
        _ => bail!("当前连接暂无可恢复的备份。完成两次保存后可恢复上一版。"),
    }
}

pub(super) fn write<T: Document>(path: &Path, v: &T) -> Result<Value> {
    let backup = match load::<T>(path)? {
        Loaded::Missing => None,
        Loaded::Valid(..) => Some(append(path, ".bak")),
        Loaded::Corrupt => bail!("原配置损坏，请先重新加载并核对恢复结果。"),
    };
    let data = serde_json::to_value(v)?;
    replace(path, &serde_json::to_vec_pretty(&data)?, backup.as_deref())?;
    let mut warning = WARNING.lock().unwrap_or_else(|e| e.into_inner());
    if warning.as_ref().is_some_and(|(p, _)| p == path) {
        *warning = None;
    }
    Ok(data)
}

fn replace(path: &Path, bytes: &[u8], backup: Option<&Path>) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let temp = dir.join(format!("{}.tmp", Uuid::new_v4().simple()));
    let mut file = fs::File::create_new(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let dest = wide(path);
        let source = wide(&temp);
        // Keep backup and replacement in a single filesystem operation.
        // On first save, refuse an unexpected file created by another process.
        let ok = unsafe {
            if let Some(bak) = backup {
                ReplaceFileW(
                    dest.as_ptr(),
                    source.as_ptr(),
                    wide(bak).as_ptr(),
                    0,
                    std::ptr::null(),
                    std::ptr::null(),
                )
            } else {
                MoveFileW(source.as_ptr(), dest.as_ptr())
            }
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
