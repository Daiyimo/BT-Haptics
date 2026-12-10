use super::{
    Result,
    audio::{Capture, Com},
    ipc::Session,
    native::NativeMotors,
    xinput::Motors,
};
use crate::rhythm::RhythmDsp;
use std::time::{Duration, Instant};

pub fn run(name: &str, parent: u32, product: u16, path: &str, dry_run: bool) -> Result<()> {
    let mut session = Session::open(name, parent)?;
    let _com = Com::initialize()?;
    let input = Motors::open(product).ok();
    let mut motors = if dry_run {
        None
    } else {
        Some(NativeMotors::open(path, product)?)
    };
    let mut generation = 0;
    while !session.wait_for_stop(0)? {
        let Some(capture) =
            super::open_capture(&session, Some(Instant::now() + Duration::from_secs(5)))?
        else {
            break;
        };
        generation += 1;
        println!(
            "AUDIO_ENDPOINT {generation}\t{}\t{}",
            super::field(&capture.id),
            super::field(&capture.name)
        );
        println!("READY");
        let mut dsp = RhythmDsp::new(capture.rate());
        let mut report = Instant::now();
        let mut rate = report;
        let mut endpoint = report;
        let mut last_audio = report;
        while !session.wait_for_stop(5)? {
            let now = Instant::now();
            let settings = session.settings(0)?;
            if now.duration_since(last_audio) >= Duration::from_millis(100) {
                dsp = RhythmDsp::new(capture.rate());
            }
            dsp.tuning = settings.channels;
            dsp.enabled = settings.enabled;
            match capture.drain(|frame| dsp.push(frame, settings.playback_gain(generation))) {
                Ok(true) => last_audio = now,
                Ok(false) => {}
                Err(error) => {
                    println!("AUDIO_CAPTURE_ERROR {error}");
                    println!("AUDIO_RECONNECT");
                    break;
                }
            }
            let mut output = if now.duration_since(last_audio) < Duration::from_millis(100) {
                dsp.output()
            } else {
                [0; 6]
            };
            let needs_buttons = settings.press_only.iter().any(|&value| value);
            let buttons = if needs_buttons {
                input.as_ref().and_then(Motors::read_buttons)
            } else {
                None
            };
            let bound = !needs_buttons || buttons.is_some();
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
                        *level = 0;
                    }
                }
            }
            for side in 0..2 {
                if settings.trigger[side][1] == 0 {
                    output[4 + side] = 0;
                }
            }
            if let Some(motors) = &mut motors {
                motors.drive(output, settings.trigger)?;
            }
            if now.duration_since(rate) >= Duration::from_secs(1) {
                if let Some(motors) = &mut motors {
                    println!(
                        "OUTPUT_RATE {:.1}",
                        motors.take_writes() as f64 / now.duration_since(rate).as_secs_f64()
                    );
                }
                rate = now;
            }
            if now.duration_since(report) >= Duration::from_millis(30) {
                let values = output.map(|x| (u32::from(x) * 100 + 127) / 255);
                println!(
                    "STUDIO {} {} {} {} {} {} {} {} {} {}",
                    u8::from(bound),
                    dsp.level(),
                    values[0],
                    values[1],
                    values[2],
                    values[3],
                    values[4],
                    values[5],
                    if output[4] > 0 { 2 } else { 0 },
                    if output[5] > 0 { 2 } else { 0 }
                );
                report = now;
            }
            if now.duration_since(endpoint) >= Duration::from_secs(1) {
                endpoint = now;
                if Capture::default_endpoint_id().is_ok_and(|id| id != capture.id) {
                    println!("AUDIO_RECONNECT");
                    break;
                }
            }
        }
        if let Some(motors) = &mut motors {
            motors.silence()?;
        }
    }
    Ok(())
}
