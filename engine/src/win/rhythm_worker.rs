// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{
    Result,
    audio::{Capture, Com, ProcessTarget},
    ipc::Session,
    native::NativeMotors,
    perf::Timing,
    xinput::Motors,
};
use crate::{adaptive::AdaptiveDsp, protocol::Settings, rhythm::RhythmDsp};
use std::time::{Duration, Instant};

enum OutputDsp {
    Rhythm(Box<RhythmDsp>),
    Adaptive(Box<AdaptiveDsp>),
}

impl OutputDsp {
    fn new(rate: u32, adaptive: bool) -> Self {
        if adaptive {
            Self::Adaptive(Box::new(AdaptiveDsp::new(rate)))
        } else {
            Self::Rhythm(Box::new(RhythmDsp::new(rate)))
        }
    }

    fn configure(&mut self, settings: &Settings) {
        if let Self::Rhythm(dsp) = self {
            dsp.focus_effects = settings.focus_effects;
            dsp.tuning = settings.channels;
            dsp.enabled = settings.enabled;
        } else if let Self::Adaptive(dsp) = self {
            dsp.focus_effects = settings.focus_effects;
            dsp.shoulder_echo = settings.shoulder_echo;
            dsp.mix = settings.mix;
            dsp.configure_rack(settings.rack);
            let gains = settings.mix.gains();
            let audible = |i: usize| {
                let channel = settings.channels[i];
                settings.enabled[i] && channel.gain > 0. && channel.sensitivity > channel.threshold
            };
            dsp.active = std::array::from_fn(|side| {
                [
                    audible(side) && gains[0] > 0.,
                    audible(side + 2) && gains[1] > 0.,
                    audible(side + 4) && settings.trigger[side][1] > 0 && gains[2] > 0.,
                    audible(side + 4) && settings.resistance[side] > 0 && gains[3] > 0.,
                ]
            });
        }
    }

    fn push(&mut self, frame: [f32; 2], gain: f32) {
        match self {
            Self::Rhythm(dsp) => dsp.push(frame, gain),
            Self::Adaptive(dsp) => dsp.push(frame, gain),
        }
    }

    fn output(&self, settings: &Settings) -> [u8; 6] {
        match self {
            Self::Rhythm(dsp) => dsp.output(),
            Self::Adaptive(dsp) => {
                let levels = dsp.output([settings.enabled[0], settings.enabled[1]]);
                map_levels(settings, levels)
            }
        }
    }

    fn resistance(&self) -> [f32; 2] {
        match self {
            Self::Adaptive(dsp) => dsp.resistance(),
            Self::Rhythm(_) => [0.; 2],
        }
    }

    fn level(&self) -> u8 {
        match self {
            Self::Rhythm(dsp) => dsp.level(),
            Self::Adaptive(dsp) => dsp.level(),
        }
    }
}

pub(super) struct Pipeline {
    dsp: OutputDsp,
    rhythm_layer: Option<OutputDsp>,
    front: Option<Box<crate::sound::Sound>>,
    live: bool,
    rate: u32,
    adaptive: bool,
}
impl Pipeline {
    pub(super) fn new(rate: u32, adaptive: bool, live: bool) -> Self {
        Self {
            dsp: OutputDsp::new(rate, adaptive),
            rhythm_layer: None,
            front: None,
            live,
            rate,
            adaptive,
        }
    }
    fn switch_mode(&mut self, adaptive: bool) {
        if self.adaptive != adaptive {
            self.dsp = OutputDsp::new(self.rate, adaptive);
            self.rhythm_layer = None;
            self.adaptive = adaptive;
        }
    }

    pub(super) fn configure(&mut self, s: &Settings) {
        let options =
            (s.sound.voice != 0 || s.sound.harmonic || s.sound.auto_gain).then_some(s.sound);
        let reset = options != self.front.as_ref().map(|f| f.options);
        if reset {
            self.front =
                options.map(|o| Box::new(crate::sound::Sound::new(self.rate, o, self.live)));
        }
        // Keep capture and conditioning shared. Both envelopes stay warm while
        // the blend slider moves, including at the two endpoints.
        let blend = s.adaptive_share.is_some();
        let adaptive = self.adaptive || blend;
        if reset || matches!(self.dsp, OutputDsp::Adaptive(_)) != adaptive {
            self.dsp = OutputDsp::new(self.rate, adaptive);
        }
        if reset || self.rhythm_layer.is_some() != blend {
            self.rhythm_layer = blend.then(|| OutputDsp::new(self.rate, false));
        }
        self.dsp.configure(s);
        if let Some(layer) = &mut self.rhythm_layer {
            layer.configure(s);
        }
    }
    pub(super) fn push(&mut self, frame: [f32; 2], gain: f32) {
        if let Some(f) = &mut self.front {
            f.push(frame, |x, muted| {
                if let OutputDsp::Adaptive(d) = &mut self.dsp {
                    d.set_suppression(muted);
                }
                self.dsp.push(x, gain);
                if let Some(layer) = &mut self.rhythm_layer {
                    layer.push(x, gain);
                }
            });
            if let OutputDsp::Adaptive(d) = &mut self.dsp {
                d.sub_support = f.status.sub_support.map(|v| (v * gain).clamp(0., 1.));
            }
        } else {
            self.dsp.push(frame, gain);
            if let Some(layer) = &mut self.rhythm_layer {
                layer.push(frame, gain);
            }
        }
    }
    fn analysis(&self) -> crate::sound::Analysis {
        self.front.as_ref().map(|f| f.status).unwrap_or_default()
    }
    pub(super) fn output(&self, s: &Settings) -> [u8; 6] {
        self.render(s, |_| {})
    }
    fn render(&self, s: &Settings, guard: impl FnOnce(&mut [u8; 6])) -> [u8; 6] {
        let primary = self.dsp.output(s);
        if let (Some(layer), Some(share)) = (&self.rhythm_layer, s.adaptive_share) {
            let mut rhythm = layer.output(s);
            guard(&mut rhythm);
            let weight = u32::from(share);
            std::array::from_fn(|i| {
                ((u32::from(rhythm[i]) * (100 - weight) + u32::from(primary[i]) * weight + 50)
                    / 100) as u8
            })
        } else {
            primary
        }
    }
    fn level(&self) -> u8 {
        self.dsp.level()
    }
    fn resistance(&self) -> [f32; 2] {
        self.dsp.resistance()
    }
    fn reset_gap(&mut self) {
        if let Some(front) = &mut self.front {
            front.reset_gap();
        }
        self.dsp = OutputDsp::new(self.rate, self.adaptive || self.rhythm_layer.is_some());
        if self.rhythm_layer.is_some() {
            self.rhythm_layer = Some(OutputDsp::new(self.rate, false));
        }
    }

    fn advance_silence(&mut self, elapsed: Duration, gain: f32) {
        // A paused endpoint can stop delivering buffers mid-pulse. Advance the
        // envelope on audio time, bounding work after a long scheduler stall.
        let elapsed = elapsed.min(Duration::from_millis(10));
        let frames = (elapsed.as_secs_f64() * f64::from(self.rate)).round() as u32;
        for _ in 0..frames {
            self.push([0.0; 2], gain);
        }
    }
}

// KP70C controller amplitude curves. Keep the user's gain as a hard ceiling.
fn map_levels(settings: &Settings, levels: [f32; 6]) -> [u8; 6] {
    std::array::from_fn(|index| {
        if settings.enabled[index] {
            let tuning = settings.channels[index];
            let level = above_threshold(levels[index], tuning);
            let shaped = if matches!(index, 2 | 3) {
                grip_response(level, settings.grip_curve)
            } else {
                level
            };
            (shaped * tuning.gain * 255.0).round().clamp(0.0, 255.0) as u8
        } else {
            0
        }
    })
}

fn grip_response(level: f32, curve: u8) -> f32 {
    let points = match curve {
        1 => [
            (2., 30.),
            (60., 120.),
            (120., 160.),
            (190., 225.),
            (255., 255.),
        ],
        2 => [
            (30., 10.),
            (60., 30.),
            (120., 80.),
            (190., 190.),
            (255., 220.),
        ],
        _ => return level,
    };
    let x = level * 255.;
    let (mut a, mut b) = (0., 0.);
    for (end, value) in points {
        if x <= end {
            return (b + (x - a) * (value - b) / (end - a)) / 255.;
        }
        (a, b) = (end, value);
    }
    b / 255.
}

fn above_threshold(input: f32, tuning: crate::protocol::GripChannel) -> f32 {
    let level = (input * tuning.sensitivity).clamp(0., 1.);
    if level <= tuning.threshold {
        0.
    } else {
        (level - tuning.threshold) / (1. - tuning.threshold)
    }
}

struct TriggerEffects {
    parameters: [[u8; 3]; 2],
    damping: [bool; 2],
}

