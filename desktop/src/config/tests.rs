// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use layout::*;
use std::{fs, os::windows::fs::OpenOptionsExt, path::PathBuf};
use uuid::Uuid;

const TEST_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("bt-config-test-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn device() -> Value {
    json!({"pid":"5173","id":TEST_ID,"path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","direct":true,"nativeRhythm":true,"shoulders":true,"modelCode":"KP70C","name":"鲲鹏"})
}
fn own_path(root: &std::path::Path, kind: &str) -> PathBuf {
    Paths::new(root, &device(), kind).unwrap().own
}
fn own_backup(root: &std::path::Path, kind: &str) -> PathBuf {
    Paths::new(root, &device(), kind).unwrap().own_backup()
}
fn legacy_device() -> Value {
    json!({"pid":"5173","direct":true,"nativeRhythm":true,"shoulders":true,"modelCode":"KP70C","name":"鲲鹏"})
}
fn flydigi_device(id: &str) -> Value {
    json!({
        "pid":"2501","id":id,"settingsKey":id,"path":r"\\?\hid#vid_37d7&pid_2501&mi_00#fixture",
        "brand":"flydigi","provider":"flydigi","vendorId":"37D7",
        "containerId":"11111111111111111111111111111111","gripContinuous":true,
        "input":true,"access":"grip","direct":false,"shoulders":false,"nativeRhythm":false,
        "channelCount":2,"modelCode":"APEX5","name":"飞智八爪鱼5（APEX 5）"
    })
}
fn word(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn ds_audio_is_opt_in_and_round_trips() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    assert_eq!(read(&dir.0, &d, "dualsense")?["audioVibration"], false);
    write(
        &dir.0,
        &d,
        "dualsense",
        json!({"audioVibration":true,"triggerEffects":true}),
    )?;
    let ds = read(&dir.0, &d, "dualsense")?;
    assert_eq!(ds["audioVibration"], true);
    assert_eq!(ds["triggerEffects"], true);
    Ok(())
}

#[test]
fn trigger_vibration_defaults_off_and_validates_types() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    assert_eq!(read(&dir.0, &d, "dualsense")?["triggerVibration"], false);
    let old_path = Paths::new(&dir.0, &d, "dualsense")?.own;
    fs::write(
        &old_path,
        br#"{"audioVibration":true,"triggerEffects":true}"#,
    )?;
    let before = fs::read(&old_path)?;
    let old = read(&dir.0, &d, "dualsense")?;
    assert_eq!(old["triggerVibration"], false);
    assert_eq!(old["triggerEffects"], true);
    assert_eq!(
        fs::read(&old_path)?,
        before,
        "reading must not rewrite old files"
    );
    let saved = write(&dir.0, &d, "dualsense", json!({"triggerVibration":true}))?;
    assert_eq!(saved["triggerVibration"], true);
    assert_eq!(read(&dir.0, &d, "dualsense")?["triggerVibration"], true);
    for bad in [
        json!({"triggerVibration":"true"}),
        json!({"triggerVibration":1}),
        json!({"triggerVibration":null}),
    ] {
        assert!(dualsense(bad).is_err());
        assert!(write(&dir.0, &d, "dualsense", json!({"triggerVibration":"true"})).is_err());
    }
    assert_eq!(read(&dir.0, &d, "dualsense")?["triggerVibration"], true);
    // A later save rotates the previous generation, including the new field.
    write(
        &dir.0,
        &d,
        "dualsense",
        json!({"triggerVibration":false,"gains":[1,2,3,4]}),
    )?;
    let backup = backup(&dir.0, &d, "dualsense")?;
    assert_eq!(backup["triggerVibration"], true);
    Ok(())
}

#[test]
fn ini_accepts_last_valid_port() -> Result<()> {
    let dir = Sandbox::new();
    assert_eq!(port(&dir.0), 18821);
    fs::write(
        dir.0.join("BT-Haptics.ini"),
        "\u{feff}Port=1234\r\n#Port=1337\n poRt = 4321\nPort=999\nPort=65536",
    )?;
    assert_eq!(port(&dir.0), 4321);
    Ok(())
}

#[test]
fn factory_and_sparse_records_are_distinct() {
    let d = device();
    let fresh = defaults(&d);
    let p = &fresh["profile"];
    assert_eq!(p["audioResponse"], "rhythm");
    assert_eq!(p["voiceFilter"], "balanced");
    assert_eq!(p["gripGain"], 52);
    assert_eq!(fresh["dualSense"]["gains"], json!([65, 65, 65, 65]));
    let old = normalize(
        &d,
        json!({"AUDIORESPONSE":"unknown","UnknownField":1,"gamePreset":"../bad"}),
    );
    assert_eq!(old["audioResponse"], "continuous");
    assert_eq!(old["voiceFilter"], "off");
    assert_eq!(old["shoulderGain"], 65);
    assert_eq!(old["impactProtection"], true);
    assert!(old["gamePreset"].is_null());
    assert!(old.get("unknownField").is_none());
    assert!(validate(&old).is_err());
    let mixed = normalize(&d, json!({"audioResponse":"rhythm","dialogue":true}));
    assert!(validate(&mixed).is_err());
    let explicit = normalize(
        &d,
        json!({"audioResponse":"rhythm","dialogue":true,"dialogueStrength":0,"shoulderBgm":true,"bgm":false}),
    );
    assert!(validate(&explicit).is_ok());
}

#[test]
fn legacy_file_migrates_without_changing_source() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let raw = br#"{"Shoulder":true,"Grip":false,"Trigger":true,"TriggerPress":true,"GripGain":23}"#;
    let path = root.join("profile.json");
    fs::write(&path, raw)?;
    let p = read(root, &d, "profile")?;
    assert_eq!(
        p["previousChannels"],
        json!({"shoulder":true,"grip":false,"audioGrip":false,"trigger":true,"triggerPress":true})
    );
    assert_eq!(p["triggerPress"], false);
    assert_eq!(p["gripGain"], 23);
    validate(&p)?;
    assert!(write(root, &d, "profile", serde_json::from_slice(raw)?).is_err());
    assert_eq!(fs::read(&path)?, raw);
    write(root, &d, "profile", p.clone())?;
    assert_eq!(read(root, &d, "profile")?, p);
    let mut grip = d.clone();
    grip["direct"] = json!(false);
    grip["nativeRhythm"] = json!(false);
    fs::write(
        own_path(root, "profile"),
        br#"{"AudioResponse":"adaptive","AdaptiveTriggers":true,"GamePreset":"foo"}"#,
    )?;
    let fallback = read(root, &grip, "profile")?;
    assert_eq!(fallback["audioResponse"], "continuous");
    assert_eq!(fallback["adaptiveTriggers"], false);
    assert!(fallback["gamePreset"].is_null());
    validate(&fallback)
}

#[test]
fn units_inherit_once_then_save_independently() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let legacy = legacy_device();
    let mut first = device();
    first["id"] = json!("A".repeat(64));
    first["path"] = json!(r"\\?\hid#vid_20bc&pid_5173&mi_01#first");
    let mut second = first.clone();
    second["id"] = json!("B".repeat(64));
    second["path"] = json!(r"\\?\hid#vid_20bc&pid_5173&mi_01#second");
    for (d, n) in [(&legacy, 33), (&first, 42), (&second, 75)] {
        if d != &legacy {
            assert_eq!(read(root, d, "profile")?["gripGain"], 33);
        }
        write(
            root,
            d,
            "profile",
            json!({"audioResponse":"continuous","shoulder":false,"grip":true,"audioGrip":true,"gripGain":n}),
        )?;
    }
    for (d, n) in [(&legacy, 33), (&first, 42), (&second, 75)] {
        assert_eq!(read(root, d, "profile")?["gripGain"], n);
    }
    write(
        root,
        &first,
        "presets",
        json!([{"name":"one","settings":{}}]),
    )?;
    write(root, &first, "dualsense", json!({"gains":[12,13,14,15]}))?;
    assert_eq!(read(root, &second, "presets")?, json!([]));
    assert_eq!(read(root, &first, "dualsense")?["gains"][0], 12);
    assert_eq!(read(root, &second, "dualsense")?["gains"][0], 65);
    Ok(())
}

#[test]
fn backup_and_recovery_preserve_both_generations() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = legacy_device();
    let original = write(root, &d, "profile", defaults(&d)["profile"].clone())?;
    write(
        root,
        &d,
        "profile",
        json!({"audioResponse":"continuous","shoulder":false,"grip":true,"audioGrip":true,"gripGain":21}),
    )?;
    let mut sibling = d.clone();
    sibling["pid"] = json!("5174");
    assert_eq!(backup(root, &sibling, "audio")?, original);
    assert_eq!(read(root, &sibling, "profile")?["gripGain"], 21);
    let path = Paths::new(root, &d, "profile")?.own;
    fs::write(&path, "{bad")?;
    assert!(write(root, &d, "profile", original.clone()).is_err());
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join("5173.json.bak"))?;
    assert!(read(root, &d, "profile").is_err());
    assert_eq!(fs::read_to_string(&path)?, "{bad");
    drop(locked);
    fs::write(root.join("configuration.log"), vec![b'x'; 256 * 1024])?;
    assert_eq!(read(root, &d, "profile")?, original);
    assert!(root.join("configuration.log.1").is_file());
    assert_eq!(backup(root, &d, "audio")?, original);
    let bad = fs::read_dir(root)?
        .flatten()
        .find(|item| item.path().extension().is_some_and(|x| x == "corrupt"))
        .unwrap();
    assert_eq!(fs::read_to_string(bad.path())?, "{bad");
    write(root, &d, "profile", original)?;
    assert!(warning().is_none_or(|s| !s.starts_with("5173.json：")));
    Ok(())
}

#[test]
fn keep_awake_defaults_on_and_persists_opt_out() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = &Value::Null;
    assert_eq!(read(root, d, "options")?["keepAwake"], true);
    fs::write(root.join("app-options.json"), r#"{"startAtLogin":false}"#)?;
    assert_eq!(read(root, d, "options")?["keepAwake"], true);
    write(root, d, "options", json!({"keepAwake":false}))?;
    assert_eq!(read(root, d, "options")?["keepAwake"], false);
    assert!(validate_options(&json!({"keepAwake": "true"})).is_err());
    Ok(())
}

#[test]
fn locked_options_cannot_be_overwritten() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = &Value::Null;
    let saved = write(root, d, "options", json!({"theme":"dark"}))?;
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join("app-options.json"))?;
    assert!(read(root, d, "options").is_err());
    assert!(write(root, d, "options", json!({})).is_err());
    drop(locked);
    assert_eq!(read(root, d, "options")?, saved);
    Ok(())
}

#[test]
fn gains_keep_explicit_game_zero_and_endpoint_keys() -> Result<()> {
    let dir = Sandbox::new();
    let d = &Value::Null;
    let options = json!({"Theme":"bad","CloseAction":"tray","Shortcut":{},
        "PlaybackGains":{"game-process":7,"GAME-PROCESS:A.exe:one":0,"game-process:A.exe:two":-8,"quiet":0,"THEME":99}});
    let saved = write(&dir.0, d, "options", options)?;
    assert_eq!(saved, read(&dir.0, d, "options")?);
    let gains = &saved["playbackGains"];
    assert_eq!(saved["theme"], "red");
    assert_eq!(saved["shortcut"]["dualSensePulses"], 2);
    assert_eq!(saved["shortcut"]["padChord"], 160);
    assert_eq!(
        playback_gain(gains, &gain_key("game-process:a.exe", "one")),
        0
    );
    assert_eq!(
        playback_gain(gains, &gain_key("game-process:a.exe", "two")),
        -8
    );
    assert_eq!(
        playback_gain(gains, &gain_key("game-process:b.exe", "one")),
        7
    );
    assert_eq!(gains["THEME"], 24);
    assert!(gains.get("quiet").is_none());
    Ok(())
}

