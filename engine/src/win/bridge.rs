// SPDX-License-Identifier: GPL-3.0-only
use super::{Result, ipc::Session, native::NativeMotors};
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
    let valid_target = matches!(product, 0x5173 | 0x5174 | 0x518a..=0x518d | 0x519b..=0x519e)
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
            let out = decode(frame, unsafe { GetTickCount64() })?;
            if session.wait_for_stop(0)? {
                break;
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
        m.silence()?;
    }
    result?;
    println!("FEEDBACK_CLOSED v1");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