impl TriggerEffects {
    fn route(settings: &Settings, output: &mut [u8; 6], bass: [f32; 2]) -> Self {
        let mut effects = Self {
            parameters: settings.trigger,
            damping: [false; 2],
        };
        for (side, &energy) in bass.iter().enumerate() {
            let index = 4 + side;
            if !settings.enabled[index] {
                output[index] = 0;
                continue;
            }
            // A short impact wins over resistance on the same side. The two
            // profiles have separate force ceilings; zero recoil is allowed.
            let kick = settings.trigger[side][1];
            let damping = settings.resistance[side].min(36);
            let tuning = settings.channels[index];
            let weight = f32::from(settings.adaptive_share.unwrap_or(100)) / 100.;
            let pressure = (above_threshold(energy, tuning) * tuning.gain * weight * 255.)
                .round()
                .clamp(0., 255.) as u8;
            // A sub-step DSP tail would otherwise be promoted to a permanent
            // one-unit vibration by the hardware encoder, masking real resistance.
            let tiny_tail = u16::from(output[index]) * u16::from(kick) < 255;
            if output[index] > 0 && kick > 0 && !(tiny_tail && pressure > 0 && damping > 0) {
                effects.parameters[side][2] = settings
                    .mix
                    .frequency(settings.trigger[side][2], output[index]);
                continue;
            }
            output[index] = 0;
            if settings.resistance[side] > 0 {
                output[index] = pressure;
                effects.damping[side] = output[index] > 0;
                effects.parameters[side][1] = settings.resistance[side].min(36);
            }
        }
        effects
    }

    fn mode(&self, output: &[u8; 6], side: usize) -> u8 {
        if output[4 + side] == 0 {
            0
        } else if self.damping[side] {
            1
        } else {
            2
        }
    }
}

// A rhythm trigger represents one short accent. Limit its wall time even
// when audio frames keep retriggering or WASAPI stalls between packets.
#[derive(Default)]
struct RhythmTrigger {
    held: bool,
    started: Option<Instant>,
    quiet_until: Option<Instant>,
}

impl RhythmTrigger {
    fn gate(&mut self, level: &mut u8, position: Option<u8>, now: Instant) {
        let down = position.is_some_and(|v| v > if self.held { 15 } else { 25 });
        if self.held && !down {
            self.quiet_until = Some(now + Duration::from_millis(120));
        } else if !self.held && down {
            self.quiet_until = None;
        }
        self.held = down;
        if *level == 0 || self.quiet_until.is_some_and(|t| now < t) {
            self.started = None;
            *level = 0;
        } else if now.duration_since(*self.started.get_or_insert(now)) >= Duration::from_millis(78)
        {
            *level = 0;
            self.started = None;
            self.quiet_until = Some(now + Duration::from_millis(32));
        }
    }
}

fn needs_buttons(settings: &Settings) -> bool {
    (0..6).any(|i| {
        settings.enabled[i]
            && settings.press_only[i]
            && (i < 4 || settings.trigger[i - 4][1] > 0 || settings.resistance[i - 4] > 0)
    })
}

fn gate_buttons(settings: &Settings, output: &mut [u8; 6], buttons: Option<(u16, [u8; 2])>) -> u8 {
    let mut blocked = 0;
    for (i, level) in output.iter_mut().enumerate() {
        if settings.press_only[i] {
            let pressed = buttons.is_some_and(|(bits, triggers)| match i {
                0 => bits & 0x100 != 0,
                1 => bits & 0x200 != 0,
                4 => triggers[0] > 25,
                5 => triggers[1] > 25,
                _ => true,
            });
            if !pressed {
                blocked |= 1 << i;
                *level = 0;
            }
        }
    }
    blocked
}

// Device-free replay. A settings snapshot followed by interleaved f32le stereo at
// 48 kHz. Return the raw six commands every 2.5 ms, including the final partial block.
pub fn replay(mode: &str) -> Result<()> {
    use std::io::{Read, Write};
    let live = mode.ends_with("-live");
    let mode = mode.strip_suffix("-live").unwrap_or(mode);
    let adaptive = match mode {
        "adaptive" => true,
        "rhythm" => false,
        _ => return Err("Unknown replay mode".into()),
    };
    let mut input = std::io::stdin().lock();
    let mut snapshot = [0; crate::protocol::SETTINGS_SIZE];
    input.read_exact(&mut snapshot)?;
    let settings = Settings::decode(&snapshot);
    let mut pcm = Vec::new();
    const LIMIT: usize = 48000 * 8 * 60;
    input.take(LIMIT as u64 + 1).read_to_end(&mut pcm)?;
    if pcm.is_empty() || pcm.len() > LIMIT || !pcm.len().is_multiple_of(8) {
        return Err("Invalid stereo PCM length".into());
    }
    let mut dsp = Pipeline::new(48000, adaptive, live);
    dsp.configure(&settings);
    let mut stream = std::io::BufWriter::new(std::io::stdout().lock());
    let gain = settings.playback_gain(settings.playback_generation, true);
    writeln!(
        stream,
        "ms,lb,rb,left,right,lt,rt,speech,protect,mute,lowL,lowR,highL,highR,gainDb,attackL,attackR,tentative,echo,blocked,ltMode,rtMode,unavailable"
    )?;
    let begin = Instant::now();
    for (i, block) in pcm.chunks(8 * 120).enumerate() {
        if live && i % 4 == 0 {
            std::thread::sleep(
                Duration::from_millis(i as u64 / 4 * 10).saturating_sub(begin.elapsed()),
            );
        }
        for frame in block.as_chunks::<8>().0 {
            dsp.push(
                [0, 4].map(|j| f32::from_le_bytes(frame[j..j + 4].try_into().unwrap())),
                gain,
            );
        }
        for _ in block.len() / 8..120 {
            dsp.push([0.; 2], gain);
        }
        let mut out = dsp.output(&settings);
        let effects = TriggerEffects::route(&settings, &mut out, dsp.resistance());
        let blocked = gate_buttons(&settings, &mut out, Some((0x300, [255; 2])));
        let echo = match &dsp.dsp {
            OutputDsp::Adaptive(d) => d.echo_mask(),
            _ => 0,
        };
        let [a, b, c, d, e, f] = out;
        let z = dsp.analysis();
        writeln!(
            stream,
            "{},{a},{b},{c},{d},{e},{f},{},{},{},{},{},{},{},{},{},{},{},{echo},{blocked},{},{},{}",
            (i + 1) as f64 * 2.5,
            z.probability,
            z.protected,
            z.muted,
            z.low[0],
            z.low[1],
            z.high[0],
            z.high[1],
            z.gain_db,
            z.attack[0],
            z.attack[1],
            z.tentative,
            effects.mode(&out, 0),
            effects.mode(&out, 1),
            u8::from(z.unavailable)
        )?;
    }
    stream.flush()?;
    if live
        && let Some(front) = &dsp.front
        && let Some(stats) = front.debug_stats()
    {
        eprintln!("{stats}");
    }
    Ok(())
}

// Deterministic 2.2 s at 48 kHz. Maximum command per 10 ms bin, before HID force scaling.
// Never open capture, a gamepad, or a session. Press gates assume a held button.
fn preview_frames(signal: &str, settings: &Settings) -> Result<Vec<[u8; 6]>> {
    let mut dsp = Pipeline::new(48000, true, false);
    dsp.configure(settings);
    let mut frames = Vec::with_capacity(220);
    for bin in 0..220 {
        let mut peak = [0u8; 6];
        for block in 0..4 {
            for sample in 0..120 {
                let t = (bin * 480 + block * 120 + sample) as f32 / 48000.;
                let tone = |hz: f32| (std::f32::consts::TAU * hz * t).sin();
                let mut stereo = [0.; 2];
                for (side, level) in stereo.iter_mut().enumerate() {
                    let dt = t - 0.2 - 0.85 * side as f32;
                    *level = match signal {
                        "impact" if (0.0..0.02).contains(&dt) => 0.5 * tone(400.),
                        "bass" if (0.0..0.7).contains(&dt) => 0.4 * tone(80.),
                        "background" => {
                            0.02 * tone(100.)
                                + if (0.0..0.01).contains(&(t - 0.3 - 0.02 * side as f32)) {
                                    0.5 * tone(400.)
                                } else {
                                    0.
                                }
                        }
                        "burst" if (0.0..0.65).contains(&dt) && dt % 0.1 < 0.015 => {
                            0.45 * tone(600.)
                        }
                        "ramp" if (0.0..0.75).contains(&dt) => (0.08 + dt * 0.8) * tone(60.),
                        "release" if (0.2..1.0).contains(&t) => 0.6 * tone(80.),
                        "impact" | "bass" | "burst" | "ramp" | "release" => 0.,
                        _ => return Err("Unknown preview signal".into()),
                    };
                }
                dsp.push(stereo, 1.);
            }
            let mut out = dsp.output(settings);
            TriggerEffects::route(settings, &mut out, dsp.resistance());
            gate_buttons(settings, &mut out, Some((0x300, [255; 2])));
            for (p, x) in peak.iter_mut().zip(out) {
                *p = (*p).max(((u32::from(x) * 100 + 127) / 255) as u8);
            }
        }
        frames.push(peak);
    }
    Ok(frames)
}

pub fn preview(signal: &str) -> Result<()> {
    use std::io::Read;
    let mut bytes = [0u8; crate::protocol::SETTINGS_SIZE];
    std::io::stdin().read_exact(&mut bytes)?;
    let frames = preview_frames(signal, &Settings::decode(&bytes))?;
    println!("{frames:?}");
    Ok(())
}

// Per-write accumulation, independent of the 30 ms status and 100 ms Web clocks.
// Counts track transitions from zero; a held effect must not retrigger at each report.
#[derive(Default)]
struct Diagnostics {
    peaks: [u8; 6],
    rises: [u32; 6],
    active: [bool; 6],
    reasons: [u8; 6],
}