#[test]
fn imports_accept_legacy_and_versioned_files_and_never_grant_adapter_input() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    write(
        root,
        &d,
        "presets",
        json!([{"name":" keep ","settings":{"adapterInput":true}}]),
    )?;
    let pack = json!({"Version":1,"ProductId":"5194","Presets":[{"Name":"KEEP","Settings":{}},
        {"Name":" new ","Settings":{"VoiceFilter":"strict","AdapterInput":true}},{"Name":"NEW","Settings":{}}]});
    let added = import(root, &d, pack)?;
    assert_eq!(added["imported"], 1);
    assert_eq!(added["productId"], "5173");
    assert_eq!(added["presets"][0]["settings"]["adapterInput"], true);
    assert_eq!(added["presets"][1]["settings"]["adapterInput"], false);
    assert_eq!(added["presets"][1]["settings"]["voiceFilter"], "strict");
    assert_eq!(backup(root, &d, "presets")?.as_array().unwrap().len(), 1);
    let legacy = json!([{"name":"older","settings":{}}]);
    assert_eq!(import(root, &d, legacy.clone())?["imported"], 1);
    assert!(import(root, &d, legacy).is_err());
    assert!(import(root, &d, json!({"version":2,"presets":[]})).is_err());
    assert!(
        write(
            root,
            &d,
            "presets",
            json!([{"name":"X","settings":{}},{"name":" x ","settings":{}}])
        )
        .is_err()
    );
    assert!(
        write(
            root,
            &d,
            "presets",
            json!([{"name":"😀".repeat(21),"settings":{}}])
        )
        .is_err()
    );
    assert_eq!(read(root, &d, "presets")?.as_array().unwrap().len(), 3);
    let full = Value::Array(
        (0..200)
            .map(|n| json!({"name":format!("p{n}"),"settings":{}}))
            .collect(),
    );
    write(root, &d, "presets", full)?;
    assert!(import(root, &d, json!([{"name":"overflow","settings":{}}])).is_err());
    Ok(())
}

#[test]
fn preset_backup_keeps_usable_legacy_entries_without_rewriting_the_backup() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let long = "长".repeat(41);
    let path = own_backup(root, "presets");
    let raw = json!([
        null,
        {"name":"usable","settings":{}},
        {"name":"missing-settings"},
        {"name":long.clone(),"settings":{"audioResponse":"rhythm","dialogueStrength":60}},
        {"settings":{}}
    ]);
    let bytes = serde_json::to_vec(&raw)?;
    fs::write(&path, &bytes)?;
    let list = backup(root, &d, "presets")?;
    let entries = list.as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["name"], "usable");
    assert_eq!(entries[1]["name"], long);
    assert_eq!(entries[1]["settings"]["dialogueStrength"], 60);
    assert_eq!(fs::read(&path)?, bytes);
    Ok(())
}

#[test]
fn restoring_the_exact_previous_preset_list_keeps_legacy_names() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let long = "长".repeat(41);
    let original = json!([
        {"name":long.clone(),"settings":{"gripGain":42}},
        {"name":"normal","settings":{}}
    ]);
    fs::write(own_path(root, "presets"), serde_json::to_vec(&original)?)?;
    write(root, &d, "presets", json!([]))?;
    let previous = backup(root, &d, "presets")?;
    assert_eq!(previous.as_array().unwrap().len(), 2);
    assert_eq!(previous[0]["name"], long);
    assert_eq!(previous[0]["settings"]["gripGain"], 42);
    let restored = write(root, &d, "presets", previous)?;
    assert_eq!(restored[0]["name"], long);
    assert_eq!(restored[0]["settings"]["gripGain"], 42);
    assert_eq!(read(root, &d, "presets")?, restored);
    Ok(())
}

#[test]
fn changed_or_new_long_named_presets_are_still_rejected() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let long = "长".repeat(41);
    let original = json!([
        {"name":long.clone(),"settings":{"gripGain":42}},
        {"name":"normal","settings":{}}
    ]);
    fs::write(own_path(root, "presets"), serde_json::to_vec(&original)?)?;
    write(root, &d, "presets", json!([]))?;
    let main = fs::read(own_path(root, "presets"))?;
    let bak = fs::read(own_backup(root, "presets"))?;
    let previous = backup(root, &d, "presets")?;
    let mut changed = previous.clone();
    changed[0]["settings"]["gripGain"] = json!(43);
    let error = write(root, &d, "presets", changed).unwrap_err();
    assert!(error.to_string().contains("40 个字符"), "{error}");
    let mut added = previous;
    added
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"新".repeat(41),"settings":{}}));
    let error = write(root, &d, "presets", added).unwrap_err();
    assert!(error.to_string().contains("40 个字符"), "{error}");
    let error = import(root, &d, json!([{"name":"导".repeat(41),"settings":{}}])).unwrap_err();
    assert!(error.to_string().contains("40 个字符"), "{error}");
    assert_eq!(fs::read(own_path(root, "presets"))?, main);
    assert_eq!(fs::read(own_backup(root, "presets"))?, bak);
    Ok(())
}

#[test]
fn unusable_nonempty_backup_is_not_an_empty_restore() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let main = own_path(root, "presets");
    let original = serde_json::to_vec(&json!([{"name":"existing","settings":{}}]))?;
    fs::write(&main, &original)?;
    fs::write(
        own_backup(root, "presets"),
        serde_json::to_vec(&json!([
            null,
            {"name":"","settings":{}},
            {"name":"missing-settings"}
        ]))?,
    )?;
    let error = backup(root, &d, "presets").unwrap_err();
    assert_eq!(super::error_status(&error), Some(404), "{error}");
    assert_eq!(fs::read(&main)?, original);
    let empty = Sandbox::new();
    fs::write(own_backup(&empty.0, "presets"), b"[]")?;
    assert_eq!(backup(&empty.0, &d, "presets")?, json!([]));
    Ok(())
}

#[test]
fn invalid_new_or_imported_presets_fail_without_touching_files() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let main = own_path(root, "presets");
    let bak = own_backup(root, "presets");
    let before_main = serde_json::to_vec(&json!([
        {"name":"existing","settings":{}},
        {"name":"second","settings":{}}
    ]))?;
    let before_bak = b"legacy backup sentinel".to_vec();
    fs::write(&main, &before_main)?;
    fs::write(&bak, &before_bak)?;
    let invalid = json!({"audioResponse":"rhythm","dialogueStrength":60});
    let error = write(
        root,
        &d,
        "presets",
        json!([
            {"name":"existing","settings":{}},
            {"name":"second","settings":{}},
            {"name":"bad","settings":invalid.clone()}
        ]),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("对白频段和背景声抑制仅适用于连续模式"),
        "{error}"
    );
    assert_eq!(fs::read(&main)?, before_main);
    assert_eq!(fs::read(&bak)?, before_bak);
    let error = import(root, &d, json!([{"name":"bad-import","settings":invalid}])).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("对白频段和背景声抑制仅适用于连续模式"),
        "{error}"
    );
    assert_eq!(fs::read(&main)?, before_main);
    assert_eq!(fs::read(&bak)?, before_bak);
    let valid_dir = Sandbox::new();
    let imported = import(
        &valid_dir.0,
        &d,
        json!([{"name":"good","settings":{"audioResponse":"rhythm","dialogueStrength":0,"grip":true,"audioGrip":true}}]),
    )?;
    let good = imported["presets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "good")
        .unwrap();
    let saved = write(&valid_dir.0, &d, "profile", good["settings"].clone())?;
    assert_eq!(saved["audioResponse"], "rhythm");
    let write_dir = Sandbox::new();
    let written = write(
        &write_dir.0,
        &d,
        "presets",
        json!([{"name":"new-valid","settings":{"audioResponse":"rhythm","dialogueStrength":0}}]),
    )?;
    assert_eq!(written[0]["name"], "new-valid");
    Ok(())
}

#[test]
fn legacy_invalid_presets_stay_readable_and_unchanged_entries_can_be_kept() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let long = "旧".repeat(41);
    let legacy = json!([
        {"name":long.clone(),"settings":{"audioResponse":"rhythm","dialogueStrength":60}},
        {"name":"normal","settings":{}}
    ]);
    fs::write(own_path(root, "presets"), serde_json::to_vec(&legacy)?)?;
    let loaded = read(root, &d, "presets")?;
    assert_eq!(loaded.as_array().unwrap().len(), 2);
    assert_eq!(loaded[0]["name"], long);
    assert_eq!(loaded[0]["settings"]["dialogueStrength"], 60);
    let current: Presets = serde_json::from_value(loaded.clone())?;
    let mut kept = current.clone();
    kept.push(serde_json::from_value(json!({"name":"new","settings":{}}))?);
    normalize_presets((&d).into(), &mut kept, &current)?;
    assert_eq!(kept.len(), 3);
    let mut changed_json = loaded;
    changed_json[0]["settings"]["dialogueStrength"] = json!(61);
    let mut changed: Presets = serde_json::from_value(changed_json)?;
    let error = normalize_presets((&d).into(), &mut changed, &kept).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("对白频段和背景声抑制仅适用于连续模式"),
        "{error}"
    );
    Ok(())
}

#[test]
fn split_sticks_and_gains_are_bounded_and_backed_up() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let ds = write(
        root,
        &d,
        "dualsense",
        json!({"Gains":[500,-10,300,0],"Enabled":[true],
        "Sticks":{"Enabled":true,"ScaleX":50,"Right":{"ScaleX":300,"Point3":90,"Right":{},"Lt":{}},
            "Lt":{"Inner":-10,"Limit":150},"Rt":{"Inner":80,"Limit":-10,"Curve":"quick"}}}),
    )?;
    assert_eq!(ds["gains"], json!([100, 0, 200, 0]));
    assert_eq!(ds["enabled"], json!([true, true, true, true]));
    let s = &ds["sticks"];
    assert!(sticks::valid_sticks(s));
    assert_eq!(s["right"]["scaleX"], 200);
    assert_eq!(s["right"]["point3"], 50);
    assert_eq!(s["right"]["enabled"], true);
    assert!(s["right"]["right"].is_null() && s["right"]["lt"].is_null());
    assert_eq!(s["rt"], json!({"inner":40,"limit":15,"curve":"quick"}));
    write(root, &d, "dualsense", json!({}))?;
    assert_eq!(backup(root, &d, "dualsense")?, ds);
    assert!(read(root, &d, "dualsense")?["sticks"].is_null());
    Ok(())
}

#[test]
fn offline_preview_uses_six_channel_policy_without_forging_live_identity() {
    let p = json!({"audioResponse":"adaptive","sourceMode":"custom","shoulder":true,
        "shoulderGain":65,"grip":true,"audioGrip":true,"gripGain":60,
        "adaptiveTriggers":true,"adaptiveResistance":true,"base":10,"kick":24});
    let preview = preview_settings(&p).unwrap();
    assert_eq!(preview, settings(&device(), &p, 0, 0).unwrap());
    assert_eq!(word(&preview, SHOULDER), 1);
    assert_eq!(word(&preview, TRIGGER), 1);
    let unbound = settings(&legacy_device(), &p, 0, 0).unwrap();
    assert_eq!(word(&unbound, SHOULDER), 0);
    assert_eq!(word(&unbound, TRIGGER), 0);
    let mut wrong_brand = device();
    wrong_brand["path"] = json!(r"\\?\hid#vid_37d7&pid_5173#fixture");
    let unbound = settings(&wrong_brand, &p, 0, 0).unwrap();
    assert_eq!(word(&unbound, SHOULDER), 0);
    assert_eq!(word(&unbound, TRIGGER), 0);
}

