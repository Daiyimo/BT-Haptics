// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::capabilities;
use crate::capability;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) struct Model {
    pub code: &'static str,
    pub name: &'static str,
    pub key: &'static str,
    pub pids: &'static [&'static str],
}

impl Model {
    pub fn six(&self) -> bool {
        self.code.starts_with("KP70C")
    }
}

// Keep each physical revision distinct even if its marketing code is reused.
macro_rules! models {
    ($(($code:literal, $name:literal, $key:literal, $($pid:literal),+)),+ $(,)?)=>{
        pub(super) static MODELS:&[Model]=&[$(Model{code:$code,name:$name,key:$key,pids:&[$($pid),+] }),+];
    };
}
models! {
    ("KP20A","北通鲲鹏20 智控游戏手柄","kp20","5126","5128"),
    ("KP20D","北通鲲鹏20 绝尘白","kp20jcb","5158","5159"),
    ("KP20DL","北通鲲鹏20 战双帕弥什联名款","kp20zhs","516F","5170"),
    ("KP20EB","北通鲲鹏20 精英版 · 丁未","kp20eb","5190","5191"),
    ("KP40A","北通鲲鹏40 智控游戏手柄","kp40plain","5125","5127"),
    ("KP40","北通鲲鹏40","kp40jgl","5146","5145"),
    ("KP40D","北通鲲鹏40 明末联动款","kp40mm","5155","5154"),
    ("KP40D","北通鲲鹏40 御铠白","kp40ymh","515B","515C"),
    ("KP40F","北通鲲鹏40 风驰白","kp40fcb","515D","515E"),
    ("KP40F","北通鲲鹏40 电掣黑","kp40dch","5169","516A"),
    ("KP40MCK","北通鲲鹏40 鸣潮联名款","kp40mbkt","5164","5163"),
    ("KP40MCF","北通鲲鹏40 鸣潮联名款","kp40mhfl","5166","5165"),
    ("KP40E","北通鲲鹏40 精英版","kp40e","5195","5194"),
    ("KP50B","北通鲲鹏50 云翼白","kp50B","5134","5133"),
    ("KP50C","北通鲲鹏50 星穹紫","kp50C","5149","514A"),
    ("KP50D","北通鲲鹏50 解限机联名款","kp50jxjb","5150","5151"),
    ("KP50E","北通鲲鹏50 解限机联名款","kp50jxjf","5153","5152"),
    ("KP70A","北通鲲鹏70 4D","kp70","512F","5130"),
    ("KP70A1","北通鲲鹏70 午马限定款","kp70a1","516D","516E"),
    ("KP70B","北通鲲鹏70 精英版 · 4D","kp70","515F","5160"),
    ("KP70C","北通鲲鹏70 6D升级款","kp70c","5174","5173"),
    ("KP70C1","北通鲲鹏70 异环联名款 · 薄荷","kp70cbh","518B","518A"),
    ("KP70C2","北通鲲鹏70 异环联名款 · 安魂曲","kp70cah","518C","518D"),
    ("KP70C3","北通鲲鹏70 异环联名款 · 娜娜莉","kp70cnh","519B","519C"),
    ("KP70C4","北通鲲鹏70 异环联名款 · 小吱","kp70cxh","519D","519E"),
    ("PG01A","北通盘古 智控游戏手柄","pangu","5196","5161","5177","5197","519A","5162"),
}

pub(super) fn model(pid: &str) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|m| m.pids.iter().any(|p| p.eq_ignore_ascii_case(pid)))
}

pub fn compatible_pids(pid: &str) -> &'static [&'static str] {
    model(pid).map_or(&[], |m| m.pids)
}

pub(super) fn receiver(pid: &str) -> bool {
    matches!(pid, "5174" | "518B" | "5127")
}

pub(super) fn product_code(pid: &str, product: &str) -> Option<&'static str> {
    let codes = match pid {
        "5125" | "5127" => ["KP20A", "KP40A"],
        "5145" | "5146" => ["KP40A", "KP40B"],
        _ => return None,
    };
    let upper = product.to_ascii_uppercase();
    // USB product strings are evidence only for an exact, unambiguous model token.
    // A future/revised SKU such as KP20A1 is not the known KP20A; conflicting
    // model labels must not select the first catalogue entry.
    let mut tokens = upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| {
            word.starts_with("KP") && word.as_bytes().get(2).is_some_and(u8::is_ascii_digit)
        });
    let first = tokens.next()?;
    if tokens.any(|word| word != first) {
        return None;
    }
    codes.into_iter().find(|code| *code == first)
}

