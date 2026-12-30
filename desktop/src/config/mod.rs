// SPDX-License-Identifier: GPL-3.0-only
//! Public HTTP and session values are camelCase JSON. Deserialize once at
//! each boundary so invalid typed fields never silently overwrite a profile.
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{LazyLock, Mutex},
};

macro_rules! record {
    ($name:ident { $($field:ident : $ty:ty = $default:expr),* $(,)? }) => {
        #[derive(Clone, serde::Serialize, serde::Deserialize)]
        #[serde(default, rename_all="camelCase")]
        pub(in crate::config) struct $name { $(pub(in crate::config) $field: $ty),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $default),* } }
        }
    };
}

#[path = "../../../engine/src/settings.rs"]
pub(crate) mod layout;
mod profile;
// Filter code is invoked by padlink, which compiles the same source.
#[allow(dead_code)]
mod sticks;
mod store;
#[cfg(test)]
mod tests;
mod wire;

use profile::{Device, Profile};
pub(crate) use store::decode_text;
#[cfg(test)]
pub(crate) use store::set_test_write_delay;
use store::{Kind, Paths};
pub use store::{data_dir, port, warning};

// Distinguish invalid data from a valid configuration that conflicts with
// the running session. Only the latter should prompt the client to retry.
#[derive(Debug)]
enum ConfigError {
    MissingBackup,
    Invalid(String),
    Conflict(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::MissingBackup => "当前连接暂无可恢复的备份。完成两次保存后可恢复上一版。",
            Self::Invalid(message) => message,
            Self::Conflict(message) => message,
        })
    }
}
impl std::error::Error for ConfigError {}

fn invalid_data(message: impl Into<String>) -> ConfigError {
    ConfigError::Invalid(message.into())
}

pub(crate) fn invalid(message: impl Into<String>) -> anyhow::Error {
    invalid_data(message).into()
}

pub(crate) fn conflict(message: impl Into<String>) -> anyhow::Error {
    ConfigError::Conflict(message.into()).into()
}

pub(crate) fn error_status(e: &anyhow::Error) -> Option<u16> {
    Some(match e.downcast_ref::<ConfigError>()? {
        ConfigError::MissingBackup => 404,
        ConfigError::Invalid(_) => 400,
        ConfigError::Conflict(_) => 412,
    })
}

record!(DualSense {
    gains: Option<Vec<i32>> = None,
    enabled: Option<Vec<bool>> = None,
    motion_enabled: bool = false,
    touch_enabled: bool = false,
    trigger_effects: bool = false,
    trigger_vibration: bool = false,
    native_priority: bool = false,
    audio_vibration: bool = false,
    audio_source_explicit: bool = false,
    sticks: Option<sticks::Stick> = None
});
record!(Shortcut {
    enabled: bool = false,
    modifiers: i32 = 6,
    virtual_key: i32 = 120,
    modes: i32 = 7,
    native_pulses: i32 = 1,
    audio_pulses: i32 = 3,
    dual_sense_pulses: i32 = 2,
    pad_enabled: bool = false,
    pad_chord: u32 = 160
});
record!(Options {
    theme: String = "red".into(),
    close_action: String = "ask".into(),
    shortcut: Option<Shortcut> = None,
    playback_gains: Option<BTreeMap<String, i32>> = None,
    start_at_login: bool = false,
    keep_awake: bool = true
});
record!(Preset {
    name: Option<String> = None,
    settings: Option<Profile> = None
});
type Presets = Vec<Option<Preset>>;
record!(Pack {
    version: i32 = 0,
    model: Option<String> = None,
    model_code: Option<String> = None,
    product_id: Option<String> = None,
    presets: Option<Presets> = None
});

