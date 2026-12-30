// SPDX-License-Identifier: GPL-3.0-only
use super::layout::*;
use crate::capability::{self, EffectiveRoute, Policy};
use anyhow::{Result, ensure};
use serde_json::Value;

// These defaults are the legacy JSON constructor defaults. A *new* controller
// has a separate factory profile, so loading a sparse file never opts it into
// new processing features.
record!(Profile {
    shoulder: bool = true,
    shoulder_gain: i32 = 65,
    grip: bool = false,
    audio_grip: bool = false,
    grip_gain: i32 = 50,
    trigger: bool = false,
    base: i32 = 9,
    kick: i32 = 30,
    start: i32 = 12,
    frequency: i32 = 20,
    sensitivity: i32 = 100,
    shoulder_press: bool = false,
    shoulder_sensitivity: Option<i32> = None,
    shoulder_threshold: i32 = 2,
    grip_sensitivity: Option<i32> = None,
    grip_threshold: i32 = 5,
    trigger_sensitivity: Option<i32> = None,
    trigger_threshold: i32 = 20,
    trigger_press: bool = false,
    channels: Option<Vec<Option<Channel>>> = None,
    close_action: String = "ask".into(),
    dialogue: bool = false,
    dialogue_strength: Option<i32> = None,
    grip_bgm: bool = false,
    shoulder_bgm: bool = false,
    low_latency_dialogue: bool = false,
    bgm: Option<bool> = None,
    mix_grip: bool = false,
    triggers: Option<Overrides> = None,
    audio_response: String = "continuous".into(),
    source_mode: String = "custom".into(),
    adaptive_triggers: bool = false,
    adaptive_grip_curve: String = "linear".into(),
    adaptive_shoulder_echo: bool = false,
    game_preset: Option<String> = None,
    adaptive_resistance: bool = false,
    previous_channels: Option<Switches> = None,
    effects: Option<Effects> = None,
    rack: Option<Rack> = None,
    voice_filter: String = "off".into(),
    impact_protection: bool = true,
    harmonic_suppression: bool = false,
    auto_gain: bool = false,
    adapter_input: bool = false,
    grip_continuous: bool = false,
    focus_effects: bool = true,
    blend_enabled: bool = false,
    adaptive_share: i32 = 50,
    flydigi_grip_style: String = "clear".into(),
    flydigi_input_source: String = "system".into(),
    audio_source_explicit: bool = false
});
record!(Switches {
    shoulder: bool = false,
    grip: bool = false,
    audio_grip: bool = false,
    trigger: bool = false,
    trigger_press: bool = false
});
record!(Channel {
    gain: i32 = 0,
    sensitivity: i32 = 0,
    threshold: i32 = 0,
    curve: Option<Vec<i32>> = None,
    base: i32 = 9,
    kick: i32 = 30,
    start: i32 = 12,
    frequency: i32 = 20,
    points: Option<Vec<Vec<f64>>> = None,
    travel: i32 = 9,
    follow_trigger_response: bool = false
});
record!(Trigger {
    strength: i32 = 0,
    base: i32 = 9,
    start: i32 = 12,
    frequency: i32 = 20,
    travel: i32 = 9,
    follow_shared: bool = false
});
record!(Overrides {
    left: Option<Trigger> = None,
    right: Option<Trigger> = None
});
record!(Effects {
    impact: i32 = 100,
    tail: i32 = 100,
    recoil: i32 = 100,
    damping: i32 = 100,
    separation: i32 = 100,
    dynamic_frequency: bool = false
});
record!(Rack {
    enabled: bool = false,
    nodes: Option<Vec<Option<Node>>> = None,
    mixer: Option<Mixer> = None
});
record!(Mixer {
    duck: i32 = 45,
    recovery: i32 = 240,
    knee: i32 = 80,
    fatigue: i32 = 25
});
record!(Node {
    enabled: bool = false,
    target: i32 = 0,
    priority: i32 = 0,
    gain: i32 = 100,
    sensitivity: i32 = 100,
    threshold: i32 = 0,
    attack: i32 = 0,
    hold: i32 = 0,
    release: i32 = 0,
    cooldown: i32 = 0
});

