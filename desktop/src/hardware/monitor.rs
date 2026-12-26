// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{
    discovery::{self, Gamepad},
    field, from_wide,
    native::{self, Request},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::os::windows::io::AsRawHandle;
use std::ptr::null_mut;
use std::sync::{
    Arc, Condvar, LazyLock, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Devices::HumanInterfaceDevice::HidD_SetNumInputBuffers, Foundation::GENERIC_READ, UI::Input::*,
};

fn raw_inputs() -> Vec<Gamepad> {
    unsafe {
        let mut count = 0;
        let size = size_of::<RAWINPUTDEVICELIST>() as u32;
        if GetRawInputDeviceList(null_mut(), &mut count, size) == u32::MAX
            || count == 0
            || count > 16384
        {
            return vec![];
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let got = GetRawInputDeviceList(list.as_mut_ptr(), &mut count, size);
        if got as usize > list.len() {
            return vec![];
        }
        list[..got as usize]
            .iter()
            .filter(|e| e.dwType == RIM_TYPEHID)
            .filter_map(|entry| {
                let h = entry.hDevice;
                let mut n = size_of::<RID_DEVICE_INFO>() as u32;
                let mut info = RID_DEVICE_INFO {
                    cbSize: n,
                    ..Default::default()
                };
                if GetRawInputDeviceInfoW(h, RIDI_DEVICEINFO, (&raw mut info).cast(), &mut n)
                    == u32::MAX
                    || info.dwType != RIM_TYPEHID
                {
                    return None;
                }
                let hid = info.Anonymous.hid;
                if hid.dwVendorId != 0x20bc || hid.usUsagePage != 1 || !matches!(hid.usUsage, 4 | 5)
                {
                    return None;
                }
                n = 0;
                if GetRawInputDeviceInfoW(h, RIDI_DEVICENAME, null_mut(), &mut n) == u32::MAX
                    || !(1..=32768).contains(&n)
                {
                    return None;
                }
                let mut name = vec![0u16; n as usize + 1];
                if GetRawInputDeviceInfoW(h, RIDI_DEVICENAME, name.as_mut_ptr().cast(), &mut n)
                    == u32::MAX
                {
                    return None;
                }
                let path = from_wide(&name);
                Some(Gamepad {
                    container: discovery::container(&path),
                    path,
                    pid: format!("{:04X}", hid.dwProductId),
                })
            })
            .collect()
    }
}

#[derive(Default)]
struct Counter {
    completed: AtomicU64,
    stop: AtomicBool,
    failed: AtomicBool,
}
struct Reader {
    path: String,
    sampled: Instant,
    stats: Arc<Counter>,
    last: Option<f64>,
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.stats.stop.store(true, Relaxed);
    }
}

fn collect(path: &str, pid: &str, stats: &Counter) -> Result<()> {
    let file = discovery::open(path, GENERIC_READ, true)?;
    let c = discovery::caps(&file, pid)?;
    ensure!(
        c.UsagePage == 1 && matches!(c.Usage, 4 | 5) && c.InputReportByteLength > 0,
        "该接口未公开输入报告。"
    );
    unsafe {
        HidD_SetNumInputBuffers(file.as_raw_handle(), 512);
    }
    let mut io = Request::new(&file, c.InputReportByteLength)?;
    while !stats.stop.load(Relaxed) {
        io.begin(false)?;
        loop {
            if let Some(data) = io.wait(200)? {
                ensure!(!data.is_empty(), "输入接口已断开。");
                stats.completed.fetch_add(1, Relaxed);
                break;
            }
            if stats.stop.load(Relaxed) {
                return Ok(());
            }
        }
    }
    Ok(())
}
impl Reader {
    fn start(path: String, pid: &str) -> Self {
        let reader = Self {
            path: path.clone(),
            sampled: Instant::now(),
            stats: Arc::default(),
            last: None,
        };
        let stats = reader.stats.clone();
        let pid = pid.to_owned();
        if thread::Builder::new()
            .name("hid-reports".into())
            .spawn(move || {
                if collect(&path, &pid, &stats).is_err() {
                    stats.failed.store(true, Relaxed);
                }
            })
            .is_err()
        {
            reader.stats.failed.store(true, Relaxed);
        }
        reader
    }