#[test]
fn wire_layout_preserves_flags_rack_and_generation() {
    let p = json!({"audioResponse":"adaptive","adaptiveTriggers":true,"adaptiveResistance":true,
        "grip":true,"audioGrip":true,
        "voiceFilter":"strict","impactProtection":false,"autoGain":true,"harmonicSuppression":true,
        "adapterInput":true,"lowLatencyDialogue":true,"effects":{"impact":-1,"tail":23,"recoil":50,"damping":76,"separation":0,"dynamicFrequency":true},
        "rack":{"enabled":true,"mixer":{"duck":150,"recovery":2000,"knee":-5,"fatigue":90},
            "nodes":[{"enabled":true,"target":1,"priority":110,"gain":75,"sensitivity":999,"threshold":3,"attack":20,"hold":15,"release":125,"cooldown":80}]}});
    let bytes = settings(&device(), &p, 45, -8).unwrap();
    assert_eq!(bytes.len(), 1552);
    assert_eq!(word(&bytes, 360), 2024 | 2048);
    assert_eq!(
        word(&bytes, MIX),
        8 | 20 << 4 | 15 << 9 | 10 << 14 | 5 << 19 | 20 << 24 | 1 << 29
    );
    assert_eq!(word(&bytes, 364), -70701);
    assert_eq!(
        &bytes[368..380],
        &[1, 100, 40, 85, 220, 5, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        &bytes[380..396],
        &[1, 1, 75, 250, 3, 100, 20, 0, 15, 0, 125, 0, 80, 0, 0, 0]
    );
    assert_eq!(word(&bytes, XBOX_SHORTCUT), 0);
    assert_eq!(word(&bytes, PLAYBACK_GENERATION), 45);
    assert_eq!(word(&bytes, PLAYBACK_GAIN), -8);
}

#[test]
fn rack_and_channel_zero_points_share_curve_base_without_losing_the_peak() {
    let d = device();
    let points = json!([[0, 0], [0.5, 1], [1, 0]]);
    let rack = json!({"enabled":true,"mixer":{"duck":45,"recovery":240,"knee":80,"fatigue":25},
        "nodes":[{"enabled":true,"target":0,"priority":90,"gain":80,"sensitivity":100,
            "threshold":0,"attack":0,"hold":0,"release":0,"cooldown":0}]});
    for profile in [
        json!({"audioResponse":"adaptive","channels":[{"curve":[0,0,0,0,0,0,0],"points":points.clone()},null,null,null,null,null],"rack":rack.clone()}),
        json!({"audioResponse":"rhythm","blendEnabled":true,"adaptiveShare":50,
            "channels":[{"curve":[0,0,0,0,0,0,0],"points":points.clone()},null,null,null,null,null],"rack":rack}),
    ] {
        let bytes = settings(&d, &profile, 0, 0).unwrap();
        assert_eq!(word(&bytes, CURVE_BASE), -70701);
        assert_eq!(word(&bytes, CURVE_BASE + 16) & 0xff, 1);
        assert_eq!(word(&bytes, CHANNEL_BASE + CUSTOM), 1);
        for (band, expected) in [0, 33, 67, 100, 67, 33, 0].into_iter().enumerate() {
            assert_eq!(
                word(&bytes, CHANNEL_BASE + BANDS + 4 * band),
                expected,
                "band {band}"
            );
        }
        let saved = normalize(&d, profile.clone());
        assert_eq!(
            saved["channels"][0]["points"],
            json!([[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]])
        );
        assert_eq!(saved["channels"][0]["curve"], json!([0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(saved["rack"]["enabled"], true);
    }
    // Without the rack the original point block remains on the wire.
    let plain = json!({"audioResponse":"adaptive",
        "channels":[{"curve":[0,0,0,0,0,0,0],"points":points},null,null,null,null,null]});
    let bytes = settings(&d, &plain, 0, 0).unwrap();
    assert_eq!(word(&bytes, CURVE_BASE), 3);
    assert_eq!(word(&bytes, CURVE_BASE + 4), 0);
    assert_eq!(word(&bytes, CURVE_BASE + 8), 0);
    assert_eq!(word(&bytes, CURVE_BASE + 12), 5000);
    assert_eq!(word(&bytes, CURVE_BASE + 16), 10000);
    assert_eq!(word(&bytes, CURVE_BASE + 20), 10000);
    assert_eq!(word(&bytes, CURVE_BASE + 24), 0);
    assert_eq!(word(&bytes, CHANNEL_BASE + BANDS), 0);
}

#[test]
fn routing_preserves_silence_and_separate_trigger_strength() {
    let d = device();
    let p = json!({"audioResponse":"rhythm","trigger":true,"grip":true,"audioGrip":false,"kick":72,
        "blendEnabled":true,"adaptiveShare":120,"triggerSensitivity":150,"triggerThreshold":45,
        "channels":[{"curve":[0,0,0,0,0,0,0],"points":[[0,0],[0.5,1],[1,0]]},null,null,null,
            {"gain":20,"followTriggerResponse":true,"curve":[90,75,20,0,0,0,0]},null],
        "triggers":{"left":{"strength":15},"right":{"strength":0,"followShared":true}}});
    let bytes = settings(&d, &p, 0, 0).unwrap();
    assert_eq!(word(&bytes, SOUND_FLAGS), 8192 | 4096 | 1024 | 100 << 16);
    assert_eq!(word(&bytes, TRIGGER), 1);
    assert_eq!(word(&bytes, GRIP), 0);
    assert_eq!(word(&bytes, KICK), 15);
    assert_eq!(word(&bytes, KICK + 4), 60);
    assert_eq!(word(&bytes, CHANNEL_BASE + CUSTOM), 1);
    assert_eq!(word(&bytes, CHANNEL_BASE + BANDS), 0);
    assert_eq!(word(&bytes, CHANNEL_BASE + CHANNEL_STRIDE + BANDS), 5);
    assert_eq!(word(&bytes, CHANNEL_BASE + 4 * CHANNEL_STRIDE + GAIN), 100);
    assert_eq!(
        word(&bytes, CHANNEL_BASE + 4 * CHANNEL_STRIDE + SENSITIVITY),
        150
    );
    assert_eq!(
        word(&bytes, CHANNEL_BASE + 4 * CHANNEL_STRIDE + THRESHOLD),
        45
    );
    assert_eq!(word(&bytes, CURVE_BASE), 3);
    assert_eq!(word(&bytes, CURVE_BASE + 12), 5000);
    let linear = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture",
        "direct":true,"nativeRhythm":true,"linear":true,"linearEffects":true});
    let bytes = settings(&linear, &p, 0, 0).unwrap();
    assert_eq!(word(&bytes, TRIGGER), 0);
    assert_eq!(word(&bytes, TRIGGER_START), 279);
    assert_eq!(word(&bytes, TRIGGER_FREQUENCY), 100);
    assert_eq!(word(&bytes, CHANNEL_BASE + 4 * CHANNEL_STRIDE + GAIN), 15);
}

#[test]
fn malformed_requests_do_not_change_files_or_enable_adapter_input() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let previous = write(root, &d, "profile", defaults(&d)["profile"].clone())?;
    for invalid in [
        json!([]),
        json!(null),
        json!({"gripGain":2147483648_i64}),
        json!({"shoulder":"yes"}),
        json!({"audioResponse":"rhythm","rack":[]}),
        json!({"audioResponse":"rhythm","triggers":{"left":[]}}),
        json!({"audioResponse":"rhythm","channels":[null,[],null,null,null,null]}),
    ] {
        assert!(write(root, &d, "profile", invalid).is_err());
    }
    assert_eq!(read(root, &d, "profile")?, previous);
    assert!(backup(root, &d, "audio").is_err());
    assert!(write(root, &d, "dualsense", json!({"sticks":[]})).is_err());
    assert!(write(root, &d, "options", json!({"shortcut":{"padChord":-1}})).is_err());
    assert!(import(root, &d, json!([["bad", {}]])).is_err());
    assert!(import(root, &d, json!([{"name":"bad","settings":[]}])).is_err());
    assert!(read(root, &json!({"pid":"../1"}), "profile").is_err());
    let imported = import(
        root,
        &d,
        json!([{"name":"safe","settings":{"ADAPTERINPUT":true}}]),
    )?;
    assert_eq!(imported["presets"][0]["settings"]["adapterInput"], false);
    Ok(())
}

#[test]
fn invalid_points_are_ignored_without_losing_the_rest_of_a_channel() {
    for points in [
        json!([[0, 0], [0.004, 1], [1, 0]]),
        json!([[0, 0], [0.5, 2], [1, 0]]),
        json!([[0, 0], [0.5, 1]]),
        json!([[0, 0], null, [1, 0]]),
        json!([[0, 0], [0.5, 1, 1], [1, 0]]),
    ] {
        let p = normalize(
            &device(),
            json!({"channels":[{"curve":[30,40,50,60,70,80,90],"points":points},null,null,null,null,null]}),
        );
        assert!(p["channels"][0]["points"].is_null());
        assert_eq!(p["channels"][0]["curve"][3], 60);
    }
}

#[test]
fn invalid_legacy_types_are_quarantined_and_older_backups_can_be_read() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let mut d = device();
    d["pid"] = json!("5174");
    let raw = br#"{"GripGain":"bad"}"#;
    fs::write(root.join("5174.json"), raw)?;
    assert_eq!(read(root, &d, "profile")?, defaults(&d)["profile"]);
    assert!(!root.join("5174.json").exists());
    fs::write(root.join("profile.json.bak"), "\u{feff}{\"GripGain\":12}")?;
    assert_eq!(backup(root, &d, "audio")?["gripGain"], 12);
    Ok(())
}

#[test]
fn legacy_text_encodings_are_not_treated_as_corruption() -> Result<()> {
    let dir = Sandbox::new();
    let d = legacy_device();
    let root = &dir.0;
    let profile = r#"{"AudioResponse":"rhythm","GripGain":37}"#;
    let to_utf16 = |s: &str| {
        "\u{feff}"
            .encode_utf16()
            .chain(s.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    let raw = to_utf16(profile);
    let path = root.join("5173.json");
    fs::write(&path, &raw)?;
    assert_eq!(read(root, &d, "profile")?["gripGain"], 37);
    assert_eq!(fs::read(&path)?, raw);
    fs::write(
        root.join("BT-Haptics.ini"),
        to_utf16("Port=22345\r[Options]\r#Port=1"),
    )?;
    assert_eq!(port(root), 22345);
    write(root, &d, "profile", defaults(&d)["profile"].clone())?;
    assert_eq!(backup(root, &d, "audio")?["gripGain"], 37);
    let presets = "\u{feff}[{\"Name\":\"赛道🚗\",\"Settings\":{\"GripGain\":21}}]";
    for bytes in [
        presets
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
        presets
            .chars()
            .flat_map(|c| (c as u32).to_be_bytes())
            .collect(),
        presets
            .chars()
            .flat_map(|c| (c as u32).to_le_bytes())
            .collect(),
    ] {
        fs::write(Paths::new(root, &d, "presets")?.own, &bytes)?;
        let current = read(root, &d, "presets")?;
        assert_eq!(current[0]["name"], "赛道🚗");
        assert_eq!(current[0]["settings"]["gripGain"], 21);
    }
    Ok(())
}

#[test]
fn fields_for_another_record_are_ignored_in_legacy_files() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    let path = own_path(&dir.0, "profile");
    let raw=br#"{"AudioResponse":"rhythm","GripGain":46,"Right":true,"Settings":[],"Rack":{"enabled":true,"Left":0}}"#;
    fs::write(&path, raw)?;
    let profile = read(&dir.0, &d, "profile")?;
    assert_eq!(profile["gripGain"], 46);
    assert_eq!(profile["rack"]["enabled"], true);
    assert_eq!(fs::read(path)?, raw);
    let imported = import(
        &dir.0,
        &d,
        json!({"Version":1,"Triggers":true,"Presets":[{"Name":"Test","Left":0,"Settings":{"AudioResponse":"rhythm","GripGain":44,"Right":false}}]}),
    )?;
    assert_eq!(imported["presets"][0]["settings"]["gripGain"], 44);
    Ok(())
}

#[test]
fn preset_and_gain_keys_use_ordinal_case_without_letter_expansion() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    let pack = json!([
        {"name":"Straße","settings":{}},{"name":"STRASSE","settings":{}},
        {"name":"Écho","settings":{}},{"name":"éCHO","settings":{}}
    ]);
    let added = import(&dir.0, &d, pack)?;
    assert_eq!(added["imported"], 3);
    let options = write(
        &dir.0,
        &Value::Null,
        "options",
        json!({"playbackGains":{"game-process:Straße":0,"game-process:STRASSE":10}}),
    )?;
    assert_eq!(
        playback_gain(&options["playbackGains"], "game-process:straße"),
        0
    );
    assert_eq!(
        playback_gain(&options["playbackGains"], "game-process:strasse"),
        10
    );
    Ok(())
}

#[test]
fn long_directory_supports_initial_save_replacement_and_backup() -> Result<()> {
    let dir = Sandbox::new();
    let root = dir.0.join("a".repeat(130)).join("b".repeat(130));
    let d = device();
    let saved = write(
        &root,
        &d,
        "profile",
        json!({"AudioResponse":"rhythm","GripGain":41}),
    )?;
    write(&root, &d, "profile", defaults(&d)["profile"].clone())?;
    assert_eq!(backup(&root, &d, "audio")?, saved);
    Ok(())
}