pub(super) fn device_id(pid: &str, path: &str) -> String {
    hex::encode_upper(Sha256::digest(format!("{pid}\0{}", path.to_uppercase())))
}

// Flydigi APEX 5 uses a stable physical-container key, never the HID path or a
// shared model/PID file. The 20BC Betong keys above are intentionally untouched.
pub(super) fn flydigi_id(container: &[u8; 16]) -> String {
    hex::encode_upper(Sha256::digest(format!(
        "37D7:2501\0{}",
        hex::encode_upper(container)
    )))
}

pub(super) fn flydigi_info(
    container: &[u8; 16],
    path: &str,
    report: Option<&str>,
    input: bool,
    identity_ok: bool,
    mapped: capabilities::MappedInputEvidence,
    bus: capabilities::FlydigiBus,
) -> Value {
    let id = flydigi_id(container);
    let mapped_verified = mapped.mapped_physical_binding_verified;
    let mapped_evidence = mapped;
    let receiver = matches!(bus, capabilities::FlydigiBus::Wireless);
    let wired = matches!(bus, capabilities::FlydigiBus::Wired);
    let transport = match bus {
        capabilities::FlydigiBus::Wireless => "receiver",
        capabilities::FlydigiBus::Wired => "usb",
        capabilities::FlydigiBus::Unknown => "unknown",
    };
    let group = mapped_evidence.interface_group.as_deref().unwrap_or("HID");
    let status = if mapped_verified {
        format!("已绑定 {group} 固件映射只读输入（XInput 槽位仍未绑定，禁止输出）")
    } else if input {
        "发现精确 XInput 槽位（仅只读观察，物理绑定未验证）".to_owned()
    } else {
        "设备候选：输入证据不足，禁止输出".to_owned()
    };
    let details = if mapped_verified {
        match bus {
            capabilities::FlydigiBus::Wireless => {
                format!("APEX5 · {group} 固件映射只读 · 2.4G 接收端已识别（控制器唤醒未确认）")
            }
            capabilities::FlydigiBus::Wired => {
                format!("APEX5 · {group} 固件映射只读 · USB 有线已识别（XInput 槽位仍未绑定）")
            }
            capabilities::FlydigiBus::Unknown => {
                format!("APEX5 · {group} 固件映射只读（连接方式未确认，XInput 槽位仍未绑定）")
            }
        }
    } else if receiver {
        "APEX5 · 2.4G 接收端已识别（HID 映射未验证，控制器唤醒未确认）".to_owned()
    } else if wired {
        "APEX5 · USB 有线已识别（HID 映射未验证，控制器唤醒未确认）".to_owned()
    } else {
        "APEX5 · 候选只读 · USB / 2.4G 未区分".to_owned()
    };
    let observed = capability::path_identity(path);
    let observed_vendor = observed.map(|(vid, _)| format!("{vid:04X}"));
    let observed_product = observed.map(|(_, pid)| format!("{pid:04X}"));
    let hardware = capabilities::flydigi_with_mapped(
        identity_ok,
        input,
        observed_vendor.as_deref(),
        observed_product.as_deref(),
        Some(mapped_evidence.clone()),
        bus,
    );
    json!({
        "pid":"2501","id":id,"path":path,"reportPath":report,"settingsKey":id,
        "brand":"flydigi","provider":"flydigi","vendorId":"37D7",
        "containerId":hex::encode_upper(container),
        "name":"飞智八爪鱼5（APEX 5）","modelCode":"APEX5",
        "art":null,"face":null,
        "transport":transport,
        "access":"readonly","sessionAttached":false,
        "input":input,"inputObserved":input,"verified":false,"candidate":true,
        "outputVerified":false,
        "mappedPhysicalBindingVerified":mapped_verified,
        "mappedInput":mapped_evidence,
        "shoulders":false,"channelCount":0,"audioCandidateChannels":2,
        "physicalFeedbackPositions":4,"direct":false,
        "nativeRhythm":false,"nativeButtons":false,"sharedTriggers":false,
        "linearEffects":false,"linear":false,"forceTriggers":false,
        // Profile shape only; this does not grant output.
        "gripContinuous":true,
        "battery":false,"reportRate":false,"keepAwake":false,"motion":false,
        "rawM":false,"hidHide":false,"vendorHidWrites":false,
        "capabilities":{
            "input":input,"gripAudio":false,"gripContinuous":false,"shoulders":false,
            "independentTriggers":false,"nativeButtons":false,"nativeRhythm":false,
            "motion":false,"forceTriggers":false,"rawM":false,"battery":false,
            "reportRate":false,"keepAwake":false,"dsBridge":false,"hidHide":false,
            "vendorHidWrites":false,"vendorTriggers":false
        },
        "dsBridge": ds_bridge("2501", path, false, input, DsFacts::default()),
        "hardwareCapabilities": hardware,
        "details":details,
        "status":status
    })
}