// Legacy files and exports have PascalCase keys, HTTP uses camelCase, and
// both have always accepted case-insensitive names. Never rewrite IDs inside
// playbackGains, which may themselves happen to look like property names.
static FIELDS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    use profile::*;
    let mut fields = HashMap::new();
    for v in [
        json!(Profile::default()),
        json!(Switches::default()),
        json!(Channel::default()),
        json!(Trigger::default()),
        json!(Overrides::default()),
        json!(Effects::default()),
        json!(Rack::default()),
        json!(Node::default()),
        json!(Mixer::default()),
        json!(DualSense::default()),
        json!(sticks::Stick::default()),
        json!(Shortcut::default()),
        json!(Options::default()),
        json!(Preset::default()),
        json!(Pack::default()),
    ] {
        for field in v.as_object().unwrap().keys() {
            fields.insert(field.to_ascii_lowercase(), field.clone());
        }
    }
    fields
});

// Only validate nesting where the current record defines that field. An
// extension named "Right" on Profile has no relation to Stick.Right.
#[derive(Clone, Copy)]
enum Scope {
    Profile,
    DualSense,
    Options,
    Presets,
    Preset,
    Pack,
    Stick,
    Overrides,
    Rack,
    Channel,
    Leaf,
}

fn records(value: &mut Value, scope: Scope) -> Result<()> {
    let items = value
        .as_array_mut()
        .ok_or_else(|| invalid_data("配置列表格式无效。"))?;
    for item in items.iter_mut().filter(|v| !v.is_null()) {
        canonicalize(item, scope)?;
    }
    Ok(())
}

fn canonicalize(value: &mut Value, scope: Scope) -> Result<()> {
    if matches!(scope, Scope::Presets) {
        return records(value, Scope::Preset);
    }
    // Serde also accepts positional arrays for named structs. A hand-edited
    // [] must not become a default record on save.
    let map = value
        .as_object_mut()
        .ok_or_else(|| invalid_data("配置格式无效，需要对象。"))?;
    for (key, mut val) in std::mem::take(map) {
        let Some(name) = FIELDS.get(&key.to_ascii_lowercase()) else {
            continue;
        };
        if val.is_null() {
            if matches!(
                name.as_str(),
                "curve"
                    | "theme"
                    | "closeAction"
                    | "audioResponse"
                    | "sourceMode"
                    | "adaptiveGripCurve"
                    | "voiceFilter"
                    | "flydigiGripStyle"
                    | "flydigiInputSource"
            ) {
                continue;
            }
        } else {
            match (scope, name.as_str()) {
                (Scope::Pack, "presets") => records(&mut val, Scope::Preset)?,
                (Scope::Preset, "settings") => canonicalize(&mut val, Scope::Profile)?,
                (Scope::Profile, "channels") => records(&mut val, Scope::Channel)?,
                (Scope::Profile, "triggers") => canonicalize(&mut val, Scope::Overrides)?,
                (Scope::Profile, "rack") => canonicalize(&mut val, Scope::Rack)?,
                (Scope::Rack, "nodes") => records(&mut val, Scope::Leaf)?,
                (Scope::DualSense, "sticks") | (Scope::Stick, "right") => {
                    canonicalize(&mut val, Scope::Stick)?
                }
                (Scope::Profile, "effects" | "previousChannels")
                | (Scope::Rack, "mixer")
                | (Scope::Overrides, "left" | "right")
                | (Scope::Stick, "lt" | "rt")
                | (Scope::Options, "shortcut") => canonicalize(&mut val, Scope::Leaf)?,
                (Scope::Channel, "points")
                    if val
                        .as_array()
                        .is_some_and(|points| points.iter().any(Value::is_null)) =>
                {
                    val = Value::Null
                }
                _ => {}
            }
        }
        map.insert(name.clone(), val);
    }
    Ok(())
}
impl DualSense {
    fn normalized(mut self) -> Self {
        let gains = self
            .gains
            .take()
            .filter(|v| v.len() == 4)
            .unwrap_or_else(|| vec![65; 4]);
        self.gains = Some(
            gains
                .into_iter()
                .enumerate()
                .map(|(i, g)| g.clamp(0, if i < 2 { 100 } else { 200 }))
                .collect(),
        );
        self.enabled = Some(
            self.enabled
                .take()
                .filter(|v| v.len() == 4)
                .unwrap_or_else(|| vec![true; 4]),
        );
        if let Some(s) = &mut self.sticks {
            s.normalize();
        }
        self
    }
}

