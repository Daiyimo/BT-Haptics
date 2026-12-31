// SPDX-License-Identifier: GPL-3.0-only
//! ASB14 feedback. Each HID update renews only the fields it carries.
use crate::capability::Policy;
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

fn word(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}
fn dword(p: &[u8]) -> u32 {
    u32::from_le_bytes(p[..4].try_into().unwrap())
}

#[derive(Default, Clone, Copy)]
struct Sample {
    pair: [u16; 2],
    at: Option<Instant>,
}
impl Sample {
    fn new(pair: [u16; 2], now: Instant) -> Self {
        Self {
            pair,
            at: Some(now),
        }
    }
    fn read(self, now: Instant) -> Option<[u16; 2]> {
        (now.checked_duration_since(self.at?)? < Duration::from_millis(120)).then_some(self.pair)
    }
}

#[derive(PartialEq, Default)]
struct Effect {
    command: [u8; 4],
    zones: Option<Zones>,
}

// A zero bit is a disabled zone, even if all enabled zones have the same
// strength. A range effect instead uses two bits for its endpoints.
#[derive(PartialEq)]
struct Zones {
    mask: u16,
    curve: Option<(u32, u8)>,
}
impl Zones {
    fn force(&self, zone: usize, mode: u8, requested: u8) -> u8 {
        // A static wall can be pre-positioned: its hardware start byte leaves
        // the initial travel free. Never pre-run vibration before its zone.
        let first = self.mask.trailing_zeros() as usize;
        let zone = if mode == 1 { zone.max(first) } else { zone };
        if self.mask & (1 << zone) == 0 {
            return 0;
        }
        self.curve.map_or(requested, |(packed, gain)| {
            (1 + ((packed >> (3 * zone)) & 7) as u8) * gain
        })
    }
}
impl Effect {
    fn decode(e: &[u8; 11]) -> Self {
        let simple = |mode, start, force, param| Self {
            command: [mode, start, force, param],
            ..Self::default()
        };
        let legacy = |x: u8| {
            if x <= 10 {
                ((x as u16 * 64 + 4) / 10) as u8
            } else {
                x.min(80)
            }
        };
        match e[0] {
            1 | 0x11 if e[2] != 0 => return simple(1, e[1], legacy(e[2]), 0),
            2 | 0x12 if e[2] >= e[1] && e[3] != 0 => {
                return simple(3, e[1], legacy(e[3]), (e[2] - e[1]).max(1));
            }
            6 if e[1] != 0 && e[2] != 0 => return simple(2, e[3], e[2].min(80), e[1].min(63)),
            _ => {}
        }
        let mask = word(&e[1..]);
        if !(1..=1023).contains(&mask) {
            return Self::default();
        }
        let first = mask.trailing_zeros() as usize;
        let last = mask.ilog2() as usize;
        let scale = |i: usize| ((i * 192 + 4) / 10) as u8;
        let start = scale(first);
        let force = 8 * ((e[3] & 7) + 1);
        match e[0] {
            0x21 | 0x26 if e[0] == 0x21 || e[9] > 0 => {
                let packed = dword(&e[3..]) & 0x3fff_ffff;
                let peak = (first..=last)
                    .filter(|i| mask & (1 << i) != 0)
                    .map(|i| 1 + ((packed >> (3 * i)) & 7) as u8)
                    .max()
                    .unwrap();
                let (mode, gain, frequency) = if e[0] == 0x21 {
                    (1, 8, 0)
                } else {
                    (2, if e[9] < 10 { 5 } else { 10 }, e[9].min(63))
                };
                Self {
                    command: [mode, start, peak * gain, frequency],
                    zones: Some(Zones {
                        mask,
                        curve: Some((packed, gain)),
                    }),
                }
            }
            0x22 if first == last || last == 9 || e[3] & 0x30 != 0x30 => simple(1, start, force, 0),
            0x22 | 0x25 if first < last => simple(3, start, force, scale(last) - start),
            0x23 | 0x27 if e[4] != 0 => {
                // A single marker specifies only the start, as in c78dded.
                let last = if first == last { 9 } else { last };
                let force = if e[0] == 0x23 {
                    60
                } else {
                    10 + 10 * (((e[3] & 7) + ((e[3] >> 3) & 7)) / 2)
                };
                let range = ((1u16 << (last + 1)) - 1) & (u16::MAX << first);
                Self {
                    command: [2, start, force, e[4].min(63)],
                    zones: Some(Zones {
                        mask: range,
                        curve: None,
                    }),
                }
            }
            _ => Self::default(),
        }
    }
}

#[derive(Default)]
struct Trigger {
    effect: Effect,
    zone: Option<usize>,
    at: Option<Instant>,
    raw: Option<[u8; 11]>,
    last: [u8; 5],
    updates: u64,
    duplicates: u64,
    release_reason: &'static str,
    failure: u8,
    enabled: bool,
    position: u8,
    requested_force: u8,
    final_force: u8,
    pulse_guard: bool,
    press_gate_legacy_dynamic: bool,

