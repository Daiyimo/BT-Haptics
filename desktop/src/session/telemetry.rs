// SPDX-License-Identifier: GPL-3.0-only
use super::*;
#[derive(Default)]
pub(super) struct Telemetry {
    history: VecDeque<(Instant, i64)>,
    frames: VecDeque<(Instant, [u32; 18])>,
    race: Option<(Instant, Value)>,
    sound: Option<(Instant, Value)>,
    output: Option<(Instant, f64)>,
    virtual_rate: Option<(Instant, f64)>,
    forza: bool,
    native_telemetry: Option<(Instant, Value)>,
    lightbar: Option<(Instant, u64, Value)>,
    motion: Option<MotionSample>,
}
struct MotionSample {
    at: Instant,
    state: MotionTelemetry,
    force: String,
}
#[derive(Clone, Copy)]
enum MotionTelemetry {
    Unsupported,
    Disabled,
    Waiting,
    Live,
    Stale,
}
impl MotionTelemetry {
    fn as_str(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Disabled => "disabled",
            Self::Waiting => "waiting",
            Self::Live => "live",
            Self::Stale => "stale",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Unsupported => "此型号不支持体感",
            Self::Disabled => "体感关闭",
            Self::Waiting | Self::Stale => "等待体感帧",
            Self::Live => "收到体感帧",
        }
    }
}
// BRIDGE_LEVELS is pulsed every 300 ms. Keep the last raw motion sample for
// three pulses, then stop claiming a live frame until the worker speaks again.
const MOTION_TELEMETRY_TTL_MS: u64 = 1000;
fn recent<T>(data: &Option<(Instant, T)>, ms: u64) -> Option<&T> {
    data.as_ref()
        .filter(|(at, _)| at.elapsed() < Duration::from_millis(ms))
        .map(|(_, value)| value)
}
const CHANNELS: [&str; 6] = [
    "shoulderLeft",
    "shoulderRight",
    "gripLeft",
    "gripRight",
    "triggerLeft",
    "triggerRight",
];
impl Telemetry {
    pub fn snapshot(&self, s: &mut Value) {
        if let Some((at, value)) = &self.native_telemetry {
            let mut value = value.clone();
            if at.elapsed() >= Duration::from_millis(250) && value["phase"] == "active" {
                value["phase"] = json!("stale");
            }
            s["nativeTelemetry"] = value;
        }
        s["sound"] = json!(recent(&self.sound, 500));
        s["outputRefreshRateHz"] = json!(recent(&self.output, 3000));
        s["virtualReportRateHz"] = json!(recent(&self.virtual_rate, 3000));
        s["lightbar"] = match &self.lightbar {
            Some((at, base, value)) => {
                let mut value = value.clone();
                value["ageMs"] = json!(base.saturating_add(at.elapsed().as_millis() as u64));
                if value["state"] == "released" {
                    value["reason"] = json!("control-released");
                }
                value
            }
            None => Value::Null,
        };
        let motion_telemetry = match &self.motion {
            Some(sample) => {
                let age = sample.at.elapsed().as_millis() as u64;
                let state = if age >= MOTION_TELEMETRY_TTL_MS {
                    MotionTelemetry::Stale
                } else {
                    sample.state
                };
                let previous = format!("{} · {}", sample.force, sample.state.label());
                if s["triggerState"].as_str() == Some(previous.as_str()) {
                    s["triggerState"] = json!(format!("{} · {}", sample.force, state.label()));
                }
                json!({"state": state.as_str(), "ageMs": age})
            }
            None => Value::Null,
        };
        s["motionTelemetry"] = motion_telemetry;
        s["history"] = json!(self.history.iter().map(|v| v.1).collect::<Vec<_>>());
        if let (Some(first), Some(last)) = (self.history.front(), self.history.back()) {
            s["historyDurationSeconds"] = json!(last.0.duration_since(first.0).as_secs_f64())
        }
        let Some((time, last)) = self.frames.back() else {
            s["diagnostics"] = Value::Null;
            return;
        };
        if time.elapsed().as_millis() > 250 {
            s["diagnostics"] = Value::Null;
            return;
        }
        let mut peaks = [0; 6];
        let mut reasons = [0; 6];
        let mut history = vec![];
        for (at, sample) in &self.frames {
            let age = at.elapsed().as_millis();
            if age <= 1500 {
                history.push(&sample[..6])
            }
            if age <= 250 {
                for i in 0..6 {
                    if sample[i] >= peaks[i] {
                        peaks[i] = sample[i];
                        reasons[i] = sample[12 + i]
                    }
                }
            }
        }
        s["diagnostics"] = json!({"peaks":peaks,"reasons":reasons,"counts":&last[6..12],"history":history,"race":recent(&self.race,200)});
    }
    // Clear transient telemetry while keeping the current mode flag.
    pub(super) fn reset_levels(&mut self, s: &mut Value) {
        self.frames.clear();
        self.history.clear();
        self.race = None;
        self.sound = None;
        self.output = None;
        self.virtual_rate = None;
        self.lightbar = None;
        self.motion = None;
        for k in CHANNELS {
            s[k] = json!(0)
        }
        s["inputLevel"] = json!(0);
        s["triggerState"] = json!("左 待机  ·  右 待机");
        s["diagnostics"] = Value::Null;
        s["sound"] = Value::Null;
        s["outputRefreshRateHz"] = Value::Null;
        s["virtualReportRateHz"] = Value::Null;
        s["history"] = json!([]);
        s["historyDurationSeconds"] = json!(0);
        s["lightbar"] = Value::Null;
        s["motionTelemetry"] = Value::Null;
    }
    // Recompute running state and message from the effective profile flags.
    // Called on telemetry input and immediately after a live profile update.
    pub(super) fn refresh(&self, s: &mut Value, p: &Value, flags: (bool, bool, bool)) {
        if s["running"] != true {
            return;
        }
        if s["receiverValidation"] == true || s["receiverProcess"] == true {
            // Keep the limited-run verification message. XInput binding and
            // ordinary "running" text do not describe this independent route.
            return;
        }
        let (requires_binding, blending, dialogue) = flags;
        let waiting = requires_binding && s["padBound"] != true;
        let forza = p["audioResponse"] == "forza";
        s["state"] = json!(if waiting || (forza && !self.forza) {
            "waiting"
        } else {
            "running"
        });
        s["message"] = if waiting {
            json!("正在等待所选的 XInput 手柄，请确认同型号手柄只连接了一台。")
        } else if forza && s["nativeTelemetryFormat"].is_string() {
            let format = s["nativeTelemetryFormat"].as_str().unwrap_or("fh5");
            let port = s["nativeTelemetryPort"].as_u64().unwrap_or(5300);
            json!(if self.forza {
                format!("正在接收 {format} 遥测 · 127.0.0.1:{port}；仅本机来源。")
            } else {
                format!("等待 {format} 驾驶数据 · 127.0.0.1:{port}，当前未使用遥测输出。")
            })
        } else if forza {
            json!(if self.forza {
                "正在接收地平线 5 遥测，扳机反馈根据滑移估算。"
            } else {
                "等待地平线 5 比赛数据 · 127.0.0.1:5300，当前无输出。"
            })
        } else if dialogue && s["dialogueUnavailable"] == true {
            json!("人声对白抑制不可用，音频震动继续运行。")
        } else if blending && recent(&self.sound, 500).is_none_or(|v| v["source"] != 3) {
            let n = p["adaptiveShare"].as_i64().unwrap_or(50);
            json!(format!(
                "音频混合 · 节奏脉冲 {}% · 自适应触觉 {n}%",
                100 - n
            ))
        } else {
            json!("")
        };
    }
    #[cfg(test)]
    pub fn accept(&mut self, line: &str, s: &mut Value, p: &Value, flags: (bool, bool, bool)) {
        self.accept_for(line, s, p, flags, &Value::Null);
    }
    pub(super) fn accept_for(
        &mut self,
        line: &str,
        s: &mut Value,
        p: &Value,
        flags: (bool, bool, bool),
        device: &Value,
    ) {
        let (key, args) = line.split_once(' ').unwrap_or((line, ""));
        let now = Instant::now();
        let nums = || {
            args.split_whitespace()
                .map(str::parse::<i64>)
                .collect::<std::result::Result<Vec<_>, _>>()
        };
        match key {
            "D6" => {
                if let Ok(v) = args
                    .split_whitespace()
                    .map(str::parse::<u32>)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    && v.len() == 18
                    && v[..6].iter().all(|&n| n <= 100)
                    && v[12..].iter().all(|&n| n <= 6)
                {
                    self.frames.push_back((now, v.try_into().unwrap()));
                    if self.frames.len() > 48 {
                        self.frames.pop_front();
                    }
                }
                return;
            }
            "FH5" => {
                self.race = None;
                if self.forza
                    && let Ok(v) = nums()
                    && let [speed @ 0..=900, gear @ 0..=12, t @ 0..=100, b @ 0..=100] = v[..]
                {
                    self.race = Some((
                        now,
                        json!({"speedKmh":speed,"gear":gear,"throttle":t,"brake":b}),
                    ))
                }
                return;
            }
            "SOUND" => {
                if let Ok(v) = nums()
                    && let [voice, protected, muted, gain, unavailable, source] = v[..]
                {
                    self.sound = Some((
                        now,
                        json!({"voice":voice,"protected":protected,"muted":muted,"gainDb":gain,"unavailable":unavailable==1,"source":source}),
                    ))
                }
                return;
            }
            "OUTPUT_RATE" => {
                if let Ok(rate) = args.parse::<f64>()
                    && rate.is_finite()
                    && rate >= 0.
                {
                    self.output = Some((now, rate))
                }
                return;
            }
            "INPUT_RATE" => {
                let read = |name: &str| {
                    args.split_whitespace()
                        .find_map(|f| f.strip_prefix(name)?.parse::<u64>().ok())
                };
                if let (Some(ms), Some(writes)) = (read("elapsed_ms="), read("ds_writes="))
                    && ms > 0
                {
                    self.virtual_rate = Some((now, writes as f64 * 1000. / ms as f64))
                }
                return;
            }
            "BRIDGE_LEVELS" => {
                if let Ok(v) = nums()
                    && v.len() == 8
                    && v.iter()
                        .zip([255, 255, 255, 255, 80, 80, 1, 1])
                        .all(|(&n, m)| (0..=m).contains(&n))
                {
                    for (i, k) in CHANNELS.iter().enumerate() {
                        let max = if i < 4 { 255 } else { 80 };
                        s[*k] = json!((v[i] * 100 + max / 2) / max)
                    }
                    let route = super::ds_route(device, p, None);
                    let force = if route.use_game_pulse || route.use_game_force {
                        if v[7] == 0 {
                            "等待游戏发送扳机指令"
                        } else {
                            "已收到游戏扳机指令"
                        }
                    } else {
                        match route.policy {
                            Some(crate::capability::Policy::R4) => "扳机振动模拟已关闭",
                            Some(crate::capability::Policy::G4) => "当前仅支持握把反馈",
                            _ => "扳机力反馈已关闭",
                        }
                    };
                    let (motion, motion_text) = if !route.effective_motion {
                        if route.policy.is_some_and(|policy| !policy.motion_capable()) {
                            (MotionTelemetry::Unsupported, "此型号不支持体感")
                        } else {
                            (MotionTelemetry::Disabled, "体感关闭")
                        }
                    } else if v[6] == 0 {
                        (MotionTelemetry::Waiting, "等待体感帧")
                    } else {
                        (MotionTelemetry::Live, "收到体感帧")
                    };
                    self.motion = Some(MotionSample {
                        at: now,
                        state: motion,
                        force: force.to_string(),
                    });
                    s["motionTelemetry"] = json!({"state": motion.as_str(), "ageMs": 0});
                    s["triggerState"] = json!(format!("{force} · {motion_text}"))
                }
                return;
            }
            "LIGHTBAR" => {
                let field = |name: &str| args.split_whitespace().find_map(|f| f.strip_prefix(name));
                let Some(state) =
                    field("state=").filter(|s| matches!(*s, "none" | "rgb" | "black" | "released"))
                else {
                    return;
                };
                let num = |name: &str| field(name).and_then(|v| v.parse::<i64>().ok());
                let channel = |name: &str| num(name).unwrap_or(0).clamp(0, 255) as u8;
                let base = num("age_ms=").unwrap_or(0).max(0) as u64;
                let source = field("source=")
                    .filter(|s| !s.is_empty() && s.len() <= 16)
                    .unwrap_or("host");
                self.lightbar = Some((
                    now,
                    base,
                    json!({
                        "state": state,
                        "r": channel("r="),
                        "g": channel("g="),
                        "b": channel("b="),
                        "source": source,
                    }),
                ));
                return;
            }
            "STUDIO" => {
                let Ok(v) = nums() else { return };
                if v.len() != 10 {
                    return;
                }
                s["padBound"] = json!(v[0] != 0);
                s["inputLevel"] = json!(v[1]);
                for (i, k) in CHANNELS.iter().enumerate() {
                    s[*k] = json!(v[2 + i])
                }
                let effect = |n| match n {
                    1 => "基础阻力",
                    2 => "反冲震动",
                    3 => "音频振动",
                    _ => "待机",
                };
                s["triggerState"] = json!(format!("左 {}  ·  右 {}", effect(v[8]), effect(v[9])));
                self.history.push_back((now, v[1]));
                if self.history.len() > 160 {
                    self.history.pop_front();
                }
            }
            "FORZA" => {
                self.forza = args == "1";
                if !self.forza {
                    self.reset_levels(s);
                }
            }
            "FORZA_STATUS" => {
                let mut fields = args.split_whitespace();
                if let (Some(phase), Some(accepted), Some(rejected), None) = (
                    fields.next(),
                    fields.next().and_then(|n| n.parse::<u64>().ok()),
                    fields.next().and_then(|n| n.parse::<u64>().ok()),
                    fields.next(),
                ) && matches!(
                    phase,
                    "waiting" | "active" | "stale" | "race-off" | "invalid"
                ) && p["audioResponse"] == "forza"
                {
                    let active = phase == "active";
                    if self.forza && !active {
                        self.reset_levels(s);
                    }
                    self.forza = active;
                    let value = json!({"phase":phase,"accepted":accepted,"rejected":rejected,"localOnly":true,"processAuthenticated":false});
                    s["nativeTelemetry"] = value.clone();
                    self.native_telemetry = Some((now, value));
                }
            }
            "DIALOGUE_UNAVAILABLE" => s["dialogueUnavailable"] = json!(true),
            "READY" | "XBOX_MIX_READY" => s["running"] = json!(true),
            _ => return,
        }
        self.refresh(s, p, flags);
    }
}
pub fn describe(error: &str) -> &str {
    match error {
        "" => "输出进程异常退出，未确认清理。",
        "FORZA_PORT_BUSY" => "无法绑定所选本机 UDP 端口，请检查是否被占用。",
        "XBOX_MIX_DISCONNECTED" => "原生和音频混合输出已断开，请重新连接手柄。",
        "FLYDIGI_DIRECT_TELEMETRY" => "指定本机UDP端口或遥测数据流不可用；已停止且不会回退音频。",
        "FLYDIGI_DIRECT_APEX_RING" => {
            "外部 ApexAudio 混音不可用、进程退出或协议异常；不会回退其他来源。"
        }
        "FLYDIGI_DIRECT_REAR" => "指定后置 PCM 端点不可用或格式变化；没有回退到系统音频。",
        "FLYDIGI_DIRECT_PROCESS" => "指定进程混音不可用；没有回退到系统音频。",
        "FLYDIGI_DIRECT_ENDPOINT" => "系统播放端点已改变；会话已停止。",
        "AUDIO_PROCESS_EXITED" => "所选游戏进程已退出，请刷新音源。",
        "AUDIO_PROCESS_ACTIVATION_TIMEOUT" => "打开游戏进程音频超时，请重新选择。",
        "Windows playback could not be restored"
        | "No accessible Windows playback device for loopback capture" => {
            "无法连接播放设备，请检查 Windows 音频设置。"
        }
        s if s.starts_with("NATIVE_HID_") => "手柄输出异常，若仍有震动或阻力，请重新连接手柄。",
        s if s.starts_with("CONTROL open ") => match s.split_whitespace().nth(2) {
            Some("32" | "33" | "5") => "控制接口被占用或拒绝访问，请退出北通智控。",
            _ => "控制接口无法访问，请重新检测并选择当前手柄。",
        },
        "HidHide isolation preflight rejected."
        | "Invalid guard parameters."
        | "Conflicting hidden devices. Review HidHide settings first." => {
            "未通过 HidHide 隔离预检，请检查设备和已隐藏列表。"
        }
        s if s.contains("Isolation not confirmed") || s.contains("isolation.json") => {
            "隔离状态尚未确认，请检查 HidHide 并尝试恢复。"
        }
        _ => "输出进程未完成操作，请检查设备连接和当前模式。",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostics_are_non_destructive() {
        let mut t = Telemetry::default();
        let mut s = idle();
        for line in [
            "D6 5 0 8 0 0 0 0 0 0 0 0 0 1 2 3 4 5 6",
            "D6 0 0 9 0 0 0 1 2 3 4 5 6 2 3 4 5 6 1",
            "INPUT_RATE elapsed_ms=500 ds_writes=125",
        ] {
            t.accept(line, &mut s, &Value::Null, (false, false, false));
        }
        for _ in 0..2 {
            t.snapshot(&mut s);
            assert_eq!(s["diagnostics"]["peaks"], json!([5, 0, 9, 0, 0, 0]));
            assert_eq!(s["virtualReportRateHz"], 250.)
        }
    }
    #[test]
    fn accept_drives_state_from_effective_flags() {
        let device = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","shoulders":true,"direct":true,"nativeRhythm":true});
        let profile = json!({"audioResponse":"rhythm","trigger":true,"triggerPress":true,
            "kick":0,"base":0,"grip":true,"audioGrip":true,"shoulder":false,"dialogue":false});
        let flags = config::audio_flags(&device, &profile).unwrap();
        assert_eq!(flags, (false, false, false));
        let mut t = Telemetry::default();
        let mut s = idle();
        t.accept("READY", &mut s, &profile, flags);
        assert_eq!(s["state"], "running");
        assert_eq!(s["message"], "");
        assert_eq!(s["running"], json!(true));
    }
    #[test]
    fn forza_stop_clears_levels_and_trigger_state() {
        let profile = json!({"audioResponse":"forza"});
        let flags = (false, false, false);
        let mut t = Telemetry::default();
        let mut s = idle();
        t.accept("READY", &mut s, &profile, flags);
        t.accept("FORZA 1", &mut s, &profile, flags);
        t.accept("STUDIO 1 32 0 0 0 0 21 36 2 2", &mut s, &profile, flags);
        assert_eq!(s["triggerLeft"], 21);
        assert_eq!(s["triggerRight"], 36);
        assert_eq!(s["triggerState"], "左 反冲震动  ·  右 反冲震动");
        assert_eq!(s["state"], "running");
        assert_eq!(
            s["message"],
            "正在接收地平线 5 遥测，扳机反馈根据滑移估算。"
        );
        t.accept("FORZA 0", &mut s, &profile, flags);
        assert_eq!(s["triggerLeft"], 0);
        assert_eq!(s["triggerRight"], 0);
        assert_eq!(s["triggerState"], "左 待机  ·  右 待机");
        assert_eq!(s["state"], "waiting");
        assert_eq!(
            s["message"],
            "等待地平线 5 比赛数据 · 127.0.0.1:5300，当前无输出。"
        );
        assert!(s["diagnostics"].is_null());
    }
    #[test]
    fn north_typed_telemetry_reports_format_port_and_real_packet_state() {
        let profile = json!({"audioResponse":"forza"});
        let flags = (false, false, false);
        let mut t = Telemetry::default();
        let mut s = idle();
        s["nativeTelemetryFormat"] = json!("fm-sled");
        s["nativeTelemetryPort"] = json!(5310);
        t.accept("READY", &mut s, &profile, flags);
        t.accept("FORZA_STATUS active 3 1", &mut s, &profile, flags);
        assert_eq!(s["state"], "running");
        assert!(s["message"].as_str().unwrap().contains("fm-sled"));
        assert_eq!(s["nativeTelemetry"]["accepted"], 3);
        assert_eq!(s["nativeTelemetry"]["rejected"], 1);
        t.accept("STUDIO 1 32 0 0 0 0 21 36 2 2", &mut s, &profile, flags);
        t.accept("FORZA_STATUS stale 3 2", &mut s, &profile, flags);
        assert_eq!(s["state"], "waiting");
        assert_eq!(s["triggerLeft"], 0);
        assert_eq!(s["nativeTelemetry"]["phase"], "stale");
        assert!(s["message"].as_str().unwrap().contains("127.0.0.1:5310"));
        t.accept("FORZA_STATUS active bad 0", &mut s, &profile, flags);
        assert_eq!(s["nativeTelemetry"]["phase"], "stale");
    }
    #[test]
    fn dialogue_and_blend_messages_use_effective_flags() {
        let device = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","shoulders":true,"direct":true,"nativeRhythm":true});
        let mut profile = json!({"audioResponse":"rhythm","dialogue":true,"blendEnabled":true,"adaptiveShare":30});
        let flags = config::audio_flags(&device, &profile).unwrap();
        assert_eq!(flags, (false, true, true));
        let mut t = Telemetry::default();
        let mut s = idle();
        t.accept("READY", &mut s, &profile, flags);
        assert_eq!(s["state"], "running");
        assert_eq!(s["message"], "音频混合 · 节奏脉冲 70% · 自适应触觉 30%");
        t.accept("DIALOGUE_UNAVAILABLE", &mut s, &profile, flags);
        assert_eq!(s["message"], "人声对白抑制不可用，音频震动继续运行。");
        profile["dialogueStrength"] = json!(0);
        let flags = config::audio_flags(&device, &profile).unwrap();
        assert_eq!(flags, (false, true, false));
        t.accept("STUDIO 1 0 0 0 0 0 0 0 0 0", &mut s, &profile, flags);
        assert_eq!(s["message"], "音频混合 · 节奏脉冲 70% · 自适应触觉 30%");
        profile["blendEnabled"] = json!(false);
        let flags = config::audio_flags(&device, &profile).unwrap();
        assert_eq!(flags, (false, false, false));
        t.accept("STUDIO 1 0 0 0 0 0 0 0 0 0", &mut s, &profile, flags);
        assert_eq!(s["message"], "");
    }
    #[test]
    fn refresh_after_hot_update_recomputes_display() {
        let device = json!({"pid":"5173","path":r"\\?\hid#vid_20bc&pid_5173&mi_02#fixture","shoulders":true,"direct":true,"nativeRhythm":true});
        let before = json!({"audioResponse":"rhythm","trigger":true,"triggerPress":true,
            "kick":0,"base":0,"grip":true,"audioGrip":true});
        let after = json!({"audioResponse":"rhythm","trigger":true,"triggerPress":true,
            "kick":40,"base":0,"grip":true,"audioGrip":true});
        let mut t = Telemetry::default();
        let mut s = idle();
        t.accept(
            "READY",
            &mut s,
            &before,
            config::audio_flags(&device, &before).unwrap(),
        );
        assert_eq!(s["state"], "running");
        let flags = config::audio_flags(&device, &after).unwrap();
        assert!(flags.0);
        t.refresh(&mut s, &after, flags);
        assert_eq!(s["state"], "waiting");
        assert!(
            s["message"]
                .as_str()
                .unwrap()
                .contains("正在等待所选的 XInput 手柄")
        );
    }
    #[test]
    fn stale_telemetry_clears_diagnostics_but_keeps_history() {
        let mut t = Telemetry::default();
        let mut s = idle();
        let profile = json!({"audioResponse":"rhythm"});
        let flags = (false, false, false);
        t.accept(
            "D6 5 0 8 0 0 0 0 0 0 0 0 0 1 2 3 4 5 6",
            &mut s,
            &profile,
            flags,
        );
        t.accept("STUDIO 1 0 0 0 0 0 0 0 0 0", &mut s, &profile, flags);
        t.snapshot(&mut s);
        assert!(!s["diagnostics"].is_null());
        std::thread::sleep(std::time::Duration::from_millis(260));
        t.snapshot(&mut s);
        assert!(s["diagnostics"].is_null());
        assert_eq!(s["history"], json!([0]));
    }
    #[test]
    fn reset_levels_clears_transient_status() {
        let profile = json!({"audioResponse":"rhythm"});
        let flags = (false, false, false);
        let mut t = Telemetry::default();
        let mut s = idle();
        t.accept("READY", &mut s, &profile, flags);
        t.accept("STUDIO 1 32 0 0 0 0 21 36 2 2", &mut s, &profile, flags);
        t.accept("SOUND 1 2 3 4 0 1", &mut s, &profile, flags);
        t.snapshot(&mut s);
        t.reset_levels(&mut s);
        for key in CHANNELS.iter().chain(["inputLevel"].iter()) {
            assert_eq!(s[*key], 0, "{key}");
        }
        assert_eq!(s["triggerState"], "左 待机  ·  右 待机");
        assert!(s["diagnostics"].is_null());
        assert!(s["sound"].is_null());
        assert_eq!(s["history"], json!([]));
        assert_eq!(s["historyDurationSeconds"], 0);
    }
    #[test]
    fn lightbar_line_keeps_static_color_and_marks_release() {
        let profile = json!({"audioResponse":"rhythm"});
        let flags = (false, false, false);
        let mut t = Telemetry::default();
        let mut s = idle();
        t.accept("READY", &mut s, &profile, flags);
        t.accept(
            "LIGHTBAR v1 state=rgb r=12 g=34 b=56 source=host age_ms=40",
            &mut s,
            &profile,
            flags,
        );
        t.snapshot(&mut s);
        assert_eq!(s["lightbar"]["state"], "rgb");
        assert_eq!(s["lightbar"]["r"], 12);
        assert_eq!(s["lightbar"]["g"], 34);
        assert_eq!(s["lightbar"]["b"], 56);
        assert_eq!(s["lightbar"]["source"], "host");
        assert!(s["lightbar"]["ageMs"].as_u64().unwrap() >= 40);
        // A static requested color is not cleared by timeout.
        std::thread::sleep(std::time::Duration::from_millis(60));
        t.snapshot(&mut s);
        assert_eq!(s["lightbar"]["state"], "rgb");
        assert!(s["lightbar"]["ageMs"].as_u64().unwrap() >= 100);
        t.accept(
            "LIGHTBAR v1 state=black r=0 g=0 b=0 source=host age_ms=10",
            &mut s,
            &profile,
            flags,
        );
        t.snapshot(&mut s);
        assert_eq!(s["lightbar"]["state"], "black");
        t.accept(
            "LIGHTBAR v1 state=released r=0 g=0 b=0 source=host age_ms=0",
            &mut s,
            &profile,
            flags,
        );
        t.snapshot(&mut s);
        assert_eq!(s["lightbar"]["state"], "released");
        assert_eq!(s["lightbar"]["reason"], "control-released");
        t.reset_levels(&mut s);
        assert!(s["lightbar"].is_null());
        t.accept(
            "LIGHTBAR v1 state=bogus r=1 g=2 b=3 source=host age_ms=0",
            &mut s,
            &profile,
            flags,
        );
        t.snapshot(&mut s);
        assert!(s["lightbar"].is_null());
    }
    #[test]
    fn bridge_levels_report_real_motion_state_for_s6_only() {
        let device = json!({"pid":"5174","path":r"\\?\hid#vid_20bc&pid_5174&mi_02#fixture"});
        let flags = (false, false, false);
        let mut t = Telemetry::default();
        let mut s = idle();
        let enabled = json!({"audioResponse":"rhythm","motionEnabled":true});
        t.accept_for(
            "BRIDGE_LEVELS 0 0 0 0 0 0 0 0",
            &mut s,
            &enabled,
            flags,
            &device,
        );
        assert_eq!(s["triggerState"], "扳机力反馈已关闭 · 等待体感帧");
        assert_eq!(s["motionTelemetry"]["state"], "waiting");
        t.accept_for(
            "BRIDGE_LEVELS 0 0 0 0 0 0 1 0",
            &mut s,
            &enabled,
            flags,
            &device,
        );
        assert_eq!(s["triggerState"], "扳机力反馈已关闭 · 收到体感帧");
        t.snapshot(&mut s);
        assert_eq!(s["motionTelemetry"]["state"], "live");
        let disabled = json!({"audioResponse":"rhythm","motionEnabled":false});
        t.accept_for(
            "BRIDGE_LEVELS 0 0 0 0 0 0 1 0",
            &mut s,
            &disabled,
            flags,
            &device,
        );
        assert_eq!(s["triggerState"], "扳机力反馈已关闭 · 体感关闭");
        assert_eq!(s["motionTelemetry"]["state"], "disabled");
        let f4 = json!({"pid":"515F","path":r"\\?\hid#vid_20bc&pid_515F&mi_02#fixture"});
        t.accept_for(
            "BRIDGE_LEVELS 0 0 0 0 0 0 1 0",
            &mut s,
            &enabled,
            flags,
            &f4,
        );
        assert_eq!(s["triggerState"], "扳机力反馈已关闭 · 此型号不支持体感");
        assert_eq!(s["motionTelemetry"]["state"], "unsupported");
    }
    #[test]
    fn motion_telemetry_is_independent_and_expires() {
        let device = json!({"pid":"5174","path":r"\\?\hid#vid_20bc&pid_5174&mi_02#fixture"});
        let flags = (false, false, false);
        let enabled = json!({"audioResponse":"rhythm","motionEnabled":true});
        let mut t = Telemetry::default();
        let mut s = idle();
        t.snapshot(&mut s);
        assert!(
            s["motionTelemetry"].is_null(),
            "unknown telemetry must not invent a state"
        );
        t.accept_for(
            "BRIDGE_LEVELS 0 0 0 0 0 0 1 0",
            &mut s,
            &enabled,
            flags,
            &device,
        );
        t.snapshot(&mut s);
        assert_eq!(s["motionTelemetry"]["state"], "live");
        assert!(s["motionTelemetry"]["ageMs"].as_u64().unwrap() < 1000);
        assert_eq!(s["triggerState"], "扳机力反馈已关闭 · 收到体感帧");
        std::thread::sleep(std::time::Duration::from_millis(1050));
        t.snapshot(&mut s);
        assert_eq!(s["motionTelemetry"]["state"], "stale");
        assert!(s["motionTelemetry"]["ageMs"].as_u64().unwrap() >= 1000);
        assert_eq!(s["triggerState"], "扳机力反馈已关闭 · 等待体感帧");
        t.reset_levels(&mut s);
        assert!(s["motionTelemetry"].is_null());
        t.accept_for(
            "BRIDGE_LEVELS 0 0 0 0 0 0 1 0",
            &mut s,
            &enabled,
            flags,
            &device,
        );
        t.accept("STUDIO 1 0 0 0 0 0 0 0 0 0", &mut s, &enabled, flags);
        t.snapshot(&mut s);
        assert_eq!(s["triggerState"], "左 待机  ·  右 待机");
    }
}