fn is_game(key: &str) -> bool {
    key.get(.."game-process:".len())
        .is_some_and(|s| s.eq_ignore_ascii_case("game-process:"))
}
// Match the old ordinal comparison: never expand a single letter into
// several (e.g. ß -> SS) or fold dotless i and long s into ASCII.
fn ordinal_key(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii() {
                return c.to_ascii_uppercase();
            }
            let mut upper = c.to_uppercase();
            let first = upper.next().unwrap_or(c);
            if first.is_ascii() || upper.next().is_some() {
                c
            } else {
                first
            }
        })
        .collect()
}
pub fn gain_key(endpoint: &str, preset: &str) -> String {
    if is_game(endpoint) && !preset.is_empty() {
        format!("{endpoint}:{preset}")
    } else {
        endpoint.into()
    }
}
// Keep the public endpoint label and legacy options map intact. An old global
// calibration is not evidence that this physical controller needs the same dB.
// New writes are scoped to the stable per-device profile, source and endpoint.
pub fn scoped_gain_key(
    device: &Value,
    scope: &str,
    endpoint: &str,
    preset: &str,
) -> Option<String> {
    use sha2::{Digest, Sha256};
    let key = device["settingsKey"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| device["id"].as_str().filter(|s| !s.is_empty()))?;
    if !matches!(
        scope,
        "system" | "process" | "adapter" | "rear" | "apex-ring" | "ds-system"
    ) || endpoint.is_empty()
        || key.len() > 128
        || !key.bytes().all(|b| b.is_ascii_graphic())
    {
        return None;
    }
    let mut hash = Sha256::new();
    for part in [
        key.to_ascii_uppercase(),
        scope.to_owned(),
        ordinal_key(&gain_key(endpoint, preset)),
    ] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    Some(format!(
        "device-gain-v2:{}",
        hex::encode_upper(hash.finalize())
    ))
}
pub fn playback_gain(gains: &Value, key: &str) -> i32 {
    let lookup = |s: &str| {
        let folded = ordinal_key(s);
        gains
            .as_object()?
            .iter()
            .find(|(id, _)| ordinal_key(id) == folded)?
            .1
            .as_i64()
    };
    lookup(key)
        .or_else(|| {
            if is_game(key) {
                lookup("game-process")
            } else {
                None
            }
        })
        .unwrap_or(0)
        .clamp(-24, 24) as i32
}
impl Options {
    fn normalized(mut self, save: bool) -> Self {
        if save {
            if !matches!(self.theme.as_str(), "light" | "dark") {
                self.theme = "red".into();
            }
            if !matches!(self.close_action.as_str(), "tray" | "exit") {
                self.close_action = "ask".into();
            }
        }
        let mut normalized = BTreeMap::new();
        let mut ids = HashMap::new();
        for (key, value) in self.playback_gains.take().unwrap_or_default() {
            if key.trim().is_empty() || (value == 0 && !is_game(&key)) {
                continue;
            }
            let id = ids.entry(ordinal_key(&key)).or_insert(key);
            normalized.insert(id.clone(), value.clamp(-24, 24));
        }
        self.playback_gains = Some(normalized);
        self
    }
}

pub fn defaults(device: &Value) -> Value {
    json!({"profile":Profile::factory(device.into()),"dualSense":DualSense::default().normalized()})
}

