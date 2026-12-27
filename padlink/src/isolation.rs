// SPDX-License-Identifier: GPL-3.0-only
//! HidHide changes belong to a separate lease-holder. Losing the bridge's stdin
//! pipe triggers rollback even when the Web watchdog or input process is killed.
mod checks;
mod driver;
mod usb;

use crate::{
    Result,
    ipc::{self, Handle},
};
use driver::{Driver, HidHide};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    env, fs,
    io::{self, IsTerminal, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::Child,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        System::{
            JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject},
            Threading::CreateMutexW,
        },
    },
    core::HSTRING,
};

// Do not use KILL_ON_JOB_CLOSE here. The guard must survive a crashed bridge
// to restore the user's settings. Only a confirmed timeout kills the tree.
pub struct Guard {
    child: Option<Child>,
    job: Option<Handle>,
}
fn guard_job(child: &Child) -> Option<Handle> {
    let job = Handle(unsafe { CreateJobObjectW(None, None).ok()? });
    unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())).ok()? };
    Some(job)
}
impl Guard {
    pub fn start(
        pid: &str,
        path: &str,
        engine: &str,
        cycle: bool,
        data_dir: Option<&str>,
    ) -> Result<Self> {
        let mut cmd = ipc::command(env::current_exe()?);
        cmd.args(["--isolation-guard", pid, path, engine]);
        if cycle {
            cmd.arg("--cycle-port");
        }
        if let Some(dir) = data_dir {
            cmd.args(["--data-dir", dir]);
        }
        let mut child = cmd.spawn()?;
        let job = guard_job(&child);
        let lines = ipc::lines(&mut child);
        let mut guard = Self {
            child: Some(child),
            job,
        };
        // Eight CLI calls including pending recovery, plus a 6s port return.
        let ready = lines.recv_timeout(Duration::from_secs(60));
        if ready.as_deref() == Ok("ISOLATION_REJECTED") {
            let mut child = guard.child.take().unwrap();
            drop(child.stdin.take());
            ipc::wait_or_terminate(&mut child, 35000, 3000, "Isolation guard")?;
            return Err("HidHide isolation preflight rejected.".into());
        }
        if ready.as_deref() != Ok("ISOLATED") {
            let mut error = "HidHide isolation unavailable.".to_owned();
            if let Err(e) = guard.close() {
                error.push_str(&format!(" Cleanup failed: {e}"))
            }
            return Err(error.into());
        }
        Ok(guard)
    }
    pub fn check(&mut self) -> Result<()> {
        if self.child.as_mut().unwrap().try_wait()?.is_some() {
            return Err("Isolation guard lost.".into());
        }
        Ok(())
    }
    pub fn close(&mut self) -> Result<()> {
        if let Some(mut guard) = self.child.take() {
            // In-flight snapshot, three rollback calls and a port cycle.
            wait_guard(&mut guard, self.job.as_ref(), 35000)?
        }
        Ok(())
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.close();
    }
}
fn wait_guard(child: &mut Child, job: Option<&Handle>, timeout: u32) -> Result<()> {
    drop(child.stdin.take());
    match ipc::wait(child, timeout) {
        Ok(Some(status)) if status.success() => Ok(()),
        Ok(Some(_)) => {
            Err("Isolation not confirmed. Check isolation.json and Recover-Isolation.cmd.".into())
        }
        Ok(None) | Err(_) => {
            if let Some(job) = job {
                let _ = unsafe { TerminateJobObject(job.0, 1) };
            }
            let reason = if ipc::terminate(child, 3000) {
                "was terminated"
            } else {
                "could not be terminated"
            };
            Err(format!("Isolation guard did not exit after stdin closed and {reason}. Isolation not confirmed. Check isolation.json and run Recover-Isolation.cmd.").into())
        }
    }
}