#[test]
fn unchanged_curve_round_trips_without_invalidating_the_saved_version() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    let points: Vec<_> = (0..24)
        .map(|i| [i as f64 / 23., (23 - i) as f64 / 23.])
        .collect();
    let original = json!({"AudioResponse":"adaptive","Channels":[{"Gain":44,"Curve":[0,30,60,100,60,30,0],"Points":points},null,null,null,null,null]});
    let saved = write(&dir.0, &d, "profile", original)?;
    let reloaded = read(&dir.0, &d, "profile")?;
    assert_eq!(saved["channels"][0]["points"].as_array().unwrap().len(), 24);
    assert_eq!(
        saved["channels"][0]["points"],
        reloaded["channels"][0]["points"]
    );
    Ok(())
}

#[test]
fn older_oversized_preset_collections_can_be_reduced_without_renaming() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    let long = "大".repeat(41);
    let mut list: Vec<_> = (0..202)
        .map(|i| json!({"Name":format!("N{i}"),"Settings":{}}))
        .collect();
    list[0]["Name"] = json!(long);
    fs::write(own_path(&dir.0, "presets"), serde_json::to_vec(&list)?)?;
    assert!(write(&dir.0, &d, "presets", json!(list)).is_err());
    list.pop();
    let reduced = write(&dir.0, &d, "presets", json!(list))?;
    assert_eq!(reduced.as_array().unwrap().len(), 201);
    assert_eq!(reduced[0]["name"], long);
    list.pop();
    list[0]["Name"] = json!("改".repeat(41));
    assert!(write(&dir.0, &d, "presets", json!(list)).is_err());
    list[0]["Name"] = json!("改".repeat(40));
    assert_eq!(
        write(&dir.0, &d, "presets", json!(list))?
            .as_array()
            .unwrap()
            .len(),
        200
    );
    Ok(())
}

#[test]
fn compatible_transport_seeds_each_document_until_this_device_is_saved() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let mut d = device();
    d["id"] = json!("D".repeat(64));
    d["path"] = json!(r"\\?\hid#vid_20bc&pid_5173&mi_01#current");
    let mixed = json!({"AudioResponse":"adaptive","Rack":{"Enabled":true,"Mixer":{"Duck":55,"Recovery":511,"Knee":55,"Fatigue":65},"Nodes":[{"Gain":85}]}});
    fs::write(root.join("5174.json"), serde_json::to_vec(&mixed)?)?;
    fs::write(
        root.join("5174.presets.json"),
        br#"[{"Name":"old","Settings":{"GripGain":33}}]"#,
    )?;
    fs::write(
        root.join("5174.dualsense.json"),
        br#"{"Gains":[22,32,160,150]}"#,
    )?;
    fs::write(root.join("profile.json"), br#"{"GripGain":99}"#)?;
    let loaded = read(root, &d, "profile")?;
    assert_eq!(loaded["audioResponse"], "adaptive");
    assert_eq!(loaded["rack"]["mixer"]["recovery"], 511);
    assert_eq!(read(root, &d, "presets")?[0]["settings"]["gripGain"], 33);
    assert_eq!(read(root, &d, "dualsense")?["gains"][2], 160);
    write(root, &d, "profile", loaded.clone())?;
    write(root, &d, "profile", defaults(&d)["profile"].clone())?;
    assert_eq!(backup(root, &d, "audio")?, loaded);
    assert_eq!(backup(root, &d, "audio")?["rack"]["nodes"][0]["gain"], 85);
    assert_eq!(read(root, &d, "profile")?, defaults(&d)["profile"]);
    assert_eq!(
        fs::read(root.join("5174.json"))?,
        serde_json::to_vec(&mixed)?
    );
    Ok(())
}

#[test]
fn native_linear_and_grip_only_defaults_match_their_capabilities() -> Result<()> {
    let dir = Sandbox::new();
    for (native, direct) in [(true, true), (false, true), (false, false)] {
        let device = json!({"pid":"5194","id":TEST_ID,"path":r"\\?\hid#vid_20bc&pid_5194&mi_02#fixture",
            "shoulders":false,"nativeRhythm":native,"direct":direct,"linear":true});
        let defaults = defaults(&device);
        let p = &defaults["profile"];
        assert_eq!(read(&dir.0, &device, "profile")?, *p);
        assert_eq!(read(&dir.0, &device, "dualsense")?, defaults["dualSense"]);
        assert_eq!(p["shoulder"], false);
        assert_eq!(p["grip"], true);
        assert_eq!(p["audioGrip"], true);
        assert_eq!(p["trigger"], native);
        assert_eq!(p["adaptiveTriggers"], native);
        assert_eq!(
            p["audioResponse"],
            if native { "rhythm" } else { "continuous" }
        );
        assert_eq!(p["gripGain"], if native { 52 } else { 50 });
        validate(p)?;
    }
    Ok(())
}

#[test]
fn audio_binding_considers_each_trigger_after_overrides() {
    let d = device();
    let mut p = json!({"AudioResponse":"adaptive","Trigger":true,"TriggerPress":true,
        "Kick":48,"Triggers":{"Left":{"Strength":0,"Base":0},"Right":{"Strength":15,"Base":0}}});
    // A legacy trigger switch is ignored until adaptive triggers are enabled.
    assert_eq!(audio_flags(&d, &p).unwrap(), (false, false, false));
    p["AdaptiveTriggers"] = json!(true);
    assert!(audio_flags(&d, &p).unwrap().0);
    p["Triggers"]["Right"]["Strength"] = json!(0);
    assert!(!audio_flags(&d, &p).unwrap().0);
    p["Triggers"]["Left"]["FollowShared"] = json!(true);
    assert!(audio_flags(&d, &p).unwrap().0);
    p["Kick"] = json!(0);
    p["AdaptiveResistance"] = json!(true);
    assert!(audio_flags(&d, &p).unwrap().0);
    p["AudioResponse"] = json!("rhythm");
    assert_eq!(audio_flags(&d, &p).unwrap(), (false, false, false));
    p["BlendEnabled"] = json!(true);
    assert_eq!(audio_flags(&d, &p).unwrap(), (true, true, false));
    p["AudioResponse"] = json!("forza");
    assert_eq!(audio_flags(&d, &p).unwrap(), (false, false, false));
    p["Triggers"]["Left"]["Strength"] = json!(16);
    p["Triggers"]["Left"]["FollowShared"] = json!(false);
    assert_eq!(audio_flags(&d, &p).unwrap(), (true, false, false));
    p["TriggerPress"] = json!(false);
    assert_eq!(audio_flags(&d, &p).unwrap(), (false, false, false));
}

#[test]
fn audio_binding_uses_real_controls_and_effective_dialogue() {
    let d = device();
    let mut p = json!({"grip":true,"audioGrip":true,"dialogue":true,"blendEnabled":true});
    assert_eq!(audio_flags(&d, &p).unwrap(), (true, false, true));
    p["dialogueStrength"] = json!(0);
    assert_eq!(audio_flags(&d, &p).unwrap(), (true, false, false));
    p["audioResponse"] = json!("rhythm");
    assert_eq!(audio_flags(&d, &p).unwrap(), (false, true, false));
    p["shoulderPress"] = json!(true);
    assert_eq!(audio_flags(&d, &p).unwrap(), (true, true, false));
    let linear = json!({"pid":"5191","path":r"\\?\hid#vid_20bc&pid_5191&mi_02#fixture",
        "direct":true,"linear":true,"nativeRhythm":true,"shoulders":false});
    assert_eq!(audio_flags(&linear, &p).unwrap(), (false, true, false));
    p["trigger"] = json!(true);
    p["triggerPress"] = json!(true);
    assert!(audio_flags(&linear, &p).unwrap().0);
    p["audioGrip"] = json!(false);
    assert!(!audio_flags(&linear, &p).unwrap().0);
}

#[test]
fn grip_compatible_keeps_restore_switches_and_clears_conflicts() -> Result<()> {
    let d = device();
    let original = json!({"audioResponse":"rhythm","shoulder":true,"shoulderPress":true,
        "trigger":true,"triggerPress":true,"adaptiveTriggers":true,"grip":true,"audioGrip":false,
        "blendEnabled":true,"gamePreset":"wukong","dialogue":true,"dialogueStrength":30,
        "bgm":true,"gripBgm":true});
    let next = grip_compatible(&d, &original)?;
    assert_eq!(next["audioResponse"], "continuous");
    assert_eq!(next["shoulder"], false);
    assert_eq!(next["shoulderPress"], false);
    assert_eq!(next["trigger"], false);
    assert_eq!(next["triggerPress"], false);
    assert_eq!(next["adaptiveTriggers"], false);
    assert_eq!(next["adaptiveResistance"], false);
    assert_eq!(next["grip"], true);
    assert_eq!(next["audioGrip"], true);
    assert_eq!(next["blendEnabled"], false);
    assert!(next["gamePreset"].is_null());
    assert_eq!(next["dialogue"], false);
    assert_eq!(next["dialogueStrength"], 0);
    assert_eq!(next["bgm"], false);
    assert_eq!(next["gripBgm"], false);
    assert_eq!(
        next["previousChannels"],
        json!({"shoulder":true,"grip":true,"audioGrip":false,"trigger":true,"triggerPress":true})
    );
    validate(&next)?;
    // Restoring the saved switches reproduces the previous native/press selection.
    let mut restored = next.clone();
    restored["audioResponse"] = json!("rhythm");
    for key in ["shoulder", "grip", "audioGrip", "trigger", "triggerPress"] {
        restored[key] = next["previousChannels"][key].clone();
    }
    let restored = normalize(&d, restored);
    assert_eq!(restored["shoulder"], true);
    assert_eq!(restored["trigger"], true);
    assert_eq!(restored["audioGrip"], false);
    validate(&restored)?;
    // Applying it again on an already grip-only profile is idempotent.
    let again = grip_compatible(&d, &next)?;
    assert_eq!(again["audioResponse"], "continuous");
    assert_eq!(again["grip"], true);
    Ok(())
}

#[test]
fn grip_compatible_switch_creates_full_recovery_point() -> Result<()> {
    // Empty directory: defaults stay recoverable after the first switch.
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let defaults = defaults(&d)["profile"].clone();
    let next = grip_compatible(&d, &defaults)?;
    let saved = write_grip_compatible(root, &d, &defaults, next)?;
    assert_eq!(saved["audioResponse"], "continuous");
    assert_eq!(backup(root, &d, "audio")?, defaults);
    // Repeating the switch is idempotent and keeps the same recovery point.
    let again = grip_compatible(&d, &saved)?;
    assert_eq!(again, saved);
    let saved2 = write_grip_compatible(root, &d, &saved, again)?;
    assert_eq!(saved2, saved);
    assert_eq!(backup(root, &d, "audio")?, defaults);

    // A saved preset profile keeps every field recoverable, not only switches.
    let dir = Sandbox::new();
    let root = &dir.0;
    let original = json!({"audioResponse":"adaptive","adaptiveTriggers":true,"adaptiveResistance":true,
        "shoulder":true,"shoulderPress":true,"trigger":true,"triggerPress":true,"grip":true,"audioGrip":false,
        "blendEnabled":true,"adaptiveShare":35,"gamePreset":"wukong",
        "channels":[null,null,{"gain":40,"sensitivity":120,"threshold":9},null,null,null],
        "triggers":{"left":{"strength":15,"base":8,"followShared":true}}});
    let stored = write(root, &d, "profile", original)?;
    let next = grip_compatible(&d, &stored)?;
    let saved = write_grip_compatible(root, &d, &stored, next)?;
    assert_eq!(saved["audioResponse"], "continuous");
    let recovered = backup(root, &d, "audio")?;
    assert_eq!(recovered["gamePreset"], "wukong");
    assert_eq!(recovered["blendEnabled"], true);
    assert_eq!(recovered["adaptiveShare"], 35);
    assert_eq!(recovered["shoulderPress"], true);
    assert_eq!(recovered["channels"][2]["sensitivity"], 120);
    assert_eq!(recovered["triggers"]["left"]["strength"], 15);

    // Inherited sibling configuration (this device has no own file yet).
    let dir = Sandbox::new();
    let root = &dir.0;
    let mut d = device();
    d["id"] = json!("D".repeat(64));
    d["path"] = json!(r"\\?\hid#vid_20bc&pid_5173&mi_01#current");
    fs::write(
        root.join("5174.json"),
        br#"{"AudioResponse":"rhythm","GripGain":44,"GripBgm":true}"#,
    )?;
    let inherited = read(root, &d, "profile")?;
    assert_eq!(inherited["gripGain"], 44);
    let next = grip_compatible(&d, &inherited)?;
    let _ = write_grip_compatible(root, &d, &inherited, next)?;
    assert_eq!(backup(root, &d, "audio")?["gripGain"], 44);

    // Disk failure leaves both the main file and the old recovery point intact.
    let dir = Sandbox::new();
    let root = &dir.0;
    let mut d = device();
    d["pid"] = json!("5194");
    d["path"] = json!(r"\\?\hid#vid_20bc&pid_5194&mi_02#fixture");
    let first = write(
        root,
        &d,
        "profile",
        json!({"audioResponse":"rhythm","gripGain":21}),
    )?;
    let _second = write(
        root,
        &d,
        "profile",
        json!({"audioResponse":"rhythm","gripGain":22}),
    )?;
    assert_eq!(first["gripGain"], 21);
    let current = read(root, &d, "profile")?;
    assert_eq!(current["gripGain"], 22);
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(Paths::new(root, &d, "profile")?.own)?;
    let next = grip_compatible(&d, &current)?;
    assert!(write_grip_compatible(root, &d, &current, next).is_err());
    drop(locked);
    assert_eq!(read(root, &d, "profile")?["gripGain"], 22);
    assert_eq!(backup(root, &d, "audio")?["gripGain"], 21);
    Ok(())
}

