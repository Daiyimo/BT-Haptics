// SPDX-License-Identifier: GPL-3.0-only
//! A process owns one output device. Monitor it independently of HTTP clients.
//! Keep the named objects alive until exit and both pipes have drained.
use super::*;
use crate::config::layout as abi;
use crate::platform::Map;
use serde_json::json;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader},
    process::{Child, Stdio},
    sync::mpsc,
    thread,
    time::Instant,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
mod telemetry;
use telemetry::Telemetry;
pub(super) fn field<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}
fn idle() -> Value {
    json!({"state":"stopped","message":"","engine":"音频引擎 · 自动选择","running":false,"padBound":false,"dialogueUnavailable":false,
 "playbackEndpoint":"","playbackEndpointName":"","playbackGainPending":false,"playbackGeneration":0,"playbackGain":0,
 "playbackRevision":null,"inputLevel":0,"shoulderLeft":0,"shoulderRight":0,"gripLeft":0,"gripRight":0,
 "triggerLeft":0,"triggerRight":0,"triggerState":"左 待机  ·  右 待机","history":[],"sessionId":null,
 "outputRefreshRateHz":null,"virtualReportRateHz":null,"historyDurationSeconds":0,"dualSenseStage":null,
 "dualSenseAudioWarning":false,"workerActive":false,"diagnostics":null,"sound":null,"dualSenseIsolation":false})
}
#[derive(Default)]
pub struct Session(Option<Arc<Mutex<Run>>>);
#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Audio,
    Software,
    Native,
}
struct Link {
    map: Map,
    lock: Object,
    stop: Option<Object>,
}
struct Run {
    mode: Mode,
    link: Option<Link>,
    device: Value,
    profile: Value,
    gains: Value,
    status: Value,
    endpoint: String,
    metrics: Telemetry,
    stop_at: Option<Instant>,
    pulse: Instant,
    closed: bool,
    failure: String,
    error: String,
}
fn label(device: &Value, p: &Value) -> &'static str {
    match field(p, "audioResponse") {
        "adaptive" => "Rust · 自适应游戏触觉",
        "forza" => "Rust · FH5 遥测",
        "rhythm" if device["shoulders"] == true => "Rust · 六通道节奏",
        "rhythm" => "Rust · 四通道节奏",
        _ => "Rust · XInput",
    }
}
fn publish(run: &Run) {
    let Some(link) = &run.link else { return };
    let m = &link.map;
    let p = &run.profile;
    match run.mode {
        Mode::Software => (),
        Mode::Native => {
            for i in 0..4 {
                let enabled =
                    p["enabled"][i] == true && (i >= 2 || run.device["shoulders"] == true);
                m.put(
                    4 + i * 4,
                    if enabled {
                        p["gains"][i].as_i64().unwrap_or(0) as i32
                    } else {
                        0
                    },
                );
            }
            m.put(
                20,
                (run.device["forceTriggers"] == true && p["triggerEffects"] == true).into(),
            );
            m.put(
                28,
                (p["touchEnabled"] == true) as i32 + 2 * (p["motionEnabled"] == true) as i32,
            );
        }
        Mode::Audio => {
            let bytes = config::settings(
                &run.device,
                p,
                run.status["playbackGeneration"]
                    .as_i64()
                    .unwrap_or_default() as i32,
                run.status["playbackGain"].as_i64().unwrap_or_default() as i32,
            );
            for (i, b) in bytes.as_chunks::<4>().0.iter().enumerate() {
                if i * 4 != abi::XBOX_SHORTCUT {
                    m.put(i * 4, i32::from_le_bytes(*b))
                }
            }
        }
    }
}
impl Session {
    fn current(&self) -> Option<std::sync::MutexGuard<'_, Run>> {
        self.0
            .as_ref()
            .map(|v| v.lock().unwrap_or_else(|e| e.into_inner()))
    }
    pub fn active(&self) -> bool {
        self.current().is_some_and(|r| r.link.is_some())
    }
    pub fn device(&self) -> Value {
        self.current()
            .filter(|r| r.link.is_some())
            .map_or(Value::Null, |r| r.device.clone())
    }
    pub fn status(&self) -> Value {
        let Some(run) = self.current() else {
            return idle();
        };
        let mut s = run.status.clone();
        if s["running"] == true {
            run.metrics.snapshot(&mut s)
        }
        s
    }
    pub fn stop(&self, expected: Option<Uuid>) -> Result<()> {
        let audio = {
            let Some(mut r) = self.current() else {
                ensure!(expected.is_none(), "会话已结束。");
                return Ok(());
            };
            if let Some(id) = expected {
                ensure!(
                    r.status["sessionId"] == id.to_string(),
                    "会话已切换，请刷新后重试。"
                )
            }
            let Some(link) = &r.link else { return Ok(()) };
            if let Some(event) = &link.stop {
                event.signal()
            } else {
                link.map.put(0, 1)
            }
            r.stop_at.get_or_insert_with(Instant::now);
            r.status["state"] = json!("stopping");
            r.status["running"] = json!(false);
            r.status["message"] = json!("正在等待输出进程确认清零。");
            if r.mode != Mode::Audio {
                r.status["dualSenseStage"] = json!(format!("{}-stopping", r.prefix()))
            }
            r.mode == Mode::Audio
        };
        if audio {
            let start = Instant::now();
            while self.active() {
                ensure!(
                    start.elapsed() < Duration::from_secs(15),
                    "未确认手柄退振，请重试停止或重新连接手柄。"
                );
                thread::sleep(Duration::from_millis(15));
            }
        }
        Ok(())
    }
    pub fn start(
        &mut self,
        app: &App,
        request: &Value,
        device: Value,
        profile: Value,
    ) -> Result<()> {
        ensure!(!self.active(), "请先停止当前会话。");
        let mode = if device.is_null() {
            Mode::Software
        } else if request["mode"] == "audio" {
            Mode::Audio
        } else {
            Mode::Native
        };
        let isolated =
            mode == Mode::Native && (app.opt.isolated || request["isolatePhysical"] == true);
        let mut status = idle();
        let id = Uuid::new_v4();
        status["sessionId"] = json!(id.to_string());
        status["workerActive"] = json!(true);
        status["state"] = json!("starting");
        status["message"] = json!("正在启动触觉会话…");
        status["dualSenseIsolation"] = json!(isolated);
        let pid = field(&device, "pid");
        let path = field(&device, "path");
        let host = std::process::id().to_string();
        let (mut command, link, gains) = if mode == Mode::Audio {
            config::validate(&profile)?;
            let response = field(&profile, "audioResponse");
            let native = matches!(response, "adaptive" | "rhythm" | "forza");
            ensure!(
                !native || device["nativeRhythm"] == true,
                "所选响应方式需要支持原生振动的鲲鹏手柄。"
            );
            ensure!(
                native || hardware::can_grip(&device, &profile),
                "连续模式需要唯一匹配的 XInput 手柄。"
            );
            let name = format!("KP70Studio_{}", id.simple());
            let mut cmd = hidden(engine());
            cmd.args(["--studio-calibration", &name, &host, pid, path]);
            if response == "adaptive" {
                let process = field(request, "audioProcessId");
                ensure!(
                    process.len() <= 32
                        && process.split_once(':').is_some_and(|(a, b)| a
                            .parse::<u32>()
                            .unwrap_or(0)
                            > 0
                            && b.parse::<u64>().unwrap_or(0) > 0),
                    "请先选择正在播放声音的游戏进程。"
                );
                cmd.args(["--adaptive-process", process]);
            } else {
                ensure!(
                    request["audioProcessId"].is_null(),
                    "音频响应方式已切换，请重新选择音源。"
                );
                if native {
                    cmd.arg(if response == "forza" {
                        "--forza-horizon-5"
                    } else {
                        "--native-rhythm"
                    });
                }
            }
            status["engine"] = json!(label(&device, &profile));
            let link = Link {
                map: Map::new(&name, abi::SETTINGS_SIZE)?,
                lock: Object::mutex(&format!("{name}_lock"))?.0,
                stop: Some(Object::event(&format!("{name}_stop"), true)?),
            };
            (
                cmd,
                link,
                config::read(&app.root, &Value::Null, "options")?["playbackGains"].clone(),
            )
        } else {
            let tool = app.opt.bridge.as_ref().context("未启用桥接。")?;
            let (control, fresh) = Object::mutex(r"Local\KunpengDS5.Control")?;
            ensure!(fresh, "另一个 DualSense 桥接仍在运行。");
            let software = mode == Mode::Software;
            let name = format!(
                r"Local\BTHaptics.Ds{}.v1.{}",
                if software { "Loopback" } else { "Native" },
                id.simple()
            );
            let map = Map::new(&name, 32)?;
            map.put(24, unsafe { GetTickCount() } as i32);
            let mut cmd = hidden(tool);
            cmd.args([
                if software {
                    "--web-loopback-v1"
                } else {
                    "--web-native-v1"
                },
                &name,
                &host,
                &platform::start_time()?.to_string(),
            ])
            .arg(tool.with_file_name("libVIIPER.dll"));
            if !software {
                if let Some(client) = hardware::usbip()
                    && let Some(folder) = client.parent()
                {
                    cmd.env(
                        "PATH",
                        format!(
                            "{};{}",
                            folder.display(),
                            env::var("PATH").unwrap_or_default()
                        ),
                    );
                }
                cmd.args([pid, path]);
            }
            cmd.arg(engine());
            if isolated {
                cmd.arg(if app.opt.cycle {
                    "--isolate-cycle"
                } else {
                    "--isolate"
                });
            }
            if profile["sticks"]["enabled"] == true {
                cmd.arg("--sticks").arg(profile["sticks"].to_string());
            }
            status["engine"] = json!(if software {
                "DualSense 桥接实验 · 软件回环"
            } else {
                "DualSense 桥接"
            });
            status["dualSenseStage"] = json!("starting");
            (
                cmd,
                Link {
                    map,
                    lock: control,
                    stop: None,
                },
                Value::Null,
            )
        };
        let run = Run {
            mode,
            link: Some(link),
            device,
            profile,
            gains,
            status,
            endpoint: String::new(),
            metrics: Telemetry::default(),
            stop_at: None,
            pulse: Instant::now(),
            closed: false,
            failure: String::new(),
            error: String::new(),
        };
        publish(&run);
        let child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .spawn()?;
        let root = app.root.clone();
        let shared = Arc::new(Mutex::new(run));
        self.0 = Some(shared.clone());
        thread::spawn(move || monitor(child, shared, root, id));
        Ok(())
    }
    pub fn save(
        &self,
        root: &Path,
        d: &Value,
        kind: &str,
        mut body: Value,
        requested: Option<&String>,
        session: Option<&String>,
    ) -> Result<Value> {
        if kind == "profile" {
            body = config::normalize(d, body);
            config::validate(&body)?;
        }
        let mut current = self.current();
        let active = current.as_deref_mut().filter(|r| r.link.is_some());
        if let Some(id) = session {
            ensure!(
                active.as_ref().is_some_and(|r| r.mode == Mode::Audio
                    && r.status["running"] == true
                    && r.status["sessionId"] == id.as_str()
                    && r.device["id"] == d["id"]
                    && requested.is_some()),
                "运行中的手柄或会话已改变。"
            );
        }
        let Some(r) = active.filter(|r| r.device["pid"] == d["pid"] && !d.is_null()) else {
            return config::write(root, d, kind, body);
        };
        ensure!(
            requested.is_some() && r.device["id"] == d["id"],
            "请先确认正在运行的同型号手柄。"
        );
        if (r.mode == Mode::Audio) != (kind == "profile") {
            return config::write(root, d, kind, body);
        }
        ensure!(r.stop_at.is_none(), "会话正在停止。");
        let link = r.link.as_ref().unwrap();
        let _guard = if r.mode == Mode::Audio {
            let a = field(&r.profile, "audioResponse");
            let b = field(&body, "audioResponse");
            let mixed =
                session.is_some() && [a, b].iter().all(|m| matches!(*m, "rhythm" | "adaptive"));
            ensure!(
                mixed
                    || (a == b
                        && (a != "adaptive" || r.profile["gamePreset"] == body["gamePreset"])),
                "请先停止触觉输出再切换响应方式或游戏。"
            );
            Some(link.lock.lock()?)
        } else {
            None
        };
        let saved = config::write(root, d, kind, body)?;
        r.profile = saved.clone();
        if r.mode == Mode::Audio {
            r.status["engine"] = json!(label(d, &saved));
            refresh_gain(&mut r.status, &r.endpoint, &saved, &r.gains, false);
        }
        publish(r);
        Ok(saved)
    }
    pub fn gain(&self, root: &Path, revision: Uuid, value: i32) -> Result<()> {
        let mut r = self.current().context("未启动音频会话。")?;
        let r = &mut *r;
        let link = r.link.as_ref().context("会话已结束。")?;
        ensure!(
            r.stop_at.is_none() && r.status["playbackRevision"] == revision.to_string(),
            "播放设备已切换，请重新调节。"
        );
        let key = field(&r.status, "playbackEndpoint").to_owned();
        ensure!(!key.is_empty(), "没有可用的播放设备。");
        let mut options = config::read(root, &Value::Null, "options")?;
        let gain = value.clamp(-24, 24);
        let gains = &mut options["playbackGains"];
        if let Some(m) = gains.as_object_mut() {
            m.retain(|k, _| !k.eq_ignore_ascii_case(&key))
        }
        if gain != 0 || key.starts_with("game-process:") {
            gains[key] = json!(gain)
        }
        let _guard = link.lock.lock()?;
        let saved = config::write(root, &Value::Null, "options", options)?;

        r.gains = saved["playbackGains"].clone();
        r.status["playbackGain"] = json!(gain);
        publish(r);
        Ok(())
    }
}
fn refresh_gain(s: &mut Value, endpoint: &str, p: &Value, gains: &Value, force: bool) {
    if endpoint.is_empty() {
        return;
    }
    let key = config::gain_key(endpoint, field(p, "gamePreset"));
    if force || s["playbackEndpoint"] != key {
        s["playbackRevision"] = json!(Uuid::new_v4().to_string());
        s["playbackGain"] = json!(config::playback_gain(gains, &key));
        s["playbackEndpoint"] = json!(key);
    }
}
impl Run {
    fn prefix(&self) -> &str {
        if self.mode == Mode::Software {
            "loopback"
        } else {
            "native"
        }
    }
    fn line(&mut self, line: &str) {
        if line == "BTH_LOOPBACK_CLOSED v1" {
            self.closed = true;
            return;
        }
        if line.contains("CLEAR_UNCONFIRMED") {
            self.failure = "未确认手柄退振和释放扳机，请重新连接。".into()
        }
        if self.stop_at.is_some() {
            return;
        }
        match line {
            "BTH_LOOPBACK_PULSE v1" => self.pulse = Instant::now(),
            "BTH_LOOPBACK_READY v1" => {
                self.pulse = Instant::now();
                self.status["state"] = json!("running");
                self.status["running"] = json!(true);
                self.status["padBound"] = json!(self.mode == Mode::Native);
                self.status["dualSenseStage"] = json!(format!("{}-ready", self.prefix()));
                self.status["message"] = json!(if self.mode == Mode::Software {
                    "软件回环已就绪。未连接虚拟或实体手柄。"
                } else if self.status["dualSenseIsolation"] == true {
                    "实体手柄已隔离，可启动游戏。"
                } else {
                    "原生输出已就绪，实体手柄仍可见，游戏可能收到重复输入。"
                });
            }
            "BTH_DS_ATTACH_RETRY" => {
                self.status["message"] = json!("正在重新连接 USB/IP 虚拟控制器…")
            }
            "AUDIO_RECONNECT" => {
                self.metrics = Telemetry::default();
                self.endpoint.clear();
                let before = std::mem::replace(&mut self.status, idle());
                for k in ["sessionId", "engine", "workerActive"] {
                    self.status[k] = before[k].clone()
                }
                self.status["state"] = json!("reconnecting");
                self.status["message"] = json!("正在重连播放设备…");
            }
            _ if line.starts_with("AUDIO_ENDPOINT ") => {
                let mut f = line[15..].splitn(3, '\t');
                if let (Some(g), Some(id), Some(name)) = (
                    f.next().and_then(|v| v.parse::<i32>().ok()),
                    f.next(),
                    f.next(),
                ) && g > 0
                {
                    self.endpoint = id.into();
                    self.status["playbackGeneration"] = json!(g);
                    self.status["playbackEndpointName"] = json!(if name.trim().is_empty() {
                        "Windows 默认播放设备"
                    } else {
                        name.trim()
                    });
                    refresh_gain(&mut self.status, id, &self.profile, &self.gains, true);
                    self.status["playbackGainPending"] = json!(true)
                }
            }
            _ => self
                .metrics
                .accept(line, &mut self.status, &self.profile, &self.device),
        }
    }
    fn tick(&mut self, start: Instant) -> Option<&'static str> {
        let link = self.link.as_ref()?;
        let isolated = self.status["dualSenseIsolation"] == true;
        if let Some(at) = self.stop_at {
            if at.elapsed().as_secs()
                >= if isolated {
                    45
                } else if self.mode == Mode::Audio {
                    10
                } else {
                    5
                }
            {
                return Some("输出进程退出超时，未确认清零。");
            }
        } else if self.mode != Mode::Audio {
            if self.status["running"] == true {
                if self.pulse.elapsed().as_secs() >= 2 {
                    return Some("桥接工作进程心跳中断，未确认清理。");
                }
            } else if start.elapsed().as_secs() >= if isolated { 45 } else { 16 } {
                return Some("虚拟手柄启动超时。");
            }
            link.map.put(24, unsafe { GetTickCount() } as i32);
        } else if self.status["playbackGainPending"] == true
            && let Ok(_guard) = link.lock.lock()
        {
            publish(self);
            self.status["playbackGainPending"] = json!(false);
        }
        None
    }
    fn finish(&mut self, success: bool, root: &Path) {
        let pending =
            self.status["dualSenseIsolation"] == true && root.join("isolation.json").exists();
        let ds = self.mode != Mode::Audio;
        let ok = success
            && !pending
            && self.failure.is_empty()
            && (!ds || (self.closed && self.stop_at.is_some()));
        let old = std::mem::replace(&mut self.status, idle());
        self.status["engine"] = old["engine"].clone();
        self.status["state"] = json!(if ok { "stopped" } else { "error" });
        if ds {
            self.status["dualSenseStage"] = json!(format!(
                "{}-{}",
                self.prefix(),
                if ok { "stopped" } else { "failed" }
            ))
        }
        self.status["message"] = json!(if pending {
            "隔离恢复尚未确认，请关闭 HidHide 配置窗口并重启完整版。"
        } else if ok {
            match self.mode {
                Mode::Software => "已确认软件回环退出。未操作任何手柄。",
                Mode::Audio => "已停止音频触觉。",
                Mode::Native => "桥接已关闭，输出进程已确认清零。",
            }
        } else if !self.failure.is_empty() {
            &self.failure
        } else {
            telemetry::describe(&self.error)
        });
        self.link = None;
    }
}
fn monitor(mut child: Child, shared: Arc<Mutex<Run>>, root: PathBuf, id: Uuid) {
    let start = Instant::now();
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let outputs: [Box<dyn Read + Send>; 2] = [Box::new(stdout), Box::new(stderr)];
    for (i, pipe) in outputs.into_iter().enumerate() {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send((i, line)).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let logs = root.join("logs");
    let _ = fs::create_dir_all(&logs);
    let mut log = fs::File::create(logs.join(format!("session-{id}.log"))).ok();
    let mut exit = None;
    let mut exited = Instant::now();
    loop {
        let message = rx.recv_timeout(Duration::from_millis(30));
        let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
        let drained = matches!(message, Err(mpsc::RecvTimeoutError::Disconnected));
        if let Ok((pipe, line)) = message {
            if let Some(f) = log.as_mut()
                && !matches!(
                    line.split(' ').next(),
                    Some(
                        "STUDIO" | "SOUND" | "D6" | "FH5" | "BRIDGE_LEVELS" | "BTH_LOOPBACK_PULSE"
                    )
                )
            {
                let _ = writeln!(f, "{:?} {line}", start.elapsed());
            }
            if pipe == 0 {
                r.line(&line)
            } else {
                r.error = line
            }
        }
        if exit.is_none()
            && let Ok(Some(code)) = child.try_wait()
        {
            exit = Some(code);
            exited = Instant::now()
        }
        if let Some(code) = exit {
            if drained || exited.elapsed().as_secs() >= 1 {
                r.finish(code.success(), &root);
                return;
            }
        } else if let Some(reason) = r.tick(start) {
            r.failure = reason.to_owned();
            r.status["state"] = json!("error");
            r.status["message"] = json!(reason);
            r.status["running"] = json!(false);
            r.stop_at.get_or_insert_with(Instant::now);
            let _ = child.kill();
        }
        drop(r);
        if drained {
            thread::sleep(Duration::from_millis(20))
        }
    }
}
