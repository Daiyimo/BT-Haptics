// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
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
    codes.into_iter().find(|s| upper.contains(s))
}

pub(super) fn device_id(pid: &str, path: &str) -> String {
    hex::encode_upper(Sha256::digest(format!("{pid}\0{}", path.to_uppercase())))
}

pub(super) fn info(
    pid: &str,
    path: &str,
    product: Option<&str>,
    direct: bool,
    input: bool,
    report: Option<&str>,
) -> Value {
    let m = model(pid).expect("scanner only emits known controllers");
    let id = device_id(pid, path);
    let code = product.unwrap_or(m.code);
    let face_pid = match code {
        "KP20A" if m.code != code => "5126",
        "KP40A" if m.code != code => "5125",
        _ => pid,
    };
    let face = super::art::face(face_pid);
    let art = if code == "KP70C" {
        Some("kunpeng706d.png".to_owned())
    } else {
        face.as_ref().map(|_| format!("pad/{face_pid}"))
    };
    let name = if code == "KP20A" {
        "北通鲲鹏20 智控游戏手柄"
    } else {
        m.name
    };
    let shoulders = direct && m.six();
    let count = if !direct {
        2
    } else if shoulders {
        6
    } else {
        4
    };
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
    json!({
        "pid":pid,"id":id,"path":path,"reportPath":report,"settingsKey":id,
        "name":name,"modelCode":code,"art":art,"face":face,
        "transport":transport,"access":if direct {"ready"} else {"grip"},
        "sessionAttached":false,"input":input,"shoulders":shoulders,
        "channelCount":count,"direct":direct,"nativeRhythm":native,"nativeButtons":m.six(),
        "sharedTriggers":shared,"linearEffects":effects,"linear":linear,"forceTriggers":force,
        "details":format!("{code}  ·  {count} 通道  ·  {label}"),"status":status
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
        let a = info("5127", "ThisPath", Some("KP20A"), true, true, None);
        assert_eq!(a["art"], "pad/5126");
        assert_eq!(a["face"]["key"], "kp20");
        assert_eq!(
            a["id"],
            info("5127", "thispath", None, true, true, None)["id"]
        );
        let b = info("5173", "test", None, true, false, None);
        assert_eq!(b["channelCount"], 6);
        assert_eq!(b["forceTriggers"], true);
        assert_eq!(b["face"], Value::Null);
        assert_eq!(b["art"], "kunpeng706d.png");
    }
}