impl Diagnostics {
    fn observe(
        &mut self,
        settings: &Settings,
        output: [u8; 6],
        effects: &TriggerEffects,
        blocked: u8,
        bound: bool,
    ) {
        for (i, level) in output.into_iter().enumerate() {
            let active = level > 0;
            if active && !self.active[i] {
                self.rises[i] = self.rises[i].saturating_add(1);
            }
            self.active[i] = active;
            if level < self.peaks[i] {
                continue;
            }
            self.peaks[i] = level;
            self.reasons[i] = if !settings.enabled[i]
                || settings.channels[i].gain == 0.
                || (i >= 4 && settings.trigger[i - 4][1] == 0 && settings.resistance[i - 4] == 0)
            {
                1
            } else if blocked & (1 << i) != 0 {
                if bound { 2 } else { 3 }
            } else if !active {
                0
            } else if i >= 4 {
                if effects.damping[i - 4] { 5 } else { 6 }
            } else {
                4
            };
        }
    }

    fn emit(&mut self) {
        let [a, b, c, d, e, f] = self.peaks.map(|x| (u32::from(x) * 100 + 127) / 255);
        let [g, h, i, j, k, l] = self.rises;
        let [m, n, o, p, q, r] = self.reasons;
        telemetry!("D6 {a} {b} {c} {d} {e} {f} {g} {h} {i} {j} {k} {l} {m} {n} {o} {p} {q} {r}");
        self.peaks = [0; 6];
    }
}

fn report_levels(bound: bool, level: u8, output: [u8; 6], effects: &TriggerEffects) {
    let values = output.map(|x| (u32::from(x) * 100 + 127) / 255);
    telemetry!(
        "STUDIO {} {} {} {} {} {} {} {} {} {}",
        u8::from(bound),
        level,
        values[0],
        values[1],
        values[2],
        values[3],
        values[4],
        values[5],
        effects.mode(&output, 0),
        effects.mode(&output, 1)
    );
}

pub fn run_forza(name: &str, parent: u32, product: u16, path: &str) -> Result<()> {
    run_forza_source(
        name,
        parent,
        product,
        path,
        super::forza_telemetry::Format::Horizon5Dash324,
        5300,
        0,
    )
}
pub(super) fn run_forza_source(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    format: super::forza_telemetry::Format,
    port: u16,
    sender: u16,
) -> Result<()> {
    let mut session = Session::open(name, parent)?;
    let Some(initial) = session.startup_settings()? else {
        return Ok(());
    };
    let socket = std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .map_err(|_| "FORZA_PORT_BUSY")?;
    socket.set_nonblocking(true)?;
    let mut buf = vec![0; 65536];
    let mut race = super::forza::Race::new(format, sender);
    race.clear(&socket, &mut buf, Instant::now())?;
    let mut motors = NativeMotors::open(path, product)?;
    motors.route_audio(initial.enabled)?;
    let input = Motors::open(product).ok();
    let mut diagnostics = Diagnostics::default();
    let mut report = Instant::now();
    let mut rate = report;
    let mut active = false;
    let mut previous = None;
    crate::win::report::control("READY".into())?;
    while !session.wait_for_stop(5)? {
        let now = Instant::now();
        let settings = session.settings(0)?;
        if previous != Some(settings) {
            if previous.is_some() {
                race.clear(&socket, &mut buf, now)?;
                motors.silence()?;
            }
            motors.route_audio(settings.enabled)?;
            motors.discard_pending();
            previous = Some(settings);
        }
        let mut levels = race.poll(&socket, &mut buf, now)?;
        if race.active() != active {
            active = race.active();
            diagnostics = Diagnostics::default();
            if !active {
                motors.discard_pending();
                motors.silence()?;
            }
            super::report::control(format!("FORZA {}", u8::from(active)))?;
        }
        let mix = settings.mix;
        for i in [0, 2] {
            let gain = mix.gains()[i / 2];
            let pair = mix.stereo([levels[i] * gain, levels[i + 1] * gain]);
            levels[i..i + 2].copy_from_slice(&pair);
        }
        // Pedal signals have fixed roles. Never pan brake into throttle.
        levels[4] *= mix.gains()[2];
        levels[5] *= mix.gains()[2];
        let mut output = map_levels(&settings, levels);
        let effects = TriggerEffects::route(&settings, &mut output, [0.; 2]);
        let needs = needs_buttons(&settings);
        let buttons = if needs {
            input.as_ref().and_then(Motors::read_buttons)
        } else {
            None
        };
        let blocked = gate_buttons(&settings, &mut output, buttons);
        if session.wait_for_stop(0)? {
            break;
        }
        if active && !race.fresh_at(Instant::now()) {
            motors.silence()?;
            motors.poll_releases()?;
            race.expire();
            active = false;
            let (phase, accepted, rejected) = race.status();
            super::report::control("FORZA 0".into())?;
            super::report::control(format!("FORZA_STATUS {phase} {accepted} {rejected}"))?;
            continue;
        }
        if active {
            diagnostics.observe(
                &settings,
                output,
                &effects,
                blocked,
                !needs || buttons.is_some(),
            );
            motors.drive(output, effects.parameters, effects.damping)?;
        } else {
            motors.poll_releases()?;
        }
        if now.duration_since(report) >= Duration::from_millis(30) {
            let (phase, accepted, rejected) = race.status();
            telemetry!("FORZA_STATUS {phase} {accepted} {rejected}");
            if let Some([speed, gear, throttle, brake]) = race.dashboard() {
                telemetry!("FH5 {speed} {gear} {throttle} {brake}");
                diagnostics.emit();
            }
            report_levels(
                !needs || buttons.is_some(),
                crate::dsp::percent(levels.into_iter().fold(0., f32::max)),
                output,
                &effects,
            );
            report = now;
        }
        if now.duration_since(rate) >= Duration::from_secs(1) {
            telemetry!(
                "OUTPUT_RATE {:.1}",
                motors.take_writes() as f64 / now.duration_since(rate).as_secs_f64()
            );
            rate = now;
        }
    }
    motors.finish()
}

