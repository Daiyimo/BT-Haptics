// SPDX-License-Identifier: GPL-3.0-only
use super::{Result, ipc::Session, native::NativeMotors, pulse};
use crate::capability::{self, Policy};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};

// Reuse the audio worker's map capacity and synchronization objects, but a
// distinct namespace and frame. The producer publishes only the latest sample.
const PREFIX: &str = r"Local\BTHaptics.Feedback.v2.";
const ACK_OFFSET: usize = 32;
const ACK_SEQUENCE_OFFSET: usize = 40;
const REQUEST_SEQUENCE_OFFSET: usize = 48;

// wait_for_stop(4) would otherwise round to the default 15.6 ms timer tick.
struct TimerResolution;
impl TimerResolution {
    fn begin() -> Option<Self> {
        (unsafe { timeBeginPeriod(1) } == 0).then_some(Self)
    }
}
impl Drop for TimerResolution {
    fn drop(&mut self) {
        let _ = unsafe { timeEndPeriod(1) };
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount64() -> u64;
}

#[derive(Debug, Default, PartialEq)]
struct Output {
    levels: [u8; 6],
    trigger: [[u8; 3]; 2],
    trigger_mode: [u8; 2],
    motion: bool,
    pulse: [bool; 2],
}

// WASAPI capture can block or reconnect. The bridge always drives the device
// on its own clock and only reads the latest fully rendered audio sample.
#[derive(Clone, Default)]
pub(super) struct AudioMix(Arc<Mutex<MixState>>);

#[derive(Default)]
struct MixState {
    latest: Option<(Instant, Output)>,
    // None while DS owns triggers. Ignore audio blocks that began before
    // ownership returned, including blocks still being processed at handoff.
    audio_triggers_since: Option<Instant>,
    buttons: (u16, [u8; 2]),
    policy: Policy,
    samples: u64,
}

impl AudioMix {
    #[cfg(test)]
    fn test_mix(policy: Policy) -> Self {
        Self(Arc::new(Mutex::new(MixState {
            policy,
            ..MixState::default()
        })))
    }
    fn start(name: String, parent: u32, product: u16) -> Self {
        let audio = Self(Arc::new(Mutex::new(MixState {
            policy: capability::policy(product).unwrap_or(Policy::S6),
            ..MixState::default()
        })));
        let producer = audio.clone();
        let started = std::thread::Builder::new()
            .name("ds-audio".into())
            .spawn(move || {
                if !producer.produce(|| {
                    super::rhythm_worker::run(
                        &name,
                        parent,
                        product,
                        "-",
                        false,
                        None,
                        Some(producer.clone()),
                    )
                }) {
                    let _ = super::report::control("DS_AUDIO_ERROR".into());
                }
            });
        if started.is_err() {
            let _ = super::report::control("DS_AUDIO_ERROR".into());
        }
        audio
    }

    fn produce(&self, run: impl FnOnce() -> Result<()>) -> bool {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        self.clear();
        match result {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                eprintln!("DualSense audio stopped: {error}");
                false
            }
            Err(_) => false,
        }
    }

    pub(super) fn publish(
        &self,
        levels: [u8; 6],
        trigger: [[u8; 3]; 2],
        damping: [bool; 2],
        now: Instant,
    ) {
        let sample = Output {
            levels,
            trigger: super::native::audio_parameters(trigger, damping),
            trigger_mode: std::array::from_fn(|i| {
                if levels[i + 4] == 0 {
                    0
                } else if damping[i] {
                    1
                } else {
                    2
                }
            }),
            motion: false,
            pulse: [false; 2],
        };
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.latest = Some((now, sample));
        state.samples = state.samples.wrapping_add(1);
    }
    fn samples(&self) -> u64 {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).samples
    }
    fn latest_fresh(&self, now: Instant) -> bool {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.latest.as_ref().is_some_and(|(at, _)| {
            now.checked_duration_since(*at)
                .is_some_and(|age| age < Duration::from_millis(120))
        })
    }
    pub(super) fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).latest = None;
    }

    pub(super) fn input(&self, settings: &mut crate::protocol::Settings) -> (u16, [u8; 2]) {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !state.policy.shoulders() {
            settings.enabled[..2].fill(false);
        }
        // Mask before DSP priority mixing so an inaudible trigger cannot
        // duck the grips or shoulders while the game controls both triggers.
        if !state.policy.audio_triggers() || state.audio_triggers_since.is_none() {
            settings.enabled[4..].fill(false);
        }
        state.buttons
    }

    fn merge(&self, out: &mut Output, game_owns: bool, raw: [u8; 4], now: Instant) -> bool {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.buttons = (u16::from_le_bytes([raw[0], raw[1]]), [raw[2], raw[3]]);
        let changed = state.audio_triggers_since.is_none() != game_owns;
        if changed {
            state.audio_triggers_since = (!game_owns).then_some(now);
        }
        let Some((at, sample)) = &state.latest else {
            return changed;
        };
        if now.duration_since(*at) >= Duration::from_millis(120) {
            return changed;
        }
        let shoulders = if state.policy.shoulders() { 2 } else { 0 };
        for i in 0..shoulders {
            out.levels[i] = out.levels[i].max(sample.levels[i]);
        }
        for i in 2..4 {
            out.levels[i] = out.levels[i].max(sample.levels[i]);
        }
        if state.policy.audio_triggers()
            && state.audio_triggers_since.is_some_and(|start| *at >= start)
        {
            out.levels[4..].copy_from_slice(&sample.levels[4..]);
            out.trigger = sample.trigger;
            out.trigger_mode = sample.trigger_mode;
        }
        changed
    }
}

// Poll independently of the input/USB exchange. The producer may be late,
// leaving the last B2 packet in shared memory for several output ticks.
#[derive(Default)]
struct PulseLimits([pulse::PulseBudget; 2]);
impl PulseLimits {
    fn apply(&mut self, out: &mut Output, now: Instant) {
        // 4 ms poll + 20 ms maximum mapping lock wait + one tick of slack.
        const MARGIN: Duration = Duration::from_millis(28);
        for (side, budget) in self.0.iter_mut().enumerate() {
            let pulse = out.pulse[side] || out.trigger_mode[side] == 2;
            if !budget.allow(now, pulse, MARGIN) && pulse {
                out.levels[4 + side] = 0;
                out.trigger_mode[side] = 0;
                out.trigger[side] = [0; 3];
                out.pulse[side] = false;
            }
        }
    }
}