impl Rack {
    fn normalize(&mut self) {
        const DEFAULTS: [(bool, i32, i32); 10] = [
            (true, 0, 90),
            (false, 1, 80),
            (true, 1, 50),
            (true, 2, 100),
            (false, 2, 75),
            (true, 3, 60),
            (false, 0, 55),
            (false, 0, 85),
            (false, 1, 40),
            (false, 1, 20),
        ];
        if let Some(m) = &mut self.mixer {
            m.duck = m.duck.clamp(0, 100);
            m.recovery = m.recovery.clamp(30, 1500);
            m.knee = m.knee.clamp(40, 100);
            m.fatigue = m.fatigue.clamp(0, 85);
        }
        let nodes = self.nodes.get_or_insert_default();
        nodes.resize(DEFAULTS.len(), None);
        for (i, (enabled, target, priority)) in DEFAULTS.into_iter().enumerate() {
            let n = nodes[i].get_or_insert_with(|| Node {
                enabled,
                target,
                priority,
                ..Default::default()
            });
            n.target = if i == 5 { 3 } else { n.target.clamp(0, 2) };
            n.priority = n.priority.clamp(0, 100);
            n.gain = n.gain.clamp(0, 100);
            n.sensitivity = n.sensitivity.clamp(10, 250);
            n.threshold = n.threshold.clamp(0, 100);
            n.attack = n.attack.clamp(0, 100);
            n.hold = n.hold.clamp(0, 200);
            n.release = n.release.clamp(0, 500);
            n.cooldown = n.cooldown.clamp(0, 500);
        }
    }
}

fn valid_points(points: &[Vec<f64>]) -> bool {
    (3..=CURVE_LIMIT).contains(&points.len())
        && points
            .iter()
            .all(|p| p.len() == 2 && p.iter().all(|v| (0.0..=1.0).contains(v)))
        && points
            .windows(2)
            .all(|pair| pair[1][0] - pair[0][0] >= 0.009999)
}

#[derive(Clone, Copy)]
pub(super) struct Device {
    pub direct: bool,
    pub native: bool,
    pub shoulders: bool,
    pub linear: bool,
    pub linear_effects: bool,
    pub grip_continuous: bool,
    capability: Option<capability::Capability>,
}
impl From<&Value> for Device {
    fn from(d: &Value) -> Self {
        let capability = d["pid"]
            .as_str()
            .and_then(capability::parse_pid)
            .zip(d["path"].as_str())
            .and_then(|(pid, path)| capability::lookup_identity(pid, path));
        let native_flag = d["nativeRhythm"] == true;
        let native = native_flag && capability.is_some();
        let direct = d["direct"].as_bool().unwrap_or(d["access"] != "grip");
        Self {
            direct,
            native,
            shoulders: direct && native && capability.is_some_and(|entry| entry.policy.shoulders()),
            linear: d["linear"] == true,
            linear_effects: d["linearEffects"] == true,
            grip_continuous: d["brand"] == "flydigi" && d["gripContinuous"] == true,
            capability,
        }
    }
}

impl Device {
    // Fixed synthetic S6 model for the pure DSP preview/replay entry point.
    // Never make a fake HID path or allow this model to authorize live output.
    pub(super) fn offline_preview() -> Self {
        Self {
            direct: true,
            native: true,
            shoulders: true,
            linear: false,
            linear_effects: false,
            grip_continuous: false,
            capability: capability::lookup(0x5173),
        }
    }

    pub(super) fn policy(&self) -> Option<Policy> {
        self.capability.map(|entry| entry.policy)
    }

    pub(super) fn supports_triggers(&self) -> bool {
        self.direct
            && self.native
            && self
                .capability
                .is_some_and(|entry| entry.policy.audio_triggers())
    }

    /// Force-trigger positions (S6/F4). R4's shared vibration and G4's absent
    /// triggers never qualify, and legacy shared-linear devices keep their old
    /// vibration-only encoding.
    pub(super) fn supports_force(&self) -> bool {
        self.supports_triggers()
            && self
                .capability
                .is_some_and(|entry| entry.policy.game_force())
            && !self.linear
    }

    pub(super) fn linear_effects_allowed(&self) -> bool {
        self.linear_effects && self.supports_triggers()
    }