fn normalized_profile(device: &Value, profile: Value) -> Result<Profile> {
    normalized_profile_for(Device::from(device), profile)
}
fn normalized_profile_for(d: Device, mut profile: Value) -> Result<Profile> {
    canonicalize(&mut profile, Scope::Profile)?;
    let mut p = serde_json::from_value::<Profile>(profile)?;
    if d.direct {
        p.normalize(d);
    } else {
        p.restore(d);
    }
    Ok(p)
}
pub fn normalize(device: &Value, profile: Value) -> Value {
    normalized_profile(device, profile)
        .map(|p| json!(p))
        .unwrap_or(Value::Null)
}
pub fn validate(profile: &Value) -> Result<()> {
    serde_json::from_value::<Profile>(profile.clone())?.validate()
}
pub fn source_mode(profile: &Value) -> &str {
    match profile["sourceMode"].as_str() {
        Some(mode @ ("deep" | "pure" | "full")) => mode,
        _ => "custom",
    }
}
fn full_device_issue(device: &Value) -> Option<String> {
    let bridge = &device["dsBridge"];
    let d = Device::from(device);
    let policy = d.policy();
    let issue: Option<String> = match policy {
        Some(crate::capability::Policy::R4) => Some(
            "R4 的握把与扳机共用传统震动指令（0x16），无法让游戏独占握把并同时由音频驱动肩/扳机。"
                .into(),
        ),
        Some(crate::capability::Policy::G4) => {
            Some("G4 没有独立肩/扳机音频位置，无法实现全感分区协同。".into())
        }
        Some(crate::capability::Policy::S6 | crate::capability::Policy::F4) => None,
        _ => Some(
            "全感模式仅支持已验证独立所有权的 S6/F4（forceTriggers）设备；未知或缺失的 policy 不会放行。"
                .into(),
        ),
    };
    if let Some(issue) = issue {
        return Some(issue);
    }
    let policy = policy.expect("checked above");
    if bridge["policy"].as_str() != Some(policy.as_str()) {
        return Some(
            "全感模式仅支持已验证独立所有权的 S6/F4（forceTriggers）设备；未知或缺失的 policy 不会放行。"
                .into(),
        );
    }
    if bridge["version"] != 1 {
        return Some("设备能力声明版本未知，无法确认全感模式的独立所有权。".into());
    }
    if device["linear"] == true || device["sharedTriggers"] == true {
        return Some(
            "当前设备为 shared linear 或共用扳机指令，游戏震动与扳机共用指令，无法实现全感分区协同。"
                .into(),
        );
    }
    if device["forceTriggers"] != true {
        return Some("全感模式仅支持已验证独立所有权的 S6/F4（forceTriggers）设备。".into());
    }
    if device["input"] != true {
        return Some("全感模式需要唯一匹配的物理 XInput 输入，游戏才能直通握把。".into());
    }
    if device["direct"] != true {
        return Some("全感模式需要可独立直通握把与音频位置的设备能力。".into());
    }
    if device["nativeRhythm"] != true {
        return Some("全感模式需要支持原生音频驱动的鲲鹏手柄。".into());
    }
    let expected_shoulders = policy == crate::capability::Policy::S6;
    if device["shoulders"] != expected_shoulders
        || bridge["shoulders"] != expected_shoulders
        || bridge["triggerKind"] != "force"
    {
        return Some("设备能力与 S6/F4 独立所有权声明冲突，无法使用全感模式。".into());
    }
    if bridge["eligible"] != true || bridge.get("reason") != Some(&Value::Null) {
        return Some("全感模式需要已证实唯一在线、未占用且可用的物理手柄目标。".into());
    }
    None
}
// Session-start guard shared by HTTP and the session owner. Pure mode is a
// promise not to create a worker, so it must fail before any spawn or output.
pub fn start_guard(device: &Value, profile: &Value) -> Result<()> {
    let p = normalized_profile(device, profile.clone())?;
    let d = Device::from(device);
    let route = d.route(&p);
    ensure!(
        p.source_mode == "custom" || !p.adapter_input,
        "显式来源模式只使用本机音频（系统混音或选定游戏进程），不能启用外部适配器输入；请关闭「允许本机游戏适配器」或切回自定义来源。"
    );
    if p.source_mode == "pure" {
        bail!(
            "纯净模式仅使用游戏物理 XInput 直通；本应用不会启动音频、合成或输出工作线程，请在游戏内开启震动。"
        );
    }
    if device["brand"] == "flydigi" || device["provider"] == "flydigi" {
        ensure!(
            device["brand"] == "flydigi"
                && device["provider"] == "flydigi"
                && device["directGripCandidate"] == true,
            "飞智 APEX 5 有线直接 HID 候选未通过严格扫描：仅保留只读诊断，禁止应用马达输出。"
        );
        ensure!(
            matches!(p.source_mode.as_str(), "custom" | "deep"),
            "飞智 APEX 5 仅支持自定义/深感双握把连续音频；纯通、全感、适配器输入及其他来源模式不会启动输出。"
        );
        ensure!(
            p.audio_response == "continuous"
                && p.grip
                && p.audio_grip
                && !p.shoulder
                && !p.trigger
                && !p.shoulder_press
                && !p.trigger_press,
            "飞智 APEX 5 仅允许双握把连续音频；肩键、扳机、阻力、适配器输入和全感模式均被禁止。"
        );
        ensure!(
            !matches!(
                p.flydigi_input_source.as_str(),
                "rear" | "apex-ring" | "telemetry"
            ) || p.source_mode == "custom",
            "飞智后置 PCM／外部实时混音仅支持自定义来源；深感模式请选择系统或进程混音。"
        );
    }
    if p.source_mode == "full"
        && let Some(issue) = full_device_issue(device)
    {
        bail!("{issue}");
    }
    if p.source_mode == "deep" && device["nativeRhythm"] != true && device["gripContinuous"] != true
    {
        bail!("深感模式需要支持原生音频直驱的鲲鹏手柄。");
    }
    p.validate()?;
    if p.source_mode == "deep" && device["gripContinuous"] == true {
        ensure!(
            p.audio_response == "continuous" && p.grip && p.audio_grip && !p.shoulder && !p.trigger,
            "飞智 APEX 5 深感模式仅支持双握把连续音频；请重新应用深感或切回自定义。"
        );
    }
    let shoulder = route.channels[0] && p.shoulder;
    let trigger = route.channels[4] && p.active_trigger();
    let has_output = shoulder || route.channels[2] || trigger;
    if p.source_mode == "deep" {
        ensure!(
            has_output,
            "深感模式需要至少一个设备支持的已启用音频输出通道；不会自动开启已关闭的通道。"
        );
    } else if p.source_mode == "full" {
        ensure!(
            shoulder || trigger,
            "全感模式需要至少一个设备支持的已启用肩键或扳机音频位置；不会自动开启已关闭的通道。"
        );
    } else {
        ensure!(
            has_output,
            "当前没有设备支持的已启用音频输出位置；请先开启握把、肩键或扳机后再启动。不会自动开启已关闭的通道。"
        );
    }
    Ok(())
}
pub fn dualsense(mut body: Value) -> Result<Value> {
    canonicalize(&mut body, Scope::DualSense)?;
    Ok(json!(
        serde_json::from_value::<DualSense>(body)?.normalized()
    ))
}
// Explicit "grip-only compatibility" mode: keep the existing continuous path
// (audio-driven grips only) and remember the previous switches so the native,
// press-gated or game-preset selections can be restored later.
pub fn grip_compatible(device: &Value, profile: &Value) -> Result<Value> {
    let mut p = normalized_profile(device, profile.clone())?;
    ensure!(
        p.source_mode != "pure",
        "纯净模式是独立保存的来源选择；请先切换到自定义来源并保存，再使用仅双握把兼容模式。"
    );
    if p.audio_response != "continuous"
        || p.shoulder
        || p.trigger
        || !p.grip
        || !p.audio_grip
        || p.source_mode != "custom"
    {
        p.previous_channels = Some(profile::Switches {
            shoulder: p.shoulder,
            grip: p.grip,
            audio_grip: p.audio_grip,
            trigger: p.trigger,
            trigger_press: p.trigger_press,
        });
    } else {
        return Ok(profile.clone());
    }
    p.audio_response = "continuous".into();
    p.shoulder = false;
    p.shoulder_press = false;
    p.trigger = false;
    p.trigger_press = false;
    p.adaptive_triggers = false;
    p.adaptive_resistance = false;
    p.grip = true;
    p.audio_grip = true;
    p.source_mode = "custom".into();
    p.blend_enabled = false;
    p.game_preset = None;
    p.dialogue = false;
    p.dialogue_strength = Some(0);
    p.bgm = Some(false);
    p.grip_bgm = false;
    p.shoulder_bgm = false;
    p.low_latency_dialogue = false;
    p.normalize(device.into());
    p.validate()?;
    Ok(json!(p))
}
// Persist a grip-only switch with a full recovery point: when the device file
// does not exist yet (defaults or inherited sibling profile), save the whole
// current profile as its backup first so "restore backup" can undo the switch.
pub fn write_grip_compatible(
    root: &Path,
    device: &Value,
    current: &Value,
    next: Value,
) -> Result<Value> {
    let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let paths = Paths::new(root, device, "profile")?;
    let d = device.into();
    let mut profile: Profile = serde_json::from_value(next)?;
    profile.normalize(d);
    profile.validate()?;
    let mut previous: Profile = serde_json::from_value(current.clone())?;
    previous.normalize(d);
    if serde_json::to_value(&profile)? == serde_json::to_value(&previous)? {
        // Idempotent repeat: never rotate the recovery point again.
        return Ok(serde_json::to_value(&previous)?);
    }
    if !paths.own.is_file() {
        let data = serde_json::to_vec_pretty(&serde_json::to_value(&profile)?)?;
        let recovery = serde_json::to_vec_pretty(&serde_json::to_value(&previous)?)?;
        store::install_new_with_recovery(
            &paths.own,
            &data,
            Some((&paths.own_backup(), &recovery)),
        )?;
        return Ok(serde_json::to_value(&profile)?);
    }
    store::write(&paths.own, &profile)
}
// Deserialize the whole options record before any side effect such as the
// Windows startup entry is touched. Normalization mirrors a saved file.
pub fn options(mut body: Value) -> Result<Value> {
    canonicalize(&mut body, Scope::Options)?;
    let options: Options = serde_json::from_value(body)?;
    Ok(json!(options.normalized(true)))
}
pub fn validate_options(body: &Value) -> Result<()> {
    options(body.clone()).map(|_| ())
}
/// Session status depends on the effective trigger output, including independent
/// left/right overrides. Compute these once whenever the active profile changes.
pub fn audio_flags(device: &Value, profile: &Value) -> Result<(bool, bool, bool)> {
    let p = normalized_profile(device, profile.clone())?;
    let d = Device::from(device);
    let route = d.route(&p);
    let blending = p.blending();
    let shoulder_press = d.shoulders && p.shoulder && p.shoulder_press;
    let trigger = route.channels[4] && p.active_trigger();
    let force = d.supports_force();
    let requires_binding = shoulder_press
        || if p.audio_response == "continuous" {
            route.channels[2] || (trigger && (!d.linear || p.trigger_press))
        } else {
            let resistance =
                (p.audio_response == "adaptive" || blending) && p.adaptive_resistance && force;
            trigger
                && p.trigger_press
                && (4..=5).any(|i| {
                    let tuning = p.output(d, i);
                    tuning.kick > 0 || (resistance && tuning.base > 0)
                })
        };
    Ok((requires_binding, blending, p.dialogue_level() > 0))
}
pub fn settings(device: &Value, profile: &Value, generation: i32, gain: i32) -> Result<Vec<u8>> {
    settings_for(Device::from(device), profile, generation, gain)
}
// This fixed model is used only by probe::audio's non-hardware worker.
// The actual settings/session entry point above always checks the HID identity.
pub(crate) fn preview_settings(profile: &Value) -> Result<Vec<u8>> {
    settings_for(Device::offline_preview(), profile, 0, 0)
}
fn settings_for(d: Device, profile: &Value, generation: i32, gain: i32) -> Result<Vec<u8>> {
    let p = normalized_profile_for(d, profile.clone())?;
    // Defense in depth: even a caller that skipped validate/start_guard must
    // never hand the engine an explicit mode with the loopback adapter bit set.
    ensure!(
        p.source_mode == "custom" || !p.adapter_input,
        "显式来源模式只使用本机音频（系统混音或选定游戏进程），不能启用外部适配器输入。"
    );
    Ok(wire::encode(d, &p, generation, gain))
}

