use super::{
    Result,
    audio::{Capture, Com, ProcessTarget},
    ipc::Session,
    native::NativeMotors,
    xinput::Motors,
};
use crate::{adaptive::AdaptiveDsp, protocol::Settings, rhythm::RhythmDsp};
use std::time::{Duration, Instant};

enum OutputDsp {
    Rhythm(Box<RhythmDsp>),
    Adaptive(AdaptiveDsp),
}

impl OutputDsp {
    fn new(rate: u32, adaptive: bool) -> Self {
        if adaptive {
            Self::Adaptive(AdaptiveDsp::new(rate))
        } else {
            Self::Rhythm(Box::new(RhythmDsp::new(rate)))
        }
    }

    fn configure(&mut self, settings: &Settings) {
        if let Self::Rhythm(dsp) = self {
            dsp.tuning = settings.channels;
            dsp.enabled = settings.enabled;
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
                std::array::from_fn(|index| {
                    if settings.enabled[index] {
                        (levels[index] * settings.channels[index].gain * 255.0)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    } else {
                        0
                    }
                })
            }
        }
    }

    fn level(&self) -> u8 {
        match self {
            Self::Rhythm(dsp) => dsp.level(),
            Self::Adaptive(dsp) => dsp.level(),
        }
    }
}

pub fn run(
    name: &str,
    parent: u32,
    product: u16,
    path: &str,
    dry_run: bool,
    source: Option<&str>,
) -> Result<()> {
    let mut session = Session::open(name, parent)?;
    let _com = Com::initialize()?;
    let target = source.map(ProcessTarget::open).transpose()?;
    let input = Motors::open(product).ok();
    let mut motors = if dry_run {
        None
    } else {
        Some(NativeMotors::open(path, product)?)
    };
    let mut generation = 0;
    while !session.wait_for_stop(0)? {
        let retry_until =
            (target.is_none() || generation > 0).then(|| Instant::now() + Duration::from_secs(5));
        let Some(capture) = super::open_capture(&session, retry_until, target.as_ref())? else {
            break;
        };
        generation += 1;
        println!(
            "AUDIO_ENDPOINT {generation}\t{}\t{}",
            super::field(&capture.id),
            super::field(&capture.name)
        );
        println!("READY");
        let mut dsp = OutputDsp::new(capture.rate(), target.is_some());
        let mut report = Instant::now();
        let mut rate = report;
        let mut endpoint = report;
        let mut last_audio = None;
        let mut last_dsp_tick = report;
        while !session.wait_for_stop(5)? {
            let now = Instant::now();
            if target.as_ref().is_some_and(ProcessTarget::exited) {
                return Err("AUDIO_PROCESS_EXITED".into());
            }
            let settings = session.settings(0)?;
            if target.is_none()
                && last_audio
                    .is_some_and(|last| now.duration_since(last) >= Duration::from_millis(100))
            {
                dsp = OutputDsp::new(capture.rate(), target.is_some());
                last_audio = None;
            }
            dsp.configure(&settings);
            let gain = settings.playback_gain(generation);
            match capture.drain(|frame| dsp.push(frame, gain)) {
                Ok(true) => {
                    last_audio = Some(now);
                    last_dsp_tick = now;
                }
                Ok(false)
                    if target.is_some()
                        && last_audio.is_none_or(|last| {
                            now.duration_since(last) >= Duration::from_millis(20)
                        }) =>
                {
                    // A paused stream can stop supplying buffers. Decay the tail and
                    // adapt toward silence without losing the next impact to calibration.
                    let elapsed = now
                        .duration_since(last_dsp_tick)
                        .min(Duration::from_millis(100));
                    let frames = (elapsed.as_secs_f64() * f64::from(capture.rate())) as u32;
                    for _ in 0..frames {
                        dsp.push([0.0; 2], gain);
                    }
                    last_dsp_tick = now;
                }
                Ok(false) => {}
                Err(error) => {
                    println!("AUDIO_CAPTURE_ERROR {error}");
                    println!("AUDIO_RECONNECT");
                    break;
                }
            }
            let mut output = if target.is_some() || last_audio.is_some() {
                dsp.output(&settings)
            } else {
                [0; 6]
            };
            let needs_buttons = settings
                .press_only
                .iter()
                .take(if target.is_some() { 4 } else { 6 })
                .any(|&value| value);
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
            if target.is_none() && now.duration_since(endpoint) >= Duration::from_secs(1) {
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
