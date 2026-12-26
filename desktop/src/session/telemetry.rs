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
}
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
        s["sound"] = json!(recent(&self.sound, 500));
        s["outputRefreshRateHz"] = json!(recent(&self.output, 3000));
        s["virtualReportRateHz"] = json!(recent(&self.virtual_rate, 3000));
        s["history"] = json!(self.history.iter().map(|v| v.1).collect::<Vec<_>>());
        if let (Some(first), Some(last)) = (self.history.front(), self.history.back()) {
            s["historyDurationSeconds"] = json!(last.0.duration_since(first.0).as_secs_f64())
        }
        let Some((time, last)) = self.frames.back() else {
            return;
        };
        if time.elapsed().as_millis() > 250 {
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
    pub fn accept(&mut self, line: &str, s: &mut Value, p: &Value, d: &Value) {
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
                    let force = if p["triggerEffects"] != true {
                        "扳机力反馈已关闭"
                    } else if v[7] == 0 {
                        "等待游戏发送扳机指令"
                    } else {
                        "已收到游戏扳机指令"
                    };
                    let motion = if p["motionEnabled"] != true {
                        "体感关闭"
                    } else if v[6] == 0 {
                        "等待体感帧"
                    } else {
                        "收到体感帧"
                    };
                    s["triggerState"] = json!(format!("{force} · {motion}"))
                }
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
                    *self = Self::default();
                    for k in CHANNELS {
                        s[k] = json!(0)
                    }
                    s["inputLevel"] = json!(0);
                }
            }
            "DIALOGUE_UNAVAILABLE" => s["dialogueUnavailable"] = json!(true),
            "READY" | "XBOX_MIX_READY" => s["running"] = json!(true),
            _ => return,
        }
        if s["running"] != true {
            return;
        }
        let native = p["audioResponse"] != "continuous";
        let trigger = if p["audioResponse"] == "adaptive" {
            p["adaptiveTriggers"] == true
        } else {
            p["trigger"] == true
        };
        let binding =
            (d["shoulders"] == true && p["shoulder"] == true && p["shoulderPress"] == true)
                || (!native && p["grip"] == true && p["audioGrip"] == true)
                || (d["direct"] == true
                    && trigger
                    && (p["triggerPress"] == true || (!native && d["linear"] != true)));
        let waiting = binding && s["padBound"] != true;
        s["state"] = json!(
            if waiting || (p["audioResponse"] == "forza" && !self.forza) {
                "waiting"
            } else {
                "running"
            }
        );
        s["message"] = if waiting {
            json!("正在等待所选的 XInput 手柄，请确认同型号手柄只连接了一台。")
        } else if p["audioResponse"] == "forza" {
            json!(if self.forza {
                "正在接收地平线 5 遥测，扳机反馈根据滑移估算。"
            } else {
                "等待地平线 5 比赛数据 · 127.0.0.1:5300，当前无输出。"
            })
        } else if s["dialogueUnavailable"] == true {
            json!("人声对白抑制不可用，音频震动继续运行。")
        } else if p["blendEnabled"] == true
            && recent(&self.sound, 500).is_none_or(|v| v["source"] != 3)
        {
            let n = p["adaptiveShare"].as_i64().unwrap_or(50);
            json!(format!(
                "音频混合 · 节奏脉冲 {}% · 自适应触觉 {n}%",
                100 - n
            ))
        } else {
            json!("")
        };
    }
}
pub fn describe(error: &str) -> &str {
    match error {
        "" => "输出进程异常退出，未确认清理。",
        "FORZA_PORT_BUSY" => "无法绑定本机 UDP 5300，请检查端口是否被占用。",
        "XBOX_MIX_DISCONNECTED" => "原生和音频混合输出已断开，请重新连接手柄。",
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
        s => s,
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
            t.accept(line, &mut s, &Value::Null, &Value::Null);
        }
        for _ in 0..2 {
            t.snapshot(&mut s);
            assert_eq!(s["diagnostics"]["peaks"], json!([5, 0, 9, 0, 0, 0]));
            assert_eq!(s["virtualReportRateHz"], 250.)
        }
    }
}