const TOO_MANY: &str = "预设数量过多，请先删除部分预设。";
const MAX_PRESETS: usize = 200;

fn normalize_presets(d: Device, presets: &mut Presets, current: &Presets) -> Result<()> {
    ensure!(
        presets.len() <= MAX_PRESETS || presets.len() < current.len(),
        invalid_data(TOO_MANY)
    );
    let old_names: HashSet<_> = current
        .iter()
        .flatten()
        .filter_map(|p| p.name.as_deref())
        .collect();
    let old_settings: HashMap<String, Value> = current
        .iter()
        .flatten()
        .filter_map(|p| {
            let name = p.name.as_deref()?.trim();
            let settings = p.settings.as_ref()?;
            Some((ordinal_key(name), serde_json::to_value(settings).ok()?))
        })
        .collect();
    let mut names = HashSet::new();
    for (i, item) in presets.iter_mut().enumerate() {
        let invalid = || invalid_data(format!("第 {} 个预设名称无效。", i + 1));
        let p = item.as_mut().ok_or_else(invalid)?;
        let name = p.name.as_mut().ok_or_else(invalid)?;
        let settings = p.settings.as_mut().ok_or_else(invalid)?;
        ensure!(!name.trim().is_empty(), invalid());
        ensure!(
            name.trim().encode_utf16().count() <= 40
                || old_names.contains(name.as_str())
                || old_names.contains(name.trim()),
            invalid_data(format!("第 {} 个预设名称不能超过 40 个字符。", i + 1))
        );
        *name = name.trim().into();
        let key = ordinal_key(name);
        ensure!(
            names.insert(key.clone()),
            invalid_data("预设名称不能重复。")
        );
        settings.restore(d);
        let unchanged = old_settings
            .get(&key)
            .is_some_and(|old| serde_json::to_value(&*settings).ok().as_ref() == Some(old));
        if !unchanged {
            settings.validate()?;
        }
    }
    Ok(())
}