    pub(super) fn route(&self, p: &Profile) -> EffectiveRoute {
        let audio_grip = p.grip && p.audio_grip;
        let game_owns_grip = p.grip && !p.audio_grip;
        match self.capability {
            Some(entry) => {
                entry.effective_route(self.direct && self.native, audio_grip, game_owns_grip)
            }
            None => capability::grip_only_route(audio_grip, game_owns_grip),
        }
    }
}

impl Trigger {
    fn normalize(&mut self, force: bool) {
        self.strength = self.strength.clamp(0, if force { 60 } else { 100 });
        self.base = self.base.clamp(0, 36);
        self.start = self.start.clamp(0, 40);
        self.frequency = self.frequency.clamp(1, 63);
        self.travel = self.travel.clamp(0, 100);
    }
}

fn limits(force: bool, base: &mut i32, kick: &mut i32, start: &mut i32, frequency: &mut i32) {
    *base = (*base).clamp(0, if force { 36 } else { 100 });
    *kick = (*kick).clamp(0, if force { 60 } else { 100 });
    *start = (*start).clamp(0, if force { 40 } else { 100 });
    *frequency = if force {
        (*frequency).clamp(1, 63)
    } else {
        (*frequency).clamp(0, 100)
    };
}

impl Profile {
    pub fn factory(d: Device) -> Self {
        let mut profile = Self {
            grip: true,
            audio_grip: true,
            shoulder: false,
            ..Default::default()
        };
        if d.native {
            let triggers = d.supports_triggers();
            let force = d.supports_force();
            profile = Self {
                shoulder: d.shoulders,
                shoulder_gain: 42,
                grip_gain: 52,
                trigger: triggers,
                base: 0,
                start: if force { 3 } else { 0 },
                kick: if triggers { 16 } else { 0 },
                frequency: if force { 20 } else { 0 },
                trigger_threshold: if triggers { 14 } else { 0 },
                adaptive_triggers: triggers,
                audio_response: "rhythm".into(),
                voice_filter: "balanced".into(),
                ..profile
            };
        }
        profile.normalize(d);
        profile
    }

