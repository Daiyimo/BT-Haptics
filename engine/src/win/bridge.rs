// SPDX-License-Identifier: GPL-3.0-only
use super::{Result, ipc::Session, native::NativeMotors, pulse};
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
}

impl AudioMix {
    fn start(name: String, parent: u32, product: u16) -> Self {
        let audio = Self::default();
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
        };
        self.0.lock().unwrap_or_else(|e| e.into_inner()).latest = Some((now, sample));
    }
    pub(super) fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).latest = None;
    }

    pub(super) fn input(&self, settings: &mut crate::protocol::Settings) -> (u16, [u8; 2]) {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Mask before DSP priority mixing so an inaudible trigger cannot
        // duck the grips or shoulders while the game controls both triggers.
        if state.audio_triggers_since.is_none() {
            settings.enabled[4..].fill(false);
        }
        state.buttons
    }

    fn merge(&self, out: &mut Output, ds_triggers: bool, raw: [u8; 4], now: Instant) -> bool {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.buttons = (u16::from_le_bytes([raw[0], raw[1]]), [raw[2], raw[3]]);
        let changed = state.audio_triggers_since.is_none() != ds_triggers;
        if changed {
            state.audio_triggers_since = (!ds_triggers).then_some(now);
        }
        let Some((at, sample)) = &state.latest else {
            return changed;
        };
        if now.duration_since(*at) >= Duration::from_millis(120) {
            return changed;
        }
        for i in 0..4 {
            out.levels[i] = out.levels[i].max(sample.levels[i]);
        }
        if state.audio_triggers_since.is_some_and(|start| *at >= start) {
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
            let pulse = out.trigger_mode[side] == 2;
            if !budget.allow(now, pulse, MARGIN) && pulse {
                out.levels[4 + side] = 0;
                out.trigger_mode[side] = 0;
                out.trigger[side] = [0; 3];
            }
        }
    }
}

fn mix_and_limit(
    out: &mut Output,
    audio: Option<&AudioMix>,
    limits: Option<&mut PulseLimits>,
    ds: bool,
    raw: [u8; 4],
    now: Instant,
) -> bool {
    let switched = audio.is_some_and(|mix| mix.merge(out, ds, raw, now));
    // Charge the source actually driving each motor, across handoffs.
    if let Some(limits) = limits {
        limits.apply(out, now);
    }
    switched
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

pub(super) fn run(name: &str, parent: u32, product: u16, path: &str) -> Result<()> {
    let dry_run = path == "-" && product == 0;
    let valid_target = super::native::supports_bridge(product)
        && path
            .to_ascii_lowercase()
            .starts_with(&format!(r"\\?\hid#vid_20bc&pid_{product:04x}"));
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
        Some(NativeMotors::open(path, product)?)
    };
    if let Some(m) = &mut motors {
        m.silence()?;
    }
    session.write_u64(ACK_OFFSET, unsafe { GetTickCount64() })?;
    session.write_u64(ACK_SEQUENCE_OFFSET, 0)?;
    println!("FEEDBACK_READY v1");
    let audio = if dry_run {
        None
    } else {
        std::env::var("BT_DS_AUDIO_MAP")
            .ok()
            .map(|name| AudioMix::start(name, parent, product))
    };
    let mut next_motion = 0;
    let mut limits =
        pulse::enabled(std::env::var("BT_PULSE_GUARD").ok().as_deref()).then(PulseLimits::default);
    let result = (|| -> Result<()> {
        while !session.wait_for_stop(4)? {
            let packet = session
                .read_locked::<56>(20)?
                .ok_or("Bridge feedback lock timed out")?;
            let frame: [u8; 25] = packet[..25].try_into().unwrap();
            let request = u64::from_le_bytes(
                packet[REQUEST_SEQUENCE_OFFSET..REQUEST_SEQUENCE_OFFSET + 8]
                    .try_into()
                    .unwrap(),
            );
            if session.wait_for_stop(0)? {
                break;
            }
            let mut out = decode(frame, unsafe { GetTickCount64() })?;
            let switched = mix_and_limit(
                &mut out,
                audio.as_ref(),
                limits.as_mut(),
                frame[24] & 2 != 0,
                packet[25..29].try_into().unwrap(),
                Instant::now(),
            );
            if let Some(m) = &mut motors {
                if switched {
                    m.trigger_handoff();
                }
                m.drive_modes(out.levels, out.trigger, out.trigger_mode)?;
                let now = unsafe { GetTickCount64() };
                if out.motion && now >= next_motion {
                    m.query_motion()?;
                    next_motion = now + 25;
                }
            } else if out.levels != [0; 6] {
                println!("SAMPLE {:?}", out.levels);
            }
            session.write_u64(ACK_OFFSET, unsafe { GetTickCount64() })?;
            session.write_u64(ACK_SEQUENCE_OFFSET, request)?;
        }
        Ok(())
    })();
    if let Some(m) = &mut motors {
        m.finish()?;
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
}
