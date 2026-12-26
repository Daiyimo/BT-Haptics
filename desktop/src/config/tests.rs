// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use layout::*;
use std::{fs, os::windows::fs::OpenOptionsExt, path::PathBuf};
use uuid::Uuid;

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
    json!({"pid":"5173","direct":true,"nativeRhythm":true,"shoulders":true,"modelCode":"KP70C","name":"鲲鹏"})
}
fn word(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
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
        root.join("5173.json"),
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
    let legacy = device();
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
            json!({"audioResponse":"rhythm","gripGain":n}),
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
    let d = device();
    let original = write(root, &d, "profile", defaults(&d)["profile"].clone())?;
    write(
        root,
        &d,
        "profile",
        json!({"audioResponse":"rhythm","gripGain":21}),
    )?;
    let mut sibling = d.clone();
    sibling["pid"] = json!("5174");
    assert_eq!(backup(root, &sibling, "audio")?, original);
    assert_eq!(read(root, &sibling, "profile")?["gripGain"], 21);
    let path = root.join("5173.json");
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
fn wire_layout_preserves_flags_rack_and_generation() {
    let p = json!({"audioResponse":"adaptive","adaptiveTriggers":true,"adaptiveResistance":true,
        "voiceFilter":"strict","impactProtection":false,"autoGain":true,"harmonicSuppression":true,
        "adapterInput":true,"lowLatencyDialogue":true,"effects":{"impact":-1,"tail":23,"recoil":50,"damping":76,"separation":0,"dynamicFrequency":true},
        "rack":{"enabled":true,"mixer":{"duck":150,"recovery":2000,"knee":-5,"fatigue":90},
            "nodes":[{"enabled":true,"target":1,"priority":110,"gain":75,"sensitivity":999,"threshold":3,"attack":20,"hold":15,"release":125,"cooldown":80}]}});
    let bytes = settings(&device(), &p, 45, -8);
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
fn routing_preserves_silence_and_separate_trigger_strength() {
    let d = device();
    let p = json!({"audioResponse":"rhythm","trigger":true,"grip":true,"audioGrip":false,"kick":72,
        "blendEnabled":true,"adaptiveShare":120,"triggerSensitivity":150,"triggerThreshold":45,
        "channels":[{"curve":[0,0,0,0,0,0,0],"points":[[0,0],[0.5,1],[1,0]]},null,null,null,
            {"gain":20,"followTriggerResponse":true,"curve":[90,75,20,0,0,0,0]},null],
        "triggers":{"left":{"strength":15},"right":{"strength":0,"followShared":true}}});
    let bytes = settings(&d, &p, 0, 0);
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
    let linear = json!({"direct":true,"nativeRhythm":true,"linear":true,"linearEffects":true});
    let bytes = settings(&linear, &p, 0, 0);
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