    pub fn normalize(&mut self, d: Device) {
        self.grip_continuous = d.grip_continuous;
        if !d.grip_continuous {
            self.flydigi_grip_style = "clear".into();
            // Historical field name retained for persisted compatibility;
            // explicit external PCM is a shared input contract, not a motor protocol.
            if !(d.native
                && d.direct
                && self.source_mode == "custom"
                && matches!(self.audio_response.as_str(), "rhythm" | "adaptive")
                && !self.adapter_input
                && matches!(self.flydigi_input_source.as_str(), "rear" | "apex-ring"))
            {
                self.flydigi_input_source = "system".into();
            } else {
                self.audio_source_explicit = false;
            }
        }
        if d.grip_continuous {
            // Old system defaults were not authorization to capture all applications.
            if self.flydigi_input_source == "system" && !self.audio_source_explicit {
                self.flydigi_input_source = "process".into();
            }
            if self.flydigi_input_source != "system" {
                self.audio_source_explicit = false;
            }
            // APEX 5 evidence only covers the two XInput grip motors driven by
            // the already verified continuous WASAPI/GripDsp path. Never carry
            // native/rhythm/adaptive channels into this provider.
            self.audio_response = "continuous".into();
            self.adaptive_triggers = false;
            self.adaptive_resistance = false;
            self.trigger_press = false;
            self.shoulder_press = false;
            self.trigger = false;
            self.shoulder = false;
            self.adaptive_share = 0;
            self.blend_enabled = false;
            self.game_preset = None;
            self.dialogue = false;
            self.dialogue_strength = Some(0);
            self.bgm = Some(false);
            self.grip_bgm = false;
            self.shoulder_bgm = false;
            self.low_latency_dialogue = false;
        }
        if !d.grip_continuous
            && (self.audio_response == "adaptive"
                || self.audio_response == "forza"
                || self.adapter_input)
        {
            self.audio_source_explicit = false;
        }
        let force = d.supports_force();
        let triggers = d.supports_triggers();
        self.adaptive_share = self.adaptive_share.clamp(0, 100);
        if !d.native {
            // XInput-only / grip fallback / unknown native model: keep the
            // historical channels and per-side trigger tuning, but never
            // advertise a native response or shoulder/trigger output.
            self.audio_response = "continuous".into();
            self.adaptive_triggers = false;
            self.trigger = false;
            self.trigger_press = false;
            self.adaptive_resistance = false;
            self.shoulder = false;
            self.shoulder_press = false;
        } else {
            self.shoulder &= d.shoulders;
            self.shoulder_press &= d.shoulders;
            self.trigger &= triggers;
            self.adaptive_triggers &= triggers;
            self.trigger_press &= triggers;
            self.adaptive_resistance &= force && !d.linear;
        }
        // A shared linear report or R4's shared 0x16 would overwrite the
        // game's grip motors. Keep the stored per-side tuning, but never keep
        // an effective trigger route while the game owns the grip.
        if d.native
            && (d.linear || d.policy() == Some(Policy::R4))
            && (!self.grip || !self.audio_grip)
        {
            self.trigger = false;
            self.adaptive_triggers = false;
            self.trigger_press = false;
        }
        if !matches!(
            self.audio_response.as_str(),
            "rhythm" | "adaptive" | "forza"
        ) {
            self.audio_response = "continuous".into();
        }
        if !matches!(
            self.source_mode.as_str(),
            "custom" | "deep" | "pure" | "full"
        ) {
            self.source_mode = "custom".into();
        }
        if !matches!(self.voice_filter.as_str(), "balanced" | "strict") {
            self.voice_filter = "off".into();
        }
        if !matches!(self.adaptive_grip_curve.as_str(), "soft" | "strong") {
            self.adaptive_grip_curve = "linear".into();
        }
        if !matches!(self.close_action.as_str(), "tray" | "exit") {
            self.close_action = "ask".into();
        }
        self.game_preset = self.game_preset.take().filter(|s| {
            s.len() <= 32
                && s.split('-')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
        });
        self.shoulder_gain = self.shoulder_gain.clamp(0, 100);
        self.grip_gain = self.grip_gain.clamp(0, 100);
        limits(
            force,
            &mut self.base,
            &mut self.kick,
            &mut self.start,
            &mut self.frequency,
        );
        self.sensitivity = self.sensitivity.clamp(10, 250);
        for sensitivity in [
            &mut self.shoulder_sensitivity,
            &mut self.grip_sensitivity,
            &mut self.trigger_sensitivity,
        ]
        .into_iter()
        .flatten()
        {
            *sensitivity = (*sensitivity).clamp(10, 250);
        }
        self.shoulder_threshold = self.shoulder_threshold.clamp(0, 100);
        self.grip_threshold = self.grip_threshold.clamp(0, 100);
        self.trigger_threshold = self.trigger_threshold.clamp(0, 100);
        self.channels = self
            .channels
            .take()
            .filter(|channels| channels.len() == CHANNEL_COUNT);
        if let Some(channels) = &mut self.channels {
            for (i, c) in channels.iter_mut().enumerate() {
                let Some(c) = c else { continue };
                c.gain = c.gain.clamp(0, 100);
                c.sensitivity = c.sensitivity.clamp(10, 250);
                c.threshold = c.threshold.clamp(0, 100);
                limits(
                    force && i >= 4,
                    &mut c.base,
                    &mut c.kick,
                    &mut c.start,
                    &mut c.frequency,
                );
                c.travel = c.travel.clamp(0, 100);
                c.curve = c.curve.take().filter(|bands| bands.len() == BAND_COUNT);
                if let Some(bands) = &mut c.curve {
                    for level in bands {
                        *level = (*level).clamp(0, 100);
                    }
                }
                c.points = c.points.take().filter(|points| valid_points(points));
            }
        }
        self.triggers = self
            .triggers
            .take()
            .filter(|t| t.left.is_some() || t.right.is_some());
        if let Some(triggers) = &mut self.triggers {
            for trigger in [&mut triggers.left, &mut triggers.right]
                .into_iter()
                .flatten()
            {
                trigger.normalize(force);
            }
        }
        if let Some(m) = &mut self.effects {
            for level in [
                &mut m.impact,
                &mut m.tail,
                &mut m.recoil,
                &mut m.damping,
                &mut m.separation,
            ] {
                *level = ((*level).clamp(0, 100) + 2) / 5 * 5;
            }
        }
        if let Some(r) = &mut self.rack {
            r.normalize();
        }
    }