fn eq(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    // The CLI emits Unicode paths. Full uppercase conversion can turn one
    // character into multiple characters and alias distinct applications.
    unsafe { CompareStringOrdinal(&HSTRING::from(a), &HSTRING::from(b), true) == CSTR_EQUAL }
}
fn contains(list: &[String], item: &str) -> bool {
    list.iter().any(|x| eq(x, item))
}
fn file_is(path: &str, name: &str) -> bool {
    !path.ends_with(['\\', '/'])
        && Path::new(path)
            .file_name()
            .and_then(|p| p.to_str())
            .is_some_and(|s| eq(s, name))
}
fn file_hash(path: &str) -> Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut digest)?;
    Ok(format!("{:X}", digest.finalize()))
}
const PREVIEW: &str = "KunpengBridge.Preview.exe";
struct Paths {
    root: PathBuf,
    preview: String,
    hash: String,
}
impl Paths {
    fn new(data_dir: Option<&str>) -> Result<Self> {
        let root = if let Some(dir) = data_dir {
            let path = PathBuf::from(dir);
            if !path.is_absolute() {
                return Err("Isolation data directory must be absolute.".into());
            }
            std::path::absolute(path)?
        } else if let Some(path) = env::var_os("BT_HAPTICS_DATA_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            std::path::absolute(path)?
        } else {
            driver::folder(0x1c)
                .ok_or("Cannot resolve local application data.")?
                .join("BT-Haptics-Public")
        };
        let preview = env::current_exe()?
            .into_os_string()
            .into_string()
            .map_err(|_| "Invalid preview path.")?;
        let hash = file_hash(&preview)?;
        Ok(Self {
            root,
            preview,
            hash,
        })
    }
    fn journal(&self) -> PathBuf {
        self.root.join("isolation.json")
    }
    fn engine(&self, hash: &str) -> PathBuf {
        self.root
            .join("rust-engine")
            .join(hash)
            .join("bt-haptics-engine.exe")
    }
    fn engine_allowed(&self, path: &str) -> bool {
        let Some(hash) = Path::new(path)
            .parent()
            .and_then(Path::file_name)
            .and_then(|p| p.to_str())
        else {
            return false;
        };
        hash.len() == 64
            && hash
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
            && eq(path, &self.engine(hash).to_string_lossy())
    }
    fn recoverable(&self, app: &str, hash: Option<&str>) -> bool {
        if eq(app, &self.preview) || self.engine_allowed(app) {
            return true;
        }
        Path::new(app).is_absolute()
            && !app.starts_with(['\\', '/'])
            && file_is(app, PREVIEW)
            && std::path::absolute(app).is_ok_and(|p| p.as_os_str() == app)
            && hash.is_none_or(|h| eq(h, &self.hash))
    }
    fn backup(&self) -> PathBuf {
        self.root.join("isolation.json.bak")
    }
    fn clear_journal(&self) -> Result<()> {
        if self.backup().try_exists()? {
            fs::remove_file(self.backup())?;
        }
        if self.journal().try_exists()? {
            fs::remove_file(self.journal())?;
        }
        Ok(())
    }
    fn recover(&self, automatic: bool, driver: &mut impl Driver) -> Result<()> {
        let journal = self.journal();
        if !journal.try_exists()? && !self.backup().try_exists()? {
            return Ok(());
        }
        let read = |path: &Path| -> Result<Delta> {
            let delta = Delta::parse(&fs::read_to_string(path)?)?;
            if !delta.valid(self, automatic) {
                return Err("Invalid isolation journal.".into());
            }
            Ok(delta)
        };
        let saved = match read(&journal).or_else(|_| read(&self.backup())) {
            Ok(delta) => delta,
            Err(_) => {
                // Never infer which cloak entries belong to a damaged legacy run.
                // Manual recovery can archive it after the user has cleared HidHide.
                if !automatic {
                    let state = driver.snapshot()?;
                    if !state.on && state.devices.is_empty() {
                        let archive =
                            journal.with_extension(format!("{}.corrupt", uuid::Uuid::new_v4()));
                        if self.backup().try_exists()? {
                            fs::rename(self.backup(), archive.with_extension("corrupt.bak"))?;
                        }
                        if journal.try_exists()? {
                            fs::rename(journal, archive)?;
                        }
                        eprintln!(
                            "Damaged journal archived. Check HidHide application registrations manually."
                        );
                        return Ok(());
                    }
                }
                return Err("Damaged isolation.json. Review HidHide entries manually, then run Recover-Isolation.cmd.".into());
            }
        };
        saved.restore(driver)?;
        self.clear_journal()
    }
}