    budget: crate::pulse::PulseBudget,
}
// Allow for a delayed exchange and publication before the next zero.
// The consumer independently guards against stale, repeated mapping reads.
const PULSE_MARGIN: Duration = Duration::from_millis(48);
#[cfg(test)]
use crate::pulse::BUDGET as PULSE_BUDGET;
impl Trigger {
    fn reset(&mut self) {
        *self = Self {
            pulse_guard: self.pulse_guard,
            press_gate_legacy_dynamic: self.press_gate_legacy_dynamic,

            budget: std::mem::take(&mut self.budget),
            ..Self::default()
        };
    }
    fn update(&mut self, block: &[u8], now: Instant, side: &str, log: bool) {
        let bytes: &[u8; 11] = block.try_into().unwrap();
        let duplicate = self.raw.as_ref() == Some(bytes);
        if duplicate {
            self.duplicates += 1;
        } else {
            self.updates += 1;
            self.raw = Some(*bytes);
        }
        self.at = Some(now);
        let next = Effect::decode(bytes);
        // Both Off encodings are valid, including packets with unused tail bytes.
        self.failure = u8::from(next.command[0] == 0 && !matches!(bytes[0], 0 | 5));
        if self.effect != next {
            if self.effect.command[0] != 0 && next.command[0] == 0 {
                self.release_reason = "released";
            }
            // Frequency/strength updates within the same zone layout must
            // not turn boundary noise into rapid on/off transitions.
            let same_pulse_zones = self.effect.command[0] == 2
                && next.command[0] == 2
                && self.effect.zones.as_ref().map(|z| z.mask)
                    == next.zones.as_ref().map(|z| z.mask);
            if !same_pulse_zones {
                self.zone = None;
            }
            self.effect = next;
        }
        if log && !duplicate {
            let hex = bytes.iter().map(|x| format!("{x:02X}")).collect::<String>();
            let _ = writeln!(
                io::stdout(),
                "TRIG_RAW side={side} mode=0x{:02X} bytes={hex}",
                bytes[0]
            );
        }
    }
    fn render(&mut self, pos: u8, now: Instant, side: &str, log: bool) -> [u8; 5] {
        self.enabled = true;
        self.position = pos;
        // Vibration expires even if the game continues to send unrelated reports.
        if self.effect.command[0] == 2
            && self
                .at
                .and_then(|t| now.checked_duration_since(t))
                .is_none_or(|dt| dt >= Duration::from_millis(350))
        {
            self.release_reason = "expired";
            self.effect = Effect::default();
            self.zone = None;
        }
        let [mut mode, start, requested, param] = self.effect.command;
        self.requested_force = requested;
        let mut force = requested;
        if let Some(zones) = &self.effect.zones {
            let raw = pos as usize * 10 / 256;
            let z = self.zone.get_or_insert(raw);
            let boundary = |i: usize| (i * 256).div_ceil(10);
            while *z < raw && pos as usize >= boundary(*z + 1) + 4 {
                *z += 1
            }
            while *z > raw && pos as usize <= boundary(*z) - 4 {
                *z -= 1
            }
            // A game may keep renewing a full-range profile at rest. Do not
            // use the budget before a pull or after the player lets go. Raw
            // position 1 still selects zone zero. Static walls stay pre-armed.
            force = if mode == 2 && pos == 0 {
                0
            } else {
                zones.force(*z, mode, requested)
            };
            if force == 0 {
                // Publish a fully neutral side and keep the latched effect.
                // Its 350 ms expiry still runs while outside the active zones.
                mode = 0;
                self.release_reason = "outside-zone";
            }
        }
        // Dynamic legacy mode 6 is vibration, not a pre-armed static wall.
        // All applicable policies gate it by the actual independent press.
        if self.press_gate_legacy_dynamic
            && self.effect.zones.is_none()
            && mode == 2
            && (pos == 0 || pos < start)
        {
            mode = 0;
            force = 0;
            self.release_reason = "outside-zone";
        }
        if self.pulse_guard {
            let allowed = self.budget.allow(now, mode == 2, PULSE_MARGIN);
            if mode == 2 && !allowed {
                self.release_reason = "pulse-budget";
                mode = 0;
                force = 0;
            }
        }
        if mode != 0 {
            self.release_reason = "";
        }
        self.final_force = force;
        let (start, param) = if mode == 0 { (0, 0) } else { (start, param) };
        let active = if mode == 0 { 0 } else { 255 };
        let result = [active, mode, start, force, param];
        if self.last != result {
            self.last = result;
            if log {
                let _ = writeln!(
                    io::stdout(),
                    "TRIG_OUT side={side} pos={pos} active={active} hw_mode={mode} start={start} force={force} param={param}"
                );
            }
        }
        result
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lightbar {
    #[default]
    None,
    Rgb(u8, u8, u8),
    Released,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideStats {
    pub updates: u64,
    pub duplicates: u64,
    pub last_age_ms: Option<u64>,
    pub mode: u8,
    pub position: u8,
    pub enabled: bool,
    pub requested_force: u8,
    pub final_force: u8,
    pub release_reason: &'static str,
    pub failure: u8,
}

pub struct Feedback {
    rumble: Sample,
    energy: Sample,
    transient: Sample,
    wave: Sample,
    edges: Sample,
    kind: u8,
    sequence: u32,
    triggers: [Trigger; 2],
    gate: bool,
    armed: bool,
    flush: bool,
    log: bool,
    diag: bool,
    batches: u64,
    rejected: u64,
    frames: u64,
    lightbar: Lightbar,
    lightbar_at: Option<Instant>,
    // Last accepted lightbar request (including identical colors), for the
    // independent Flydigi preview epoch only. North's change-age is unchanged.
    flydigi_lightbar_at: Option<Instant>,
    lightbar_conflicts: u64,
    native_priority: bool,
    grip_source: u8,
    source_barrier: bool,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlydigiFeedbackSources {
    /// Rear PCM type 3/4, already excluding the trailing speaker peaks.
    pub pcm: Option<[u16; 2]>,
    /// Native energy type 2.
    pub energy: Option<[u16; 2]>,
    /// Traditional ASB HID rumble type 1.
    pub hid: Option<[u16; 2]>,
    pub pcm_sequence: u32,
    pub pcm_kind: u8,
    pub at: [Option<Instant>; 3], // PCM, energy, HID, each independent
    pub mechanical: [Option<crate::flydigi_fusion::ForceIntent>; 2],
    pub mechanical_at: [Option<Instant>; 2],
    pub unsupported_mechanical: [Option<u8>; 2],
    pub lightbar: Lightbar,
    pub lightbar_at: Option<Instant>,
}

impl Default for Feedback {
    fn default() -> Self {
        Self {
            rumble: Sample::default(),
            energy: Sample::default(),
            transient: Sample::default(),
            wave: Sample::default(),
            edges: Sample::default(),
            kind: 0,
            sequence: 0,
            triggers: [Trigger::default(), Trigger::default()],
            gate: true,
            armed: true,
            flush: false,
            log: false,
            diag: false,
            batches: 0,
            rejected: 0,
            frames: 0,
            lightbar: Lightbar::None,
            lightbar_at: None,
            flydigi_lightbar_at: None,
            lightbar_conflicts: 0,
            native_priority: false,
            grip_source: 0,
            source_barrier: false,
        }
    }
}

impl Feedback {
    pub fn new() -> Self {
        Self::from_env(|name| std::env::var(name).ok())
    }
    fn from_env(read: impl Fn(&str) -> Option<String>) -> Self {
        Self::configured(
            crate::pulse::enabled(read("BT_PULSE_GUARD").as_deref()),
            read("BT_HAPTICS_DIAGNOSTICS").as_deref() == Some("1"),
            read("BT_TRIGGER_LOG").as_deref() == Some("1"),
        )
    }
    fn configured(pulse_guard: bool, diag: bool, log: bool) -> Self {
        let mut feedback = Self {
            log,
            diag,
            ..Self::default()
        };
        for trigger in &mut feedback.triggers {
            trigger.pulse_guard = pulse_guard;
        }
        feedback
    }
    #[cfg(test)]
    pub fn with_pulse_guard(mut self, enabled: bool) -> Self {
        for trigger in &mut self.triggers {
            trigger.pulse_guard = enabled;
        }
        self
    }
    #[cfg(test)]
    pub fn with_diagnostics(mut self, enabled: bool) -> Self {
        self.diag = enabled;
        self
    }
    pub fn configure_bridge(&mut self, policy: Policy, p1_open: bool) {
        let r4 = policy == Policy::R4 && p1_open;
        for trigger in &mut self.triggers {
            trigger.press_gate_legacy_dynamic = policy.game_force() || r4;
            if r4 {
                // The R4 game-pulse path must always keep its pulse protection.
                trigger.pulse_guard = true;
            }
        }
    }
    pub fn stats(&self, now: Instant) -> [SideStats; 2] {
        std::array::from_fn(|i| {
            let trigger = &self.triggers[i];
            SideStats {
                updates: trigger.updates,
                duplicates: trigger.duplicates,
                last_age_ms: trigger
                    .at
                    .and_then(|at| now.checked_duration_since(at))
                    .map(|age| age.as_millis() as u64),
                mode: trigger.last[1],
                position: trigger.position,
                enabled: self.gate && self.armed && trigger.enabled,
                requested_force: trigger.requested_force,
                final_force: trigger.final_force,
                release_reason: if trigger.release_reason.is_empty() {
                    "none"
                } else {
                    trigger.release_reason
                },
                failure: trigger.failure,
            }
        })
    }
    // (batches, rejected frames, accepted frames, lightbar conflicts)
    #[cfg(test)]
    pub fn upstream(&self) -> (u64, u64, u64, u64) {
        (
            self.batches,
            self.rejected,
            self.frames,
            self.lightbar_conflicts,
        )
    }
    pub fn lightbar(&self) -> Lightbar {
        self.lightbar
    }
    pub fn lightbar_age(&self, now: Instant) -> Option<Duration> {
        now.checked_duration_since(self.lightbar_at?)
    }
    // Earliest moment the currently published pulse frame must be truncated
    // (published as zero) to keep the sliding-window budget strict.
    pub fn pulse_deadline(&self) -> Option<Instant> {
        self.triggers
            .iter()
            .filter_map(|trigger| trigger.budget.deadline)
            .min()
    }
    pub fn diag_line(&self, now: Instant) -> Option<String> {
        if !self.diag {
            return None;
        }
        let [l, r] = self.stats(now);
        let age = |s: &SideStats| s.last_age_ms.map_or(-1, |v| v as i64);
        Some(format!(
            "FEEDBACK_DIAG v1 L_up={} L_dup={} L_age_ms={} L_mode={} L_force={} L_reason={} L_fail={} R_up={} R_dup={} R_age_ms={} R_mode={} R_force={} R_reason={} R_fail={} batches={} rejected={} frames={} conflicts={}",
            l.updates,
            l.duplicates,
            age(&l),
            l.mode,
            l.final_force,
            l.release_reason,
            l.failure,
            r.updates,
            r.duplicates,
            age(&r),
            r.mode,
            r.final_force,
            r.release_reason,
            r.failure,
            self.batches,
            self.rejected,
            self.frames,
            self.lightbar_conflicts
        ))
    }
    pub fn lightbar_line(&self, now: Instant, preview: bool) -> Option<String> {
        if !self.diag && !preview {
            return None;
        }
        let (state, r, g, b) = match self.lightbar {
            Lightbar::None => ("none", 0, 0, 0),
            Lightbar::Rgb(0, 0, 0) => ("black", 0, 0, 0),
            Lightbar::Rgb(r, g, b) => ("rgb", r, g, b),
            Lightbar::Released => ("released", 0, 0, 0),
        };
        let age = self.lightbar_age(now).map_or(0, |d| d.as_millis() as u64);
        Some(format!(
            "LIGHTBAR v1 state={state} r={r} g={g} b={b} source=host age_ms={age}"
        ))
    }
    pub fn received_trigger(&self) -> bool {
        self.triggers.iter().any(|t| t.at.is_some())
    }
    // Gate trigger updates at the input-request boundary. Disabling clears both
    // sides at once. Re-enabling first needs one successful flush exchange
    // while still disarmed; only then are new trigger commands adopted.
    pub fn gate(&mut self, enabled: bool) {
        if !enabled {
            self.disable();
        } else if !self.gate {
            self.gate = true;
            self.armed = false;
            self.flush = true;
        }
    }
    pub fn needs_flush(&self) -> bool {
        self.flush
    }
    // Confirm a completed exchange. A pending flush exchange drains the old
    // latch while disarmed and arms trigger adoption only after success.
    pub fn finish_batch(&mut self) {
        self.batches = self.batches.wrapping_add(1);
        if self.flush {
            self.flush = false;
            self.armed = true;
        }
    }
    pub fn abort_batch(&mut self) {
        self.batches = self.batches.wrapping_add(1);
        if self.gate {
            self.armed = false;
            self.flush = true;
        }
    }
    fn disable(&mut self) {
        for trigger in &mut self.triggers {
            trigger.reset();
        }
        self.gate = false;
        self.armed = false;
        self.flush = false;
    }
    pub fn accept(&mut self, frame: &[u8], now: Instant) -> bool {
        if frame.len() < 3 || word(&frame[1..]) as usize != frame.len() - 3 {
            self.rejected += 1;
            return false;
        }
        let p = &frame[3..];
        match (frame[0], p.len()) {
            (1, 30) => {
                if p[0] & 1 != 0 || p[4] & 4 != 0 {
                    self.rumble = Sample::new([p[3] as u16 * 257, p[2] as u16 * 257], now);
                }
                // Lightbar flags are orthogonal to triggers and rumble: an
                // invalid flag combination must never overwrite a valid color.
                if p[1] & 0x08 != 0 {
                    self.flydigi_lightbar_at = Some(now);
                    if p[1] & 0x04 != 0 {
                        self.lightbar_conflicts += 1;
                    }
                    if self.lightbar != Lightbar::Released {
                        self.lightbar = Lightbar::Released;
                        self.lightbar_at = Some(now);
                    }
                } else if p[1] & 0x04 != 0 {
                    self.flydigi_lightbar_at = Some(now);
                    let next = Lightbar::Rgb(p[27], p[28], p[29]);
                    if self.lightbar != next {
                        self.lightbar = next;
                        self.lightbar_at = Some(now);
                    }
                }
                if self.gate && self.armed && !self.flush {
                    if p[0] & 8 != 0 {
                        self.triggers[0].update(&p[16..27], now, "L", self.log)
                    }
                    if p[0] & 4 != 0 {
                        self.triggers[1].update(&p[5..16], now, "R", self.log)
                    }
                }
            }
            (2, 16) => {
                let pair = |i: usize| Sample::new([word(&p[i..]), word(&p[i + 2..])], now);
                self.energy = pair(4);
                self.transient = pair(12);
            }
            (3, 36 | 64) | (4, 96) => {
                let seq = dword(p);
                if self.kind == frame[0]
                    && self.wave.read(now).is_some()
                    && seq.wrapping_sub(self.sequence) as i32 <= 0
                {
                    return false;
                }
                self.kind = frame[0];
                self.sequence = seq;
                // Trailing speaker peaks are intentionally excluded.
                let pcm = &p[4..if self.kind == 3 { 36 } else { 68 }];
                let mut rms = [0; 2];
                let mut edges = [0; 2];
                for channel in 0..2 {
                    let mut power = 0i64;
                    let mut prev = None;
                    for pair in pcm.as_chunks::<4>().0 {
                        let value = word(&pair[channel * 2..]) as i16;
                        power += i64::from(value).pow(2);
                        if let Some(old) = prev {
                            edges[channel] = edges[channel].max(value.abs_diff(old))
                        }
                        prev = Some(value);
                    }
                    rms[channel] = (2.0 * (power as f64 / (pcm.len() / 4) as f64).sqrt()) as u16;
                }
                self.wave = Sample::new(rms, now);
                self.edges = Sample::new(edges, now);
            }
            _ => {
                self.rejected += 1;
                return false;
            }
        }
        self.frames = self.frames.wrapping_add(1);
        true
    }
    /// Optional production North route: select only a fresh, actually
    /// received source. A fresh zero from rear PCM is evidence, not absence.
    /// Preserve old compatible max route by default. Only these amplitude
    /// roles change; adaptive trigger commands and lightbar remain orthogonal.
    pub fn set_native_priority(&mut self, enabled: bool) {
        if self.native_priority != enabled {
            self.native_priority = enabled;
            self.grip_source = 0;
            self.source_barrier = true;
        }
    }
    fn prioritized_vibration(&mut self, now: Instant) -> ([u16; 2], [u16; 2]) {
        let hid = self.rumble.read(now);
        let (source, grip, attack) = if self.native_priority {
            if let Some(pcm) = self.wave.read(now) {
                (3, pcm, self.edges.read(now).unwrap_or_default())
            } else if let Some(energy) = self.energy.read(now) {
                (2, energy, self.transient.read(now).unwrap_or_default())
            } else if let Some(rumble) = hid {
                (1, rumble, rumble.map(|x| x / 2))
            } else {
                (0, [0; 2], [0; 2])
            }
        } else {
            let rumble = hid.unwrap_or_default();
            let attack = self
                .edges
                .read(now)
                .or_else(|| self.transient.read(now))
                .unwrap_or_default();
            (
                4,
                self.grips(now),
                std::array::from_fn(|i| attack[i].max(rumble[i] / 2)),
            )
        };
        if self.source_barrier || self.native_priority && source != self.grip_source {
            self.source_barrier = false;
            self.grip_source = source;
            return ([0; 2], [0; 2]);
        }
        self.grip_source = source;
        (grip, attack)
    }
    pub fn grips(&self, now: Instant) -> [u16; 2] {
        let hid = self.rumble.read(now).unwrap_or_default();
        let audio = self
            .wave
            .read(now)
            .or_else(|| self.energy.read(now))
            .unwrap_or_default();
        [hid[0].max(audio[0]), hid[1].max(audio[1])]
    }

    #[allow(dead_code)]
    pub fn flydigi_sources(&self, now: Instant) -> FlydigiFeedbackSources {
        FlydigiFeedbackSources {
            pcm: self.wave.read(now),
            energy: self.energy.read(now),
            hid: self.rumble.read(now),
            pcm_sequence: self.sequence,
            pcm_kind: self.kind,
            at: [self.wave.at, self.energy.at, self.rumble.at],
            mechanical_at: std::array::from_fn(|i| self.triggers[i].at),
            mechanical: std::array::from_fn(|i| {
                let t = &self.triggers[i];
                let cmd = t.effect.command;
                if !self.gate
                    || !self.armed
                    || self.flush
                    // A North zone/range approximation is not an APEX5 wall.
                    // Only the explicit legacy simple resistance requests may
                    // be shown as a limited static preview, never executed.
                    || !t.raw.is_some_and(|raw| matches!(raw[0], 1 | 0x11))
                    || cmd[0] != 1
                    || cmd[2] == 0
                    || !t.at.is_some_and(|at| {
                        now.checked_duration_since(at)
                            .is_some_and(|age| age < Duration::from_millis(120))
                    })
                {
                    return None;
                }
                Some(crate::flydigi_fusion::ForceIntent {
                    stroke: cmd[1].min(192),
                    resistance: cmd[2].min(64),
                })
            }),
            unsupported_mechanical: std::array::from_fn(|i| {
                let t = &self.triggers[i];
                let raw = t.raw?;
                // Preserve the request's actual type for diagnosis instead of
                // silently flattening a sparse/variable/dynamic effect.
                (self.gate
                    && self.armed
                    && !self.flush
                    && !matches!(raw[0], 0 | 1 | 5 | 0x11)
                    && t.at.is_some_and(|at| {
                        now.checked_duration_since(at)
                            .is_some_and(|age| age < Duration::from_millis(120))
                    }))
                .then_some(raw[0])
            }),
            lightbar: self.lightbar,
            lightbar_at: self.flydigi_lightbar_at,
        }
    }
    pub fn levels(
        &mut self,
        gain: [i32; 4],
        enabled: bool,
        pos: [u8; 2],
        now: Instant,
    ) -> [u8; 14] {
        if !enabled {
            self.disable();
            for trigger in &mut self.triggers {
                if trigger.pulse_guard {
                    trigger.budget.allow(now, false, PULSE_MARGIN);
                }
            }
        } else if !self.gate {
            // Direct callers that do not use the exchange gate: only commands
            // accepted after this point may activate a trigger.
            self.gate = true;
            self.armed = true;
            self.flush = false;
        }
        let (grip, attack) = self.prioritized_vibration(now);
        let mut out = [0; 14];
        let scale = |v: u16, i: usize, max| {
            ((v as i32 * gain[i].clamp(0, max) + 12850) / 25700).min(255) as u8
        };
        for i in 0..2 {
            out[i] = scale(attack[i], i, 100);
            out[i + 2] = scale(grip[i], i + 2, 200);
            if enabled {
                let command = self.triggers[i].render(pos[i], now, ["L", "R"][i], self.log);
                out[4 + i] = command[0];
                out[6 + 4 * i..10 + 4 * i].copy_from_slice(&command[1..]);
            }
        }
        out
    }
}

pub fn self_test() {
    let now = Instant::now();
    let mut state = Feedback::default();
    let mut hid = [0u8; 33];
    hid[..7].copy_from_slice(&[1, 30, 0, 13, 0, 255, 10]);
    hid[8] = 0x26;
    hid[9] = 1;
    hid[17] = 80;
    hid[19] = 0x21;
    hid[20] = 1;
    assert!(state.accept(&hid, now));
    assert_eq!(state.grips(now), [2570, 65535]);
    assert!(!state.accept(&hid[..32], now));
    hid[1] = 29;
    assert!(!state.accept(&hid[..32], now));
    let mut audio = [0; 19];
    audio[..2].copy_from_slice(&[2, 16]);
    audio[7..9].copy_from_slice(&[0x34, 0x12]);
    audio[15..17].fill(255);
    assert!(state.accept(&audio, now));
    assert_eq!(state.grips(now), [0x1234, 65535]);
    let levels = state.levels([100, 0, 200, 500], true, [0, 12], now);
    assert_eq!(
        levels,
        [255, 0, 36, 255, 255, 255, 1, 0, 8, 0, 2, 0, 10, 63]
    );
    hid[1] = 30;
    hid[3] = 8;
    hid[19] = 5;
    assert!(state.accept(&hid, now));
    assert_eq!(
        &state.levels([0; 4], true, [0, 12], now)[..6],
        &[0, 0, 0, 0, 0, 255]
    );
    assert_eq!(state.levels([0; 4], false, [0; 2], now), [0; 14]);
    state.levels([0; 4], true, [0; 2], now);
    assert_eq!(state.grips(now - Duration::from_millis(1)), [0; 2]);

    for (block, expected) in [
        ([0x25, 132, 0, 7, 0], [3, 38, 64, 96]),
        ([0x25, 148, 0, 7, 0], [3, 38, 64, 96]),
        ([0x11, 40, 8, 0, 0], [1, 40, 51, 0]),
        ([0x12, 40, 120, 10, 0], [3, 40, 64, 80]),
        ([0x22, 132, 0, 59, 0], [3, 38, 32, 96]),
        ([0x27, 132, 0, 61, 40], [2, 38, 70, 40]),
        ([0x23, 132, 0, 0, 65], [2, 38, 60, 63]),
        ([1, 64, 255, 0, 0], [1, 64, 80, 0]),
        ([2, 64, 160, 255, 0], [3, 64, 80, 96]),
        ([6, 35, 63, 64, 0], [2, 64, 63, 35]),
        ([0x25, 1, 0, 7, 0], [0; 4]),
        ([0x21, 0, 4, 7, 0], [0; 4]),
    ] {
        hid[19..24].copy_from_slice(&block);
        assert!(state.accept(&hid, now));
        for pos in [0, 60, 190] {
            let target = if matches!(block[0], 0x23 | 0x27) && pos == 0 {
                [0; 4]
            } else {
                expected
            };
            assert_eq!(state.levels([0; 4], true, [pos, 0], now)[6..10], target);
        }
        if expected[0] != 2 {
            assert_eq!(
                state.levels([0; 4], true, [0; 2], now + Duration::from_secs(1))[6..10],
                expected
            );
        }
    }
    hid[19..26].copy_from_slice(&[0x21, 0xe4, 3, 0, 0, 0x44, 0x1a]);
    state.accept(&hid, now);
    for (pos, force) in [(0, 8), (85, 0), (165, 16), (220, 24), (245, 32)] {
        assert_eq!(
            state.levels([0; 4], true, [pos, 0], now)[6..10],
            if force == 0 {
                [0; 4]
            } else {
                [1, 38, force, 0]
            }
        );
    }
    hid[3] = 12;
    hid[8..30].fill(0);
    hid[8] = 0x26;
    hid[17] = 30;
    hid[9] = 3;
    hid[11] = 56;
    hid[20] = 3;
    for (mode, raw, pos, l, r) in [
        (0x21, 56, [25, 27], 8, 80),
        (0x21, 56, [27, 25], 8, 80),
        (0x21, 56, [30, 22], 64, 10),
        (0x21, 56, [25, 27], 64, 10),
        (5, 56, [25, 27], 0, 10),
        (0x21, 56, [25, 27], 8, 10),
        (0x21, 56, [52, 27], 64, 10),
        (0x21, 48, [25, 27], 8, 10),
        (0, 0, [25, 27], 0, 0),
    ] {
        hid[19] = mode;
        hid[22] = raw;
        if mode == 0 {
            hid[8] = 0
        }
        state.accept(&hid, now);
        let levels = state.levels([0; 4], true, pos, now);
        assert_eq!([levels[8], levels[12]], [l, r]);
    }

    hid[8] = 0x27;
    hid[9] = 0x81;
    hid[12] = 33;
    hid[19] = 0x21;
    hid[20] = 1;
    state.accept(&hid, now);
    for (elapsed, flags, mode) in [(349, 1, 2), (350, 1, 0), (351, 4, 2)] {
        let stamp = now + Duration::from_millis(elapsed);
        hid[3] = flags;
        state.accept(&hid, stamp);
        let levels = state.levels([0; 4], true, [0, 12], stamp);
        assert_eq!([levels[6], levels[10]], [1, mode]);
    }

    let mut state = Feedback::default();
    for size in [36, 64, 96] {
        let mut pcm = vec![0; size + 3];
        pcm[0] = if size == 96 { 4 } else { 3 };
        pcm[1] = size as u8;
        pcm[3] = size as u8;
        for i in (7..if size == 96 { 71 } else { 39 }).step_by(4) {
            pcm[i..i + 2]
                .copy_from_slice(&if i % 8 == 7 { i16::MAX } else { i16::MIN }.to_le_bytes());
        }
        assert!(state.accept(&pcm, now));
        assert!(!state.accept(&pcm, now));
        assert!(!state.accept(&pcm[..size + 2], now));
        assert_eq!(
            state.levels([100; 4], false, [0; 2], now)[..4],
            [255, 0, 255, 0]
        );
        pcm[3] += 1;
        pcm[7..].fill(0);
        assert!(state.accept(&pcm, now));
        assert_eq!(state.grips(now), [0; 2]);
    }
    assert_eq!(
        state.levels([100; 4], true, [0; 2], now + Duration::from_millis(250)),
        [0; 14]
    );
}
#[test]
fn asb_feedback() {
    self_test();
}

// Seeded fixture generated against Feedback.cs from c78dded. Each update
// contributes its acceptance bit, trigger status, and six timed observations
// of both 16-bit grips and all 14 output bytes. Include both sides of expiry.
// The previous full digest (840A9AB3...952160B0) included held force
// in disabled zones. Pin the unchanged fields separately to that stream,
// and all bytes to the zone-aware rendering. Switches are tested below.
#[test]
fn matches_reference_feedback_stream() {
    use sha2::{Digest, Sha256};
    let mut seed = 0x0c78_dded_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    };
    let modes = [
        0, 1, 2, 5, 6, 0x11, 0x12, 0x21, 0x22, 0x23, 0x25, 0x26, 0x27, 0x88,
    ];
    let types = [
        (1, 30),
        (1, 30),
        (1, 30),
        (1, 30),
        (2, 16),
        (3, 36),
        (3, 64),
        (4, 96),
        (7, 12),
    ];
    let mut state = Feedback::default();
    let mut output = Vec::with_capacity(50_000 * 110);
    let mut unchanged = Sha256::new();
    let mut now = Instant::now();
    for _ in 0..50_000 {
        let (kind, size) = types[next() as usize % types.len()];
        let mut frame = [0u8; 99];
        frame[0] = kind;
        frame[1] = size as u8;
        for b in &mut frame[3..size + 3] {
            *b = next()
        }
        if kind == 1 {
            for i in [8, 19] {
                frame[i] = modes[next() as usize % modes.len()];
                if frame[i] >= 0x21 {
                    frame[i + 2] &= 3
                }
            }
        }
        now += Duration::from_micros(u64::from(next()) * 100);
        output.push(state.accept(&frame[..size + 3], now) as u8);
        output.push(state.received_trigger() as u8);
        unchanged.update(&output[output.len() - 2..]);
        let gains = std::array::from_fn(|_| i32::from(next()) - 10);
        for age in [0, 4, 119, 120, 349, 350] {
            let at = now + Duration::from_millis(age);
            for grip in state.grips(at) {
                output.extend(grip.to_le_bytes());
            }
            let _enabled = next() % 4 != 0;
            output.extend(state.levels(gains, true, [next(), next()], at));
            let mut sample: [u8; 18] = output[output.len() - 18..].try_into().unwrap();
            for (side, trigger) in state.triggers.iter().enumerate() {
                if trigger
                    .raw
                    .is_some_and(|b| matches!(b[0], 0x21 | 0x23 | 0x26 | 0x27))
                {
                    sample[8 + side] = 0;
                    sample[10 + side * 4..14 + side * 4].fill(0);
                }
            }
            unchanged.update(sample);
        }
    }
    assert_eq!(
        format!("{:x}", unchanged.finalize()),
        "e2388d65f6166ea8c569754ba5f984d8eb5ca0e8aadcca928415ef5bd62b2650"
    );
    assert_eq!(
        format!("{:X}", Sha256::digest(output)),
        "A4C795674C449F566A1F996BB9572FF0C5D8FA30240C19AE62EEA9A5A6AB27B6"
    );
}

#[cfg(test)]
fn trigger_frame(flags: u8, left: Option<[u8; 11]>, right: Option<[u8; 11]>) -> [u8; 33] {
    let mut frame = [0u8; 33];
    frame[..4].copy_from_slice(&[1, 30, 0, flags]);
    if let Some(block) = right {
        frame[8..19].copy_from_slice(&block);
    }
    if let Some(block) = left {
        frame[19..30].copy_from_slice(&block);
    }
    frame
}

#[cfg(test)]
const RESIST: [u8; 11] = [0x21, 3, 0, 0x38, 0, 0, 0, 0, 0, 0, 0];
#[cfg(test)]
const PULSE: [u8; 11] = [0x27, 132, 0, 61, 40, 0, 0, 0, 0, 0, 0];
#[cfg(test)]
const SEGMENT: [u8; 11] = [0x22, 132, 0, 59, 0, 0, 0, 0, 0, 0, 0];

#[test]
fn disable_reenable_requires_fresh_effect() {
    let t0 = Instant::now();
    let mut state = Feedback::default();
    let left = trigger_frame(0x08, Some(RESIST), None);
    assert!(state.accept(&left, t0));
    let first = state.levels([0; 4], true, [0; 2], t0);
    assert_eq!((first[4], first[6..10].to_vec()), (255, vec![1, 0, 8, 0]));

    let off = t0 + Duration::from_millis(20);
    assert_eq!(state.levels([0; 4], false, [0; 2], off), [0; 14]);
    assert!(!state.received_trigger());
    // A command accepted while disabled cannot revive either.
    assert!(state.accept(&left, off + Duration::from_millis(1)));
    // No new command after re-enabling: the old resistance must stay gone.
    let later = t0 + Duration::from_millis(2020);
    assert_eq!(state.levels([0; 4], true, [0; 2], later), [0; 14]);

    // Only a fresh command after re-enabling restores its own side.
    let fresh = later + Duration::from_millis(20);
    let right = trigger_frame(0x04, None, Some(RESIST));
    assert!(state.accept(&right, fresh));
    let levels = state.levels([0; 4], true, [0; 2], fresh);
    assert_eq!((levels[4], levels[5]), (0, 255));
    assert_eq!(&levels[6..10], &[0; 4]);
    assert_eq!(&levels[10..14], &[1, 0, 8, 0]);
    assert!(state.received_trigger());
}

#[test]
fn disable_clears_pulse_segment_and_both_sides() {
    let t0 = Instant::now();
    let pulse = trigger_frame(0x04, None, Some(PULSE));
    let segment = trigger_frame(0x08, Some(SEGMENT), None);
    for (frame, mode) in [(pulse, 2), (segment, 3)] {
        let mut state = Feedback::default();
        assert!(state.accept(&frame, t0));
        let active = state.levels([0; 4], true, [128; 2], t0);
        assert_eq!(active[4..6].iter().filter(|&&v| v == 255).count(), 1);
        assert!(active[6..14].iter().any(|&v| v != 0));
        assert!(
            active[6..14]
                .chunks(4)
                .any(|side| side[0] == mode && side[2] > 0)
        );
        assert_eq!(
            state.levels([0; 4], false, [0; 2], t0 + Duration::from_millis(10)),
            [0; 14]
        );
        // Mode 2 would expire at 350 ms and mode 3 would persist; neither returns.
        for ms in [360, 1000, 2000] {
            let at = t0 + Duration::from_millis(ms);
            assert_eq!(state.levels([0; 4], true, [0; 2], at), [0; 14]);
        }
    }
    // A pulse still expires at the 350 ms boundary while enabled.
    let mut state = Feedback::default();
    assert!(state.accept(&pulse, t0));
    assert_ne!(
        state.levels([0; 4], true, [128; 2], t0 + Duration::from_millis(349))[10..14],
        [0; 4]
    );
    assert_eq!(
        state.levels([0; 4], true, [128; 2], t0 + Duration::from_millis(350))[10..14],
        [0; 4]
    );
    // A segment stays active for a long time while enabled.
    let mut state = Feedback::default();
    assert!(state.accept(&segment, t0));
    assert_ne!(
        state.levels([0; 4], true, [0; 2], t0 + Duration::from_secs(5))[6..10],
        [0; 4]
    );
}

#[test]
fn gate_blocks_stale_batches_and_preserves_grips() {
    let t0 = Instant::now();
    let mut state = Feedback::default();
    let mut frame = trigger_frame(0x08, Some(RESIST), None);
    frame[5] = 200; // p[2] -> right grip
    frame[6] = 100; // p[3] -> left grip
    frame[3] |= 1; // rumble flag

    state.gate(false);
    assert!(state.accept(&frame, t0));
    let gains = [0, 0, 100, 100];
    let levels = state.levels(gains, false, [0; 2], t0);
    assert_eq!(&levels[..4], &[0, 0, 100, 200]);
    assert_eq!(&levels[4..], &[0; 10]);

    // Re-enabling opens one barrier exchange: a command latched while off is
    // dropped (non-trigger fields still pass), then fresh commands work.
    state.gate(true);
    assert!(state.accept(&frame, t0 + Duration::from_millis(4)));
    state.finish_batch();
    let levels = state.levels(gains, true, [0; 2], t0 + Duration::from_millis(4));
    assert_eq!(&levels[..4], &[0, 0, 100, 200]);
    assert_eq!(&levels[4..], &[0; 10]);

    let fresh = t0 + Duration::from_millis(8);
    assert!(state.accept(&frame, fresh));
    let levels = state.levels(gains, true, [0; 2], fresh);
    assert_eq!((levels[4], levels[5]), (255, 0));
    assert_eq!(&levels[6..10], &[1, 0, 8, 0]);
}

#[test]
fn same_cycle_toggle_and_rebuild_do_not_replay() {
    let t0 = Instant::now();
    let mut state = Feedback::default();
    assert!(state.accept(&trigger_frame(0x08, Some(RESIST), None), t0));
    assert_eq!(state.levels([0; 4], true, [0; 2], t0)[6..10], [1, 0, 8, 0]);
    // Off then on inside one loop cycle: no render of the previous effect.
    assert_eq!(
        state.levels([0; 4], false, [0; 2], t0 + Duration::from_millis(1)),
        [0; 14]
    );
    assert_eq!(
        state.levels([0; 4], true, [0; 2], t0 + Duration::from_millis(2)),
        [0; 14]
    );
    assert_eq!(
        state.levels([0; 4], true, [0; 2], t0 + Duration::from_secs(2)),
        [0; 14]
    );
    // A rebuilt session starts neutral and needs its own fresh command.
    let mut rebuilt = Feedback::default();
    assert_eq!(
        rebuilt.levels([0; 4], true, [0; 2], t0 + Duration::from_secs(2)),
        [0; 14]
    );
    assert!(rebuilt.accept(&trigger_frame(0x08, Some(RESIST), None), t0));
    assert_eq!(
        rebuilt.levels([0; 4], true, [0; 2], t0)[6..10],
        [1, 0, 8, 0]
    );
}

#[test]
fn flood_cannot_rearm_pulse_and_budget_recovers_after_release() {
    let t0 = Instant::now();
    let mut state = Feedback::default().with_pulse_guard(true);
    assert!(state.accept(&trigger_frame(0x08, Some(PULSE), None), t0));
    let mut blocked_at = None;
    let mut ms = 0u64;
    while ms <= 3000 {
        let now = t0 + Duration::from_millis(ms);
        if ms.is_multiple_of(100) {
            let changed = [0x27, 132, 0, 61, 40, 0, 0, 0, 0, 0, 0];
            let other = [0x27, 132, 0, 0x0d, 20, 0, 0, 0, 0, 0, 0];
            let block = if (ms / 100).is_multiple_of(2) {
                changed
            } else {
                other
            };
            assert!(state.accept(&trigger_frame(0x08, Some(block), None), now));
        }
        let out = state.levels([0; 4], true, [128; 2], now);
        if out[4] == 0 && blocked_at.is_none() && ms > 0 {
            blocked_at = Some(ms);
        }
        if blocked_at.is_some() {
            assert_eq!(&out[4..], &[0; 10], "ms {ms}");
        }
        ms += 4;
    }
    let blocked = blocked_at.expect("pulse budget must silence a 3 s flood");
    assert_eq!(
        blocked, 604,
        "the last published 4 ms frame needs a scheduling margin"
    );
    let stats = state.stats(t0 + Duration::from_millis(3000));
    assert_eq!(stats[0].release_reason, "pulse-budget");

    // Releasing the pulse (no renewal for 350 ms expiry + 150 ms quiet) and
    // letting the one-second window drain allows a fresh command again.
    for ms in (3600..=3780).step_by(20) {
        assert_eq!(
            state.levels([0; 4], true, [128; 2], t0 + Duration::from_millis(ms)),
            [0; 14],
            "release ms {ms}"
        );
    }
    let fresh = t0 + Duration::from_millis(3800);
    assert!(state.accept(&trigger_frame(0x08, Some(PULSE), None), fresh));
    assert_ne!(state.levels([0; 4], true, [128; 2], fresh)[6..10], [0; 4]);
}

#[test]
fn pulse_guard_keeps_static_resistance_and_segment_untouched() {
    let t0 = Instant::now();
    let mut state = Feedback::default().with_pulse_guard(true);
    // Long-running static resistance is legal and must not be silenced.
    assert!(state.accept(&trigger_frame(0x08, Some(RESIST), None), t0));
    for ms in [0, 500, 1000, 2000, 5000] {
        let out = state.levels([0; 4], true, [0; 2], t0 + Duration::from_millis(ms));
        assert_eq!(out[6..10], [1, 0, 8, 0], "ms {ms}");
    }
    // A segment (mode 3) also stays; only mode 2 counts toward the pulse budget.
    let mut state = Feedback::default().with_pulse_guard(true);
    assert!(state.accept(&trigger_frame(0x04, None, Some(SEGMENT)), t0));
    for ms in [0, 700, 1500] {
        let out = state.levels([0; 4], true, [0; 2], t0 + Duration::from_millis(ms));
        assert_ne!(out[10..14], [0; 4], "ms {ms}");
    }
}

#[test]
fn fake_clock_replay_reports_per_side_stats() {
    let t0 = Instant::now();
    let mut state = Feedback::default().with_diagnostics(true);
    let left = trigger_frame(0x08, Some(RESIST), None);
    assert!(state.accept(&left, t0));
    assert!(state.accept(&left, t0 + Duration::from_millis(10)));
    let stats = state.stats(t0 + Duration::from_millis(50));
    assert_eq!((stats[0].updates, stats[0].duplicates), (1, 1));
    assert_eq!(stats[0].last_age_ms, Some(40));
    assert_eq!(stats[0].release_reason, "none");
    let out = state.levels([100; 4], true, [0; 2], t0 + Duration::from_millis(50));
    assert_eq!(out[6..10], [1, 0, 8, 0]);
    // Gain only scales shoulders and grips; the trigger switch and mode do not move.
    let muted = state.levels([0; 4], true, [0; 2], t0 + Duration::from_millis(50));
    assert_eq!(&muted[4..6], &out[4..6]);
    let stats = state.stats(t0 + Duration::from_millis(60));
    assert_eq!(stats[0].mode, 1);
    assert_eq!(stats[0].requested_force, 64);
    assert_eq!(stats[0].final_force, 8);
    assert_eq!(stats[0].failure, 0);
    assert!(stats[0].enabled);

    assert!(state.accept(&trigger_frame(0x04, None, Some(PULSE)), t0));
    let _ = state.levels([0; 4], true, [128; 2], t0 + Duration::from_millis(350));
    let stats = state.stats(t0 + Duration::from_millis(350));
    assert_eq!(stats[1].mode, 0);
    assert_eq!(stats[1].release_reason, "expired");
    // Unknown non-zero blocks set the failure code instead of an effect.
    assert!(state.accept(
        &trigger_frame(0x04, None, Some([0x88, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10])),
        t0
    ));
    assert_eq!(state.stats(t0)[1].failure, 1);

    // Disabling clears diagnostics state as well as effects.
    let _ = state.levels([0; 4], false, [0; 2], t0 + Duration::from_millis(360));
    let stats = state.stats(t0 + Duration::from_millis(360));
    assert_eq!(
        (stats[0].updates, stats[0].mode, stats[0].enabled),
        (0, 0, false)
    );
    state.gate(true);
    state.finish_batch();
    assert!(!state.accept(&[0u8; 5], t0));
    let (batches, rejected, frames, conflicts) = state.upstream();
    assert_eq!((batches, rejected, frames, conflicts), (1, 1, 4, 0));
    let line = state.diag_line(t0).unwrap();
    assert!(line.starts_with("FEEDBACK_DIAG v1 L_up=0 "), "{line}");
}

#[cfg(test)]
mod light_profile;

#[cfg(test)]
fn rgb_frame(flags2: u8, rgb: [u8; 3]) -> [u8; 33] {
    let mut frame = [0u8; 33];
    frame[..4].copy_from_slice(&[1, 30, 0, 0]);
    frame[4] = flags2;
    frame[30..33].copy_from_slice(&rgb);
    frame
}

#[test]
fn rgb_valid_black_release_and_generation() {
    let t0 = Instant::now();
    let mut state = Feedback::default();
    assert_eq!(state.lightbar(), Lightbar::None);
    assert!(state.accept(&rgb_frame(0, [12, 34, 56]), t0));
    assert_eq!(state.lightbar(), Lightbar::None);
    assert!(state.accept(&rgb_frame(0x04, [12, 34, 56]), t0));
    assert_eq!(state.lightbar(), Lightbar::Rgb(12, 34, 56));
    assert_eq!(
        state.lightbar_line(t0, true).as_deref(),
        Some("LIGHTBAR v1 state=rgb r=12 g=34 b=56 source=host age_ms=0")
    );
    assert_eq!(
        state.lightbar_age(t0 + Duration::from_millis(70)),
        Some(Duration::from_millis(70))
    );
    // Repeating the same color does not reset its age.
    assert!(state.accept(
        &rgb_frame(0x04, [12, 34, 56]),
        t0 + Duration::from_millis(100)
    ));
    assert_eq!(
        state.lightbar_age(t0 + Duration::from_millis(150)),
        Some(Duration::from_millis(150))
    );
    // Invalid flags never overwrite a valid color.
    assert!(state.accept(
        &rgb_frame(0x01, [255, 255, 255]),
        t0 + Duration::from_millis(150)
    ));
    assert_eq!(state.lightbar(), Lightbar::Rgb(12, 34, 56));
    // Valid black turns the lightbar off and is distinct from no data.
    assert!(state.accept(&rgb_frame(0x04, [0, 0, 0]), t0 + Duration::from_millis(200)));
    assert_eq!(state.lightbar(), Lightbar::Rgb(0, 0, 0));
    // Release wins over a simultaneous write and is counted.
    assert!(state.accept(&rgb_frame(0x0c, [1, 2, 3]), t0 + Duration::from_millis(250)));
    assert_eq!(state.lightbar(), Lightbar::Released);
    assert_eq!(state.upstream().3, 1);
    assert!(!state.accept(&[1, 30, 0, 0x04], t0));
    assert!(!state.accept(&[2, 16, 0, 0, 0], t0));
    assert_eq!(state.lightbar(), Lightbar::Released);

    // Lightbar commands are orthogonal to motors and trigger expiry.
    let mut state = Feedback::default();
    assert!(state.accept(&trigger_frame(0x08, Some(PULSE), None), t0));
    assert!(state.accept(&rgb_frame(0x04, [9, 8, 7]), t0 + Duration::from_millis(100)));
    assert_eq!(state.grips(t0 + Duration::from_millis(100)), [0, 0]);
    assert_ne!(
        state.levels([0; 4], true, [128; 2], t0 + Duration::from_millis(349))[6..10],
        [0; 4]
    );
    assert_eq!(
        state.levels([0; 4], true, [128; 2], t0 + Duration::from_millis(350))[6..10],
        [0; 4]
    );
    // A rebuilt session (new generation) starts without the old color.
    assert_eq!(Feedback::default().lightbar(), Lightbar::None);
    assert!(state.lightbar_line(t0, false).is_none());
    let mut diag = Feedback::default().with_diagnostics(true);
    assert!(diag.accept(&rgb_frame(0x04, [12, 34, 56]), t0));
    let line = diag
        .lightbar_line(t0 + Duration::from_millis(5), false)
        .unwrap();
    assert!(
        line.starts_with("LIGHTBAR v1 state=rgb r=12 g=34 b=56 source=host age_ms=5"),
        "{line}"
    );
}

#[cfg(test)]
fn exchange_round(
    state: &mut Feedback,
    triggers: bool,
    frames: &[&[u8; 33]],
    now: Instant,
) -> [u8; 14] {
    state.gate(triggers);
    if state.needs_flush() {
        for frame in frames {
            let _ = state.accept(*frame, now);
        }
        state.finish_batch();
    }
    for frame in frames {
        let _ = state.accept(*frame, now);
    }
    state.finish_batch();
    // Keep timing tests inside the active range of the 0x27 fixture.
    state.levels([0; 4], triggers, [128; 2], now)
}

#[test]
fn production_startup_and_switches_keep_pulse_guard() {
    let neutral = trigger_frame(0, None, None);
    let changed = [0x27, 132, 0, 0x0d, 20, 0, 0, 0, 0, 0, 0];
    for left in [true, false] {
        let t0 = Instant::now();
        let mut state = Feedback::configured(true, false, false);
        // Start with feedback disabled, then enable it during the session.
        let _ = exchange_round(&mut state, false, &[&neutral], t0);
        let mut active_ms = 0u64;
        let mut blocked = false;
        for ms in (0..=1500u64).step_by(4) {
            let now = t0 + Duration::from_millis(ms);
            let block = if (ms / 100).is_multiple_of(2) {
                PULSE
            } else {
                changed
            };
            let frame = if left {
                trigger_frame(0x08, Some(block), None)
            } else {
                trigger_frame(0x04, None, Some(block))
            };
            let out = exchange_round(&mut state, true, &[&frame], now);
            let active = if left { out[4] } else { out[5] };
            if active != 0 {
                active_ms += 4;
            } else if ms > 0 {
                blocked = true;
            }
        }
        assert!(blocked, "left={left}: pulse side was never silenced");
        assert!(
            active_ms <= 650,
            "left={left}: active {active_ms} ms > 650 ms"
        );
        assert!(active_ms >= 600, "left={left}: active only {active_ms} ms");
        // The other side is independent and can still start a fresh pulse.
        let other = if left {
            trigger_frame(0x04, None, Some(PULSE))
        } else {
            trigger_frame(0x08, Some(PULSE), None)
        };
        let later = t0 + Duration::from_millis(2000);
        let out = exchange_round(&mut state, true, &[&other], later);
        assert_ne!(if left { out[5] } else { out[4] }, 0);
    }
}

#[test]
fn rapid_switch_and_off_frames_cannot_reset_pulse_budget() {
    let t0 = Instant::now();
    let pulse = trigger_frame(0x08, Some(PULSE), None);
    let mut state = Feedback::configured(true, false, false);
    let mut active_ms = 0u64;
    for ms in (0..=1000u64).step_by(4) {
        let off = (100..120).contains(&(ms % 200));
        let out = exchange_round(&mut state, !off, &[&pulse], t0 + Duration::from_millis(ms));
        if out[4] != 0 {
            active_ms += 4;
        }
    }
    assert!(
        active_ms <= 650,
        "rapid switches must not reset budget: {active_ms} ms"
    );
    // A legal static resistance still renders while the pulse budget is spent.
    let resist = trigger_frame(0x08, Some([0x21, 0xff, 3, 0, 0, 0, 0, 0, 0, 0, 0]), None);
    let later = t0 + Duration::from_millis(2000);
    let out = exchange_round(&mut state, true, &[&resist], later);
    assert_eq!(out[6..10], [1, 0, 8, 0]);
    // Explicit opt-out keeps the old unlimited behavior.
    let mut off = Feedback::configured(false, false, false);
    let mut active = 0u64;
    for ms in (0..=1000u64).step_by(4) {
        let out = exchange_round(&mut off, true, &[&pulse], t0 + Duration::from_millis(ms));
        if out[4] != 0 {
            active += 4;
        }
    }
    assert!(active > 900, "opt-out should not throttle: {active} ms");
    // Environment parsing keeps the same explicit off switch.
    let env = |name: &str| match name {
        "BT_PULSE_GUARD" => Some("0".to_owned()),
        _ => None,
    };
    let mut disabled = Feedback::from_env(env);
    let out = exchange_round(
        &mut disabled,
        true,
        &[&pulse],
        t0 + Duration::from_millis(400),
    );
    assert_ne!(out[4], 0);
}

#[test]
fn enable_flush_confirms_before_arming_and_keeps_one_shot_new_command() {
    let t0 = Instant::now();
    let mut state = Feedback::default();
    state.gate(false);
    state.finish_batch();
    // A stale command latched while disabled must not revive after enabling.
    assert!(state.accept(&trigger_frame(0x08, Some(RESIST), None), t0));
    state.gate(true);
    assert!(state.needs_flush());
    assert!(!state.stats(t0)[0].enabled);
    // The flush exchange drains the stale latch while disarmed, but keeps
    // non-trigger fields such as grips.
    let mut mixed = trigger_frame(0x08, Some(RESIST), None);
    mixed[3] |= 1;
    mixed[5] = 200;
    mixed[6] = 100;
    assert!(state.accept(&mixed, t0));
    state.finish_batch();
    assert!(!state.needs_flush());
    let out = state.levels([0, 0, 100, 100], true, [0; 2], t0);
    assert_eq!(&out[..4], &[0, 0, 100, 200]);
    assert_eq!(&out[4..], &[0; 10]);

    // A one-shot fresh command after confirmation takes effect without retry.
    let fresh = t0 + Duration::from_millis(4);
    assert!(state.accept(&trigger_frame(0x08, Some(RESIST), None), fresh));
    state.finish_batch();
    assert_eq!(
        state.levels([0; 4], true, [0; 2], fresh)[6..10],
        [1, 0, 8, 0]
    );

    // A failed exchange leaves the gate disarmed and retries the flush later.
    state.gate(false);
    state.finish_batch();
    state.gate(true);
    assert!(state.needs_flush());
    state.abort_batch();
    assert!(state.needs_flush());
    assert!(state.accept(&trigger_frame(0x08, Some(RESIST), None), fresh));
    assert_eq!(state.levels([0; 4], true, [0; 2], fresh)[6..10], [0; 4]);
    state.finish_batch();
    let retry = fresh + Duration::from_millis(4);
    assert!(state.accept(&trigger_frame(0x08, Some(RESIST), None), retry));
    state.finish_batch();
    assert_eq!(
        state.levels([0; 4], true, [0; 2], retry)[6..10],
        [1, 0, 8, 0]
    );
}

#[test]
fn production_constructor_enables_pulse_guard_by_default() {
    // Same path as Feedback::new() when BT_PULSE_GUARD is not set to off.
    let state = Feedback::configured(true, false, false);
    assert!(state.triggers.iter().all(|trigger| trigger.pulse_guard));
    if std::env::var("BT_PULSE_GUARD").is_err() {
        let state = Feedback::new();
        assert!(state.triggers.iter().all(|trigger| trigger.pulse_guard));
    }
}

#[test]
fn irregular_pulse_cadence_and_long_off_recovery_stay_within_budget() {
    let t = Instant::now();
    let pulse = trigger_frame(0x08, Some(PULSE), None);
    let off = trigger_frame(0x08, Some([0; 11]), None);
    for model in ["original", "gap", "jitter", "steady", "many"] {
        let mut state = Feedback::configured(true, false, false);
        exchange_round(&mut state, false, &[], t);
        let mut ms = 0u64;
        let mut first_second = 0u64;
        while ms < 3000 {
            let (active, enabled, step) = match model {
                "original" => (!(600..620).contains(&ms), true, 4),
                "gap" => (ms % 100 < 80, true, if ms % 100 == 76 { 24 } else { 4 }),
                "jitter" => (ms % 12 < 8, true, 4),
                "steady" => (true, true, 4),
                _ => (
                    ms % 24 < 20,
                    true,
                    if ms.is_multiple_of(24) { 20 } else { 4 },
                ),
            };
            let packet = if active { &pulse } else { &off };
            let out = exchange_round(
                &mut state,
                enabled,
                &[packet],
                t + Duration::from_millis(ms),
            );
            if out[4] != 0 && ms < 1000 {
                first_second += step.min(1000 - ms);
            }
            ms += step;
        }
        assert!(
            first_second <= 650,
            "{model}: published {first_second} ms in first second"
        );
        assert!(
            first_second >= 600,
            "{model}: unexpectedly low {first_second} ms"
        );
    }
    // A long disabled interval still settles the last published interval and
    // lets the release timer run, so the next legal pulse is not blocked.
    let mut state = Feedback::configured(true, false, false);
    exchange_round(&mut state, false, &[], t);
    let mut ms = 0u64;
    let mut after_off = 0u64;
    while ms < 3000 {
        let enabled = !(700..2200).contains(&ms);
        let out = exchange_round(
            &mut state,
            enabled,
            &[&pulse],
            t + Duration::from_millis(ms),
        );
        if out[4] != 0 && ms >= 2200 {
            after_off += 4;
        }
        ms += 4;
    }
    assert!(
        after_off > 0,
        "pulse stayed blocked after a long off period"
    );
}

#[test]
fn pulse_deadline_tracks_published_expiry_and_clears_on_off() {
    let t = Instant::now();
    let pulse = trigger_frame(0x08, Some(PULSE), None);
    let off = trigger_frame(0x08, Some([0; 11]), None);
    let mut state = Feedback::configured(true, false, false);
    exchange_round(&mut state, false, &[], t);
    let start = t + Duration::from_millis(10);
    assert_ne!(exchange_round(&mut state, true, &[&pulse], start)[4], 0);
    assert_eq!(
        state.pulse_deadline(),
        Some(start + PULSE_BUDGET),
        "first published pulse should expire at the full budget"
    );
    let next = start + Duration::from_millis(4);
    assert_ne!(exchange_round(&mut state, true, &[&pulse], next)[4], 0);
    assert_eq!(
        state.pulse_deadline(),
        Some(start + PULSE_BUDGET),
        "expiry must remain anchored to the sliding window"
    );
    exchange_round(&mut state, true, &[&off], start + Duration::from_millis(20));
    assert_eq!(state.pulse_deadline(), None);
    // After the flood is blocked there is no published pulse to truncate.
    let mut blocked = Feedback::configured(true, false, false);
    exchange_round(&mut blocked, false, &[], t);
    let mut ms = 0u64;
    while ms < 700 {
        exchange_round(&mut blocked, true, &[&pulse], t + Duration::from_millis(ms));
        ms += 4;
    }
    assert_eq!(blocked.pulse_deadline(), None);
}

#[test]
fn fresh_pulse_passes_only_after_quiet_release_and_window_recovery() {
    let t = Instant::now();
    let pulse = trigger_frame(0x08, Some(PULSE), None);
    let off = trigger_frame(0x08, Some([0; 11]), None);
    let mut state = Feedback::configured(true, false, false);
    exchange_round(&mut state, false, &[], t);
    for ms in (0..=700u64).step_by(4) {
        exchange_round(&mut state, true, &[&pulse], t + Duration::from_millis(ms));
    }
    // Quiet off frames from 704 ms onward: the release timer runs, but the
    // next frame's reserve still exceeds the budget until the window slides.
    for ms in (704..=780u64).step_by(20) {
        exchange_round(&mut state, true, &[&off], t + Duration::from_millis(ms));
    }
    let early = exchange_round(&mut state, true, &[&pulse], t + Duration::from_millis(800));
    assert_eq!(early[4], 0, "pulse passed before the window recovered");
    for ms in (804..=1700u64).step_by(20) {
        exchange_round(&mut state, true, &[&off], t + Duration::from_millis(ms));
    }
    let fresh = exchange_round(&mut state, true, &[&pulse], t + Duration::from_millis(1700));
    assert_ne!(
        fresh[4], 0,
        "first legal pulse after quiet recovery was blocked"
    );
}

#[test]
fn disabled_zones_do_not_spend_the_pulse_budget() {
    let t = Instant::now();
    let mut f = Feedback::from_env(|_| None);
    let sparse = [0x21, 0b101, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let pulse = [0x26, 0xfc, 3, 0, 0, 0, 0, 0, 0, 24, 0];
    let mut idle = 0;
    for ms in (0..1500).step_by(4) {
        let now = t + Duration::from_millis(ms);
        f.accept(&trigger_frame(12, Some(sparse), Some(pulse)), now);
        let v = f.levels([0; 4], true, [38, 0], now);
        if v[5] > 0 {
            idle += 4;
        }
    }
    let pressed = f.levels([0; 4], true, [38, 180], t + Duration::from_millis(1500));
    let released = f.levels([0; 4], true, [64, 0], t + Duration::from_millis(1516));
    println!(
        "PROBE waiting_ms={idle} pressed={} sparse_gap={} next_zone={} released={}",
        pressed[5], pressed[4], released[4], released[5]
    );
    assert_eq!(
        (idle, pressed[5], pressed[4], released[4], released[5]),
        (0, 255, 0, 255, 0)
    );
}
#[test]
fn single_marker_pulses_start_at_the_marker_and_continue_to_full_pull() {
    let t = Instant::now();
    let mut f = Feedback::from_env(|_| None);
    let machine = [0x27, 4, 0, 61, 40, 0, 0, 0, 0, 0, 0];
    let mut gallop = machine;
    gallop[0] = 0x23;
    f.accept(&trigger_frame(12, Some(machine), Some(gallop)), t);
    for (i, pos) in [0, 30, 100, 255, 0].into_iter().enumerate() {
        let out = f.levels(
            [0; 4],
            true,
            [pos; 2],
            t + Duration::from_millis(i as u64 * 4),
        );
        if pos >= 100 {
            assert_eq!(out[4..], [255, 255, 2, 38, 70, 40, 2, 38, 60, 40]);
        } else {
            assert_eq!(out[4..], [0; 10]);
        }
    }
    let mut segment = machine;
    segment[0] = 0x25;
    assert_eq!(Effect::decode(&segment).command, [0; 4]);
}

#[test]
fn range_effects_and_explicit_off_release_cleanly() {
    let t = Instant::now();
    let mut f = Feedback::from_env(|_| None);
    let mut gallop = PULSE;
    gallop[0] = 0x23;
    f.accept(&trigger_frame(12, Some(PULSE), Some(gallop)), t);
    let mut outputs = Vec::new();
    for (i, pos) in [0, 100, 255, 120, 0].into_iter().enumerate() {
        let v = f.levels(
            [0; 4],
            true,
            [pos; 2],
            t + Duration::from_millis(4 * i as u64),
        );
        outputs.push([v[4], v[5]]);
    }
    let off = [5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    f.accept(
        &trigger_frame(12, Some(off), Some(off)),
        t + Duration::from_millis(20),
    );
    let failure = f.stats(t + Duration::from_millis(20))[0].failure;
    println!("PROBE ranged={outputs:?} off_failure={failure}");
    assert_eq!(outputs, [[0; 2], [255; 2], [0; 2], [255; 2], [0; 2]]);
    assert_eq!(failure, 0);
}
#[test]
fn normal_fire_after_long_press_recovers_after_valid_release() {
    let t = Instant::now();
    let mut f = Feedback::from_env(|_| None);
    let mut hits = 0;
    let mut total = 0;
    for ms in (0..4000).step_by(4) {
        let when = t + Duration::from_millis(ms);
        let firing = ms < 620 || (ms >= 800 && ms % 100 < 40);
        let cmd = if firing { PULSE } else { [0; 11] };
        f.accept(&trigger_frame(8, Some(cmd), None), when);
        let v = f.levels([0; 4], true, [128; 2], when);
        if ms >= 1200 && ms % 100 == 0 && v[4] > 0 {
            hits += 1;
        }
        if ms < 1000 && v[4] > 0 {
            total += 4;
        }
    }
    println!("PROBE first_second={total} later_hits={hits}/28");
    assert!(total <= 650);
    assert_eq!(hits, 28);
}

#[test]
fn all_zone_masks_follow_each_enabled_level_and_disable_gaps() {
    let t = Instant::now();
    for mode in [0x21, 0x26] {
        for mask in 1u16..=1023 {
            let mut block = [mode, 0, 0, 0, 0, 0, 0, 0, 0, 30, 0];
            block[1..3].copy_from_slice(&mask.to_le_bytes());
            let packed = (0..10).fold(0u32, |v, i| v | ((i % 8) << (i * 3)));
            block[3..7].copy_from_slice(&packed.to_le_bytes());
            let mut trigger = Trigger::default();
            trigger.update(&block, t, "L", false);
            for zone in (0..10).chain((0..10).rev()) {
                let pos = (zone * 256 + 128) / 10;
                let out = trigger.render(pos as u8, t, "L", false);
                let first = mask.trailing_zeros();
                let target = if mode == 0x21 { zone.max(first) } else { zone };
                if mask & (1 << target) == 0 {
                    assert_eq!(out, [0; 5]);
                } else {
                    assert_eq!(out[0], 255);
                    assert_eq!(
                        out[3],
                        (1 + target as u8 % 8) * if mode == 0x21 { 8 } else { 10 }
                    );
                    assert_eq!(out[2], ((first * 192 + 4) / 10) as u8);
                }
            }
        }
    }
}

#[test]
fn deliberate_short_bursts_preserve_both_sides_and_grips() {
    let t = Instant::now();
    for (length, period) in [
        (20, 80),
        (40, 100),
        (60, 100),
        (80, 160),
        (120, 240),
        (300, 600),
    ] {
        let mut f = Feedback::from_env(|_| None);
        for ms in (0..6000).step_by(4) {
            let active = ms % period < length;
            let mut input = trigger_frame(
                13,
                Some(if active { PULSE } else { [0; 11] }),
                Some(SEGMENT),
            );
            input[5] = 60;
            input[6] = 100;
            let now = t + Duration::from_millis(ms);
            f.accept(&input, now);
            let out = f.levels([100; 4], true, [128; 2], now);
            assert_eq!(out[2..4], [100, 60]);
            assert_eq!(
                out[6],
                if active { 2 } else { 0 },
                "length={length} ms={ms}"
            );
            assert_eq!(out[10..14], [3, 38, 32, 96]);
        }
    }
}

#[test]
fn full_range_pulse_waits_for_a_pull_and_quiets_on_release() {
    let t = Instant::now();
    let pulse = [0x26, 255, 3, 0, 0, 0, 0, 0, 0, 40, 0];
    let mut f = Feedback::configured(true, false, false);
    let mut first = 0;
    for ms in (0..3600).step_by(4) {
        let at = t + Duration::from_millis(ms);
        let pos = match ms {
            1400..=2199 => 1,
            3400..=3499 => 255,
            _ => 0,
        };
        f.accept(&trigger_frame(12, Some(pulse), Some(SEGMENT)), at);
        let v = f.levels([0; 4], true, [pos, 0], at);
        assert_eq!(v[10], 3);
        if pos == 0 {
            assert_eq!(v[6..10], [0; 4]);
        } else if pos == 1 && v[4] > 0 {
            first += 4;
        } else if pos == 255 {
            assert_eq!(v[6], 2);
        }
    }
    assert_eq!(first, 604);
    let at = t + Duration::from_millis(4000);
    assert_eq!(
        f.levels([0; 4], true, [200; 2], at)[4],
        0,
        "expired at rest"
    );
}

#[test]
fn frequency_updates_keep_hysteresis_at_the_active_zone_boundary() {
    let t = Instant::now();
    let mut f = Feedback::configured(true, false, false);
    for (i, (pos, expected)) in [(40, 0), (53, 0), (56, 255), (50, 255), (48, 0), (53, 0)]
        .into_iter()
        .enumerate()
    {
        let at = t + Duration::from_millis(4 * i as u64);
        let mut block = PULSE;
        block[4] = 20 + i as u8;
        f.accept(&trigger_frame(8, Some(block), None), at);
        assert_eq!(f.levels([0; 4], true, [pos, 0], at)[4], expected);
    }
}

#[test]
fn delayed_tick_at_budget_boundary_is_reserved_before_publication() {
    let t = Instant::now();
    let pulse = trigger_frame(8, Some(PULSE), None);
    let off = trigger_frame(8, Some([0; 11]), None);
    // Move the stall across the entire budget boundary, with a short gap
    // that defeats the continuous-only limiter.
    for late in (600..=680u64).step_by(4) {
        for gap in [4, 8, 20, 44, 48] {
            let mut f = Feedback::configured(true, false, false);
            exchange_round(&mut f, false, &[], t);
            let mut total = 0;
            let mut ms = 0;
            while ms < 1000 {
                let block = if (300..320).contains(&ms) {
                    &off
                } else {
                    &pulse
                };
                let out = exchange_round(&mut f, true, &[block], t + Duration::from_millis(ms));
                let dt = if ms == late { gap } else { 4 };
                if out[4] != 0 {
                    total += dt;
                }
                ms += dt;
            }
            assert!(
                (600..=650).contains(&total),
                "late={late} gap={gap} total={total}"
            );
        }
    }
}

#[test]
fn out_03_r4_p1_legacy_start_and_forced_pulse_guard() {
    let t = Instant::now();
    // Legacy pulse without zones: pos must be > 0 and >= start (0-255 scale).
    let legacy = [6, 35, 63, 64, 0, 0, 0, 0, 0, 0, 0];
    let frame = trigger_frame(0x08, Some(legacy), None);
    for (pos, active) in [(0, 0), (1, 0), (63, 0), (64, 255), (255, 255)] {
        let mut state = Feedback::configured(false, false, false);
        state.configure_bridge(Policy::R4, true);
        assert!(state.accept(&frame, t));
        let out = state.levels([0; 4], true, [pos, 0], t);
        assert_eq!(out[4], active, "pos {pos}");
    }
    // Zoned pulses keep their own sampling and expiry; the legacy start rule
    // must not reinterpret the already sampled force.
    let zoned = trigger_frame(0x08, Some(PULSE), None);
    let mut state = Feedback::configured(false, false, false);
    state.configure_bridge(Policy::R4, true);
    assert!(state.accept(&zoned, t));
    assert_eq!(state.levels([0; 4], true, [0, 0], t)[4], 0);
    assert_ne!(state.levels([0; 4], true, [128, 0], t)[4], 0);
    assert_eq!(
        state.levels([0; 4], true, [128, 0], t + Duration::from_millis(349))[4],
        255
    );
    assert_eq!(
        state.levels([0; 4], true, [128, 0], t + Duration::from_millis(350))[4],
        0
    );
    // R4 P1 forces the producer pulse guard on even with the env opt-out.
    let mut state = Feedback::configured(false, false, false);
    state.configure_bridge(Policy::R4, true);
    let pulse = trigger_frame(0x08, Some(PULSE), None);
    let mut active = 0u64;
    for ms in (0..1000u64).step_by(4) {
        let now = t + Duration::from_millis(ms);
        assert!(state.accept(&pulse, now));
        if state.levels([0; 4], true, [128; 2], now)[4] != 0 {
            active += 4;
        }
    }
    assert!((600..=650).contains(&active), "active {active}");
    // When P1 is not open, the env opt-out keeps its old behavior.
    let mut off = Feedback::configured(false, false, false);
    off.configure_bridge(Policy::R4, false);
    let mut active = 0u64;
    for ms in (0..1000u64).step_by(4) {
        let now = t + Duration::from_millis(ms);
        assert!(off.accept(&pulse, now));
        if off.levels([0; 4], true, [128; 2], now)[4] != 0 {
            active += 4;
        }
    }
    assert!(active > 900, "active {active}");
}

#[test]
fn legacy_dynamic_mode6_on_force_and_rumble_policies_never_runs_before_press() {
    let t = Instant::now();
    let legacy = [6, 35, 63, 64, 0, 0, 0, 0, 0, 0, 0];
    let frame = trigger_frame(0x0c, Some(legacy), Some(legacy));
    for policy in [Policy::S6, Policy::F4, Policy::R4] {
        let mut state = Feedback::configured(false, false, false);
        state.configure_bridge(policy, true);
        assert!(state.accept(&frame, t));
        assert_eq!(state.levels([0; 4], true, [0, 63], t)[4..14], [0; 10]);
        let left = state.levels([0; 4], true, [64, 0], t);
        assert_eq!(left[4], 255);
        assert_eq!(left[5], 0);
        let right = state.levels([0; 4], true, [0, 128], t + Duration::from_millis(4));
        assert_eq!(right[4], 0);
        assert_eq!(right[5], 255);
        assert_eq!(
            state.levels([0; 4], true, [0, 0], t + Duration::from_millis(8))[4..14],
            [0; 10]
        );
    }
}

#[test]
fn native_priority_retains_fresh_zero_and_inserts_source_boundary_without_touching_triggers() {
    let t = Instant::now();
    let mut f = Feedback::default();
    f.set_native_priority(true);
    f.rumble = Sample::new([30000, 42000], t);
    f.energy = Sample::new([20000, 30000], t);
    f.wave = Sample::new([0, 10000], t);
    assert_eq!(
        f.prioritized_vibration(t),
        ([0; 2], [0; 2]),
        "source barrier"
    );
    assert_eq!(
        f.prioritized_vibration(t).0,
        [0, 10000],
        "fresh rear zero is not HID fallback"
    );
    f.wave = Sample::default();
    assert_eq!(f.prioritized_vibration(t).0, [0; 2], "energy boundary");
    assert_eq!(f.prioritized_vibration(t).0, [20000, 30000]);
    f.energy = Sample::default();
    assert_eq!(f.prioritized_vibration(t).0, [0; 2], "HID boundary");
    assert_eq!(f.prioritized_vibration(t).0, [30000, 42000]);
    f.set_native_priority(false);
    assert_eq!(
        f.prioritized_vibration(t).0,
        [0; 2],
        "compatibility-mode boundary"
    );
    assert_eq!(f.prioritized_vibration(t).0, [30000, 42000]);
}