fn route_game(
    policy: Policy,
    p1_open: bool,
    out: &mut Output,
    game_owns_bit: bool,
    raw: [u8; 4],
) -> bool {
    if !policy.shoulders() {
        out.levels[..2].fill(0);
    }
    if !policy.motion_capable() {
        out.motion = false;
    }
    let game_owns =
        game_owns_bit && (policy.game_force() || (policy.game_pulse_candidate() && p1_open));
    if !game_owns {
        out.levels[4..].fill(0);
        out.trigger = [[0; 3]; 2];
        out.trigger_mode = [0; 2];
    }
    if game_owns && policy.game_pulse_candidate() {
        for side in 0..2 {
            let amp = if out.trigger_mode[side] == 2 && raw[2 + side] > 0 {
                let force = u32::from(out.trigger[side][1]);
                let level = u32::from(out.levels[4 + side]);
                ((96u32 * force * level + 10200) / 20400).min(96) as u8
            } else {
                0
            };
            out.levels[4 + side] = amp;
            out.trigger[side] = [0; 3];
            out.trigger_mode[side] = 0;
        }
    }
    game_owns
}

fn mark_pulse(policy: Policy, out: &mut Output) {
    match policy {
        Policy::R4 => out.pulse = [out.levels[4] > 0, out.levels[5] > 0],
        Policy::G4 => {
            out.levels[4..].fill(0);
            out.trigger = [[0; 3]; 2];
            out.trigger_mode = [0; 2];
            out.pulse = [false; 2];
        }
        Policy::S6 | Policy::F4 => {
            out.pulse = [out.trigger_mode[0] == 2, out.trigger_mode[1] == 2];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn route_output(
    policy: Option<Policy>,
    p1_open: bool,
    out: &mut Output,
    audio: Option<&AudioMix>,
    limits: Option<&mut PulseLimits>,
    game_owns_bit: bool,
    raw: [u8; 4],
    now: Instant,
) -> (bool, bool) {
    let policy = policy.unwrap_or(Policy::S6);
    let game_owns = route_game(policy, p1_open, out, game_owns_bit, raw);
    let switched = audio.is_some_and(|mix| mix.merge(out, game_owns, raw, now));
    mark_pulse(policy, out);
    if let Some(limits) = limits {
        limits.apply(out, now);
    }
    (switched, game_owns)
}

#[cfg(test)]
fn mix_and_limit(
    out: &mut Output,
    audio: Option<&AudioMix>,
    limits: Option<&mut PulseLimits>,
    ds: bool,
    raw: [u8; 4],
    now: Instant,
) -> bool {
    route_output(Some(Policy::S6), false, out, audio, limits, ds, raw, now).0
}

fn decode(frame: [u8; 25], now: u64) -> Result<Output> {
    let sent = u64::from_le_bytes(frame[..8].try_into().unwrap());
    if frame[22..24] != *b"B2" || now.wrapping_sub(sent) >= 120 {
        return Err("Missing or stale bridge feedback".into());
    }
    let mut out = Output {
        motion: frame[24] & 1 != 0,
        levels: frame[8..14].try_into().unwrap(),
        ..Output::default()
    };
    for side in 0..2 {
        let i = 14 + 4 * side;
        let mode = frame[i];
        let [start, force, param] = [frame[i + 1], frame[i + 2], frame[i + 3]];
        if mode > 3
            || force > 80
            || (mode <= 1 && param != 0)
            || (mode == 2 && (param == 0 || param > 63))
            || (mode == 3 && param == 0)
            || (mode != 0 && force == 0)
            || (mode == 0) != (out.levels[4 + side] == 0)
        {
            return Err("Invalid bridge trigger command".into());
        }
        out.trigger[side] = [start, force, param];
        out.trigger_mode[side] = mode;
    }
    Ok(out)
}

struct DiagSummary {
    frames: u64,
    source: &'static str,
    target: [u8; 6],
    writes: u64,
    cmds: [u64; 4],
    samples: u64,
}
impl Default for DiagSummary {
    fn default() -> Self {
        Self {
            frames: 0,
            source: "none",
            target: [0; 6],
            writes: 0,
            cmds: [0; 4],
            samples: 0,
        }
    }
}
fn format_target(target: [u8; 6]) -> String {
    target
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(",")
}
fn error_code(error: &str) -> &'static str {
    if error.contains("NATIVE_HID_WRITE_TIMEOUT") || error.contains("NATIVE_HID_SHORT_REPORT") {
        "hid_write_error"
    } else if error.contains("NATIVE_HID_CANCEL_UNCONFIRMED") {
        "hid_cancel_unconfirmed"
    } else if error.contains("Missing or stale bridge feedback") {
        "stale_feedback"
    } else if error.contains("Invalid bridge trigger command") {
        "invalid_trigger"
    } else if error.contains("Bridge feedback lock timed out") {
        "lock_timeout"
    } else if error.contains("Native HID policy violation") {
        "policy_violation"
    } else if error.contains("Invalid native bridge target") {
        "invalid_target"
    } else if error.contains("Native controller identity changed") {
        "identity_changed"
    } else if error.contains("Native HID output interface mismatch")
        || error.contains("Native HID metadata unavailable")
    {
        "hid_interface_error"
    } else if error.contains("Unsupported native motor product") {
        "unsupported_product"
    } else if error.contains("Telemetry pipe unavailable") {
        "telemetry_pipe"
    } else {
        "worker_error"
    }
}

pub(super) fn run(name: &str, parent: u32, product: u16, path: &str) -> Result<()> {
    let diag = std::env::var("BT_HAPTICS_DIAGNOSTICS").as_deref() == Ok("1");
    let mut summary = DiagSummary::default();
    let result = run_body(name, parent, product, path, diag, &mut summary);
    if diag {
        if let Err(error) = &result {
            println!("BRIDGE_FAIL v1 code={}", error_code(&error.to_string()));
        }
        println!(
            "BRIDGE_EXIT v1 frames_total={} source={} target={} cmds_total=76:{},16:{},56:{},35:{} writes_total={} audio_samples_total={}",
            summary.frames,
            summary.source,
            format_target(summary.target),
            summary.cmds[0],
            summary.cmds[1],
            summary.cmds[2],
            summary.cmds[3],
            summary.writes,
            summary.samples
        );
    }
    result
}

fn run_body(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    diag: bool,
    summary: &mut DiagSummary,
) -> Result<()> {
    let dry_run = path == "-" && product == 0;
    let policy = if dry_run {
        None
    } else {
        let capability = capability::lookup(product)
            .ok_or_else(|| "Invalid native bridge target".to_string())?;
        if !capability::valid_target_path(path, product) {
            return Err("Invalid native bridge target".into());
        }
        Some(capability.policy)
    };
    let valid_target = dry_run || policy.is_some();
    if !name
        .strip_prefix(PREFIX)
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
        || !(dry_run || valid_target)
    {
        return Err("Invalid native bridge target".into());
    }
    let _timer = TimerResolution::begin();
    let session = Session::open_for_feedback(name, parent)?;
    if session.wait_for_stop(0)? {
        return Ok(());
    }
    let mut motors = if dry_run {
        None
    } else {
        Some(NativeMotors::open_bridge(path, product)?)
    };
    if let Some(m) = &mut motors {
        m.silence()?;
    }
    session.write_u64(ACK_OFFSET, unsafe { GetTickCount64() })?;
    session.write_u64(ACK_SEQUENCE_OFFSET, 0)?;
    println!("FEEDBACK_READY v1");
    let p1_open = !dry_run && capability::pulse_emulation_enabled(product);
    if diag {
        println!(
            "BRIDGE_ENGINE v1 pid={product:04X} policy={} p1={} dry_run={}",
            policy.map_or("none", Policy::as_str),
            u8::from(p1_open),
            u8::from(dry_run)
        );
    }
    let audio = if dry_run {
        None
    } else {
        std::env::var("BT_DS_AUDIO_MAP")
            .ok()
            .map(|name| AudioMix::start(name, parent, product))
    };
    let mut next_motion = 0;
    let mut limits = if policy == Some(Policy::R4) {
        Some(PulseLimits::default())
    } else {
        pulse::enabled(std::env::var("BT_PULSE_GUARD").ok().as_deref()).then(PulseLimits::default)
    };
    let mut previous_owns = None;
    let mut frames = 0u64;
    let mut diag_at = Instant::now();
    let mut last_source = "none";
    let mut last_target = [0u8; 6];
    let mut total_writes = 0u64;
    let mut total_cmds = [0u64; 4];
    let result = (|| -> Result<()> {
        while !session.wait_for_stop(4)? {
            let packet = session.read_locked::<56>(20)?;
            if session.wait_for_stop(0)? {
                break;
            }
            let packet = packet.ok_or("Bridge feedback lock timed out")?;
            let frame: [u8; 25] = packet[..25].try_into().unwrap();
            let request = u64::from_le_bytes(
                packet[REQUEST_SEQUENCE_OFFSET..REQUEST_SEQUENCE_OFFSET + 8]
                    .try_into()
                    .unwrap(),
            );
            let mut out = decode(frame, unsafe { GetTickCount64() })?;
            if diag {
                frames += 1;
            }
            let raw: [u8; 4] = packet[25..29].try_into().unwrap();
            let (switched, game_owns) = route_output(
                policy,
                p1_open,
                &mut out,
                audio.as_ref(),
                limits.as_mut(),
                frame[24] & 2 != 0,
                raw,
                Instant::now(),
            );
            if diag {
                last_source = if game_owns {
                    "game"
                } else if audio
                    .as_ref()
                    .is_some_and(|mix| mix.latest_fresh(Instant::now()))
                {
                    "audio"
                } else {
                    "none"
                };
                last_target = out.levels;
            }
            if let Some(m) = &mut motors {
                if switched || previous_owns.is_some_and(|previous| previous != game_owns) {
                    m.trigger_handoff();
                }
                previous_owns = Some(game_owns);
                m.drive_bridge_at(out.levels, out.trigger, out.trigger_mode, Instant::now())?;
                let now = unsafe { GetTickCount64() };
                if out.motion && now >= next_motion {
                    m.query_motion()?;
                    next_motion = now + 25;
                }
                if diag && diag_at.elapsed() >= Duration::from_secs(1) {
                    diag_at = Instant::now();
                    let writes = m.take_writes();
                    let cmds = m.take_command_counts();
                    total_writes = total_writes.saturating_add(writes);
                    for i in 0..4 {
                        total_cmds[i] = total_cmds[i].saturating_add(cmds[i]);
                    }
                    println!(
                        "BRIDGE_DIAG v1 frames_total={frames} source={last_source} game_owns={} target={} cmds_interval=76:{},16:{},56:{},35:{} writes_interval={writes} audio_samples_total={}",
                        u8::from(game_owns),
                        format_target(last_target),
                        cmds[0],
                        cmds[1],
                        cmds[2],
                        cmds[3],
                        audio.as_ref().map_or(0, |mix| mix.samples())
                    );
                }
            } else if out.levels != [0; 6] {
                println!("SAMPLE {:?}", out.levels);
            }
            session.write_u64(ACK_OFFSET, unsafe { GetTickCount64() })?;
            session.write_u64(ACK_SEQUENCE_OFFSET, request)?;
        }
        Ok(())
    })();
    let finish_error = motors.as_mut().and_then(|m| m.finish().err());
    if diag {
        if let Some(m) = &mut motors {
            total_writes = total_writes.saturating_add(m.take_writes());
            let cmds = m.take_command_counts();
            for i in 0..4 {
                total_cmds[i] = total_cmds[i].saturating_add(cmds[i]);
            }
        }
        summary.frames = frames;
        summary.source = last_source;
        summary.target = last_target;
        summary.writes = total_writes;
        summary.cmds = total_cmds;
        summary.samples = audio.as_ref().map_or(0, |mix| mix.samples());
    }
    if let Some(error) = finish_error {
        return Err(error);
    }
    println!("FEEDBACK_CLOSED v1");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn producer_failure_clears_poisoned_audio_without_interrupting_ds() {
        let mix = AudioMix::default();
        let now = Instant::now();
        mix.publish([100; 6], [[1, 5, 6]; 2], [false; 2], now);
        assert!(!mix.produce(|| {
            let _guard = mix.0.lock().unwrap();
            panic!("producer failure")
        }));
        let mut ds = Output {
            levels: [2; 6],
            ..Default::default()
        };
        mix.merge(&mut ds, true, [0; 4], now);
        assert_eq!(ds.levels, [2; 6]);
    }

    #[test]
    fn game_and_audio_recoil_share_final_output_budget() {
        let t = Instant::now();
        for switch_ms in [0, 320] {
            let mix = AudioMix::default();
            let mut limits = PulseLimits::default();
            let mut on = 0;
            for ms in (0..1000).step_by(4) {
                let now = t + Duration::from_millis(ms);
                let ds = ms < switch_ms;
                mix.publish([9, 0, 0, 0, 80, 80], [[5, 30, 25]; 2], [false, true], now);
                let mut out = if ds {
                    Output {
                        levels: [0, 0, 0, 0, 80, 80],
                        trigger_mode: [2, 1],
                        trigger: [[5, 30, 25], [5, 30, 0]],
                        motion: false,
                        pulse: [false; 2],
                    }
                } else {
                    Output::default()
                };
                mix_and_limit(&mut out, Some(&mix), Some(&mut limits), ds, [0; 4], now);
                assert_eq!((out.levels[0], out.trigger_mode[1]), (9, 1));
                if out.trigger_mode[0] == 2 {
                    on += 4;
                } else {
                    assert_eq!((out.levels[4], out.trigger[0]), (0, [0; 3]));
                }
                let mut unlimited = Output::default();
                if !ds {
                    mix_and_limit(&mut unlimited, Some(&mix), None, false, [0; 4], now);
                    assert_eq!(unlimited.trigger_mode, [2, 1]);
                }
            }
            assert!((600..=650).contains(&on), "{on}");
        }
    }

    #[test]
    fn repeated_bridge_samples_stop_independently_of_the_producer() {
        let t = Instant::now();
        let mut limits = PulseLimits::default();
        let mut ms_on = 0;
        for ms in (0..1000).step_by(4) {
            let active = !(300..320).contains(&ms);
            let mut out = Output {
                levels: [11, 12, 13, 14, if active { 255 } else { 0 }, 255],
                trigger_mode: [if active { 2 } else { 0 }, 1],
                trigger: [[0, 20, 60], [1, 10, 0]],
                motion: true,
                pulse: [false; 2],
            };
            limits.apply(&mut out, t + Duration::from_millis(ms));
            if out.trigger_mode[0] == 2 {
                ms_on += 4;
            } else if active {
                assert_eq!(out.trigger[0], [0; 3]);
                assert_eq!(out.levels[4], 0);
            }
            assert_eq!(out.trigger[1], [1, 10, 0]);
            assert_eq!(out.trigger_mode[1], 1);
            assert_eq!(&out.levels[..4], &[11, 12, 13, 14]);
        }
        assert!((600..=650).contains(&ms_on));
    }
    #[test]
    fn ds_audio_does_not_overwrite_game_triggers_or_motion_and_expires() {
        let t = Instant::now();
        let mix = AudioMix::default();
        mix.publish(
            [11, 2, 240, 0, 90, 200],
            [[60, 75, 20]; 2],
            [false, true],
            t,
        );
        let mut frame = [0u8; 25];
        frame[8..14].copy_from_slice(&[4, 24, 90, 80, 255, 0]);
        frame[14..18].copy_from_slice(&[3, 38, 70, 22]);
        frame[22..24].copy_from_slice(b"B2");
        frame[24] = 3;
        let mut out = decode(frame, 0).unwrap();
        mix.merge(&mut out, true, [0; 4], t);
        assert!(out.motion);
        assert_eq!(out.levels, [11, 24, 240, 80, 255, 0]);
        assert_eq!(out.trigger_mode, [3, 0]);
        assert_eq!(out.trigger[0], [38, 70, 22]);
        let mut off = Output::default();
        mix.merge(&mut off, true, [0; 4], t);
        assert_eq!(off.trigger_mode, [0; 2]);
        assert_eq!(off.levels[4..], [0; 2]);
        mix.merge(&mut off, false, [0; 4], t);
        mix.publish(
            [11, 2, 240, 0, 90, 200],
            [[60, 75, 20]; 2],
            [false, true],
            t,
        );
        mix.merge(&mut off, false, [0; 4], t);
        assert_eq!(off.levels[4..], [90, 200]);
        assert_eq!(off.trigger_mode, [2, 1]);
        assert_eq!(off.trigger, [[40, 60, 20], [40, 36, 20]]);
        let mut stale = Output::default();
        mix.merge(&mut stale, false, [0; 4], t + Duration::from_millis(120));
        assert_eq!(stale, Output::default());
        mix.clear();
        mix.merge(&mut stale, false, [0; 4], t);
        assert_eq!(stale, Output::default());
    }
    #[test]
    fn ds_audio_handoff_never_replays_an_old_audio_trigger() {
        let t = Instant::now();
        let mix = AudioMix::default();
        mix.publish(
            [11, 22, 33, 44, 255, 255],
            [[5, 30, 25]; 2],
            [false, true],
            t,
        );
        let mut ds = Output::default();
        assert!(!mix.merge(&mut ds, true, [0; 4], t));
        let mut audio = Output::default();
        assert!(mix.merge(&mut audio, false, [0; 4], t + Duration::from_millis(8)));
        assert_eq!(audio.trigger_mode, [0, 0]);
        // A slow capture can finish an older block after the switch.
        mix.publish(
            [11, 22, 33, 44, 255, 255],
            [[5, 30, 25]; 2],
            [false, true],
            t + Duration::from_millis(6),
        );
        assert!(!mix.merge(&mut audio, false, [0; 4], t + Duration::from_millis(9)));
        assert_eq!(audio.levels, [11, 22, 33, 44, 0, 0]);
        assert_eq!(audio.trigger_mode, [0, 0]);
        mix.publish(
            [11, 22, 33, 44, 190, 0],
            [[5, 30, 25]; 2],
            [false, true],
            t + Duration::from_millis(10),
        );
        mix.merge(&mut audio, false, [0; 4], t + Duration::from_millis(12));
        assert_eq!(audio.levels, [11, 22, 33, 44, 190, 0]);
    }

    #[test]
    fn ds_audio_uses_physical_press_state_and_masks_inactive_trigger_priorities() {
        use crate::protocol::Settings;
        let mix = AudioMix::default();
        let t = Instant::now();
        let settings = Settings {
            enabled: [true; 6],
            trigger: [[2, 30, 30]; 2],
            resistance: [20; 2],
            ..Default::default()
        };
        let mut audio = settings;
        let mut frame = Output::default();
        assert!(mix.merge(&mut frame, false, [0, 1, 124, 5], t));
        assert_eq!(mix.input(&mut audio), (0x100, [124, 5]));
        assert_eq!(audio.enabled, [true; 6]);
        assert!(mix.merge(&mut frame, true, [0, 2, 0, 160], t));
        assert_eq!(mix.input(&mut audio), (0x200, [0, 160]));
        assert_eq!(audio.enabled, [true, true, true, true, false, false]);
        assert_eq!(settings.enabled, [true; 6]);
    }

    #[test]
    fn ds_audio_hidden_trigger_cannot_duck_grip_impacts() {
        use super::super::rhythm_worker::Pipeline;
        use crate::{effect_rack::Rack, protocol::Settings};
        // Same transient routed to the grip and a higher priority bass recoil.
        let mut rack = [0u8; 196];
        rack[..4].copy_from_slice(&(-70701i32).to_le_bytes());
        rack[4..7].copy_from_slice(&[1, 100, 100]);
        rack[16..22].copy_from_slice(&[1, 1, 100, 100, 0, 10]);
        rack[32..38].copy_from_slice(&[1, 2, 100, 250, 0, 90]);
        let settings = Settings {
            enabled: [true; 6],
            trigger: [[2, 30, 30]; 2],
            rack: Rack::decode(&rack),
            ..Default::default()
        };
        let mix = AudioMix::default();
        let run = |settings: Settings| {
            let mut dsp = Pipeline::new(48000, true, false);
            dsp.configure(&settings);
            let mut result = Vec::new();
            for block in 0..160 {
                for i in 0..120 {
                    let x = if (80..95).contains(&block) {
                        ((block * 120 + i) as f32 * 0.012).sin()
                    } else {
                        0.
                    };
                    dsp.push([x, x], 1.);
                }
                result.push(dsp.output(&settings)[2]);
            }
            result
        };
        let mut off = settings;
        off.enabled[4..].fill(false);
        let mut ds = settings;
        mix.merge(&mut Output::default(), true, [0; 4], Instant::now());
        mix.input(&mut ds);
        let reference = run(off);
        let both = run(settings);
        let with_ds = run(ds);
        println!(
            "PROBE grip with competing trigger={} ds={} reference={}",
            both.iter().max().unwrap(),
            with_ds.iter().max().unwrap(),
            reference.iter().max().unwrap()
        );
        assert!(reference.iter().zip(&both).any(|(a, b)| a > b));
        assert_eq!(with_ds, reference);
    }

    #[test]
    fn ds_audio_synthetic_pcm_reaches_grips_while_game_detent_stays_active() {
        use crate::protocol::Settings;
        let s = Settings {
            enabled: [true; 6],
            trigger: [[2, 30, 30]; 2],
            ..Default::default()
        };
        let mut dsp = super::super::rhythm_worker::Pipeline::new(48000, false, false);
        dsp.configure(&s);
        let mix = AudioMix::default();
        let mut peak = 0;
        for block in 0..100 {
            for i in 0..120 {
                let x = if block % 40 < 15 {
                    (i as f32 * 0.054).sin()
                } else {
                    0.0
                };
                dsp.push([x, x], 1.0);
            }
            let now = Instant::now();
            mix.publish(dsp.output(&s), s.trigger, [false; 2], now);
            let mut game = Output {
                trigger_mode: [3, 0],
                trigger: [[15, 40, 18], [0; 3]],
                levels: [0, 0, 0, 0, 255, 0],
                motion: true,
                pulse: [false; 2],
            };
            mix.merge(&mut game, true, [0; 4], now);
            assert_eq!(game.trigger_mode, [3, 0]);
            assert_eq!(game.trigger[0], [15, 40, 18]);
            peak = peak.max(game.levels[2]);
        }
        assert!(peak > 0);
    }
    #[test]
    fn feedback_order_signature_and_expiry() {
        let mut frame = [0u8; 25];
        frame[..8].copy_from_slice(&200u64.to_le_bytes());
        frame[8..14].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        assert!(decode(frame, 200).is_err());
        frame[22..24].copy_from_slice(b"B2");
        assert!(decode(frame, 200).is_err());
        frame[14..22].copy_from_slice(&[1, 8, 80, 0, 2, 0, 10, 50]);
        let out = decode(frame, 319).unwrap();
        assert_eq!(out.trigger_mode, [1, 2]);
        assert_eq!(out.trigger, [[8, 80, 0], [0, 10, 50]]);
        frame[16] = 81;
        assert!(decode(frame, 200).is_err());
        frame[16] = 80;
        frame[14..18].copy_from_slice(&[3, 20, 64, 13]);
        let step = decode(frame, 319).unwrap();
        assert_eq!(step.trigger_mode, [3, 2]);
        assert_eq!(step.trigger[0], [20, 64, 13]);
        frame[14..18].copy_from_slice(&[1, 8, 80, 0]);
        assert_eq!(decode(frame, 319).unwrap().levels, [1, 2, 3, 4, 5, 6]);
        assert!(decode(frame, 199).is_err());
        assert!(decode(frame, 320).is_err());
    }

    #[test]
    fn feedback_neutral_is_valid_and_bad_trigger_commands_are_rejected() {
        let now = 1000u64;
        let mut frame = [0u8; 25];
        frame[..8].copy_from_slice(&now.to_le_bytes());
        frame[22..24].copy_from_slice(b"B2");
        let neutral = decode(frame, now).unwrap();
        assert_eq!(neutral.levels, [0; 6]);
        assert_eq!(neutral.trigger, [[0; 3]; 2]);
        assert!(!neutral.motion);

        frame[8..14].copy_from_slice(&[0, 0, 0, 0, 5, 0]);
        frame[14] = 1;
        frame[16] = 1;
        assert!(decode(frame, now).is_ok());
        for (index, value) in [(14, 4), (16, 81), (17, 64)] {
            let original = frame[index];
            frame[index] = value;
            assert!(decode(frame, now).is_err(), "index {index} value {value}");
            frame[index] = original;
        }
        frame[16] = 0;
        assert!(decode(frame, now).is_err());
        frame[16] = 1;
        frame[14] = 2;
        frame[17] = 0;
        assert!(decode(frame, now).is_err());
        frame[14] = 0;
        assert!(decode(frame, now).is_err());
        frame[8..14].fill(0);
        assert!(decode(frame, now).is_ok());
        frame[24] = 1;
        assert!(decode(frame, now).unwrap().motion);
    }

    // Run the actual producer and consumer budgets with independent clocks.
    #[test]
    fn separate_poll_clocks_keep_regular_bursts_and_bound_overload() {
        let t = Instant::now();
        for length in [20u64, 40, 50, 56, 60, 68, 80] {
            let mut lost = 0;
            let mut missed_runs = 0;
            let mut peak = 0;
            for seed in 0..32u32 {
                let mut s = seed;
                let mut next_pub = 0u64;
                let mut next_poll = 0u64;
                let mut producer = pulse::PulseBudget::default();
                let mut consumer = PulseLimits::default();
                let mut level = false;
                let mut delivered = false;
                let mut heard = false;
                let mut misses = 0;
                let mut rolling = [0; 1000];
                let mut active = 0;
                for ms in 0..10000u64 {
                    if ms % 100 == 0 {
                        heard = false;
                    }
                    let now = t + Duration::from_millis(ms);
                    if ms == next_pub {
                        level = producer.allow(now, ms % 100 < length, Duration::from_millis(48));
                        next_pub += 4;
                    }
                    if ms == next_poll {
                        let mut out = Output {
                            levels: [1, 2, 3, 4, if level { 255 } else { 0 }, 255],
                            trigger_mode: [if level { 2 } else { 0 }, 1],
                            trigger: [[0, 40, 20], [0, 50, 0]],
                            motion: false,
                            pulse: [false; 2],
                        };
                        consumer.apply(&mut out, now);
                        assert_eq!(out.trigger_mode[1], 1);
                        delivered = out.trigger_mode[0] == 2;
                        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                        next_poll += 4 + (s >> 31) as u64;
                    }
                    if ms % 100 < length && delivered {
                        heard = true;
                    }
                    if ms % 100 == 99 && !heard {
                        misses += 1;
                    }
                    let idx = ms as usize % 1000;
                    active -= rolling[idx];
                    rolling[idx] = u32::from(delivered);
                    active += rolling[idx];
                    peak = peak.max(active);
                    assert!(active <= 650);
                }
                if misses > 0 {
                    missed_runs += 1;
                }
                lost += misses;
            }
            println!(
                "PROBE ms_on={length}/100 dropped={lost}/3200 affected={missed_runs}/32 worst={peak}ms"
            );
            if length <= 60 {
                assert_eq!(lost, 0);
            } else {
                assert_eq!(missed_runs, 32);
                assert!(lost < 1600, "overload must recover during repeated bursts");
            }
        }
    }

    fn parse_hex(text: &str) -> [u8; 64] {
        let mut packet = [0u8; 64];
        let bytes: Vec<u8> = text
            .split_whitespace()
            .map(|part| u8::from_str_radix(part, 16).unwrap())
            .collect();
        packet[..bytes.len()].copy_from_slice(&bytes);
        packet
    }

    fn packet_index(packet: &[u8; 64]) -> usize {
        match packet[1] {
            0x76 => (packet[3] - 4) as usize,
            0x16 => 2,
            0x56 => 3 + packet[2] as usize,
            other => panic!("unexpected opcode {other:02X}"),
        }
    }

    #[test]
    fn out_01_matrix_vectors_match_routed_packets() {
        use crate::capability;
        use serde_json::Value;
        let oracle: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/fixtures/dualsense-auto-routing.matrix.json"
        )))
        .unwrap();
        let vectors = oracle["vectors"].as_array().unwrap();
        assert_eq!(vectors.len(), 12);
        for vector in vectors {
            let id = vector["id"].as_str().unwrap();
            let pid = u16::from_str_radix(vector["pid"].as_str().unwrap(), 16).unwrap();
            let entry = capability::lookup(pid).unwrap();
            let p1 = vector["p1"].as_bool().unwrap_or(false);
            let game_owns = vector["gameOwns"].as_bool().unwrap();
            let game_levels: [u8; 6] = vector["gameLevels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u8)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            let raw = &vector["raw"];
            let raw = [
                0,
                0,
                raw[0].as_u64().unwrap() as u8,
                raw[1].as_u64().unwrap() as u8,
            ];
            let side = |name: &str| -> [u8; 4] {
                vector
                    .get(name)
                    .and_then(|v| v.as_array())
                    .map(|values| {
                        values
                            .iter()
                            .map(|v| v.as_u64().unwrap() as u8)
                            .collect::<Vec<_>>()
                            .try_into()
                            .unwrap()
                    })
                    .unwrap_or([0; 4])
            };
            let left = side("left");
            let right = side("right");
            let mut out = Output {
                levels: game_levels,
                trigger: [[left[1], left[2], left[3]], [right[1], right[2], right[3]]],
                trigger_mode: [left[0], right[0]],
                motion: false,
                pulse: [false; 2],
            };
            let now = Instant::now();
            let mix = vector.get("audioLevels").map(|levels| {
                let levels: [u8; 6] = levels
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_u64().unwrap() as u8)
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap();
                let mix = AudioMix::test_mix(entry.policy);
                mix.publish(levels, [[0; 3]; 2], [false; 2], now);
                mix
            });
            route_output(
                Some(entry.policy),
                p1,
                &mut out,
                mix.as_ref(),
                None,
                game_owns,
                raw,
                now,
            );
            let mut motors = super::super::native::NativeMotors::test_motors(pid, true);
            motors
                .drive_bridge_at(out.levels, out.trigger, out.trigger_mode, now)
                .unwrap();
            let recorded = motors.recorded();
            let expected = vector["expectedPrefixes"].as_object().unwrap();
            let mut seen = Vec::new();
            for packet in recorded {
                let index = packet_index(packet);
                assert!(
                    entry.policy.report_indices().contains(&index),
                    "{id}: index {index} not allowed"
                );
                assert!(
                    entry.policy.allows_opcode(packet[1]),
                    "{id}: opcode {:02X} not allowed",
                    packet[1]
                );
                seen.push(index);
                let expected = expected
                    .get(&index.to_string())
                    .unwrap_or_else(|| panic!("{id}: no expected packet for index {index}"));
                assert_eq!(
                    *packet,
                    parse_hex(expected.as_str().unwrap()),
                    "{id}: index {index}"
                );
            }
            let mut expected_indices: Vec<usize> =
                expected.keys().map(|key| key.parse().unwrap()).collect();
            expected_indices.sort();
            seen.sort();
            assert_eq!(seen, expected_indices, "{id}: packet set");
        }
    }

    #[test]
    fn out_02_age_boundary_future_ticks_and_policy_clipping() {
        let mut frame = [0u8; 25];
        frame[..8].copy_from_slice(&200u64.to_le_bytes());
        frame[22..24].copy_from_slice(b"B2");
        assert!(decode(frame, 319).is_ok(), "119 ms frame is valid");
        assert!(decode(frame, 320).is_err(), "120 ms frame expires");
        assert!(decode(frame, 199).is_err(), "future tick is rejected");
        assert!(decode(frame, 200).is_ok());

        // Legal but unsupported output is clipped to zero later.
        let now = Instant::now();
        let mut r4_p0 = Output {
            levels: [0, 0, 30, 40, 255, 0],
            trigger: [[0, 40, 12], [0; 3]],
            trigger_mode: [2, 0],
            motion: true,
            pulse: [false; 2],
        };
        let (_, owns) = route_output(
            Some(Policy::R4),
            false,
            &mut r4_p0,
            None,
            None,
            true,
            [0, 0, 128, 0],
            now,
        );
        assert!(!owns);
        assert_eq!(r4_p0.levels, [0, 0, 30, 40, 0, 0]);
        assert_eq!(r4_p0.trigger_mode, [0, 0]);
        assert!(!r4_p0.motion);

        let mut g4 = Output {
            levels: [255, 255, 30, 40, 255, 255],
            trigger: [[0, 40, 12], [0, 40, 12]],
            trigger_mode: [2, 2],
            motion: true,
            pulse: [false; 2],
        };
        let mix = AudioMix::test_mix(Policy::G4);
        mix.publish([255; 6], [[2, 40, 12]; 2], [false; 2], now);
        route_output(
            Some(Policy::G4),
            false,
            &mut g4,
            Some(&mix),
            None,
            true,
            [0, 0, 255, 255],
            now,
        );
        assert_eq!(g4.levels, [0, 0, 255, 255, 0, 0]);
        assert_eq!(g4.trigger_mode, [0, 0]);
        assert!(!g4.motion);

        let mut f4 = Output {
            levels: [255, 255, 30, 40, 0, 0],
            trigger: [[0; 3]; 2],
            trigger_mode: [0, 0],
            motion: true,
            pulse: [false; 2],
        };
        let mix = AudioMix::test_mix(Policy::F4);
        mix.publish([255, 255, 60, 10, 0, 0], [[0; 3]; 2], [false; 2], now);
        route_output(
            Some(Policy::F4),
            false,
            &mut f4,
            Some(&mix),
            None,
            false,
            [0, 0, 0, 0],
            now,
        );
        assert_eq!(f4.levels, [0, 0, 60, 40, 0, 0]);
        assert!(!f4.motion);
    }

    #[test]
    fn mix_01_ownership_switch_and_audio_expiry_keep_current_source_only() {
        let t = Instant::now();
        let mix = AudioMix::test_mix(Policy::R4);
        mix.publish([0, 0, 60, 10, 12, 24], [[0; 3]; 2], [false; 2], t);
        let game = || Output {
            levels: [0, 0, 30, 40, 255, 0],
            trigger: [[0, 40, 12], [0; 3]],
            trigger_mode: [2, 0],
            motion: false,
            pulse: [false; 2],
        };
        let mut out = game();
        route_output(
            Some(Policy::R4),
            true,
            &mut out,
            Some(&mix),
            None,
            true,
            [0, 0, 128, 0],
            t,
        );
        assert_eq!(out.levels, [0, 0, 60, 40, 48, 0]);
        // Handoff to audio rejects the pre-handoff sample until a fresh one arrives.
        let mut out = game();
        route_output(
            Some(Policy::R4),
            true,
            &mut out,
            Some(&mix),
            None,
            false,
            [0, 0, 128, 0],
            t + Duration::from_millis(4),
        );
        assert_eq!(out.levels, [0, 0, 60, 40, 0, 0]);
        let fresh = t + Duration::from_millis(4);
        mix.publish([0, 0, 60, 10, 12, 24], [[0; 3]; 2], [false; 2], fresh);
        let mut out = game();
        route_output(
            Some(Policy::R4),
            true,
            &mut out,
            Some(&mix),
            None,
            false,
            [0, 0, 128, 0],
            fresh,
        );
        assert_eq!(out.levels, [0, 0, 60, 40, 12, 24]);
        assert_eq!(out.trigger_mode, [2, 2]);
        // After 120 ms the audio sample contributes nothing; fresh game grips stay.
        let mut out = game();
        route_output(
            Some(Policy::R4),
            true,
            &mut out,
            Some(&mix),
            None,
            false,
            [0, 0, 0, 0],
            fresh + Duration::from_millis(120),
        );
        assert_eq!(out.levels, [0, 0, 30, 40, 0, 0]);
        assert_eq!(out.trigger_mode, [0, 0]);
    }

    #[test]
    fn mix_02_r4_rolling_budget_holds_across_sources_and_modes() {
        use std::collections::VecDeque;
        let t = Instant::now();
        let mix = AudioMix::test_mix(Policy::R4);
        let mut limits = PulseLimits::default();
        let mut rolling = [VecDeque::new(), VecDeque::new()];
        for ms in (0..10_000u64).step_by(4) {
            let now = t + Duration::from_millis(ms);
            let audio_phase = (2000..4000).contains(&ms);
            if audio_phase {
                mix.publish([0, 0, 60, 10, 200, 200], [[0; 3]; 2], [false; 2], now);
            }
            let mut out = Output {
                levels: [0, 0, 30, 40, 255, 255],
                trigger: [[0, 40, 12], [0, 40, 12]],
                trigger_mode: [2, 2],
                motion: false,
                pulse: [false; 2],
            };
            if (4000..6000).contains(&ms) {
                out.trigger[0][2] = 40 + ((ms / 400) % 2) as u8 * 20;
                out.trigger[1] = [0; 3];
                out.trigger_mode[1] = 0;
                out.levels[5] = 0;
            }
            let (_, _) = route_output(
                Some(Policy::R4),
                true,
                &mut out,
                if audio_phase { Some(&mix) } else { None },
                Some(&mut limits),
                !audio_phase,
                [0, 0, 255, 255],
                now,
            );
            for side in 0..2 {
                let active = out.levels[4 + side] > 0;
                rolling[side].push_back((ms, active));
                while rolling[side]
                    .front()
                    .is_some_and(|(at, _)| ms.saturating_sub(*at) >= 1000)
                {
                    rolling[side].pop_front();
                }
                let active_ms =
                    rolling[side].iter().filter(|(_, active)| *active).count() as u64 * 4;
                assert!(active_ms <= 650, "side {side} ms {ms} active {active_ms}ms");
                if active {}
            }
        }
        // A continuous request that exhausted its budget does not resume on its own.
        let t = Instant::now();
        let mut limits = PulseLimits::default();
        for ms in (0..2000u64).step_by(4) {
            let now = t + Duration::from_millis(ms);
            let mut out = Output {
                levels: [0, 0, 0, 0, 255, 0],
                trigger: [[0, 40, 12], [0; 3]],
                trigger_mode: [2, 0],
                motion: false,
                pulse: [false; 2],
            };
            route_output(
                Some(Policy::R4),
                true,
                &mut out,
                None,
                Some(&mut limits),
                true,
                [0, 0, 255, 0],
                now,
            );
            if ms > 700 && out.levels[4] > 0 {
                panic!("blocked continuous request resumed at {ms}ms");
            }
        }
    }

    #[test]
    fn out_03_r4_pulse_conversion_sides_release_and_audio_passthrough() {
        let t = Instant::now();
        let mut out = Output {
            levels: [0, 0, 30, 40, 0, 255],
            trigger: [[0; 3], [0, 80, 12]],
            trigger_mode: [0, 2],
            motion: false,
            pulse: [false; 2],
        };
        route_output(
            Some(Policy::R4),
            true,
            &mut out,
            None,
            None,
            true,
            [0, 0, 0, 255],
            t,
        );
        assert_eq!(out.levels, [0, 0, 30, 40, 0, 96]);
        assert!(out.pulse == [false, true]);
        let mut out = Output {
            levels: [0, 0, 30, 40, 0, 255],
            trigger: [[0; 3], [0, 80, 12]],
            trigger_mode: [0, 2],
            motion: false,
            pulse: [false; 2],
        };
        route_output(
            Some(Policy::R4),
            true,
            &mut out,
            None,
            None,
            true,
            [0, 0, 0, 0],
            t,
        );
        assert_eq!(out.levels[5], 0);
        assert_eq!(out.pulse, [false, false]);
        for mode in [1, 3] {
            let mut out = Output {
                levels: [0, 0, 30, 40, 255, 0],
                trigger: [[0, 40, 12], [0; 3]],
                trigger_mode: [mode, 0],
                motion: false,
                pulse: [false; 2],
            };
            route_output(
                Some(Policy::R4),
                true,
                &mut out,
                None,
                None,
                true,
                [0, 0, 128, 0],
                t,
            );
            assert_eq!(out.levels[4], 0);
        }
        let mix = AudioMix::test_mix(Policy::R4);
        mix.publish([0, 0, 30, 40, 200, 10], [[0; 3]; 2], [false; 2], t);
        let mut out = Output::default();
        route_output(
            Some(Policy::R4),
            false,
            &mut out,
            Some(&mix),
            None,
            false,
            [0, 0, 255, 255],
            t,
        );
        assert_eq!(out.levels[4..], [200, 10]);
    }

    #[test]
    fn out_01_every_pid_max_injection_stays_inside_policy() {
        use crate::capability;
        for entry in capability::capabilities() {
            let now = Instant::now();
            let mut out = Output {
                levels: [255; 6],
                trigger: [[0, 80, 12], [0, 80, 12]],
                trigger_mode: [2, 2],
                motion: true,
                pulse: [false; 2],
            };
            route_output(
                Some(entry.policy),
                false,
                &mut out,
                None,
                None,
                true,
                [0, 0, 255, 255],
                now,
            );
            let mut motors = super::super::native::NativeMotors::test_motors(entry.pid, true);
            motors
                .drive_bridge_at(out.levels, out.trigger, out.trigger_mode, now)
                .unwrap();
            let _ = motors.finish_at(now + Duration::from_millis(1));
            for packet in motors.recorded() {
                assert_eq!(packet[0], 2);
                assert!(entry.policy.allows_opcode(packet[1]));
                let index = packet_index(packet);
                assert!(entry.policy.report_indices().contains(&index));
                if entry.policy == Policy::R4 {
                    // P0 R4 never turns the injected game level=255 into full rumble.
                    assert_eq!(&packet[4..6], &[0, 0], "{:04X}", entry.pid);
                }
                if entry.policy == Policy::G4 {
                    assert_eq!(&packet[4..6], &[0, 0]);
                }
                if entry.policy.game_force() && packet[1] == 0x16 {
                    assert_eq!(&packet[4..6], &[0, 0]);
                }
                let end = match packet[1] {
                    0x76 => 5,
                    0x16 => 6,
                    0x56 => 8,
                    _ => unreachable!(),
                };
                assert!(packet[end..].iter().all(|byte| *byte == 0));
            }
        }
    }

    #[test]
    fn r3_audio_trigger_handoff_restores_dynamic_mask_for_s6_and_f4() {
        use crate::protocol::Settings;
        for policy in [Policy::S6, Policy::F4] {
            let t = Instant::now();
            let mix = AudioMix::test_mix(policy);
            let fresh_settings = || Settings {
                enabled: [true; 6],
                ..Default::default()
            };
            // Before any merge the game owns triggers: DSP masks them.
            let mut settings = fresh_settings();
            mix.input(&mut settings);
            assert_eq!(settings.enabled[4..], [false, false]);
            assert_eq!(settings.enabled[..2], [policy.shoulders(); 2]);

            // Game owns triggers: audio samples still drive grips/shoulders only.
            let mut out = Output {
                levels: [1, 2, 30, 40, 255, 0],
                trigger: [[0, 40, 12], [0; 3]],
                trigger_mode: [2, 0],
                motion: false,
                pulse: [false; 2],
            };
            mix.publish([10, 20, 60, 10, 90, 80], [[0; 3]; 2], [false; 2], t);
            route_output(
                Some(policy),
                false,
                &mut out,
                Some(&mix),
                None,
                true,
                [0, 0, 128, 0],
                t,
            );
            assert_eq!(out.levels[2..4], [60, 40]);
            assert_eq!(out.levels[4..], [255, 0]);
            let mut settings = fresh_settings();
            mix.input(&mut settings);
            assert_eq!(settings.enabled[4..], [false, false]);

            // Handoff to audio: pre-handoff sample must not replay, new sample drives.
            let handoff = t + Duration::from_millis(4);
            let mut out = Output {
                levels: [1, 2, 30, 40, 255, 0],
                trigger: [[0, 40, 12], [0; 3]],
                trigger_mode: [2, 0],
                motion: false,
                pulse: [false; 2],
            };
            route_output(
                Some(policy),
                false,
                &mut out,
                Some(&mix),
                None,
                false,
                [0, 0, 128, 0],
                handoff,
            );
            assert_eq!(out.levels[4..], [0, 0]);
            let mut settings = fresh_settings();
            mix.input(&mut settings);
            assert_eq!(settings.enabled[4..], [true, true]);
            let fresh = handoff + Duration::from_millis(4);
            mix.publish([10, 20, 60, 10, 90, 80], [[0; 3]; 2], [false; 2], fresh);
            let mut out = Output {
                levels: [0, 0, 30, 40, 0, 0],
                ..Output::default()
            };
            route_output(
                Some(policy),
                false,
                &mut out,
                Some(&mix),
                None,
                false,
                [0, 0, 0, 0],
                fresh,
            );
            assert_eq!(out.levels[2..], [60, 40, 90, 80]);

            // Hand back to game and release again: old samples still cannot replay.
            let mut out = Output::default();
            route_output(
                Some(policy),
                false,
                &mut out,
                Some(&mix),
                None,
                true,
                [0, 0, 0, 0],
                fresh + Duration::from_millis(1),
            );
            let mut settings = fresh_settings();
            mix.input(&mut settings);
            assert_eq!(settings.enabled[4..], [false, false]);
            let second = fresh + Duration::from_millis(2);
            let mut out = Output::default();
            route_output(
                Some(policy),
                false,
                &mut out,
                Some(&mix),
                None,
                false,
                [0, 0, 0, 0],
                second,
            );
            assert_eq!(out.levels[4..], [0, 0]);
            mix.publish([10, 20, 60, 10, 90, 80], [[0; 3]; 2], [false; 2], second);
            let mut out = Output {
                levels: [0, 0, 30, 40, 0, 0],
                ..Output::default()
            };
            route_output(
                Some(policy),
                false,
                &mut out,
                Some(&mix),
                None,
                false,
                [0, 0, 0, 0],
                second,
            );
            assert_eq!(out.levels[4..], [90, 80]);
        }
    }

    #[test]
    fn r5_error_codes_are_controlled_and_never_echo_raw_paths() {
        for (text, code) in [
            ("NATIVE_HID_WRITE_TIMEOUT", "hid_write_error"),
            ("NATIVE_HID_SHORT_REPORT", "hid_write_error"),
            ("NATIVE_HID_CANCEL_UNCONFIRMED", "hid_cancel_unconfirmed"),
            ("Missing or stale bridge feedback", "stale_feedback"),
            ("Invalid bridge trigger command", "invalid_trigger"),
            ("Bridge feedback lock timed out", "lock_timeout"),
            ("Native HID policy violation", "policy_violation"),
            ("Invalid native bridge target", "invalid_target"),
            ("Native controller identity changed", "identity_changed"),
            (
                "Native HID output interface mismatch",
                "hid_interface_error",
            ),
            ("Unsupported native motor product", "unsupported_product"),
            (r"C:\Users\secret\file not found", "worker_error"),
        ] {
            assert_eq!(error_code(text), code, "{text}");
        }
        assert_eq!(format_target([1, 2, 3, 4, 5, 6]), "1,2,3,4,5,6");
    }
}