fn usable_presets(list: &mut Presets, d: Device) {
    list.retain_mut(|entry| {
        let Some(p) = entry.as_mut() else {
            return false;
        };
        if p.name.as_deref().is_none_or(|name| name.trim().is_empty()) {
            return false;
        }
        let Some(settings) = p.settings.as_mut() else {
            return false;
        };
        settings.restore(d);
        true
    });
}

fn load_presets(path: &Path, d: Device) -> Result<Presets> {
    let mut list: Presets = store::read(path)?.unwrap_or_default();
    usable_presets(&mut list, d);
    Ok(list)
}

// A non-empty backup with no usable entries is not an empty list to restore:
// it must not replace the user's current presets.
fn usable_backup_presets(path: &Path, d: Device) -> Result<Presets> {
    let mut list: Presets = store::backup(path)?;
    let had_entries = !list.is_empty();
    usable_presets(&mut list, d);
    if had_entries && list.is_empty() {
        bail!(ConfigError::MissingBackup);
    }
    Ok(list)
}

// One configuration transaction at a time, including import read/merge/write.
// Audio and input workers never take this lock.
static GATE: Mutex<()> = Mutex::new(());
pub fn read(root: &Path, device: &Value, kind: &str) -> Result<Value> {
    let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let paths = Paths::new(root, device, kind)?;
    let d = device.into();
    let path = paths.existing();
    Ok(match paths.kind {
        Kind::Profile => {
            let mut p = store::read::<Profile>(&path)?.unwrap_or_else(|| Profile::factory(d));
            p.restore(d);
            json!(p)
        }
        Kind::DualSense => json!(
            store::read::<DualSense>(&path)?
                .unwrap_or_default()
                .normalized()
        ),
        Kind::Presets => json!(load_presets(&path, d)?),
        Kind::Options => json!(
            store::read::<Options>(&path)?
                .unwrap_or_default()
                .normalized(false)
        ),
    })
}