    fn sample(&mut self, now: Instant) -> Option<f64> {
        let secs = now.duration_since(self.sampled).as_secs_f64();
        if secs >= 0.5 {
            self.last = Some(self.stats.completed.swap(0, Relaxed) as f64 / secs);
            self.sampled = now;
        }
        self.last
    }
}

#[derive(Default)]
struct State {
    devices: Vec<Value>,
    latest: Vec<Value>,
    running: bool,
}
static MONITOR: LazyLock<(Mutex<State>, Condvar)> = LazyLock::new(Default::default);

pub fn observe(devices: &[Value]) {
    let (lock, signal) = &*MONITOR;
    let mut state = lock.lock().unwrap();
    if devices == state.devices {
        return;
    }
    state.devices = devices.to_vec();
    state
        .latest
        .retain(|s| devices.iter().any(|d| d["id"] == s["deviceId"]));
    if !state.running {
        state.running = thread::Builder::new()
            .name("hid-monitor".into())
            .spawn(run)
            .is_ok();
    }
    signal.notify_one();
}
pub fn rates() -> Value {
    Value::Array(MONITOR.0.lock().unwrap().latest.clone())
}

fn run() {
    let (lock, signal) = &*MONITOR;
    let mut readers: HashMap<String, Reader> = HashMap::new();
    let mut batteries: HashMap<String, (Instant, Value)> = HashMap::new();
    loop {
        let devices = {
            let mut state = lock.lock().unwrap();
            if state.devices.is_empty() {
                state.running = false;
                return;
            }
            state.devices.clone()
        };
        let active = |id: &str| devices.iter().any(|d| d["id"] == id);
        readers.retain(|id, _| active(id));
        batteries.retain(|id, _| active(id));
        let inputs = raw_inputs();
        let mut latest = vec![];
        for d in &devices {
            let (id, pid) = (field(d, "id"), field(d, "pid"));
            if d["sessionAttached"] == true || d["access"] != "ready" || d["nativeButtons"] != true
            {
                batteries.remove(id);
            } else if batteries
                .get(id)
                .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(15))
            {
                let value = native::battery(d);
                batteries.insert(id.into(), (Instant::now(), value));
            }
            let battery = batteries.get(id).map(|(_, v)| v);
            let unique = devices.iter().filter(|v| v["pid"] == pid).count() == 1;
            let path = if inputs.iter().any(|i| i.pid == pid) {
                discovery::match_input(&inputs, pid, discovery::container(field(d, "path")), unique)
            } else {
                d["reportPath"].as_str()
            };
            if readers
                .get(id)
                .is_some_and(|r| path.is_none_or(|p| !r.path.eq_ignore_ascii_case(p)))
            {
                readers.remove(id);
            }
            let (hz, state, message) = if let Some(path) = path {
                let r = readers
                    .entry(id.into())
                    .or_insert_with(|| Reader::start(path.into(), pid));
                if r.stats.failed.load(Relaxed) {
                    readers.remove(id);
                    (
                        None,
                        "unavailable",
                        "输入接口不可用，正在重新检测；设备可能断开、被隐藏或占用。",
                    )
                } else {
                    let hz = r.sample(Instant::now());
                    (
                        hz,
                        if hz.is_some() {
                            "measuring"
                        } else {
                            "starting"
                        },
                        "Windows HID 实收输入报告／秒（约 1 秒窗口）。转动摇杆观察；静止时驱动可能减少上报。此值不等于无线链路标称速率。",
                    )
                }
            } else {
                (
                    None,
                    "unavailable",
                    "未找到可读取的原生手柄输入接口；设备隐藏或当前驱动可能未公开 HID 输入。",
                )
            };
            latest.push(
                json!({"deviceId":id,"hertz":hz,"state":state,"message":message,"battery":battery}),
            );
        }
        let mut state = lock.lock().unwrap();
        if devices == state.devices {
            state.latest = latest;
            drop(signal.wait_timeout(state, Duration::from_secs(1)).unwrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn half_second_window_minimum() {
        let mut reader = Reader {
            path: String::new(),
            sampled: Instant::now(),
            stats: Arc::default(),
            last: None,
        };
        reader.stats.completed.store(125, Relaxed);
        let start = reader.sampled;
        assert_eq!(reader.sample(start + Duration::from_millis(250)), None);
        assert_eq!(
            reader.sample(start + Duration::from_millis(500)),
            Some(250.)
        );
        assert_eq!(reader.stats.completed.load(Relaxed), 0);
    }
}
