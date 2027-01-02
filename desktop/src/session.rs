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
pub(crate) const ISOLATED_STOP_SECS: u64 = 105;
#[cfg(any(
    feature = "wireless-receiver-lab",
    feature = "wireless-receiver-process"
))]
pub(crate) mod receiver;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartKind {
    Ordinary,
    #[cfg(feature = "wireless-receiver-lab")]
    ReceiverValidation,
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    ReceiverProcess,
}
impl StartKind {
    fn receiver(self) -> bool {
        self != Self::Ordinary
    }
    fn receiver_process(self) -> bool {
        #[cfg(all(
            feature = "wireless-receiver-process",
            not(feature = "wireless-receiver-lab")
        ))]
        {
            self == Self::ReceiverProcess
        }
        #[cfg(not(all(
            feature = "wireless-receiver-process",
            not(feature = "wireless-receiver-lab")
        )))]
        {
            let _ = self;
            false
        }
    }
    fn receiver_limit(self) -> Duration {
        Duration::from_secs(if self.receiver_process() {
            crate::flydigi_lease::RECEIVER_PROCESS_MAX_SECS
        } else {
            crate::flydigi_lease::RECEIVER_VALIDATION_MAX_SECS
        })
    }
}
mod diagnostics;
mod receiver_startup;
mod telemetry;
use diagnostics::Diagnostics;
use telemetry::Telemetry;
pub(super) fn field<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}
fn idle() -> Value {
    json!({"state":"stopped","message":"","engine":"音频引擎 · 自动选择","running":false,"padBound":false,"dialogueUnavailable":false,
 "playbackEndpoint":"","playbackEndpointName":"","playbackGainPending":false,"playbackGeneration":0,"playbackGain":0,
 "playbackRevision":null,"sourceMode":"custom","inputLevel":0,"shoulderLeft":0,"shoulderRight":0,"gripLeft":0,"gripRight":0,
 "triggerLeft":0,"triggerRight":0,"triggerState":"左 待机  ·  右 待机","history":[],"sessionId":null,
 "outputRefreshRateHz":null,"virtualReportRateHz":null,"historyDurationSeconds":0,"dualSenseStage":null,"motionTelemetry":null,
 "dualSenseAudioWarning":false,"workerActive":false,"diagnostics":null,"diagnosticsV1":null,"sound":null,"lightbar":null,"dualSenseIsolation":false})
}
#[derive(Default)]
pub struct Session {
    #[cfg(feature = "wireless-receiver-lab")]
    receiver_pending: Option<receiver::Pending>,
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    receiver_process_pending: Option<receiver::ProcessGrant>,
    run: Option<Arc<Mutex<Run>>>,
    save: Mutex<()>,
}
#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Audio,
    Software,
    Native,
}
struct Link {
    map: Map,
    lock: Arc<Object>,
    stop: Option<Object>,
}
struct FlydigiLease {
    map: Map,
}
impl FlydigiLease {
    fn new(name: &str, token: u64, parent_birth: u64) -> Result<Self> {
        Self::new_for_route(name, token, parent_birth, false)
    }
    fn new_for_route(
        name: &str,
        token: u64,
        parent_birth: u64,
        receiver_process: bool,
    ) -> Result<Self> {
        use crate::flydigi_lease as schema;
        let valid = if receiver_process {
            #[cfg(all(
                feature = "wireless-receiver-process",
                not(feature = "wireless-receiver-lab")
            ))]
            {
                schema::valid_receiver_process_name(name)
            }
            #[cfg(not(all(
                feature = "wireless-receiver-process",
                not(feature = "wireless-receiver-lab")
            )))]
            {
                false
            }
        } else {
            schema::valid_name(name)
        };
        ensure!(
            valid && token != 0 && parent_birth != 0,
            "飞智直接握把 lease 标识无效。"
        );
        let lease = Self {
            map: Map::new(name, schema::SIZE)?,
        };
        // Immutable identity and generation, published exactly once before spawn.
        // Only the atomic tick is refreshed thereafter; INVALID is terminal.
        lease.map.put(schema::MAGIC_OFFSET, schema::MAGIC as i32);
        lease
            .map
            .put(schema::VERSION_OFFSET, schema::VERSION as i32);
        lease.put_u64(schema::TOKEN_OFFSET, token);
        lease.put_u64(schema::PARENT_BIRTH_OFFSET, parent_birth);
        lease.map.put(schema::ENDPOINT_GENERATION_OFFSET, 1);
        lease.refresh(unsafe { GetTickCount() });
        lease
            .map
            .put(schema::STATE_OFFSET, schema::STATE_ACTIVE as i32);
        Ok(lease)
    }
    fn put_u64(&self, offset: usize, value: u64) {
        self.map.put(offset, value as i32);
        self.map.put(offset + 4, (value >> 32) as i32);
    }
    fn refresh(&self, tick: u32) {
        self.map
            .put(crate::flydigi_lease::HOST_TICK_OFFSET, tick as i32);
    }
    fn invalidate(&self, _tick: u32) {
        self.map.put(
            crate::flydigi_lease::STATE_OFFSET,
            crate::flydigi_lease::STATE_INVALID as i32,
        );
    }
}
impl Link {
    fn audio(name: &str) -> Result<Self> {
        Ok(Self {
            map: Map::new(name, abi::SETTINGS_SIZE)?,
            lock: Arc::new(Object::mutex(&format!("{name}_lock"))?.0),
            stop: Some(Object::event(&format!("{name}_stop"), true)?),
        })
    }
    fn write_audio(&self, bytes: &[u8]) {
        for (i, b) in bytes.as_chunks::<4>().0.iter().enumerate() {
            if i * 4 != abi::XBOX_SHORTCUT {
                self.map.put(i * 4, i32::from_le_bytes(*b))
            }
        }
    }
}
struct Run {
    start_kind: StartKind,
    direct_lease: Option<FlydigiLease>,
    mix: Option<Link>,
    mix_audio: Option<Value>,
    mix_gain: Option<(i32, i32)>,
    mode: Mode,
    link: Option<Link>,
    held_control: Option<Arc<Object>>,
    device: Value,
    profile: Value,
    profile_version: u64,
    flags: (bool, bool, bool),
    gains: Value,
    status: Value,
    endpoint: String,
    metrics: Telemetry,
    stop_at: Option<Instant>,
    pulse: Instant,
    closed: bool,
    failure: String,
    error: String,
    cleanup: String,
    diag: Diagnostics,
    diag_rises: [u32; 6],
    diag_feedback: [(u8, &'static str, bool); 2],
}
fn label(device: &Value, p: &Value) -> &'static str {
    if device["brand"] == "flydigi" {
        if p["flydigiInputSource"] == "telemetry" {
            return "Rust · 飞智 APEX 5 遥测双握把";
        }
        return "Rust · 飞智 APEX 5 双握把音频";
    }
    match field(p, "audioResponse") {
        "adaptive" => "Rust · 自适应游戏触觉",
        "forza" => "Rust · Forza 遥测",
        "rhythm" if device["shoulders"] == true => "Rust · 六通道节奏",
        "rhythm" => "Rust · 四通道节奏",
        _ => "Rust · XInput",
    }
}

// The Flydigi worker is a separate engine entry: it carries the physical
// container explicitly and never receives the Betong native/rhythm flags.
#[allow(clippy::too_many_arguments)]
fn flydigi_worker_args(
    name: &str,
    host: &str,
    pid: &str,
    path: &str,
    container: &str,
    lease_name: &str,
    token: &str,
    parent_birth: &str,
) -> Vec<String> {
    vec![
        "--flydigi-direct-grip-v2".into(),
        name.into(),
        host.into(),
        pid.into(),
        path.into(),
        container.into(),
        lease_name.into(),
        token.into(),
        parent_birth.into(),
    ]
}

// The saved intent and this start request must agree. A preset title is never
// an authorization to capture the full Windows mix.
fn valid_playback_endpoint(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && value.bytes().all(|b| b.is_ascii_graphic())
}

pub(crate) fn requested_audio_scope(
    device: &Value,
    profile: &Value,
    request: &Value,
) -> Result<&'static str> {
    let explicit = profile["audioSourceExplicit"] == true;
    let response = field(profile, "audioResponse");
    let adapter = profile["adapterInput"] == true && config::source_mode(profile) == "custom";
    let scope = if device["brand"] == "flydigi" {
        match field(profile, "flydigiInputSource") {
            "system" if explicit => "system",
            "process" => "process",
            "rear" => "rear",
            "apex-ring" => "apex-ring",
            "telemetry" => "telemetry",
            _ => {
                return Err(config::invalid(
                    "请先明确选择飞智音源；不会自动采集全电脑声音。",
                ));
            }
        }
    } else if matches!(field(profile, "flydigiInputSource"), "rear" | "apex-ring") {
        ensure!(
            device["nativeRhythm"] == true
                && device["direct"] == true
                && matches!(response, "rhythm" | "adaptive")
                && config::source_mode(profile) == "custom"
                && !adapter
                && !explicit,
            config::invalid("专用PCM来源需要已识别的北通原生触觉设备和明确来源。")
        );
        if field(profile, "flydigiInputSource") == "rear" {
            "rear"
        } else {
            "apex-ring"
        }
    } else if response == "forza" {
        ensure!(
            !adapter,
            config::conflict("遥测与外部适配器不能同时作为音源。")
        );
        "telemetry"
    } else if adapter {
        ensure!(
            matches!(response, "rhythm" | "adaptive"),
            config::invalid("外部适配器仅支持节奏/自适应管线。")
        );
        "adapter"
    } else if !explicit && matches!(response, "adaptive" | "rhythm") {
        "process"
    } else if explicit {
        "system"
    } else {
        return Err(config::invalid(
            "请先明确选择全电脑声音；当前连续握把模式不支持指定进程。",
        ));
    };
    ensure!(
        field(request, "audioSourceScope") == scope,
        config::conflict("音源选择已变更，请重新核对后启动。")
    );
    let target = field(request, "audioProcessId");
    let process_valid = target.len() <= 32
        && target.split_once(':').is_some_and(|(a, b)| {
            a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
                && a.parse::<u32>().unwrap_or(0) > 0
                && b.parse::<u64>().unwrap_or(0) > 0
        });
    ensure!(
        if scope == "process" {
            process_valid
        } else {
            request["audioProcessId"].is_null()
        },
        config::invalid("请先选择有效音频进程，或在其他音源中移除进程目标。")
    );
    ensure!(
        scope == "rear"
            || (request["rearEndpointId"].is_null() && request["rearChannelMask"].is_null()),
        config::invalid("其他来源不得携带后置PCM目标。")
    );
    ensure!(
        scope == "apex-ring"
            || (request["apexMappingName"].is_null() && request["apexProducerIdentity"].is_null()),
        config::invalid("其他来源不得携带分轨提供端目标。")
    );
    ensure!(
        scope == "telemetry"
            || (request["telemetryFormat"].is_null()
                && request["telemetryPort"].is_null()
                && request["telemetrySenderPort"].is_null()),
        config::invalid("其他来源不得携带遥测目标。")
    );
    let endpoint_present = !request["audioEndpointId"].is_null();
    if scope == "system" && device["brand"] != "flydigi" {
        ensure!(
            !endpoint_present
                || request["audioEndpointId"]
                    .as_str()
                    .is_some_and(valid_playback_endpoint),
            config::invalid("请选择有效的播放设备端点。")
        );
    } else {
        ensure!(
            !endpoint_present,
            config::invalid("播放设备端点仅适用于普通音频的显式全电脑声音。")
        );
    }
    if matches!(scope, "rear" | "apex-ring") {
        flydigi_source_args(profile, request)?;
    }
    if scope == "telemetry"
        && (device["brand"] == "flydigi"
            || ["telemetryFormat", "telemetryPort", "telemetrySenderPort"]
                .iter()
                .any(|&k| !request[k].is_null()))
    {
        let mut typed = profile.clone();
        typed["flydigiInputSource"] = json!("telemetry");
        flydigi_source_args(&typed, request)?;
    }
    Ok(scope)
}

// Mutually exclusive, exact source arguments. Never turn a missing target into system playback.
fn flydigi_source_args(profile: &Value, request: &Value) -> Result<Vec<String>> {
    let source = profile["flydigiInputSource"].as_str().unwrap_or("");
    let process = field(request, "audioProcessId");
    let rear = field(request, "rearEndpointId");
    let mask = request["rearChannelMask"].as_u64();
    let no_ring = request["apexMappingName"].is_null() && request["apexProducerIdentity"].is_null();
    let no_telemetry = request["telemetryFormat"].is_null()
        && request["telemetryPort"].is_null()
        && request["telemetrySenderPort"].is_null();
    let tf = field(request, "telemetryFormat");
    let tp = request["telemetryPort"].as_u64();
    let tsp = request["telemetrySenderPort"].as_u64();
    let valid_telemetry = matches!(tf, "fh5" | "fh6" | "fm-sled" | "fm-dash")
        && tp.is_some_and(|p| {
            (1024..=65535).contains(&p) && !(tf == "fh6" && (5200..=5300).contains(&p))
        })
        && tsp.is_some_and(|p| p <= 65535);
    let mapping = field(request, "apexMappingName");
    let producer = field(request, "apexProducerIdentity");
    let valid_mapping = mapping.encode_utf16().count() <= 127
        && mapping.strip_prefix(r"Local\").is_some_and(|v| {
            !v.is_empty()
                && v.trim() == v
                && !v.chars().any(|c| c.is_control() || matches!(c, '\\' | '/'))
        });
    let producer_identity = producer
        .split_once(':')
        .filter(|_| producer.len() <= 32)
        .and_then(|(a, b)| {
            if !a.bytes().all(|c| c.is_ascii_digit()) || !b.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            a.parse::<u32>()
                .ok()
                .zip(b.parse::<u64>().ok())
                .filter(|(pid, birth)| *pid > 0 && *birth > 0)
        });
    let no_process = request["audioProcessId"].is_null();
    let no_rear = request["rearEndpointId"].is_null() && request["rearChannelMask"].is_null();
    let valid_process = process.len() <= 32
        && process.split_once(':').is_some_and(|(a, b)| {
            a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
                && a.parse::<u32>().unwrap_or(0) > 0
                && b.parse::<u64>().unwrap_or(0) > 0
        });
    let valid_rear =
        !rear.is_empty() && rear.len() <= 256 && rear.bytes().all(|b| b.is_ascii_graphic());
    match source {
        "system"
            if profile["audioSourceExplicit"] == true
                && no_telemetry
                && no_process
                && no_rear
                && no_ring =>
        {
            Ok(vec!["system".into()])
        }
        "process" if no_telemetry && valid_process && no_rear && no_ring => {
            Ok(vec!["process".into(), process.into()])
        }
        "rear"
            if no_telemetry
                && no_ring
                && no_process
                && valid_rear
                && matches!(mask, Some(0x33 | 0x603))
                && config::source_mode(profile) == "custom" =>
        {
            Ok(vec![
                "rear".into(),
                rear.into(),
                format!("{:x}", mask.unwrap()),
            ])
        }
        "apex-ring"
            if no_telemetry
                && no_process
                && no_rear
                && valid_mapping
                && producer_identity.is_some()
                && config::source_mode(profile) == "custom" =>
        {
            let (pid, birth) = producer_identity.unwrap();
            Ok(vec![
                "apex-ring".into(),
                mapping.into(),
                pid.to_string(),
                birth.to_string(),
            ])
        }
        "telemetry"
            if no_process
                && no_rear
                && no_ring
                && valid_telemetry
                && config::source_mode(profile) == "custom" =>
        {
            Ok(vec![
                "telemetry".into(),
                tf.into(),
                tp.unwrap().to_string(),
                tsp.unwrap().to_string(),
            ])
        }
        _ => Err(config::invalid(
            "飞智触觉来源与选定目标不匹配。请明确选择来源；不会回退到系统声音。",
        )),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DsRoute {
    pub policy: Option<crate::capability::Policy>,
    pub use_game_force: bool,
    pub use_game_pulse: bool,
    pub game_owns_triggers: bool,
    pub audio_can_drive_triggers: bool,
    pub effective_motion: bool,
    pub effective_touch: bool,
    pub pulse_emulation_open: bool,
    pub static_audio_channels: [bool; 3],
    pub audio_channels: [bool; 3],
}

pub(crate) fn ds_policy(device: &Value) -> Option<crate::capability::Policy> {
    let pid = crate::capability::parse_pid(field(device, "pid"))?;
    crate::capability::lookup_identity(pid, field(device, "path")).map(|entry| entry.policy)
}

pub(crate) fn ds_route_with_pulse(
    device: &Value,
    profile: &Value,
    audio: Option<&Value>,
    pulse_open: bool,
) -> DsRoute {
    let policy = ds_policy(device);
    let use_game_force =
        policy.is_some_and(|p| p.game_force()) && profile["triggerEffects"] == true;
    let pulse_emulation_open = policy == Some(crate::capability::Policy::R4) && pulse_open;
    let use_game_pulse = pulse_emulation_open && profile["triggerVibration"] == true;
    let game_owns_triggers = use_game_force || use_game_pulse;
    let effective_motion =
        policy.is_some_and(|p| p.motion_capable()) && profile["motionEnabled"] == true;
    let effective_touch = profile["touchEnabled"] == true;
    let static_audio_channels = match (audio, policy) {
        (Some(audio), Some(policy)) => {
            let shoulder = policy.shoulders() && audio["shoulder"] == true;
            let grip = audio["grip"] == true && audio["audioGrip"] == true;
            let trigger_flag = if field(audio, "audioResponse") == "adaptive" {
                audio["adaptiveTriggers"] == true
            } else {
                audio["trigger"] == true
            };
            let trigger = policy.audio_triggers() && trigger_flag;
            [shoulder, grip, trigger]
        }
        _ => [false, false, false],
    };
    let audio_channels = [
        static_audio_channels[0],
        static_audio_channels[1],
        static_audio_channels[2] && !game_owns_triggers,
    ];
    DsRoute {
        policy,
        use_game_force,
        use_game_pulse,
        game_owns_triggers,
        audio_can_drive_triggers: profile["audioVibration"] == true && audio_channels[2],
        effective_motion,
        effective_touch,
        pulse_emulation_open,
        static_audio_channels,
        audio_channels,
    }
}

pub(crate) fn ds_route(device: &Value, profile: &Value, audio: Option<&Value>) -> DsRoute {
    let pulse = crate::capability::parse_pid(field(device, "pid"))
        .and_then(|pid| crate::capability::lookup_identity(pid, field(device, "path")))
        .is_some_and(|entry| {
            entry.policy == crate::capability::Policy::R4
                && crate::capability::pulse_emulation_enabled(entry.pid)
        });
    ds_route_with_pulse(device, profile, audio, pulse)
}

fn ds_reason_message(reason: &str) -> &'static str {
    match reason {
        "unsupported_product" => "当前设备还没有可用的 DS 输出方案",
        "session_attached" => "请先停止当前桥接，等待手柄重新出现",
        "ambiguous_device" => "同型号请只连接一只，再刷新",
        "control_unavailable" => "退出北通智控，检查 USB 或接收器，再刷新",
        "input_unavailable" => "切至 XInput 模式并唤醒手柄",
        "standby" => "手动唤醒手柄后刷新",
        _ => "设备信息无效或当前不可用，请刷新设备后重试",
    }
}

pub(crate) fn ds_device_error(device: &Value, isolate: bool) -> Option<String> {
    let pid = field(device, "pid");
    let Some(entry) = crate::capability::parse_pid(pid)
        .and_then(|pid| crate::capability::lookup_identity(pid, field(device, "path")))
    else {
        return Some(ds_reason_message("unsupported_product").into());
    };
    let ds = &device["dsBridge"];
    let pulse_open = entry.policy == crate::capability::Policy::R4
        && crate::capability::pulse_emulation_enabled(entry.pid);
    let consistent = ds["version"] == 1
        && ds["policy"] == entry.policy.as_str()
        && ds["shoulders"] == entry.shoulders()
        && ds["triggerKind"] == entry.trigger_kind().as_str()
        && ds["pulseEmulation"] == pulse_open
        && ds["motion"] == entry.motion_capable()
        && ds["isolation"] == entry.isolation_capable()
        && ds["eligible"] == true
        && ds["reason"].is_null();
    if !consistent {
        let reason = ds["reason"].as_str();
        return Some(match reason {
            Some(reason) if reason != "unsupported_product" => ds_reason_message(reason).into(),
            _ => "请刷新设备或更新到最新版本。".into(),
        });
    }
    if device["input"] != true
        || device["access"] != "ready"
        || device["direct"] != true
        || device["nativeRhythm"] != true
        || device["sessionAttached"] == true
        || !crate::hardware::supported(field(device, "path"))
            .is_some_and(|supported| supported.eq_ignore_ascii_case(pid))
    {
        return Some("设备信息无效或当前不可用，请刷新设备后重试。".into());
    }
    if isolate && !entry.isolation_capable() {
        return Some(
            "isolation_unsupported：当前设备不支持实体手柄隔离，请关闭隔离后重试。".into(),
        );
    }
    None
}

// Combined mode listens to default playback. It never replaces the saved
// process, adapter or telemetry configuration used by standalone audio.
fn mix_settings(device: &Value, audio: &Value, route: &DsRoute) -> Result<Vec<u8>> {
    let mut p = audio.clone();
    if !matches!(field(&p, "audioResponse"), "adaptive" | "rhythm") {
        p["audioResponse"] = json!("rhythm");
    }
    p["adapterInput"] = json!(false);
    if !route.static_audio_channels[0] {
        p["shoulder"] = json!(false);
    }
    if !route.static_audio_channels[1] {
        p["grip"] = json!(false);
        p["audioGrip"] = json!(false);
    }
    if !route.static_audio_channels[2] {
        p["trigger"] = json!(false);
        p["adaptiveTriggers"] = json!(false);
    }
    let bytes = config::settings(device, &p, 0, 0)?;
    ensure!(
        bytes[abi::SHOULDER] != 0 || bytes[abi::GRIP] != 0 || bytes[abi::TRIGGER] != 0,
        config::invalid("请在音频震动页开启握把，或关闭游戏扳机控制后重试。")
    );
    Ok(bytes)
}

