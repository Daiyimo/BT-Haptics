// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Owns only our relay worker, never the manually started external adapter.
use super::*;
use serde_json::json;
use std::sync::Mutex;
use std::{
    io::{BufRead, Write},
    process::{Child, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) fn valid_identity(s: &str) -> bool {
    s.len() <= 32
        && s.split_once(':').is_some_and(|(p, b)| {
            p.bytes().all(|v| v.is_ascii_digit())
                && b.bytes().all(|v| v.is_ascii_digit())
                && p.parse::<u32>().unwrap_or(0) > 0
                && b.parse::<u64>().unwrap_or(0) > 0
        })
}
fn fresh_state(id: &str, device: &str) -> Value {
    json!({"sessionId":id,"deviceId":device,"stage":"starting","receivedGroups":0})
}
fn accept_event(status: &mut Value, event: Value) {
    // Worker output is our protocol; unrecognized or late events never rearm.
    let stage = status["stage"].as_str().unwrap_or("").to_owned();
    let Some(kind) = event["event"].as_str() else {
        return;
    };
    match (kind, stage.as_str()) {
        ("pipes", "starting") => {
            let valid = |v: &Value| {
                v.as_str().is_some_and(|s| {
                    s.len() <= 100
                        && s.starts_with("BTHaptics-Apex-")
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            };
            if valid(&event["control"])
                && valid(&event["audio"])
                && event["control"] != event["audio"]
            {
                status["stage"] = json!("waiting-peer");
                status["control"] = event["control"].clone();
                status["audio"] = event["audio"].clone();
            } else {
                status["stage"] = json!("error");
            }
        }
        ("peer", "waiting-peer")
            if event["identity"].as_str().is_some_and(valid_identity)
                && event["image"].as_str().is_some_and(|v| {
                    !v.is_empty() && v.len() <= 32767 && !v.chars().any(char::is_control)
                }) =>
        {
            status["stage"] = json!("approve-peer");
            status["peerIdentity"] = event["identity"].clone();
            status["peerImage"] = event["image"].clone();
        }
        ("groups", "approving")
            if event["groups"]
                .as_array()
                .is_some_and(|a| !a.is_empty() && a.len() <= 2000) =>
        {
            status["stage"] = json!("select-groups");
            for key in ["groups", "providerId", "providerName", "capabilities"] {
                status[key] = event[key].clone();
            }
        }
        ("started", "selecting")
            if event["identity"].as_str().is_some_and(valid_identity)
                && event["mapping"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(r"Local\BTHaptics-Apex-") && s.len() <= 127) =>
        {
            status["stage"] = json!("ready");
            status["pcmPhase"] = json!("waiting");
            for key in [
                "mapping",
                "identity",
                "mode",
                "selectedGroupIds",
                "groupGains",
            ] {
                status[key] = event[key].clone();
            }
        }
        ("status", "ready") => {
            if matches!(
                event["pcmPhase"].as_str(),
                Some("waiting" | "active" | "silent" | "expired")
            ) {
                status["pcmPhase"] = event["pcmPhase"].clone();
            }
            for key in [
                "receivedGroups",
                "currentGroups",
                "validPackets",
                "stalePackets",
                "droppedSequence",
                "overlapPackets",
                "renderedBlocks",
                "renderedFrames",
                "overlapFrames",
                "staleFrames",
                "windowDroppedFrames",
                "expiredOutputFrames",
                "skippedTimelineFrames",
                "producerDroppedBlocks",
            ] {
                if let Some(n) = event[key].as_u64() {
                    status[key] = json!(n);
                }
            }
        }
        ("cleanup-unknown", _) => {
            status["cleanupUnknown"] = json!(true);
            status["stage"] = json!("error");
            status["mapping"] = Value::Null;
            status["identity"] = Value::Null;
        }
        ("stopped", _) if status["cleanupUnknown"] != true => {
            status["stage"] = json!("stopped");
            status["mapping"] = Value::Null;
            status["identity"] = Value::Null;
        }
        ("error", _) => {
            status["stage"] = json!("error");
            status["mapping"] = Value::Null;
            status["identity"] = Value::Null;
        }
        _ => {}
    }
}
fn finish_stdout(s: &mut Value) {
    if s["stage"] != "stopped" {
        s["stage"] = json!("error");
        s["cleanupUnknown"] = json!(true);
    }
    s["mapping"] = Value::Null;
    s["identity"] = Value::Null;
}

pub(crate) struct ProviderHost {
    child: Option<Child>,
    writer: Option<SyncSender<Vec<u8>>>,
    cancel_writer: Arc<AtomicBool>,
    reaped: Arc<AtomicBool>,
    state: Arc<Mutex<Value>>,
}
impl ProviderHost {
    pub(crate) fn start(device: &str, game: &str) -> Result<Self> {
        ensure!(
            valid_identity(game),
            config::invalid("请选择确定的游戏 PID 与创建时间。")
        );
        let id = Uuid::new_v4().to_string();
        let parent_identity = format!("{}:{}", std::process::id(), platform::start_time()?);
        let mut child = hidden(engine())
            .args(["--apex-provider-host", game, &parent_identity])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut input = child.stdin.take();
        let stdout = child.stdout.take().context("分轨宿主输出不可用")?;
        let state = Arc::new(Mutex::new(fresh_state(&id, device)));
        let (writer, rx) = mpsc::sync_channel::<Vec<u8>>(4);
        let cancel_writer = Arc::new(AtomicBool::new(false));
        let reaped = Arc::new(AtomicBool::new(false));
        let cancel = cancel_writer.clone();
        let writer_state = state.clone();
        thread::spawn(move || {
            while let Ok(mut payload) = rx.recv() {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let Some(input) = input.as_mut() else { break };
                payload.push(b'\n');
                if input.write_all(&payload).is_err() || input.flush().is_err() {
                    let mut st = writer_state.lock().unwrap_or_else(|e| e.into_inner());
                    st["stage"] = json!("error");
                    st["mapping"] = Value::Null;
                    st["identity"] = Value::Null;
                    st["cleanupUnknown"] = json!(true);
                    break;
                }
            }
        });
        let copy = state.clone();
        thread::spawn(move || {
            let mut reader = std::io::BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                let n = std::io::Read::by_ref(&mut reader)
                    .take(4 * 1024 * 1024 + 1)
                    .read_until(b'\n', &mut line);
                let Ok(n) = n else { break };
                if n == 0 || n > 4 * 1024 * 1024 || line.last() != Some(&b'\n') {
                    break;
                }
                let Ok(v) = serde_json::from_slice(&line) else {
                    break;
                };
                accept_event(&mut copy.lock().unwrap_or_else(|e| e.into_inner()), v);
            }
            let mut s = copy.lock().unwrap_or_else(|e| e.into_inner());
            finish_stdout(&mut s);
        });
        Ok(Self {
            child: Some(child),
            writer: Some(writer),
            cancel_writer,
            reaped,
            state,
        })
    }
    pub(crate) fn status(&self) -> Value {
        let mut status = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        status["relayReaped"] = json!(self.reaped.load(Ordering::Acquire));
        status
    }
    pub(crate) fn terminal(&mut self) -> bool {
        if !matches!(self.status()["stage"].as_str(), Some("stopped" | "error")) {
            return false;
        }
        if self
            .child
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|v| v.is_some()))
        {
            self.reaped.store(true, Ordering::Release);
        }
        self.reaped.load(Ordering::Acquire)
    }
    fn send(&mut self, id: &str, stage: &str, next: &str, value: Value) -> Result<()> {
        let payload = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            ensure!(
                st["sessionId"] == id && st["stage"] == stage,
                config::conflict("分轨宿主状态已变更。")
            );
            st["stage"] = json!(next);
            serde_json::to_vec(&value)?
        };
        let sent = self
            .writer
            .as_ref()
            .is_some_and(|writer| writer.try_send(payload).is_ok());
        if !sent {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st["stage"] = json!("error");
            st["mapping"] = Value::Null;
            st["identity"] = Value::Null;
            st["cleanupUnknown"] = json!(true);
            drop(st);
            self.stop();
            return Err(config::conflict("分轨宿主写队列已满或已关闭；不再重试。"));
        }
        Ok(())
    }
    pub(crate) fn approve(&mut self, id: &str, identity: &str) -> Result<()> {
        ensure!(
            valid_identity(identity) && self.status()["peerIdentity"] == identity,
            config::conflict("请核对并明确批准已连接提供端身份。")
        );
        self.send(
            id,
            "approve-peer",
            "approving",
            json!({"cmd":"approve","identity":identity}),
        )
    }
    pub(crate) fn select(
        &mut self,
        id: &str,
        mode: &str,
        ids: Vec<String>,
        gains: &Value,
    ) -> Result<()> {
        ensure!(
            matches!(mode, "independent" | "whole")
                && !ids.is_empty()
                && ids.len() <= 8
                && ids
                    .iter()
                    .all(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)),
            config::invalid("请选择 1 至 8 个有效真实PCM分组。")
        );
        let status = self.status();
        let groups = status["groups"].as_array().context("分组不可用")?;
        ensure!(
            ids.iter()
                .all(|id| groups.iter().any(|g| g["id"] == *id && g["hasPcm"] == true)),
            config::invalid("收到未登记的分组。")
        );
        let gains = if gains.is_null() {
            json!({})
        } else {
            gains.clone()
        };
        let map = gains
            .as_object()
            .context("分组增益须为已选组的整数百分比。")?;
        ensure!(
            map.len() <= ids.len()
                && map
                    .iter()
                    .all(|(key, value)| ids.contains(key)
                        && value.as_u64().is_some_and(|v| v <= 100)),
            config::invalid("分组增益与选中组不匹配，或超出0–100%。")
        );
        self.send(
            id,
            "select-groups",
            "selecting",
            json!({"cmd":"select","mode":mode,"groupIds":ids,"groupGains":gains}),
        )
    }
    pub(crate) fn bind(&mut self, id: &str) -> Result<()> {
        self.send(id, "ready", "ready", json!({"cmd":"bind"}))
    }
    pub(crate) fn stop(&mut self) {
        // Close own writer and discard outstanding queued commands. EOF
        // cancels waiting approval/capture and runs bounded host cleanup.
        if self.writer.is_none() {
            return;
        }
        self.cancel_writer.store(true, Ordering::Release);
        self.writer.take();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !matches!(st["stage"].as_str(), Some("stopped" | "error")) {
                st["stage"] = json!("stopping");
            }
            st["mapping"] = Value::Null;
            st["identity"] = Value::Null;
        }
        let Some(mut child) = self.child.take() else {
            return;
        };
        let state = self.state.clone();
        let reaped = self.reaped.clone();
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                if child.try_wait().is_ok_and(|x| x.is_some()) {
                    reaped.store(true, Ordering::Release);
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st["stage"] = json!("error");
                st["mapping"] = Value::Null;
                st["identity"] = Value::Null;
                st["cleanupUnknown"] = json!(true);
            }
            let _ = child.kill();
            let end = Instant::now() + Duration::from_millis(250);
            while Instant::now() < end {
                if child.try_wait().is_ok_and(|x| x.is_some()) {
                    reaped.store(true, Ordering::Release);
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            if child.try_wait().is_ok_and(|x| x.is_some()) {
                reaped.store(true, Ordering::Release);
            }
        });
    }
    pub(crate) fn wait_reaped(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.reaped.load(Ordering::Acquire) {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        self.reaped.load(Ordering::Acquire)
    }
}
impl Drop for ProviderHost {
    fn drop(&mut self) {
        self.stop();
    }
}