#[derive(Clone, Copy)]
pub(super) struct DsFacts {
    pub unique_physical: bool,
    pub association_conflict: bool,
    pub session_attached: bool,
    pub standby: bool,
}

impl Default for DsFacts {
    fn default() -> Self {
        Self {
            unique_physical: true,
            association_conflict: false,
            session_attached: false,
            standby: false,
        }
    }
}

pub(super) fn ds_bridge(pid: &str, path: &str, direct: bool, input: bool, facts: DsFacts) -> Value {
    let pid_num = capability::parse_pid(pid);
    let capability = pid_num.and_then(capability::lookup);
    let identity = capability::path_identity(path);
    let vid_ok = identity.is_some_and(|(vid, _)| vid == capability::VID);
    let capability = capability.filter(|_| vid_ok);
    let path_ok = capability::path_pid(path).is_some() && capability::path_pid(path) == pid_num;
    let reason = if capability.is_none() {
        Some("unsupported_product")
    } else if facts.session_attached {
        Some("session_attached")
    } else if !facts.unique_physical || facts.association_conflict {
        Some("ambiguous_device")
    } else if !direct || !path_ok {
        Some("control_unavailable")
    } else if !input {
        Some("input_unavailable")
    } else if facts.standby {
        Some("standby")
    } else {
        None
    };
    let policy = capability.map(|entry| entry.policy);
    json!({
        "version": 1,
        "policy": policy.map(|p| p.as_str()),
        "eligible": reason.is_none(),
        "reason": reason,
        "shoulders": capability.is_some_and(|entry| entry.shoulders()),
        "triggerKind": capability.map_or("none", |entry| entry.trigger_kind().as_str()),
        "pulseEmulation": capability.is_some_and(|entry| {
            entry.game_pulse_candidate()
                && pid_num.is_some_and(capability::pulse_emulation_enabled)
        }),
        "motion": capability.is_some_and(|entry| entry.motion_capable()),
        "isolation": capability.is_some_and(|entry| entry.isolation_capable()),
    })
}

pub(crate) fn mark_session_attached(device: &mut Value) {
    let pid = device["pid"].as_str().unwrap_or_default().to_owned();
    let path = device["path"].as_str().unwrap_or_default().to_owned();
    let direct = device["direct"] == true;
    let input = device["input"] == true;
    device["sessionAttached"] = json!(true);
    device["dsBridge"] = ds_bridge(
        &pid,
        &path,
        direct,
        input,
        DsFacts {
            session_attached: true,
            ..DsFacts::default()
        },
    );
    capabilities::mark_session_attached(device);
    device["channelCount"] = json!(0);
    device["independentAudioChannels"] = json!(0);
}

#[cfg(test)]
pub(super) fn info(
    pid: &str,
    path: &str,
    product: Option<&str>,
    direct: bool,
    input: bool,
    report: Option<&str>,
) -> Value {
    info_with_facts(
        pid,
        path,
        product,
        direct,
        input,
        report,
        DsFacts::default(),
    )
}

