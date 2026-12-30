// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{
    discovery::{self, Gamepad},
    field, from_wide,
    native::{self, Request},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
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
    window: f64,
    count: u64,
    updated: Instant,
}

// A detached reader still owns the kernel buffers until cancellation
// completes. Do not stack new readers on its path during hotplug churn.
static READING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
pub(super) struct Reading(String);
impl native::Lease for Reading {}
impl Reading {
    pub(super) fn try_start(path: &str) -> Option<Self> {
        let key = path.to_uppercase();
        READING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone())
            .then(|| Self(key))
    }
}
impl Drop for Reading {
    fn drop(&mut self) {
        READING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stats.stop.store(true, Relaxed);
    }
}

fn collect(path: &str, pid: &str, stats: &Counter, lease: Reading) -> Result<()> {
    let file = discovery::open(path, GENERIC_READ, true)?;
    let c = discovery::caps(&file, pid)?;
    ensure!(
        c.UsagePage == 1 && matches!(c.Usage, 4 | 5) && c.InputReportByteLength > 0,
        "该接口未公开输入报告。"
    );
    unsafe {
        HidD_SetNumInputBuffers(file.as_raw_handle(), 512);
    }
    let mut io = Request::new(&file, c.InputReportByteLength, Arc::new(lease))?;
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
        let now = Instant::now();
        let reader = Self {
            path: path.clone(),
            sampled: now,
            stats: Arc::default(),
            last: None,
            window: 0.0,
            count: 0,
            updated: now,
        };
        let stats = reader.stats.clone();
        let pid = pid.to_owned();
        let Some(lease) = Reading::try_start(&path) else {
            reader.stats.failed.store(true, Relaxed);
            return reader;
        };
        if thread::Builder::new()
            .name("hid-reports".into())
            .spawn(move || {
                if collect(&path, &pid, &stats, lease).is_err() {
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
            let count = self.stats.completed.swap(0, Relaxed);
            self.last = Some(count as f64 / secs);
            self.window = secs;
            self.count = count;
            self.updated = now;
            self.sampled = now;
        }
        self.last
    }
}

#[derive(Default)]
struct State {
    devices: Vec<Value>,
    latest: Vec<Value>,
    latest_at: Option<Instant>,
    running: bool,
}
static MONITOR: LazyLock<(Mutex<State>, Condvar)> = LazyLock::new(Default::default);

fn activity_targets(previous: &[Value], devices: &[Value]) -> Vec<String> {
    devices
        .iter()
        .filter_map(|device| {
            let id = device["id"].as_str()?;
            let Some(old) = previous.iter().find(|old| old["id"] == device["id"]) else {
                return Some(id.to_owned());
            };
            (old["access"] != device["access"]
                || old["sessionAttached"] != device["sessionAttached"]
                || old["nativeButtons"] != device["nativeButtons"])
                .then(|| id.to_owned())
        })
        .collect()
}

pub fn observe(devices: &[Value]) {
    let (lock, signal) = &*MONITOR;
    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
    if devices == state.devices && (state.running || devices.is_empty()) {
        return;
    }
    if devices != state.devices {
        let ids: Vec<String> = devices
            .iter()
            .filter_map(|device| device["id"].as_str().map(str::to_owned))
            .collect();
        super::native::retain_buttons(&ids);
        super::mapped_input::retain(&ids);
        for device in devices {
            let Some(previous) = state.devices.iter().find(|old| old["id"] == device["id"]) else {
                continue;
            };
            if (previous["access"] != device["access"]
                || previous["sessionAttached"] != device["sessionAttached"]
                || previous["nativeButtons"] != device["nativeButtons"])
                && let Some(id) = device["id"].as_str()
            {
                super::native::forget_buttons(id);
            }
            if (previous["mappedPath"] != device["mappedPath"]
                || previous["containerId"] != device["containerId"]
                || previous["mappedPhysicalBindingVerified"]
                    != device["mappedPhysicalBindingVerified"]
                || previous["mappedInput"] != device["mappedInput"]
                || previous["hardwareCapabilities"]["mappedInput"]
                    != device["hardwareCapabilities"]["mappedInput"])
                && let Some(id) = device["id"].as_str()
            {
                super::mapped_input::forget(id);
            }
        }
        // A real attach or same-device mode change grants one throttled
        // refresh to that device only. Other devices in the list must not be
        // woken by an unrelated change.
        note_activity(&activity_targets(&state.devices, devices));
    }
    state.devices = devices.to_vec();
    state
        .latest
        .retain(|s| devices.iter().any(|d| d["id"] == s["deviceId"]));
    if state.latest.is_empty() {
        state.latest_at = None;
    }
    if !state.running {
        state.running = thread::Builder::new()
            .name("hid-monitor".into())
            .spawn(run)
            .is_ok();
    }
    signal.notify_one();
}
pub fn rates() -> Value {
    let state = MONITOR.0.lock().unwrap_or_else(|e| e.into_inner());
    let age = state.latest_at.map(|at| at.elapsed()).unwrap_or_default();
    let stale = age > Duration::from_secs(5);
    Value::Array(
        state
            .latest
            .iter()
            .map(|reading| {
                let mut reading = reading.clone();
                reading["sampleAgeMs"] = json!(age.as_millis() as u64);
                // A zero rate is a real measurement. Only a reading that has
                // stopped refreshing is stale; starting/unavailable keep their
                // own states instead of being reported as 0 reports/s.
                reading["stale"] = json!(stale && reading["state"] == "measuring");
                reading
            })
            .collect(),
    )
}

const BATTERY_INTERVAL: Duration = Duration::from_secs(15);
const BATTERY_STALE_AFTER: Duration = Duration::from_secs(45);
const ACTIVITY_TTL: Duration = Duration::from_secs(15);

// Keep-awake is owned by the tray heartbeat, but the HID monitor performs the
// independent 15-second battery query. The heartbeat updates this flag as soon
// as the saved option changes, without requiring a device rescan.
static KEEP_AWAKE: AtomicBool = AtomicBool::new(true);
static ACTIVITY: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

pub(super) fn set_keep_awake(enabled: bool) {
    KEEP_AWAKE.store(enabled, Relaxed);
}

/// A real attach, same-device mode change or explicit user refresh may ask for
/// one battery refresh while keep-awake is off. Grants are scoped to the named
/// devices and expire, so a delayed loop iteration cannot wake an idle device.
pub fn note_activity(ids: &[String]) {
    let now = Instant::now();
    let mut grants = ACTIVITY.lock().unwrap_or_else(|e| e.into_inner());
    grants.retain(|_, at| now.saturating_duration_since(*at) < ACTIVITY_TTL);
    for id in ids {
        grants.insert(id.clone(), now);
    }
}

fn activity_for(id: &str, now: Instant) -> Option<Instant> {
    let mut grants = ACTIVITY.lock().unwrap_or_else(|e| e.into_inner());
    let at = grants.get(id).copied()?;
    if now.saturating_duration_since(at) < ACTIVITY_TTL {
        Some(at)
    } else {
        grants.remove(id);
        None
    }
}

fn consume_activity(id: &str) {
    ACTIVITY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
}

#[derive(Clone)]
struct Battery {
    value: Value,
    at: Option<Instant>,
    checked: Option<Instant>,
}
type Batteries = HashMap<String, Battery>;

fn valid_battery(value: &Value) -> bool {
    value["percent"]
        .as_u64()
        .is_some_and(|percent| percent <= 100)
}

fn update_battery(
    device: &Value,
    batteries: &mut Batteries,
    now: Instant,
    keep_awake: impl FnOnce() -> bool,
    activity: Option<Instant>,
    read: impl FnOnce(&Value) -> Value,
) -> bool {
    let id = field(device, "id");
    if device["sessionAttached"] == true
        || device["access"] != "ready"
        || device["nativeButtons"] != true
    {
        batteries.remove(id);
        return false;
    }
    let entry = batteries.get(id);
    let checked = entry.and_then(|battery| battery.checked);
    let interval_elapsed = checked.is_none_or(|at| now.duration_since(at) >= BATTERY_INTERVAL);
    let activity_valid =
        activity.is_some_and(|at| now.saturating_duration_since(at) < ACTIVITY_TTL);
    // Read the option at the decision point for every query. A query already
    // in flight is allowed to finish, but no new background query starts once
    // keep-awake has been switched off.
    let due = if keep_awake() {
        interval_elapsed
    } else {
        interval_elapsed && activity_valid
    };
    if !due {
        return false;
    }
    let value = read(device);
    let valid = valid_battery(&value);
    if let Some(entry) = batteries.get_mut(id) {
        entry.checked = Some(now);
        // A failed or empty reply must not erase the last confirmed value or
        // make it look newer. Keep its original timestamp and let the UI show
        // the increasing age.
        if valid {
            entry.value = value;
            entry.at = Some(now);
        }
    } else {
        batteries.insert(
            id.into(),
            Battery {
                value: if valid { value } else { Value::Null },
                at: valid.then_some(now),
                checked: Some(now),
            },
        );
    }
    true
}

fn run() {
    let (lock, signal) = &*MONITOR;
    let mut readers: HashMap<String, Reader> = HashMap::new();
    let mut batteries = Batteries::new();
    loop {
        let devices = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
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
            let battery_now = Instant::now();
            let activity = activity_for(id, battery_now);
            let queried = update_battery(
                d,
                &mut batteries,
                battery_now,
                || KEEP_AWAKE.load(Relaxed),
                activity,
                native::battery,
            );
            if queried {
                consume_activity(id);
            }
            let keep_awake = KEEP_AWAKE.load(Relaxed);
            let battery = batteries.get(id);
            let battery_value = battery
                .map(|battery| battery.value.clone())
                .unwrap_or(Value::Null);
            let battery_age_ms = battery
                .and_then(|battery| battery.at)
                .map(|at| battery_now.duration_since(at).as_millis() as u64);
            let battery_checked_age_ms = battery
                .and_then(|battery| battery.checked)
                .map(|at| battery_now.duration_since(at).as_millis() as u64);
            let battery_stale =
                battery_age_ms.is_some_and(|age| age > BATTERY_STALE_AFTER.as_millis() as u64);
            let unique = devices.iter().filter(|v| v["pid"] == pid).count() == 1;
            let path = if inputs.iter().any(|i| i.pid == pid) {
                discovery::match_input(&inputs, pid, discovery::container(field(d, "path")), unique)
            } else {
                // Only the already verified BeiTong HID input may be opened
                // for rate monitoring. Flydigi's vendor HID collections are
                // enumeration-only evidence and must never be opened here.
                d["reportPath"]
                    .as_str()
                    .filter(|path| discovery::supported(path) == Some(pid))
            };
            if readers
                .get(id)
                .is_some_and(|r| path.is_none_or(|p| !r.path.eq_ignore_ascii_case(p)))
            {
                readers.remove(id);
            }
            let (hz, state, message, window, count, sample_age_ms) = if let Some(path) = path {
                let r = readers
                    .entry(id.into())
                    .or_insert_with(|| Reader::start(path.into(), pid));
                if r.stats.failed.load(Relaxed) {
                    readers.remove(id);
                    (
                        None,
                        "unavailable",
                        "输入接口不可用，正在重新检测；设备可能断开、被隐藏或占用。",
                        0.0,
                        0,
                        0,
                    )
                } else {
                    let now = Instant::now();
                    let hz = r.sample(now);
                    let (window, count) = (r.window, r.count);
                    let sample_age_ms = now.duration_since(r.updated).as_millis() as u64;
                    (
                        hz,
                        if hz.is_some() {
                            "measuring"
                        } else {
                            "starting"
                        },
                        "Windows HID 实收输入报告数／真实经过时间（约 1 秒窗口，最少 0.5 秒）。静止时可下降或为 0；此值不是配置档位，也不等于无线链路真实频率。",
                        window,
                        count,
                        sample_age_ms,
                    )
                }
            } else {
                (
                    None,
                    "unavailable",
                    "未找到可读取的原生手柄输入接口；设备隐藏或当前驱动可能未公开 HID 输入。",
                    0.0,
                    0,
                    0,
                )
            };
            latest.push(json!({
                "deviceId": id,
                "hertz": hz,
                "state": state,
                "message": message,
                "battery": battery_value,
                "batteryAgeMs": battery_age_ms,
                "batteryStale": battery_stale,
                "batteryCheckedAgeMs": battery_checked_age_ms,
                "batteryAuto": keep_awake,
                "label": "Windows HID 收包率",
                "rateKind": "windows-hid-received-reports",
                "rateUnit": "reports/s",
                "windowSeconds": if window > 0.0 { json!(window) } else { Value::Null },
                "windowMinSeconds": 0.5,
                "count": count,
                "sampleAgeMs": sample_age_ms,
            }));
        }
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if devices == state.devices {
            state.latest = latest;
            state.latest_at = Some(Instant::now());
            drop(
                signal
                    .wait_timeout(state, Duration::from_secs(1))
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_draining_reader_owns_its_path_until_completion() {
        let first = Reading::try_start("TEST-INPUT").unwrap();
        assert!(Reading::try_start("test-input").is_none());
        assert!(Reading::try_start("another").is_some());
        drop(first);
        assert!(Reading::try_start("test-input").is_some());
    }

    #[test]
    fn activity_targets_are_scoped_to_new_or_changed_devices() {
        let a = json!({"id":"a","sessionAttached":false,"access":"ready","nativeButtons":true});
        let b = json!({"id":"b","sessionAttached":false,"access":"ready","nativeButtons":true});
        let previous = vec![a.clone(), b.clone()];
        assert!(activity_targets(&previous, &[a.clone(), b.clone()]).is_empty());
        assert!(activity_targets(&previous, &[b.clone(), a.clone()]).is_empty());
        let mut changed = b.clone();
        changed["access"] = json!("grip");
        assert_eq!(
            activity_targets(&previous, &[a.clone(), changed]),
            vec!["b".to_owned()]
        );
        let c = json!({"id":"c","sessionAttached":false,"access":"ready","nativeButtons":true});
        assert_eq!(
            activity_targets(&previous, &[a.clone(), b.clone(), c]),
            vec!["c".to_owned()]
        );
    }

    #[test]
    fn battery_activity_is_per_device_expires_and_respects_keep_awake_off() {
        let mut batteries = Batteries::new();
        let one = json!({"id":"one","sessionAttached":false,"access":"ready","nativeButtons":true});
        let two = json!({"id":"two","sessionAttached":false,"access":"ready","nativeButtons":true});
        let now = Instant::now();
        let never = |_: &Value| -> Value { panic!("battery query not expected") };
        // Keep-awake off and no activity: the independent battery query must
        // not start on its own.
        assert!(!update_battery(
            &one,
            &mut batteries,
            now,
            || false,
            None,
            never
        ));
        assert!(batteries.is_empty());
        // One device's grant must not query its sibling.
        assert!(update_battery(
            &one,
            &mut batteries,
            now,
            || false,
            Some(now),
            |_| json!({"percent":0})
        ));
        assert!(!update_battery(
            &two,
            &mut batteries,
            now,
            || false,
            None,
            never
        ));
        assert_eq!(batteries["one"].value["percent"], 0);
        assert!(!batteries.contains_key("two"));
        assert!(update_battery(
            &two,
            &mut batteries,
            now,
            || false,
            Some(now),
            |_| json!({"percent":55})
        ));
        assert_eq!(batteries["two"].value["percent"], 55);
        // A grant inside the throttle stays pending; one that is 15 seconds
        // old must not fire when the throttle finally elapses.
        assert!(!update_battery(
            &one,
            &mut batteries,
            now + Duration::from_secs(14),
            || false,
            Some(now + Duration::from_secs(14)),
            never
        ));
        assert!(update_battery(
            &one,
            &mut batteries,
            now + Duration::from_secs(15),
            || false,
            Some(now + Duration::from_secs(14)),
            |_| json!({"percent":71})
        ));
        assert_eq!(batteries["one"].value["percent"], 71);
        assert!(!update_battery(
            &one,
            &mut batteries,
            now + Duration::from_secs(30),
            || false,
            Some(now + Duration::from_secs(15)),
            never
        ));
        assert_eq!(batteries["one"].value["percent"], 71);
        assert!(update_battery(
            &one,
            &mut batteries,
            now + Duration::from_secs(30),
            || false,
            Some(now + Duration::from_secs(30)),
            |_| json!({"percent":72})
        ));
        assert_eq!(batteries["one"].value["percent"], 72);
        // With keep-awake on, the original 15-second automatic cadence remains.
        assert!(!update_battery(
            &one,
            &mut batteries,
            now + Duration::from_secs(44),
            || true,
            None,
            never
        ));
        assert!(update_battery(
            &one,
            &mut batteries,
            now + Duration::from_secs(45),
            || true,
            None,
            |_| json!({"percent":73})
        ));
        assert_eq!(batteries["one"].value["percent"], 73);
        // Turning keep-awake off is honored at the next decision; no activity
        // means no background query, while a fresh explicit grant still does.
        let keep = std::cell::Cell::new(true);
        assert!(update_battery(
            &two,
            &mut batteries,
            now + Duration::from_secs(15),
            || keep.get(),
            None,
            |_| json!({"percent":56})
        ));
        keep.set(false);
        assert!(!update_battery(
            &two,
            &mut batteries,
            now + Duration::from_secs(30),
            || keep.get(),
            None,
            never
        ));
        assert!(update_battery(
            &two,
            &mut batteries,
            now + Duration::from_secs(30),
            || keep.get(),
            Some(now + Duration::from_secs(30)),
            |_| json!({"percent":57})
        ));
        assert_eq!(batteries["two"].value["percent"], 57);
        // A failed reply keeps the last confirmed value and its timestamp, so
        // the UI can mark it stale instead of inventing a fresh reading.
        assert!(update_battery(
            &one,
            &mut batteries,
            now + Duration::from_secs(60),
            || true,
            None,
            |_| Value::Null
        ));
        assert_eq!(batteries["one"].value["percent"], 73);
        assert_eq!(batteries["one"].at, Some(now + Duration::from_secs(45)));
        assert_eq!(
            batteries["one"].checked,
            Some(now + Duration::from_secs(60))
        );
        for (key, value) in [
            ("sessionAttached", json!(true)),
            ("access", json!("grip")),
            ("nativeButtons", json!(false)),
        ] {
            let mut hidden = one.clone();
            hidden[key] = value;
            assert!(!update_battery(
                &hidden,
                &mut batteries,
                now + Duration::from_secs(62),
                || true,
                None,
                never
            ));
            assert!(!batteries.contains_key("one"));
        }
    }

    #[test]
    fn half_second_window_minimum() {
        let start = Instant::now();
        let mut reader = Reader {
            path: String::new(),
            sampled: start,
            stats: Arc::default(),
            last: None,
            window: 0.0,
            count: 0,
            updated: start,
        };
        reader.stats.completed.store(125, Relaxed);
        assert_eq!(reader.sample(start + Duration::from_millis(250)), None);
        assert_eq!(
            reader.sample(start + Duration::from_millis(500)),
            Some(250.)
        );
        assert_eq!(reader.window, 0.5);
        assert_eq!(reader.count, 125);
        assert_eq!(reader.updated, start + Duration::from_millis(500));
        assert_eq!(reader.stats.completed.load(Relaxed), 0);
        reader.stats.completed.store(2, Relaxed);
        assert_eq!(reader.sample(start + Duration::from_millis(1500)), Some(2.));
        assert_eq!(reader.window, 1.0);
        assert_eq!(reader.count, 2);
        assert_eq!(reader.updated, start + Duration::from_millis(1500));
        reader.stats.completed.store(1000, Relaxed);
        assert_eq!(
            reader.sample(start + Duration::from_millis(2500)),
            Some(1000.)
        );
        assert_eq!(reader.window, 1.0);
        assert_eq!(reader.count, 1000);
        assert_eq!(reader.updated, start + Duration::from_millis(2500));
    }
}