#[test]
fn grip_switch_failure_preserves_existing_recovery_point() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let d = device();
    let current = read(root, &d, "profile")?;
    let next = grip_compatible(&d, &current)?;
    let paths = store::Paths::new(root, &d, "profile")?;
    let mut old = current.clone();
    old["gripGain"] = json!(13);
    fs::write(paths.own_backup(), serde_json::to_vec(&old)?)?;
    // Occupy the main file path with a directory so the final write fails.
    fs::create_dir(&paths.own)?;
    assert!(write_grip_compatible(root, &d, &current, next.clone()).is_err());
    let after: Value = serde_json::from_slice(&fs::read(paths.own_backup())?)?;
    assert_eq!(after["gripGain"], 13);
    fs::remove_dir(&paths.own)?;
    let saved = write_grip_compatible(root, &d, &current, next)?;
    assert_eq!(saved["audioResponse"], "continuous");
    assert_eq!(backup(root, &d, "audio")?["gripGain"], current["gripGain"]);
    Ok(())
}

#[test]
fn grip_only_retains_audio_preferences_and_non_direct_put_matches_get() -> Result<()> {
    let root = Sandbox::new();
    let mut d = device();
    let p = json!({"audioResponse":"continuous","grip":true,"audioGrip":true,"trigger":false,
        "triggerPress":true,"shoulder":false,"dialogueStrength":35,"bgm":true});
    assert_eq!(grip_compatible(&d, &p)?, p);
    let mut bad = p.clone();
    bad["trigger"] = json!(true);
    assert_eq!(error_status(&validate(&bad).unwrap_err()), Some(400));
    d["direct"] = json!(false);
    let saved = write(
        &root.0,
        &d,
        "profile",
        json!({"audioResponse":"adaptive","trigger":true}),
    )?;
    assert_eq!(saved, read(&root.0, &d, "profile")?);
    Ok(())
}

#[test]
fn malformed_audio_never_becomes_a_silent_frame_and_pid_case_preserves_identity() -> Result<()> {
    let bad = json!({"trigger":"false"});
    assert!(settings(&device(), &bad, 0, 0).is_err());
    assert!(audio_flags(&device(), &bad).is_err());
    let id = "a".repeat(64);
    let d = json!({"pid":"516d","path":r"\\?\hid#vid_20bc&pid_516d&mi_02#test","id":id});
    let paths = Paths::new(Path::new("fixtures"), &d, "profile")?;
    assert_eq!(
        paths.own,
        Path::new("fixtures").join(format!("516D-{id}.json"))
    );
    Ok(())
}

#[test]
fn source_mode_legacy_golden_and_default_are_custom() -> Result<()> {
    let d = device();
    let legacy: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/haptics-legacy-profile.json"
    ))?;
    let normalized = normalize(&d, legacy.clone());
    assert_eq!(normalized["sourceMode"], "custom");
    for (key, value) in legacy.as_object().unwrap() {
        assert_eq!(&normalized[key], value, "legacy field changed: {key}");
    }
    let mut explicit = legacy.clone();
    explicit["sourceMode"] = json!("custom");
    assert_eq!(
        settings(&d, &legacy, 11, -3)?,
        settings(&d, &explicit, 11, -3)?,
        "the new field must not change the legacy wire"
    );
    let fresh = defaults(&d)["profile"].clone();
    assert_eq!(fresh["sourceMode"], "custom");
    let legacy_default: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/haptics-legacy-default.json"
    ))?;
    let normalized_default = normalize(&d, legacy_default.clone());
    assert_eq!(normalized_default["sourceMode"], "custom");
    for (key, value) in legacy_default.as_object().unwrap() {
        assert_eq!(
            &normalized_default[key], value,
            "legacy default field changed: {key}"
        );
        assert_eq!(&fresh[key], value, "factory default field changed: {key}");
    }
    assert_eq!(fresh["audioResponse"], "rhythm");
    assert_eq!(fresh["voiceFilter"], "balanced");
    assert_eq!(fresh["gripGain"], 52);
    assert_eq!(fresh["trigger"], true);
    assert_eq!(
        normalize(&d, json!({"sourceMode": "unknown"}))["sourceMode"],
        "custom"
    );
    assert_eq!(
        normalize(&d, json!({"sourceMode": null}))["sourceMode"],
        "custom"
    );
    let deep = normalize(
        &d,
        json!({"SourceMode": "deep", "audioResponse": "rhythm", "grip": true, "audioGrip": true}),
    );
    assert_eq!(deep["sourceMode"], "deep");
    validate(&deep)?;
    Ok(())
}

#[test]
fn source_mode_round_trips_per_device_and_rotates_the_backup() -> Result<()> {
    let dir = Sandbox::new();
    let root = &dir.0;
    let mut first = device();
    first["id"] = json!("A".repeat(64));
    first["path"] = json!(r"\\?\hid#vid_20bc&pid_5173&mi_01#first");
    let mut second = first.clone();
    second["id"] = json!("B".repeat(64));
    second["path"] = json!(r"\\?\hid#vid_20bc&pid_5173&mi_01#second");
    let deep = json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,
        "audioGrip":true,"trigger":true});
    let pure = json!({"sourceMode":"pure","audioResponse":"continuous","grip":true,
        "audioGrip":true,"shoulder":false});
    let first_saved = write(root, &first, "profile", deep)?;
    write(root, &second, "profile", pure)?;
    assert_eq!(read(root, &first, "profile")?, first_saved);
    assert_eq!(read(root, &second, "profile")?["sourceMode"], "pure");
    write(
        root,
        &first,
        "profile",
        json!({"sourceMode":"pure","audioResponse":"rhythm","grip":true,"audioGrip":true}),
    )?;
    assert_eq!(backup(root, &first, "audio")?["sourceMode"], "deep");
    assert_eq!(read(root, &first, "profile")?["sourceMode"], "pure");
    assert_eq!(read(root, &second, "profile")?["sourceMode"], "pure");
    Ok(())
}

#[test]
fn source_mode_validation_guards_deep_full_and_pure() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    for (name, profile) in [
        (
            "deep continuous",
            json!({"sourceMode":"deep","audioResponse":"continuous","grip":true,"audioGrip":true}),
        ),
        (
            "deep silent",
            json!({"sourceMode":"deep","audioResponse":"rhythm","grip":false,"shoulder":false,
                "trigger":false,"adaptiveTriggers":false,"audioGrip":true}),
        ),
        (
            "deep native grip",
            json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,"audioGrip":false,
                "shoulder":true,"trigger":false}),
        ),
        (
            "full audio grip",
            json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,"audioGrip":true,
                "shoulder":true}),
        ),
        (
            "full no accent",
            json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,"audioGrip":false,
                "shoulder":false,"trigger":false,"adaptiveTriggers":false}),
        ),
        (
            "full no grip",
            json!({"sourceMode":"full","audioResponse":"rhythm","grip":false,"audioGrip":false,
                "shoulder":true,"trigger":false}),
        ),
    ] {
        assert!(write(&dir.0, &d, "profile", profile).is_err(), "{name}");
    }
    let full = json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,
        "audioGrip":false,"shoulder":false,"trigger":true});
    let saved = write(&dir.0, &d, "profile", full.clone())?;
    assert_eq!(saved["sourceMode"], "full");
    let bytes = settings(&d, &saved, 0, 0)?;
    assert_eq!(word(&bytes, GRIP), 0);
    assert_eq!(word(&bytes, SHOULDER), 0);
    assert_eq!(word(&bytes, TRIGGER), 1);
    let deep = json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,
        "audioGrip":true,"trigger":true});
    let bytes = settings(&d, &deep, 0, 0)?;
    assert_eq!(word(&bytes, GRIP), 1);
    assert_eq!(word(&bytes, TRIGGER), 1);

    let s6 = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","forceTriggers":true,"nativeRhythm":true,"input":true,"direct":true,
        "shoulders":true,
        "dsBridge":{"version":1,"policy":"S6","eligible":true,"reason":null,
            "shoulders":true,"triggerKind":"force"}});
    assert!(start_guard(&s6, &full).is_ok());
    let f4 = json!({"pid":"515f","path":r"\\?\hid#vid_20bc&pid_515f&mi_02#fixture","forceTriggers":true,"nativeRhythm":true,"input":true,"direct":true,
        "shoulders":false,
        "dsBridge":{"version":1,"policy":"F4","eligible":true,"reason":null,
            "shoulders":false,"triggerKind":"force"}});
    assert!(start_guard(&f4, &full).is_ok());
    let shoulder_only = json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,
        "audioGrip":false,"shoulder":true,"trigger":false});
    assert!(
        start_guard(&f4, &shoulder_only)
            .unwrap_err()
            .to_string()
            .contains("不会自动开启")
    );
    let deep_shoulder_only = json!({"sourceMode":"deep","audioResponse":"rhythm",
        "grip":false,"audioGrip":true,"shoulder":true,"trigger":false});
    assert!(
        start_guard(&f4, &deep_shoulder_only)
            .unwrap_err()
            .to_string()
            .contains("不会自动开启")
    );
    let r4 = json!({"pid":"5191","path":r"\\?\hid#vid_20bc&pid_5191&mi_02#fixture","forceTriggers":false,"nativeRhythm":true,"input":true,
        "linear":true,"dsBridge":{"policy":"R4"}});
    assert!(
        start_guard(&r4, &full)
            .unwrap_err()
            .to_string()
            .contains("R4")
    );
    let g4 = json!({"pid":"5126","path":r"\\?\hid#vid_20bc&pid_5126&mi_02#fixture","forceTriggers":false,"nativeRhythm":true,"input":true,
        "linear":true,"dsBridge":{"policy":"G4"}});
    assert!(
        start_guard(&g4, &full)
            .unwrap_err()
            .to_string()
            .contains("G4")
    );
    let linear = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","forceTriggers":true,"nativeRhythm":true,"input":true,"direct":true,
        "shoulders":true,"linear":true,
        "dsBridge":{"version":1,"policy":"S6","eligible":true,"reason":null,
            "shoulders":true,"triggerKind":"force"}});
    assert!(
        start_guard(&linear, &full)
            .unwrap_err()
            .to_string()
            .contains("shared linear")
    );
    let mut shared = s6.clone();
    shared["sharedTriggers"] = json!(true);
    assert!(
        start_guard(&shared, &full)
            .unwrap_err()
            .to_string()
            .contains("共用扳机")
    );
    let mut unknown_policy = s6.clone();
    unknown_policy["dsBridge"]["policy"] = Value::Null;
    assert!(
        start_guard(&unknown_policy, &full)
            .unwrap_err()
            .to_string()
            .contains("policy")
    );
    let mut missing_bridge = s6.clone();
    missing_bridge
        .as_object_mut()
        .expect("S6 fixture is an object")
        .remove("dsBridge");
    assert!(
        start_guard(&missing_bridge, &full)
            .unwrap_err()
            .to_string()
            .contains("policy")
    );
    let mut unknown_version = s6.clone();
    unknown_version["dsBridge"]["version"] = json!(2);
    assert!(
        start_guard(&unknown_version, &full)
            .unwrap_err()
            .to_string()
            .contains("版本")
    );
    let mut unverified = s6.clone();
    unverified["dsBridge"]["eligible"] = json!(false);
    assert!(
        start_guard(&unverified, &full)
            .unwrap_err()
            .to_string()
            .contains("唯一在线")
    );
    let mut conflict = s6.clone();
    conflict["shoulders"] = json!(false);
    assert!(
        start_guard(&conflict, &full)
            .unwrap_err()
            .to_string()
            .contains("冲突")
    );
    let mut no_force = s6.clone();
    no_force["forceTriggers"] = json!(false);
    assert!(
        start_guard(&no_force, &full)
            .unwrap_err()
            .to_string()
            .contains("forceTriggers")
    );
    let mut no_direct = s6.clone();
    no_direct["direct"] = json!(false);
    assert!(
        start_guard(&no_direct, &full)
            .unwrap_err()
            .to_string()
            .contains("独立直通")
    );
    let mut no_native = s6.clone();
    no_native["nativeRhythm"] = json!(false);
    assert!(
        start_guard(&no_native, &full)
            .unwrap_err()
            .to_string()
            .contains("原生音频")
    );
    let no_input = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","forceTriggers":true,"nativeRhythm":true,"input":false,
        "direct":true,"shoulders":true,
        "dsBridge":{"version":1,"policy":"S6","eligible":true,"reason":null,
            "shoulders":true,"triggerKind":"force"}});
    assert!(
        start_guard(&no_input, &full)
            .unwrap_err()
            .to_string()
            .contains("XInput")
    );
    let pure = json!({"sourceMode":"pure","audioResponse":"rhythm","grip":true,"audioGrip":true});
    assert!(
        start_guard(&s6, &pure)
            .unwrap_err()
            .to_string()
            .contains("纯净模式")
    );
    let non_native = json!({"pid":"5191","path":r"\\?\hid#vid_20bc&pid_5191&mi_02#fixture","forceTriggers":false,"nativeRhythm":false,"input":true});
    assert!(
        start_guard(&non_native, &deep)
            .unwrap_err()
            .to_string()
            .contains("深感模式")
    );
    Ok(())
}