pub(super) fn info_with_facts(
    pid: &str,
    path: &str,
    product: Option<&str>,
    direct: bool,
    input: bool,
    report: Option<&str>,
    facts: DsFacts,
) -> Value {
    let m = model(pid).expect("scanner only emits known controllers");
    let id = device_id(pid, path);
    let model_hint = format!("PID-{pid}");
    let ambiguous_pid = product.is_none() && matches!(pid, "5125" | "5127" | "5145" | "5146");
    let code = if ambiguous_pid {
        &model_hint
    } else {
        product.unwrap_or(m.code)
    };
    let face_pid = match code {
        "KP20A" if m.code != code => "5126",
        "KP40A" if m.code != code => "5125",
        _ => pid,
    };

    let face = if ambiguous_pid || code == "KP40B" {
        None
    } else {
        super::art::face(face_pid)
    };
    let art = if ambiguous_pid {
        None
    } else if code == "KP70C" {
        Some("kunpeng706d.png".to_owned())
    } else {
        face.as_ref()
            .filter(|f| super::art::photo_available(f))
            .map(|_| format!("pad/{face_pid}"))
    };
    let uncertain_name = format!("北通手柄（PID {pid}，型号待确认）");
    let name = if ambiguous_pid {
        &uncertain_name
    } else if code == "KP20A" {
        "北通鲲鹏20 智控游戏手柄"
    } else if code == "KP40A" {
        "北通鲲鹏40 智控游戏手柄"
    } else if code == "KP40B" {
        "北通鲲鹏40（KP40B）"
    } else {
        m.name
    };
    let shoulders = direct && m.six();
    let shared = direct
        && matches!(
            pid,
            "5158"
                | "5159"
                | "5169"
                | "516F"
                | "5170"
                | "5150"
                | "5154"
                | "5164"
                | "5155"
                | "5165"
                | "515B"
                | "515C"
                | "515D"
                | "515E"
                | "516A"
                | "519A"
                | "5163"
                | "5153"
                | "5166"
                | "5196"
                | "5151"
                | "5161"
                | "5152"
                | "5162"
                | "5177"
                | "5197"
        );
    let effects = direct && matches!(pid, "5194" | "5195");
    let force = direct && m.code.starts_with("KP70");
    let native = direct && m.code.starts_with("KP");
    let linear = if native { !force } else { shared || effects };
    let (transport, label) = if direct && receiver(pid) {
        ("receiver", "USB 接收器")
    } else if direct && pid == "5173" {
        ("usb", "USB")
    } else {
        ("unknown", "HID")
    };
    let status = match () {
        _ if !input && native => "原生输出可用 · 未匹配唯一 XInput 输入",
        _ if !input => "已检测到设备，等待 XInput 输入",
        _ if linear => "握把震动 · 扳机震动",
        _ if shoulders => "肩键震动 · 握把震动 · 扳机力反馈",
        _ if direct => "握把震动 · 扳机力反馈",
        _ => "仅握把震动（XInput）",
    };
    let identity = if product.is_some() {
        capabilities::IdentitySource::CatalogPidProductString
    } else {
        capabilities::IdentitySource::CatalogPid
    };
    let dto_transport = if receiver(pid) {
        capabilities::Transport::Receiver
    } else if pid == "5173" {
        capabilities::Transport::Usb
    } else {
        capabilities::Transport::Unknown
    };
    let hardware = capabilities::beitong(capabilities::BeitongInput {
        pid,
        path,
        code,
        name,
        identity,
        receiver: receiver(pid),
        transport: dto_transport,
        direct,
        input,
        shared_triggers: shared,
        native_buttons: m.six(),
        facts: capabilities::Facts {
            unique_physical: facts.unique_physical,
            association_conflict: facts.association_conflict,
            session_attached: facts.session_attached,
            standby: facts.standby,
        },
    });
    let count = hardware.audio.max_channels;
    let independent = hardware
        .audio
        .positions
        .iter()
        .filter(|p| p.independent)
        .count();
    json!({
        "pid":pid,"id":id,"path":path,"reportPath":report,"settingsKey":id,
        "name":name,"modelCode":code,"art":art,"face":face,
        "transport":transport,"access":if direct {"ready"} else {"grip"},
        "sessionAttached":false,"input":input,"shoulders":shoulders,
        "channelCount":count,"independentAudioChannels":independent,"modelIdentityUncertain":ambiguous_pid,"direct":direct,"nativeRhythm":native,"nativeButtons":m.six(),
        "sharedTriggers":shared,"linearEffects":effects,"linear":linear,"forceTriggers":force,
        "dsBridge": ds_bridge(pid, path, direct, input, facts),
        "hardwareCapabilities": hardware,
        "details":format!("{code}  ·  {count} 可用音频通道  ·  {label}"),"status":status
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_layouts_match_the_release_engine() {
        if crate::ENGINE.1.is_empty() && !cfg!(feature = "full") {
            return;
        }
        let mut layouts = Vec::new();
        for model in MODELS {
            for pid in model.pids {
                let device = info(pid, "fixture", None, true, true, None);
                if device["nativeRhythm"] == true {
                    let layout = if device["shoulders"] == true {
                        "Six"
                    } else if device["forceTriggers"] == true {
                        "Force"
                    } else {
                        "Rumble"
                    };
                    layouts.push(format!("{pid} {layout}"));
                }
            }
        }
        layouts.sort();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let exe = crate::unpack(&dir, crate::ENGINE).unwrap();
        let actual = crate::probe::execute(&exe, &["--device-layouts"], vec![], 4).unwrap();
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(layouts, actual.lines().collect::<Vec<_>>());
    }

    #[test]
    fn pid_groups_and_shared_product_strings() {
        let mut seen = std::collections::HashSet::new();
        for m in MODELS {
            for pid in m.pids {
                assert!(seen.insert(pid));
                assert_eq!(compatible_pids(&pid.to_lowercase()), m.pids);
            }
        }
        assert_eq!(seen.len(), 56);
        assert_eq!(product_code("5127", "BETOP kp20a"), Some("KP20A"));
        assert_eq!(product_code("5146", "kp40b"), Some("KP40B"));
        assert_eq!(product_code("5173", "kp20a"), None);
        for label in ["KP20A/KP40A", "KP20A1", "XKP20A", "KP40A KP90A"] {
            assert_eq!(product_code("5127", label), None, "{label}");
        }
        assert_eq!(product_code("5127", "北通（KP20A） kp20a"), Some("KP20A"));
        let exact = info("5146", "mock", Some("KP40B"), true, true, None);
        assert!(exact["art"].is_null() && exact["face"].is_null());
        assert_eq!(exact["modelIdentityUncertain"], false);
        let uncertain = info(
            "5127",
            "mock",
            product_code("5127", "KP20A / KP40A"),
            true,
            true,
            None,
        );
        assert_eq!(uncertain["modelIdentityUncertain"], true);
        assert!(uncertain["art"].is_null() && uncertain["face"].is_null());
        let a = info("5127", "ThisPath", Some("KP20A"), true, true, None);
        assert!(a["art"].is_null() || a["art"] == "pad/5126");
        assert_eq!(a["face"]["key"], "kp20");
        assert_eq!(
            a["id"],
            info("5127", "thispath", None, true, true, None)["id"]
        );
        let b = info("5173", "test", None, true, false, None);
        assert_eq!(b["channelCount"], 0, "no confirmed input or physical path");
        assert_eq!(b["forceTriggers"], true);
        assert_eq!(b["face"], Value::Null);
        assert_eq!(b["art"], "kunpeng706d.png");
    }

    fn oracle() -> Value {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/fixtures/dualsense-auto-routing.matrix.json"
        )))
        .unwrap()
    }

    fn path_for(pid: &str) -> String {
        format!(
            r"\\?\hid#vid_20bc&pid_{}&mi_02#fixture",
            pid.to_ascii_lowercase()
        )
    }

    #[test]
    fn cap_01_and_02_dto_policies_match_the_matrix_oracle() {
        let oracle = oracle();
        let mut expected = std::collections::BTreeMap::new();
        for model in oracle["models"].as_array().unwrap() {
            for pid in model["pids"].as_array().unwrap() {
                let pid = pid.as_str().unwrap();
                expected.insert(pid.to_owned(), model["policy"].as_str().unwrap().to_owned());
            }
        }
        assert_eq!(expected.len(), 50);
        let mut seen = 0;
        for model in MODELS {
            for pid in model.pids {
                let Some(policy) = expected.get(*pid) else {
                    continue;
                };
                seen += 1;
                let path = path_for(pid);
                let device = info_with_facts(
                    pid,
                    &path,
                    None,
                    true,
                    true,
                    Some(&path),
                    DsFacts::default(),
                );
                let ds = &device["dsBridge"];
                assert_eq!(ds["version"], 1, "{pid}");
                assert_eq!(ds["policy"], policy.as_str(), "{pid}");
                assert_eq!(ds["eligible"], true, "{pid}: {ds}");
                assert!(ds["reason"].is_null(), "{pid}: {ds}");
                let limits = &oracle["policies"][policy.as_str()];
                assert_eq!(ds["shoulders"], limits["shoulders"], "{pid}");
                assert_eq!(ds["triggerKind"], limits["triggerKind"], "{pid}");
                assert_eq!(ds["motion"], limits["motionCapable"], "{pid}");
                assert_eq!(ds["isolation"], limits["isolationCapable"], "{pid}");
                assert_eq!(ds["pulseEmulation"], false, "{pid}");
            }
        }
        assert_eq!(seen, 50);
        for (pid, policy) in [
            ("5190", "R4"),
            ("5191", "R4"),
            ("515f", "F4"),
            ("5160", "F4"),
            ("5173", "S6"),
            ("5174", "S6"),
            ("5145", "G4"),
            ("5146", "G4"),
            ("5125", "G4"),
        ] {
            let path = path_for(pid);
            let d = info_with_facts(
                pid,
                &path,
                None,
                true,
                true,
                Some(&path),
                DsFacts::default(),
            );
            assert_eq!(d["dsBridge"]["policy"], policy, "{pid}");
        }
        let path = path_for("5125");
        let kp20a = info_with_facts(
            "5125",
            &path,
            Some("KP20A"),
            true,
            true,
            Some(&path),
            DsFacts::default(),
        );
        assert_eq!(kp20a["modelCode"], "KP20A");
        assert_eq!(kp20a["dsBridge"]["policy"], "G4");
        assert_eq!(kp20a["dsBridge"]["triggerKind"], "none");
        let example = info_with_facts(
            "5191",
            &path_for("5191"),
            None,
            true,
            true,
            Some(&path_for("5191")),
            DsFacts::default(),
        );
        assert_eq!(example["pid"], "5191");
        assert_eq!(example["modelCode"], "KP20EB");
        assert_eq!(example["channelCount"], 4);
        assert_eq!(example["nativeButtons"], false);
        assert_eq!(example["shoulders"], false);
        assert_eq!(example["forceTriggers"], false);
        assert_eq!(
            example["dsBridge"],
            json!({
                "version":1,"policy":"R4","eligible":true,"reason":null,
                "shoulders":false,"triggerKind":"rumble","pulseEmulation":false,
                "motion":false,"isolation":false
            })
        );
    }

    #[test]
    fn cap_03_and_04_reject_unknown_products_paths_and_conflicts() {
        let valid = path_for("5191");
        for (pid, path) in [
            ("5196", path_for("5196")),
            ("5192", path_for("5192")),
            ("5191", r"\\?\hid#vid_20dd&pid_5191&mi_02#x".to_owned()),
            ("5191", r"\\?\hid#vid_20bc&pid_51910#x".to_owned()),
            ("5191", r"\\?\hid#vid_20bc&pid_5190#x".to_owned()),
        ] {
            let ds = ds_bridge(pid, &path, true, true, DsFacts::default());
            assert_eq!(ds["eligible"], false, "{pid} {path}");
            assert_eq!(
                ds["reason"],
                if pid == "5191" && path.contains("pid_5190") {
                    "control_unavailable"
                } else {
                    "unsupported_product"
                },
                "{pid} {path}"
            );
            if pid != "5191" || !path.contains("pid_5190") {
                assert!(ds["policy"].is_null(), "{pid} {path}");
            }
        }
        // Standard game interface only: known policy remains visible but not eligible.
        let grip = info_with_facts(
            "5191",
            &valid,
            None,
            false,
            true,
            Some(&valid),
            DsFacts::default(),
        );
        assert_eq!(grip["access"], "grip");
        assert_eq!(grip["dsBridge"]["policy"], "R4");
        assert_eq!(grip["dsBridge"]["eligible"], false);
        assert_eq!(grip["dsBridge"]["reason"], "control_unavailable");
        for (facts, reason) in [
            (
                DsFacts {
                    session_attached: true,
                    ..DsFacts::default()
                },
                "session_attached",
            ),
            (
                DsFacts {
                    unique_physical: false,
                    ..DsFacts::default()
                },
                "ambiguous_device",
            ),
            (
                DsFacts {
                    association_conflict: true,
                    ..DsFacts::default()
                },
                "ambiguous_device",
            ),
            (
                DsFacts {
                    standby: true,
                    ..DsFacts::default()
                },
                "standby",
            ),
        ] {
            let ds = ds_bridge("5191", &valid, true, true, facts);
            assert_eq!(ds["eligible"], false);
            assert_eq!(ds["reason"], reason);
            assert_eq!(ds["policy"], "R4");
        }
        let ds = ds_bridge("5191", &valid, true, false, DsFacts::default());
        assert_eq!(ds["reason"], "input_unavailable");
        // Lowercase PID and path still match, and the ID hashes case-insensitively.
        let lower = path_for("5190");
        let a = info_with_facts(
            "5190",
            &lower,
            None,
            true,
            true,
            Some(&lower),
            DsFacts::default(),
        );
        let b = info_with_facts(
            "5190",
            &lower.to_uppercase(),
            None,
            true,
            true,
            Some(&lower),
            DsFacts::default(),
        );
        assert_eq!(a["dsBridge"]["policy"], "R4");
        assert_eq!(a["dsBridge"]["eligible"], true);
        assert_eq!(a["id"], b["id"]);
        // sessionAttached synthesis keeps policy but blocks start.
        let mut active = a;
        mark_session_attached(&mut active);
        assert_eq!(active["sessionAttached"], true);
        assert_eq!(active["dsBridge"]["policy"], "R4");
        assert_eq!(active["dsBridge"]["eligible"], false);
        assert_eq!(active["dsBridge"]["reason"], "session_attached");
    }

    #[test]
    fn every_force_pid_is_s6_or_f4_without_shared_linear() {
        let mut force = 0;
        for model in MODELS {
            for pid in model.pids {
                let path = path_for(pid);
                let device = info_with_facts(
                    pid,
                    &path,
                    None,
                    true,
                    true,
                    Some(&path),
                    DsFacts::default(),
                );
                if device["forceTriggers"] != true {
                    continue;
                }
                force += 1;
                assert!(
                    matches!(device["dsBridge"]["policy"].as_str(), Some("S6" | "F4")),
                    "{pid}: {:?}",
                    device["dsBridge"]["policy"]
                );
                assert_eq!(device["linear"], false, "{pid}");
                assert_eq!(device["sharedTriggers"], false, "{pid}");
                assert_eq!(device["dsBridge"]["triggerKind"], "force", "{pid}");
                assert_eq!(device["dsBridge"]["eligible"], true, "{pid}");
            }
        }
        assert_eq!(force, 16);
    }

    #[test]
    fn hardware_capabilities_table_keeps_legacy_fields_compatible() {
        for (pid, code, policy, physical, audio, nominal, enabled, transport) in [
            ("5174", "KP70C", "S6", 6, 6, "six", "six", "receiver"),
            ("5173", "KP70C", "S6", 6, 6, "six", "six", "usb"),
            ("512F", "KP70A", "F4", 4, 4, "four", "four", "unknown"),
            ("5133", "KP50B", "R4", 4, 4, "four", "four", "unknown"),
            ("5158", "KP20D", "R4", 4, 4, "four", "four", "unknown"),
            ("5126", "KP20A", "G4", 2, 2, "four", "gripOnly", "unknown"),
        ] {
            let path = path_for(pid);
            let device = info_with_facts(
                pid,
                &path,
                None,
                true,
                true,
                Some(&path),
                DsFacts::default(),
            );
            assert_eq!(device["modelCode"], code, "{pid}");
            assert_eq!(device["dsBridge"]["policy"], policy, "{pid}");
            assert_eq!(device["channelCount"], audio, "{pid}");
            assert_eq!(device["shoulders"], policy == "S6", "{pid}");
            assert_eq!(
                device["forceTriggers"],
                matches!(policy, "S6" | "F4"),
                "{pid}"
            );
            assert_eq!(device["direct"], true, "{pid}");
            assert_eq!(device["access"], "ready", "{pid}");
            assert_eq!(device["input"], true, "{pid}");
            assert_eq!(device["sharedTriggers"], pid == "5158", "{pid}");
            let capabilities = &device["hardwareCapabilities"];
            assert_eq!(capabilities["version"], 1, "{pid}");
            assert_eq!(capabilities["model"]["brand"], "beitong", "{pid}");
            assert_eq!(capabilities["model"]["code"], code, "{pid}");
            assert_eq!(capabilities["model"]["vendorId"], "20BC", "{pid}");
            assert_eq!(capabilities["model"]["productId"], pid, "{pid}");
            assert_eq!(capabilities["evidence"]["transport"], transport, "{pid}");
            assert_eq!(
                capabilities["evidence"]["controllerConnection"], "confirmed",
                "{pid}"
            );
            assert_eq!(
                capabilities["evidence"]["physicalBinding"], "unverified",
                "{pid}"
            );
            assert_eq!(capabilities["output"]["applicationEligible"], true, "{pid}");
            assert_eq!(capabilities["output"]["hardwareVerified"], false, "{pid}");
            assert!(capabilities["output"]["reason"].is_null(), "{pid}");
            let present = capabilities["physical"]["positions"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|position| position["presence"] == "present")
                .count();
            assert_eq!(present, physical, "{pid}");
            let available = capabilities["audio"]["positions"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|position| position["availability"] == "available")
                .count();
            assert_eq!(available, audio, "{pid}");
            assert_eq!(capabilities["audio"]["maxChannels"], audio, "{pid}");
            assert_eq!(
                device["independentAudioChannels"],
                if policy == "R4" { 2 } else { audio },
                "{pid}"
            );
            assert_eq!(capabilities["dsp"]["nominalShape"], nominal, "{pid}");
            assert_eq!(capabilities["dsp"]["enabledOutput"], enabled, "{pid}");
        }
    }

    #[test]
    fn hardware_capabilities_fallback_blocked_and_session_cases_are_conservative() {
        let path = path_for("5174");
        let fallback = info_with_facts(
            "5174",
            &path,
            None,
            false,
            true,
            Some(&path),
            DsFacts::default(),
        );
        assert_eq!(fallback["access"], "grip");
        assert_eq!(fallback["direct"], false);
        assert_eq!(fallback["channelCount"], 2);
        assert_eq!(fallback["hardwareCapabilities"]["audio"]["maxChannels"], 2);
        assert_eq!(
            fallback["hardwareCapabilities"]["dsp"]["nominalShape"],
            "six"
        );
        assert_eq!(
            fallback["hardwareCapabilities"]["dsp"]["enabledOutput"],
            "gripOnly"
        );
        assert_eq!(
            fallback["hardwareCapabilities"]["output"]["applicationEligible"],
            true
        );
        let available = fallback["hardwareCapabilities"]["audio"]["positions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|position| position["availability"] == "available")
            .map(|position| position["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            available,
            vec!["leftGrip", "rightGrip"],
            "non-direct fallback must never promote shoulders or triggers"
        );

        let waiting = info_with_facts(
            "5174",
            &path,
            None,
            true,
            false,
            Some(&path),
            DsFacts::default(),
        );
        assert_eq!(waiting["dsBridge"]["reason"], "input_unavailable");
        assert_eq!(waiting["hardwareCapabilities"]["audio"]["maxChannels"], 0);
        assert_eq!(
            waiting["hardwareCapabilities"]["output"]["reason"],
            "input_unavailable"
        );
        assert_eq!(
            waiting["hardwareCapabilities"]["dsp"]["enabledOutput"],
            "none"
        );
        assert_eq!(
            waiting["hardwareCapabilities"]["output"]["applicationEligible"],
            false
        );

        let standby = info_with_facts(
            "5174",
            &path,
            None,
            true,
            true,
            Some(&path),
            DsFacts {
                standby: true,
                ..DsFacts::default()
            },
        );
        assert_eq!(standby["dsBridge"]["reason"], "standby");
        assert_eq!(
            standby["hardwareCapabilities"]["evidence"]["controllerConnection"],
            "standby"
        );
        assert_eq!(standby["hardwareCapabilities"]["audio"]["maxChannels"], 0);
        assert_eq!(
            standby["hardwareCapabilities"]["output"]["reason"],
            "standby"
        );

        let ambiguous = info_with_facts(
            "5174",
            &path,
            None,
            true,
            true,
            Some(&path),
            DsFacts {
                unique_physical: false,
                ..DsFacts::default()
            },
        );
        assert_eq!(ambiguous["dsBridge"]["reason"], "ambiguous_device");
        assert_eq!(
            ambiguous["hardwareCapabilities"]["evidence"]["physicalBinding"],
            "ambiguous"
        );
        assert_eq!(ambiguous["hardwareCapabilities"]["audio"]["maxChannels"], 0);
        assert_eq!(
            ambiguous["hardwareCapabilities"]["output"]["reason"],
            "ambiguous_device"
        );

        let collided_path = r"\\?\hid#vid_20dd&pid_5191&mi_02#fixture";
        let collided = info_with_facts(
            "5191",
            collided_path,
            None,
            true,
            true,
            Some(collided_path),
            DsFacts::default(),
        );
        assert_eq!(collided["modelCode"], "KP20EB");
        assert_eq!(collided["dsBridge"]["eligible"], false);
        assert_eq!(collided["dsBridge"]["reason"], "unsupported_product");
        assert_eq!(
            collided["hardwareCapabilities"]["model"]["brand"],
            "unknown"
        );
        assert_eq!(collided["hardwareCapabilities"]["audio"]["maxChannels"], 0);
        assert_eq!(
            collided["hardwareCapabilities"]["output"]["reason"],
            "unsupported_product"
        );

        let mut active = info_with_facts(
            "5190",
            &path_for("5190"),
            None,
            true,
            true,
            Some(&path_for("5190")),
            DsFacts::default(),
        );
        mark_session_attached(&mut active);
        assert_eq!(active["sessionAttached"], true);
        assert_eq!(active["dsBridge"]["reason"], "session_attached");
        assert_eq!(
            active["hardwareCapabilities"]["evidence"]["sessionAttached"],
            true
        );
        assert_eq!(
            active["hardwareCapabilities"]["output"]["applicationEligible"],
            false
        );
        assert_eq!(
            active["hardwareCapabilities"]["output"]["reason"],
            "session_attached"
        );
        assert_eq!(active["hardwareCapabilities"]["audio"]["maxChannels"], 0);
        assert_eq!(
            active["hardwareCapabilities"]["dsp"]["enabledOutput"],
            "none"
        );
    }
}
