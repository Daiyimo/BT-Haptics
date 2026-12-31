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
    #[serde(default)]
    pub matching_executables: Vec<String>,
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
pub(crate) fn safe_executable(value: &str) -> Option<String> {
    let s = value.trim();
    if s.len() < 5
        || s.len() > 128
        || !s.is_ascii()
        || !s
            .as_bytes()
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b' '))
        || !s.to_ascii_lowercase().ends_with(".exe")
        || s.contains("..")
    {
        return None;
    }
    let normalized = s.to_ascii_lowercase();
    // Shared launchers, engines and emulators are not a unique game identity.
    if matches!(
        normalized.as_str(),
        "game.exe"
            | "launcher.exe"
            | "client.exe"
            | "start.exe"
            | "steam.exe"
            | "epicgameslauncher.exe"
            | "client-win64-shipping.exe"
            | "game-win64-shipping.exe"
            | "project-win64-shipping.exe"
            | "javaw.exe"
            | "rpcs3.exe"
            | "pcsx2.exe"
            | "retroarch.exe"
            | "yuzu.exe"
            | "ryujinx.exe"
            | "ryujinx.ava.exe"
            | "cemu.exe"
    ) {
        return None;
    }
    Some(normalized)
}
fn matching_executables(row: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |s: &str| {
        if let Some(name) = safe_executable(s)
            && !out.contains(&name)
            && out.len() < 16
        {
            out.push(name);
        }
    };
    for key in ["ExeName", "ProcessGameName"] {
        if let Some(s) = row[key].as_str() {
            add(s);
        }
    }
    if let Some(items) = row["ProcessGameNames"].as_array() {
        for v in items.iter().take(16) {
            if let Some(s) = v.as_str() {
                add(s);
            }
        }
    } else if let Some(s) = row["ProcessGameNames"].as_str().filter(|s| s.len() <= 2048) {
        // Some local snapshots store a JSON list string rather than an array.
        if let Ok(items) = serde_json::from_str::<Vec<String>>(s) {
            for x in items.iter().take(16) {
                add(x);
            }
        } else if let Some(x) = safe_executable(s) {
            add(&x);
        }
    }
    out
}
const CATALOG_FILE: &str = "flydigi-catalog.json";
pub(crate) fn known_flydigi_install_root() -> Result<std::path::PathBuf, &'static str> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };
    let mut folder = std::ptr::null_mut();
    let hr = unsafe {
        SHGetKnownFolderPath(
            &FOLDERID_ProgramFiles,
            KF_FLAG_DEFAULT as u32,
            std::ptr::null_mut(),
            &mut folder,
        )
    };
    if hr < 0 || folder.is_null() {
        return Err("Program Files unavailable");
    }
    let path = unsafe {
        let mut len = 0usize;
        while len < 32768 && *folder.add(len) != 0 {
            len += 1;
        }
        let result = if len == 32768 {
            None
        } else {
            Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(
                std::slice::from_raw_parts(folder, len),
            )))
        };
        CoTaskMemFree(folder.cast());
        result.ok_or("Program Files unavailable")?
    };
    Ok(path.join("Flydigi Space Station"))
}
pub(crate) fn known_local_catalog_path() -> Result<std::path::PathBuf, &'static str> {
    Ok(known_flydigi_install_root()?.join(r"Configs\Controller\Trigger\adapterTriggerGames.json"))
}
fn local_absolute(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let drive = match prefix.kind() {
        Prefix::Disk(c) | Prefix::VerbatimDisk(c) => c,
        _ => return false, // UNC, device and non-filesystem names
    };
    if !path.is_absolute() || path.components().any(|p| matches!(p, Component::ParentDir)) {
        return false;
    }
    // A drive letter can be a mapped network path, not necessarily local.
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    matches!(
        unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) },
        2 | 3 | 5 | 6
    )
}
pub(crate) fn safe_components(path: &std::path::Path) -> Result<(), &'static str> {
    if !local_absolute(path) {
        return Err("catalog path must be absolute and local");
    }
    for p in path.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
        let meta = std::fs::symlink_metadata(p).map_err(|_| "catalog path unavailable")?;
        if super::is_reparse_or_symlink(&meta) {
            return Err("catalog reparse rejected");
        }
    }
    Ok(())
}
pub(crate) fn checked_final_name(
    file: &std::fs::File,
    path: &std::path::Path,
) -> Result<(), &'static str> {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, GetLongPathNameW, VOLUME_NAME_DOS,
    };
    if !local_absolute(path) {
        return Err("catalog path must be absolute and local");
    }
    let mut buffer = vec![0u16; 32768];
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if len == 0 || len >= buffer.len() {
        return Err("catalog final path unavailable");
    }
    let actual =
        String::from_utf16(&buffer[..len]).map_err(|_| "catalog final path unavailable")?;
    let expected = path.to_str().ok_or("catalog expected path unavailable")?;
    // Strip only the Win32 extended prefix; never substitute a canonicalized link target.
    let strip = |name: &str| {
        if let Some(s) = name.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{s}")
        } else {
            name.strip_prefix(r"\\?\")
                .unwrap_or(name)
                .replace('/', "\\")
        }
    };
    let pinned = strip(&actual);
    if pinned.eq_ignore_ascii_case(&strip(expected)) {
        return Ok(());
    }
    // A genuine DOS alias (e.g. a short-name TEMP) can differ from the
    // normalized name of the *opened handle*. Expand filesystem spelling only.
    // Both spellings must still be ordinary local paths without reparse points;
    // no second open/canonicalize or suffix comparison can authorize the handle.
    safe_components(path)?;
    let input: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    if input[..input.len() - 1].contains(&0) {
        return Err("catalog final path mismatch");
    }
    let n = unsafe { GetLongPathNameW(input.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
        as usize;
    if n == 0 || n >= buffer.len() {
        return Err("catalog final path mismatch");
    }
    let long = String::from_utf16(&buffer[..n]).map_err(|_| "catalog final path mismatch")?;
    let expanded = std::path::Path::new(&long);
    safe_components(expanded)?;
    if !pinned.eq_ignore_ascii_case(&strip(&long)) {
        return Err("catalog final path mismatch");
    }
    Ok(())
}
fn bounded_read(path: &std::path::Path) -> Result<Vec<u8>, &'static str> {
    use std::io::Read;
    safe_components(path)?;
    let file = std::fs::File::open(path).map_err(|_| "catalog file unavailable")?;
    checked_final_name(&file, path)?;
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
    let mut rows: Vec<GameMetadata> =
        serde_json::from_slice(&raw).map_err(|_| "saved catalog invalid")?;
    // RC17 accepted these shared emulators. Keep the old library readable,
    // but never treat either process as a specific game.
    for row in &mut rows {
        row.matching_executables
            .retain(|n| !matches!(n.as_str(), "cemu.exe" | "ryujinx.ava.exe"));
    }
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
            matching_executables: matching_executables(v),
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
            && g.matching_executables.len() <= 16
            && g.matching_executables
                .iter()
                .all(|name| safe_executable(name).as_ref() == Some(name))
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
            10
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
    fn opened_handle_must_match_the_exact_expected_path() {
        let root = std::env::temp_dir().join(format!("bth-catalog-path-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let actual = root.join("actual.json");
        let expected = root.join("expected.json");
        std::fs::write(&actual, b"[]").unwrap();
        std::fs::write(&expected, b"[]").unwrap();
        let file = std::fs::File::open(&actual).unwrap();
        assert!(checked_final_name(&file, &actual).is_ok());
        assert!(checked_final_name(&file, &expected).is_err());
        drop(file);
        std::fs::remove_file(actual).unwrap();
        std::fs::remove_file(expected).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn short_spelling_keeps_full_local_handle_identity_and_rejects_junction() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
        let root = std::env::temp_dir().join(format!("bth-long-fixture-{}", uuid::Uuid::new_v4()));
        let real = root.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let path = real.join("synthetic catalog sample.json");
        std::fs::write(&path, b"[]").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let input: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut buf = vec![0u16; 32768];
        let n = unsafe { GetShortPathNameW(input.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) }
            as usize;
        assert!(n > 0 && n < buf.len());
        let short = std::path::PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
        assert!(checked_final_name(&file, &short).is_ok());
        let other = real.join("synthetic catalog different.json");
        std::fs::write(&other, b"[]").unwrap();
        assert!(checked_final_name(&file, &other).is_err());
        // Only fixed names and two owned siblings inside one disposable test dir.
        // A local NTFS junction needs no administrator/developer mode.
        let link = root.join("link");
        let command = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let created = std::process::Command::new(command)
            .env("BTH_CATALOG_JUNCTION_FIXTURE", &root)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
                "$ErrorActionPreference='Stop'; $r=$env:BTH_CATALOG_JUNCTION_FIXTURE; New-Item -Path (Join-Path $r 'link') -ItemType Junction -Value (Join-Path $r 'real') | Out-Null"])
            .creation_flags(0x08000000).output().unwrap();
        assert!(
            created.status.success(),
            "synthetic NTFS junction creation failed"
        );
        let through_link = link.join(path.file_name().unwrap());
        assert!(safe_components(&through_link).is_err());
        assert!(checked_final_name(&file, &through_link).is_err());
        assert!(!local_absolute(std::path::Path::new(
            r"\\server\share\sample.json"
        )));
        assert!(!local_absolute(&real.join(r"..\real\sample.json")));
        drop(file);
        std::fs::remove_dir(link).unwrap(); // remove the link itself, never recurse
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(other).unwrap();
        std::fs::remove_dir(real).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    #[ignore = "explicit local metadata evidence check only; does not persist or print names"]
    fn authorized_local_catalog_count() {
        let rows = import_path(&known_local_catalog_path().unwrap()).unwrap();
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

#[test]
fn local_matching_exe_is_a_bounded_basename_not_a_path_or_shared_launcher() {
    let row = serde_json::json!({"ExeName":"UniqueGame.exe","ProcessGameName":"C:\\private\\not.exe","ProcessGameNames":["uniqueGAME.exe","client-Win64-shipping.exe","Second-Game.exe","https://bad.exe","..foo.exe"]});
    assert_eq!(
        matching_executables(&row),
        ["uniquegame.exe", "second-game.exe"]
    );
    assert!(safe_executable("Game.exe").is_none());
}