#[derive(Clone, Copy, Debug)]
pub(super) enum NativePcm<'a> {
    System,
    Endpoint(&'a str),
    Process(&'a str),
    Rear(&'a str, u32),
    Ring(&'a str, u32, u64),
}
impl NativePcm<'_> {
    fn external(self) -> bool {
        matches!(self, Self::Rear(..) | Self::Ring(..))
    }
    fn budget(self) -> Duration {
        Duration::from_millis(if matches!(self, Self::Ring(..)) {
            110
        } else {
            100
        })
    }
}
fn still_fresh(at: Option<Instant>, now: Instant, budget: Duration) -> bool {
    at.and_then(|at| now.checked_duration_since(at))
        .is_some_and(|age| age < budget)
}

pub fn run(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    dry_run: bool,
    source: Option<&str>,
    mix: Option<super::bridge::AudioMix>,
) -> Result<()> {
    run_source(
        name,
        parent,
        product,
        path,
        dry_run,
        source.map_or(NativePcm::System, NativePcm::Process),
        mix,
    )
}
pub(super) fn run_source(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    dry_run: bool,
    source: NativePcm<'_>,
    mix: Option<super::bridge::AudioMix>,
) -> Result<()> {
    let mut session = Session::open(name, parent)?;
    // Seed the snapshot before AUDIO_ENDPOINT can cause a concurrent write.
    // Stop or parent exit during the startup wait ends the worker without opening devices.
    let Some(initial) = session.startup_settings()? else {
        return Ok(());
    };
    let adapter_only = initial.sound.adapter;
    if !adapter_source_allowed(adapter_only, source) {
        return Err("AUDIO_SOURCE_CHANGED".into());
    }
    let _com = if adapter_only || matches!(source, NativePcm::Ring(..)) {
        None
    } else {
        Some(Com::initialize()?)
    };
    let target = match source {
        NativePcm::Process(id) => Some(ProcessTarget::open(id)?),
        _ => None,
    };
    let mut ring = match source {
        NativePcm::Ring(name, pid, birth) => Some(
            super::apex_ring::ApexRing::open(name, pid, birth).map_err(|_| "NATIVE_PCM_RING")?,
        ),
        _ => None,
    };
    if let NativePcm::Rear(id, mask) = source {
        Capture::validate_rear(id, mask).map_err(|_| "NATIVE_PCM_REAR")?;
    }
    if let NativePcm::Endpoint(id) = source {
        if !super::audio::valid_endpoint_id(id) {
            return Err("NATIVE_PCM_ENDPOINT".into());
        }
        Capture::validate_endpoint(id).map_err(|_| "NATIVE_PCM_ENDPOINT")?;
    }
    if let Some(ring) = &mut ring {
        ring.barrier().map_err(|_| "NATIVE_PCM_RING")?;
    }
    if session.wait_for_stop(0)? {
        return Ok(());
    }
    // The bridge already samples the selected physical controller once
    // per report. Reuse that sample for press gating in combined mode.
    let input = if mix.is_some() {
        None
    } else {
        Motors::open(product).ok()
    };
    let mut motors = if dry_run || mix.is_some() {
        None
    } else {
        let mut motors = NativeMotors::open(path, product)?;
        motors.route_audio(initial.enabled)?;
        Some(motors)
    };
    let mut generation = 0_i32;
    let mut reconnect_until = None;
    while !session.wait_for_stop(0)? {
        let retry_until =
            if generation == 0 && matches!(source, NativePcm::System | NativePcm::Endpoint(..)) {
                Some(Instant::now() + super::RECONNECT_LIMIT)
            } else {
                reconnect_until
            };
        let capture = capture_for_scope(adapter_only || ring.is_some(), || match source {
            NativePcm::Rear(id, mask) => Ok(Some(
                Capture::start_rear(id, mask).map_err(|_| "NATIVE_PCM_REAR")?,
            )),
            NativePcm::Endpoint(id) => Ok(Some(
                Capture::start_endpoint(id).map_err(|_| "NATIVE_PCM_ENDPOINT")?,
            )),
            _ => super::open_capture(&session, retry_until, target.as_ref(), None),
        })?;
        if !adapter_only && ring.is_none() && capture.is_none() {
            break;
        }
        generation = generation.saturating_add(1);
        let (endpoint_id, endpoint_name, capture_rate, ready_event) = match capture.as_ref() {
            Some(capture) => (
                capture.id.clone(),
                capture.name.clone(),
                capture.rate(),
                capture.ready_event.is_some(),
            ),
            None if ring.is_some() => (
                ring.as_ref().unwrap().mapping_id(),
                "ApexAudio 授权独立PCM".into(),
                48_000,
                false,
            ),
            None => (
                "bth1-local-udp".to_owned(),
                "本机 BTH1 adapter（未认证发送方身份）".to_owned(),
                48_000,
                false,
            ),
        };
        crate::win::report::control(format!(
            "AUDIO_ENDPOINT {generation}\t{}\t{}",
            super::field(&endpoint_id),
            super::field(&endpoint_name)
        ))?;
        crate::win::report::control("READY".into())?;
        let mut dsp = Pipeline::new(
            capture_rate,
            initial.adaptive_mode.unwrap_or(target.is_some()),
            true,
        );
        let mut adapter = super::adapter::Adapter::default();
        let mut timeline = super::audio::CaptureTimeline::default();
        let mut capture_frames = Vec::new();
        if capture.is_some() {
            timeline.barrier(super::audio::checked_capture_now()?);
        }
        if let Some(ring) = &mut ring {
            ring.barrier().map_err(|_| "NATIVE_PCM_RING")?;
        }
        let mut diagnostics = Diagnostics::default();
        let mut report = Instant::now();
        let stable_at = report + super::RECONNECT_LIMIT;
        if let Some(motors) = &mut motors {
            motors.take_writes();
        }
        let mut rate = report;
        let mut endpoint = report;
        let mut last_audio = None;
        let mut source_active = false;
        let mut previous_settings = None;
        let mut guards = [RhythmTrigger::default(), RhythmTrigger::default()];
        let mut last_dsp_tick = report;
        let mut timing_window = report;
        let mut capture_dsp_timing = Timing::default();
        let mut map_timing = Timing::default();
        crate::win::report::control(format!(
            "AUDIO_WAKE {}",
            if ready_event { "event" } else { "timer" }
        ))?;
        while !session.wait_for_audio_or_stop(
            capture
                .as_ref()
                .and_then(|capture| capture.ready_event.as_ref()),
            5,
        )? {
            let now = Instant::now();
            if now >= stable_at {
                reconnect_until = None;
            }
            if target.as_ref().is_some_and(ProcessTarget::exited) {
                return Err("AUDIO_PROCESS_EXITED".into());
            }
            let mut settings = session.settings(0)?;
            if settings.sound.adapter != adapter_only {
                if let Some(mix) = &mix {
                    mix.clear();
                }
                if let Some(motors) = &mut motors {
                    motors.finish()?;
                }
                return Err("AUDIO_SOURCE_CHANGED".into());
            }
            let bridge_buttons = mix.as_ref().map(|audio| audio.input(&mut settings));
            let adaptive = settings.adaptive_mode.unwrap_or(target.is_some());
            if previous_settings != Some(settings) {
                if previous_settings.is_some() && !adapter_only {
                    if capture.is_some() {
                        timeline.barrier(super::audio::checked_capture_now()?);
                    }
                    if let Some(ring) = &mut ring {
                        ring.barrier().map_err(|_| "NATIVE_PCM_RING")?;
                    }
                    dsp.reset_gap();
                    guards = Default::default();
                    last_audio = None;
                    if let Some(mix) = &mix {
                        mix.clear();
                    }
                    if let Some(motors) = &mut motors {
                        motors.silence()?;
                    }
                }
                if let Some(motors) = &mut motors {
                    motors.route_audio(settings.enabled)?;
                    motors.discard_pending();
                }
                if dsp.adaptive != adaptive {
                    // Change processing in place. Keep the WASAPI stream, gain generation
                    // and controller bound to the same session. Drop old trigger tails.
                    if let Some(motors) = &mut motors {
                        motors.silence()?;
                    }
                    diagnostics = Diagnostics::default();
                    guards = Default::default();
                    dsp.switch_mode(adaptive);
                    if let Some(pcm) = &mut adapter.pcm {
                        pcm.switch_mode(adaptive);
                    }
                }
                previous_settings = Some(settings);
            }
            if last_audio.is_some_and(|last| now.saturating_duration_since(last) >= source.budget())
            {
                dsp.reset_gap();
                // The default endpoint can pause while adapter PCM still drives recoil.
                if adapter.pcm.is_none() {
                    guards = Default::default();
                }
                last_audio = None;
            }
            dsp.configure(&settings);
            let gain = settings.playback_gain(generation, dry_run);
            let previous_source = adapter.source();
            adapter.poll(now, &settings, adaptive, gain);
            if previous_source != adapter.source() {
                diagnostics = Diagnostics::default();
                if let Some(motors) = &mut motors {
                    motors.discard_pending();
                    motors.silence()?;
                }
            }
            let capture_begin = Instant::now();
            let result: Result<(Option<Instant>, bool)> = (|| {
                if let Some(ring) = &mut ring {
                    let block = ring.poll_timed().map_err(|_| "NATIVE_PCM_RING")?;
                    let at = block
                        .oldest_tick
                        .map(|tick| ring.age(tick))
                        .transpose()
                        .map_err(|_| "NATIVE_PCM_RING")?
                        .and_then(|age| Instant::now().checked_sub(age));
                    if !block.discontinuity && still_fresh(at, Instant::now(), source.budget()) {
                        for frame in block.frames {
                            dsp.push(frame, gain);
                        }
                        return Ok((at, false));
                    }
                    return Ok((None, block.discontinuity));
                }
                if let Some(capture) = &capture {
                    let block = capture.drain_checked(
                        matches!(source, NativePcm::Rear(..)),
                        &mut timeline,
                        &mut capture_frames,
                    )?;
                    let qpc = super::audio::checked_capture_now()?;
                    let at = block
                        .oldest_packet_100ns
                        .filter(|&tick| super::audio::checked_source_fresh(tick, qpc))
                        .and_then(|tick| {
                            Instant::now().checked_sub(Duration::from_nanos((qpc - tick) * 100))
                        });
                    if !block.reset
                        && !capture_frames.is_empty()
                        && still_fresh(at, Instant::now(), source.budget())
                    {
                        for &frame in &capture_frames {
                            dsp.push(frame, gain);
                        }
                        return Ok((at, false));
                    }
                    return Ok((None, block.reset));
                }
                Ok((None, false))
            })();
            capture_dsp_timing.add(capture_begin.elapsed());
            match result {
                Ok((_, true)) => {
                    dsp.reset_gap();
                    guards = Default::default();
                    last_audio = None;
                    if let Some(mix) = &mix {
                        mix.clear();
                    }
                    if let Some(motors) = &mut motors {
                        motors.discard_pending();
                        motors.silence()?;
                    }
                }
                Ok((Some(at), false)) => {
                    last_audio = Some(at);
                    last_dsp_tick = Instant::now();
                }
                Ok((None, false))
                    if last_audio.is_some_and(|last| {
                        now.saturating_duration_since(last)
                            >= Duration::from_millis(crate::dsp::RELEASE_MS)
                    }) =>
                {
                    let elapsed = Instant::now().saturating_duration_since(last_dsp_tick);
                    dsp.advance_silence(elapsed, gain);
                    last_dsp_tick += elapsed.min(Duration::from_millis(10));
                }
                Ok((None, false)) => {}
                Err(error) => {
                    crate::win::report::control(format!("AUDIO_CAPTURE_ERROR {error}"))?;
                    if source.external() {
                        return Err(error);
                    }
                    break;
                }
            }
            if target.as_ref().is_some_and(ProcessTarget::exited) {
                if let Some(mix) = &mix {
                    mix.clear();
                }
                if let Some(motors) = &mut motors {
                    motors.finish()?;
                }
                return Err("AUDIO_PROCESS_EXITED".into());
            }
            let map_begin = Instant::now();
            let selected = adapter.pcm.as_ref().unwrap_or(&dsp);
            let needs_buttons = needs_buttons(&settings);
            let rhythm = settings
                .adaptive_share
                .map_or(!adaptive, |share| share < 100)
                && adapter.native.is_none()
                && settings.enabled[4..].contains(&true);
            let buttons = if needs_buttons || rhythm {
                bridge_buttons.or_else(|| input.as_ref().and_then(Motors::read_buttons))
            } else {
                None
            };
            if !rhythm {
                guards = Default::default();
            }
            let mut gate_rhythm = |levels: &mut [u8; 6]| {
                if rhythm {
                    for (side, guard) in guards.iter_mut().enumerate() {
                        guard.gate(
                            &mut levels[4 + side],
                            buttons.map(|(_, axes)| axes[side]),
                            now,
                        );
                    }
                }
            };
            let (mut output, resistance, level, analysis) = if let Some(native) = adapter.native {
                (
                    map_levels(&settings, native),
                    [0.; 2],
                    crate::dsp::percent(native.into_iter().fold(0., f32::max)),
                    Default::default(),
                )
            } else if adapter.pcm.is_some()
                || (!adapter_only && still_fresh(last_audio, Instant::now(), source.budget()))
            {
                (
                    selected.render(&settings, &mut gate_rhythm),
                    selected.resistance(),
                    selected.level(),
                    selected.analysis(),
                )
            } else {
                ([0; 6], [0.; 2], 0, Default::default())
            };
            // Resolve both effect types before press gating, so unbound or
            // released triggers cannot be reactivated by a damping fallback.
            let effects = TriggerEffects::route(&settings, &mut output, resistance);
            let bound = !needs_buttons || buttons.is_some();
            let blocked = gate_buttons(&settings, &mut output, buttons);
            if settings.adaptive_share.is_none() {
                gate_rhythm(&mut output);
            }
            if target.as_ref().is_some_and(ProcessTarget::exited) {
                if let Some(mix) = &mix {
                    mix.clear();
                }
                if let Some(motors) = &mut motors {
                    motors.finish()?;
                }
                return Err("AUDIO_PROCESS_EXITED".into());
            }
            if session.wait_for_stop(0)? {
                break;
            }
            if output.iter().any(|&level| level > 0)
                && ring.as_ref().is_some_and(|r| r.check_identity().is_err())
            {
                return Err("NATIVE_PCM_RING".into());
            }
            let fresh = if adapter_only {
                adapter.fresh(Instant::now())
            } else {
                still_fresh(last_audio, Instant::now(), source.budget())
            };
            if !fresh {
                if source_active {
                    if let Some(mix) = &mix {
                        mix.clear();
                    }
                    if let Some(motors) = &mut motors {
                        motors.discard_pending();
                        motors.silence()?;
                    }
                }
                if last_audio.take().is_some() {
                    dsp.reset_gap();
                    guards = Default::default();
                }
                output = [0; 6];
            }
            source_active = fresh;
            let effects = if !fresh {
                TriggerEffects {
                    parameters: [[0; 3]; 2],
                    damping: [false; 2],
                }
            } else {
                effects
            };
            diagnostics.observe(&settings, output, &effects, blocked, bound);
            map_timing.add(map_begin.elapsed());
            if let Some(motors) = &mut motors {
                if fresh {
                    motors.drive(output, effects.parameters, effects.damping)?;
                } else {
                    motors.poll_releases()?;
                }
            } else if let Some(mix) = &mix {
                mix.publish(output, effects.parameters, effects.damping, now);
            }
            if now.duration_since(rate) >= Duration::from_secs(1) {
                if let Some(motors) = &mut motors {
                    telemetry!(
                        "OUTPUT_RATE {:.1}",
                        motors.take_writes() as f64 / now.duration_since(rate).as_secs_f64()
                    );
                }
                rate = now;
            }
            if now.duration_since(timing_window) >= Duration::from_secs(5) {
                capture_dsp_timing.emit("wasapi_drain_dsp");
                map_timing.emit("map_and_gates");
                if let Some(motors) = &mut motors {
                    motors.emit_timing();
                }
                timing_window = now;
            }
            if now.duration_since(report) >= Duration::from_millis(30) {
                diagnostics.emit();
                let z = analysis;
                telemetry!(
                    "SOUND {} {} {} {} {} {}",
                    z.probability,
                    z.protected,
                    z.muted,
                    z.gain_db,
                    u8::from(z.unavailable),
                    adapter.source()
                );
                report_levels(bound, level, output, &effects);
                report = now;
            }
            if let NativePcm::Rear(id, mask) = source
                && now.duration_since(endpoint) >= Duration::from_secs(1)
            {
                endpoint = now;
                if Capture::validate_rear(id, mask).ok() != capture.as_ref().map(Capture::rate) {
                    return Err("NATIVE_PCM_REAR".into());
                }
            }
            if let NativePcm::Endpoint(id) = source
                && now.duration_since(endpoint) >= Duration::from_secs(1)
            {
                endpoint = now;
                if Capture::validate_endpoint(id).is_err() {
                    return Err("NATIVE_PCM_ENDPOINT".into());
                }
            }
            if let Some(capture) = &capture
                && matches!(source, NativePcm::System)
                && now.duration_since(endpoint) >= Duration::from_secs(1)
            {
                endpoint = now;
                if Capture::default_endpoint_id().is_ok_and(|id| id != capture.id) {
                    break;
                }
            }
        }
        if let Some(mix) = &mix {
            mix.clear();
        }
        capture_dsp_timing.emit("wasapi_drain_dsp");
        map_timing.emit("map_and_gates");
        if let Some(motors) = &mut motors {
            // No output tick during the reconnect wait or terminal shutdown.
            motors.finish()?;
        }
        if source.external() || !super::wait_for_reconnect(&session, &mut reconnect_until)? {
            break;
        }
    }
    Ok(())
}

// External input is independent of Windows audio. Keep the actual opener
// behind this branch so the no-capture contract is regression-testable.
fn capture_for_scope<T, E>(
    adapter_only: bool,
    open: impl FnOnce() -> std::result::Result<Option<T>, E>,
) -> std::result::Result<Option<T>, E> {
    if adapter_only { Ok(None) } else { open() }
}

fn adapter_source_allowed(adapter_only: bool, source: NativePcm<'_>) -> bool {
    // The legacy adapter path only runs the default system endpoint; an
    // explicit endpoint must be rejected before COM or device setup.
    !adapter_only || matches!(source, NativePcm::System)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_only_never_calls_wasapi_opener() {
        let mut calls = 0;
        let none = capture_for_scope(true, || {
            calls += 1;
            Ok::<_, ()>(Some(1))
        })
        .unwrap();
        assert_eq!(none, None);
        assert_eq!(calls, 0);
        let some = capture_for_scope(false, || {
            calls += 1;
            Ok::<_, ()>(Some(1))
        })
        .unwrap();
        assert_eq!(some, Some(1));
        assert_eq!(calls, 1);
    }

    #[test]
    fn adapter_only_rejects_explicit_endpoint_but_keeps_plain_endpoint() {
        assert!(adapter_source_allowed(true, NativePcm::System));
        assert!(!adapter_source_allowed(
            true,
            NativePcm::Endpoint("{endpoint}")
        ));
        assert!(!adapter_source_allowed(true, NativePcm::Process("1:1")));
        assert!(adapter_source_allowed(false, NativePcm::System));
        assert!(adapter_source_allowed(
            false,
            NativePcm::Endpoint("{endpoint}")
        ));
        assert!(adapter_source_allowed(false, NativePcm::Process("1:1")));
    }

    #[test]
    fn gap_clears_output_but_keeps_the_voice_front_end() {
        let mut settings = Settings::default();
        settings.sound.voice = 1;
        settings.enabled.fill(true);
        let mut dsp = Pipeline::new(48000, false, true);
        dsp.configure(&settings);
        let front = std::ptr::from_ref(dsp.front.as_deref().unwrap());
        for _ in 0..1000 {
            dsp.push([0.9; 2], 1.);
        }
        dsp.reset_gap();
        dsp.configure(&settings);
        assert_eq!(front, std::ptr::from_ref(dsp.front.as_deref().unwrap()));
        assert_eq!(dsp.level(), 0);
        assert_eq!(dsp.output(&settings), [0; 6]);
    }

    #[test]
    fn same_pcm_blends_every_channel_and_preserves_endpoints() {
        let mut s = Settings {
            enabled: [true; 6],
            trigger: [[1, 22, 20]; 2],
            ..Default::default()
        };
        let mut rhythm = Pipeline::new(48000, false, false);
        let mut adaptive = Pipeline::new(48000, true, false);
        let mut mixed = Pipeline::new(48000, false, false);
        rhythm.configure(&s);
        adaptive.configure(&s);
        s.adaptive_share = Some(50);
        mixed.configure(&s);
        let mut different = false;
        for block in 0..120 {
            for i in 0..120 {
                let x = if block % 30 < 8 {
                    (i as f32 * 0.075).sin()
                } else {
                    0.
                };
                for p in [&mut rhythm, &mut adaptive, &mut mixed] {
                    p.push([x, x * 0.35], 1.);
                }
            }
            let r = rhythm.output(&s);
            let a = adaptive.output(&s);
            different |= r != a;
            for weight in [0_u8, 25, 50, 100] {
                s.adaptive_share = Some(weight);
                mixed.configure(&s);
                assert_eq!(
                    mixed.output(&s),
                    std::array::from_fn(|i| {
                        (f32::from(r[i]) * (1. - f32::from(weight) / 100.)
                            + f32::from(a[i]) * f32::from(weight) / 100.)
                            .round() as u8
                    })
                );
            }
        }
        assert!(different);
    }

    #[test]
    fn live_mode_switch_resets_pulses_in_both_directions() {
        let mut bytes = [0; crate::protocol::SETTINGS_SIZE];
        assert_eq!(Settings::decode(&bytes).adaptive_mode, None);
        let mut p = Pipeline::new(48000, false, false);
        for (flag, adaptive) in [(4096_i32, false), (2048, true), (4096, false)] {
            bytes[360..364].copy_from_slice(&flag.to_le_bytes());
            let mut settings = Settings::decode(&bytes);
            settings.enabled = [true; 6];
            settings.channels = Default::default();
            assert_eq!(settings.adaptive_mode, Some(adaptive));
            p.switch_mode(adaptive);
            p.configure(&settings);
            assert_eq!(p.output(&settings), [0; 6]);
            assert_eq!(matches!(p.dsp, OutputDsp::Adaptive(_)), adaptive);
            for i in 0..600 {
                p.push([(i as f32 * 0.015).sin(); 2], 1.);
            }
            if !adaptive {
                assert_ne!(p.output(&settings), [0; 6]);
            }
        }
    }

    #[test]
    fn dash_release_cuts_tail_but_allows_a_fresh_press() {
        let mut rt = RhythmTrigger::default();
        let start = Instant::now();
        let mut sample = |ms, position| {
            let mut level = 160;
            rt.gate(&mut level, position, start + Duration::from_millis(ms));
            level
        };
        assert_eq!(sample(0, Some(180)), 160);
        assert_eq!(sample(25, Some(0)), 0);
        assert_eq!(sample(70, Some(0)), 0);
        assert_eq!(sample(80, Some(150)), 160);
        assert_eq!(sample(90, None), 0);
        assert_eq!(sample(230, None), 160);
        assert_eq!(sample(310, None), 0);
        assert_eq!(sample(330, None), 0);
        assert_eq!(sample(350, None), 160);
    }

    #[test]
    fn diagnostics_keeps_short_peaks_and_counts_edges_only() {
        let settings = Settings {
            enabled: [true; 6],
            ..Default::default()
        };
        let mut d = Diagnostics::default();
        let fx = TriggerEffects::route(&settings, &mut [0; 6], [0.; 2]);
        for left in [0, 120, 200, 40, 0] {
            d.observe(&settings, [left, 0, 0, 0, 0, 0], &fx, 2, true);
        }
        assert_eq!(d.peaks[0], 200);
        assert_eq!(d.rises[0], 1);
        assert_eq!(d.reasons[1], 2);
        d.emit();
        assert_eq!(d.peaks, [0; 6]);
        d.observe(&settings, [10, 0, 0, 0, 0, 0], &fx, 2, false);
        assert_eq!(d.rises[0], 2);
        assert_eq!(d.reasons[1], 3);
    }

    #[test]
    fn solo_nodes_reach_only_the_selected_pair_and_release() {
        let mut bytes = [0u8; crate::protocol::SETTINGS_SIZE];
        for offset in [0, 4, 8] {
            bytes[offset] = 1;
        }
        for i in 0..6 {
            bytes[36 + i * 44] = 100;
            bytes[40 + i * 44] = 100;
        }
        bytes[364..368].copy_from_slice(&(-70701i32).to_le_bytes());
        for (i, signal) in [
            "impact",
            "bass",
            "bass",
            "impact",
            "burst",
            "bass",
            "burst",
            "background",
            "burst",
            "ramp",
        ]
        .iter()
        .enumerate()
        {
            let k = 380 + 16 * i;
            bytes[k..k + 4].copy_from_slice(&[1, 1, 100, 100]);
            let mut settings = Settings::decode(&bytes);
            settings.resistance = [20; 2];
            let frames = preview_frames(signal, &settings).unwrap();
            let start = if i == 5 { 4 } else { 2 };
            assert!(frames.iter().any(|f| f[start] > 0), "node {i}");
            assert!(frames.iter().all(|f| {
                f.iter()
                    .enumerate()
                    .all(|(j, x)| j / 2 == start / 2 || *x == 0)
            }));
            assert_eq!(frames.last(), Some(&[0; 6]));
            if i == 4 {
                assert!(
                    preview_frames("impact", &settings)
                        .unwrap()
                        .iter()
                        .all(|f| *f == [0; 6])
                );
            }
            bytes[k] = 0;
        }
    }

    #[test]
    fn rhythm_focus_filters_modulated_vocals_even_after_the_voice_front_end() {
        let render = |focus_effects, drums| {
            let mut settings = Settings {
                enabled: [true; 6],
                focus_effects,
                trigger: [[3, 16, 20]; 2],
                ..Default::default()
            };
            settings.sound.voice = 1;
            let mut dsp = Pipeline::new(48_000, false, false);
            dsp.configure(&settings);
            let mut pulses = [false; 4];
            for n in 0..48_000 {
                let phase = std::f32::consts::TAU * n as f32 / 48_000.;
                let x = 320. * phase + 0.45 * (5. * phase).sin();
                let envelope = 0.2 + 0.8 * (4. * phase).sin().max(0.).powi(2);
                let voice =
                    0.38 * envelope * (x.sin() + 0.4 * (2. * x).sin() + 0.2 * (3. * x).sin());
                let kick = if drums && n % 24_000 < 2640 {
                    0.6 * (72. * phase).sin()
                } else {
                    0.
                };
                dsp.push([voice + kick, 0.92 * voice + kick], 1.);
                if n % 120 == 119 {
                    pulses[n / 12_000] |= dsp.output(&settings) != [0; 6];
                }
            }
            pulses
        };
        assert!(render(false, false).contains(&true));
        assert_eq!(render(true, false), [false; 4]);
        assert_eq!(render(true, true), [true, false, true, false]);
    }

    #[test]
    fn balanced_filter_keeps_both_pitched_hits_on_a_quiet_background() {
        let mut settings = Settings {
            enabled: [true; 6],
            trigger: [[4, 20, 24]; 2],
            ..Default::default()
        };
        settings.sound.voice = 1;
        let frames = preview_frames("background", &settings).unwrap();
        assert!(frames[30][0] > 0);
        assert!(frames[32][1] > 0);
        assert_eq!(frames.last(), Some(&[0; 6]));
    }

    #[test]
    fn preview_uses_live_settings_and_releases_after_silence() {
        let mut s = Settings {
            enabled: [true; 6],
            trigger: [[4, 20, 24]; 2],
            ..Default::default()
        };
        for signal in ["impact", "background", "bass", "burst", "ramp", "release"] {
            let a = preview_frames(signal, &s).unwrap();
            assert_eq!(a, preview_frames(signal, &s).unwrap());
            assert_eq!(a.len(), 220);
            assert!(a.iter().any(|x| x[0] > 0));
            assert!(a.iter().any(|x| x[1] > 0));
            assert_eq!(a.last(), Some(&[0; 6]));
        }
        s.enabled = [false; 6];
        assert!(
            preview_frames("impact", &s)
                .unwrap()
                .iter()
                .all(|x| *x == [0; 6])
        );
        assert!(preview_frames("file", &s).is_err());
    }

    #[test]
    fn recoil_wins_but_cannot_bypass_press_gate() {
        let mut s = Settings {
            enabled: [true; 6],
            trigger: [[4, 20, 25]; 2],
            resistance: [15; 2],
            press_only: [true; 6],
            ..Default::default()
        };
        s.channels[5].gain = 1.;
        let mut levels = [0, 0, 0, 0, 120, 0];
        let effects = TriggerEffects::route(&s, &mut levels, [1.; 2]);
        assert_eq!(levels[4..], [120, 255]);
        assert_eq!(effects.damping, [false, true]);
        assert_eq!(effects.parameters, [[4, 20, 25], [4, 15, 25]]);
        levels[5] = 4;
        let tail = TriggerEffects::route(&s, &mut levels, [0., 1.]);
        assert!(tail.damping[1]);
        assert_eq!(levels[5], 255);
        gate_buttons(&s, &mut levels, None);
        assert_eq!(levels, [0; 6]);
    }

    #[test]
    fn rhythm_stage_sequence_and_reason_codes() {
        let settings = Settings {
            enabled: [true; 6],
            trigger: [[4, 20, 24]; 2],
            ..Default::default()
        };
        let mut pipeline = Pipeline::new(48_000, false, false);
        pipeline.configure(&settings);
        let mut diagnostics = Diagnostics::default();
        let mut left = [0u8; 6];
        let mut right = [0u8; 6];
        let mut t = 0usize;
        for (samples, l, r) in [
            (2400usize, 0.0f32, 0.0f32),
            (2880, 1.0, 0.0),
            (2400, 0.0, 0.0),
            (2880, 0.0, 1.0),
            (2400, 0.0, 0.0),
            (2880, 1.0, 1.0),
            (4800, 0.0, 0.0),
        ] {
            for _ in 0..samples {
                let x = (std::f32::consts::TAU * 100.0 * t as f32 / 48_000.0).sin();
                t += 1;
                pipeline.push([l * x, r * x], 1.0);
                let mut out = pipeline.output(&settings);
                let effects = TriggerEffects::route(&settings, &mut out, pipeline.resistance());
                let blocked = gate_buttons(&settings, &mut out, Some((0x300, [255; 2])));
                diagnostics.observe(&settings, out, &effects, blocked, true);
                for i in 0..6 {
                    if i % 2 == 0 {
                        left[i] = left[i].max(out[i]);
                    } else {
                        right[i] = right[i].max(out[i]);
                    }
                }
            }
        }
        assert!(left[0] > 0 && left[2] > 0 && left[4] > 0);
        assert_eq!((left[1], left[3], left[5]), (0, 0, 0));
        assert!(right[1] > 0 && right[3] > 0 && right[5] > 0);
        assert_eq!((right[0], right[2], right[4]), (0, 0, 0));
        assert_eq!(pipeline.output(&settings), [0; 6]);

        // Reason codes: 4 active shoulder, 2 bound-but-unpressed, 3 unbound, 1 closed/zero gain.
        let fx = TriggerEffects::route(&settings, &mut [0; 6], [0.; 2]);
        let mut d = Diagnostics::default();
        d.observe(&settings, [200, 0, 0, 0, 0, 0], &fx, 0b10, true);
        assert_eq!((d.reasons[0], d.reasons[1]), (4, 2));
        d.observe(&settings, [0, 0, 200, 0, 0, 0], &fx, 1 << 2, false);
        assert_eq!(d.reasons[2], 3);
        let mut closed = settings;
        closed.enabled[3] = false;
        let fx = TriggerEffects::route(&closed, &mut [0; 6], [0.; 2]);
        let mut d = Diagnostics::default();
        d.observe(&closed, [0, 0, 0, 200, 0, 0], &fx, 0, true);
        assert_eq!(d.reasons[3], 1);
        // Continuous mode has no D6 telemetry: its levels come from STUDIO only.
        assert!(!include_str!("../win.rs").contains("D6 "));
    }

    #[test]
    fn deep_mode_synthetic_pcm_keeps_six_positions_stereo_and_silence() {
        let settings = Settings {
            enabled: [true; 6],
            trigger: [[4, 20, 24]; 2],
            ..Default::default()
        };
        // No microphone and no music: raw synthetic PCM enters the same rhythm
        // pipeline used by the deep source mode.
        let render = |scene: &str| {
            let mut pipeline = Pipeline::new(48_000, false, false);
            pipeline.configure(&settings);
            let mut peaks = [0u8; 6];
            let mut seed = 0x1234_5678u32;
            for n in 0..24_000 {
                let t = n as f32 / 48_000.;
                let mut noise = || {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((seed >> 8) as f32 / 8_388_608. - 1.) * 0.8
                };
                let frame = match scene {
                    "pulse" => {
                        let left = if n < 1_920 { noise() } else { 0. };
                        [left, 0.]
                    }
                    "low" => {
                        let right = if n < 19_200 {
                            0.7 * (std::f32::consts::TAU * 55. * t).sin()
                        } else {
                            0.
                        };
                        [0., right]
                    }
                    _ => {
                        if n < 2_880 {
                            let left = noise();
                            [left, -left]
                        } else {
                            [0.; 2]
                        }
                    }
                };
                pipeline.push(frame, 1.);
                let out = pipeline.output(&settings);
                for (peak, level) in peaks.iter_mut().zip(out) {
                    *peak = (*peak).max(level);
                }
            }
            peaks
        };
        let pulse = render("pulse");
        assert!(pulse[0] > 0 && pulse[2] > 0 && pulse[4] > 0, "{pulse:?}");
        assert_eq!((pulse[1], pulse[3], pulse[5]), (0, 0, 0));
        let low = render("low");
        assert!(low[1] > 0 && low[3] > 0 && low[5] > 0, "{low:?}");
        assert_eq!((low[0], low[2], low[4]), (0, 0, 0));
        let noise = render("noise");
        assert!(noise.iter().all(|level| *level > 0), "{noise:?}");

        // Once the synthetic input is silent, the same pipeline releases every
        // position back to zero rather than leaving a hold or keep-alive value.
        let mut pipeline = Pipeline::new(48_000, false, false);
        pipeline.configure(&settings);
        for _ in 0..2_880 {
            pipeline.push([0.8, -0.8], 1.);
            pipeline.output(&settings);
        }
        for _ in 0..24_000 {
            pipeline.push([0.; 2], 1.);
        }
        assert_eq!(pipeline.output(&settings), [0; 6]);
    }

    fn kp40e_settings(focus: bool, harmonic: bool) -> Settings {
        let mut s = Settings {
            enabled: [false, false, true, true, true, true],
            trigger: [[4, 12, 24], [4, 14, 24]],
            resistance: [0; 2],
            focus_effects: focus,
            adaptive_mode: Some(false),
            ..Default::default()
        };
        s.sound = crate::protocol::SoundOptions {
            voice: 1,
            harmonic,
            ..Default::default()
        };
        for (i, channel) in s.channels.iter_mut().enumerate().skip(2) {
            *channel = crate::protocol::GripChannel {
                gain: if i < 4 {
                    0.38
                } else if i == 4 {
                    0.12
                } else {
                    0.14
                },
                sensitivity: 1.0,
                threshold: if i < 4 { 0.08 } else { 0.16 },
                bands: match i / 2 {
                    1 => [0.90, 1.0, 0.46, 0.08, 0.0, 0.0, 0.0],
                    _ => [0.22, 0.55, 0.90, 0.46, 0.12, 0.0, 0.0],
                },
            };
        }
        s
    }

    fn synthetic_scene(seconds: f32) -> Vec<[f32; 2]> {
        let rate = 48_000.0f32;
        let frames = (seconds * rate) as usize;
        let impacts = [1.0f32, 2.0, 3.0, 4.0, 5.0];
        (0..frames)
            .map(|i| {
                let t = i as f32 / rate;
                // Music-like centered arpeggio: midrange notes every 250 ms,
                // no bass and no stereo width.
                let step = (t / 0.25) as usize;
                let note_t = t % 0.25;
                let freq = [330.0, 440.0, 550.0, 660.0][step % 4];
                let attack = (note_t / 0.02).min(1.0) * (-note_t * 3.0).exp();
                let music = 0.35 * attack * (std::f32::consts::TAU * freq * t).sin();
                let mut sample = [music, music];
                for impact in impacts {
                    let dt = t - impact;
                    if (0.0..0.05).contains(&dt) {
                        let env = (dt / 0.005).min(1.0) * (-dt * 35.0).exp();
                        sample[0] += 0.9 * env * (std::f32::consts::TAU * 100.0 * t).sin();
                        sample[1] += 0.9 * env * (std::f32::consts::TAU * 120.0 * t).sin();
                    }
                }
                sample
            })
            .collect()
    }

    const FRAME_MS: f32 = 2.5;
    const ONSET_HIGH: f32 = 0.10;
    const RELEASE_LOW: f32 = 0.05;
    const QUIET_BLOCKS: usize = 12; // 30 ms of continuous silence
    const MERGE_GAP_MS: f32 = 80.0;

    fn push_event(events: &mut Vec<(f32, f32)>, start: f32, end: f32) {
        if let Some(last) = events.last_mut()
            && start - last.1 < MERGE_GAP_MS
        {
            last.1 = last.1.max(end);
        } else {
            events.push((start, end));
        }
    }

    // Event definition: >= 0.10 for two consecutive blocks starts an event;
    // ending requires < 0.05 continuously for 30 ms (returning to the
    // 0.05-0.10 hysteresis band resets the quiet counter); gaps shorter than
    // 80 ms merge. Times are milliseconds from the start of the scene.
    fn detect_events(levels: &[f32]) -> Vec<(f32, f32)> {
        let mut events = Vec::new();
        let mut active: Option<f32> = None;
        let mut quiet = 0usize;
        let mut prev_high = false;
        for (i, &level) in levels.iter().enumerate() {
            let t = i as f32 * FRAME_MS;
            let high = level >= ONSET_HIGH;
            let low = level < RELEASE_LOW;
            if active.is_none() {
                if high && prev_high {
                    active = Some(t - FRAME_MS);
                }
                prev_high = high;
                continue;
            }
            if low {
                quiet += 1;
                if quiet >= QUIET_BLOCKS {
                    let start = active.take().unwrap();
                    let end = t - (quiet as f32 - 1.0) * FRAME_MS;
                    push_event(&mut events, start, end);
                    quiet = 0;
                    prev_high = false;
                    continue;
                }
            } else {
                quiet = 0;
            }
            prev_high = high;
        }
        if let Some(start) = active {
            let end = (levels.len() - quiet) as f32 * FRAME_MS;
            push_event(&mut events, start, end);
        }
        events
    }

    // One-to-one matching: each event onset matches at most one unused
    // annotation in [annotation - 30 ms, annotation + 120 ms], choosing the
    // nearest one. A single always-on event can therefore match only one
    // annotation.
    fn match_events(events: &[(f32, f32)], annotations: &[f32]) -> usize {
        let mut used = vec![false; annotations.len()];
        let mut matched = 0;
        for &(start, _) in events {
            let mut best: Option<(f32, usize)> = None;
            for (i, &at) in annotations.iter().enumerate() {
                if used[i] || start < at - 30.0 || start > at + 120.0 {
                    continue;
                }
                let distance = (start - at).abs();
                if best.is_none_or(|(nearest, _)| distance < nearest) {
                    best = Some((distance, i));
                }
            }
            if let Some((_, index)) = best {
                used[index] = true;
                matched += 1;
            }
        }
        matched
    }

    fn background_events(events: &[(f32, f32)], annotations: &[f32]) -> usize {
        events
            .iter()
            .filter(|&&(start, end)| {
                !annotations
                    .iter()
                    .any(|&at| start <= at + 120.0 && end >= at - 30.0)
            })
            .count()
    }

    #[derive(Debug, PartialEq)]
    struct SceneMetrics {
        background: [usize; 6],
        background_max: usize,
        recall: [usize; 6],
        recall_max: usize,
        peaks: [f32; 6],
        outside_ms: [f32; 6],
        outside_max_ms: f32,
    }

    // Non-zero output duration outside every annotation window. Reported next
    // to event counts so an always-on output is not hidden by zero background
    // event counts.
    fn outside_nonzero_ms(blocks: &[[u8; 6]], annotations: &[f32]) -> ([f32; 6], f32) {
        let mut per_channel = [0f32; 6];
        let mut max_channel = 0f32;
        for (i, block) in blocks.iter().enumerate() {
            let t = i as f32 * FRAME_MS;
            if annotations
                .iter()
                .any(|&at| (at - 30.0..=at + 120.0).contains(&t))
            {
                continue;
            }
            for (channel, &level) in block.iter().enumerate() {
                if level > 0 {
                    per_channel[channel] += FRAME_MS;
                }
            }
            if block.iter().any(|&level| level > 0) {
                max_channel += FRAME_MS;
            }
        }
        (per_channel, max_channel)
    }

    fn scene_metrics(settings: &Settings, samples: &[[f32; 2]], live: bool) -> SceneMetrics {
        let mut pipeline = Pipeline::new(48_000, false, live);
        pipeline.configure(settings);
        let mut blocks = Vec::new();
        for chunk in samples.chunks(120) {
            for &frame in chunk {
                pipeline.push(frame, 1.0);
            }
            for _ in chunk.len()..120 {
                pipeline.push([0.0; 2], 1.0);
            }
            let mut out = pipeline.output(settings);
            TriggerEffects::route(settings, &mut out, pipeline.resistance());
            gate_buttons(settings, &mut out, Some((0x300, [255; 2])));
            blocks.push(out);
        }
        let annotations = [1000.0f32, 2000.0, 3000.0, 4000.0, 5000.0];
        let mut metrics = SceneMetrics {
            background: [0; 6],
            background_max: 0,
            recall: [0; 6],
            recall_max: 0,
            peaks: [0.0; 6],
            outside_ms: [0.0; 6],
            outside_max_ms: 0.0,
        };
        for channel in 2..6 {
            let levels: Vec<f32> = blocks
                .iter()
                .map(|block| block[channel] as f32 / 255.0)
                .collect();
            let events = detect_events(&levels);
            metrics.background[channel] = background_events(&events, &annotations);
            metrics.recall[channel] = match_events(&events, &annotations);
        }
        let max_levels: Vec<f32> = blocks
            .iter()
            .map(|block| {
                (2..6)
                    .map(|channel| block[channel] as f32 / 255.0)
                    .fold(0.0, f32::max)
            })
            .collect();
        let max_events = detect_events(&max_levels);
        metrics.background_max = background_events(&max_events, &annotations);
        metrics.recall_max = match_events(&max_events, &annotations);
        for (i, block) in blocks.iter().enumerate() {
            let t = i as f32 * FRAME_MS;
            if annotations.iter().any(|&at| (at..=at + 120.0).contains(&t)) {
                for c in 0..6 {
                    metrics.peaks[c] = metrics.peaks[c].max(block[c] as f32 / 255.0);
                }
            }
        }
        let (outside_ms, outside_max_ms) = outside_nonzero_ms(&blocks, &annotations);
        metrics.outside_ms = outside_ms;
        metrics.outside_max_ms = outside_max_ms;
        metrics
    }

    #[test]
    fn event_detector_boundaries_and_one_to_one_matching() {
        // 12 low blocks (30 ms) end an event at the first low block.
        let mut levels = vec![0.0f32; 120];
        for v in &mut levels[4..40] {
            *v = 0.2;
        }
        for v in &mut levels[80..100] {
            *v = 0.2;
        }
        let events = detect_events(&levels);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(events[0], (10.0, 100.0));
        assert_eq!(events[1].0, 200.0);

        // Returning to the 0.05-0.10 hysteresis band resets the quiet counter.
        let mut levels = vec![0.2f32; 40];
        for v in &mut levels[10..21] {
            *v = 0.0;
        }
        levels[21] = 0.07;
        for v in &mut levels[22..30] {
            *v = 0.0;
        }
        assert_eq!(detect_events(&levels).len(), 1);
        // 11 low blocks are shorter than the 30 ms release.
        let mut levels = vec![0.2f32; 40];
        for v in &mut levels[10..21] {
            *v = 0.0;
        }
        assert_eq!(detect_events(&levels).len(), 1);

        // Merge boundary: 79 ms merges, 80 ms stays separate.
        let mut events = Vec::new();
        push_event(&mut events, 100.0, 110.0);
        push_event(&mut events, 189.0, 200.0);
        assert_eq!(events, vec![(100.0, 200.0)]);
        let mut events = Vec::new();
        push_event(&mut events, 100.0, 110.0);
        push_event(&mut events, 190.0, 200.0);
        assert_eq!(events, vec![(100.0, 110.0), (190.0, 200.0)]);

        // Always-on output is a single event and cannot match five annotations.
        let events = detect_events(&vec![1.0f32; 4000]);
        assert_eq!(events.len(), 1);
        let annotations = [1000.0, 2000.0, 3000.0, 4000.0, 5000.0];
        assert_eq!(match_events(&events, &annotations), 0);
        assert_eq!(background_events(&events, &annotations), 0);
        // The outside-window duration still exposes an always-on output.
        let always_on = vec![[0u8, 0, 255, 255, 255, 255]; 400];
        let (_, outside_max) = outside_nonzero_ms(&always_on, &annotations);
        assert!(outside_max > 900.0, "{outside_max}");
        // An event that starts at the first annotation and never ends matches
        // that single annotation only, never the later ones.
        let mut levels = vec![0.0f32; 4000];
        for v in &mut levels[400..] {
            *v = 1.0;
        }
        let events = detect_events(&levels);
        assert_eq!(events.len(), 1);
        assert_eq!(match_events(&events, &annotations), 1);

        // Matching window [-30, +120] ms and one-to-one consumption.
        let near = [(970.0, 980.0), (1000.0, 1010.0)];
        assert_eq!(match_events(&near, &[1000.0]), 1);
        assert_eq!(match_events(&[(969.9, 980.0)], &[1000.0]), 0);
        assert_eq!(match_events(&[(1120.0, 1130.0)], &[1000.0]), 1);
        assert_eq!(match_events(&[(1120.1, 1130.0)], &[1000.0]), 0);
        assert_eq!(match_events(&[(1000.0, 1010.0)], &[1000.0, 1001.0]), 1);
    }

    #[test]
    fn music_rejection_keeps_impacts() {
        let samples = synthetic_scene(6.0);
        let p0 = kp40e_settings(false, false);
        let p3 = kp40e_settings(true, true);
        let off0 = scene_metrics(&p0, &samples, false);
        let off3 = scene_metrics(&p3, &samples, false);
        let live3 = scene_metrics(&p3, &samples, true);
        eprintln!(
            "E03 background P0={:?}/max={} P3={:?}/max={} recall P0={:?}/max={} P3={:?}/max={} peaks P0={:?} P3={:?} outside_ms P0={:?}/max={} P3={:?}/max={}",
            off0.background,
            off0.background_max,
            off3.background,
            off3.background_max,
            off0.recall,
            off0.recall_max,
            off3.recall,
            off3.recall_max,
            off0.peaks,
            off3.peaks,
            off0.outside_ms,
            off0.outside_max_ms,
            off3.outside_ms,
            off3.outside_max_ms
        );
        // Offline and real-time worker paths must produce identical metrics.
        assert_eq!(off3, live3);
        // Existing options alone (focusEffects + harmonicSuppression + impact
        // protection, autoGain off) on this synthetic scene.
        assert!(off3.background_max * 10 <= off0.background_max * 3);
        assert!(off3.recall_max >= 5);
        // Background rejection must also cut the non-zero output duration
        // outside annotated impact windows, not just whole-event overlap.
        assert!(
            off3.outside_max_ms <= off0.outside_max_ms * 0.3,
            "outside P3 {} ms vs P0 {} ms",
            off3.outside_max_ms,
            off0.outside_max_ms
        );
        for c in 2..6 {
            if off0.peaks[c] > 0.0 {
                assert!(off3.peaks[c] >= 0.8 * off0.peaks[c], "channel {c}");
            }
        }
    }

    #[test]
    fn blend_frontend_once() {
        let mut s = Settings {
            enabled: [true; 6],
            trigger: [[4, 20, 24]; 2],
            focus_effects: true,
            adaptive_share: Some(50),
            ..Default::default()
        };
        s.sound = crate::protocol::SoundOptions {
            voice: 1,
            harmonic: true,
            ..Default::default()
        };
        let mut pipeline = Pipeline::new(48_000, true, false);
        pipeline.configure(&s);
        assert!(pipeline.front.is_some() && pipeline.rhythm_layer.is_some());
        let front = pipeline.front.as_deref().unwrap() as *const crate::sound::Sound;
        pipeline.configure(&s);
        assert_eq!(front, pipeline.front.as_deref().unwrap() as *const _);
        for share in [0, 100, 50] {
            s.adaptive_share = Some(share);
            pipeline.configure(&s);
            assert_eq!(front, pipeline.front.as_deref().unwrap() as *const _);
            assert!(pipeline.rhythm_layer.is_some());
        }
    }
}

#[test]
fn native_external_source_age_is_based_on_original_capture_not_processing() {
    let now = Instant::now();
    assert!(!still_fresh(None, now, NativePcm::System.budget()));
    assert!(still_fresh(
        Some(now - Duration::from_millis(99)),
        now,
        NativePcm::System.budget()
    ));
    assert!(!still_fresh(
        Some(now - Duration::from_millis(100)),
        now,
        NativePcm::System.budget()
    ));
    assert!(still_fresh(
        Some(now - Duration::from_millis(109)),
        now,
        NativePcm::Ring("Local\\mock", 1, 1).budget()
    ));
    assert!(!still_fresh(
        Some(now - Duration::from_millis(110)),
        now,
        NativePcm::Ring("Local\\mock", 1, 1).budget()
    ));
    assert!(!still_fresh(
        Some(now + Duration::from_millis(1)),
        now,
        NativePcm::System.budget()
    ));
}