#[test]
fn explicit_source_modes_reject_external_adapter_everywhere() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    let s6 = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","forceTriggers":true,"nativeRhythm":true,"input":true,"direct":true,
        "shoulders":true,
        "dsBridge":{"version":1,"policy":"S6","eligible":true,"reason":null,
            "shoulders":true,"triggerKind":"force"}});
    let profiles = [
        (
            "deep",
            json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,"audioGrip":true,
                "shoulder":false,"trigger":false,"adapterInput":true}),
        ),
        (
            "full",
            json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,"audioGrip":false,
                "shoulder":false,"trigger":true,"adapterInput":true}),
        ),
        (
            "pure",
            json!({"sourceMode":"pure","audioResponse":"continuous","grip":true,"audioGrip":true,
                "shoulder":false,"trigger":false,"adapterInput":true}),
        ),
    ];
    for (name, profile) in &profiles {
        let error = validate(profile).unwrap_err().to_string();
        assert!(error.contains("适配器"), "{name}: {error}");
        let error = start_guard(&s6, profile).unwrap_err().to_string();
        assert!(error.contains("适配器"), "{name}: {error}");
        let error = settings(&d, profile, 0, 0).unwrap_err().to_string();
        assert!(error.contains("适配器"), "{name}: {error}");
        assert!(
            write(&dir.0, &d, "profile", profile.clone()).is_err(),
            "{name}"
        );
    }
    // Legacy custom profiles keep the loopback adapter and its wire bit.
    let custom = json!({"sourceMode":"custom","audioResponse":"rhythm","grip":true,
        "audioGrip":true,"shoulder":false,"trigger":true,"adapterInput":true});
    validate(&custom)?;
    start_guard(&s6, &custom)?;
    let bytes = settings(&d, &custom, 0, 0)?;
    assert_eq!((word(&bytes, SOUND_FLAGS) >> 9) & 1, 1);
    let off = json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,
        "audioGrip":true,"trigger":false,"adapterInput":false});
    validate(&off)?;
    let bytes = settings(&d, &off, 0, 0)?;
    assert_eq!((word(&bytes, SOUND_FLAGS) >> 9) & 1, 0);
    Ok(())
}

#[test]
fn migrated_continuous_dialogue_bgm_profiles_save_as_deep_and_full() -> Result<()> {
    let dir = Sandbox::new();
    let d = device();
    let old = json!({
        "audioResponse":"continuous","grip":true,"audioGrip":true,"shoulder":false,"trigger":false,
        "dialogueStrength":60,"dialogue":true,"bgm":true,"gripBgm":true,"shoulderBgm":true,
        "gripGain":37,"shoulderGain":23,"gripThreshold":7,"shoulderThreshold":11,
        "triggerThreshold":41,
        "previousChannels":{"shoulder":true,"grip":true,"audioGrip":true,"trigger":true,
            "triggerPress":true}
    });
    let saved_old = write(&dir.0, &d, "profile", old)?;
    assert_eq!(saved_old["dialogueStrength"], 60);
    assert_eq!(saved_old["bgm"], true);
    let cleared = json!({
        "audioResponse":"rhythm","dialogueStrength":0,"dialogue":false,"bgm":false,
        "gripBgm":false,"shoulderBgm":false,"previousChannels":null,
        "gripGain":37,"shoulderGain":23,"gripThreshold":7,"shoulderThreshold":11,
        "triggerThreshold":41
    });
    let mut deep = cleared.clone();
    deep["sourceMode"] = json!("deep");
    deep["grip"] = json!(true);
    deep["audioGrip"] = json!(true);
    deep["mixGrip"] = json!(false);
    deep["shoulder"] = json!(false);
    deep["trigger"] = json!(true);
    deep["triggerPress"] = json!(true);
    let saved_deep = write(&dir.0, &d, "profile", deep)?;
    assert_eq!(saved_deep["sourceMode"], "deep");
    assert_eq!(saved_deep["dialogueStrength"], 0);
    assert_eq!(saved_deep["bgm"], false);
    assert_eq!(saved_deep["gripGain"], 37);
    assert_eq!(saved_deep["triggerThreshold"], 41);
    assert!(saved_deep["previousChannels"].is_null());

    let mut full = cleared;
    full["sourceMode"] = json!("full");
    full["grip"] = json!(true);
    full["audioGrip"] = json!(false);
    full["mixGrip"] = json!(true);
    full["shoulder"] = json!(false);
    full["trigger"] = json!(true);
    full["triggerPress"] = json!(true);
    let saved_full = write(&dir.0, &d, "profile", full)?;
    assert_eq!(saved_full["sourceMode"], "full");
    assert_eq!(saved_full["dialogueStrength"], 0);
    assert_eq!(saved_full["bgm"], false);
    assert_eq!(saved_full["gripGain"], 37);
    assert_eq!(saved_full["shoulderGain"], 23);
    assert_eq!(saved_full["triggerThreshold"], 41);
    assert!(saved_full["previousChannels"].is_null());
    Ok(())
}

#[test]
fn full_source_guard_rejects_unverified_capabilities_without_storage() {
    let full = json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,
        "audioGrip":false,"shoulder":false,"trigger":true});
    let s6 = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","forceTriggers":true,"nativeRhythm":true,"input":true,
        "direct":true,"shoulders":true,
        "dsBridge":{"version":1,"policy":"S6","eligible":true,"reason":null,
            "shoulders":true,"triggerKind":"force"}});
    let f4 = json!({"pid":"515f","path":r"\\?\hid#vid_20bc&pid_515f&mi_02#fixture","forceTriggers":true,"nativeRhythm":true,"input":true,
        "direct":true,"shoulders":false,
        "dsBridge":{"version":1,"policy":"F4","eligible":true,"reason":null,
            "shoulders":false,"triggerKind":"force"}});
    assert!(start_guard(&s6, &full).is_ok());
    assert!(start_guard(&f4, &full).is_ok());
    let check = |name: &str, device: Value, expected: &str| {
        let error = start_guard(&device, &full)
            .expect_err("unverified full device must be rejected")
            .to_string();
        assert!(error.contains(expected), "{name}: {error}");
    };
    let mut device = s6.clone();
    device["dsBridge"]["policy"] = Value::Null;
    check("unknown policy", device, "policy");
    let mut device = s6.clone();
    device
        .as_object_mut()
        .expect("S6 fixture is an object")
        .remove("dsBridge");
    check("missing bridge", device, "policy");
    let mut device = s6.clone();
    device["dsBridge"]["version"] = json!(2);
    check("unknown version", device, "版本");
    let mut device = s6.clone();
    device["dsBridge"]["eligible"] = json!(false);
    check("unverified target", device, "唯一在线");
    let mut device = s6.clone();
    device["linear"] = json!(true);
    check("linear under S6", device, "shared linear");
    let mut device = s6.clone();
    device["sharedTriggers"] = json!(true);
    check("shared triggers", device, "共用扳机");
    let mut device = s6.clone();
    device["shoulders"] = json!(false);
    check("shoulder conflict", device, "冲突");
    let mut device = s6.clone();
    device["dsBridge"]["shoulders"] = json!(false);
    check("bridge shoulder conflict", device, "冲突");
    let mut device = s6.clone();
    device["dsBridge"]["triggerKind"] = json!("shared");
    check("bridge trigger kind conflict", device, "冲突");
    let mut device = s6.clone();
    device["dsBridge"]["reason"] = json!("another target is active");
    check("bridge reason must be empty", device, "唯一在线");
    let mut device = s6.clone();
    device["dsBridge"]
        .as_object_mut()
        .expect("bridge fixture is an object")
        .remove("reason");
    check("bridge reason must be present", device, "唯一在线");
    let mut device = s6.clone();
    device["dsBridge"]["policy"] = json!("X6");
    check("unrecognized policy", device, "policy");
    let mut device = s6.clone();
    device["forceTriggers"] = json!(false);
    check("missing force", device, "forceTriggers");
    let mut device = s6.clone();
    device["direct"] = json!(false);
    check("missing direct", device, "独立直通");
    let mut device = s6.clone();
    device["nativeRhythm"] = json!(false);
    check("missing native", device, "原生音频");
    let mut device = s6.clone();
    device["input"] = json!(false);
    check("missing input", device, "XInput");
    check(
        "R4",
        json!({"pid":"5191","path":r"\\?\hid#vid_20bc&pid_5191&mi_02#fixture","forceTriggers":false,"nativeRhythm":true,"input":true,
            "linear":true,"dsBridge":{"policy":"R4"}}),
        "R4",
    );
    check(
        "G4",
        json!({"pid":"5126","path":r"\\?\hid#vid_20bc&pid_5126&mi_02#fixture","forceTriggers":false,"nativeRhythm":true,"input":true,
            "linear":true,"dsBridge":{"policy":"G4"}}),
        "G4",
    );
}

#[test]
fn grip_compatible_resets_audio_source_modes_but_never_leaves_pure() -> Result<()> {
    let d = device();
    let full = json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,"audioGrip":false,
        "shoulder":true,"trigger":true});
    let next = grip_compatible(&d, &full)?;
    assert_eq!(next["sourceMode"], "custom");
    validate(&next)?;
    let pure = json!({"sourceMode":"pure","audioResponse":"continuous","grip":true,
        "audioGrip":true,"shoulder":false});
    let error = grip_compatible(&d, &pure).unwrap_err();
    assert!(error.to_string().contains("纯净模式"));
    assert_eq!(pure["sourceMode"], "pure");
    Ok(())
}