pub fn write(root: &Path, device: &Value, kind: &str, mut body: Value) -> Result<Value> {
    let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let paths = Paths::new(root, device, kind)?;
    let path = &paths.own;
    let d = device.into();
    canonicalize(&mut body, paths.kind.scope())?;
    match paths.kind {
        Kind::Profile => {
            let p = normalized_profile(device, body)?;
            p.validate()?;
            store::write(path, &p)
        }
        Kind::DualSense => store::write(
            path,
            &serde_json::from_value::<DualSense>(body)?.normalized(),
        ),
        Kind::Options => store::write(
            path,
            &serde_json::from_value::<Options>(body)?.normalized(true),
        ),
        Kind::Presets => {
            let mut list = serde_json::from_value(body)?;
            let current = load_presets(&paths.existing(), d)?;
            // Restoring the exact usable backup list may keep its legacy names
            // and unchanged settings. New, edited or imported lists stay strict.
            let backup = usable_backup_presets(&paths.backup(), d).ok();
            let reference = match backup {
                Some(previous)
                    if !previous.is_empty()
                        && serde_json::to_value(&list).ok()
                            == serde_json::to_value(&previous).ok() =>
                {
                    previous
                }
                _ => current,
            };
            normalize_presets(d, &mut list, &reference)?;
            store::write(path, &list)
        }
    }
}