fn publish(run: &Run) -> Result<()> {
    let Some(link) = &run.link else { return Ok(()) };
    let m = &link.map;
    let p = &run.profile;
    match run.mode {
        Mode::Software => (),
        Mode::Native => {
            let route = ds_route(&run.device, &run.profile, run.mix_audio.as_ref());
            for i in 0..4 {
                let available = i >= 2 || route.policy.is_some_and(|policy| policy.shoulders());
                let enabled = p["enabled"][i] == true && available;
                m.put(
                    4 + i * 4,
                    if enabled {
                        p["gains"][i].as_i64().unwrap_or(0) as i32
                    } else {
                        0
                    },
                );
            }
            m.put(20, route.game_owns_triggers.into());
            m.put(
                28,
                route.effective_touch as i32
                    + 2 * route.effective_motion as i32
                    + 4 * (p["nativePriority"] == true) as i32,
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
            )?;
            link.write_audio(&bytes);
        }
    }
    Ok(())
}
impl Session {
    fn current(&self) -> Option<std::sync::MutexGuard<'_, Run>> {
        self.run
            .as_ref()
            .map(|v| v.lock().unwrap_or_else(|e| e.into_inner()))
    }
    pub fn active(&self) -> bool {
        self.current().is_some_and(|r| r.link.is_some())
    }
    pub(crate) fn receiver_process_active(&self) -> bool {
        self.current()
            .is_some_and(|r| r.link.is_some() && r.start_kind.receiver_process())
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
        if run.start_kind.receiver() {
            receiver_startup::snapshot(&mut s, unsafe { GetTickCount() });
        }
        if s["running"] == true {
            run.metrics.snapshot(&mut s);
        }
        let snapshot = run.diag.snapshot();
        if !snapshot.is_null() {
            s["diagnosticsV1"] = snapshot;
        }
        s
    }
    pub fn diagnostics(&self) -> Value {
        self.status()
            .get("diagnosticsV1")
            .cloned()
            .unwrap_or(Value::Null)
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
            if let Some(lease) = &r.direct_lease {
                lease.invalidate(unsafe { GetTickCount() });
            }
            if let Some(event) = r.mix.as_ref().and_then(|mix| mix.stop.as_ref()) {
                event.signal();
            }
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
            let run = &mut *r;
            run.metrics.reset_levels(&mut run.status);
            run.diag.reset();
            run.mode == Mode::Audio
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
    // Stop only the session the caller observed on this device. An observed
    // idle state or a mismatched session id must not stop another tab's
    // session; a different controller model does not block this switch.
    pub fn prepare_grip_switch(&self, device: &Value, expected: Option<Uuid>) -> Result<()> {
        let current = self.current();
        let Some(r) = current.as_deref().filter(|r| r.link.is_some()) else {
            ensure!(expected.is_none(), "会话已改变，请刷新后重试。");
            return Ok(());
        };
        if r.device["pid"] != device["pid"] {
            return Ok(());
        }
        ensure!(
            r.device["id"] == device["id"],
            "同型号的另一台手柄正在运行，请先停止会话再切换此设备的配置。"
        );
        let current_id = Uuid::parse_str(r.status["sessionId"].as_str().unwrap_or_default()).ok();
        ensure!(
            expected.is_some() && expected == current_id,
            "会话已改变，请刷新后重试。"
        );
        let stop_budget = if r.status["dualSenseIsolation"] == true {
            ISOLATED_STOP_SECS + 5
        } else {
            15
        };
        drop(current);
        self.stop(expected)?;
        let started = Instant::now();
        while self.active() {
            ensure!(
                started.elapsed() < Duration::from_secs(stop_budget),
                "未能确认当前会话已停止，原配置未改动。"
            );
            thread::sleep(Duration::from_millis(15));
        }
        ensure!(
            self.status()["state"] == "stopped",
            "未能确认手柄退振和释放扳机，原配置未改动，请重新连接手柄。"
        );
        Ok(())
    }
    pub fn start(
        &mut self,
        app: &App,
        request: &Value,
        device: Value,
        profile: Value,
    ) -> Result<()> {
        self.start_inner(app, request, device, profile, StartKind::Ordinary)
    }
    fn start_inner(
        &mut self,
        app: &App,
        request: &Value,
        device: Value,
        profile: Value,
        start_kind: StartKind,
    ) -> Result<()> {
        #[cfg(feature = "wireless-receiver-lab")]
        {
            self.receiver_pending = None;
        }
        #[cfg(all(
            feature = "wireless-receiver-process",
            not(feature = "wireless-receiver-lab")
        ))]
        {
            self.receiver_process_pending = None;
        }
        ensure!(!self.active(), "请先停止当前会话。");
        ensure!(
            !crate::isolation_pending(&app.root),
            "{}",
            crate::ISOLATION_RECOVERY_BLOCKED
        );
        // A finished run keeps its terminal diagnostics readable, but starting
        // a new session must not inherit results from another device/session.
        let finished = self
            .run
            .as_ref()
            .is_some_and(|run| run.lock().unwrap_or_else(|e| e.into_inner()).link.is_none());
        if finished {
            self.run = None;
        }
        let mode = if device.is_null() {
            Mode::Software
        } else if request["mode"] == "audio" {
            Mode::Audio
        } else {
            Mode::Native
        };
        let audio_scope = if mode == Mode::Audio {
            if !start_kind.receiver() {
                config::start_guard(&device, &profile)?;
            } else if start_kind.receiver_process() {
                #[cfg(all(
                    feature = "wireless-receiver-process",
                    not(feature = "wireless-receiver-lab")
                ))]
                receiver::process_profile_guard(&device, &profile)?;
                ensure!(
                    field(request, "audioSourceScope") == "process",
                    config::invalid("无线日用候选仅支持选定进程。")
                );
            } else {
                ensure!(
                    device["receiverGrip"]["identityCandidate"] == true
                        && device["directGripCandidate"] == false
                        && device["gripContinuous"] == true
                        && config::source_mode(&profile) == "custom"
                        && matches!(field(&profile, "flydigiInputSource"), "system" | "process")
                        && profile["grip"] == true
                        && profile["audioGrip"] == true
                        && profile["trigger"] == false
                        && profile["shoulder"] == false
                        && profile["adapterInput"] != true
                        && profile["adaptiveTriggers"] != true,
                    config::invalid("无线实验仅支持本次确认的双握把音源。")
                );
            }
            Some(requested_audio_scope(&device, &profile, request)?)
        } else {
            if mode == Mode::Native && profile["audioVibration"] == true {
                ensure!(
                    profile["audioSourceExplicit"] == true
                        && field(request, "audioSourceScope") == "ds-system",
                    config::invalid(
                        "DualSense 附加音频包含全电脑声音，请先明确授权；原生 DS 触觉可单独使用。"
                    )
                );
            }
            None
        };
        ensure!(
            request["audioEndpointId"].is_null()
                || (mode == Mode::Audio
                    && audio_scope == Some("system")
                    && device["brand"] != "flydigi"),
            config::invalid("播放设备端点仅适用于普通音频的显式全电脑声音。")
        );
        let isolated =
            mode == Mode::Native && (app.opt.isolated || request["isolatePhysical"] == true);
        if mode == Mode::Native
            && let Some(message) = ds_device_error(&device, isolated)
        {
            return Err(anyhow::anyhow!("{message}"));
        }
        let mut status = idle();
        let id = Uuid::new_v4();
        status["sessionId"] = json!(id.to_string());
        status["workerActive"] = json!(true);
        status["state"] = json!("starting");
        status["message"] = json!("正在启动触觉会话…");
        status["dualSenseIsolation"] = json!(isolated);
        if mode == Mode::Audio {
            status["sourceMode"] = json!(config::source_mode(&profile));
        }
        let pid = field(&device, "pid");
        let path = field(&device, "path");
        let host = std::process::id().to_string();
        let mut mix = None;
        let mut mix_audio = None;
        let mut direct_lease = None;
        ensure!(
            mode == Mode::Audio
                && (device["brand"] == "flydigi"
                    || matches!(audio_scope, Some("rear" | "apex-ring" | "telemetry")))
                || (request["rearEndpointId"].is_null()
                    && request["rearChannelMask"].is_null()
                    && request["apexMappingName"].is_null()
                    && request["apexProducerIdentity"].is_null()
                    && request["telemetryFormat"].is_null()
                    && request["telemetryPort"].is_null()
                    && request["telemetrySenderPort"].is_null()),
            config::invalid("此设备或模式不支持后置 PCM／外部实时混音来源。")
        );
        let (mut command, link, gains) = if mode == Mode::Audio {
            config::validate(&profile)?;
            let response = field(&profile, "audioResponse");
            let native = matches!(response, "adaptive" | "rhythm" | "forza");
            let flydigi = device["brand"] == "flydigi";
            ensure!(
                !native || device["nativeRhythm"] == true,
                config::invalid("所选响应方式需要支持原生振动的鲲鹏手柄。")
            );
            ensure!(
                !flydigi || (!native && response == "continuous"),
                config::invalid(
                    "飞智 APEX 5 仅支持双握把连续音频；节奏、自适应、遥测与全感模式均不可用。"
                )
            );
            ensure!(
                native || start_kind.receiver() || hardware::can_grip(&device, &profile),
                "连续模式需要唯一匹配的 XInput 手柄。"
            );
            let name = if start_kind.receiver_process() {
                format!(
                    "{}{}",
                    crate::flydigi_lease::RECEIVER_PROCESS_SESSION_PREFIX,
                    id.simple()
                )
            } else if flydigi {
                format!("APEX5Studio_{}", id.simple())
            } else {
                format!("KP70Studio_{}", id.simple())
            };
            let mut cmd = hidden(engine());
            if flydigi {
                ensure!(
                    pid.eq_ignore_ascii_case("2501")
                        && device["provider"] == "flydigi"
                        && device["gripContinuous"] == true
                        && (start_kind.receiver()
                            || (device["directGripCandidate"] == true
                                && hardware::direct_grip_ready(&device))),
                    config::invalid(
                        "飞智 APEX 5 有线直接 HID 候选未通过重新扫描；请重新检测手柄。"
                    )
                );
                status["directGripRuntime"] = json!("starting");
                status["directGripOwnerVerified"] = json!(false);
                status["directGripContinuousVerified"] = json!(false);
                status["directGripMaxLevel"] = json!(if start_kind.receiver() { 26 } else { 64 });
                if start_kind.receiver_process() {
                    status["receiverProcess"] = json!(true);
                    status["receiverMaxSeconds"] = json!(900);
                    status["receiverRemainingSeconds"] = json!(900);
                    status["message"] = json!(
                        "无线日用候选：正在准备当前音源和手柄；出现活动确认提示后再反复转动左摇杆。最多15分钟、26/255。"
                    );
                } else if start_kind.receiver() {
                    status["receiverValidation"] = json!(true);
                    status["message"] = json!(
                        "无线受控验证：正在准备当前音源和手柄；出现活动确认提示后再反复转动左摇杆。最多30秒，强度不超过26/255。"
                    );
                }
                status["directGripClear"] = json!("pending");
                let container = device["containerId"]
                    .as_str()
                    .filter(|value| {
                        value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    .context("飞智 APEX 5 缺少稳定的物理容器标识，已拒绝启动。")?;
                let source_args = flydigi_source_args(&profile, request)?;
                status["flydigiRequestedSource"] = json!(&source_args[0]);
                let lease_prefix = if start_kind.receiver_process() {
                    #[cfg(all(
                        feature = "wireless-receiver-process",
                        not(feature = "wireless-receiver-lab")
                    ))]
                    {
                        crate::flydigi_lease::RECEIVER_PROCESS_LEASE_PREFIX
                    }
                    #[cfg(not(all(
                        feature = "wireless-receiver-process",
                        not(feature = "wireless-receiver-lab")
                    )))]
                    {
                        unreachable!()
                    }
                } else {
                    crate::flydigi_lease::PREFIX
                };
                let lease_name = format!("{lease_prefix}{}", id.simple());
                let mut token = id.as_u128() as u64;
                if token == 0 {
                    token = 1;
                }
                let parent_birth = platform::start_time()?;
                direct_lease = Some(if start_kind.receiver_process() {
                    FlydigiLease::new_for_route(&lease_name, token, parent_birth, true)?
                } else {
                    FlydigiLease::new(&lease_name, token, parent_birth)?
                });
                let mut args = match start_kind {
                    StartKind::Ordinary => flydigi_worker_args(
                        &name,
                        &host,
                        pid,
                        path,
                        container,
                        &lease_name,
                        &format!("{token:016x}"),
                        &parent_birth.to_string(),
                    ),
                    #[cfg(feature = "wireless-receiver-lab")]
                    StartKind::ReceiverValidation => receiver::worker_args(
                        &name,
                        &host,
                        &device,
                        &lease_name,
                        token,
                        parent_birth,
                    ),
                    #[cfg(all(
                        feature = "wireless-receiver-process",
                        not(feature = "wireless-receiver-lab")
                    ))]
                    StartKind::ReceiverProcess => receiver::process_worker_args(
                        &name,
                        &host,
                        &device,
                        &lease_name,
                        token,
                        parent_birth,
                        field(request, "audioProcessId"),
                    ),
                };
                if !start_kind.receiver_process() {
                    args.extend(source_args);
                }
                cmd.args(args);
            } else {
                cmd.args(["--studio-calibration", &name, &host, pid, path]);
            }
            if !flydigi {
                match audio_scope {
                    Some("process") => {
                        cmd.args(["--adaptive-process", field(request, "audioProcessId")]);
                    }
                    Some("rear" | "apex-ring") => {
                        let source_args = flydigi_source_args(&profile, request)?;
                        cmd.arg(if source_args[0] == "rear" {
                            "--native-rear"
                        } else {
                            "--native-apex-ring"
                        });
                        cmd.args(&source_args[1..]);
                    }
                    Some("telemetry") => {
                        if request["telemetryFormat"].is_string() {
                            let mut typed = profile.clone();
                            typed["flydigiInputSource"] = json!("telemetry");
                            let args = flydigi_source_args(&typed, request)?;
                            cmd.arg("--native-forza").args(&args[1..]);
                            status["nativeTelemetryFormat"] = request["telemetryFormat"].clone();
                            status["nativeTelemetryPort"] = request["telemetryPort"].clone();
                        } else {
                            cmd.arg("--forza-horizon-5");
                            status["nativeTelemetryFormat"] = json!("fh5");
                            status["nativeTelemetryPort"] = json!(5300);
                        }
                    }
                    Some("adapter") => {
                        cmd.arg("--native-rhythm");
                    }
                    Some("system") if native => {
                        cmd.arg("--native-rhythm");
                        if let Some(endpoint) = request["audioEndpointId"].as_str() {
                            cmd.args(["--native-endpoint", endpoint]);
                        }
                    }
                    Some("system") => {
                        if let Some(endpoint) = request["audioEndpointId"].as_str() {
                            cmd.args(["--audio-endpoint", endpoint]);
                        }
                    }
                    _ => return Err(config::invalid("不支持的北通音源。")),
                }
            }
            if audio_scope == Some("process") {
                status["gameTargetIdentity"] = request["audioProcessId"].clone();
            }
            status["audioSourceScope"] = json!(audio_scope);
            status["engine"] = json!(label(&device, &profile));
            let link = Link::audio(&name)?;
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
            cmd.env_remove("BT_DS_AUDIO_MAP");
            let mut gains = Value::Null;
            if !software && profile["audioVibration"] == true {
                let audio = config::read(&app.root, &device, "profile")?;
                let route = ds_route(&device, &profile, Some(&audio));
                ensure!(
                    route.audio_channels.iter().any(|enabled| *enabled),
                    config::invalid("请在音频震动页开启握把，或关闭游戏扳机控制后重试。")
                );
                let name = format!("KP70Studio_{}", id.simple());
                let link = Link::audio(&name)?;
                link.write_audio(&mix_settings(&device, &audio, &route)?);
                cmd.env("BT_DS_AUDIO_MAP", name);
                mix = Some(link);
                mix_audio = Some(audio);
                status["dualSenseAudio"] = json!("starting");
                gains = config::read(&app.root, &Value::Null, "options")?["playbackGains"].clone();
            }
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
            if let Some(game) = request["dsGameProcessId"].as_str() {
                ensure!(
                    mode == Mode::Native && parse_game_identity(game).is_some(),
                    config::invalid("DualSense 游戏进程身份无效。")
                );
                cmd.arg("--game-process").arg(game);
                status["dsGameBound"] = json!(true);
                status["gameTargetIdentity"] = json!(game);
            } else {
                status["dsGameBound"] = json!(false);
            }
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
            cmd.arg("--data-dir")
                .arg(app.root.to_string_lossy().into_owned());
            status["engine"] = json!(if software {
                "DualSense 桥接实验 · 软件回环"
            } else {
                "DualSense 桥接"
            });
            status["dualSenseStage"] = json!("starting");
            status["audioSourceScope"] = json!(if mix.is_some() {
                "ds-system"
            } else {
                "ds-native"
            });
            (
                cmd,
                Link {
                    map,
                    lock: Arc::new(control),
                    stop: None,
                },
                gains,
            )
        };
        let flags = if mode == Mode::Audio {
            config::audio_flags(&device, &profile)?
        } else {
            Default::default()
        };
        let run = Run {
            start_kind,
            direct_lease,
            mix_gain: None,
            mix,
            mix_audio,
            mode,
            link: Some(link),
            held_control: None,
            device,
            profile,
            profile_version: 0,
            flags,
            gains,
            status,
            endpoint: String::new(),
            metrics: Telemetry::default(),
            stop_at: None,
            pulse: Instant::now(),
            closed: false,
            failure: String::new(),
            error: String::new(),
            cleanup: String::new(),
            diag: Diagnostics::new(&id.to_string(), diagnostics::enabled()),
            diag_rises: [0; 6],
            diag_feedback: [(0, "none", false); 2],
        };
        publish(&run)?;
        if diagnostics::enabled() {
            command.env("BT_HAPTICS_DIAGNOSTICS", "1");
        }
        // Reserve the monitor thread before a child can acquire a device.
        let root = app.root.clone();
        let managed = field(request, "managedProviderSessionId").to_owned();
        let provider = Arc::clone(&app.provider);
        let shared = Arc::new(Mutex::new(run));
        let watch = shared.clone();
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("session-monitor".into())
            .spawn(move || {
                if let Ok(child) = rx.recv() {
                    monitor(child, watch, root, id);
                }
                if !managed.is_empty() {
                    crate::apex_provider::stop_matching(&provider, &managed);
                }
            })?;
        let child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .spawn()?;
        if let Err(mpsc::SendError(mut child)) = tx.send(child) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("无法启动输出监控。");
        }
        self.run = Some(shared);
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
        } else if kind == "dualsense" {
            body = config::dualsense(body)?;
        }
        // Serialize configuration writes without holding the run lock across
        // disk I/O, so the bridge lease and session monitor keep running.
        let _op = self.save.lock().unwrap_or_else(|e| e.into_inner());
        struct Target {
            shared: Arc<Mutex<Run>>,
            session_id: Value,
            device_id: Value,
            profile_version: u64,
            mode: Mode,
            lock: Option<Arc<Object>>,
        }
        let target = {
            let Some(shared) = self.run.clone() else {
                ensure!(session.is_none(), "运行中的手柄或会话已改变。");
                return config::write(root, d, kind, body);
            };
            let current = shared.lock().unwrap_or_else(|e| e.into_inner());
            let active = Some(&*current).filter(|r| r.link.is_some());
            if let Some(id) = session {
                ensure!(
                    active.is_some_and(|r| r.mode == Mode::Audio
                        && r.status["running"] == true
                        && r.status["sessionId"] == id.as_str()
                        && r.device["id"] == d["id"]
                        && requested.is_some()),
                    "运行中的手柄或会话已改变。"
                );
            }
            let Some(r) = active.filter(|r| r.device["pid"] == d["pid"] && !d.is_null()) else {
                drop(current);
                return config::write(root, d, kind, body);
            };
            ensure!(
                requested.is_some() && r.device["id"] == d["id"],
                "请先确认正在运行的同型号手柄。"
            );
            if (r.mode == Mode::Audio) != (kind == "profile") {
                drop(current);
                return config::write(root, d, kind, body);
            }
            ensure!(
                !r.start_kind.receiver(),
                "受控无线验证期间不允许修改配置，请先停止。"
            );
            ensure!(r.stop_at.is_none(), "会话正在停止。");
            if r.mode == Mode::Native {
                ensure!(
                    (body["audioVibration"] == true) == r.mix.is_some(),
                    "请先停止 DualSense 兼容再切换音频震动。"
                );
                if kind == "dualsense" && r.mix.is_some() {
                    let old = ds_route(&r.device, &r.profile, r.mix_audio.as_ref());
                    let new = ds_route(&r.device, &body, r.mix_audio.as_ref());
                    if old.game_owns_triggers != new.game_owns_triggers {
                        ensure!(
                            r.mix_audio.is_some(),
                            "请先停止 DualSense 兼容再切换游戏扳机控制。"
                        );
                        ensure!(
                            new.audio_channels.iter().any(|enabled| *enabled),
                            config::invalid("请在音频震动页开启握把，或关闭游戏扳机控制后重试。")
                        );
                    }
                }
            }
            if r.mode == Mode::Audio {
                let external = |p: &Value| match field(p, "flydigiInputSource") {
                    "rear" => 1,
                    "apex-ring" => 2,
                    _ => 0,
                };
                ensure!(
                    external(&r.profile) == external(&body),
                    config::conflict("请先停止当前会话再切换实际PCM来源。")
                );
                if r.device["brand"] == "flydigi" {
                    // A different DSP style starts a new envelope generation;
                    // direct API/preset saves must obey the same stop guard.
                    let style = |p: &Value| p["flydigiGripStyle"] == "rich";
                    fn source(p: &Value) -> &str {
                        p["flydigiInputSource"].as_str().unwrap_or("system")
                    }
                    ensure!(
                        source(&r.profile) == source(&body),
                        config::conflict("请先停止当前会话再切换飞智音频来源。")
                    );
                    ensure!(
                        style(&r.profile) == style(&body),
                        config::conflict("请先停止飞智音频会话再切换握把层次风格。")
                    );
                }
                ensure!(
                    (r.profile["audioSourceExplicit"] == true)
                        == (body["audioSourceExplicit"] == true)
                        && (r.profile["adapterInput"] == true) == (body["adapterInput"] == true)
                        && r.profile["gamePreset"] == body["gamePreset"],
                    config::conflict("请先停止会话再切换音源或游戏。")
                );
                let a = field(&r.profile, "audioResponse");
                let b = field(&body, "audioResponse");
                let mixed = session.is_some()
                    && r.status["audioSourceScope"] == "process"
                    && [a, b].iter().all(|m| matches!(*m, "rhythm" | "adaptive"));
                ensure!(
                    mixed
                        || (a == b
                            && (a != "adaptive" || r.profile["gamePreset"] == body["gamePreset"])),
                    "请先停止触觉输出再切换响应方式或游戏。"
                );
                ensure!(
                    config::source_mode(&r.profile) == config::source_mode(&body),
                    "请先停止触觉输出再切换来源模式。"
                );
            }
            Target {
                shared: shared.clone(),
                session_id: r.status["sessionId"].clone(),
                device_id: r.device["id"].clone(),
                profile_version: r.profile_version,
                mode: r.mode,
                lock: (r.mode == Mode::Audio).then(|| r.link.as_ref().unwrap().lock.clone()),
            }
        };
        // Reserve the engine settings slot before persisting, but release the
        // run lock first so slow storage never blocks the monitor lease.
        let _slot = match &target.lock {
            Some(lock) => Some(lock.lock()?),
            None => None,
        };
        let saved = config::write(root, d, kind, body)?;
        let mut current = target.shared.lock().unwrap_or_else(|e| e.into_inner());
        let same_session = self
            .run
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(v, &target.shared))
            && current.link.is_some()
            && current.stop_at.is_none()
            && current.status["sessionId"] == target.session_id
            && current.device["id"] == target.device_id
            && current.profile_version == target.profile_version
            && current.mode == target.mode;
        if !same_session {
            bail!("运行中的会话已改变，配置已保存但未应用到当前会话。");
        }
        let run = &mut *current;
        run.profile = saved.clone();
        run.profile_version = run.profile_version.wrapping_add(1);
        if run.mode == Mode::Audio {
            run.flags = config::audio_flags(&run.device, &run.profile)?;
            run.status["engine"] = json!(label(&run.device, &saved));
            run.status["sourceMode"] = json!(config::source_mode(&saved));
            refresh_gain(
                &mut run.status,
                &run.device,
                &run.endpoint,
                &saved,
                &run.gains,
                false,
            );
        }
        publish(run)?;
        if run.mode == Mode::Audio {
            run.metrics
                .refresh(&mut run.status, &run.profile, run.flags);
        }
        Ok(saved)
    }
    pub fn gain(&self, root: &Path, revision: Uuid, value: i32) -> Result<()> {
        let _op = self.save.lock().unwrap_or_else(|e| e.into_inner());
        let shared = self.run.clone().context("未启动音频会话。")?;
        let (lock, key, endpoint_label) = {
            let r = shared.lock().unwrap_or_else(|e| e.into_inner());
            let link = r.link.as_ref().context("会话已结束。")?;
            ensure!(
                r.mode == Mode::Audio
                    && !r.start_kind.receiver()
                    && r.status["flydigiRequestedSource"] != "telemetry"
                    && r.stop_at.is_none()
                    && r.status["playbackRevision"] == revision.to_string(),
                "播放设备已切换，请重新调节。"
            );
            let label = field(&r.status, "playbackEndpoint").to_owned();
            let key = config::scoped_gain_key(
                &r.device,
                field(&r.status, "audioSourceScope"),
                &r.endpoint,
                field(&r.profile, "gamePreset"),
            )
            .context("无法确认当前设备的独立增益配置。")?;
            ensure!(!key.is_empty(), "没有可用的播放设备。");
            (link.lock.clone(), key, label)
        };
        let _slot = lock.lock()?;
        let mut options = config::read(root, &Value::Null, "options")?;
        let gain = value.clamp(-24, 24);
        let gains = &mut options["playbackGains"];
        if let Some(m) = gains.as_object_mut() {
            m.retain(|k, _| !k.eq_ignore_ascii_case(&key))
        }
        if gain != 0 {
            gains[key.clone()] = json!(gain)
        }
        let saved = config::write(root, &Value::Null, "options", options)?;
        let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            self.run.as_ref().is_some_and(|v| Arc::ptr_eq(v, &shared))
                && r.link.is_some()
                && r.stop_at.is_none()
                && r.mode == Mode::Audio
                && r.status["flydigiRequestedSource"] != "telemetry"
                && r.status["playbackRevision"] == revision.to_string()
                && r.status["playbackEndpoint"] == endpoint_label
                && config::scoped_gain_key(
                    &r.device,
                    field(&r.status, "audioSourceScope"),
                    &r.endpoint,
                    field(&r.profile, "gamePreset")
                )
                .as_deref()
                    == Some(key.as_str()),
            "播放设备已切换，请重新调节。"
        );
        let run = &mut *r;
        run.gains = saved["playbackGains"].clone();
        run.status["playbackGain"] = json!(gain);
        publish(run)?;
        Ok(())
    }
}
pub(crate) fn parse_game_identity(value: &str) -> Option<(u32, u64)> {
    if value.len() > 32 {
        return None;
    }
    let (pid, birth) = value.split_once(':')?;
    if !pid.bytes().chain(birth.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((
        pid.parse::<u32>().ok().filter(|v| *v > 0)?,
        birth.parse::<u64>().ok().filter(|v| *v > 0)?,
    ))
}
fn refresh_gain(
    s: &mut Value,
    device: &Value,
    endpoint: &str,
    p: &Value,
    gains: &Value,
    force: bool,
) {
    if s["flydigiRequestedSource"] == "telemetry" {
        s["playbackEndpoint"] = json!(endpoint);
        s["playbackRevision"] = Value::Null;
        s["playbackGain"] = json!(0);
        s["playbackGeneration"] = json!(0);
        s["playbackGainPending"] = json!(false);
        return;
    }
    if endpoint.is_empty() {
        return;
    }
    let key = config::gain_key(endpoint, field(p, "gamePreset"));
    if force || s["playbackEndpoint"] != key {
        s["playbackRevision"] = json!(Uuid::new_v4().to_string());
        let scoped = config::scoped_gain_key(
            device,
            field(s, "audioSourceScope"),
            endpoint,
            field(p, "gamePreset"),
        );
        s["playbackGain"] = json!(
            scoped
                .as_deref()
                .map_or(0, |key| config::playback_gain(gains, key))
        );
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
    // Receiver-process stderr is a fault channel, and the independent owner
    // also publishes explicit terminal-fault controls on stdout. This latch
    // is independent of stop_at and remains valid while both pipes drain
    // after child exit. Do not lose the first real fault to a normal STOP.
    fn receiver_process_fault(&mut self, text: &str) {
        let text = sanitize_error(text);
        if text.is_empty() {
            return;
        }
        if receiver_error_code(&text, "FLYDIGI_GRIP_CLEAR_UNCONFIRMED") {
            self.status["directGripClear"] = json!("unconfirmed");
            self.diag.record(
                "engine",
                "writeOk",
                None,
                None,
                "unconfirmed",
                Some("clear_unconfirmed"),
            );
        }
        if self.error.is_empty() {
            self.error = text;
        }
        if self.failure.is_empty() {
            self.failure = if receiver_error_code(&self.error, "FLYDIGI_GRIP_CLEAR_UNCONFIRMED") {
                "无线握把归零提交未确认，请确认手柄已停止，必要时断开或关机。".into()
            } else if self.error.contains("FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED") {
                "无线握把独立监测的终态未确认，已终止本次会话；请重新确认设备。".into()
            } else if self.error.starts_with("FLYDIGI_RECEIVER_WATCHDOG_STOP")
                || self.error.starts_with("FLYDIGI_RECEIVER_MONITOR_STOP")
                || self.error.starts_with("FLYDIGI_RECEIVER_TERMINAL_FAULT")
            {
                "无线手柄身份或输入监测异常，已终止本次会话，请重新确认设备。".into()
            } else if matches!(
                self.error.as_str(),
                "AUDIO_RECONNECT" | "AUDIO_CAPTURE_ERROR"
            ) {
                "无线候选音源已中断，请重新授权，不会自动重连。".into()
            } else if let Some(message) =
                receiver_startup::failure_message(&self.error, &mut self.status)
            {
                message.to_owned()
            } else {
                telemetry::describe(&self.error).to_owned()
            };
        }
        if let Some(lease) = &self.direct_lease {
            lease.invalidate(unsafe { GetTickCount() });
        }
        if let Some(stop) = self.link.as_ref().and_then(|l| l.stop.as_ref()) {
            stop.signal();
        }
        self.stop_at.get_or_insert_with(Instant::now);
        self.status["running"] = json!(false);
        self.status["state"] = json!("stopping");
    }
    fn receiver_process_clear(&mut self, next: &str) {
        let before = self.status["directGripClear"].as_str().unwrap_or("pending");
        if next == "unconfirmed"
            || before == "unconfirmed"
            || (matches!(before, "written" | "no-output") && before != next)
        {
            self.status["directGripClear"] = json!("unconfirmed");
            self.receiver_process_fault("FLYDIGI_GRIP_CLEAR_UNCONFIRMED: terminal USB zero evidence missing or contradictory");
        } else {
            self.status["directGripClear"] = json!(next);
        }
    }
    fn line(&mut self, line: &str) {
        if self.start_kind.receiver() && line.starts_with("FLYDIGI_RECEIVER_STARTUP_STAGE ") {
            // Progress only: no READY, no lease extension, no revival after STOP.
            if self.stop_at.is_none() && self.status["state"] == "starting" {
                receiver_startup::handle_stage(line, &mut self.status);
            }
            return;
        }
        if self.start_kind.receiver_process() {
            // Exact protocol messages only. A health/metric/ordinary log
            // mentioning a fault code does not become a terminal report.
            if let Some(next) = match line {
                "FLYDIGI_GRIP_CLEAR_OK" => Some("written"),
                "FLYDIGI_GRIP_NO_OUTPUT" => Some("no-output"),
                "FLYDIGI_GRIP_CLEAR_UNCONFIRMED" => Some("unconfirmed"),
                _ => None,
            } {
                self.receiver_process_clear(next);
                return;
            }
            for prefix in [
                "FLYDIGI_RECEIVER_TERMINAL_FAULT",
                "FLYDIGI_RECEIVER_OUTPUT_END",
            ] {
                if let Some(tail) = line.strip_prefix(prefix)
                    && tail.chars().next().is_none_or(char::is_whitespace)
                {
                    // Terminal fault is independent from the transfer's
                    // USB-clear proof. Only an actual CLEAR_UNCONFIRMED
                    // error code invalidates that proof.
                    let reason = tail.trim_start();
                    if receiver_error_code(reason, "FLYDIGI_GRIP_CLEAR_UNCONFIRMED") {
                        self.status["directGripClear"] = json!("unconfirmed");
                    }
                    if prefix == "FLYDIGI_RECEIVER_TERMINAL_FAULT" {
                        self.receiver_process_fault(line);
                    } else {
                        self.receiver_process_fault(if reason.is_empty() {
                            prefix
                        } else {
                            reason
                        });
                    }
                    return;
                }
            }
        }
        // Wired / DS ready signals are not evidence of a live receiver. Only the
        // dedicated readiness pair can publish running; ordinary telemetry is
        // displayed after that point but cannot select a different pipeline.
        if self.start_kind.receiver() && (line.starts_with("BTH_") || line == "XBOX_MIX_READY") {
            return;
        }
        if self.start_kind.receiver() && matches!(line, "AUDIO_RECONNECT" | "AUDIO_CAPTURE_ERROR") {
            if self.start_kind.receiver_process() {
                self.receiver_process_fault(line);
                return;
            }
            self.failure = "无线验证的音源已中断，请重新授权，不会自动重连。".into();
            if let Some(lease) = &self.direct_lease {
                lease.invalidate(unsafe { GetTickCount() });
            }
            if let Some(stop) = self.link.as_ref().and_then(|l| l.stop.as_ref()) {
                stop.signal();
            }
            self.stop_at.get_or_insert_with(Instant::now);
            self.status["running"] = json!(false);
            self.status["state"] = json!("stopping");
            return;
        }
        self.observe(line);
        if line == "BTH_LOOPBACK_GAME_EXITED v1" && self.status["dsGameBound"] == true {
            self.status["dsGameExited"] = json!(true);
        }
        if line == "BTH_LOOPBACK_CLOSED v1" {
            self.closed = true;
            return;
        }
        if self.start_kind.receiver() || self.device["directGripCandidate"] == true {
            match line {
                "FLYDIGI_GRIP_CLEAR_OK" => {
                    self.status["directGripClear"] = json!("written");
                    return;
                }
                "FLYDIGI_GRIP_NO_OUTPUT" => {
                    self.status["directGripClear"] = json!("no-output");
                    return;
                }
                "FLYDIGI_GRIP_CLEAR_UNCONFIRMED" => {
                    self.status["directGripClear"] = json!("unconfirmed");
                }
                _ => {}
            }
        }
        if !self.start_kind.receiver_process() && line.contains("CLEAR_UNCONFIRMED") {
            self.failure = if self.device["brand"] == "flydigi" {
                "未确认飞智手柄马达已停止，请重新连接。".into()
            } else {
                "未确认手柄退振和释放扳机，请重新连接。".into()
            }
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
            line if line.starts_with("FLYDIGI_TELEMETRY ")
                && self.status["flydigiRequestedSource"] == "telemetry" =>
            {
                let mut p = line.split_ascii_whitespace();
                p.next();
                if let (Some(phase), Some(ok), Some(bad), None) =
                    (p.next(), p.next(), p.next(), p.next())
                    && matches!(phase, "waiting" | "active" | "race-off" | "stale")
                    && let (Ok(ok), Ok(bad)) = (ok.parse::<u64>(), bad.parse::<u64>())
                {
                    self.status["flydigiTelemetry"] = json!({"phase":phase,"accepted":ok,"rejected":bad,"localOnly":true,"processAuthenticated":false});
                }
            }
            "FLYDIGI_RECEIVER_VALIDATION_READY"
                if self.start_kind.receiver() && !self.start_kind.receiver_process() =>
            {
                self.status["receiverIdentityChecked"] = json!(true);
            }
            "FLYDIGI_RECEIVER_PROCESS_READY" if self.start_kind.receiver_process() => {
                self.status["receiverIdentityChecked"] = json!(true);
            }
            "READY" if self.start_kind.receiver() => {
                if self.status["receiverIdentityChecked"] != true || !self.failure.is_empty() {
                    self.failure = "无线握把引擎未提供当前会话的独立接收器就绪证据。".into();
                    return;
                }
                self.status["state"] = json!("running");
                self.status["running"] = json!(true);
                self.status["padBound"] = json!(true);
                self.status["directGripRuntime"] = json!("ready");
                self.status["directGripOwnerVerified"] = json!(true);
                self.status["receiverStartupPhase"] = json!("ready");
                self.status["receiverStartupTick"] = Value::Null;
                self.status["flydigiEffectiveSource"] =
                    self.status["flydigiRequestedSource"].clone();
                self.status["message"] = if self.start_kind.receiver_process() {
                    json!(
                        "无线双握把日用候选 · 仅指定进程 · 最多15分钟 · 26/255；长时实机验收待完成。"
                    )
                } else {
                    json!("无线双握把限幅验证中：最多 30 秒、26/255。非持续触觉实感验收。")
                };
                self.pulse = Instant::now();
            }
            "READY" if self.device["directGripCandidate"] == true => {
                self.status["state"] = json!("running");
                self.status["running"] = json!(true);
                self.pulse = Instant::now();
                self.status["padBound"] = json!(true);
                self.status["directGripRuntime"] = json!("ready");
                self.status["flydigiEffectiveSource"] =
                    self.status["flydigiRequestedSource"].clone();
                self.status["directGripOwnerVerified"] = json!(true);
                self.status["directGripContinuousVerified"] = json!(false);
                self.status["directGripMaxLevel"] = json!(64);
                self.status["message"] = if self.status["flydigiRequestedSource"] == "telemetry" {
                    json!(
                        "飞智双握把公开UDP遥测已启动；非音频、非进程认证，仅等待明确格式的本机数据。"
                    )
                } else {
                    json!(
                        "飞智 APEX 5 双握把连续音频已就绪（仅握把 2 位置；机械扳机/DS/全感仍锁定；25% 兼容硬上限；持续音频物理验收待确认）。"
                    )
                };
            }
            "BTH_DS_ATTACH_RETRY" => {
                self.status["message"] = json!("正在重新连接 USB/IP 虚拟控制器…")
            }
            "DS_AUDIO_RECONNECT" | "DS_AUDIO_ERROR" if self.mix.is_some() => {
                self.mix_gain = None;
                self.status["dualSenseAudio"] = json!(if line == "DS_AUDIO_ERROR" {
                    "error"
                } else {
                    "reconnecting"
                });
                self.status["dualSenseAudioLevel"] = json!(0);
            }
            _ if line.starts_with("DS_AUDIO_LEVEL ") && self.mix.is_some() => {
                if let Ok(level) = line[15..].parse::<u8>() {
                    self.status["dualSenseAudioLevel"] = json!(level.min(100));
                }
            }
            _ if line.starts_with("DS_AUDIO_ENDPOINT ") && self.mix.is_some() => {
                let mut parts = line[18..].splitn(3, '\t');
                if let (Some(generation), Some(id), Some(_)) = (
                    parts.next().and_then(|g| g.parse::<i32>().ok()),
                    parts.next(),
                    parts.next(),
                ) {
                    self.mix_gain = Some((
                        generation,
                        config::scoped_gain_key(&self.device, "ds-system", id, "")
                            .as_deref()
                            .map_or(0, |key| config::playback_gain(&self.gains, key)),
                    ));
                }
            }
            "AUDIO_RECONNECT" => {
                if self.status["state"] != "reconnecting" {
                    self.pulse = Instant::now();
                }
                self.metrics = Telemetry::default();
                self.diag.reset();
                self.diag_rises = [0; 6];
                self.diag_feedback = [(0, "none", false); 2];
                self.endpoint.clear();
                let before = std::mem::replace(&mut self.status, idle());
                for k in [
                    "sessionId",
                    "engine",
                    "workerActive",
                    "sourceMode",
                    "audioSourceScope",
                    "flydigiRequestedSource",
                    "gameTargetIdentity",
                ] {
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
                    // A new playback endpoint invalidates every earlier level,
                    // sound summary and diagnostic sample.
                    self.metrics.reset_levels(&mut self.status);
                    self.status["playbackGeneration"] = json!(g);
                    self.status["playbackEndpointName"] = json!(if name.trim().is_empty() {
                        "Windows 默认播放设备"
                    } else {
                        name.trim()
                    });
                    refresh_gain(
                        &mut self.status,
                        &self.device,
                        id,
                        &self.profile,
                        &self.gains,
                        true,
                    );
                    self.status["playbackGainPending"] =
                        json!(self.status["flydigiRequestedSource"] != "telemetry")
                }
            }
            _ => self.metrics.accept_for(
                line,
                &mut self.status,
                &self.profile,
                self.flags,
                &self.device,
            ),
        }
    }
    fn observe(&mut self, line: &str) {
        if !self.diag.enabled() {
            return;
        }
        let (key, args) = line.split_once(' ').unwrap_or((line, ""));
        let field = |name: &str| {
            args.split_whitespace()
                .find_map(|token| token.strip_prefix(name))
        };
        let num = |name: &str| field(name).and_then(|value| value.parse::<i64>().ok());
        let count = |key: &str| num(key).unwrap_or_default().clamp(0, i64::from(u32::MAX)) as u32;
        match key {
            "AUDIO_ENDPOINT" => self
                .diag
                .record("engine", "audioIn", None, None, "endpoint", None),
            "READY" | "XBOX_MIX_READY" => self
                .diag
                .record("engine", "audioIn", None, None, "ready", None),
            "AUDIO_RECONNECT" => {
                if self.status["state"] != "reconnecting" {
                    self.pulse = Instant::now();
                }
                self.diag
                    .record("engine", "audioIn", None, None, "reconnect", None)
            }
            "AUDIO_CAPTURE_ERROR" => self.diag.record(
                "engine",
                "audioIn",
                None,
                None,
                "error",
                Some("capture_error"),
            ),
            "DIALOGUE_UNAVAILABLE" => {
                self.diag
                    .record("engine", "dspOut", None, None, "dialogue-unavailable", None)
            }
            "SOUND" => self
                .diag
                .record("engine", "dspOut", None, None, "sample", None),
            "STUDIO" | "BRIDGE_LEVELS" => {
                // Only the six actuator levels indicate haptic output. Skip the
                // STUDIO capture fields and ignore motion and presence flags.
                let (source, skip, len) = if key == "STUDIO" {
                    ("engine", 2, 10)
                } else {
                    ("bridge", 0, 8)
                };
                let levels = args.split_whitespace().map(str::parse::<u8>);
                if levels.clone().count() == len
                    && levels.clone().all(|v| v.is_ok())
                    && levels.skip(skip).take(6).any(|v| v.is_ok_and(|n| n > 0))
                {
                    self.diag
                        .record(source, "scheduled", None, None, "sample", None);
                }
            }
            "D6" => {
                // The engine reports cumulative rises and only clears peaks.
                // Take a per-session difference so repeated reports do not
                // create duplicate rise edges; resets/saturation produce none.
                if let Ok(v) = args
                    .split_whitespace()
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    && v.len() == 18
                {
                    if v[..6].iter().any(|n| *n > 0) {
                        self.diag
                            .record("engine", "gatedOut", None, None, "sample", None);
                    }
                    const SIDES: [&str; 6] = [
                        "L shoulder",
                        "R shoulder",
                        "L grip",
                        "R grip",
                        "L trigger",
                        "R trigger",
                    ];
                    for (i, side) in SIDES.iter().enumerate() {
                        let current = v[6 + i];
                        let previous = self.diag_rises[i];
                        if current > previous {
                            let reason = format!("rises={}", current - previous);
                            self.diag.record(
                                "engine",
                                "gatedOut",
                                Some(side),
                                None,
                                "rise",
                                Some(&reason),
                            );
                        }
                        self.diag_rises[i] = current;
                    }
                }
            }
            "OUTPUT_RATE" => {
                let rate = args.trim().parse::<f64>();
                if rate.is_ok_and(|value| value.is_finite() && value > 0.0) {
                    self.diag
                        .record("engine", "writeOk", None, None, "sample", None);
                } else {
                    // A zero rate is not proof of a successful write.
                    self.diag.record(
                        "engine",
                        "writeOk",
                        None,
                        None,
                        "rate-zero",
                        Some("output_rate_zero"),
                    );
                }
            }
            "LIGHTBAR" => {}
            "INPUT_RATE" => self.diag.input_rate(count("ds_writes=")),
            "INPUT_DIAG" => self
                .diag
                .input_summary(["raw=", "map=", "ok=", "err="].map(count)),
            "INPUT_EDGE" => {
                let kind = field("kind=").unwrap_or("mapped");
                match kind {
                    "raw" => {
                        let reason = format!(
                            "seq={} keys={} lt={} rt={}",
                            field("seq=").unwrap_or("?"),
                            field("keys=").unwrap_or("?"),
                            field("lt=").unwrap_or("?"),
                            field("rt=").unwrap_or("?")
                        );
                        self.diag.input_edge(0, &reason);
                    }
                    "submitted" => {
                        let ok = field("ok=") == Some("1");
                        let reason = format!(
                            "seq={} mapped_seq={} ok={}",
                            field("seq=").unwrap_or("?"),
                            field("mapped_seq=").unwrap_or("?"),
                            field("ok=").unwrap_or("?")
                        );
                        self.diag.input_edge(if ok { 2 } else { 3 }, &reason);
                    }
                    _ => {
                        let reason = format!(
                            "seq={} raw_seq={} keys={} touch={}",
                            field("seq=").unwrap_or("?"),
                            field("raw_seq=").unwrap_or("?"),
                            field("keys=").unwrap_or("?"),
                            field("touch=").unwrap_or("?")
                        );
                        self.diag.input_edge(1, &reason);
                    }
                }
            }
            "FEEDBACK_DIAG" => {
                for (i, side) in ["L", "R"].iter().enumerate() {
                    let mode = num(&format!("{side}_mode=")).unwrap_or(0).clamp(0, 255) as u8;
                    let reason = match field(&format!("{side}_reason=")).unwrap_or("none") {
                        "none" => "none",
                        "released" => "released",
                        "expired" => "expired",
                        "disabled" => "disabled",
                        "pulse-budget" => "pulse-budget",
                        "outside-zone" => "outside-zone",
                        _ => "other",
                    };
                    let fail = num(&format!("{side}_fail=")).unwrap_or(0);
                    if fail > 0 && !self.diag_feedback[i].2 {
                        let reason = format!("feedback_fail={fail}");
                        self.diag.record(
                            "bridge",
                            "scheduled",
                            Some(side),
                            Some(i64::from(mode)),
                            "error",
                            Some(&reason),
                        );
                    } else if fail == 0
                        && matches!(
                            reason,
                            "pulse-budget" | "released" | "expired" | "outside-zone"
                        )
                    {
                        let changed = self.diag_feedback[i] != (mode, reason, false);
                        if changed {
                            let result = if reason == "pulse-budget" {
                                "pulse-budget"
                            } else {
                                "release"
                            };
                            self.diag.record(
                                "bridge",
                                "scheduled",
                                Some(side),
                                Some(i64::from(mode)),
                                result,
                                Some(reason),
                            );
                        }
                    }
                    self.diag_feedback[i] = (mode, reason, fail > 0);
                }
            }
            "BTH_LOOPBACK_READY" => self.diag.record(
                "bridge",
                "virtualObserved",
                None,
                None,
                "bridge-ready",
                Some("loopback_ready"),
            ),
            "BTH_LOOPBACK_CLOSED" => {
                self.diag
                    .record("bridge", "virtualObserved", None, None, "closed", None)
            }
            "BTH_DS_ATTACH_RETRY" => {
                self.diag
                    .record("bridge", "virtualObserved", None, None, "retry", None)
            }
            "BRIDGE_POLICY" | "BRIDGE_EFFECTIVE" | "BRIDGE_REJECT" | "BRIDGE_ENGINE"
            | "BRIDGE_DIAG" | "BRIDGE_FAIL" | "BRIDGE_EXIT" => self.diag.bridge_line(key, args),
            "FORZA" => self.diag.record(
                "engine",
                "audioIn",
                None,
                None,
                if args == "1" { "forza-on" } else { "forza-off" },
                None,
            ),
            _ => {}
        }
        if !self.start_kind.receiver_process() && line.contains("CLEAR_UNCONFIRMED") {
            self.diag.record(
                "engine",
                "writeOk",
                None,
                None,
                "unconfirmed",
                Some("clear_unconfirmed"),
            );
        }
    }
    fn tick(&mut self, start: Instant) -> Option<&'static str> {
        let link = self.link.as_ref()?;
        if let Some(lease) = &self.direct_lease {
            let route_ok = self.mode == Mode::Audio
                && self.device["brand"] == "flydigi"
                && (self.device["directGripCandidate"] == true
                    || self.start_kind.receiver()
                        && self.device["receiverGrip"]["identityCandidate"] == true
                        && matches!(
                            field(&self.profile, "flydigiInputSource"),
                            "system" | "process"
                        ))
                && (!self.start_kind.receiver_process()
                    || self.device["receiverProcessGrip"]["candidate"] == true
                        && field(&self.profile, "flydigiInputSource") == "process")
                && self.device["gripContinuous"] == true
                && matches!(config::source_mode(&self.profile), "custom" | "deep")
                && self.profile["audioResponse"] == "continuous"
                && self.profile["grip"] == true
                && self.profile["audioGrip"] == true
                && self.profile["shoulder"] != true
                && self.profile["trigger"] != true
                && self.profile["adaptiveTriggers"] != true
                && self.profile["adapterInput"] != true;
            let active = route_ok
                && self.stop_at.is_none()
                && self.failure.is_empty()
                && self.error.is_empty()
                && !matches!(
                    self.status["state"].as_str(),
                    Some("error" | "reconnecting")
                );
            let tick = unsafe { GetTickCount() };
            if active {
                lease.refresh(tick);
            } else {
                lease.invalidate(tick);
                if self.start_kind.receiver_process() && self.stop_at.is_none() {
                    if self.failure.is_empty() {
                        self.failure = if self.error.is_empty() {
                            "无线候选输出授权已撤销，请重新确认。".into()
                        } else {
                            telemetry::describe(&self.error).to_owned()
                        };
                    }
                    if let Some(stop) = &link.stop {
                        stop.signal();
                    }
                    self.stop_at = Some(Instant::now());
                    self.status["running"] = json!(false);
                    self.status["state"] = json!("stopping");
                }
            }
        }
        if self.start_kind.receiver()
            && self.stop_at.is_none()
            && start.elapsed() >= self.start_kind.receiver_limit()
        {
            if let Some(lease) = &self.direct_lease {
                lease.invalidate(unsafe { GetTickCount() });
            }
            if let Some(stop) = &link.stop {
                stop.signal();
            }
            self.stop_at = Some(Instant::now());
            self.status["running"] = json!(false);
            self.status["state"] = json!("stopping");
        }
        if self.start_kind.receiver_process() {
            // Display only. The original monotonic deadline/lease above
            // remains authoritative and cannot be renewed by Web polling.
            let remaining = if self.stop_at.is_some() {
                Duration::ZERO
            } else {
                self.start_kind
                    .receiver_limit()
                    .saturating_sub(start.elapsed())
            };
            self.status["receiverRemainingSeconds"] =
                json!(remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0));
        }
        let isolated = self.status["dualSenseIsolation"] == true;
        if let Some(at) = self.stop_at {
            if at.elapsed().as_secs()
                >= if isolated {
                    ISOLATED_STOP_SECS
                } else if self.mode == Mode::Audio {
                    10
                } else {
                    12
                }
            {
                return Some("输出进程退出超时，未确认清零。");
            }
        } else if self.mode != Mode::Audio {
            if self.status["running"] == true {
                if self.pulse.elapsed().as_secs() >= 2 {
                    return Some("桥接工作进程心跳中断，未确认清理。");
                }
            } else if start.elapsed().as_secs() >= if isolated { 110 } else { 20 } {
                return Some("虚拟手柄启动超时。");
            }
            link.map.put(24, unsafe { GetTickCount() } as i32);
            // The endpoint is announced only once. Keep its gain pending
            // across a busy settings map, without interrupting DS input.
            if let Some((generation, gain)) = self.mix_gain
                && let Some(audio) = &self.mix
                && let Ok(_guard) = audio.lock.lock()
            {
                audio.map.put(abi::PLAYBACK_GAIN, gain);
                audio.map.put(abi::PLAYBACK_GENERATION, generation);
                self.mix_gain = None;
                self.status["dualSenseAudio"] = json!("ready");
            }
        } else if self.status["running"] != true && self.pulse.elapsed() >= Duration::from_secs(15)
        {
            return Some(if self.status["state"] == "reconnecting" {
                "播放设备重连超时，请检查音源后重新启动。"
            } else {
                "音频引擎启动超时，请检查播放设备。"
            });
        } else if self.status["playbackGainPending"] == true
            && let Ok(_guard) = link.lock.lock()
        {
            if publish(self).is_err() {
                return Some("音频配置编码失败，请检查配置后重试。");
            }
            self.status["playbackGainPending"] = json!(false);
        }
        None
    }
    fn finish(&mut self, success: bool, root: &Path) {
        if let Some(lease) = &self.direct_lease {
            lease.invalidate(unsafe { GetTickCount() });
        }
        self.direct_lease = None;
        self.metrics.reset_levels(&mut self.status);
        self.diag.reset();
        self.diag_rises = [0; 6];
        self.diag_feedback = [(0, "none", false); 2];
        let direct = self.start_kind.receiver() || self.device["directGripCandidate"] == true;
        let pending = self.status["dualSenseIsolation"] == true && crate::isolation_pending(root);
        let ds = self.mode != Mode::Audio;
        let direct_clear = self.status["directGripClear"]
            .as_str()
            .unwrap_or("pending")
            .to_owned();
        let direct_ready = self.status["directGripOwnerVerified"] == true;
        if direct
            && (self.start_kind.receiver() || direct_ready)
            && !matches!(direct_clear.as_str(), "written" | "no-output")
            && self.failure.is_empty()
        {
            self.failure =
                "飞智握把工作线程退出但未确认归零；请确认手柄已停止，必要时断开连接。".into();
        }
        // A normal manual/deadline stop may race a real fatal stderr or
        // terminal control. Never infer success solely from exit code and
        // USB-zero submission when receiver-process error evidence exists.
        let ok = success
            && !pending
            && self.failure.is_empty()
            && (!self.start_kind.receiver_process() || self.error.is_empty())
            && (!ds
                || (self.closed
                    && (self.stop_at.is_some()
                        || self.status["dsGameBound"] == true
                            && self.status["dsGameExited"] == true)));
        let old = std::mem::replace(&mut self.status, idle());
        self.status["engine"] = old["engine"].clone();
        self.status["state"] = json!(if ok { "stopped" } else { "error" });
        if direct {
            self.status["directGripRuntime"] = json!(if ok { "stopped" } else { "error" });
            self.status["directGripOwnerVerified"] = json!(false);
            self.status["directGripContinuousVerified"] = json!(false);
            self.status["directGripMaxLevel"] =
                json!(if self.start_kind.receiver() { 26 } else { 64 });
            if self.start_kind.receiver_process() {
                self.status["receiverProcess"] = json!(true);
                self.status["receiverMaxSeconds"] = json!(900);
                self.status["receiverRemainingSeconds"] = json!(0);
            } else if self.start_kind.receiver() {
                self.status["receiverValidation"] = json!(true);
            }
            self.status["directGripClear"] = json!(direct_clear);
            if self.start_kind.receiver() && !ok {
                self.status["receiverStartupPhase"] = old["receiverStartupPhase"].clone();
            }
        }
        if ds {
            self.status["dualSenseStage"] = json!(format!(
                "{}-{}",
                self.prefix(),
                if ok { "stopped" } else { "failed" }
            ))
        }
        let message = if pending {
            "隔离恢复尚未确认，请关闭 HidHide 配置窗口并重启完整版。".to_owned()
        } else if ok {
            match self.mode {
                Mode::Software => "已确认软件回环退出。未操作任何手柄。".to_owned(),
                Mode::Audio if self.start_kind.receiver_process() && direct_clear == "written" =>
                    "无线双握把会话已结束：USB 已提交归零指令；无线传输和机械停止无回执（非物理实感确认）。".to_owned(),
                Mode::Audio if self.start_kind.receiver() && direct_clear == "written" =>
                    "无线实验已结束：USB 已提交归零指令；无线传输和机械停止无回执（非物理实感确认）。".to_owned(),
                Mode::Audio if direct => match direct_clear.as_str() {
                    "written" => {
                        "已停止飞智 APEX 5 双握把音频；归零指令成功写入（非物理实感确认）。"
                            .to_owned()
                    }
                    "no-output" => {
                        "已停止飞智 APEX 5 双握把音频；本会话未留下非零输出。".to_owned()
                    }
                    _ => "已取消飞智 APEX 5 双握把启动；未建立输出会话。".to_owned(),
                },
                Mode::Audio => "已停止音频触觉。".to_owned(),
                Mode::Native if old["dsGameExited"] == true => {
                    "绑定游戏已退出，桥接已关闭，输出进程已确认清零。".to_owned()
                }
                Mode::Native => "桥接已关闭，输出进程已确认清零。".to_owned(),
            }
        } else {
            let primary = if !self.failure.is_empty() {
                self.failure.clone()
            } else {
                telemetry::describe(&self.error).to_owned()
            };
            if self.cleanup.is_empty() || self.cleanup == self.error {
                primary
            } else {
                format!(
                    "{primary}（清理结果：{}）",
                    telemetry::describe(&self.cleanup)
                )
            }
        };
        let message = if self.start_kind.receiver_process() && !ok {
            let proof = match direct_clear.as_str() {
                "written" => "USB 已提交归零指令；无线传输和机械停止无回执，请实际确认。",
                "no-output" => "本次会话没有非零输出证据。",
                _ => "归零提交未确认，请确认手柄已停止，必要时断开或关机。",
            };
            format!("{message}（{proof}）")
        } else {
            message
        };
        self.status["message"] = json!(message);
        self.mix = None;
        if pending && ds {
            // Keep the bridge control mutex alive until isolation recovery is
            // confirmed. `active()` stays false so the tray can still exit.
            if let Some(link) = self.link.take() {
                self.held_control = Some(link.lock);
            }
        } else {
            self.link = None;
            self.held_control = None;
        }
    }
    fn record_error(&mut self, line: &str) {
        let text = sanitize_error(line);
        if text.is_empty() {
            return;
        }
        if self.start_kind.receiver_process()
            && (text.starts_with("FLYDIGI_RECEIVER_WATCHDOG_STOP:")
                || text.starts_with("FLYDIGI_RECEIVER_MONITOR_STOP:")
                || receiver_error_code(&text, "FLYDIGI_RECEIVER_TERMINAL_FAULT")
                || receiver_error_code(&text, "FLYDIGI_RECEIVER_OUTPUT_END")
                || receiver_error_code(&text, "FLYDIGI_GRIP_CLEAR_UNCONFIRMED")
                || !is_cleanup_line(&text))
        {
            self.receiver_process_fault(&text);
            return;
        }
        if is_cleanup_line(&text) {
            if self.cleanup.is_empty() {
                self.cleanup = text;
            }
        } else if self.error.is_empty() {
            self.error = text;
        }
    }
}

