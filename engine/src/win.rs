// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
// Only periodic telemetry is lossy. Keep control messages on the same FIFO
// across reconnects so stale levels cannot follow a new endpoint.
macro_rules! telemetry {
    ($($arg:tt)*) => { crate::win::report::level(format!($($arg)*)) };
}
mod adapter;
mod apex_provider_core;
mod apex_provider_host;
mod apex_ring;
mod audio;
mod bridge;
mod direct_grip;
mod direct_vendor;
mod ds_usb;
mod flydigi_direct;
#[cfg(test)]
mod flydigi_force;
mod flydigi_front;
mod flydigi_mock;
mod flydigi_raw;
mod forza;
mod forza_telemetry;
mod hid_output;
mod ipc;
mod native;
mod perf;
mod pulse;
mod report;
mod rhythm_worker;
mod xinput;

use std::{
    error::Error,
    time::{Duration, Instant},
};

use crate::dsp::{GripDsp, Suppression, percent};
use audio::{Capture, Com};
use ipc::Session;
use xinput::Motors;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const POLL_MS: u32 = 10;
const REPORT_PERIOD: Duration = Duration::from_millis(75);
const MAX_AUDIO_GAP: Duration = Duration::from_millis(crate::dsp::GRIP_RELEASE_MS);
const ENDPOINT_CHECK_PERIOD: Duration = Duration::from_secs(1);
const RECONNECT_LIMIT: Duration = Duration::from_secs(5);

pub fn run() -> Result<()> {
    let result = dispatch();
    report::flush();
    result
}

fn product(text: &str) -> Result<u16> {
    crate::capability::parse_pid(text).ok_or_else(|| "Invalid product id".into())
}