pub fn import(root: &Path, device: &Value, mut body: Value) -> Result<Value> {
    const INVALID: &str = "文件里没有有效的工坊预设。";
    let paths = Paths::new(root, device, "presets")?;
    let scope = if body.is_array() {
        Scope::Presets
    } else {
        Scope::Pack
    };
    canonicalize(&mut body, scope)?;
    let imported: Presets = if body.is_array() {
        serde_json::from_value(body)?
    } else {
        let pack: Pack = serde_json::from_value(body)?;
        ensure!(pack.version == 1, invalid_data("不支持此预设文件的版本。"));
        pack.presets.ok_or_else(|| invalid_data(INVALID))?
    };
    ensure!(!imported.is_empty(), invalid_data(INVALID));
    let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let d = device.into();
    let current = load_presets(&paths.existing(), d)?;
    let mut merged = current.clone();
    let mut names: HashSet<_> = current
        .iter()
        .flatten()
        .filter_map(|p| p.name.as_deref())
        .map(ordinal_key)
        .collect();
    for preset in imported {
        let Some(Preset {
            name: Some(name),
            settings: Some(mut settings),
        }) = preset
        else {
            bail!(invalid_data(INVALID))
        };
        let name = name.trim();
        ensure!(!name.is_empty(), invalid_data(INVALID));
        if !names.insert(ordinal_key(name)) {
            continue;
        }
        ensure!(merged.len() < MAX_PRESETS, invalid_data(TOO_MANY));
        // A file shared by another player cannot authorize local adapter input.
        settings.adapter_input = false;
        merged.push(Some(Preset {
            name: Some(name.into()),
            settings: Some(settings),
        }));
    }
    let count = merged.len() - current.len();
    ensure!(count > 0, invalid_data("同名预设已存在。"));
    normalize_presets(d, &mut merged, &current)?;
    let presets = store::write(&paths.own, &merged)?;
    Ok(
        json!({"version":1,"model":device["name"],"modelCode":device["modelCode"],
        "productId":device["pid"],"presets":presets,"imported":count}),
    )
}

pub fn backup(root: &Path, device: &Value, mode: &str) -> Result<Value> {
    let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let kind = match mode {
        "audio" => "profile",
        "dualsense" | "presets" => mode,
        _ => bail!(invalid_data("未知配置类型。")),
    };
    let paths = Paths::new(root, device, kind)?;
    let path = paths.backup();
    let d = device.into();
    Ok(match paths.kind {
        Kind::Profile => {
            let mut p = store::backup::<Profile>(&path)?;
            p.restore(d);
            json!(p)
        }
        Kind::DualSense => json!(store::backup::<DualSense>(&path)?.normalized()),
        Kind::Presets => json!(usable_backup_presets(&path, d)?),
        Kind::Options => unreachable!(),
    })
}