    pub fn restore(&mut self, d: Device) {
        self.normalize(d);
        if d.grip_continuous {
            // Do not turn a closed grip output on merely because the device
            // only has grips. Deep mode and start guards require an explicit
            // grip + audio-grip route; validation refuses a closed one.
            return;
        }
        if !d.direct {
            self.audio_response = "continuous".into();
            self.adaptive_triggers = false;
            self.game_preset = None;
        } else if d.native && self.audio_response == "continuous" && !self.grip_only() {
            self.previous_channels.get_or_insert(Switches {
                shoulder: self.shoulder,
                grip: self.grip,
                audio_grip: self.audio_grip,
                trigger: self.trigger,
                trigger_press: self.trigger_press,
            });
        } else {
            return;
        }
        self.shoulder = false;
        self.trigger = false;
        self.trigger_press = false;
        self.grip = true;
        self.audio_grip = true;
    }

    fn grip_only(&self) -> bool {
        self.grip && self.audio_grip && !self.shoulder && !self.trigger
    }
    pub fn dialogue_level(&self) -> i32 {
        self.dialogue_strength
            .unwrap_or(if self.dialogue { 60 } else { 0 })
            .clamp(0, 100)
    }
    pub fn bgm_enabled(&self) -> bool {
        self.bgm.unwrap_or(self.grip_bgm || self.shoulder_bgm)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.flydigi_grip_style.as_str(), "clear" | "rich"),
            super::invalid_data("未知的飞智握把风格。")
        );
        ensure!(
            matches!(
                self.flydigi_input_source.as_str(),
                "system" | "process" | "rear" | "apex-ring" | "telemetry"
            ),
            super::invalid_data("未知的飞智输入来源。")
        );
        if matches!(
            self.flydigi_input_source.as_str(),
            "rear" | "apex-ring" | "telemetry"
        ) {
            ensure!(
                matches!(self.source_mode.as_str(), "custom" | "pure"),
                super::invalid_data("飞智后置PCM、外部混音和遥测仅支持自定义来源。")
            );
        }
        ensure!(
            matches!(
                self.source_mode.as_str(),
                "custom" | "deep" | "pure" | "full"
            ),
            super::invalid_data("未知的触觉来源模式。")
        );
        // Explicit source modes promise a local audio source (or no worker at
        // all for pure). The loopback adapter can outrank WASAPI/DSP in the
        // engine, so it must never be enabled for those modes.
        ensure!(
            self.source_mode == "custom" || !self.adapter_input,
            super::invalid_data(
                "显式来源模式只使用本机音频（系统混音或选定游戏进程），不能启用外部适配器输入；请关闭「允许本机游戏适配器」或切回自定义来源。"
            )
        );
        if self.grip_continuous {
            ensure!(
                !self.adapter_input,
                super::invalid_data("飞智 APEX 5 仅使用本机音频，不支持外部适配器输入。")
            );
            ensure!(
                self.audio_response == "continuous",
                super::invalid_data(
                    "飞智 APEX 5 仅支持连续握把音频，不能使用节奏、自适应或遥测等原生响应。"
                )
            );
            ensure!(
                !self.shoulder
                    && !self.shoulder_press
                    && !self.trigger
                    && !self.trigger_press
                    && !self.adaptive_triggers,
                super::invalid_data(
                    "飞智 APEX 5 仅支持双握把音频：不支持肩键、扳机或自适应扳机通道。"
                )
            );
            ensure!(
                self.source_mode != "full",
                super::invalid_data("飞智 APEX 5 仅支持双握把连续音频，暂不支持全感分区协同模式。")
            );
            ensure!(
                self.source_mode != "deep" || self.grip_only(),
                super::invalid_data("飞智 APEX 5 深感模式需要音频握把输出。")
            );
            return Ok(());
        }
        if self.audio_response == "continuous" {
            ensure!(
                self.grip_only(),
                super::invalid_data("连续模式仅支持音频握把，请关闭肩键和扳机并开启音频握把。")
            );
        } else {
            ensure!(
                self.dialogue_level() == 0 && !self.bgm_enabled(),
                super::invalid_data("对白频段和背景声抑制仅适用于连续模式。")
            );
        }
        match self.source_mode.as_str() {
            "deep" => {
                ensure!(
                    matches!(self.audio_response.as_str(), "rhythm" | "adaptive"),
                    super::invalid_data(
                        "深感模式需要节奏脉冲或自适应音频来源，不能使用连续或遥测响应。"
                    )
                );
                ensure!(
                    !self.grip || self.audio_grip,
                    super::invalid_data("深感模式由音频驱动握把；请切回音频握把或关闭握把。")
                );
                ensure!(
                    self.shoulder || (self.grip && self.audio_grip) || self.active_trigger(),
                    super::invalid_data(
                        "深感模式需要至少一个已启用的音频输出通道；不会自动开启已关闭的通道。"
                    )
                );
            }
            "full" => {
                ensure!(
                    matches!(self.audio_response.as_str(), "rhythm" | "adaptive"),
                    super::invalid_data("全感模式需要节奏脉冲或自适应音频来源。")
                );
                ensure!(
                    self.grip && !self.audio_grip,
                    super::invalid_data("全感模式需要游戏直通握把（握把开启、音频握把关闭）。")
                );
                ensure!(
                    self.shoulder || self.active_trigger(),
                    super::invalid_data(
                        "全感模式需要至少一个已启用的肩键或扳机音频位置；不会自动开启已关闭的通道。"
                    )
                );
            }
            _ => {}
        }
        Ok(())
    }

    pub fn blending(&self) -> bool {
        self.blend_enabled && matches!(self.audio_response.as_str(), "rhythm" | "adaptive")
    }
    pub fn active_trigger(&self) -> bool {
        if self.audio_response == "adaptive" {
            self.adaptive_triggers
        } else {
            self.trigger
        }
    }
    pub fn output(&self, d: Device, i: usize) -> Channel {
        let channel = self.channels.as_ref().and_then(|cs| cs[i].as_ref());
        let mut c = channel.cloned().unwrap_or_else(|| {
            let (gain, sensitivity, threshold) = match i / 2 {
                0 => (
                    self.shoulder_gain,
                    self.shoulder_sensitivity,
                    self.shoulder_threshold,
                ),
                1 => (self.grip_gain, self.grip_sensitivity, self.grip_threshold),
                _ => (self.kick, self.trigger_sensitivity, self.trigger_threshold),
            };
            Channel {
                gain,
                sensitivity: sensitivity.unwrap_or(self.sensitivity),
                threshold,
                kick: self.kick,
                base: self.base,
                start: self.start,
                frequency: self.frequency,
                ..Default::default()
            }
        });
        if d.native && (self.audio_response == "rhythm" || self.blending()) && c.curve.is_none() {
            c.curve = Some(match i / 2 {
                0 => vec![5, 18, 52, 92, 55, 10, 0],
                1 => vec![90, 100, 46, 8, 0, 0, 0],
                _ => vec![22, 55, 90, 46, 12, 0, 0],
            });
            // The automatic EQ has no corresponding user control points.
            c.points = None;
        }
        if i < 4 {
            return c;
        }
        if d.native && self.audio_response != "continuous" {
            // HID already scales force by kick. A second gain would square it.
            if d.linear && d.policy() != Some(Policy::R4) {
                c.kick = c.gain;
            } else {
                c.gain = 100;
            }
            if c.follow_trigger_response {
                c.sensitivity = self.trigger_sensitivity.unwrap_or(self.sensitivity);
                c.threshold = self.trigger_threshold;
            }
        }
        let override_side = self.triggers.as_ref().and_then(|s| {
            if i == 4 {
                s.left.as_ref()
            } else {
                s.right.as_ref()
            }
        });
        if let Some(side) = override_side.filter(|_| d.supports_triggers()) {
            let mut t = if side.follow_shared {
                Trigger {
                    strength: self.kick,
                    base: self.base,
                    start: self.start,
                    frequency: self.frequency,
                    ..Default::default()
                }
            } else {
                side.clone()
            };
            t.normalize(d.supports_force());
            if d.linear {
                c.gain = t.strength;
            }
            c.kick = t.strength;
            c.base = t.base;
            c.start = t.start;
            c.frequency = t.frequency;
            c.travel = t.travel;
        }
        c
    }
}
