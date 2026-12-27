// SPDX-License-Identifier: GPL-3.0-only
use super::{Result, ipc::Session, native::NativeMotors, pulse};
use std::time::{Duration, Instant};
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

fn decode(frame: [u8; 25], now: u64) -> Result<Output> {
    let sent = u64::from_le_bytes(frame[..8].try_into().unwrap());
    if frame[22..24] != *b"B2" || now.wrapping_sub(sent) >= 120 {
        return Err("Missing or stale bridge feedback".into());
    }
    let mut out = Output {
        motion: frame[24] == 1,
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
            let mut out = decode(frame, unsafe { GetTickCount64() })?;
            if session.wait_for_stop(0)? {
                break;
            }
            if let Some(limits) = &mut limits {
                limits.apply(&mut out, Instant::now());
            }
            if let Some(m) = &mut motors {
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
    result?;
    println!("FEEDBACK_CLOSED v1");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
