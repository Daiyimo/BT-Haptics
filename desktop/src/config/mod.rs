// SPDX-License-Identifier: GPL-3.0-only
//! Public HTTP and session values are camelCase JSON. Deserialize once at
//! each boundary so invalid typed fields never silently overwrite a profile.
use anyhow::{Result, anyhow, bail, ensure};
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
use store::{Kind, Paths};
pub use store::{data_dir, port, warning};

record!(DualSense {
    gains: Option<Vec<i32>> = None,
    enabled: Option<Vec<bool>> = None,
    motion_enabled: bool = false,
    touch_enabled: bool = false,
    trigger_effects: bool = false,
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
    start_at_login: bool = false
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

fn canonicalize(value: &mut Value) -> Result<()> {
    if let Some(list) = value.as_array() {
        ensure!(
            list.iter().all(|item| item.is_null() || item.is_object()),
            "预设列表中的项目需要对象。"
        );
    }
    canonicalize_fields(value)
}

fn canonicalize_fields(value: &mut Value) -> Result<()> {
    match value {
        Value::Array(items) => items.iter_mut().try_for_each(canonicalize_fields)?,
        Value::Object(map) => {
            for (key, mut val) in std::mem::take(map) {
                let Some(name) = FIELDS.get(&key.to_ascii_lowercase()) else {
                    continue;
                };
                // Serde also accepts positional arrays for named structs. A
                // hand-edited [] must not become a default record on save.
                match name.as_str() {
                    "previousChannels" | "triggers" | "left" | "right" | "effects" | "rack"
                    | "mixer" | "sticks" | "lt" | "rt" | "shortcut" | "settings" => {
                        ensure!(
                            val.is_null() || val.is_object(),
                            "配置字段 {name} 需要对象。"
                        );
                    }
                    "nodes" | "channels" | "presets" => {
                        if let Some(list) = val.as_array() {
                            ensure!(
                                list.iter().all(|item| item.is_null() || item.is_object()),
                                "配置字段 {name} 中的项目需要对象。"
                            );
                        }
                    }
                    "points"
                        if val
                            .as_array()
                            .is_some_and(|points| points.iter().any(Value::is_null)) =>
                    {
                        val = Value::Null;
                    }
                    _ => {}
                }
                if name != "playbackGains" {
                    canonicalize_fields(&mut val)?;
                }
                if val.is_null()
                    && matches!(
                        name.as_str(),
                        "curve"
                            | "theme"
                            | "closeAction"
                            | "audioResponse"
                            | "adaptiveGripCurve"
                            | "voiceFilter"
                    )
                {
                    continue;
                }
                map.insert(name.clone(), val);
            }
        }
        _ => {}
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
pub fn gain_key(endpoint: &str, preset: &str) -> String {
    if is_game(endpoint) && !preset.is_empty() {
        format!("{endpoint}:{preset}")
    } else {
        endpoint.into()
    }
}
pub fn playback_gain(gains: &Value, key: &str) -> i32 {
    let lookup = |s: &str| {
        let folded = s.to_uppercase();
        gains
            .as_object()?
            .iter()
            .find(|(id, _)| id.to_uppercase() == folded)?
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
            let id = ids.entry(key.to_uppercase()).or_insert(key);
            normalized.insert(id.clone(), value.clamp(-24, 24));
        }
        self.playback_gains = Some(normalized);
        self
    }
}

pub fn defaults(device: &Value) -> Value {
    json!({"profile":Profile::factory(device.into()),"dualSense":DualSense::default().normalized()})
}

fn normalized_profile(device: &Value, mut profile: Value) -> Result<Profile> {
    ensure!(profile.is_object(), "配置格式无效。");
    canonicalize(&mut profile)?;
    let mut p = serde_json::from_value::<Profile>(profile)?;
    p.normalize(device.into());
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
pub fn settings(device: &Value, profile: &Value, generation: i32, gain: i32) -> Vec<u8> {
    match normalized_profile(device, profile.clone()) {
        Ok(p) => wire::encode(device.into(), &p, generation, gain),
        Err(_) => vec![0; layout::SETTINGS_SIZE],
    }
}

const TOO_MANY: &str = "预设数量过多，请先删除部分预设。";
const MAX_PRESETS: usize = 200;

fn normalize_presets(d: Device, presets: &mut Presets, current: &Presets) -> Result<()> {
    ensure!(
        presets.len() <= MAX_PRESETS || presets.len() < current.len(),
        TOO_MANY
    );
    let old_names: HashSet<_> = current
        .iter()
        .flatten()
        .filter_map(|p| p.name.as_deref())
        .collect();
    let mut names = HashSet::new();
    for (i, item) in presets.iter_mut().enumerate() {
        let invalid = || anyhow!("第 {} 个预设名称无效。", i + 1);
        let p = item.as_mut().ok_or_else(invalid)?;
        let name = p.name.as_mut().ok_or_else(invalid)?;
        let settings = p.settings.as_mut().ok_or_else(invalid)?;
        ensure!(!name.trim().is_empty(), invalid());
        ensure!(
            name.trim().encode_utf16().count() <= 40 || old_names.contains(name.as_str()),
            "第 {} 个预设名称不能超过 40 个字符。",
            i + 1
        );
        *name = name.trim().into();
        ensure!(names.insert(name.to_uppercase()), "预设名称不能重复。");
        settings.restore(d);
    }
    Ok(())
}

fn load_presets(path: &Path, d: Device) -> Result<Presets> {
    let mut list: Presets = store::read(path)?.unwrap_or_default();
    list.retain_mut(|entry| {
        let Some(p) = entry.as_mut().and_then(|e| e.settings.as_mut()) else {
            return false;
        };
        p.restore(d);
        true
    });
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
    ensure!(
        if paths.kind == Kind::Presets {
            body.is_array()
        } else {
            body.is_object()
        },
        "配置格式无效。"
    );
    canonicalize(&mut body)?;
    match paths.kind {
        Kind::Profile => {
            let mut p: Profile = serde_json::from_value(body)?;
            p.normalize(d);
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
            normalize_presets(d, &mut list, &load_presets(&paths.existing(), d)?)?;
            store::write(path, &list)
        }
    }
}

pub fn import(root: &Path, device: &Value, mut body: Value) -> Result<Value> {
    const INVALID: &str = "文件里没有有效的工坊预设。";
    let paths = Paths::new(root, device, "presets")?;
    canonicalize(&mut body)?;
    let imported: Presets = if body.is_array() {
        serde_json::from_value(body)?
    } else {
        let pack: Pack = serde_json::from_value(body)?;
        ensure!(pack.version == 1, "不支持此预设文件的版本。");
        pack.presets.ok_or_else(|| anyhow!(INVALID))?
    };
    ensure!(!imported.is_empty(), INVALID);
    let _guard = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let d = device.into();
    let current = load_presets(&paths.existing(), d)?;
    let mut merged = current.clone();
    let mut names: HashSet<_> = current
        .iter()
        .flatten()
        .filter_map(|p| p.name.as_deref())
        .map(str::to_uppercase)
        .collect();
    for preset in imported {
        let Some(Preset {
            name: Some(name),
            settings: Some(mut settings),
        }) = preset
        else {
            bail!(INVALID)
        };
        let name = name.trim();
        ensure!(!name.is_empty(), INVALID);
        if !names.insert(name.to_uppercase()) {
            continue;
        }
        ensure!(merged.len() < MAX_PRESETS, TOO_MANY);
        // A file shared by another player cannot authorize local adapter input.
        settings.adapter_input = false;
        merged.push(Some(Preset {
            name: Some(name.into()),
            settings: Some(settings),
        }));
    }
    let count = merged.len() - current.len();
    ensure!(count > 0, "同名预设已存在。");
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
        _ => bail!("未知配置类型。"),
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
        Kind::Presets => {
            let mut list = store::backup(&path)?;
            normalize_presets(d, &mut list, &vec![])?;
            json!(list)
        }
        Kind::Options => unreachable!(),
    })
}