fn redact_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let drive = chars[i].is_ascii_alphabetic()
            && i + 2 < chars.len()
            && chars[i + 1] == ':'
            && matches!(chars[i + 2], '\\' | '/');
        let unc = matches!(chars[i], '\\' | '/')
            && i + 1 < chars.len()
            && (chars[i + 1] == '\\' || chars[i + 1] == '/' || chars[i + 1] == '?');
        let boundary = i == 0 || chars[i - 1].is_whitespace() || "([{\"'=:".contains(chars[i - 1]);
        if (drive || unc) && boundary {
            out.push_str("<路径>");
            while i < chars.len() && !chars[i].is_whitespace() && !")]}>,;\"'".contains(chars[i]) {
                i += 1;
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}
pub(crate) fn worker_error(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().find(|s| !s.trim().is_empty()).unwrap_or("");
    telemetry::describe(line.trim().trim_start_matches("Error: ")).to_owned()
}
pub(crate) fn sanitize_error(line: &str) -> String {
    let cleaned: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let redacted = redact_paths(&collapsed);
    const LIMIT: usize = 200;
    if redacted.chars().count() <= LIMIT {
        redacted
    } else {
        let mut out: String = redacted.chars().take(LIMIT).collect();
        out.push('…');
        out
    }
}
fn receiver_error_code(text: &str, code: &str) -> bool {
    text.strip_prefix(code)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' ') || rest.starts_with(':'))
}
fn is_cleanup_line(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("cleanup")
        || lower.contains("unconfirmed")
        || text.contains("清理")
        || text.contains("未确认")
}
fn drain_lines(pipe: impl Read, mut accept: impl FnMut(String) -> bool) {
    for bytes in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&bytes);
        if !accept(line.trim_end_matches('\r').to_owned()) {
            break;
        }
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
        if thread::Builder::new()
            .spawn(move || {
                drain_lines(pipe, |line| tx.send((i, line)).is_ok());
            })
            .is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            let mut run = shared.lock().unwrap_or_else(|e| e.into_inner());
            run.failure = "无法监控输出进程，未确认手柄退振。".into();
            run.finish(false, &root);
            return;
        }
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
                        "STUDIO"
                            | "DS_AUDIO_LEVEL"
                            | "SOUND"
                            | "D6"
                            | "FH5"
                            | "BRIDGE_LEVELS"
                            | "BTH_LOOPBACK_PULSE"
                    )
                )
            {
                let _ = writeln!(f, "{:?} {line}", start.elapsed());
            }
            if pipe == 0 {
                r.line(&line)
            } else {
                r.record_error(&line)
            }
        }
        if exit.is_none()
            && let Ok(Some(code)) = child.try_wait()
        {
            exit = Some(code);
            exited = Instant::now()
        }
        if let Some(code) = exit {
            if drained {
                r.finish(code.success(), &root);
                return;
            }
            if exited.elapsed().as_secs() >= 1 {
                r.finish(false, &root);
                return;
            }
        } else if let Some(reason) = r.tick(start) {
            if r.start_kind.receiver_process() && !r.failure.is_empty() {
                // A later cleanup timeout must not erase the original fault.
                if r.cleanup.is_empty() {
                    r.cleanup = reason.to_owned();
                }
            } else {
                r.failure = reason.to_owned();
            }
            r.status["state"] = json!("error");
            r.status["message"] = json!(&r.failure);
            r.status["running"] = json!(false);
            let direct_grace = r.direct_lease.is_some() && r.stop_at.is_none();
            r.stop_at.get_or_insert_with(Instant::now);
            if direct_grace {
                if let Some(lease) = &r.direct_lease {
                    lease.invalidate(unsafe { GetTickCount() });
                }
                if let Some(event) = r.link.as_ref().and_then(|link| link.stop.as_ref()) {
                    event.signal();
                }
                // Let the exact owner clear the original handle. The normal
                // stop timeout still bounds a genuinely hung worker.
            } else {
                let _ = child.kill();
            }
        }
        drop(r);
        if drained {
            thread::sleep(Duration::from_millis(20))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn typed_telemetry_has_no_audio_gain_revision_even_with_old_saved_db() {
        let mut state = serde_json::json!({"flydigiRequestedSource":"telemetry","playbackGeneration":1,"playbackGainPending":true});
        super::refresh_gain(
            &mut state,
            &serde_json::Value::Null,
            "forza-telemetry",
            &serde_json::Value::Null,
            &serde_json::json!({"forza-telemetry":24}),
            true,
        );
        assert_eq!(state["playbackEndpoint"], "forza-telemetry");
        assert_eq!(state["playbackGeneration"], 0);
        assert!(state["playbackRevision"].is_null());
        assert_eq!(state["playbackGain"], 0);
        assert_eq!(state["playbackGainPending"], false);
    }

    use super::*;
    use crate::config::set_test_write_delay;
    use std::os::windows::fs::OpenOptionsExt;

    fn sandbox() -> PathBuf {
        let path = env::temp_dir().join(format!("bt-session-test-{}", Uuid::new_v4().simple()));
        fs::create_dir(&path).unwrap();
        path
    }
    struct Delay(PathBuf);
    impl Delay {
        fn new(root: &Path, ms: u64) -> Self {
            set_test_write_delay(root, ms);
            Self(root.to_path_buf())
        }
    }
    impl Drop for Delay {
        fn drop(&mut self) {
            set_test_write_delay(&self.0, 0);
        }
    }
    fn device() -> Value {
        json!({"pid":"5173","id":"a".repeat(64),"path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","shoulders":true,"direct":true,"nativeRhythm":true})
    }
    fn flydigi_device() -> Value {
        let id = "f".repeat(64);
        json!({
            "pid":"2501","id":id,"settingsKey":id,
            "path":r"\\?\hid#vid_37d7&pid_2501&mi_00#fixture",
            "brand":"flydigi","provider":"flydigi","vendorId":"37D7",
            "containerId":"11111111111111111111111111111111","gripContinuous":true,
            "input":true,"access":"grip","direct":false,"shoulders":false,
            "nativeRhythm":false,"channelCount":2,"modelCode":"APEX5"
        })
    }
    fn fake_session(id: &str) -> (Session, Arc<Mutex<Run>>) {
        let name = format!(
            r"Local\BTHaptics.Test.{}.{}",
            std::process::id(),
            Uuid::new_v4().simple()
        );
        let map = Map::new(&name, 32).unwrap();
        let lock = Arc::new(Object::mutex(&format!("{name}_lock")).unwrap().0);
        let device = device();
        let profile = json!({"gains":[65,65,65,65],"enabled":[true,true,true,true]});
        let flags = Default::default();
        let mut status = idle();
        status["sessionId"] = json!(id);
        status["state"] = json!("running");
        status["running"] = json!(true);
        status["padBound"] = json!(true);
        let run = Run {
            start_kind: StartKind::Ordinary,
            direct_lease: None,
            mix_gain: None,
            mix: None,
            mix_audio: None,
            mode: Mode::Native,
            link: Some(Link {
                map,
                lock,
                stop: None,
            }),
            held_control: None,
            device,
            profile,
            profile_version: 0,
            flags,
            gains: Value::Null,
            status,
            endpoint: String::new(),
            metrics: Telemetry::default(),
            stop_at: None,
            pulse: Instant::now(),
            closed: false,
            failure: String::new(),
            error: String::new(),
            cleanup: String::new(),
            diag: Diagnostics::new(id, false),
            diag_rises: [0; 6],
            diag_feedback: [(0, "none", false); 2],
        };
        let shared = Arc::new(Mutex::new(run));
        let session = Session {
            run: Some(shared.clone()),
            ..Default::default()
        };
        (session, shared)
    }

    // Exercise the real HTTP handler, current Session::stop, and named STOP
    // event/lease. The worker is synthetic and does not open a controller,
    // capture audio, launch an engine, or claim a physical zero receipt.
    #[test]
    fn http_stop_requires_current_session_id_and_never_stops_replacement() {
        use crate::flydigi_lease as schema;
        use axum::{body::Body, extract::State, http::Request};
        let root = sandbox();
        let mut fixture = test_app(&root);
        fixture.secret = "test-stop-token".into();
        let app = Arc::new(fixture);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let request = |method: &str, body: Value| {
            let path = if method == "GET" {
                "/api/session"
            } else {
                "/api/session/stop"
            };
            let req = Request::builder()
                .method(method)
                .uri(path)
                .header("host", "localhost")
                .header("x-bt-haptics-token", "test-stop-token")
                .header("x-bt-haptics-request", "1")
                .header("content-type", "application/json")
                .body(if method == "GET" {
                    Body::empty()
                } else {
                    Body::from(body.to_string())
                })
                .unwrap();
            rt.block_on(async {
                let response = crate::http::serve(State(app.clone()), req).await;
                let status = response.status().as_u16();
                let bytes = axum::body::to_bytes(response.into_body(), 65536)
                    .await
                    .unwrap();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap())
            })
        };
        let install = |id: Uuid| {
            let (session, shared) = fake_session(&id.to_string());
            {
                let mut r = shared.lock().unwrap();
                r.mode = Mode::Audio;
                r.device = flydigi_device();
                r.device["directGripCandidate"] = json!(true);
                r.status["workerActive"] = json!(true);
                r.status["directGripClear"] = json!("pending");
                #[cfg(feature = "wireless-receiver-lab")]
                {
                    r.start_kind = StartKind::ReceiverValidation;
                }
                #[cfg(all(
                    feature = "wireless-receiver-process",
                    not(feature = "wireless-receiver-lab")
                ))]
                {
                    r.start_kind = StartKind::ReceiverProcess;
                    r.device["directGripCandidate"] = json!(false);
                }
                let daily = r.start_kind.receiver_process();
                let prefix = if daily {
                    schema::RECEIVER_PROCESS_LEASE_PREFIX
                } else {
                    schema::PREFIX
                };
                r.link =
                    Some(Link::audio(&format!("BTHaptics_StopFixture_{}", id.simple())).unwrap());
                r.direct_lease = Some(
                    FlydigiLease::new_for_route(&format!("{prefix}{}", id.simple()), 1, 1, daily)
                        .unwrap(),
                );
            }
            *app.session.write().unwrap() = session;
            shared
        };
        let stop = |id: Uuid, shared: Arc<Mutex<Run>>| {
            let fixture_root = root.clone();
            let worker = thread::spawn(move || {
                let began = Instant::now();
                loop {
                    {
                        let mut r = shared.lock().unwrap();
                        if r.link.as_ref().unwrap().stop.as_ref().unwrap().fired() {
                            assert_eq!(
                                r.direct_lease
                                    .as_ref()
                                    .unwrap()
                                    .map
                                    .get(schema::STATE_OFFSET),
                                schema::STATE_INVALID as i32
                            );
                            assert!(r.stop_at.is_some());
                            r.line("FLYDIGI_GRIP_NO_OUTPUT");
                            r.finish(true, &fixture_root);
                            return;
                        }
                    }
                    assert!(
                        began.elapsed() < Duration::from_secs(5),
                        "fixture STOP missing"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
            });
            let (status, body) = request("POST", json!({"sessionId":id.to_string()}));
            worker.join().unwrap();
            assert_eq!(status, 200);
            assert_eq!(body["state"], "stopped");
            assert!(body["sessionId"].is_null());
            assert_eq!(body["workerActive"], false);
            assert_eq!(body["directGripClear"], "no-output");
        };

        let old = Uuid::new_v4();
        stop(old, install(old));
        let current = Uuid::new_v4();
        let shared = install(current);
        for (body, expected) in [
            (json!({}), 400),
            (json!({"sessionId":null}), 400),
            (json!({"sessionId":"not-a-uuid"}), 400),
            (json!({"sessionId":old.to_string()}), 409),
        ] {
            assert_eq!(request("POST", body).0, expected);
            let (status, observed) = request("GET", Value::Null);
            assert_eq!(status, 200);
            assert_eq!(observed["sessionId"], current.to_string());
            assert_eq!(observed["state"], "running");
            assert_eq!(observed["workerActive"], true);
            let r = shared.lock().unwrap();
            assert!(r.stop_at.is_none());
            assert!(!r.link.as_ref().unwrap().stop.as_ref().unwrap().fired());
            assert_eq!(
                r.direct_lease
                    .as_ref()
                    .unwrap()
                    .map
                    .get(schema::STATE_OFFSET),
                schema::STATE_ACTIVE as i32
            );
        }
        stop(current, shared);
        drop(app);
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn monitor_preserves_control_lines_and_times_out_only_stuck_transitions() {
        let mut lines = vec![];
        drain_lines(&b"\xffbad\r\nREADY\r\n"[..], |line| {
            lines.push(line);
            true
        });
        assert_eq!(lines[1], "READY");
        let (_, shared) = fake_session("watchdog");
        let mut r = shared.lock().unwrap();
        let now = Instant::now();
        r.stop_at = Some(now - Duration::from_secs(10));
        assert_eq!(r.tick(now), None);
        r.stop_at = None;
        r.mode = Mode::Audio;
        r.pulse = now - Duration::from_secs(16);
        assert_eq!(r.tick(now), None);
        r.status["running"] = json!(false);
        assert!(r.tick(now).unwrap().contains("启动"));
        r.line("AUDIO_RECONNECT");
        assert_eq!(r.tick(now), None);
        r.pulse = now - Duration::from_secs(16);
        r.line("AUDIO_RECONNECT");
        assert!(r.tick(now).unwrap().contains("重连"));
    }
    #[test]
    fn monitor_requires_drained_pipes_for_success_and_keeps_real_error() {
        use std::process::Command;
        let root = sandbox();
        let id = Uuid::new_v4();
        let (_, shared) = fake_session(&id.to_string());
        {
            let mut r = shared.lock().unwrap();
            r.closed = true;
            r.stop_at = Some(Instant::now());
        }
        // The shell exits immediately, but its background child keeps the
        // inherited stdout/stderr handles open past the one-second grace period.
        let child = Command::new("cmd")
            .args([
                "/C",
                "echo AUDIO_PROCESS_EXITED 1>&2 & start /B powershell -NoProfile -Command Start-Sleep -Milliseconds 2500",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        monitor(child, shared.clone(), root.clone(), id);
        let r = shared.lock().unwrap();
        assert_eq!(r.status["state"], "error");
        assert!(
            r.status["message"]
                .as_str()
                .unwrap()
                .contains("所选游戏进程已退出"),
            "{}",
            r.status["message"]
        );
        drop(r);
        fs::remove_dir_all(root).unwrap();
    }

    fn test_app(root: &Path) -> App {
        App {
            root: root.to_path_buf(),
            opt: Launch::default(),
            build: String::new(),
            secret: String::new(),
            warning: None,
            visits: AtomicUsize::new(0),
            studio: Mutex::default(),
            operation: Mutex::default(),
            probe: Mutex::default(),
            audio_list: Mutex::default(),
            provider: Default::default(),
            device_io: Mutex::default(),
            keep_awake: Default::default(),
            closing: Default::default(),
            session: Default::default(),
        }
    }

    #[test]
    fn pending_isolation_retains_control_lock_but_not_active_session() {
        for name in ["isolation.json", "isolation.json.bak"] {
            let root = sandbox();
            fs::write(root.join(name), b"{}").unwrap();
            let (session, shared) = fake_session(&Uuid::new_v4().to_string());
            {
                let mut r = shared.lock().unwrap();
                r.status["dualSenseIsolation"] = json!(true);
                r.stop_at = Some(Instant::now());
                r.closed = true;
                r.finish(true, &root);
            }
            let r = shared.lock().unwrap();
            assert!(r.link.is_none(), "{name}");
            assert!(r.held_control.is_some(), "{name}");
            assert_eq!(r.status["state"], "error", "{name}");
            assert!(
                r.status["message"]
                    .as_str()
                    .unwrap()
                    .contains("隔离恢复尚未确认"),
                "{name}"
            );
            drop(r);
            assert!(!session.active(), "{name}");
            // The tray exit path must not wait forever for an inactive session.
            session.stop(None).unwrap();
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn confirmed_isolation_releases_control_and_pending_blocks_restart() {
        let root = sandbox();
        let (mut session, shared) = fake_session(&Uuid::new_v4().to_string());
        {
            let mut r = shared.lock().unwrap();
            r.status["dualSenseIsolation"] = json!(true);
            r.stop_at = Some(Instant::now());
            r.closed = true;
            r.finish(true, &root);
            assert!(r.held_control.is_none());
        }
        assert_eq!(session.status()["state"], "stopped");
        assert!(!session.active());

        fs::write(root.join("isolation.json"), b"{}").unwrap();
        let (mut pending, pending_shared) = fake_session(&Uuid::new_v4().to_string());
        {
            let mut r = pending_shared.lock().unwrap();
            r.status["dualSenseIsolation"] = json!(true);
            r.stop_at = Some(Instant::now());
            r.closed = true;
            r.finish(true, &root);
        }
        let app = test_app(&root);
        let error = pending
            .start(&app, &json!({"mode": "audio"}), Value::Null, Value::Null)
            .unwrap_err();
        assert!(error.to_string().contains("隔离恢复尚未确认"), "{error}");
        assert!(pending_shared.lock().unwrap().held_control.is_some());
        assert!(pending.run.is_some());

        fs::remove_file(root.join("isolation.json")).unwrap();
        let error = session
            .start(
                &app,
                &json!({"mode": "dualsense"}),
                Value::Null,
                Value::Null,
            )
            .unwrap_err();
        assert!(error.to_string().contains("未启用桥接"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ds_audio_retries_endpoint_gain_when_the_settings_lock_was_busy() {
        let (_session, shared) = fake_session(&Uuid::new_v4().to_string());
        let mut run = shared.lock().unwrap();
        let link = Link::audio(&format!("KP70Studio_{}", Uuid::new_v4().simple())).unwrap();
        let lock = link.lock.clone();
        run.mix = Some(link);
        run.status["dualSenseAudio"] = json!("starting");
        let (ready, wait) = mpsc::channel();
        let (release, done) = mpsc::channel();
        let worker = thread::spawn(move || {
            let _guard = lock.lock().unwrap();
            ready.send(()).unwrap();
            done.recv().unwrap();
        });
        wait.recv().unwrap();
        run.line("DS_AUDIO_ENDPOINT 1	device	Mock");
        run.tick(Instant::now());
        release.send(()).unwrap();
        worker.join().unwrap();
        run.tick(Instant::now());
        assert_eq!(run.status["dualSenseAudio"], "ready");
        assert_eq!(run.status["running"], true);
    }

    #[test]
    fn ds_audio_uses_the_saved_profile_and_stops_with_the_bridge() {
        let mut d = device();
        d["nativeRhythm"] = json!(true);
        let profile = config::defaults(&d)["profile"].clone();
        let ds = json!({"audioVibration":true,"triggerEffects":true});
        let route = ds_route(&d, &ds, Some(&profile));
        let bytes = mix_settings(&d, &profile, &route).unwrap();
        assert_eq!(bytes.len(), abi::SETTINGS_SIZE);
        assert_eq!(bytes[abi::GRIP], 1);
        assert_eq!(bytes[abi::SHOULDER], 1);
        let mut only_trigger = profile.clone();
        only_trigger["grip"] = json!(false);
        only_trigger["shoulder"] = json!(false);
        let game = ds_route(&d, &ds, Some(&only_trigger));
        assert!(game.game_owns_triggers);
        assert!(!game.audio_channels.iter().any(|enabled| *enabled));
        assert_eq!(game.static_audio_channels, [false, false, true]);
        // The launch mapping keeps static hardware capability; the engine
        // masks game-owned trigger slots before DSP and restores them on handoff.
        let game_bytes = mix_settings(&d, &only_trigger, &game).unwrap();
        assert_eq!(game_bytes[abi::TRIGGER], 1);
        let audio = ds_route(&d, &json!({"audioVibration":true}), Some(&only_trigger));
        assert!(!audio.game_owns_triggers);
        assert!(audio.audio_channels[2]);
        assert!(mix_settings(&d, &only_trigger, &audio).is_ok());
        let (session, shared) = fake_session(&Uuid::new_v4().to_string());
        {
            let mut run = shared.lock().unwrap();
            let link = Link::audio(&format!("KP70Studio_{}", Uuid::new_v4().simple())).unwrap();
            link.write_audio(&bytes);
            run.mix = Some(link);
            run.line("DS_AUDIO_ENDPOINT 1\tdefault\tTest");
            run.tick(Instant::now());
            assert_eq!(run.status["dualSenseAudio"], "ready");
            run.line("DS_AUDIO_LEVEL 72");
            assert_eq!(run.status["dualSenseAudioLevel"], 72);
            run.line("DS_AUDIO_RECONNECT");
            assert_eq!(run.status["dualSenseAudioLevel"], 0);
            assert_eq!(run.status["dualSenseAudio"], "reconnecting");
            run.line("DS_AUDIO_ENDPOINT 2\tother\tTest 2");
            run.tick(Instant::now());
            assert_eq!(run.status["dualSenseAudio"], "ready");
            run.line("DS_AUDIO_ERROR");
            assert_eq!(run.status["dualSenseAudio"], "error");
            assert_eq!(run.status["running"], true);
        }
        session.stop(None).unwrap();
        let run = shared.lock().unwrap();
        assert!(run.mix.as_ref().unwrap().stop.as_ref().unwrap().fired());
    }

    #[test]
    fn slow_save_does_not_block_bridge_lease() {
        let root = sandbox();
        let (session, shared) = fake_session("slow-save");
        shared.lock().unwrap().line("BTH_LOOPBACK_READY v1");
        let initial_message = session.status()["message"].clone();
        assert!(initial_message.as_str().unwrap().contains("重复输入"));
        let device = device();
        let requested = "a".repeat(64);
        let _delay = Delay::new(&root, 1700);
        let monitor_shared = shared.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let monitor_stop = stop.clone();
        let monitor = thread::spawn(move || {
            let start = Instant::now();
            let mut last = Instant::now();
            let mut max_gap = Duration::ZERO;
            while !monitor_stop.load(std::sync::atomic::Ordering::Acquire) {
                {
                    let mut r = monitor_shared.lock().unwrap_or_else(|e| e.into_inner());
                    r.pulse = Instant::now();
                    assert!(r.tick(start).is_none());
                }
                let now = Instant::now();
                max_gap = max_gap.max(now.duration_since(last));
                last = now;
                thread::sleep(Duration::from_millis(20));
            }
            max_gap
        });
        thread::sleep(Duration::from_millis(60));
        let began = Instant::now();
        let saved = session
            .save(
                &root,
                &device,
                "dualsense",
                json!({"gains":[10,20,30,40]}),
                Some(&requested),
                None,
            )
            .unwrap();
        let elapsed = began.elapsed();
        stop.store(true, std::sync::atomic::Ordering::Release);
        let max_gap = monitor.join().unwrap();
        assert!(
            elapsed >= Duration::from_millis(1600),
            "write was not slow: {elapsed:?}"
        );
        assert!(
            max_gap < Duration::from_millis(1500),
            "monitor lease update stalled for {max_gap:?}"
        );
        assert_eq!(saved["gains"][0], 10);
        let r = shared.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(r.status["message"], initial_message);
        assert_eq!(r.profile["gains"][0], 10);
        assert_eq!(r.profile_version, 1);
        drop(r);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_save_leaves_running_profile_unchanged() {
        let root = sandbox();
        let (session, shared) = fake_session("failed-save");
        let device = device();
        let requested = "a".repeat(64);
        let first = session
            .save(
                &root,
                &device,
                "dualsense",
                json!({"gains":[11,12,13,14]}),
                Some(&requested),
                None,
            )
            .unwrap();
        assert_eq!(first["gains"][0], 11);
        let path = root.join(format!("5173-{requested}.dualsense.json"));
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(
            session
                .save(
                    &root,
                    &device,
                    "dualsense",
                    json!({"gains":[91,92,93,94]}),
                    Some(&requested),
                    None,
                )
                .is_err()
        );
        {
            let r = shared.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(r.profile["gains"][0], 11);
            assert_eq!(r.profile_version, 1);
        }
        drop(locked);
        session
            .save(
                &root,
                &device,
                "dualsense",
                json!({"gains":[21,22,23,24]}),
                Some(&requested),
                None,
            )
            .unwrap();
        let r = shared.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(r.profile["gains"][0], 21);
        assert_eq!(r.profile_version, 2);
        drop(r);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_skips_publish_when_session_stops_or_changes_identity() {
        for stop in [true, false] {
            let root = sandbox();
            let (session, shared) = fake_session("changing-session");
            let device = device();
            let requested = "a".repeat(64);
            let _delay = Delay::new(&root, 300);
            let outcome = thread::scope(|scope| {
                let saver = scope.spawn(|| {
                    session.save(
                        &root,
                        &device,
                        "dualsense",
                        json!({"gains":[10,20,30,40]}),
                        Some(&requested),
                        None,
                    )
                });
                thread::sleep(Duration::from_millis(60));
                if stop {
                    session.stop(None).unwrap();
                } else {
                    let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
                    r.status["sessionId"] = json!("replacement-session");
                }
                saver.join().unwrap()
            });
            let error = outcome.unwrap_err();
            assert!(error.to_string().contains("会话已改变"), "{error}");
            let r = shared.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(r.profile["gains"][0], 65);
            assert_eq!(r.profile_version, 0);
            drop(r);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn non_adaptive_start_with_process_is_a_config_conflict() {
        let _ = ENGINE_PATH.set(PathBuf::from("engine-fixture"));
        let root = sandbox();
        let app = App {
            root: root.clone(),
            opt: Launch::default(),
            build: String::new(),
            secret: String::new(),
            warning: None,
            visits: AtomicUsize::new(0),
            studio: Mutex::default(),
            operation: Mutex::default(),
            probe: Mutex::default(),
            audio_list: Mutex::default(),
            provider: Default::default(),
            device_io: Mutex::default(),
            keep_awake: Default::default(),
            closing: Default::default(),
            session: Default::default(),
        };
        let device = json!({"pid":"5173","id":"a".repeat(64),"path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture",
            "shoulders":true,"direct":true,"nativeRhythm":true});
        let profile = json!({"audioResponse":"rhythm","trigger":true,"triggerPress":true,
            "grip":true,"audioGrip":true});
        let request = json!({"mode":"audio","pid":"5173","deviceId":"a".repeat(64),
            "audioProcessId":"123:456","audioSourceScope":"system"});
        let mut session = Session::default();
        let error = session.start(&app, &request, device, profile).unwrap_err();
        assert_eq!(config::error_status(&error), Some(412), "{error}");
        assert!(!session.active());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pure_source_mode_never_starts_a_worker() {
        let _ = ENGINE_PATH.set(PathBuf::from("engine-fixture"));
        let root = sandbox();
        let app = App {
            root: root.clone(),
            opt: Launch::default(),
            build: String::new(),
            secret: String::new(),
            warning: None,
            visits: AtomicUsize::new(0),
            studio: Mutex::default(),
            operation: Mutex::default(),
            probe: Mutex::default(),
            audio_list: Mutex::default(),
            provider: Default::default(),
            device_io: Mutex::default(),
            keep_awake: Default::default(),
            closing: Default::default(),
            session: Default::default(),
        };
        let id = "a".repeat(64);
        let device = json!({"pid":"5173","id":id,"path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","input":true,
            "shoulders":true,"direct":true,"nativeRhythm":true,"forceTriggers":true});
        let profile = json!({"sourceMode":"pure","audioResponse":"rhythm",
            "grip":true,"audioGrip":true});
        let request = json!({"mode":"audio","pid":"5173","deviceId":id});
        let mut session = Session::default();
        let error = session.start(&app, &request, device, profile).unwrap_err();
        assert!(error.to_string().contains("纯净模式"), "{error}");
        assert!(!session.active());
        assert_eq!(session.status()["workerActive"], false);
        assert_eq!(session.status()["state"], "stopped");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_source_scope_disallows_implicit_system_and_wrong_target() {
        let north = json!({"brand":"beitong"});
        let fly = json!({"brand":"flydigi"});
        let process = json!({"audioSourceScope":"process","audioProcessId":"12:34"});
        let system = json!({"audioSourceScope":"system"});
        let bare = json!({"audioResponse":"rhythm","sourceMode":"custom"});
        assert!(requested_audio_scope(&north, &bare, &json!({})).is_err());
        assert!(requested_audio_scope(&north, &bare, &system).is_err());
        assert_eq!(
            requested_audio_scope(&north, &bare, &process).unwrap(),
            "process"
        );
        let explicit = json!({"audioResponse":"rhythm","audioSourceExplicit":true});
        assert_eq!(
            requested_audio_scope(&north, &explicit, &system).unwrap(),
            "system"
        );
        assert!(requested_audio_scope(&north, &explicit, &process).is_err());
        for response in ["rhythm", "adaptive"] {
            let adapter =
                json!({"audioResponse":response,"sourceMode":"custom","adapterInput":true});
            assert_eq!(
                requested_audio_scope(&north, &adapter, &json!({"audioSourceScope":"adapter"}))
                    .unwrap(),
                "adapter"
            );
            assert!(requested_audio_scope(&north, &adapter, &system).is_err());
            assert!(requested_audio_scope(&north, &adapter, &process).is_err());
        }
        assert!(
            requested_audio_scope(&north, &json!({"audioResponse":"continuous"}), &process)
                .is_err()
        );
        assert_eq!(
            requested_audio_scope(
                &north,
                &json!({"audioResponse":"continuous","audioSourceExplicit":true}),
                &system
            )
            .unwrap(),
            "system"
        );
        assert!(requested_audio_scope(&fly, &json!({}), &system).is_err());
        assert!(
            requested_audio_scope(&fly, &json!({"flydigiInputSource":"system"}), &system).is_err()
        );
        assert_eq!(
            requested_audio_scope(
                &fly,
                &json!({"flydigiInputSource":"system","audioSourceExplicit":true}),
                &system
            )
            .unwrap(),
            "system"
        );
        for bad in [
            "",
            "12:0",
            "0:34",
            "12:+34",
            "12:99999999999999999999999999",
        ] {
            assert!(
                requested_audio_scope(
                    &fly,
                    &json!({"flydigiInputSource":"process"}),
                    &json!({"audioSourceScope":"process","audioProcessId":bad})
                )
                .is_err()
            );
        }
        for scope in ["rear", "apex-ring", "telemetry"] {
            let p = json!({"flydigiInputSource":scope});
            assert!(requested_audio_scope(&fly, &p, &system).is_err());
            assert_eq!(
                                requested_audio_scope(&fly, &p, &match scope {
                    "rear"=>json!({"audioSourceScope":scope,"rearEndpointId":"rear","rearChannelMask":51}),
                    "apex-ring"=>json!({"audioSourceScope":scope,"apexMappingName":r"Local\ring","apexProducerIdentity":"12:34"}),
                    _=>json!({"audioSourceScope":scope,"telemetryFormat":"fh6","telemetryPort":5310,"telemetrySenderPort":0}),
                }).unwrap(),
                scope
            );
        }
    }

    #[test]
    fn adaptive_system_audio_and_explicit_playback_endpoint_are_explicit_and_exclusive() {
        let north = json!({"brand":"beitong"});
        let fly = json!({"brand":"flydigi"});
        let adaptive = json!({"audioResponse":"adaptive","audioSourceExplicit":true});
        let system = json!({"audioSourceScope":"system"});
        assert_eq!(
            requested_audio_scope(&north, &adaptive, &system).unwrap(),
            "system"
        );
        assert!(
            requested_audio_scope(
                &north,
                &adaptive,
                &json!({"audioSourceScope":"process","audioProcessId":"12:34"})
            )
            .is_err()
        );
        let endpoint = json!({"audioSourceScope":"system","audioEndpointId":"{headphones}"});
        assert_eq!(
            requested_audio_scope(&north, &adaptive, &endpoint).unwrap(),
            "system"
        );
        for bad in ["bad id", &"x".repeat(257)] {
            assert!(
                requested_audio_scope(
                    &north,
                    &adaptive,
                    &json!({"audioSourceScope":"system","audioEndpointId":bad})
                )
                .is_err()
            );
        }
        assert!(requested_audio_scope(&north, &json!({"audioResponse":"rhythm","audioSourceExplicit":false}), &json!({"audioSourceScope":"process","audioProcessId":"12:34","audioEndpointId":"{headphones}"})).is_err());
        assert!(
            requested_audio_scope(
                &fly,
                &json!({"flydigiInputSource":"system","audioSourceExplicit":true}),
                &endpoint
            )
            .is_err()
        );
    }

    #[test]
    fn flydigi_source_targets_are_explicit_exclusive_and_never_fallback() {
        let system = json!({"flydigiInputSource":"system","audioSourceExplicit":true});
        let process = json!({"flydigiInputSource":"process","sourceMode":"deep"});
        let rear = json!({"flydigiInputSource":"rear","sourceMode":"custom"});
        assert_eq!(
            flydigi_source_args(&system, &json!({})).unwrap(),
            ["system"]
        );
        assert_eq!(
            flydigi_source_args(&process, &json!({"audioProcessId":"12:34"})).unwrap(),
            ["process", "12:34"]
        );
        assert_eq!(
            flydigi_source_args(
                &rear,
                &json!({"rearEndpointId":"{endpoint}","rearChannelMask":0x603})
            )
            .unwrap(),
            ["rear", "{endpoint}", "603"]
        );
        for bad in [
            json!({}),
            json!({"audioProcessId":"12:0"}),
            json!({"audioProcessId":"12:+34"}),
            json!({"audioProcessId":"12:34","rearEndpointId":"x","rearChannelMask":0x33}),
        ] {
            assert!(flydigi_source_args(&process, &bad).is_err());
        }
        for bad in [
            json!({}),
            json!({"rearEndpointId":"x","rearChannelMask":0x3f}),
            json!({"rearEndpointId":"x
X","rearChannelMask":0x33}),
            json!({"rearEndpointId":"x","rearChannelMask":0x33,"audioProcessId":"12:34"}),
        ] {
            assert!(flydigi_source_args(&rear, &bad).is_err());
        }
        assert!(flydigi_source_args(&system, &json!({"audioProcessId":"12:34"})).is_err());
        let telemetry = json!({"flydigiInputSource":"telemetry","sourceMode":"custom"});
        let telemetry_target =
            json!({"telemetryFormat":"fh6","telemetryPort":5310,"telemetrySenderPort":0});
        assert_eq!(
            flydigi_source_args(&telemetry, &telemetry_target).unwrap(),
            ["telemetry", "fh6", "5310", "0"]
        );
        assert!(flydigi_source_args(&system, &telemetry_target).is_err());
        for bad in [
            json!({"telemetryFormat":"auto","telemetryPort":5310,"telemetrySenderPort":0}),
            json!({"telemetryFormat":"fh6","telemetryPort":5300,"telemetrySenderPort":0}),
            json!({"telemetryFormat":"fh5","telemetryPort":5310,"telemetrySenderPort":0,"audioProcessId":"12:34"}),
            json!({"telemetryFormat":"fh5","telemetryPort":5310}),
        ] {
            assert!(flydigi_source_args(&telemetry, &bad).is_err());
        }
        let ring = json!({"flydigiInputSource":"apex-ring","sourceMode":"custom"});
        let target =
            json!({"apexMappingName":r"Local\my-approved-provider","apexProducerIdentity":"12:34"});
        assert_eq!(
            flydigi_source_args(&ring, &target).unwrap(),
            ["apex-ring", r"Local\my-approved-provider", "12", "34"]
        );
        assert!(flydigi_source_args(&system, &target).is_err());
        assert!(
            flydigi_source_args(
                &ring,
                &json!({"apexMappingName":"Global:test","apexProducerIdentity":"12:34"})
            )
            .is_err()
        );
        assert!(flydigi_source_args(&ring,&json!({"apexMappingName":r"Local\x","apexProducerIdentity":"12:34","audioProcessId":"12:34"})).is_err());
        assert!(
            flydigi_source_args(
                &json!({"flydigiInputSource":"rear","sourceMode":"deep"}),
                &json!({"rearEndpointId":"x","rearChannelMask":0x33})
            )
            .is_err()
        );
    }

    #[test]
    fn flydigi_worker_args_are_continuous_and_never_native_or_betong() {
        let args = flydigi_worker_args(
            "APEX5Studio_1",
            "1234",
            "2501",
            r"\\?\hid#vid_37d7&pid_2501&mi_00#x",
            "11111111111111111111111111111111",
            r"Local\BTHaptics.FlydigiDirectGripLease.test",
            "0000000000000001",
            "123456789",
        );
        assert_eq!(args[0], "--flydigi-direct-grip-v2");
        assert_eq!(args[5], "11111111111111111111111111111111");
        assert_eq!(args[6], r"Local\BTHaptics.FlydigiDirectGripLease.test");
        assert_eq!(args[7], "0000000000000001");
        assert_eq!(args[8], "123456789");
        assert!(!args.iter().any(|arg| arg == "--flydigi-grip"));
        for forbidden in ["--native-rhythm", "--adaptive-process", "--forza-horizon-5"] {
            assert!(!args.iter().any(|arg| arg == forbidden), "{forbidden}");
        }
        assert_eq!(
            label(&flydigi_device(), &json!({})),
            "Rust · 飞智 APEX 5 双握把音频"
        );
        assert!(
            ds_device_error(&flydigi_device(), false)
                .unwrap()
                .contains("DS 输出")
        );
    }

    #[test]
    fn flydigi_native_and_unverified_start_are_rejected_before_spawn() {
        let _ = ENGINE_PATH.set(PathBuf::from("engine-fixture"));
        let root = sandbox();
        let app = test_app(&root);
        let device = flydigi_device();
        let id = device["id"].clone();
        // Native/DS is rejected by the capability table, not the UI.
        let mut session = Session::default();
        let error = session
            .start(
                &app,
                &json!({"mode":"native","pid":"2501","deviceId":id}),
                device.clone(),
                json!({"sourceMode":"deep","audioResponse":"continuous","grip":true,
                    "audioGrip":true,"gripContinuous":true,"shoulder":false,"trigger":false}),
            )
            .unwrap_err();
        assert!(error.to_string().contains("DS 输出"), "{error}");
        assert!(!session.active());
        // Audio start requires live physical-container and exact-slot
        // confirmation. A fixture with no real device must fail before spawn.
        let profile = config::normalize(
            &device,
            json!({"sourceMode":"deep","audioResponse":"rhythm","grip":true,
                "audioGrip":true,"shoulder":true,"trigger":true}),
        );
        assert_eq!(profile["audioResponse"], "continuous");
        assert_eq!(profile["sourceMode"], "deep");
        let error = session
            .start(
                &app,
                &json!({"mode":"audio","pid":"2501","deviceId":id}),
                device,
                profile,
            )
            .unwrap_err();
        assert!(error.to_string().contains("直接 HID"), "{error}");
        assert!(!session.active());
        assert_eq!(session.status()["workerActive"], false);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn active_audio_session_rejects_source_mode_change_while_saving() {
        let root = sandbox();
        let (session, shared) = fake_session("source-mode-guard");
        let id = "a".repeat(64);
        {
            let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
            r.mode = Mode::Audio;
            r.profile = json!({"audioResponse":"rhythm","sourceMode":"custom",
                "grip":true,"audioGrip":true});
        }
        let device = device();
        let error = session
            .save(
                &root,
                &device,
                "profile",
                json!({"audioResponse":"rhythm","sourceMode":"pure",
                    "grip":true,"audioGrip":true}),
                Some(&id),
                None,
            )
            .unwrap_err();
        assert!(error.to_string().contains("来源模式"), "{error}");
        assert_eq!(
            shared.lock().unwrap_or_else(|e| e.into_inner()).profile["sourceMode"],
            "custom"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn active_flydigi_session_cannot_change_grip_style_via_profile_save() {
        let root = sandbox();
        let (session, shared) = fake_session("flydigi-style-guard");
        let mut device = flydigi_device();
        let id = "a".repeat(64);
        device["id"] = json!(id);
        {
            let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
            r.mode = Mode::Audio;
            r.device = device.clone();
            r.profile = json!({"audioResponse":"continuous","sourceMode":"deep",
                "grip":true,"audioGrip":true,"flydigiGripStyle":"clear","flydigiInputSource":"process"});
        }
        let error=session.save(&root,&device,"profile",
            json!({"audioResponse":"continuous","sourceMode":"deep","grip":true,"audioGrip":true,"flydigiGripStyle":"rich","flydigiInputSource":"process"}),
            Some(&id),None).unwrap_err();
        assert!(error.to_string().contains("握把层次"), "{error}");
        assert_eq!(
            shared.lock().unwrap_or_else(|e| e.into_inner()).profile["flydigiGripStyle"],
            "clear"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn active_audio_session_rejects_enabling_adapter_under_explicit_mode() {
        let root = sandbox();
        let (session, shared) = fake_session("adapter-guard");
        let id = "a".repeat(64);
        {
            let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
            r.mode = Mode::Audio;
            r.profile = json!({"audioResponse":"rhythm","sourceMode":"deep",
                "grip":true,"audioGrip":true,"adapterInput":false});
        }
        let device = device();
        let error = session
            .save(
                &root,
                &device,
                "profile",
                json!({"audioResponse":"rhythm","sourceMode":"deep",
                    "grip":true,"audioGrip":true,"adapterInput":true}),
                Some(&id),
                None,
            )
            .unwrap_err();
        assert!(error.to_string().contains("适配器"), "{error}");
        let run = shared.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(run.profile["sourceMode"], "deep");
        assert_eq!(run.profile["adapterInput"], false);
        drop(run);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stderr_keeps_first_reason_and_cleanup_without_paths_or_long_text() {
        let (_, shared) = fake_session("stderr");
        let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
        r.record_error("CONTROL open 32 拒绝访问");
        r.record_error("NATIVE_HID_CLEAR_UNCONFIRMED write zero failed");
        r.record_error("third line ignored");
        assert_eq!(r.error, "CONTROL open 32 拒绝访问");
        assert_eq!(r.cleanup, "NATIVE_HID_CLEAR_UNCONFIRMED write zero failed");
        r.finish(false, Path::new("nonexistent-root"));
        let message = r.status["message"].as_str().unwrap();
        assert!(message.contains("控制接口被占用或拒绝访问"), "{message}");
        assert!(message.contains("清理结果：手柄输出异常"), "{message}");

        let (_, shared) = fake_session("sanitize");
        let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
        r.record_error("cleanup pending after timeout");
        r.record_error("AUDIO_PROCESS_EXITED");
        assert_eq!(r.error, "AUDIO_PROCESS_EXITED");
        assert_eq!(r.cleanup, "cleanup pending after timeout");
        r.error.clear();
        r.cleanup.clear();
        r.record_error("open failed at C:\\Users\\alice\\secret\\file.bin\tnext");
        assert_eq!(r.error, "open failed at <路径> next");
        r.error.clear();
        r.record_error(&"x".repeat(500));
        assert_eq!(r.error.chars().count(), 201);
        assert!(r.error.ends_with('…'));
    }

    #[test]
    fn diagnostics_v1_is_opt_in_and_scoped_to_the_session() {
        let (off, _) = fake_session("diag-off");
        assert!(off.status()["diagnosticsV1"].is_null());
        let (_, shared) = fake_session("diag-on");
        {
            let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
            r.diag = Diagnostics::new("run-on", true);
            r.line("READY");
            // Cumulative rises are reported repeatedly; only differences count.
            for _ in 0..3 {
                r.line("D6 5 0 8 0 0 0 1 2 0 0 0 0 0 0 0 0 0 0");
            }
            r.line("STUDIO 1 32 0 0 0 0 21 36 2 2");
            r.line("INPUT_DIAG v1 raw=10 map=10 ok=10 err=0 max_us=120");
            r.line("INPUT_EDGE v1 kind=mapped seq=10 keys=20F0 touch=0");
            r.line(
                "FEEDBACK_DIAG v1 L_up=2 L_dup=0 L_age_ms=4 L_mode=2 L_force=40 L_reason=pulse-budget L_fail=0 R_up=0 R_dup=0 R_age_ms=-1 R_mode=0 R_force=0 R_reason=none R_fail=0 batches=1 rejected=0 frames=2 conflicts=0",
            );
        }
        let session = Session {
            run: Some(shared.clone()),
            ..Default::default()
        };
        let status = session.status();
        let diag = &status["diagnosticsV1"];
        assert_eq!(diag["version"], 1);
        assert_eq!(diag["runId"], "run-on");
        assert_eq!(diag["layers"]["audioIn"]["state"], "observed");
        assert_eq!(diag["layers"]["gatedOut"]["state"], "observed");
        assert_eq!(diag["layers"]["scheduled"]["state"], "observed");
        assert_eq!(diag["layers"]["physical"]["state"], "observed");
        assert_eq!(diag["layers"]["mapped"]["state"], "observed");
        assert_eq!(diag["layers"]["submitted"]["state"], "observed");
        assert_eq!(diag["layers"]["virtualObserved"]["state"], "pending");
        assert_eq!(diag["layers"]["gameAction"]["state"], "pending");
        assert_eq!(diag["layers"]["felt"]["state"], "pending");
        let edges = diag["edges"].as_array().unwrap();
        assert!(edges.iter().all(|e| e["runId"] == "run-on"));
        let rises: Vec<_> = edges.iter().filter(|e| e["result"] == "rise").collect();
        assert_eq!(rises.len(), 2, "{rises:?}");
        assert!(
            rises
                .iter()
                .any(|e| e["side"] == "L shoulder" && e["reason"] == "rises=1")
        );
        assert!(
            rises
                .iter()
                .any(|e| e["side"] == "R shoulder" && e["reason"] == "rises=2")
        );
        assert!(
            edges
                .iter()
                .any(|e| e["result"] == "change" && e["layer"] == "mapped")
        );
        assert!(
            edges
                .iter()
                .any(|e| e["result"] == "pulse-budget" && e["side"] == "L" && e["mode"] == 2)
        );
        assert_eq!(session.diagnostics()["layers"], diag["layers"]);

        let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
        r.line("AUDIO_RECONNECT");
        assert!(r.diag.snapshot()["edges"].as_array().unwrap().is_empty());
        assert_eq!(r.diag.snapshot()["layers"]["audioIn"]["state"], "pending");
        // After reconnect the cumulative rise baseline is cleared.
        r.line("D6 5 0 8 0 0 0 1 2 0 0 0 0 0 0 0 0 0 0");
        assert!(
            r.diag.snapshot()["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["result"] == "rise")
        );
        // A different session cannot receive the old run's events or id.
        let mut other = Diagnostics::new("run-new", true);
        other.record("engine", "audioIn", None, None, "ready", None);
        assert_eq!(other.snapshot()["runId"], "run-new");
        assert_eq!(other.snapshot()["seq"], 1);
        assert_eq!(other.snapshot()["edges"][0]["runId"], "run-new");
    }

    #[test]
    fn diagnostics_separate_zero_writes_failures_and_software_loopback() {
        let (_, shared) = fake_session("diag-errors");
        {
            let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
            r.diag = Diagnostics::new("run-errors", true);
            // Software loopback has no physical controller.
            r.line("BTH_LOOPBACK_READY v1");
            // A lightbar report is display data, not scheduled output.
            r.line("LIGHTBAR v1 state=rgb r=1 g=2 b=3 source=host age_ms=0");
            // Zero output rate is not proof of a successful write.
            r.line("OUTPUT_RATE 0.0");
            let snap = r.diag.snapshot();
            assert_eq!(snap["layers"]["physical"]["state"], "pending");
            // Loopback readiness alone is not independent proof that the
            // virtual controller is visible to a target process.
            assert_eq!(snap["layers"]["virtualObserved"]["state"], "pending");
            assert_eq!(snap["layers"]["scheduled"]["state"], "pending");
            assert_eq!(snap["layers"]["writeOk"]["state"], "pending");
            assert_eq!(snap["layers"]["writeOk"]["count"], 0);
            let edges = snap["edges"].as_array().unwrap();
            assert!(edges.iter().any(|e| e["result"] == "rate-zero"
                && e["layer"] == "writeOk"
                && e["reason"] == "output_rate_zero"));
            assert!(
                edges
                    .iter()
                    .any(|e| e["result"] == "bridge-ready" && e["layer"] == "virtualObserved")
            );
            // A positive rate plus a real failure: failure stays visible.
            r.line("OUTPUT_RATE 42.0");
            r.line("NATIVE_HID_CLEAR_UNCONFIRMED write failed");
            let snap = r.diag.snapshot();
            assert_eq!(snap["layers"]["writeOk"]["state"], "failed");
            assert_eq!(snap["layers"]["writeOk"]["count"], 1);
            assert_eq!(snap["layers"]["writeOk"]["failed"], 1);
            // A lost layer is never marked observed.
            r.line("INPUT_DIAG v1 raw=10 map=10 ok=0 err=1 max_us=50");
            let snap = r.diag.snapshot();
            assert_eq!(snap["layers"]["submitted"]["state"], "failed");
            assert_eq!(snap["layers"]["submitted"]["count"], 0);
            let edges = snap["edges"].as_array().unwrap();
            assert!(edges.iter().any(|e| e["result"] == "lost"
                && e["layer"] == "submitted"
                && e["reason"] == "send_ok=0"));
            // Feedback failure and side detail reach the layered export.
            r.line(
                "FEEDBACK_DIAG v1 L_up=1 L_dup=0 L_age_ms=4 L_mode=2 L_force=40 L_reason=none L_fail=3 R_up=0 R_dup=0 R_age_ms=-1 R_mode=0 R_force=0 R_reason=none R_fail=0 batches=1 rejected=0 frames=1 conflicts=0",
            );
            let snap = r.diag.snapshot();
            let edges = snap["edges"].as_array().unwrap();
            assert!(edges.iter().any(|e| e["side"] == "L"
                && e["mode"] == 2
                && e["result"] == "error"
                && e["reason"] == "feedback_fail=3"));
        }
    }

    #[test]
    fn diagnostics_count_frames_once_across_edges_and_summaries() {
        let (_, shared) = fake_session("batch");
        let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
        r.diag = Diagnostics::new("run", true);
        r.line("INPUT_EDGE v1 kind=raw seq=1 keys=1000 lt=0 rt=0");
        r.line("INPUT_EDGE v1 kind=mapped seq=1 raw_seq=1 keys=0020 touch=0");
        r.line("INPUT_EDGE v1 kind=submitted seq=1 mapped_seq=1 ok=1");
        r.line("INPUT_RATE elapsed_ms=1000 ds_writes=1");
        r.line("INPUT_DIAG v1 raw=1 map=1 ok=1 err=0 max_us=55");
        let v = r.diag.snapshot();
        for name in ["physical", "mapped", "submitted"] {
            assert_eq!(v["layers"][name]["count"], 1);
        }
        assert!(
            v["edges"][1]["reason"]
                .as_str()
                .unwrap()
                .contains("raw_seq=1")
        );
        assert_eq!(v["edges"][2]["result"], "success");
        r.line("INPUT_RATE elapsed_ms=1000 ds_writes=250");
        r.line("INPUT_DIAG v1 raw=250 map=250 ok=250 err=0");
        assert_eq!(r.diag.snapshot()["layers"]["submitted"]["count"], 251);
        r.diag.reset();
        r.line("STUDIO 1 50 0 0 0 0 0 0 2 2");
        r.line("D6 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0");
        assert_eq!(r.diag.snapshot()["layers"]["gatedOut"]["state"], "pending");
        r.line("BRIDGE_LEVELS 0 0 0 0 0 0 1 1");
        r.line("FEEDBACK_DIAG v1 L_up=5 R_up=0 frames=8");
        assert_eq!(r.diag.snapshot()["layers"]["scheduled"]["state"], "pending");
        r.line("FEEDBACK_DIAG v1 L_up=6 L_reason=outside-zone L_mode=0 L_fail=0");
        let idle = r.diag.snapshot();
        assert_eq!(idle["layers"]["scheduled"]["state"], "pending");
        assert!(
            idle["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["reason"] == "outside-zone" && e["side"] == "L")
        );
        r.line("BRIDGE_LEVELS 0 10 0 0 0 0 1 1");
        assert_eq!(r.diag.snapshot()["layers"]["scheduled"]["count"], 1);
        r.line("INPUT_EDGE v1 kind=submitted seq=1 mapped_seq=2 ok=0");
        r.line("INPUT_DIAG v1 raw=1 map=1 ok=0 err=1");
        assert_eq!(r.diag.snapshot()["layers"]["submitted"]["failed"], 1);
        r.line("AUDIO_RECONNECT");
        r.line("INPUT_RATE elapsed_ms=1000 ds_writes=5");
        assert_eq!(r.diag.snapshot()["layers"]["submitted"]["count"], 5);
    }
    #[test]
    fn diagnostics_deduplicate_input_summary_and_split_input_edges() {
        let (_, shared) = fake_session("diag-edges");
        {
            let mut r = shared.lock().unwrap_or_else(|e| e.into_inner());
            r.diag = Diagnostics::new("run-edges", true);
            // Old protocol: only the per-second write count is available.
            r.line("INPUT_RATE elapsed_ms=1000 ds_writes=1 loop_period=1");
            assert_eq!(r.diag.snapshot()["layers"]["submitted"]["count"], 1);
            // Detailed diagnostics replace the fallback sample for that batch.
            r.line("INPUT_DIAG v1 raw=1 map=1 ok=1 err=0 max_us=100");
            let snap = r.diag.snapshot();
            assert_eq!(snap["layers"]["submitted"]["count"], 1);
            assert_eq!(snap["layers"]["submitted"]["state"], "observed");
            // Later summaries never double count once detailed stats exist.
            r.line("INPUT_RATE elapsed_ms=1000 ds_writes=1 loop_period=1");
            assert_eq!(r.diag.snapshot()["layers"]["submitted"]["count"], 1);
            // Raw, mapped and submitted edges are distinct.
            r.line("INPUT_EDGE v1 kind=raw seq=11 keys=1000 lt=0 rt=0");
            r.line("INPUT_EDGE v1 kind=mapped seq=11 raw_seq=11 keys=20F0 touch=0");
            r.line("INPUT_EDGE v1 kind=submitted seq=11 mapped_seq=11 ok=1");
            let snap = r.diag.snapshot();
            assert_eq!(snap["layers"]["physical"]["state"], "observed");
            assert_eq!(snap["layers"]["mapped"]["state"], "observed");
            let edges = snap["edges"].as_array().unwrap();
            assert!(edges.iter().any(|e| e["layer"] == "physical"
                && e["result"] == "change"
                && e["reason"].as_str().unwrap_or("").contains("seq=11")));
            assert!(edges.iter().any(|e| e["layer"] == "mapped"
                && e["result"] == "change"
                && e["reason"].as_str().unwrap_or("").contains("touch=0")));
            // A zero-activity feedback snapshot is not scheduling evidence.
            r.diag.reset();
            r.line(
                "FEEDBACK_DIAG v1 L_up=0 L_dup=0 L_age_ms=-1 L_mode=0 L_force=0 L_reason=none L_fail=0 R_up=0 R_dup=0 R_age_ms=-1 R_mode=0 R_force=0 R_reason=none R_fail=0 batches=1 rejected=0 frames=0 conflicts=0",
            );
            let snap = r.diag.snapshot();
            assert_eq!(snap["layers"]["scheduled"]["state"], "pending");
            assert_eq!(snap["layers"]["scheduled"]["count"], 0);
            // A failed submission edge stays a failure.
            r.line("INPUT_EDGE v1 kind=submitted seq=1 mapped_seq=12 ok=0");
            let snap = r.diag.snapshot();
            assert_eq!(snap["layers"]["submitted"]["state"], "failed");
            assert_eq!(snap["layers"]["submitted"]["failed"], 1);
        }
    }

    #[test]
    fn save_with_session_requires_matching_running_audio_session() {
        let root = sandbox();
        let id = "a".repeat(64);
        let device = json!({"pid":"5173","id":id,"path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","shoulders":true,"direct":true});
        let session_id = Uuid::new_v4().to_string();
        let body = json!({"audioResponse":"rhythm","grip":true,"audioGrip":true,"gripGain":33});
        let offline = Session::default();
        let error = offline
            .save(
                &root,
                &device,
                "profile",
                body.clone(),
                Some(&id),
                Some(&session_id),
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("运行中的手柄或会话已改变"),
            "{error}"
        );
        assert_eq!(
            config::read(&root, &device, "profile").unwrap()["gripGain"],
            config::defaults(&device)["profile"]["gripGain"]
        );
        assert!(config::backup(&root, &device, "audio").is_err());
        assert!(!root.join(format!("5173-{id}.json")).exists());
        // Offline saves without a sessionId remain available.
        let saved = offline
            .save(&root, &device, "profile", body, Some(&id), None)
            .unwrap();
        assert_eq!(saved["gripGain"], 33);
        // A non-audio session cannot accept a session-scoped hot update.
        let (native, _) = fake_session("ds-session");
        let error = native
            .save(
                &root,
                &device,
                "dualsense",
                json!({"gains":[1,2,3,4]}),
                Some(&id),
                Some(&session_id),
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("运行中的手柄或会话已改变"),
            "{error}"
        );
        assert_eq!(
            config::read(&root, &device, "dualsense").unwrap()["gains"][0],
            65
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn grip_switch_stops_only_the_observed_session() {
        let root = sandbox();
        let device = device();
        let sid = Uuid::new_v4();
        let (session, shared) = fake_session(&sid.to_string());
        // Observed idle while another tab started a session: reject, do not stop.
        let error = session.prepare_grip_switch(&device, None).unwrap_err();
        assert!(error.to_string().contains("会话已改变"), "{error}");
        assert!(shared.lock().unwrap().link.is_some());
        // A different session id must not stop the new session either.
        let error = session
            .prepare_grip_switch(&device, Some(Uuid::new_v4()))
            .unwrap_err();
        assert!(error.to_string().contains("会话已改变"), "{error}");
        assert!(shared.lock().unwrap().link.is_some());
        // Same model, different controller identity: reject without stopping.
        let mut other = device.clone();
        other["id"] = json!("b".repeat(64));
        let error = session.prepare_grip_switch(&other, Some(sid)).unwrap_err();
        assert!(error.to_string().contains("同型号的另一台手柄"), "{error}");
        assert!(shared.lock().unwrap().link.is_some());
        // A different controller model does not block this switch.
        let mut different = device.clone();
        different["pid"] = json!("5194");
        session.prepare_grip_switch(&different, None).unwrap();
        assert!(shared.lock().unwrap().link.is_some());
        // The matching observed session id stops that exact session.
        let watcher = shared.clone();
        let finish_root = root.clone();
        let monitor = thread::spawn(move || {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(2) {
                let mut r = watcher.lock().unwrap_or_else(|e| e.into_inner());
                if r.stop_at.is_some() {
                    r.closed = true;
                    r.finish(true, &finish_root);
                    return;
                }
                drop(r);
                thread::sleep(Duration::from_millis(5));
            }
        });
        session.prepare_grip_switch(&device, Some(sid)).unwrap();
        monitor.join().unwrap();
        assert!(shared.lock().unwrap().link.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn grip_switch_rejects_unconfirmed_clear() {
        let root = sandbox();
        let sid = Uuid::new_v4();
        let (session, shared) = fake_session(&sid.to_string());
        let device = device();
        let watcher = shared.clone();
        let finish_root = root.clone();
        let monitor = thread::spawn(move || {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(2) {
                let mut r = watcher.lock().unwrap_or_else(|e| e.into_inner());
                if r.stop_at.is_some() {
                    r.line("NATIVE_HID_CLEAR_UNCONFIRMED");
                    r.finish(false, &finish_root);
                    return;
                }
                drop(r);
                thread::sleep(Duration::from_millis(5));
            }
        });
        let error = session.prepare_grip_switch(&device, Some(sid)).unwrap_err();
        assert!(error.to_string().contains("未能确认手柄退振"), "{error}");
        assert_eq!(session.status()["state"], "error");
        monitor.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    fn ds_device(
        pid: &str,
        policy: &str,
        shoulders: bool,
        trigger: &str,
        motion: bool,
        isolation: bool,
    ) -> Value {
        json!({
            "pid": pid,
            "id": "a".repeat(64),
            "path": format!(r"\\?\hid#vid_20bc&pid_{}&mi_02#fixture", pid.to_ascii_lowercase()),
            "name": "fixture",
            "modelCode": "KP70C",
            "access": "ready",
            "direct": true,
            "input": true,
            "nativeRhythm": true,
            "shoulders": shoulders,
            "forceTriggers": trigger == "force",
            "nativeButtons": policy == "S6",
            "dsBridge": {
                "version": 1,
                "policy": policy,
                "eligible": true,
                "reason": null,
                "shoulders": shoulders,
                "triggerKind": trigger,
                "pulseEmulation": false,
                "motion": motion,
                "isolation": isolation
            }
        })
    }

    fn audio_profile(shoulder: bool, grip: bool, trigger: bool) -> Value {
        json!({
            "audioResponse": "rhythm",
            "shoulder": shoulder,
            "shoulderGain": 65,
            "grip": grip,
            "audioGrip": grip,
            "gripGain": 60,
            "trigger": trigger,
            "adaptiveTriggers": trigger
        })
    }

    #[test]
    fn cfg_01_effective_route_matrix_matches_policy_and_keeps_saved_preferences() {
        let ds = json!({
            "audioVibration": true,
            "triggerEffects": true,
            "triggerVibration": true,
            "motionEnabled": true,
            "touchEnabled": true
        });
        let audio = audio_profile(true, true, true);
        let s6 = ds_device("5174", "S6", true, "force", true, true);
        let route = ds_route_with_pulse(&s6, &ds, Some(&audio), false);
        assert_eq!(route.policy, Some(crate::capability::Policy::S6));
        assert!(route.use_game_force && route.game_owns_triggers);
        assert!(!route.use_game_pulse);
        assert!(route.effective_motion && route.effective_touch);
        assert_eq!(route.audio_channels, [true, true, false]);
        assert!(!route.audio_can_drive_triggers);
        let mut audio_ds = ds.clone();
        audio_ds["triggerEffects"] = json!(false);
        let route = ds_route_with_pulse(&s6, &audio_ds, Some(&audio), false);
        assert!(!route.game_owns_triggers);
        assert_eq!(route.audio_channels, [true, true, true]);
        assert!(route.audio_can_drive_triggers);

        let f4 = ds_device("515f", "F4", false, "force", false, false);
        let route = ds_route_with_pulse(&f4, &ds, Some(&audio), false);
        assert!(route.use_game_force && route.game_owns_triggers);
        assert!(!route.effective_motion && route.effective_touch);
        assert_eq!(route.audio_channels, [false, true, false]);

        let r4 = ds_device("5191", "R4", false, "rumble", false, false);
        let mut r4_ds = ds.clone();
        r4_ds["triggerVibration"] = json!(false);
        let route = ds_route_with_pulse(&r4, &r4_ds, Some(&audio), false);
        assert!(!route.use_game_force && !route.use_game_pulse);
        assert!(!route.game_owns_triggers);
        assert!(!route.effective_motion && route.effective_touch);
        assert_eq!(route.audio_channels, [false, true, true]);
        assert!(route.audio_can_drive_triggers);
        let route = ds_route_with_pulse(&r4, &r4_ds, Some(&audio), true);
        assert!(!route.use_game_pulse && !route.game_owns_triggers);
        let route = ds_route_with_pulse(&r4, &ds, Some(&audio), true);
        assert!(route.use_game_pulse && route.game_owns_triggers);
        assert_eq!(route.audio_channels, [false, true, false]);
        assert!(!route.audio_can_drive_triggers);

        let g4 = ds_device("5145", "G4", false, "none", false, false);
        let route = ds_route_with_pulse(&g4, &ds, Some(&audio), true);
        assert!(!route.use_game_force && !route.use_game_pulse);
        assert!(!route.game_owns_triggers && !route.audio_can_drive_triggers);
        assert!(!route.effective_motion && route.effective_touch);
        assert_eq!(route.audio_channels, [false, true, false]);
        // The route never mutates the saved preference records.
        assert_eq!(ds["triggerEffects"], true);
        assert_eq!(audio["shoulder"], true);
        assert_eq!(audio["trigger"], true);
    }

    #[test]
    fn cfg_01_control_map_uses_effective_values_without_clearing_preferences() {
        let (_, shared) = fake_session(&Uuid::new_v4().to_string());
        let mut run = shared.lock().unwrap();
        run.device = ds_device("5191", "R4", false, "rumble", false, false);
        run.profile = json!({
            "gains": [11, 22, 33, 44],
            "enabled": [true, true, true, true],
            "motionEnabled": true,
            "touchEnabled": true,
            "triggerEffects": true,
            "triggerVibration": false
        });
        publish(&run).unwrap();
        let values = {
            let map = &run.link.as_ref().unwrap().map;
            [
                map.get(4),
                map.get(8),
                map.get(12),
                map.get(16),
                map.get(20),
                map.get(28),
            ]
        };
        assert_eq!(values, [0, 0, 33, 44, 0, 1]);
        assert_eq!(run.profile["enabled"][0], true);
        assert_eq!(run.profile["gains"][0], 11);
        assert_eq!(run.profile["motionEnabled"], true);

        run.device = ds_device("5174", "S6", true, "force", true, true);
        publish(&run).unwrap();
        let map = &run.link.as_ref().unwrap().map;
        assert_eq!(
            [
                map.get(4),
                map.get(8),
                map.get(12),
                map.get(16),
                map.get(20),
                map.get(28)
            ],
            [11, 22, 33, 44, 1, 3]
        );
    }

    #[test]
    fn cfg_02_hot_ownership_change_preflights_with_the_audio_snapshot() {
        let root = sandbox();
        let device = ds_device("5174", "S6", true, "force", true, true);
        let requested = "a".repeat(64);
        let old = json!({
            "audioVibration": true,
            "triggerEffects": false,
            "gains": [65, 65, 65, 65],
            "enabled": [true, true, true, true]
        });
        config::write(&root, &device, "dualsense", old.clone()).unwrap();
        let (session, shared) = fake_session(&Uuid::new_v4().to_string());
        {
            let mut run = shared.lock().unwrap();
            run.device = device.clone();
            run.profile = old.clone();
            run.mix_audio = Some(audio_profile(false, false, true));
            let link = Link::audio(&format!("KP70Studio_{}", Uuid::new_v4().simple())).unwrap();
            run.mix = Some(link);
        }
        let mut next = old.clone();
        next["triggerEffects"] = json!(true);
        let error = session
            .save(
                &root,
                &device,
                "dualsense",
                next.clone(),
                Some(&requested),
                None,
            )
            .unwrap_err();
        assert!(error.to_string().contains("开启握把"), "{error}");
        assert_eq!(
            config::read(&root, &device, "dualsense").unwrap()["triggerEffects"],
            false
        );
        {
            let run = shared.lock().unwrap();
            assert_eq!(run.profile["triggerEffects"], false);
            assert_eq!(run.profile_version, 0);
        }

        // With a grip channel in the launch snapshot the same change is allowed.
        {
            let mut run = shared.lock().unwrap();
            run.mix_audio = Some(audio_profile(false, true, true));
        }
        let saved = session
            .save(
                &root,
                &device,
                "dualsense",
                next.clone(),
                Some(&requested),
                None,
            )
            .unwrap();
        assert_eq!(saved["triggerEffects"], true);
        assert_eq!(
            config::read(&root, &device, "dualsense").unwrap()["triggerEffects"],
            true
        );
        {
            let run = shared.lock().unwrap();
            assert_eq!(run.profile["triggerEffects"], true);
            assert_eq!(run.profile_version, 1);
            assert_eq!(run.link.as_ref().unwrap().map.get(20), 1);
            assert_eq!(run.mix_audio.as_ref().unwrap()["grip"], true);
        }

        // Without a launch snapshot, changing ownership requires a stop.
        {
            let mut run = shared.lock().unwrap();
            run.mix_audio = None;
        }
        let mut back = next.clone();
        back["triggerEffects"] = json!(false);
        let error = session
            .save(&root, &device, "dualsense", back, Some(&requested), None)
            .unwrap_err();
        assert!(error.to_string().contains("请先停止"), "{error}");
        assert_eq!(
            config::read(&root, &device, "dualsense").unwrap()["triggerEffects"],
            true
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn api_03_isolation_and_forged_dto_are_rejected_before_bridge_start() {
        let s6 = ds_device("5174", "S6", true, "force", true, true);
        assert_eq!(ds_device_error(&s6, true), None);
        let r4 = ds_device("5191", "R4", false, "rumble", false, false);
        assert_eq!(ds_device_error(&r4, false), None);
        let error = ds_device_error(&r4, true).unwrap();
        assert!(error.contains("isolation_unsupported"), "{error}");
        let mut forged = r4.clone();
        forged["dsBridge"]["shoulders"] = json!(true);
        assert!(ds_device_error(&forged, false).unwrap().contains("刷新"));
        let mut missing = r4.clone();
        missing.as_object_mut().unwrap().remove("dsBridge");
        assert!(ds_device_error(&missing, false).unwrap().contains("刷新"));
        let mut ambiguous = r4.clone();
        ambiguous["dsBridge"]["eligible"] = json!(false);
        ambiguous["dsBridge"]["reason"] = json!("ambiguous_device");
        assert!(
            ds_device_error(&ambiguous, false)
                .unwrap()
                .contains("只连接一只")
        );

        let root = sandbox();
        let profile = config::dualsense(json!({"audioVibration":false})).unwrap();
        for (forced, requested) in [(false, true), (true, false)] {
            let app = App {
                root: root.clone(),
                opt: Launch {
                    isolated: forced,
                    ..Launch::default()
                },
                build: String::new(),
                secret: String::new(),
                warning: None,
                visits: AtomicUsize::new(0),
                studio: Mutex::default(),
                operation: Mutex::default(),
                probe: Mutex::default(),
                audio_list: Mutex::default(),
                provider: Default::default(),
                device_io: Mutex::default(),
                keep_awake: Default::default(),
                closing: Default::default(),
                session: Default::default(),
            };
            let request = json!({
                "mode": "dualsense",
                "pid": "5191",
                "deviceId": "a".repeat(64),
                "isolatePhysical": requested
            });
            let mut session = Session::default();
            let error = session
                .start(&app, &request, r4.clone(), profile.clone())
                .unwrap_err();
            assert!(
                error.to_string().contains("isolation_unsupported"),
                "{error}"
            );
            assert!(!session.active());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn r3_launch_mapping_keeps_trigger_capability_and_hot_handoff_restores_audio() {
        let root = sandbox();
        let device = ds_device("5174", "S6", true, "force", true, true);
        let requested = "a".repeat(64);
        for response in ["rhythm", "adaptive"] {
            let mut audio = audio_profile(true, true, true);
            audio["audioResponse"] = json!(response);
            let ds = json!({
                "audioVibration": true,
                "triggerEffects": true,
                "triggerVibration": false,
                "gains": [65, 65, 65, 65],
                "enabled": [true, true, true, true]
            });
            let route = ds_route(&device, &ds, Some(&audio));
            assert!(route.game_owns_triggers);
            assert_eq!(route.static_audio_channels, [true, true, true]);
            assert_eq!(route.audio_channels, [true, true, false]);
            let bytes = mix_settings(&device, &audio, &route).unwrap();
            assert_eq!(bytes[abi::GRIP], 1, "{response}");
            assert_eq!(
                bytes[abi::TRIGGER],
                1,
                "{response} mapping keeps trigger slot"
            );
            assert_eq!(bytes[abi::SHOULDER], 1, "{response}");
            let old = ds.clone();
            config::write(&root, &device, "dualsense", old.clone()).unwrap();
            let (session, shared) = fake_session(&Uuid::new_v4().to_string());
            {
                let mut run = shared.lock().unwrap();
                run.device = device.clone();
                run.profile = old.clone();
                run.mix_audio = Some(audio.clone());
                let link = Link::audio(&format!("KP70Studio_{}", Uuid::new_v4().simple())).unwrap();
                link.write_audio(&bytes);
                run.mix = Some(link);
                publish(&run).unwrap();
                assert_eq!(run.link.as_ref().unwrap().map.get(20), 1);
            }
            let mut next = old.clone();
            next["triggerEffects"] = json!(false);
            session
                .save(&root, &device, "dualsense", next, Some(&requested), None)
                .unwrap();
            let run = shared.lock().unwrap();
            assert_eq!(run.link.as_ref().unwrap().map.get(20), 0, "{response}");
            let audio_map = &run.mix.as_ref().unwrap().map;
            assert_eq!(audio_map.get(abi::TRIGGER), 1, "{response}");
            assert_eq!(audio_map.get(abi::GRIP), 1, "{response}");
            assert_eq!(run.profile["triggerEffects"], false);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn r5_host_parses_bridge_diagnostics_and_keeps_first_failure_and_exit() {
        let (session, shared) = fake_session("r5");
        {
            let mut run = shared.lock().unwrap();
            run.diag = Diagnostics::new("r5", true);
            for line in [
                "BRIDGE_POLICY v1 pid=5174 policy=S6 p1=0 isolate=0",
                "BRIDGE_EFFECTIVE v1 touch=1 motion=1 game_triggers=1 owns_bit=1",
                "BRIDGE_REJECT v1 reason=r4_p1_closed",
                "BRIDGE_ENGINE v1 pid=5174 policy=S6 p1=0 dry_run=0",
                "BRIDGE_DIAG v1 frames_total=2 source=game game_owns=1 target=1,2,3,4,5,6 cmds_interval=76:0,16:1,56:0,35:0 writes_interval=1 audio_samples_total=0",
                "BRIDGE_FAIL v1 code=hid_write_error",
                "BRIDGE_FAIL v1 code=stale_feedback",
                r"BRIDGE_FAIL v1 C:\Users\secret\path",
                "BRIDGE_EXIT v1 frames_total=2 source=game target=1,2,3,4,5,6 cmds_total=76:0,16:1,56:0,35:0 writes_total=1 audio_samples_total=0",
            ] {
                run.line(line);
            }
        }
        let diagnostics = session.diagnostics();
        assert_eq!(diagnostics["bridge"]["policy"]["pid"], "5174");
        assert_eq!(diagnostics["bridge"]["effective"]["game_triggers"], "1");
        assert_eq!(diagnostics["bridge"]["reject"]["reason"], "r4_p1_closed");
        assert_eq!(diagnostics["bridge"]["engine"]["policy"], "S6");
        assert_eq!(
            diagnostics["bridge"]["lastInterval"]["writes_interval"],
            "1"
        );
        assert_eq!(diagnostics["bridge"]["exit"]["writes_total"], "1");
        assert_eq!(diagnostics["bridge"]["failures"], 2);
        assert_eq!(
            diagnostics["bridge"]["firstFailure"]["code"],
            "hid_write_error"
        );
        assert_eq!(
            diagnostics["bridge"]["lastFailure"]["code"],
            "stale_feedback"
        );
        assert!(!diagnostics.to_string().contains("secret"));

        let (off, _) = fake_session("r5-off");
        assert!(off.diagnostics().is_null());
        shared.lock().unwrap().diag.reset();
        assert_eq!(session.diagnostics()["bridge"]["policy"]["pid"], "5174");
        assert_eq!(session.diagnostics()["bridge"]["failures"], 2);
        assert_eq!(session.diagnostics()["bridge"]["exit"]["writes_total"], "1");
    }

    #[test]
    fn r5_terminal_diagnostics_are_readable_after_stop_and_finish() {
        let root = sandbox();
        let id = Uuid::new_v4().to_string();
        let (session, shared) = fake_session(&id);
        {
            let mut run = shared.lock().unwrap();
            run.diag = Diagnostics::new(&id, true);
            run.line("BRIDGE_ENGINE v1 pid=5191 policy=R4 p1=0 dry_run=0");
        }
        assert_eq!(session.diagnostics()["bridge"]["engine"]["pid"], "5191");
        session.stop(None).unwrap();
        assert_eq!(
            session.diagnostics()["bridge"]["engine"]["pid"],
            "5191",
            "stopping state still exposes the live diagnostic snapshot"
        );
        {
            let mut run = shared.lock().unwrap();
            run.line(
                "BRIDGE_EXIT v1 frames_total=42 source=audio target=0,0,20,0,0,0 cmds_total=76:0,16:3,56:0,35:0 writes_total=3 audio_samples_total=40",
            );
            run.line("BTH_LOOPBACK_CLOSED v1");
            run.finish(true, &root);
        }
        let status = session.status();
        assert_eq!(status["state"], "stopped");
        let diagnostics = session.diagnostics();
        assert_eq!(diagnostics["runId"], id);
        assert_eq!(diagnostics["bridge"]["engine"]["pid"], "5191");
        assert_eq!(diagnostics["bridge"]["exit"]["writes_total"], "3");
        assert_eq!(diagnostics["bridge"]["exit"]["audio_samples_total"], "40");
        assert_eq!(
            diagnostics["bridge"]["exit"]["cmds_total"],
            "76:0,16:3,56:0,35:0"
        );
        // These are two independent reads of a live monotonic snapshot;
        // a scheduler tick between them is not loss of terminal diagnostics.
        // Check monotonic time separately, and keep every other field strict.
        let mut earlier = status["diagnosticsV1"].clone();
        let mut later = diagnostics;
        assert!(later["tMonoMs"].as_u64().unwrap() >= earlier["tMonoMs"].as_u64().unwrap());
        earlier.as_object_mut().unwrap().remove("tMonoMs");
        later.as_object_mut().unwrap().remove("tMonoMs");
        assert_eq!(earlier, later);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn r5_terminal_error_diagnostics_clear_when_a_new_start_fails() {
        let root = sandbox();
        let (mut session, shared) = fake_session(&Uuid::new_v4().to_string());
        {
            let mut run = shared.lock().unwrap();
            run.diag = Diagnostics::new("terminal-error", true);
            run.line("BRIDGE_FAIL v1 code=stale_feedback");
            run.line(
                "BRIDGE_EXIT v1 frames_total=1 source=none target=0,0,0,0,0,0 cmds_total=76:0,16:0,56:0,35:0 writes_total=0 audio_samples_total=0",
            );
            run.finish(false, &root);
        }
        let status = session.status();
        assert_eq!(status["state"], "error");
        let diagnostics = session.diagnostics();
        assert_eq!(diagnostics["runId"], "terminal-error");
        assert_eq!(
            diagnostics["bridge"]["firstFailure"]["code"],
            "stale_feedback"
        );
        assert_eq!(diagnostics["bridge"]["exit"]["writes_total"], "0");
        let app = App {
            root: root.clone(),
            opt: Launch::default(),
            build: String::new(),
            secret: String::new(),
            warning: None,
            visits: AtomicUsize::new(0),
            studio: Mutex::default(),
            operation: Mutex::default(),
            probe: Mutex::default(),
            audio_list: Mutex::default(),
            provider: Default::default(),
            device_io: Mutex::default(),
            keep_awake: Default::default(),
            closing: Default::default(),
            session: Default::default(),
        };
        let error = session
            .start(
                &app,
                &json!({"mode": "dualsense"}),
                Value::Null,
                Value::Null,
            )
            .unwrap_err();
        assert!(error.to_string().contains("未启用桥接"), "{error}");
        assert!(session.diagnostics().is_null());
        assert_eq!(session.status()["state"], "stopped");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn r5_terminal_diagnostics_stay_null_when_disabled() {
        let root = sandbox();
        let (session, shared) = fake_session(&Uuid::new_v4().to_string());
        {
            let mut run = shared.lock().unwrap();
            run.line("BRIDGE_FAIL v1 code=stale_feedback");
            run.stop_at = Some(Instant::now());
            run.line("BTH_LOOPBACK_CLOSED v1");
            run.finish(true, &root);
        }
        assert_eq!(session.status()["state"], "stopped");
        assert!(session.diagnostics().is_null());
        assert!(session.status()["diagnosticsV1"].is_null());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ds_policy_and_route_require_matching_20bc_internal_path() {
        let s6 = ds_device("5174", "S6", true, "force", true, true);
        assert_eq!(ds_policy(&s6), Some(crate::capability::Policy::S6));
        assert!(ds_device_error(&s6, true).is_none());

        let mut cross_vendor = s6.clone();
        cross_vendor["path"] = json!(r"\\?\hid#vid_20dd&pid_5174&mi_02#fixture");
        assert_eq!(ds_policy(&cross_vendor), None);
        assert_eq!(ds_route(&cross_vendor, &json!({}), None).policy, None);
        assert!(ds_device_error(&cross_vendor, false).is_some());

        let mut missing_path = s6;
        missing_path.as_object_mut().unwrap().remove("path");
        assert_eq!(ds_policy(&missing_path), None);
        assert!(ds_device_error(&missing_path, false).is_some());

        let flydigi = flydigi_device();
        assert_eq!(ds_policy(&flydigi), None);
        assert!(ds_device_error(&flydigi, false).is_some());
    }

    #[test]
    #[cfg(feature = "wireless-receiver-lab")]
    fn receiver_validation_ready_and_cleanup_are_not_physical_acceptance() {
        for (identity, marker, state) in [
            (false, "FLYDIGI_GRIP_CLEAR_OK", "error"),
            (true, "", "error"),
            (true, "FLYDIGI_GRIP_CLEAR_UNCONFIRMED", "error"),
            (true, "FLYDIGI_GRIP_CLEAR_OK", "stopped"),
        ] {
            let (_, shared) = fake_session("receiver-no-hardware");
            let mut r = shared.lock().unwrap();
            r.mode = Mode::Audio;
            r.start_kind = StartKind::ReceiverValidation;
            r.device = flydigi_device();
            r.status["state"] = json!("starting");
            r.status["running"] = json!(false);
            r.status["directGripClear"] = json!("pending");
            r.status["directGripContinuousVerified"] = json!(false);
            if identity {
                r.line("FLYDIGI_RECEIVER_VALIDATION_READY");
            }
            r.line("READY");
            assert_eq!(r.status["running"], identity);
            if !marker.is_empty() {
                r.line(marker);
            }
            r.finish(true, Path::new("nonexistent-root"));
            assert_eq!(r.status["state"], state);
            assert_eq!(r.status["directGripMaxLevel"], 26);
            assert_eq!(r.status["directGripContinuousVerified"], false);
            if state == "stopped" {
                assert!(field(&r.status, "message").contains("非物理实感确认"));
            }
        }
    }

    // Exercise the actual monitor's two pipe readers, real lease map and
    // endpoint settings publication. The mock producer never opens a HID
    // device, WASAPI, or an application profile directory.
    #[cfg(any(
        feature = "wireless-receiver-lab",
        feature = "wireless-receiver-process"
    ))]
    fn receiver_monitor_fixture(engine: Option<&Path>, scenario: &str, revoked: bool) {
        let root = sandbox();
        let id = Uuid::new_v4();
        let daily = scenario.starts_with("daily-");
        #[cfg(all(
            feature = "wireless-receiver-process",
            not(feature = "wireless-receiver-lab")
        ))]
        let kind = StartKind::ReceiverProcess;
        #[cfg(feature = "wireless-receiver-lab")]
        let kind = StartKind::ReceiverValidation;
        assert_eq!(kind.receiver_process(), daily);
        let name = format!(
            "{}{}",
            if daily {
                crate::flydigi_lease::RECEIVER_PROCESS_SESSION_PREFIX
            } else {
                "APEX5Studio_"
            },
            id.simple()
        );
        let lease_name = format!(
            "{}{}",
            if daily {
                crate::flydigi_lease::RECEIVER_PROCESS_LEASE_PREFIX
            } else {
                crate::flydigi_lease::PREFIX
            },
            id.simple()
        );
        let token = id.as_u128() as u64;
        assert_ne!(token, 0);
        let birth = platform::start_time().unwrap();
        let (session, shared) = fake_session(&id.to_string());
        {
            let mut r = shared.lock().unwrap();
            r.mode = Mode::Audio;
            r.start_kind = kind;
            r.device = flydigi_device();
            r.device["receiverGrip"] = json!({"identityCandidate":true});
            if daily {
                r.device["receiverProcessGrip"] = json!({"candidate":true});
            }
            r.device["directGripCandidate"] = json!(false);
            r.device["channelCount"] = json!(0);
            r.profile = config::defaults(&r.device)["profile"].clone();
            r.profile["flydigiInputSource"] = json!("process");
            r.profile["audioSourceExplicit"] = json!(false);
            r.profile["sourceMode"] = json!("custom");
            r.gains = json!({});
            r.flags = config::audio_flags(&r.device, &r.profile).unwrap();
            r.link = Some(Link::audio(&name).unwrap());
            r.direct_lease =
                Some(FlydigiLease::new_for_route(&lease_name, token, birth, daily).unwrap());
            r.status = idle();
            r.status["state"] = json!("starting");
            r.status["workerActive"] = json!(true);
            r.status["sessionId"] = json!(id.to_string());
            r.status[if daily {
                "receiverProcess"
            } else {
                "receiverValidation"
            }] = json!(true);
            r.status["directGripClear"] = json!("pending");
            r.status["directGripOwnerVerified"] = json!(false);
            r.status["directGripContinuousVerified"] = json!(false);
            r.status["directGripMaxLevel"] = json!(26);
            r.status["audioSourceScope"] = json!("process");
            r.status["flydigiRequestedSource"] = json!("process");
            publish(&r).unwrap();
        }
        let mut command = if let Some(engine) = engine {
            let mut cmd = hidden(engine);
            cmd.args([
                "--self-test-wireless-host-monitor-v1",
                &name,
                &std::process::id().to_string(),
                &lease_name,
                &format!("{token:016x}"),
                &birth.to_string(),
                scenario,
            ]);
            cmd
        } else {
            let mut cmd = hidden(&std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "session::tests::receiver_validation_host_monitor_fixture_child",
                "--ignored",
                "--nocapture",
            ]);
            cmd.env("BT_PRIVATE_RECEIVER_MONITOR_FIXTURE", scenario);
            cmd
        };
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let watch = shared.clone();
        let log_root = root.clone();
        let handle = thread::spawn(move || monitor(child, watch, log_root, id));
        let mut ready_active = false;
        let mut invalid_while_running = false;
        let mut wrong_generation = false;
        let mut published = false;
        let mut normal_lease_lost = false;
        while !handle.is_finished() {
            {
                let r = shared.lock().unwrap();
                if let Some(lease) = &r.direct_lease {
                    use crate::flydigi_lease as schema;
                    let state = lease.map.get(schema::STATE_OFFSET) as u32;
                    wrong_generation |= lease.map.get(schema::ENDPOINT_GENERATION_OFFSET) != 1;
                    let live = r.status["running"] == true;
                    ready_active |= live && state == schema::STATE_ACTIVE;
                    invalid_while_running |= (live || daily) && state == schema::STATE_INVALID;
                    normal_lease_lost |= !revoked && state == schema::STATE_INVALID;
                    if let Some(link) = &r.link {
                        published |= live
                            && link.map.get(abi::PLAYBACK_GENERATION) == 1
                            && r.status["playbackGainPending"] == false;
                    }
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        handle.join().unwrap();
        let status = session.status();
        let log = fs::read_to_string(root.join("logs").join(format!("session-{id}.log"))).unwrap();
        let error = shared.lock().unwrap().error.clone();
        assert!(!wrong_generation, "{scenario}: lease epoch mutated\n{log}");
        assert!(
            ready_active && published,
            "{scenario}: no READY with live lease and published endpoint settings\n{log}"
        );
        assert!(
            !session.active(),
            "{scenario}: monitor leaked session ownership"
        );
        assert_eq!(status["directGripContinuousVerified"], false);
        assert_eq!(status["directGripClear"], "no-output", "{scenario}\n{log}");
        if revoked {
            assert!(
                invalid_while_running || (engine.is_some() && log.contains("lease_revoked=yes")),
                "{scenario}: no live lease revocation before child exit\n{log}"
            );
            assert_eq!(status["state"], "error", "{scenario}\n{log}");
            assert!(
                error.contains("FLYDIGI_RECEIVER_HOST_IPC_SYNTHETIC_FATAL"),
                "{scenario}: {error}\n{log}"
            );
        } else {
            assert!(
                !normal_lease_lost,
                "normal stdout revoked the lease before process exit\n{log}"
            );
            assert_eq!(status["state"], "stopped", "{scenario}\n{log}");
            assert!(
                error.is_empty(),
                "normal report was classified as stderr: {error}\n{log}"
            );
        }
        if engine.is_some() {
            assert!(
                log.contains("FLYDIGI_RECEIVER_HOST_IPC_TEST")
                    && log.contains("hardware=false")
                    && log.contains(if revoked {
                        "lease_revoked=yes"
                    } else {
                        "lease_revoked=no"
                    }),
                "{scenario}: missing independent engine fixture result\n{log}"
            );
            let summary = log
                .lines()
                .find(|line| line.contains("FLYDIGI_RECEIVER_HOST_IPC_TEST"))
                .unwrap();
            let count = |name: &str| {
                summary
                    .split_ascii_whitespace()
                    .find_map(|s| s.strip_prefix(name)?.parse::<u32>().ok())
                    .unwrap_or_default()
            };
            assert!(
                count("synthetic_nonzero=") > 0 && count("synthetic_zero=") > 0,
                "{scenario}: no actual mock DSP write/zero evidence\n{log}"
            );
            println!("{summary}");
        }
        assert!(
            log.contains("FLYDIGI_RECEIVER_WATCHDOG_STARTED")
                && log.contains("AUDIO_ENDPOINT 1")
                && log.contains("AUDIO_WAKE event")
                && log.contains(if daily {
                    "FLYDIGI_RECEIVER_PROCESS_READY"
                } else {
                    "FLYDIGI_RECEIVER_VALIDATION_READY"
                }),
            "{scenario}: fixture did not exercise the startup report sequence\n{log}"
        );
        // The uniquely allocated temp directory is not a user profile or repo.
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(feature = "wireless-receiver-lab")]
    #[ignore = "test binary subprocess entry only; never opens real devices"]
    fn receiver_validation_host_monitor_fixture_child() {
        // Only launched by the parent monitor test, with explicit scenario.
        let Ok(scenario) = env::var("BT_PRIVATE_RECEIVER_MONITOR_FIXTURE") else {
            return;
        };
        assert!(matches!(scenario.as_str(), "normal" | "failure"));
        println!();
        // Match the independent engine fixture's protocol; its real report
        // channel is exercised separately by the Release integration test.
        let marker =
            "FLYDIGI_RECEIVER_WATCHDOG_STARTED input_ttl_ms=250 uid_ttl_ms=500 pnp_ttl_ms=250";
        println!("{marker}");
        println!("AUDIO_ENDPOINT 1\tsynthetic-process:test.exe\tSynthetic");
        println!("AUDIO_WAKE event");
        println!("FLYDIGI_RECEIVER_VALIDATION_READY");
        println!("READY");
        thread::sleep(Duration::from_millis(250));
        if scenario != "normal" {
            eprintln!("FLYDIGI_RECEIVER_WATCHDOG_STOP: FLYDIGI_RECEIVER_HOST_IPC_SYNTHETIC_FATAL");
            thread::sleep(Duration::from_millis(500));
        }
        println!("FLYDIGI_GRIP_NO_OUTPUT");
        if scenario != "normal" {
            std::process::exit(1);
        }
    }

    #[test]
    #[cfg(feature = "wireless-receiver-lab")]
    fn receiver_validation_host_monitor_subprocess_distinguishes_diagnostic_and_fault() {
        receiver_monitor_fixture(None, "normal", false);
        receiver_monitor_fixture(None, "failure", true);
    }

    #[test]
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    #[ignore = "explicit isolated lab Release engine path required; mock transport only"]
    fn receiver_daily_host_monitor_real_engine_fixture() {
        let engine = PathBuf::from(
            env::var_os("BT_RECEIVER_HOST_FIXTURE_ENGINE")
                .expect("provide freshly built isolated lab fixture"),
        );
        assert!(engine.is_absolute() && engine.is_file());
        assert!(
            engine
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("bt-haptics-engine.exe")
                    || n.eq_ignore_ascii_case("bt-haptics-engine-lab.exe"))
        );
        let data = fs::read(&engine).unwrap();
        let marker = b"--self-test-wireless-host-monitor-v1";
        assert!(data.windows(marker.len()).any(|w| w == marker));
        receiver_monitor_fixture(Some(&engine), "daily-normal", false);
        receiver_monitor_fixture(Some(&engine), "daily-failure", true);
    }

    // Stronger integration: launched against the freshly built lab engine,
    // not a fake console line generator. That separate executable uses the
    // real report pump, scheduler, IPC readers and a mock transport only.
    #[test]
    #[cfg(feature = "wireless-receiver-lab")]
    #[ignore = "explicit lab Release engine path required; mock transport only"]
    fn receiver_validation_host_monitor_real_engine_fixture() {
        let engine = PathBuf::from(
            env::var_os("BT_RECEIVER_HOST_FIXTURE_ENGINE")
                .expect("provide the freshly built lab-only test engine"),
        );
        assert!(engine.is_absolute() && engine.is_file());
        assert!(
            engine
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("bt-haptics-engine.exe"))
        );
        let data = fs::read(&engine).unwrap();
        let marker = b"--self-test-wireless-host-monitor-v1";
        assert!(
            data.windows(marker.len()).any(|w| w == marker),
            "not the explicitly compiled receiver lab fixture"
        );
        receiver_monitor_fixture(Some(&engine), "normal", false);
        receiver_monitor_fixture(Some(&engine), "failure", true);
    }

    #[test]
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    fn receiver_startup_progress_cannot_publish_ready_or_resume_after_stop() {
        let (_, shared) = fake_session(&Uuid::new_v4().to_string());
        let mut r = shared.lock().unwrap();
        r.start_kind = StartKind::ReceiverProcess;
        r.status["state"] = json!("starting");
        r.status["running"] = json!(false);
        r.status["receiverProcess"] = json!(true);
        r.status["directGripClear"] = json!("pending");
        let before = r.pulse;
        r.line("FLYDIGI_RECEIVER_STARTUP_STAGE source-prepare");
        r.line(&format!(
            "FLYDIGI_RECEIVER_STARTUP_STAGE motion-window {} 3000",
            unsafe { GetTickCount() }
        ));
        assert_eq!(r.status["receiverStartupPhase"], "motion-window");
        assert_ne!(r.status["receiverIdentityChecked"], true);
        assert_eq!(r.status["running"], false);
        assert_eq!(
            r.pulse, before,
            "progress must not extend the startup deadline"
        );
        r.stop_at = Some(Instant::now());
        r.status["state"] = json!("stopping");
        r.line("FLYDIGI_RECEIVER_STARTUP_STAGE source-ready");
        r.line("FLYDIGI_RECEIVER_PROCESS_READY");
        r.line("READY");
        assert_eq!(r.status["receiverStartupPhase"], "motion-window");
        assert_eq!(r.status["running"], false);
        r.line("FLYDIGI_GRIP_NO_OUTPUT");
        r.record_error("FLYDIGI_RECEIVER_INPUT_NO_MOTION: startup phase=motion-window; reports=20");
        assert_eq!(r.status["directGripClear"], "no-output");
        assert!(r.failure.contains("收到新映射输入"));
        assert_eq!(r.status["running"], false);
    }
    #[test]
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    fn receiver_daily_host_deadline_and_wrong_marker_reject_rearming() {
        use crate::flydigi_lease as schema;
        for scenario in ["deadline", "fault", "wrong-marker"] {
            let id = Uuid::new_v4();
            let (_, shared) = fake_session(&id.to_string());
            let mut r = shared.lock().unwrap();
            r.mode = Mode::Audio;
            r.start_kind = StartKind::ReceiverProcess;
            r.device = flydigi_device();
            r.device["directGripCandidate"] = json!(false);
            r.device["receiverGrip"] = json!({"identityCandidate":true});
            r.device["receiverProcessGrip"] = json!({"candidate":true});
            r.profile = config::defaults(&r.device)["profile"].clone();
            r.link = Some(
                Link::audio(&format!(
                    "{}{}",
                    schema::RECEIVER_PROCESS_SESSION_PREFIX,
                    id.simple()
                ))
                .unwrap(),
            );
            r.direct_lease = Some(
                FlydigiLease::new_for_route(
                    &format!("{}{}", schema::RECEIVER_PROCESS_LEASE_PREFIX, id.simple()),
                    id.as_u128() as u64,
                    platform::start_time().unwrap(),
                    true,
                )
                .unwrap(),
            );
            r.status["state"] = json!("starting");
            r.status["running"] = json!(false);
            r.status["receiverProcess"] = json!(true);
            r.status["directGripClear"] = json!("pending");
            r.line(if scenario == "wrong-marker" {
                "FLYDIGI_RECEIVER_VALIDATION_READY"
            } else {
                "FLYDIGI_RECEIVER_PROCESS_READY"
            });
            r.line("READY");
            assert_eq!(r.status["running"], scenario != "wrong-marker");
            if scenario == "fault" {
                r.record_error("synthetic process owner fault");
            }
            let now = Instant::now();
            if scenario == "deadline" {
                assert_eq!(r.tick(now - Duration::from_secs(899)), None);
                assert_eq!(r.status["receiverRemainingSeconds"], 1);
                assert_eq!(
                    r.direct_lease
                        .as_ref()
                        .unwrap()
                        .map
                        .get(schema::STATE_OFFSET),
                    schema::STATE_ACTIVE as i32
                );
            }
            assert_eq!(
                r.tick(if scenario == "deadline" {
                    now - Duration::from_secs(900)
                } else {
                    now
                }),
                None
            );
            assert_eq!(r.status["state"], "stopping");
            assert_eq!(r.status["receiverRemainingSeconds"], 0);
            assert_eq!(
                r.direct_lease
                    .as_ref()
                    .unwrap()
                    .map
                    .get(schema::STATE_OFFSET),
                schema::STATE_INVALID as i32
            );
            // Host tick and a late old READY cannot resurrect an invalid lease.
            r.line("FLYDIGI_RECEIVER_PROCESS_READY");
            r.line("READY");
            r.tick(now);
            assert_eq!(
                r.direct_lease
                    .as_ref()
                    .unwrap()
                    .map
                    .get(schema::STATE_OFFSET),
                schema::STATE_INVALID as i32
            );
            assert_eq!(r.status["running"], false);
        }
    }

    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    fn daily_stop_pipe_fixture(scenario: &str) -> (Value, String, String) {
        use crate::flydigi_lease as schema;
        let root = sandbox();
        let id = Uuid::new_v4();
        let name = format!("{}{}", schema::RECEIVER_PROCESS_SESSION_PREFIX, id.simple());
        let armed = Object::event(&format!("{name}_fixture_armed"), true).unwrap();
        let fault_seen = Object::event(&format!("{name}_fixture_fault_seen"), true).unwrap();
        let (session, shared) = fake_session(&id.to_string());
        let session = Arc::new(session);
        {
            let mut r = shared.lock().unwrap();
            r.mode = Mode::Audio;
            r.start_kind = StartKind::ReceiverProcess;
            r.device = flydigi_device();
            r.device["directGripCandidate"] = json!(false);
            r.device["receiverGrip"] = json!({"identityCandidate":true});
            r.device["receiverProcessGrip"] = json!({"candidate":true});
            r.profile = config::defaults(&r.device)["profile"].clone();
            r.status = idle();
            r.status["sessionId"] = json!(id.to_string());
            r.status["state"] = json!("starting");
            r.status["workerActive"] = json!(true);
            r.status["receiverProcess"] = json!(true);
            r.status["directGripClear"] = json!("pending");
            r.link = Some(Link::audio(&name).unwrap());
            r.direct_lease = Some(
                FlydigiLease::new_for_route(
                    &format!("{}{}", schema::RECEIVER_PROCESS_LEASE_PREFIX, id.simple()),
                    id.as_u128() as u64,
                    platform::start_time().unwrap(),
                    true,
                )
                .unwrap(),
            );
            publish(&r).unwrap();
        }
        let mut cmd = hidden(&env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "session::tests::receiver_daily_stop_pipe_child",
            "--ignored",
            "--nocapture",
        ])
        .env("BT_DAILY_STOP_FIXTURE", scenario)
        .env("BT_DAILY_STOP_FIXTURE_NAME", &name);
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let watch = shared.clone();
        let log_root = root.clone();
        let monitor_thread = thread::spawn(move || monitor(child, watch, log_root, id));
        let waited = Instant::now();
        while (!armed.fired()
            || (!scenario.starts_with("cancel-") && session.status()["running"] != true))
            && !monitor_thread.is_finished()
        {
            assert!(
                waited.elapsed() < Duration::from_secs(3),
                "{scenario}: fixture did not arm"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(session.active(), "{scenario}: worker exited early");
        let stop_thread = if scenario == "host-revoked" {
            // Route becomes invalid; the host monitor must revoke the lease
            // and signal STOP even without any user's explicit stop request.
            shared.lock().unwrap().profile["grip"] = json!(false);
            None
        } else {
            let s = session.clone();
            Some(thread::spawn(move || s.stop(Some(id)).unwrap()))
        };
        let mut observed_invalid = false;
        while !monitor_thread.is_finished() {
            {
                let r = shared.lock().unwrap();
                if let Some(lease) = &r.direct_lease {
                    observed_invalid |=
                        lease.map.get(schema::STATE_OFFSET) == schema::STATE_INVALID as i32;
                }
                if !r.error.is_empty() {
                    fault_seen.signal();
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        monitor_thread.join().unwrap();
        if let Some(stopper) = stop_thread {
            stopper.join().unwrap();
        }
        let state = session.status();
        let r = shared.lock().unwrap();
        let first_error = r.error.clone();
        let failure = r.failure.clone();
        drop(r);
        let log = fs::read_to_string(root.join("logs").join(format!("session-{id}.log"))).unwrap();
        fs::remove_dir_all(root).unwrap();
        assert!(
            observed_invalid,
            "{scenario}: host lease did not become INVALID before exit\\n{log}"
        );
        assert!(
            log.contains("DAILY_STOP_FIXTURE_CHILD_OBSERVED_STOP"),
            "{scenario}: missing actual STOP IPC evidence\\n{log}"
        );
        (state, first_error, failure)
    }

    #[test]
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    #[ignore = "mock subprocess entry only; no device or audio paths"]
    fn receiver_daily_stop_pipe_child() {
        let Ok(scenario) = env::var("BT_DAILY_STOP_FIXTURE") else {
            return;
        };
        if scenario == "post-exit-tail" {
            // This independent synthetic grandchild inherits the actual
            // stderr pipe, so the direct child has already exited successfully
            // before the last fatal report is available to the host.
            thread::sleep(Duration::from_millis(250));
            eprintln!("FLYDIGI_RECEIVER_WATCHDOG_STOP: FLYDIGI_RECEIVER_PNP_STALE: late pipe tail");
            return;
        }
        let name = env::var("BT_DAILY_STOP_FIXTURE_NAME").unwrap();
        assert!(name.starts_with(crate::flydigi_lease::RECEIVER_PROCESS_SESSION_PREFIX));
        let stop = Object::event(&format!("{name}_stop"), true).unwrap();
        let armed = Object::event(&format!("{name}_fixture_armed"), true).unwrap();
        println!();
        if !scenario.starts_with("cancel-") {
            println!("FLYDIGI_RECEIVER_PROCESS_READY");
            println!("READY");
        }
        armed.signal();
        let began = Instant::now();
        while !stop.fired() {
            assert!(began.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        println!("DAILY_STOP_FIXTURE_CHILD_OBSERVED_STOP");
        match scenario.as_str() {
            "cancel-no-output" => println!("FLYDIGI_GRIP_NO_OUTPUT"),
            "uncertain" | "cancel-uncertain" => {
                println!("FLYDIGI_GRIP_CLEAR_UNCONFIRMED");
                // A contradictory late success/no-output is not a stronger
                // proof and must never reverse an uncertain transfer.
                println!(
                    "{}",
                    if scenario == "uncertain" {
                        "FLYDIGI_GRIP_CLEAR_OK"
                    } else {
                        "FLYDIGI_GRIP_NO_OUTPUT"
                    }
                );
            }
            _ => println!("FLYDIGI_GRIP_CLEAR_OK"),
        }
        println!("FLYDIGI_RECEIVER_STOP physical_rf_verified=no");
        // This health/status line contains words resembling fatal reports,
        // but is not itself a terminal protocol report.
        println!(
            "FLYDIGI_RECEIVER_WATCHDOG_STATUS reports=10 report_note=FLYDIGI_RECEIVER_TERMINAL_FAULT CLEAR_UNCONFIRMED"
        );
        thread::sleep(Duration::from_millis(120));
        match scenario.as_str() {
            "normal" | "cancel-no-output" | "host-revoked" => {}
            "cleanup-note" => eprintln!("cleanup complete"),
            "late-watchdog" => {
                let first = Object::event(&format!("{name}_fixture_fault_seen"), true).unwrap();
                eprintln!(
                    "FLYDIGI_RECEIVER_WATCHDOG_STOP: FLYDIGI_RECEIVER_UID_STALE: identity expired"
                );
                let began = Instant::now();
                while !first.fired() {
                    assert!(began.elapsed() < Duration::from_secs(2));
                    thread::sleep(Duration::from_millis(5));
                }
                println!("FLYDIGI_RECEIVER_OUTPUT_END FLYDIGI_DIRECT_LEASE_REVOKED");
            }
            "late-pnp" => eprintln!(
                "FLYDIGI_RECEIVER_WATCHDOG_STOP: FLYDIGI_RECEIVER_PNP_STALE: presence unconfirmed"
            ),
            "late-monitor" => eprintln!(
                "FLYDIGI_RECEIVER_MONITOR_STOP: FLYDIGI_RECEIVER_MONITOR_STOP: input unconfirmed"
            ),
            "terminal-fault" => {
                println!("FLYDIGI_RECEIVER_TERMINAL_FAULT FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED");
                thread::sleep(Duration::from_millis(70));
                println!("FLYDIGI_RECEIVER_OUTPUT_END FLYDIGI_DIRECT_LEASE_REVOKED");
            }
            "terminal-malformed" => println!("FLYDIGI_RECEIVER_TERMINAL_FAULT"),
            "terminal-new-code" => {
                println!("FLYDIGI_RECEIVER_TERMINAL_FAULT	FLYDIGI_RECEIVER_FUTURE_UNKNOWN")
            }
            "output-end" => println!("FLYDIGI_RECEIVER_OUTPUT_END AUDIO_PROCESS_EXITED"),
            "uncertain" | "cancel-uncertain" => {
                eprintln!("FLYDIGI_GRIP_CLEAR_UNCONFIRMED: USB submission uncertain")
            }
            "post-exit" => {
                let mut cmd = hidden(&env::current_exe().unwrap());
                cmd.args([
                    "--exact",
                    "session::tests::receiver_daily_stop_pipe_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("BT_DAILY_STOP_FIXTURE", "post-exit-tail")
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit());
                let _tail = cmd.spawn().unwrap();
                std::process::exit(0);
            }
            other => panic!("invalid synthetic test scenario {other}"),
        }
        thread::sleep(Duration::from_millis(100));
        // Deliberately exit success; host classifies the proof independently.
    }

    #[test]
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    fn receiver_daily_stop_drains_late_watchdog_fault_before_terminal_success() {
        for (scenario, cause) in [
            ("late-watchdog", "FLYDIGI_RECEIVER_UID_STALE"),
            ("late-pnp", "FLYDIGI_RECEIVER_PNP_STALE"),
            ("late-monitor", "FLYDIGI_RECEIVER_MONITOR_STOP"),
            ("terminal-fault", "FLYDIGI_RECEIVER_TERMINAL_UNCONFIRMED"),
            ("terminal-malformed", "FLYDIGI_RECEIVER_TERMINAL_FAULT"),
            ("terminal-new-code", "FLYDIGI_RECEIVER_FUTURE_UNKNOWN"),
            ("output-end", "AUDIO_PROCESS_EXITED"),
            ("post-exit", "FLYDIGI_RECEIVER_PNP_STALE"),
        ] {
            let (state, first_error, failure) = daily_stop_pipe_fixture(scenario);
            assert_eq!(
                state["state"], "error",
                "{scenario}: late fatal report must beat exit0 and USB clear"
            );
            assert_eq!(state["directGripRuntime"], "error");
            assert_eq!(
                state["directGripClear"], "written",
                "do not erase USB evidence when another fault occurs"
            );
            assert!(
                first_error.contains(cause),
                "{scenario}: no original fault preserved: {first_error}"
            );
            assert!(!failure.is_empty(), "{scenario}: missing sticky failure");
            assert!(
                field(&state, "message").contains("物理")
                    || field(&state, "message").contains("机械停止无回执")
            );
        }
    }

    #[test]
    #[cfg(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))]
    fn receiver_daily_stop_clear_uncertain_and_normal_stop_are_independent() {
        for (scenario, expected, clear) in [
            ("normal", "stopped", "written"),
            ("cleanup-note", "stopped", "written"),
            ("cancel-no-output", "stopped", "no-output"),
            ("uncertain", "error", "unconfirmed"),
            ("cancel-uncertain", "error", "unconfirmed"),
            ("host-revoked", "error", "written"),
        ] {
            let (state, error, failure) = daily_stop_pipe_fixture(scenario);
            assert_eq!(state["state"], expected, "{scenario}: {}", state["message"]);
            assert_eq!(state["directGripClear"], clear, "{scenario}");
            if expected == "stopped" {
                assert!(
                    error.is_empty() && failure.is_empty(),
                    "{scenario}: {error} {failure}"
                );
            } else {
                assert!(!failure.is_empty(), "{scenario}: lost original failure");
            }
        }
    }

    #[test]
    fn direct_grip_stop_evidence_is_not_inferred_from_process_exit() {
        for (marker, expected) in [
            ("FLYDIGI_GRIP_CLEAR_OK", "written"),
            ("FLYDIGI_GRIP_NO_OUTPUT", "no-output"),
            ("", "pending"),
        ] {
            let (_, shared) = fake_session("direct-grip-stop-evidence");
            let mut run = shared.lock().unwrap();
            run.mode = Mode::Audio;
            run.device = flydigi_device();
            run.device["directGripCandidate"] = json!(true);
            run.status["directGripClear"] = json!("pending");
            run.line("READY");
            run.stop_at = Some(Instant::now());
            if !marker.is_empty() {
                run.line(marker);
            }
            run.finish(true, Path::new("nonexistent-root"));
            assert_eq!(run.status["directGripClear"], expected);
            assert_eq!(
                run.status["state"],
                if marker.is_empty() {
                    "error"
                } else {
                    "stopped"
                }
            );
        }
    }

    #[test]
    fn flydigi_direct_lease_refreshes_and_invalidates_with_exact_identity() {
        let name = format!(
            "{}{}",
            crate::flydigi_lease::PREFIX,
            Uuid::new_v4().simple()
        );
        let token = 0x1234_5678_9abc_def0u64;
        let birth = 0x1122_3344_5566_7788u64;
        let lease = FlydigiLease::new(&name, token, birth).unwrap();
        let snapshot = || {
            let mut bytes = [0u8; crate::flydigi_lease::SIZE];
            for i in 0..bytes.len() / 4 {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&lease.map.get(i * 4).to_le_bytes());
            }
            crate::flydigi_lease::LeaseSnapshot::decode(&bytes).unwrap()
        };
        let now = unsafe { GetTickCount() };
        let initial = snapshot();
        assert!(initial.fresh(now));
        assert_eq!(initial.token, token);
        assert_eq!(initial.parent_birth, birth);
        lease.refresh(now.wrapping_sub(500));
        let refreshed = snapshot();
        assert!(refreshed.fresh(now));
        assert_eq!(refreshed.endpoint_generation, 1);
        lease.invalidate(now);
        lease.refresh(now); // heartbeat must never resurrect a revoked owner
        assert!(!snapshot().fresh(now));
    }
}

#[test]
fn shared_pcm_source_requires_exact_target_and_north_never_binds_ignored_extras() {
    let d = serde_json::json!({"nativeRhythm":true,"direct":true,"brand":"beitong"});
    let p = serde_json::json!({"audioResponse":"rhythm","audioSourceExplicit":true,"flydigiInputSource":"system"});
    assert!(requested_audio_scope(&d,&p,&serde_json::json!({"audioSourceScope":"system","apexMappingName":"Local\\ring","apexProducerIdentity":"42:99"})).is_err());
    assert!(requested_audio_scope(&d,&p,&serde_json::json!({"audioSourceScope":"system","rearEndpointId":"rear","rearChannelMask":51})).is_err());
    for (name, request) in [
        (
            "rear",
            serde_json::json!({"audioSourceScope":"rear","rearEndpointId":"rear","rearChannelMask":51}),
        ),
        (
            "apex-ring",
            serde_json::json!({"audioSourceScope":"apex-ring","apexMappingName":"Local\\ring","apexProducerIdentity":"42:99"}),
        ),
    ] {
        let p = serde_json::json!({"audioResponse":"rhythm","sourceMode":"custom","flydigiInputSource":name,"audioSourceExplicit":false});
        assert_eq!(requested_audio_scope(&d, &p, &request).unwrap(), name);
        assert!(
            requested_audio_scope(&d, &p, &serde_json::json!({"audioSourceScope":name})).is_err()
        );
        let mut wrong = p.clone();
        wrong["adapterInput"] = true.into();
        assert!(requested_audio_scope(&d, &wrong, &request).is_err());
    }
    assert!(parse_game_identity("7:8").is_some());
    assert!(parse_game_identity("7:0").is_none());
}