#[test]
fn flydigi_apex5_deep_is_continuous_grip_only_and_full_native_are_rejected() -> Result<()> {
    let id = "A".repeat(64);
    let d = flydigi_device(&id);
    let defaults = super::defaults(&d)["profile"].clone();
    assert_eq!(defaults["grip"], true);
    assert_eq!(defaults["audioGrip"], true);
    assert_eq!(defaults["audioResponse"], "continuous");
    assert_eq!(defaults["shoulder"], false);
    assert_eq!(defaults["trigger"], false);
    assert_eq!(defaults["gripContinuous"], true);
    assert_eq!(defaults["sourceMode"], "custom");

    let deep = json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,"audioGrip":true,
        "shoulder":true,"trigger":true,"adaptiveTriggers":true,"adapterInput":false});
    let normalized = normalize(&d, deep);
    assert_eq!(normalized["audioResponse"], "continuous");
    assert_eq!(normalized["shoulder"], false);
    assert_eq!(normalized["trigger"], false);
    assert_eq!(normalized["adaptiveTriggers"], false);
    validate(&normalized)?;
    assert!(
        start_guard(&d, &normalized)
            .unwrap_err()
            .to_string()
            .contains("直接 HID")
    );
    let bytes = settings(&d, &normalized, 0, 0)?;
    assert_eq!(word(&bytes, GRIP), 1);
    assert_eq!(word(&bytes, SHOULDER), 0);
    assert_eq!(word(&bytes, TRIGGER), 0);
    // A closed grip output is never switched on by normalization or start.
    let closed = json!({"sourceMode":"deep","audioResponse":"continuous","grip":false,
        "audioGrip":false,"shoulder":false,"trigger":false,"adapterInput":false});
    let normalized_closed = normalize(&d, closed.clone());
    assert_eq!(normalized_closed["grip"], false);
    assert_eq!(normalized_closed["audioGrip"], false);
    assert!(validate(&normalized_closed).is_err());
    assert!(start_guard(&d, &closed).is_err());
    // Custom/pure may save with the grip closed, but start still requires an
    // explicitly enabled output route; adapter input is never accepted.
    let custom_closed = json!({"sourceMode":"custom","audioResponse":"continuous","grip":false,
        "audioGrip":false,"shoulder":false,"trigger":false,"gripContinuous":true});
    validate(&custom_closed)?;
    let adapter = json!({"sourceMode":"custom","audioResponse":"continuous","grip":true,
        "audioGrip":true,"shoulder":false,"trigger":false,"gripContinuous":true,
        "adapterInput":true});
    assert!(
        validate(&adapter)
            .unwrap_err()
            .to_string()
            .contains("适配器")
    );

    // Raw deep profiles cannot smuggle rhythm/adaptive onto the grip provider.
    let raw = json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,"audioGrip":true,
        "gripContinuous":true,"shoulder":false,"trigger":false,"adapterInput":false});
    assert!(
        validate(&raw)
            .unwrap_err()
            .to_string()
            .contains("连续握把音频")
    );
    // Full and native/full-sense routes remain unsupported.
    let full = json!({"sourceMode":"full","audioResponse":"continuous","grip":true,
        "audioGrip":true,"gripContinuous":true,"shoulder":false,"trigger":false});
    assert!(validate(&full).unwrap_err().to_string().contains("全感"));
    assert!(start_guard(&d, &full).is_err());
    let rhythm = json!({"audioResponse":"rhythm","grip":true,"audioGrip":true,
        "gripContinuous":true,"shoulder":false,"trigger":false});
    assert!(validate(&rhythm).is_err());
    // Pure is allowed and still starts no worker at the guard layer.
    let pure = json!({"sourceMode":"pure","audioResponse":"continuous","grip":true,
        "audioGrip":true,"gripContinuous":true,"shoulder":false,"trigger":false});
    validate(&pure)?;
    assert!(start_guard(&d, &pure).is_err());
    // Deep continuous without the Flydigi capability remains rejected.
    let betong = device();
    let fake = json!({"sourceMode":"deep","audioResponse":"continuous","grip":true,
        "audioGrip":true,"shoulder":false,"trigger":false});
    assert!(start_guard(&betong, &fake).is_err());
    Ok(())
}

fn policy_device(pid: &str, policy: &str, shoulders: bool, linear: bool, force: bool) -> Value {
    let path = format!(r"\\?\hid#vid_20bc&pid_{pid}&mi_02#fixture");
    json!({
        "pid": pid, "id": TEST_ID, "path": path,
        "direct": true, "nativeRhythm": true, "shoulders": shoulders, "linear": linear,
        "forceTriggers": force, "input": true, "access": "ready",
        "linearEffects": policy == "R4",
        "dsBridge": {
            "version": 1, "policy": policy, "eligible": true, "reason": null,
            "shoulders": shoulders,
            "triggerKind": if force { "force" } else if policy == "R4" { "rumble" } else { "none" }
        }
    })
}

#[test]
fn policy_matrix_factory_normalize_wire_and_start_guard_are_capability_driven() {
    for (pid, policy, shoulders, linear, force) in [
        ("5174", "S6", true, false, true),
        ("515f", "F4", false, false, true),
        ("5191", "R4", false, true, false),
        ("5126", "G4", false, true, false),
    ] {
        let d = policy_device(pid, policy, shoulders, linear, force);
        let fresh = defaults(&d)["profile"].clone();
        assert_eq!(fresh["shoulder"], shoulders, "{policy} shoulder default");
        assert_eq!(
            fresh["trigger"],
            force || policy == "R4",
            "{policy} trigger default"
        );
        assert_eq!(
            fresh["adaptiveTriggers"],
            force || policy == "R4",
            "{policy} adaptive default"
        );
        assert_eq!(fresh["grip"], true);
        assert_eq!(fresh["audioGrip"], true);
        if policy == "G4" {
            assert_eq!(fresh["kick"], 0);
            assert_eq!(fresh["start"], 0);
            assert_eq!(fresh["frequency"], 0);
            assert_eq!(fresh["triggerThreshold"], 0);
        }
        let old = json!({
            "audioResponse":"rhythm","grip":true,"audioGrip":true,"shoulder":true,
            "trigger":true,"adaptiveTriggers":true,"triggerPress":true,"adaptiveResistance":true,
            "base":9,"start":12,"frequency":20,"kick":30,
            "channels":[{"gain":11},null,{"gain":22},null,
                {"gain":33,"kick":44},{"gain":55,"kick":66}],
            "triggers":{"left":{"strength":15,"base":8,"travel":20},
                "right":{"strength":7,"base":4,"travel":35}}
        });
        let n = normalize(&d, old);
        assert_eq!(n["channels"].as_array().unwrap().len(), 6);
        assert_eq!(n["triggers"]["left"]["strength"], 15);
        assert_eq!(n["triggers"]["right"]["travel"], 35);
        assert_eq!(n["shoulder"], policy == "S6", "{policy} shoulder");
        assert_eq!(n["trigger"], force || policy == "R4", "{policy} trigger");
        assert_eq!(n["adaptiveResistance"], force, "{policy} resistance");
        let bytes = settings(&d, &n, 0, 0).unwrap();
        assert_eq!(word(&bytes, SHOULDER), i32::from(policy == "S6"));
        match policy {
            "G4" => {
                assert_eq!(word(&bytes, GRIP), 1);
                assert_eq!(word(&bytes, TRIGGER), 0);
                assert_eq!(word(&bytes, BASE), 0);
                assert_eq!(word(&bytes, START), 0);
                assert_eq!(word(&bytes, FREQUENCY), 0);
                assert_eq!(word(&bytes, RESISTANCE), 0);
                assert_eq!(word(&bytes, RESISTANCE + 4), 0);
                assert_eq!(word(&bytes, KICK), 0);
                assert_eq!(word(&bytes, KICK + 4), 0);
                assert_eq!(word(&bytes, TRIGGER_START), 0);
                assert_eq!(word(&bytes, TRIGGER_FREQUENCY), 0);
                assert_eq!(word(&bytes, TRIGGER_PRESS), 0);
            }
            "R4" => {
                assert_eq!(word(&bytes, GRIP), 1);
                assert_eq!(word(&bytes, TRIGGER), 1);
                assert_eq!(word(&bytes, BASE), 0);
                assert_eq!(word(&bytes, START), 0);
                assert_eq!(word(&bytes, FREQUENCY), 0);
                assert_eq!(word(&bytes, RESISTANCE), 0);
                assert_eq!(word(&bytes, RESISTANCE + 4), 0);
                assert_eq!(word(&bytes, KICK), 15);
                assert_eq!(word(&bytes, KICK + 4), 7);
                assert_eq!(word(&bytes, TRIGGER_START), 256 + (20 * 255 + 50) / 100);
                assert_eq!(word(&bytes, TRIGGER_START + 4), 256 + (35 * 255 + 50) / 100);
                assert_eq!(word(&bytes, TRIGGER_FREQUENCY), 100);
            }
            "S6" | "F4" => {
                assert_eq!(word(&bytes, TRIGGER), 1);
                assert_ne!(word(&bytes, KICK), 0);
                assert_ne!(word(&bytes, RESISTANCE), 0);
            }
            _ => unreachable!(),
        }
        let full = json!({"sourceMode":"full","audioResponse":"rhythm","grip":true,
            "audioGrip":false,"shoulder":policy == "S6","trigger":true});
        assert_eq!(start_guard(&d, &full).is_ok(), force, "{policy} full");
    }
}

#[test]
fn r4_and_shared_split_never_write_the_game_grip_report() {
    let r4 = policy_device("5191", "R4", false, true, false);
    let owned = normalize(
        &r4,
        json!({"audioResponse":"rhythm","grip":true,"audioGrip":false,
        "trigger":true,"adaptiveTriggers":true,"triggerPress":true,"kick":30,
        "triggers":{"left":{"strength":15,"base":8,"travel":20}}}),
    );
    assert_eq!(owned["trigger"], false);
    assert_eq!(owned["triggers"]["left"]["strength"], 15);
    let bytes = settings(&r4, &owned, 0, 0).unwrap();
    assert_eq!(word(&bytes, GRIP), 0);
    assert_eq!(word(&bytes, TRIGGER), 0);
    assert_eq!(word(&bytes, KICK), 0);
    assert_eq!(word(&bytes, TRIGGER_START), 0);
    for (pid, shoulder) in [("5174", true), ("515f", false)] {
        let d = policy_device(
            pid,
            if pid == "5174" { "S6" } else { "F4" },
            shoulder,
            false,
            true,
        );
        let split = normalize(
            &d,
            json!({"audioResponse":"rhythm","grip":true,"audioGrip":false,
            "shoulder":true,"trigger":true,"triggerPress":true,"kick":30,"base":9,"start":12}),
        );
        assert_eq!(split["trigger"], true);
        assert_eq!(split["shoulder"], shoulder);
        let bytes = settings(&d, &split, 0, 0).unwrap();
        assert_eq!(word(&bytes, GRIP), 0);
        assert_eq!(word(&bytes, TRIGGER), 1);
        assert_eq!(word(&bytes, SHOULDER), i32::from(shoulder));
        assert_ne!(word(&bytes, KICK), 0);
        assert_ne!(word(&bytes, RESISTANCE), 0);
    }
}

#[test]
fn unknown_or_cross_vendor_devices_are_conservative_and_keep_old_tuning() {
    for (pid, path) in [
        ("5196", r"\\?\hid#vid_20bc&pid_5196&mi_02#fixture"),
        ("5174", r"\\?\hid#vid_20dd&pid_5174&mi_02#fixture"),
        ("2501", r"\\?\hid#vid_37d7&pid_2501&mi_00#fixture"),
    ] {
        let d = json!({"pid":pid,"id":TEST_ID,"path":path,"direct":true,"nativeRhythm":true,
            "shoulders":true,"input":true,"access":"ready"});
        let old = json!({"audioResponse":"rhythm","grip":true,"audioGrip":true,
            "shoulder":true,"trigger":true,"adaptiveTriggers":true,"adaptiveResistance":true,
            "base":9,"start":12,"frequency":20,"kick":30,
            "channels":[{"gain":11},null,{"gain":22},null,{"gain":33},{"gain":44}],
            "triggers":{"left":{"strength":15},"right":{"strength":7}}});
        let n = normalize(&d, old);
        assert_eq!(n["audioResponse"], "continuous");
        assert_eq!(n["shoulder"], false);
        assert_eq!(n["trigger"], false);
        assert_eq!(n["adaptiveTriggers"], false);
        assert_eq!(n["adaptiveResistance"], false);
        assert_eq!(n["channels"].as_array().unwrap().len(), 6);
        assert_eq!(n["triggers"]["left"]["strength"], 15);
        let bytes = settings(&d, &n, 0, 0).unwrap();
        assert_eq!(word(&bytes, GRIP), 1);
        assert_eq!(word(&bytes, TRIGGER), 0);
        assert_eq!(word(&bytes, SHOULDER), 0);
        assert_eq!(word(&bytes, KICK), 0);
        assert_eq!(word(&bytes, RESISTANCE), 0);
        assert_eq!(word(&bytes, START), 0);
        assert_eq!(word(&bytes, FREQUENCY), 0);
    }
}

