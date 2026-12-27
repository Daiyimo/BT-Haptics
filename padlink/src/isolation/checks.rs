// SPDX-License-Identifier: GPL-3.0-only
//! Self tests never touch drivers or devices.
use super::*;

struct Mock {
    state: State,
    commands: Vec<String>,
    restored: Option<State>,
}
impl Driver for Mock {
    fn snapshot(&mut self) -> Result<State> {
        Ok(self.state.clone())
    }
    fn apply(&mut self, args: &[String]) -> Result<()> {
        self.commands = args.to_vec();
        if let Some(state) = self.restored.take() {
            self.state = state
        }
        Ok(())
    }
}
pub(super) fn selection_and_recovery() -> Result<()> {
    const PID: &str = "5173";
    const HID: &str = r"HID\VID_20BC&PID_5173&IG_00\1&2";
    const USB: &str = r"USB\VID_20BC&PID_5173\1&3";
    const XUSB: &str = r"USB\VID_20BC&PID_5173&MI_00\1&4";
    const TARGET: &str = r"HID\VID_20BC&PID_5173&MI_01&COL01\1&5";
    const OLD: &str = r"HID\VID_20BC&PID_5173&IG_01\1&7";
    const FOREIGN: &str = r"USB\VID_20BC&PID_5173\2&3";
    let tree = [
        USB,
        HID,
        XUSB,
        TARGET,
        r"HID\VID_20BC&PID_5173&MI_01&COL02\1&6",
    ]
    .map(str::to_owned);
    let ids = usb::select(&tree, TARGET, PID)?;
    assert_eq!(ids, [HID, XUSB, USB]);
    assert!(usb::select(&tree, TARGET, "5174").is_err());
    assert!(usb::select(&tree, "missing", PID).is_err());
    assert!(usb::select(&[USB, HID, TARGET].map(str::to_owned), TARGET, PID).is_err());
    let history_json=serde_json::json!([{"devices":[
        {"description":"游戏手柄","present":true,"deviceInstancePath":HID,"baseContainerDeviceInstancePath":USB},
        {"present":false,"deviceInstancePath":OLD,"baseContainerDeviceInstancePath":USB},
        {"present":false,"deviceInstancePath":r"HID\VID_20BC&PID_5173&IG_02\1&8","baseContainerDeviceInstancePath":FOREIGN}
    ]}]).to_string();
    let all = history(&ids, PID, &history_json)?;
    assert_eq!(all, [HID, XUSB, USB, OLD]);
    assert_eq!(
        history(&ids, PID, "[{\"devices\":[{\"description\":\"")?,
        ids
    );
    assert_eq!(history(&ids, PID, "[]")?, ids);
    assert!(
        history(
            &ids,
            PID,
            &history_json.replace("IG_02", "IG_01").replace("1&8", "1&7")
        )
        .is_err()
    );
    usb::verify(&all, &[OLD, XUSB, USB].map(str::to_owned))?;
    assert!(usb::verify(&all, &[FOREIGN.into()]).is_err());
    assert!(usb::wait_return(&all, || Err("No device.".into()), 1).is_err());
    let root = env::temp_dir().join(format!("bth-guard-{}", uuid::Uuid::new_v4().simple()));
    let paths = Paths {
        root,
        preview: "old".into(),
        hash: file_hash(env::current_exe()?.to_str().unwrap())?,
    };
    let before = State::parse("--cloak-off\n--inv-off\n--app-reg \"old\"")?;
    let delta = Delta::plan(&before, PID, ids.clone(), &paths, "new")?;
    assert_eq!(
        delta.flags(&before, false),
        [
            "--app-reg",
            "new",
            "--dev-hide",
            HID,
            "--dev-hide",
            XUSB,
            "--dev-hide",
            USB,
            "--cloak-on"
        ]
    );
    let partial = State::parse(&format!(
        "--cloak-on\n--inv-off\n--app-reg \"old\"\n--dev-hide \"{HID}\""
    ))?;
    let mut driver = Mock {
        state: partial,
        commands: vec![],
        restored: Some(before),
    };
    delta.restore(&mut driver)?;
    assert_eq!(driver.commands, ["--dev-unhide", HID, "--cloak-off"]);
    let mut foreign =
        State::parse("--cloak-on\n--inv-off\n--dev-hide \"another\"\n--app-reg \"new\"")?;
    assert_eq!(delta.flags(&foreign, true), ["--app-unreg", "new"]);
    foreign.on = false;
    assert!(Delta::plan(&foreign, PID, ids.clone(), &paths, "new").is_err());
    assert!(State::parse("--cloak-on\n--inv-on").is_err());
    assert!(State::parse("--inv-off").is_err());
    assert!(State::parse("--inv-off\n--cloak-on\n--cloak-on").is_err());
    let steam = State {
        on: true,
        devices: ids,
        apps: vec!["steam.exe".into(), "engine".into(), "old".into()],
    };
    assert!(steam.verify(&steam.devices, "old", "engine").is_err());
    let moved = r"C:\moved\KunpengBridge.Preview.exe";
    assert!(paths.recoverable(moved, None));
    assert!(paths.recoverable(moved, Some(&paths.hash)));
    assert!(!paths.recoverable(moved, Some(&"0".repeat(64))));
    for path in [
        r"relative\KunpengBridge.Preview.exe",
        r"C:\moved\notepad.exe",
        r"\\server\share\KunpengBridge.Preview.exe",
        r"C:\moved\..\KunpengBridge.Preview.exe",
    ] {
        assert!(!paths.recoverable(path, Some(&paths.hash)));
    }
    let legacy: Delta =
        serde_json::from_str(r#"{"Pid":"5173","Devices":["x"],"Apps":[],"Enable":false}"#)?;
    assert!(legacy.preview_hash.is_none());
    assert_eq!(delta.preview_hash.as_ref(), Some(&paths.hash));
    let mut saved = Delta {
        pid: PID.into(),
        devices: all.clone(),
        apps: vec![],
        enable: true,
        preview_hash: Some("0".repeat(64)),
    };
    let mut mock = Mock {
        state: State {
            on: true,
            devices: all,
            apps: vec!["existing".into()],
        },
        commands: vec![],
        restored: None,
    };
    fs::create_dir(&paths.root)?;
    let journal = paths.journal();
    fs::write(&journal, "{")?;
    assert!(paths.recover(true, &mut mock).is_err());
    fs::write(&journal, serde_json::to_vec(&saved)?)?;
    assert!(paths.recover(true, &mut mock).is_err());
    assert!(mock.commands.is_empty());
    saved.preview_hash = Some(paths.hash.clone());
    fs::write(&journal, serde_json::to_vec(&saved)?)?;
    assert!(paths.recover(true, &mut mock).is_err());
    assert!(journal.is_file());
    mock.restored = Some(State {
        apps: mock.state.apps.clone(),
        ..State::default()
    });
    paths.recover(true, &mut mock)?;
    assert!(!journal.exists());
    assert!(contains(&mock.commands, "--cloak-off") && !contains(&mock.commands, "--app-unreg"));
    assert_eq!(mock.state.apps, ["existing"]);
    fs::remove_dir(&paths.root)?;
    Ok(())
}
pub(super) fn hanging_guard() -> Result<()> {
    let name = format!(
        r"Local\BT-Haptics.Isolation.SelfTest.{}",
        uuid::Uuid::new_v4().simple()
    );
    let probe = Handle(unsafe { CreateMutexW(None, false, &HSTRING::from(&name))? });
    let mut child = ipc::command(env::current_exe()?)
        .args(["--self-test-isolation-guard", &name])
        .spawn()?;
    let job = guard_job(&child);
    let result = (|| -> Result<()> {
        let line = ipc::lines(&mut child).recv_timeout(Duration::from_secs(20))?;
        if line != "ISOLATED" || probe.lock(0).is_ok() {
            return Err("Isolation self-test guard did not hold the mutex.".into());
        }
        if !wait_guard(&mut child, job.as_ref(), 400)
            .is_err_and(|e| e.to_string().contains("Isolation not confirmed"))
            || child.try_wait()?.is_none()
        {
            return Err("Unresponsive isolation guard was not terminated.".into());
        }
        let _lock = probe.lock(3000)?;
        Ok(())
    })();
    if child.try_wait()?.is_none() {
        ipc::terminate(&mut child, 3000);
    }
    result
}
#[test]
fn explicit_data_directory_is_used_verbatim_and_must_be_absolute() -> Result<()> {
    let root = env::temp_dir().join(format!("bth-dir-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&root)?;
    let text = root.to_str().ok_or("temporary path is not UTF-8")?;
    let paths = Paths::new(Some(text))?;
    assert_eq!(paths.root, std::path::absolute(&root)?);
    assert_eq!(paths.journal(), paths.root.join("isolation.json"));
    assert!(Paths::new(Some("relative-data")).is_err());
    fs::remove_dir(&root)?;
    Ok(())
}
#[test]
fn recovery_selection() {
    selection_and_recovery().unwrap()
}

#[test]
fn journal_rejects_positional_fields_and_wrong_identity() {
    let paths = Paths {
        root: PathBuf::from(r"C:\data"),
        preview: format!(r"C:\app\{PREVIEW}"),
        hash: "B".repeat(64),
    };
    let engine = paths.engine(&paths.hash).to_string_lossy().into_owned();
    let delta = Delta {
        pid: "5173".into(),
        devices: [
            r"HID\VID_20BC&PID_5173&IG_00\1&2",
            r"USB\VID_20BC&PID_5173\1&3",
            r"USB\VID_20BC&PID_5173&MI_00\1&4",
        ]
        .map(str::to_owned)
        .to_vec(),
        apps: vec![paths.preview.clone(), engine],
        enable: true,
        preview_hash: Some(paths.hash.clone()),
    };
    assert!(delta.valid(&paths, true));
    let positional = serde_json::json!([
        delta.pid,
        delta.devices,
        delta.apps,
        true,
        delta.preview_hash
    ]);
    assert!(Delta::parse(&positional.to_string()).is_err());
    let mut json = serde_json::to_value(&delta).unwrap();
    json.as_object_mut().unwrap().remove("Enable");
    assert!(Delta::parse(&json.to_string()).is_err());
    for bad in [
        format!(r"C:\old\{PREVIEW}\"),
        format!(r"C:\old\{PREVIEW}\."),
        format!(r"\\host\share\{PREVIEW}"),
        r"C:\data\rust-engine\123\bt-haptics-engine.exe".into(),
        paths
            .engine(&paths.hash.to_ascii_lowercase())
            .to_string_lossy()
            .into_owned(),
    ] {
        let mut change = delta.clone();
        change.apps[0] = bad;
        assert!(!change.valid(&paths, false));
    }
    assert!(eq(r"C:\遊戲\É.PAD", r"c:\遊戲\é.pad"));
    assert!(!eq(r"C:\Straße\game", r"C:\Strasse\game"));
    let mut legacy = delta.clone();
    legacy.preview_hash = None;
    assert!(legacy.valid(&paths, false));
    assert!(!legacy.valid(&paths, true));
    let mut duplicate = delta.clone();
    duplicate
        .devices
        .push(duplicate.devices[0].to_ascii_lowercase());
    assert!(!duplicate.valid(&paths, false));
    let mut foreign = delta;
    foreign
        .devices
        .push(r"HID\VID_20BC&PID_5173&MI_01\1&5".into());
    assert!(!foreign.valid(&paths, true));
}

#[test]
fn monitor_rolls_back_after_loss_and_preserves_unconfirmed_changes() -> Result<()> {
    let root = env::temp_dir().join(format!("bth-lease-{}", uuid::Uuid::new_v4().simple()));
    let paths = Paths {
        root,
        preview: format!(r"C:\session\{PREVIEW}"),
        hash: "D".repeat(64),
    };
    let engine = paths.engine(&paths.hash).to_string_lossy().into_owned();
    let ids = [
        r"HID\VID_20BC&PID_5173&IG_00\1&2",
        r"USB\VID_20BC&PID_5173\1&3",
        r"USB\VID_20BC&PID_5173&MI_00\1&4",
    ]
    .map(str::to_owned)
    .to_vec();
    let before = State {
        apps: vec![engine.clone()],
        ..State::default()
    };
    let delta = Delta::plan(&before, "5173", ids.clone(), &paths, &engine)?;
    let mut mock = Mock {
        state: before.clone(),
        commands: vec![],
        restored: Some(before.clone()),
    };
    let journal = paths.journal();
    let mut post = false;
    let error = delta
        .with_journal(
            &paths,
            &mut mock,
            |driver| {
                assert!(journal.is_file());
                driver.state = State {
                    on: true,
                    devices: ids.clone(),
                    apps: vec![paths.preview.clone(), engine.clone()],
                };
                driver.state.verify(&ids, &paths.preview, &engine)?;
                let (_tx, rx) = mpsc::channel();
                let mut passes = 0;
                watch(rx, Duration::from_millis(1), || {
                    passes += 1;
                    if passes == 2 {
                        driver.state.devices.remove(0);
                    }
                    driver.snapshot()?.verify(&ids, &paths.preview, &engine)
                })
            },
            || {
                post = true;
                assert!(journal.exists());
                Ok(())
            },
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "HidHide isolation lost.");
    assert!(post);
    assert!(contains(&mock.commands, "--cloak-off"));
    assert!(contains(&mock.commands, &paths.preview));
    assert!(!contains(&mock.commands, &engine));
    assert!(!contains(&mock.commands, &ids[0]));
    assert_eq!(mock.state.apps, before.apps);

    assert!(!journal.exists());
    let error = delta
        .with_journal(
            &paths,
            &mut mock,
            |_| Ok(()),
            || Err("port return failed".into()),
        )
        .unwrap_err();
    assert!(error.to_string().contains("port return failed"));
    assert_eq!(fs::read(&journal)?, fs::read(paths.backup())?);
    fs::write(&journal, "{")?;
    paths.recover(true, &mut mock)?;
    assert!(!journal.exists() && !paths.backup().exists());
    fs::write(&journal, b"{")?;
    assert!(paths.recover(true, &mut mock).is_err());
    paths.recover(false, &mut mock)?;
    assert!(!journal.exists());
    let archive = fs::read_dir(&paths.root)?.next().unwrap()?.path();
    assert_eq!(fs::read(&archive)?, b"{");
    fs::remove_file(archive)?;

    let mut invalid = delta.clone();
    invalid.devices.clear();
    fs::write(&journal, serde_json::to_vec(&invalid)?)?;
    fs::write(paths.backup(), serde_json::to_vec(&delta)?)?;
    paths.recover(true, &mut mock)?;
    assert!(!journal.exists() && !paths.backup().exists());
    fs::write(paths.backup(), serde_json::to_vec(&delta)?)?;
    paths.recover(true, &mut mock)?;
    assert!(!paths.backup().exists());
    fs::write(&journal, serde_json::to_vec(&invalid)?)?;
    assert!(paths.recover(true, &mut mock).is_err());
    paths.recover(false, &mut mock)?;
    let archive = fs::read_dir(&paths.root)?.next().unwrap()?.path();
    assert_eq!(archive.extension().unwrap(), "corrupt");
    fs::remove_file(archive)?;
    fs::write(paths.backup(), b"old")?;
    assert!(
        delta
            .with_journal(&paths, &mut mock, |_| panic!("must not apply"), || Ok(()))
            .is_err()
    );
    assert!(!journal.exists());
    assert_eq!(fs::read(paths.backup())?, b"old");
    fs::remove_file(paths.backup())?;
    assert!(fs::read_dir(&paths.root)?.next().is_none());

    // The lease is closed, but the driver ignored a rollback. Do not remove
    // its journal, cycle the USB port or let another transaction overwrite it.
    delta
        .with_journal(
            &paths,
            &mut mock,
            |driver| {
                driver.state.devices = ids;
                driver.state.on = true;
                let (tx, rx) = mpsc::channel();
                drop(tx);
                watch(rx, Duration::from_secs(5), || {
                    panic!("unexpected monitor poll after EOF")
                })
            },
            || panic!("unexpected port cycle"),
        )
        .unwrap_err();
    let saved = fs::read(&journal)?;
    assert!(
        delta
            .with_journal(&paths, &mut mock, |_| panic!("must not apply"), || Ok(()))
            .is_err()
    );
    assert_eq!(fs::read(&journal)?, saved);
    mock.restored = Some(before);
    paths.recover(true, &mut mock)?;
    assert!(!journal.exists());
    fs::remove_dir(paths.root)?;
    Ok(())
}