#[test]
fn status_never_rearms_from_late_or_wrong_stage() {
    let mut s = fresh_state("1", "d");
    accept_event(
        &mut s,
        json!({"event":"started","identity":"1:2","mapping":r"Local\BTHaptics-Apex-x"}),
    );
    assert_eq!(s["stage"], "starting");
    accept_event(
        &mut s,
        json!({"event":"pipes","control":"BTHaptics-Apex-x-control","audio":"BTHaptics-Apex-x-audio"}),
    );
    assert_eq!(s["stage"], "waiting-peer");
    accept_event(
        &mut s,
        json!({"event":"peer","identity":"12:34","image":"C:/synthetic.exe"}),
    );
    assert_eq!(s["stage"], "approve-peer");
    assert_eq!(s["peerImage"], "C:/synthetic.exe");
    accept_event(&mut s, json!({"event":"error"}));
    assert_eq!(s["stage"], "error");
    accept_event(&mut s, json!({"event":"peer","identity":"12:35"}));
    assert_eq!(s["stage"], "error");
}

pub(crate) fn stop_matching(provider: &Mutex<Option<ProviderHost>>, id: &str) {
    let mut slot = provider.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = slot.as_mut()
        && p.status()["sessionId"] == id
    {
        p.stop();
    }
}

#[test]
fn eof_is_never_proof_of_remote_cleanup() {
    for stage in ["starting", "ready", "stopping", "error"] {
        let mut s = fresh_state("1", "d");
        s["stage"] = json!(stage);
        finish_stdout(&mut s);
        assert_eq!(s["stage"], "error");
        assert_eq!(s["cleanupUnknown"], true);
    }
    let mut s = fresh_state("1", "d");
    s["stage"] = json!("stopping");
    accept_event(&mut s, json!({"event":"stopped"}));
    finish_stdout(&mut s);
    assert_eq!(s["stage"], "stopped");
    assert_ne!(s["cleanupUnknown"], true);
    let mut s = fresh_state("1", "d");
    accept_event(&mut s, json!({"event":"cleanup-unknown"}));
    accept_event(&mut s, json!({"event":"stopped"}));
    finish_stdout(&mut s);
    assert_eq!(s["stage"], "error");
    assert_eq!(s["cleanupUnknown"], true);
}