#[test]
fn start_guard_rejects_empty_audio_starts_but_keeps_empty_profiles_saveable() {
    let g4 = policy_device("5126", "G4", false, true, false);
    let trigger_only = json!({"audioResponse":"rhythm","grip":false,"audioGrip":false,
        "shoulder":false,"trigger":true,"adaptiveTriggers":true});
    assert!(start_guard(&g4, &trigger_only).is_err());
    let normalized = normalize(&g4, trigger_only);
    assert_eq!(normalized["trigger"], false);
    assert_eq!(normalized["adaptiveTriggers"], false);
    validate(&normalized).expect("an empty custom profile must remain saveable");

    let r4 = policy_device("5191", "R4", false, true, false);
    let no_audio_grip = json!({"audioResponse":"rhythm","grip":true,"audioGrip":false,
        "shoulder":false,"trigger":true,"adaptiveTriggers":true});
    assert!(start_guard(&r4, &no_audio_grip).is_err());
    let normalized = normalize(&r4, no_audio_grip);
    assert_eq!(normalized["trigger"], false);
    assert_eq!(normalized["adaptiveTriggers"], false);
    validate(&normalized).expect("R4 game-owned grip profile must remain saveable");

    assert!(
        start_guard(
            &g4,
            &json!({"audioResponse":"rhythm","grip":true,"audioGrip":true,
                "shoulder":false,"trigger":false})
        )
        .is_ok()
    );
    assert!(
        start_guard(
            &r4,
            &json!({"audioResponse":"rhythm","grip":true,"audioGrip":true,
                "shoulder":false,"trigger":true})
        )
        .is_ok()
    );
    for (pid, policy, shoulder) in [("5174", "S6", true), ("515f", "F4", false)] {
        let device = policy_device(pid, policy, shoulder, false, true);
        assert!(
            start_guard(
                &device,
                &json!({"audioResponse":"rhythm","grip":true,"audioGrip":false,
                    "shoulder":shoulder,"trigger":true})
            )
            .is_ok()
        );
    }
    let xinput_only = json!({"pid":"5196",
        "path":r"\\?\hid#vid_20bc&pid_5196&mi_02#fixture",
        "direct":true,"nativeRhythm":false,"shoulders":true,"input":true,"access":"grip"});
    assert!(
        start_guard(
            &xinput_only,
            &json!({"audioResponse":"continuous","grip":true,"audioGrip":true,
                "shoulder":false,"trigger":false})
        )
        .is_ok()
    );
}

#[test]
fn flydigi_profiles_are_per_physical_device_and_do_not_touch_betong_keys() -> Result<()> {
    let dir = Sandbox::new();
    let a = flydigi_device(&"A".repeat(64));
    let b = flydigi_device(&"B".repeat(64));
    let profile = super::defaults(&a)["profile"].clone();
    let mut unrelated = profile.clone();
    unrelated["gripGain"] = json!(1);
    fs::write(dir.0.join("2501.json"), serde_json::to_vec(&unrelated)?)?;
    fs::write(dir.0.join("profile.json"), serde_json::to_vec(&unrelated)?)?;
    fs::write(dir.0.join("2501.json.bak"), serde_json::to_vec(&unrelated)?)?;
    fs::write(
        dir.0.join("profile.json.bak"),
        serde_json::to_vec(&unrelated)?,
    )?;
    assert_eq!(
        read(&dir.0, &a, "profile")?["gripGain"],
        profile["gripGain"]
    );
    assert_eq!(
        read(&dir.0, &b, "profile")?["gripGain"],
        profile["gripGain"]
    );
    write(&dir.0, &a, "profile", profile.clone())?;
    write(&dir.0, &b, "profile", profile)?;
    assert!(
        dir.0
            .join(format!("flydigi-37D7-2501-{}.json", "A".repeat(64)))
            .is_file()
    );
    assert!(
        dir.0
            .join(format!("flydigi-37D7-2501-{}.json", "B".repeat(64)))
            .is_file()
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.0.join("2501.json"))?)?,
        unrelated
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.0.join("profile.json"))?)?,
        unrelated
    );
    let read_a = read(&dir.0, &a, "profile")?;
    assert_eq!(read_a["gripContinuous"], true);
    assert_eq!(read_a["sourceMode"], "custom");

    // Existing Betong per-device and legacy model keys are unchanged.
    let betong = device();
    let betong_path = format!(r"\\?\hid#vid_20bc&pid_5173&mi_02#{}", "fixture");
    let mut betong = betong;
    betong["id"] = json!("C".repeat(64));
    betong["path"] = json!(betong_path);
    write(
        &dir.0,
        &betong,
        "profile",
        super::defaults(&betong)["profile"].clone(),
    )?;
    assert!(
        dir.0
            .join(format!("5173-{}.json", "C".repeat(64)))
            .is_file()
    );
    assert!(!dir.0.join("5173.json").exists());
    Ok(())
}

#[test]
fn flydigi_direct_candidate_allows_only_custom_deep_grip_only_audio() -> Result<()> {
    let mut d = flydigi_device(&"A".repeat(64));
    d["directGripCandidate"] = json!(true);
    d["access"] = json!("readonly");
    d["path"] = json!(r"\\?\hid#vid_37d7&pid_2501&mi_02&col01#fixture");
    let good = normalize(
        &d,
        json!({"sourceMode":"deep","audioResponse":"continuous","grip":true,
            "audioGrip":true,"shoulder":false,"trigger":false}),
    );
    start_guard(&d, &good)?;
    let custom = normalize(
        &d,
        json!({"sourceMode":"custom","audioResponse":"continuous","grip":true,
            "audioGrip":true,"shoulder":false,"trigger":false}),
    );
    start_guard(&d, &custom)?;
    let accent = normalize(
        &d,
        json!({"sourceMode":"deep","audioResponse":"continuous","grip":true,
            "audioGrip":true,"shoulder":true,"trigger":true}),
    );
    assert_eq!(accent["shoulder"], false);
    assert_eq!(accent["trigger"], false);
    for bad in [
        json!({"sourceMode":"full","audioResponse":"continuous","grip":true,
            "audioGrip":true,"shoulder":false,"trigger":false}),
        json!({"sourceMode":"pure","audioResponse":"continuous","grip":true,
            "audioGrip":true,"shoulder":false,"trigger":false}),
    ] {
        let normalized = normalize(&d, bad);
        assert!(start_guard(&d, &normalized).is_err());
    }
    let mut legacy = d.clone();
    legacy["directGripCandidate"] = json!(false);
    assert!(start_guard(&legacy, &good).is_err());
    Ok(())
}

#[test]
fn flydigi_grip_style_legacy_and_device_scoped_wire_roundtrip() -> Result<()> {
    let root = Sandbox::new();
    let fly = flydigi_device(&"A".repeat(64));
    let north = device();
    let profile = json!({"audioResponse":"continuous","grip":true,"audioGrip":true,"shoulder":false,"trigger":false});
    let legacy = normalize(&fly, profile.clone());
    assert_eq!(legacy["flydigiGripStyle"], "clear");
    let mut rich = legacy.clone();
    rich["flydigiGripStyle"] = json!("rich");
    validate(&rich)?;
    let saved = write(&root.0, &fly, "profile", rich.clone())?;
    assert_eq!(saved["flydigiGripStyle"], "rich");
    let reread = read(&root.0, &fly, "profile")?;
    assert_eq!(reread["flydigiGripStyle"], "rich");
    let other = flydigi_device(&"B".repeat(64));
    assert_eq!(
        read(&root.0, &other, "profile")?["flydigiGripStyle"],
        "clear"
    );
    assert_eq!(
        word(&settings(&fly, &reread, 4, 0)?, SOUND_FLAGS) & (1 << 14),
        1 << 14
    );
    assert_eq!(
        word(&settings(&fly, &legacy, 4, 0)?, SOUND_FLAGS) & (1 << 14),
        0
    );
    let north_profile = normalize(&north, rich.clone());
    assert_eq!(north_profile["flydigiGripStyle"], "clear");
    assert_eq!(
        word(&settings(&north, &north_profile, 4, 0)?, SOUND_FLAGS) & (1 << 14),
        0
    );
    rich["flydigiGripStyle"] = json!("unrecognized");
    assert!(validate(&rich).is_err());
    Ok(())
}

#[test]
fn flydigi_sound_options_roundtrip_without_enabling_native_or_adapter_flags() -> Result<()> {
    let dir = Sandbox::new();
    let fly = flydigi_device(&"A".repeat(64));
    let profile = normalize(
        &fly,
        json!({"audioResponse":"continuous","grip":true,"audioGrip":true,
        "voiceFilter":"strict","harmonicSuppression":true,"autoGain":true,"impactProtection":false,
        "focusEffects":true,"flydigiGripStyle":"rich","sourceMode":"custom"}),
    );
    let saved = write(&dir.0, &fly, "profile", profile.clone())?;
    assert_eq!(read(&dir.0, &fly, "profile")?, saved);
    let flags = word(&settings(&fly, &saved, 1, 0)?, SOUND_FLAGS);
    assert_eq!(
        flags & (32 | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 10) | (1 << 14)),
        32 | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 10) | (1 << 14)
    );
    assert_eq!(flags & ((1 << 9) | (1 << 11) | (1 << 12) | (1 << 13)), 0);
    let north = normalize(&device(), saved.clone());
    assert_eq!(
        word(&settings(&device(), &north, 1, 0)?, SOUND_FLAGS)
            & ((1 << 6) | (1 << 7) | (1 << 8) | (1 << 10) | (1 << 14) | 32),
        0
    );
    let mut bad = saved.clone();
    bad["adapterInput"] = json!(true);
    assert!(validate(&bad).is_err());
    let defaults = normalize(
        &fly,
        json!({"audioResponse":"continuous","grip":true,"audioGrip":true}),
    );
    assert_eq!(
        word(&settings(&fly, &defaults, 1, 0)?, SOUND_FLAGS) & (16 | 32 | (1 << 7) | (1 << 8)),
        0
    );
    Ok(())
}

#[test]
fn new_playback_calibration_is_device_scope_isolated_and_legacy_is_not_reapplied() -> Result<()> {
    let dir = Sandbox::new();
    let north = json!({"settingsKey":"north-entity"});
    let fly = json!({"settingsKey":"fly-entity"});
    let same_model_other_pad = json!({"settingsKey":"north-entity-2"});
    let key = |d, scope, endpoint, preset| scoped_gain_key(d, scope, endpoint, preset).unwrap();
    let n = key(&north, "system", "SharedEndpoint", "");
    let f = key(&fly, "system", "SharedEndpoint", "");
    assert_ne!(n, f);
    assert_ne!(
        n,
        key(&same_model_other_pad, "system", "SharedEndpoint", "")
    );
    assert_ne!(n, key(&north, "process", "SharedEndpoint", ""));
    assert_eq!(n, key(&north, "system", "sharedendpoint", ""));
    assert_ne!(
        key(&north, "process", "game-process:a.exe", "rhythm"),
        key(&north, "process", "game-process:a.exe", "adaptive")
    );
    assert!(scoped_gain_key(&Value::Null, "system", "SharedEndpoint", "").is_none());
    let options = json!({"playbackGains":{"SharedEndpoint":-7,"game-process":9, (f.clone()):-7}});
    let saved = write(&dir.0, &Value::Null, "options", options)?;
    let loaded = read(&dir.0, &Value::Null, "options")?;
    assert_eq!(saved, loaded);
    let gains = &loaded["playbackGains"];
    assert_eq!(playback_gain(gains, &n), 0);
    assert_eq!(playback_gain(gains, &f), -7);
    assert_eq!(
        gains["SharedEndpoint"], -7,
        "legacy value retained without unsafe migration"
    );
    Ok(())
}

#[test]
fn adaptive_explicit_system_audio_survives_normalization_while_forza_and_adapter_do_not() {
    let d = device();
    let adaptive = normalize(
        &d,
        json!({"audioResponse":"adaptive","audioSourceExplicit":true}),
    );
    assert_eq!(adaptive["audioSourceExplicit"], true);
    let rhythm = normalize(
        &d,
        json!({"audioResponse":"rhythm","audioSourceExplicit":true}),
    );
    assert_eq!(rhythm["audioSourceExplicit"], true);
    let forza = normalize(
        &d,
        json!({"audioResponse":"forza","audioSourceExplicit":true}),
    );
    assert_eq!(forza["audioSourceExplicit"], false);
    let adapter = normalize(
        &d,
        json!({"audioResponse":"rhythm","audioSourceExplicit":true,"adapterInput":true}),
    );
    assert_eq!(adapter["audioSourceExplicit"], false);
}
