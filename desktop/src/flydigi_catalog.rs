// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Local-only metadata import; no vendor effect parameters, assets, executable
//! paths, URLs, play history, or implied device compatibility.
use serde::{
    Deserialize, Serialize,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Number, Value};
use std::{collections::HashSet, fmt};
const MAX_BYTES: usize = 1_048_576;
const MAX_ROWS: usize = 500;
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GameMetadata {
    pub game_id: String,
    pub name: String,
    pub english_name: String,
    pub vendor_mod_hint: bool,
    pub vendor_ps5_hint: bool,
    pub vendor_vibration_hint: bool,
    pub has_scene_description: bool,
    pub vendor_needs_download_hint: bool,
    pub evidence: String,
}
struct Strict(Value);
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Strict;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "strict JSON without duplicate object members")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Strict, E> {
                Ok(Strict(Value::Bool(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Strict, E> {
                Ok(Strict(Value::Number(v.into())))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Strict, E> {
                Ok(Strict(Value::Number(v.into())))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Strict, E> {
                Number::from_f64(v)
                    .map(|n| Strict(Value::Number(n)))
                    .ok_or_else(|| E::custom("invalid number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Strict, E> {
                Ok(Strict(Value::String(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Strict, E> {
                Ok(Strict(Value::String(v)))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_none<E: de::Error>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
                let mut a = vec![];
                while let Some(v) = seq.next_element::<Strict>()? {
                    a.push(v.0)
                }
                Ok(Strict(Value::Array(a)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
                let mut a = Map::new();
                while let Some((k, v)) = map.next_entry::<String, Strict>()? {
                    if a.insert(k, v.0).is_some() {
                        return Err(de::Error::custom("duplicate JSON member"));
                    }
                }
                Ok(Strict(Value::Object(a)))
            }
        }
        d.deserialize_any(V)
    }
}
fn title(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    if s.is_empty()||s.len()>512||s.chars().any(|c|c.is_control()||matches!(c,'\u{00ad}'|'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')){return None}
    Some(s.into())
}
const CATALOG_FILE: &str = "flydigi-catalog.json";
pub(crate) fn known_local_catalog_path() -> std::path::PathBuf {
    std::env::var_os("ProgramFiles")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Program Files"))
        .join(r"Flydigi Space Station\Configs\Controller\Trigger\adapterTriggerGames.json")
}
fn safe_components(path: &std::path::Path) -> Result<(), &'static str> {
    for p in path.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
        let meta = std::fs::symlink_metadata(p).map_err(|_| "catalog path unavailable")?;
        if super::is_reparse_or_symlink(&meta) {
            return Err("catalog reparse rejected");
        }
    }
    Ok(())
}
fn bounded_read(path: &std::path::Path) -> Result<Vec<u8>, &'static str> {
    use std::io::Read;
    safe_components(path)?;
    let file = std::fs::File::open(path).map_err(|_| "catalog file unavailable")?;
    let meta = file.metadata().map_err(|_| "catalog file unavailable")?;
    if !meta.is_file() || super::is_reparse_or_symlink(&meta) || meta.len() > MAX_BYTES as u64 {
        return Err("catalog file type/size rejected");
    }
    let mut raw = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "catalog read failed")?;
    if raw.len() > MAX_BYTES {
        return Err("catalog size out of range");
    }
    Ok(raw)
}
pub(crate) fn import_path(path: &std::path::Path) -> Result<Vec<GameMetadata>, &'static str> {
    parse_catalog(&bounded_read(path)?)
}
pub(crate) fn load(root: &std::path::Path) -> Result<Vec<GameMetadata>, &'static str> {
    let path = root.join(CATALOG_FILE);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("saved catalog unavailable"),
        Ok(_) => {}
    }
    let raw = bounded_read(&path)?;
    let rows: Vec<GameMetadata> =
        serde_json::from_slice(&raw).map_err(|_| "saved catalog invalid")?;
    if !validate_saved(&rows) {
        return Err("saved catalog invalid");
    }
    Ok(rows)
}
pub(crate) fn save(root: &std::path::Path, rows: &[GameMetadata]) -> Result<(), &'static str> {
    if !validate_saved(rows) {
        return Err("catalog validation failed");
    }
    let body = serde_json::to_vec(rows).map_err(|_| "catalog encode failed")?;
    if body.len() > MAX_BYTES {
        return Err("catalog size out of range");
    }
    let path = root.join(CATALOG_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&path)
        && (!meta.is_file() || super::is_reparse_or_symlink(&meta))
    {
        return Err("saved catalog type rejected");
    }
    // Existing project atomic same-directory staging. Never delete the old
    // metadata before the successful replacement.
    super::atomic_write(&path, &body).map_err(|_| "catalog replace failed")
}
pub(crate) fn clear(root: &std::path::Path) -> Result<(), &'static str> {
    save(root, &[])
}
pub(crate) fn parse_catalog(raw: &[u8]) -> Result<Vec<GameMetadata>, &'static str> {
    if raw.is_empty() || raw.len() > MAX_BYTES {
        return Err("catalog size out of range");
    }
    let data = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    let Strict(value) =
        serde_json::from_slice(data).map_err(|_| "invalid/duplicate catalog JSON")?;
    let arr = value
        .as_array()
        .filter(|v| v.len() <= MAX_ROWS)
        .ok_or("invalid catalog array")?;
    let mut output = Vec::new();
    let mut seen = HashSet::new();
    for v in arr {
        let id = v["Id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or("invalid game ID")?;
        if !seen.insert(id) {
            return Err("duplicate game ID");
        }
        let scenes = match v.get("Scenes") {
            None | Some(Value::Null) => false,
            Some(Value::String(v)) => !v.trim().is_empty(),
            _ => return Err("invalid scene flag"),
        };
        let flag = |k: &str| v[k].as_bool().ok_or("invalid catalog flag");
        output.push(GameMetadata {
            game_id: id.to_string(),
            name: title(&v["GameName"]).ok_or("invalid game title")?,
            english_name: title(&v["EnGameName"]).ok_or("invalid english title")?,
            vendor_mod_hint: flag("IsMod")?,
            vendor_ps5_hint: flag("IsPS5")?,
            vendor_vibration_hint: flag("IsVibration")?,
            has_scene_description: scenes,
            vendor_needs_download_hint: flag("IsNeedDownMod")?,
            evidence: "catalog-metadata-only".into(),
        });
    }
    Ok(output)
}
pub(crate) fn validate_saved(rows: &[GameMetadata]) -> bool {
    if rows.len() > MAX_ROWS {
        return false;
    }
    let mut seen = HashSet::new();
    rows.iter().all(|g| {
        g.game_id
            .parse::<i64>()
            .is_ok_and(|n| n > 0 && n.to_string() == g.game_id && seen.insert(n))
            && title(&Value::String(g.name.clone())).as_deref() == Some(g.name.as_str())
            && title(&Value::String(g.english_name.clone())).as_deref()
                == Some(g.english_name.as_str())
            && g.evidence == "catalog-metadata-only"
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_whitelisted_metadata_no_vendor_or_private_values() {
        let raw = json!([{"Id":9223372036854775807i64,"GameName":"合成游戏","EnGameName":"Synthetic game","IsMod":true,"IsPS5":false,"IsVibration":true,"IsNeedDownMod":false,"Scenes":"PRIVATE_SCENE","VibParams":"PRIVATE_PARAMETERS","GamePath":"PRIVATE_PATH","ModDownLoadUrl":"PRIVATE_URL","LastPlayTime":123,"PlayCount":22}]);
        let result = parse_catalog(&serde_json::to_vec(&raw).unwrap()).unwrap();
        assert_eq!(result[0].game_id, "9223372036854775807");
        assert!(result[0].has_scene_description);
        assert!(validate_saved(&result));
        assert!(!serde_json::to_string(&result).unwrap().contains("PRIVATE"));
        assert_eq!(
            serde_json::to_value(&result).unwrap()[0]
                .as_object()
                .unwrap()
                .len(),
            9
        );
    }
    #[test]
    fn rejects_duplicates_invalid_flags_and_bounded_size() {
        assert!(parse_catalog(br#"[{"Id":1,"Id":2}]"#).is_err());
        assert!(parse_catalog(br#"[{"ignored":{"x":1,"x":2}}]"#).is_err());
        assert!(parse_catalog(&vec![b' '; MAX_BYTES + 1]).is_err());
        let ok = json!({"Id":1,"GameName":"Synthetic","EnGameName":"Synthetic","IsMod":true,"IsPS5":false,"IsVibration":true,"IsNeedDownMod":false});
        assert!(parse_catalog(&serde_json::to_vec(&json!([ok, ok])).unwrap()).is_err());
        let mut wrong = ok.clone();
        wrong["IsMod"] = json!(1);
        assert!(parse_catalog(&serde_json::to_vec(&json!([wrong])).unwrap()).is_err());
    }
    #[test]
    fn atomic_metadata_replace_clear_and_reject_invalid_without_removing_old() {
        let root = std::env::temp_dir().join(format!("bth-catalog-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let row = serde_json::json!({"Id":1,"GameName":"Fixture","EnGameName":"Fixture","IsMod":false,"IsPS5":false,"IsVibration":true,"IsNeedDownMod":false});
        let valid = parse_catalog(&serde_json::to_vec(&serde_json::json!([row])).unwrap()).unwrap();
        save(&root, &valid).unwrap();
        let mut invalid = valid.clone();
        invalid[0].evidence = "device-accepted".into();
        assert!(save(&root, &invalid).is_err());
        assert_eq!(load(&root).unwrap(), valid);
        clear(&root).unwrap();
        assert!(load(&root).unwrap().is_empty());
        std::fs::remove_file(root.join(CATALOG_FILE)).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    #[ignore = "explicit local metadata evidence check only; does not persist or print names"]
    fn authorized_local_catalog_count() {
        let rows = import_path(&known_local_catalog_path()).unwrap();
        assert_eq!(rows.len(), 95);
        assert!(validate_saved(&rows));
        println!(
            "metadata_only rows={} mod={} ps5={} vibration={} scene_hint={} need_download={}",
            rows.len(),
            rows.iter().filter(|r| r.vendor_mod_hint).count(),
            rows.iter().filter(|r| r.vendor_ps5_hint).count(),
            rows.iter().filter(|r| r.vendor_vibration_hint).count(),
            rows.iter().filter(|r| r.has_scene_description).count(),
            rows.iter().filter(|r| r.vendor_needs_download_hint).count()
        );
    }
}