fn dispatch() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [cmd, game, parent] = args.as_slice()
        && cmd == "--apex-provider-host"
    {
        return apex_provider_host::run(game, parent);
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-ds-mock-v1")
    {
        return match args.as_slice() {
            [_, name, parent, parent_birth, token, flag]
                if flag == "--confirm-mock-only" =>
            {
                flydigi_mock::run(
                    name,
                    parent.parse()?,
                    parent_birth.parse()?,
                    u64::from_str_radix(token, 16)?,
                )
            }
            _ => Err(
                "Usage: bt-haptics-engine --flydigi-ds-mock-v1 NAME PARENT_PID PARENT_BIRTH TOKEN_HEX --confirm-mock-only"
                    .into(),
            ),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-direct-grip-v1")
    {
        return match args.as_slice() {
            [_, name, parent, product, path, container, lease_name, token, parent_birth] => {
                let token = u64::from_str_radix(token, 16)?;
                let parent_birth = parent_birth.parse::<u64>()?;
                flydigi_direct::run(
                    name,
                    parent.parse()?,
                    self::product(product)?,
                    path,
                    container,
                    lease_name,
                    token,
                    parent_birth,
                    flydigi_direct::FlydigiSource::System,
                )
            }
            _ => Err(
                "Usage: bt-haptics-engine --flydigi-direct-grip-v1 NAME PARENT_PID PRODUCT_ID PATH CONTAINER LEASE_NAME TOKEN_HEX PARENT_BIRTH"
                    .into(),
            ),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-direct-grip-v2")
    {
        return match args.as_slice() {
            [_, name, parent, product, path, container, lease_name, token, parent_birth, source, rest @ ..] => {
                let source = match (source.as_str(), rest) {
                    ("system", []) => flydigi_direct::FlydigiSource::System,
                    ("process", [id]) if !id.is_empty() => {
                        flydigi_direct::FlydigiSource::Process((*id).to_owned())
                    }
                    ("rear", [id, mask]) if !id.is_empty() => {
                        let mask = u32::from_str_radix(mask.trim_start_matches("0x"), 16)?;
                        flydigi_direct::FlydigiSource::Rear((*id).to_owned(), mask)
                    }
                    ("telemetry",[format,port,sender_port])=>flydigi_direct::FlydigiSource::Telemetry(
                        forza_telemetry::Format::from_id(format).ok_or("Explicit telemetry format required")?,port.parse()?,sender_port.parse()?
                    ),
                    ("apex-ring", [name, pid, creation])
                        if name.starts_with(r"Local\") && !name.is_empty() =>
                    {
                        flydigi_direct::FlydigiSource::ApexRing(
                            (*name).to_owned(),
                            pid.parse()?,
                            creation.parse()?,
                        )
                    }
                    _ => return Err("Invalid Flydigi source arguments".into()),
                };
                flydigi_direct::run(
                    name,
                    parent.parse()?,
                    self::product(product)?,
                    path,
                    container,
                    lease_name,
                    u64::from_str_radix(token, 16)?,
                    parent_birth.parse()?,
                    source,
                )
            }
            _ => Err(
                "Usage: bt-haptics-engine --flydigi-direct-grip-v2 NAME PARENT_PID PRODUCT_ID PATH CONTAINER LEASE_NAME TOKEN_HEX PARENT_BIRTH system|process TARGET|rear ENDPOINT MASK"
                    .into(),
            ),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-process-capture-diagnostic-v1")
    {
        #[cfg(not(feature = "lab-receiver-grip"))]
        return Err("Flydigi process capture diagnostic is disabled in production".into());
        #[cfg(feature="lab-receiver-grip")]
        return match args.as_slice(){
            [_,identity,confirm] if confirm=="--confirm-process-metadata-only"=>{
                audio::process_diagnostic::run(identity)
            },
            _=>Err("Usage: --flydigi-process-capture-diagnostic-v1 PID:BIRTH --confirm-process-metadata-only (30s, no hardware or recording)".into()),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--self-test-wireless-host-monitor-v1")
    {
        #[cfg(not(feature = "lab-receiver-grip"))]
        return Err("Wireless host IPC software fixture is disabled in production".into());
        #[cfg(feature="lab-receiver-grip")]
        return match args.as_slice(){
            [_,name,parent,lease_name,token,parent_birth,mode] if matches!(mode.as_str(),"normal"|"failure"|"daily-normal"|"daily-failure")=>{
                // Only the synthetic route, no product/path/transport/audio
                // argument exists here. Real hardware entry is separate.
                flydigi_direct::receiver_host_ipc_software_test(name,parent.parse()?,lease_name,u64::from_str_radix(token,16)?,parent_birth.parse()?,mode)
            },
            _=>Err("Usage: --self-test-wireless-host-monitor-v1 NAME PARENT_PID LEASE_NAME TOKEN_HEX PARENT_BIRTH normal|failure|daily-normal|daily-failure (software only)".into()),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-receiver-grip-v1")
    {
        #[cfg(not(feature = "lab-receiver-grip"))]
        return Err("Wireless continuous validation is disabled in production".into());
        #[cfg(feature = "lab-receiver-grip")]
        {
            if args.get(1).is_some_and(|arg| arg == "--software-self-test") && args.len() == 2 {
                return direct_vendor::receiver_grip::continuous_software_self_test();
            }
            return match args.as_slice(){
                [_,name,parent,product,path,mapped,container,lease_name,token,parent_birth,confirm,source,rest @ ..]
                    if confirm=="--confirm-wireless-continuous-validation" => {
                    let source=match (source.as_str(),rest){
                        ("system",[])=>flydigi_direct::FlydigiSource::System,
                        ("process",[id]) if !id.is_empty()=>flydigi_direct::FlydigiSource::Process(id.clone()),
                        _=>return Err("Wireless validation requires explicit system or process audio".into()),
                    };
                    flydigi_direct::run_receiver(name,parent.parse()?,self::product(product)?,path,mapped,container,
                        lease_name,u64::from_str_radix(token,16)?,parent_birth.parse()?,source,flydigi_direct::ReceiverPolicy::Validation30s)
                },
                _=>Err("Usage: --flydigi-receiver-grip-v1 NAME PARENT_PID PRODUCT_ID VENDOR_PATH MAPPED_IG_PATH CONTAINER LEASE_NAME TOKEN_HEX PARENT_BIRTH --confirm-wireless-continuous-validation system|process TARGET".into()),
            };
        }
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-receiver-process-grip-v1")
    {
        #[cfg(not(all(feature = "receiver-runtime", not(feature = "lab-receiver-grip"))))]
        return Err("Wireless daily process output is disabled in this build; only the separate receiver-runtime candidate enables it".into());
        #[cfg(all(feature = "receiver-runtime", not(feature = "lab-receiver-grip")))]
        return match args.as_slice() {
            [_, name, parent, product, path, mapped, container, lease_name, token, parent_birth, confirm, identity]
                if confirm == "--confirm-wireless-process-session-v1" =>
            {
                // Marker is compiled exclusively into the daily candidate.
                // The exact process/lease guard below precedes any hardware IO.
                report::control("FLYDIGI_RECEIVER_PROCESS_RUNTIME_BUILD_V1".into())?;
                flydigi_direct::run_receiver(
                    name, parent.parse()?, self::product(product)?, path, mapped, container,
                    lease_name, u64::from_str_radix(token, 16)?, parent_birth.parse()?,
                    flydigi_direct::FlydigiSource::Process(identity.clone()),
                    flydigi_direct::ReceiverPolicy::DailyProcess15m,
                )
            }
            _ => Err("Usage: --flydigi-receiver-process-grip-v1 NAME PARENT_PID PRODUCT_ID VENDOR_PATH MAPPED_IG_PATH CONTAINER LEASE_NAME TOKEN_HEX PARENT_BIRTH --confirm-wireless-process-session-v1 PID:BIRTH".into()),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-grip-preflight-v1")
    {
        return match args.as_slice() {
            [_, path, container] => direct_vendor::preflight_cli(path, container),
            _ => Err("Usage: bt-haptics-engine --flydigi-grip-preflight-v1 <exact-hid-path> <container-hex>".into()),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-raw-observation-probe-v1")
    {
        #[cfg(not(feature = "lab-raw-probe"))]
        return Err(
            "Real raw observation probe is disabled in this build; it requires an explicit --features lab-raw-probe build and separate hardware authorization."
                .into(),
        );
        #[cfg(feature = "lab-raw-probe")]
        return match args.as_slice() {
            [_, path, container, flag] if flag == "--confirm-raw-observation" => {
                flydigi_raw::run_cli(path, container)
            }
            _ => Err(
                "Usage: bt-haptics-engine --flydigi-raw-observation-probe-v1 <exact-hid-path> <container-hex> --confirm-raw-observation"
                    .into(),
            ),
        };
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-receiver-grip-probe-v1")
    {
        #[cfg(not(feature = "lab-receiver-grip"))]
        return Err("Wireless grip validation is disabled in production; requires the separate lab-receiver-grip build and explicit physical-test authorization.".into());
        #[cfg(feature = "lab-receiver-grip")]
        return direct_vendor::receiver_grip::cli(&args[1..]);
    }
    if args
        .first()
        .is_some_and(|arg| arg == "--flydigi-grip-probe-v1")
    {
        return match args.as_slice() {
            [_, path, container, flag] if flag == "--confirm-wired-low-pulse" => {
                direct_vendor::run_cli(path, container)
            }
            _ => Err(
                "Usage: bt-haptics-engine --flydigi-grip-probe-v1 <exact-hid-path> <container-hex> --confirm-wired-low-pulse".into(),
            ),
        };
    }
    if let [cmd, path, mode] = args.as_slice()
        && cmd == "--ds-usb-v1"
    {
        return ds_usb::run(path, mode);
    }
    if let [cmd, mode] = args.as_slice()
        && cmd == "--replay"
    {
        return rhythm_worker::replay(mode);
    }
    if let [command, signal] = args.as_slice()
        && command == "--preview"
    {
        return rhythm_worker::preview(signal);
    }
    if args.as_slice() == ["--device-layouts"] {
        native::list_layouts();
        return Ok(());
    }
    if args.as_slice() == ["--default-playback"] {
        let _com = Com::initialize()?;
        if let Some(name) = audio::default_endpoint_name()? {
            println!("{name}");
        }
        return Ok(());
    }
    if args.as_slice() == ["--audio-processes"] {
        let _com = Com::initialize()?;
        for (id, pid, name) in audio::list_processes()? {
            println!("{id}\t{pid}\t{}", field(&name));
        }
        return Ok(());
    }
    if args.as_slice() == ["--audio-rear-endpoints"] {
        let _com = Com::initialize()?;
        for endpoint in audio::list_rear_endpoints()? {
            println!(
                "{}\t0x{:08x}\t{}\t{}",
                field(&endpoint.id),
                endpoint.mask,
                endpoint.rate,
                field(&endpoint.name)
            );
        }
        return Ok(());
    }
    if args.as_slice() == ["--list-render-formats"] {
        let _com = Com::initialize()?;
        return audio::list_render_formats();
    }
    if let [command, endpoint_id, seconds] = args.as_slice()
        && command == "--ds5-pcm-probe"
    {
        let _com = Com::initialize()?;
        return audio::probe_ds5_pcm(endpoint_id, seconds.parse()?);
    }
    if let [command, path, product, channel] = args.as_slice()
        && command == "--motor-test"
    {
        return native::test(path, self::product(product)?, channel.parse()?);
    }
    let [command, name, parent, product, path, extra @ ..] = args.as_slice() else {
        return Err("Usage: bt-haptics-engine --studio-calibration MAP PARENT_PID PRODUCT_ID PATH [--dry-run]".into());
    };
    if command == "--bridge-feedback-v2" && extra.is_empty() {
        return bridge::run(name, parent.parse()?, self::product(product)?, path);
    }
    if command == "--studio-calibration" && extra.first().is_some_and(|x| x == "--native-forza") {
        let [_, format, port, sender] = extra else {
            return Err("Explicit Forza format/port required".into());
        };
        let format =
            forza_telemetry::Format::from_id(format).ok_or("Explicit Forza format required")?;
        let port = port.parse::<u16>()?;
        let sender = sender.parse::<u16>()?;
        if port < 1024
            || matches!(format, forza_telemetry::Format::Horizon6Dash324)
                && (5200..=5300).contains(&port)
        {
            return Err("Invalid Forza port".into());
        }
        return rhythm_worker::run_forza_source(
            name,
            parent.parse()?,
            self::product(product)?,
            path,
            format,
            port,
            sender,
        );
    }
    if command == "--studio-calibration" && extra == ["--forza-horizon-5"] {
        return rhythm_worker::run_forza(name, parent.parse()?, self::product(product)?, path);
    }
    if command == "--studio-calibration"
        && extra.first().is_some_and(|x| {
            matches!(
                x.as_str(),
                "--native-rhythm" | "--adaptive-process" | "--native-rear" | "--native-apex-ring"
            )
        })
    {
        use rhythm_worker::NativePcm;
        let (source, flags) = match extra {
            [mode, id, flags @ ..] if mode == "--adaptive-process" => {
                (NativePcm::Process(id), flags)
            }
            [mode, id, mask, flags @ ..] if mode == "--native-rear" => {
                let mask = u32::from_str_radix(mask, 16)?;
                if id.is_empty()
                    || id.len() > 256
                    || !id.bytes().all(|b| b.is_ascii_graphic())
                    || !matches!(mask, 0x33 | 0x603)
                {
                    return Err("NATIVE_PCM_REAR".into());
                }
                (NativePcm::Rear(id, mask), flags)
            }
            [mode, name, pid, birth, flags @ ..] if mode == "--native-apex-ring" => {
                let pid = pid.parse::<u32>()?;
                let birth = birth.parse::<u64>()?;
                if pid == 0 || birth == 0 || !apex_ring::valid_mapping_name(name) {
                    return Err("NATIVE_PCM_RING".into());
                }
                (NativePcm::Ring(name, pid, birth), flags)
            }
            [mode, flag, id, flags @ ..]
                if mode == "--native-rhythm" && flag == "--native-endpoint" =>
            {
                if !audio::valid_endpoint_id(id) {
                    return Err("NATIVE_PCM_ENDPOINT".into());
                }
                (NativePcm::Endpoint(id), flags)
            }
            [mode, flags @ ..] if mode == "--native-rhythm" => (NativePcm::System, flags),
            _ => return Err("Missing native PCM source target".into()),
        };
        let dry_run = match flags {
            [] => false,
            [flag] if flag == "--dry-run" => true,
            _ => return Err("Unknown rhythm worker arguments".into()),
        };
        return rhythm_worker::run_source(
            name,
            parent.parse()?,
            self::product(product)?,
            path,
            dry_run,
            source,
            None,
        );
    }
    if command == "--studio-calibration" && extra.first().is_some_and(|x| x == "--flydigi-grip") {
        // Retired experimental slot-output route. Reject all variants before
        // any COM, process, session, device or generic North fallback.
        return Err("FLYDIGI_OUTPUT_UNVERIFIED: retired XInput worker; use the explicitly authorized wired direct-HID route".into());
    }
    let (dry_run, endpoint) = match extra {
        [] => (false, None),
        [flag] if flag == "--dry-run" => (true, None),
        [flag, id] if flag == "--audio-endpoint" => (false, Some(id.as_str())),
        [flag, id, dry] if flag == "--audio-endpoint" && dry == "--dry-run" => {
            (true, Some(id.as_str()))
        }
        _ => return Err("Unknown worker arguments".into()),
    };
    if command != "--studio-calibration" {
        return Err("Unknown worker command".into());
    }
    let mut session = Session::open(name, parent.parse()?)?;
    let product = self::product(product)?;
    let _com = Com::initialize()?;
    if let Some(id) = endpoint {
        if !audio::valid_endpoint_id(id) {
            return Err("Invalid playback endpoint".into());
        }
        Capture::validate_endpoint(id)?;
    }
    let mut motors = if dry_run {
        None
    } else {
        Some(Motors::open(product)?)
    };
    let mut generation = 0_i32;
    let mut reconnect_until = None;
    let Some(settings) = session.startup_settings()? else {
        return Ok(());
    };
    if settings.needs_compatibility_worker {
        return Err("RUST_COMPATIBILITY_REQUIRED".into());
    }

    while !session.wait_for_stop(0)? {
        let Some(capture) = open_capture(&session, reconnect_until, None, endpoint)? else {
            break;
        };
        generation = generation.saturating_add(1);
        crate::win::report::control(format!(
            "AUDIO_ENDPOINT {generation}\t{}\t{}",
            field(&capture.id),
            field(&capture.name)
        ))?;
        crate::win::report::control("READY".into())?;

        let mut dsp = GripDsp::new(capture.rate());
        let mut filter = Suppression::new(capture.rate());
        let mut now = Instant::now();
        let mut endpoint_check = now + ENDPOINT_CHECK_PERIOD;
        let stable_at = now + RECONNECT_LIMIT;
        let mut report_at = now;
        let mut last_audio = None;
        let mut rate_started = now;
        if let Some(motors) = &mut motors {
            motors.take_successful_writes();
        }

        crate::win::report::control(format!(
            "AUDIO_WAKE {}",
            if capture.ready_event.is_some() {
                "event"
            } else {
                "timer"
            }
        ))?;
        while !session.wait_for_audio_or_stop(capture.ready_event.as_ref(), POLL_MS)? {
            now = Instant::now();
            if now >= stable_at {
                reconnect_until = None;
            }
            let settings = session.settings(0)?;
            if settings.needs_compatibility_worker {
                return Err("RUST_COMPATIBILITY_REQUIRED".into());
            }
            let input_gain = settings.playback_gain(generation, dry_run);
            match capture.drain(|frame| dsp.push(filter.apply(frame, &settings), input_gain)) {
                Ok(true) => last_audio = Some(now),
                Ok(false) => {
                    if last_audio.is_some_and(|last| now.duration_since(last) >= MAX_AUDIO_GAP) {
                        dsp = GripDsp::new(capture.rate());
                        filter = Suppression::new(capture.rate());
                        last_audio = None;
                    }
                }
                Err(error) => {
                    crate::win::report::control(format!("AUDIO_CAPTURE_ERROR {error}"))?;
                    break;
                }
            }
            if now >= endpoint_check {
                endpoint_check = now + ENDPOINT_CHECK_PERIOD;
                if endpoint.is_none()
                    && Capture::default_endpoint_id().is_ok_and(|id| id != capture.id)
                {
                    break;
                }
                if let Some(id) = endpoint
                    && Capture::validate_endpoint(id).is_err()
                {
                    break;
                }
            }
            let output = settings.grip_enabled.then(|| dsp.output(settings.grip));
            let bound = match &mut motors {
                Some(motors) => motors.drive(output)?,
                None => false,
            };
            let measured_at = Instant::now();
            let elapsed = measured_at.duration_since(rate_started);
            if elapsed >= Duration::from_secs(1) {
                if let Some(motors) = &mut motors {
                    let hz = motors.take_successful_writes() as f64 / elapsed.as_secs_f64();
                    telemetry!("OUTPUT_RATE {hz:.1}");
                }
                rate_started = measured_at;
            }
            if now >= report_at {
                report_at = now + REPORT_PERIOD;
                let [left, right] = if bound || dry_run {
                    output.unwrap_or_default()
                } else {
                    [0; 2]
                };
                telemetry!(
                    "STUDIO {} {} 0 0 {} {} 0 0 0 0",
                    u8::from(bound),
                    dsp.level(),
                    percent(f32::from(left) / f32::from(u16::MAX)),
                    percent(f32::from(right) / f32::from(u16::MAX)),
                );
            }
        }

        if let Some(motors) = &mut motors {
            motors.silence()?;
        }
        if !wait_for_reconnect(&session, &mut reconnect_until)? {
            break;
        }
    }
    Ok(())
}

// Reopening a stream that immediately fails must not renew the retry window.
// Each worker clears its deadline only after a stable period of capture.
fn wait_for_reconnect(session: &Session, deadline: &mut Option<Instant>) -> Result<bool> {
    if session.wait_for_stop(0)? {
        return Ok(false);
    }
    let now = Instant::now();
    if now >= *deadline.get_or_insert(now + RECONNECT_LIMIT) {
        return Err("Windows playback could not be restored".into());
    }
    crate::win::report::control("AUDIO_RECONNECT".into())?;
    Ok(!session.wait_for_stop(250)?)
}

fn open_capture(
    session: &Session,
    reconnect_until: Option<Instant>,
    target: Option<&audio::ProcessTarget>,
    endpoint: Option<&str>,
) -> Result<Option<Capture>> {
    if target.is_some() && endpoint.is_some() {
        return Err("Audio process and playback endpoint targets are mutually exclusive".into());
    }
    loop {
        if target.is_some_and(audio::ProcessTarget::exited) {
            return Err("AUDIO_PROCESS_EXITED".into());
        }
        let opened = match (target, endpoint) {
            (Some(target), None) => Capture::start_process(target),
            (None, Some(id)) => Capture::start_endpoint(id),
            (None, None) => Capture::start(),
            (Some(_), Some(_)) => unreachable!("rejected above"),
        };
        match opened {
            Ok(capture) => return Ok(Some(capture)),
            Err(error) if reconnect_until.is_none_or(|until| Instant::now() >= until) => {
                return Err(error);
            }
            Err(_) if session.wait_for_stop(250)? => return Ok(None),
            Err(_) => {}
        }
    }
}

fn field(text: &str) -> String {
    text.replace(['\r', '\n', '\t'], " ")
}