#[derive(Clone, Default)]
struct State {
    on: bool,
    devices: Vec<String>,
    apps: Vec<String>,
}
impl State {
    fn parse(text: &str) -> Result<Self> {
        let (mut on, mut inverse) = (None, None);
        let mut state = Self::default();
        for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
            match line {
                "--cloak-on" | "--cloak-off" if on.is_none() => on = Some(line.ends_with("-on")),
                "--inv-on" | "--inv-off" if inverse.is_none() => {
                    inverse = Some(line.ends_with("-on"))
                }
                _ => {
                    let err = "Unexpected HidHide response.";
                    let (key, value) = line.split_once(char::is_whitespace).ok_or(err)?;
                    let value = value
                        .trim_start()
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .filter(|s| !s.is_empty() && !s.contains('"'))
                        .ok_or(err)?;
                    let list = match key {
                        "--dev-hide" => &mut state.devices,
                        "--app-reg" => &mut state.apps,
                        _ => return Err(err.into()),
                    };
                    if !contains(list, value) {
                        list.push(value.to_owned())
                    }
                }
            }
        }
        if inverse != Some(false) || on.is_none() {
            return Err("Missing or inverse HidHide state.".into());
        }
        state.on = on.unwrap();
        Ok(state)
    }
    fn no_steam(&self) -> Result<()> {
        if self.apps.iter().any(|app| file_is(app, "steam.exe")) {
            return Err("请先将 Steam 从 HidHide 的应用白名单移除，再启动 DS 兼容。".into());
        }
        Ok(())
    }
    fn verify(&self, devices: &[String], preview: &str, engine: &str) -> Result<()> {
        if !self.on
            || devices.iter().any(|id| !contains(&self.devices, id))
            || !contains(&self.apps, preview)
            || !contains(&self.apps, engine)
        {
            return Err("HidHide isolation lost.".into());
        }
        self.no_steam()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Delta {
    pid: String,
    devices: Vec<String>,
    apps: Vec<String>,
    enable: bool,
    preview_hash: Option<String>,
}
impl Delta {
    fn parse(text: &str) -> Result<Self> {
        let text = text.trim_start_matches('\u{feff}').trim_start();
        // serde also accepts a positional sequence for a record. An isolation
        // journal must explicitly identify its fields, especially Enable.
        if !text.starts_with('{') {
            return Err(
                "Invalid isolation journal. Check isolation.json before manual recovery.".into(),
            );
        }
        Ok(serde_json::from_str(text)?)
    }
    fn plan(
        before: &State,
        pid: &str,
        devices: Vec<String>,
        paths: &Paths,
        engine: &str,
    ) -> Result<Self> {
        if (!before.on && !before.devices.is_empty())
            || devices.iter().any(|id| contains(&before.devices, id))
        {
            return Err("Conflicting hidden devices. Review HidHide settings first.".into());
        }
        let apps = [paths.preview.as_str(), engine]
            .into_iter()
            .filter(|a| !contains(&before.apps, a))
            .map(str::to_owned)
            .collect();
        Ok(Self {
            pid: pid.into(),
            devices,
            apps,
            enable: !before.on,
            preview_hash: Some(paths.hash.clone()),
        })
    }
    fn valid(&self, paths: &Paths, automatic: bool) -> bool {
        let ids = &self.devices;
        let pid = &self.pid;
        (1..=128).contains(&ids.len())
            && self.apps.len() <= 2
            && ids
                .iter()
                .enumerate()
                .all(|(i, id)| usb::valid_id(id, pid) && !contains(&ids[..i], id))
            && self
                .apps
                .iter()
                .all(|app| !app.is_empty() && paths.recoverable(app, self.preview_hash.as_deref()))
            && (!automatic
                || (self
                    .preview_hash
                    .as_ref()
                    .is_some_and(|hash| eq(hash, &paths.hash))
                    && usb::unambiguous(ids, pid)
                    && ids.iter().all(|id| {
                        usb::receiver(id, pid) || usb::group(id, pid) || usb::xusb(id, pid)
                    })))
    }
    fn flags(&self, state: &State, restore: bool) -> Vec<String> {
        let mut args = Vec::new();
        for app in &self.apps {
            if contains(&state.apps, app) == restore {
                args.push(if restore { "--app-unreg" } else { "--app-reg" }.to_owned());
                args.push(app.clone());
            }
        }
        for id in &self.devices {
            if contains(&state.devices, id) == restore {
                args.push(
                    if restore {
                        "--dev-unhide"
                    } else {
                        "--dev-hide"
                    }
                    .to_owned(),
                );
                args.push(id.clone());
            }
        }
        // Never turn off cloaking for another application's newly hidden devices.
        if self.enable
            && state.on == restore
            && (!restore || state.devices.iter().all(|id| contains(&self.devices, id)))
        {
            args.push(if restore { "--cloak-off" } else { "--cloak-on" }.to_owned());
        }
        args
    }
    fn restore(&self, driver: &mut impl Driver) -> Result<()> {
        let args = self.flags(&driver.snapshot()?, true);
        if !args.is_empty() {
            driver.apply(&args)?
        }
        if !self.flags(&driver.snapshot()?, true).is_empty() {
            return Err("HidHide restoration incomplete. Retry Recover-Isolation.cmd.".into());
        }
        Ok(())
    }

    // Persist before the first CLI mutation, even when that mutation only
    // partially succeeds. Keep the journal until rollback is confirmed.
    fn with_journal<D: Driver>(
        &self,
        paths: &Paths,
        driver: &mut D,
        active: impl FnOnce(&mut D) -> Result<()>,
        restored: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        fs::create_dir_all(&paths.root)?;
        let bytes = serde_json::to_vec(self)?;
        // Publish complete files without replacing any pending transaction.
        // The backup is durable before the first driver change.
        let publish_file = |dest: PathBuf| -> Result<()> {
            let tmp = dest.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
            let file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(&tmp)?;
            let publish = (|| -> Result<()> {
                let mut file = file;
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                unsafe {
                    windows::Win32::Storage::FileSystem::MoveFileW(
                        &HSTRING::from(tmp.as_os_str()),
                        &HSTRING::from(dest.as_os_str()),
                    )?;
                }
                Ok(())
            })();
            if publish.is_err() {
                let _ = fs::remove_file(tmp);
            }
            publish
        };
        publish_file(paths.journal())?;
        if let Err(error) = publish_file(paths.backup()) {
            // No driver writes yet. Only remove the primary created by this call.
            fs::remove_file(paths.journal())?;
            return Err(error);
        }
        let result = active(driver);
        let restore = (|| -> Result<()> {
            self.restore(driver)?;
            restored()?;
            paths.clear_journal()
        })();
        ipc::cleanup(result, restore)
    }
}

#[derive(Deserialize)]
struct Group {
    devices: Option<Vec<Option<Device>>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Device {
    present: Option<bool>,
    device_instance_path: Option<String>,
    base_container_device_instance_path: Option<String>,
}
fn history(live: &[String], pid: &str, json: &str) -> Result<Vec<String>> {
    let mut ids = live.to_owned();
    let Ok(groups) = serde_json::from_str::<Vec<Option<Group>>>(json) else {
        return Ok(ids);
    };
    let receiver = live
        .iter()
        .find(|s| usb::receiver(s, pid))
        .ok_or("Missing receiver.")?;
    let mut devices: Vec<(String, Vec<String>, bool)> = Vec::new();
    for d in groups
        .into_iter()
        .flatten()
        .flat_map(|g| g.devices.unwrap_or_default())
        .flatten()
    {
        let Some(id) = d.device_instance_path.filter(|s| usb::group(s, pid)) else {
            continue;
        };
        let index = devices
            .iter()
            .position(|x| eq(&x.0, &id))
            .unwrap_or_else(|| {
                devices.push((id, vec![], true));
                devices.len() - 1
            });
        let (_, parents, absent) = &mut devices[index];
        *absent &= d.present == Some(false);
        if let Some(parent) = d
            .base_container_device_instance_path
            .filter(|p| !p.is_empty() && !contains(parents, p))
        {
            parents.push(parent)
        }
    }
    for (id, parents, absent) in devices {
        if !contains(&ids, &id) && !contains(&parents, receiver) {
            continue;
        }
        if parents.len() > 1 || parents.first().is_some_and(|p| !eq(p, receiver)) {
            return Err("Ambiguous HidHide container.".into());
        }
        if parents.len() == 1 && absent && !contains(&ids, &id) {
            ids.push(id)
        }
    }
    if ids.len() > 128 {
        return Err("Unexpected controller history.".into());
    }
    Ok(ids)
}

fn watch(
    closed: mpsc::Receiver<()>,
    interval: Duration,
    mut verify: impl FnMut() -> Result<()>,
) -> Result<()> {
    while closed.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
        verify()?;
    }
    Ok(())
}

fn isolate(
    paths: &Paths,
    pid: &str,
    path: &str,
    engine: &str,
    cycle: bool,
    armed: &Cell<bool>,
) -> Result<()> {
    if io::stdin().is_terminal()
        || io::stdout().is_terminal()
        || !file_is(&paths.preview, PREVIEW)
        || !paths.engine_allowed(engine)
        || !eq(engine, &paths.engine(&file_hash(engine)?).to_string_lossy())
    {
        return Err("Invalid guard parameters.".into());
    }
    let scan = || usb::live(pid, path);
    let live = scan()?;
    let mut driver = HidHide;
    paths.recover(true, &mut driver)?;
    let devices = history(&live, pid, &driver::invoke(&["--dev-gaming"])?)?;
    let port = if cycle {
        Some(usb::Port::resolve(
            live.iter()
                .find(|id| usb::receiver(id, pid))
                .ok_or("Missing receiver.")?,
        )?)
    } else {
        None
    };
    usb::verify(&live, &scan()?)?;
    let before = driver.snapshot()?;
    before.no_steam()?;
    let delta = Delta::plan(&before, pid, devices, paths, engine)?;
    let cycled = Cell::new(false);
    delta.with_journal(
        paths,
        &mut driver,
        |driver| {
            armed.set(true);
            driver.apply(&delta.flags(&before, false))?;
            let mut verify = || {
                driver
                    .snapshot()?
                    .verify(&delta.devices, &paths.preview, engine)
            };
            verify()?;
            if let Some(port) = &port {
                port.cycle()?;
                cycled.set(true);
                usb::wait_return(&delta.devices, scan, 6000)?;
                verify()?;
            }
            // A broken stdout pipe must take the same rollback path as EOF on stdin.
            writeln!(io::stdout(), "ISOLATED")?;
            let (tx, rx) = mpsc::channel();
            thread::Builder::new().spawn(move || {
                let _ = io::stdin().read_line(&mut String::new());
                let _ = tx.send(());
            })?;
            watch(rx, Duration::from_secs(5), verify)
        },
        || {
            if let Some(port) = port.as_ref().filter(|_| cycled.get()) {
                usb::verify(&delta.devices, &scan()?)?;
                port.cycle()?;
                usb::wait_return(&delta.devices, scan, 6000)?;
            }
            Ok(())
        },
    )
}

pub fn run(args: &[&str]) -> Result<()> {
    if let ["--self-test-isolation-guard", name] = args {
        let probe = Handle(unsafe { CreateMutexW(None, false, &HSTRING::from(*name))? });
        let Ok(_lock) = probe.lock(10_000) else {
            std::process::exit(3)
        };
        writeln!(io::stdout(), "ISOLATED")?;
        let _ = io::stdin().read_line(&mut String::new());
        loop {
            thread::park()
        }
    }
    let armed = Cell::new(false);
    let result = run_locked(args, &armed);
    if result.is_err() && !armed.get() && args.first() == Some(&"--isolation-guard") {
        let _ = writeln!(io::stdout(), "ISOLATION_REJECTED");
    }
    result
}
fn run_locked(args: &[&str], armed: &Cell<bool>) -> Result<()> {
    let _singleton = Handle::singleton(
        r"Global\BT-Haptics.Isolation",
        "Another isolation guard is active.",
    )?;
    let (args, data_dir) = match args {
        [rest @ .., "--data-dir", dir] => (rest, Some(*dir)),
        _ => (args, None),
    };
    let paths = Paths::new(data_dir)?;
    match args {
        [mode @ ("--recover-isolation" | "--recover-pending")] => {
            paths.recover(*mode == "--recover-pending", &mut HidHide)?;
            writeln!(io::stdout(), "HidHide recovery complete.")?;
            Ok(())
        }
        ["--isolation-guard", pid, path, engine] => {
            isolate(&paths, pid, path, engine, false, armed)
        }
        ["--isolation-guard", pid, path, engine, "--cycle-port"] => {
            isolate(&paths, pid, path, engine, true, armed)
        }
        _ => Err("Invalid guard parameters.".into()),
    }
}

pub fn self_test() -> Result<()> {
    checks::selection_and_recovery()?;
    checks::hanging_guard()
}
