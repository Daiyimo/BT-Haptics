// SPDX-License-Identifier: GPL-3.0-only
use crate::{
    Result,
    capability::{self, Policy},
    feedback::Lightbar,
    input::{Controller, Mapper, Pad},
    ipc::{Cadence, Handle, Mapping, Timing, cleanup, ticks},
    isolation::Guard,
    motion::Motion,
    output::Output,
    viiper::Viiper,
};
use std::{
    io::{self, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

const INVALID: &str = "Invalid managed loopback arguments.";

fn validate_target(
    text: &str,
    path: &str,
    isolated: bool,
) -> Result<(u16, capability::Capability)> {
    let Some(product) = capability::parse_pid(text) else {
        return Err(INVALID.into());
    };
    let Some(capability) = capability::lookup(product) else {
        return Err("Invalid native bridge target".into());
    };
    if !capability::valid_target_path(path, product) {
        return Err("Invalid native bridge target".into());
    }
    if isolated && !capability.isolation_capable() {
        return Err("isolation_unsupported: 当前设备不支持实体手柄隔离，请关闭隔离后重试。".into());
    }
    Ok((product, capability))
}

fn effective_game_triggers(policy: Policy, p1_open: bool, owns: bool) -> bool {
    owns && (policy.game_force() || (policy.game_pulse_candidate() && p1_open))
}

fn valid_map(name: &str, native: bool) -> bool {
    let prefix = if native {
        r"Local\BTHaptics.DsNative.v1."
    } else {
        r"Local\BTHaptics.DsLoopback.v1."
    };
    name.strip_prefix(prefix)
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn live(lease: u32, now: u32) -> bool {
    now.wrapping_sub(lease) < 1500
}
fn stop_feedback<T>(
    primary: Result<T>,
    mut output: impl FnMut() -> Result<()>,
    mut motion: impl FnMut() -> Result<()>,
) -> Result<T> {
    let result = cleanup(primary, output());
    cleanup(result, motion())
}

struct Host {
    parent: Handle,
    game: Option<Handle>,
    settings: Mapping<32>,
}
impl Host {
    fn requested(&self) -> Result<bool> {
        if !self.parent.alive() {
            return Err("BTH_LOOPBACK_PARENT_LOST".into());
        }
        if self.game.as_ref().is_some_and(|game| !game.alive()) {
            return Ok(false);
        }
        if self.settings.read(0) != 0 {
            return Ok(false);
        }
        // Read the lease before sampling time, including across tick rollovers.
        if !live(self.settings.read(24) as u32, ticks() as u32) {
            return Err("BTH_LOOPBACK_LEASE_EXPIRED".into());
        }
        Ok(true)
    }
}

struct Native<'a> {
    pad: Controller,
    slot: u32,
    product: u16,
    path: &'a str,
    mapper: Mapper,
    policy: Policy,
    p1_open: bool,
}
impl Native<'_> {
    fn wait_for_pad(&mut self, host: &Host) -> Result<()> {
        let start = Instant::now();
        while host.requested()? {
            match self.pad.unique() {
                Ok(slot) => {
                    self.slot = slot;
                    break;
                }
                Err(_) if start.elapsed() < Duration::from_secs(4) => {
                    thread::sleep(Duration::from_millis(100))
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

fn game_identity(value: &str) -> Result<(u32, u64)> {
    let (pid, birth) = value.split_once(':').ok_or(INVALID)?;
    if value.len() > 32 || !pid.bytes().chain(birth.bytes()).all(|c| c.is_ascii_digit()) {
        return Err(INVALID.into());
    }
    let pid = pid.parse::<u32>().ok().filter(|x| *x > 0).ok_or(INVALID)?;
    let birth = birth
        .parse::<u64>()
        .ok()
        .filter(|x| *x > 0)
        .ok_or(INVALID)?;
    Ok((pid, birth))
}
pub fn run(args: &[&str]) -> Result<()> {
    fn option<'a>(args: &[&'a str], name: &str) -> Result<(Vec<&'a str>, Option<&'a str>)> {
        let mut rest = Vec::new();
        let mut value = None;
        let mut it = args.iter().copied();
        while let Some(arg) = it.next() {
            if arg == name {
                if value.is_some() {
                    return Err(INVALID.into());
                }
                value = Some(
                    it.next()
                        .filter(|v| !v.starts_with("--") && !v.is_empty())
                        .ok_or(INVALID)?,
                );
            } else {
                rest.push(arg);
            }
        }
        Ok((rest, value))
    }
    let (args, data_dir) = option(args, "--data-dir")?;
    let (args, sticks) = option(&args, "--sticks")?;
    let (args, game) = option(&args, "--game-process")?;
    if game.is_some() && args.first() != Some(&"--web-native-v1") {
        return Err(INVALID.into());
    }
    let sticks = sticks.filter(|_| args.first() == Some(&"--web-native-v1"));
    let args = args.as_slice();
    let &[mode, name, pid, birth, library, ref rest @ ..] = args else {
        return Err(INVALID.into());
    };
    let (engine, target, isolate) = match (mode, rest) {
        ("--web-loopback-v1", [engine]) => (*engine, None, None),
        ("--web-native-v1", [product, path, engine]) => (*engine, Some((*product, *path)), None),
        (
            "--web-native-v1",
            [
                product,
                path,
                engine,
                opt @ ("--isolate" | "--isolate-cycle"),
            ],
        ) => (
            *engine,
            Some((*product, *path)),
            Some(*opt == "--isolate-cycle"),
        ),
        _ => return Err(INVALID.into()),
    };
    if !valid_map(name, target.is_some())
        || !pid.bytes().chain(birth.bytes()).all(|c| c.is_ascii_digit())
        || !Path::new(library).is_absolute()
    {
        return Err(INVALID.into());
    }
    let pid = pid.parse::<i32>().ok().filter(|&n| n > 0).ok_or(INVALID)?;
    let birth = birth.parse::<i64>().map_err(|_| INVALID)?;
    let mapper = Mapper::new(sticks)?;
    let host = Host {
        parent: Handle::host(pid as u32, birth as u64)?,
        game: game
            .map(|id| -> Result<Handle> {
                let (pid, birth) = game_identity(id)?;
                let handle = Handle::host(pid, birth).map_err(|_| "BTH_LOOPBACK_GAME_IDENTITY")?;
                if !handle.alive() {
                    return Err("BTH_LOOPBACK_GAME_EXITED".into());
                }
                Ok(handle)
            })
            .transpose()?,
        settings: Mapping::open(name)?,
    };
    let mut guard = None;
    let result = (|| -> Result<()> {
        if !host.requested()? {
            return Ok(());
        }
        let mut native = if let Some((text, path)) = target {
            let (product, capability) = validate_target(text, path, isolate.is_some())?;
            let pad = Controller::open(product)?;
            let slot = pad.unique()?;
            let mut device = Native {
                pad,
                slot,
                product,
                path,
                mapper,
                policy: capability.policy,
                p1_open: capability::pulse_emulation_enabled(product),
            };
            if let Some(cycle) = isolate {
                let pid = format!("{product:04X}");
                guard = Some(Guard::start(&pid, path, engine, cycle, data_dir)?);
                device.wait_for_pad(&host)?;
            }
            Some(device)
        } else {
            None
        };
        if !host.requested()? {
            return Ok(());
        }
        let Some(mut bridge) = Viiper::start(library, Some(engine), native.is_some(), || {
            host.requested().unwrap_or(false)
        })?
        else {
            if host.requested()? {
                return Err("桥接启动已取消。".into());
            }
            return Ok(());
        };
        if let Some(device) = &native {
            bridge
                .feedback
                .configure_bridge(device.policy, device.p1_open);
        }
        let result = stream(&host, &mut bridge, native.as_mut(), guard.as_mut(), engine);
        cleanup(result, bridge.stop())
    })();
    cleanup(result, guard.map_or(Ok(()), |mut g| g.close()))?;
    if host.game.as_ref().is_some_and(|game| !game.alive()) {
        writeln!(io::stdout(), "BTH_LOOPBACK_GAME_EXITED v1")?;
    }
    writeln!(io::stdout(), "BTH_LOOPBACK_CLOSED v1")?;
    Ok(())
}

fn stream(
    host: &Host,
    bridge: &mut Viiper,
    mut native: Option<&mut Native>,
    mut guard: Option<&mut Guard>,
    engine: &str,
) -> Result<()> {
    let neutral = Pad::default().report();
    let diag = std::env::var("BT_HAPTICS_DIAGNOSTICS").as_deref() == Ok("1");
    let first_triggers = native.as_ref().is_some_and(|device| {
        effective_game_triggers(device.policy, device.p1_open, host.settings.read(20) == 1)
    });
    // An already-enabled game can send a one-shot effect on the first reply.
    if !host.requested()? {
        return Ok(());
    }
    bridge.send_gated(&neutral, first_triggers)?;
    let mut motion = None;
    let mut output = None;
    let result = (|| -> Result<()> {
        if !host.requested()? {
            return Ok(());
        }
        if let Some(device) = &native {
            output = Some(Output::start(engine, device.product, device.path)?);
            if device.policy.motion_capable() {
                motion = Some(Motion::new(device.path));
            }
        }
        if diag && let Some(device) = &native {
            writeln!(
                io::stdout(),
                "BRIDGE_POLICY v1 pid={:04X} policy={} p1={} isolate={}",
                device.product,
                device.policy.as_str(),
                u8::from(device.p1_open),
                u8::from(guard.is_some())
            )?;
        }
        if !host.requested()? {
            return Ok(());
        }
        writeln!(io::stdout(), "BTH_LOOPBACK_READY v1")?;
        let mut cadence = native.is_some().then(Cadence::start);
        let mut started = ticks();
        let mut next_pulse = started + 300;
        let mut sent = 0u64;
        let mut previous = None;
        let mut period = Timing::default();
        let mut motion_live = false;
        // Preview is status only. Never send profile data to the motor worker.
        let preview = native
            .as_ref()
            .is_some_and(|d| matches!(d.product, 0x5173 | 0x5174));
        let mut shown = Lightbar::None;
        let mut next_color = started;
        let (mut raw_n, mut map_n, mut ok_n, mut err_n, mut max_send_us) =
            (0u64, 0u64, 0u64, 0u64, 0u64);
        let (mut raw_total, mut map_total, mut ok_total, mut err_total) = (0u64, 0u64, 0u64, 0u64);
        let mut last_raw: Option<(u16, u8, u8)> = None;
        let mut last_keys: Option<(u16, bool)> = None;
        let mut diag_effective = false;
        while host.requested()? {
            if let (Some(device), Some(output)) = (&mut native, &mut output) {
                let now = Instant::now();
                let dt = previous.replace(now).map_or(0., |last| {
                    let dt = now.duration_since(last);
                    period.add(dt);
                    dt.as_secs_f64()
                });
                let raw = device.pad.read(device.slot)?;
                raw_n += 1;
                raw_total += 1;
                if diag {
                    let (buttons, lt, rt) = raw.signature();
                    let edge = (buttons, u8::from(lt > 0), u8::from(rt > 0));
                    if last_raw != Some(edge) {
                        last_raw = Some(edge);
                        writeln!(
                            io::stdout(),
                            "INPUT_EDGE v1 kind=raw seq={raw_total} keys={buttons:04X} lt={lt} rt={rt}"
                        )?;
                    }
                }
                let flags = host.settings.read(28);
                bridge.feedback.set_native_priority(flags & 4 != 0);
                let owns_bit = host.settings.read(20) == 1;
                let triggers = effective_game_triggers(device.policy, device.p1_open, owns_bit);
                let mut report = device.mapper.map(raw, dt, flags & 1 != 0);
                map_n += 1;
                map_total += 1;
                let motion_request = flags & 2 != 0 && device.policy.motion_capable();
                if diag && !diag_effective {
                    diag_effective = true;
                    writeln!(
                        io::stdout(),
                        "BRIDGE_EFFECTIVE v1 touch={} motion={} game_triggers={} owns_bit={}",
                        u8::from(flags & 1 != 0),
                        u8::from(motion_request),
                        u8::from(triggers),
                        u8::from(owns_bit)
                    )?;
                    if owns_bit && !triggers {
                        let reason = if device.policy == Policy::G4 {
                            "g4_no_game_triggers"
                        } else if device.policy == Policy::R4 && !device.p1_open {
                            "r4_p1_closed"
                        } else {
                            "disabled"
                        };
                        writeln!(io::stdout(), "BRIDGE_REJECT v1 reason={reason}")?;
                    }
                }
                motion_live = motion_request
                    && motion
                        .as_mut()
                        .is_some_and(|motion| motion.apply(&mut report));
                let keys = (u16::from_le_bytes([report[7], report[8]]), report[13] != 0);
                let mapped_edge = diag && last_keys != Some(keys);
                if mapped_edge {
                    last_keys = Some(keys);
                    writeln!(
                        io::stdout(),
                        "INPUT_EDGE v1 kind=mapped seq={map_total} raw_seq={raw_total} keys={:04X} touch={}",
                        keys.0,
                        u8::from(keys.1)
                    )?;
                }
                let send_started = Instant::now();
                if let Err(error) = bridge.send_gated(&report, triggers) {
                    err_n += 1;
                    err_total += 1;
                    if diag {
                        writeln!(
                            io::stdout(),
                            "INPUT_EDGE v1 kind=submitted seq={err_total} mapped_seq={map_total} ok=0"
                        )?;
                        writeln!(
                            io::stdout(),
                            "INPUT_DIAG v1 raw={raw_n} map={map_n} ok={ok_n} err={err_n} max_us={max_send_us} raw_seq={raw_total} map_seq={map_total} ok_seq={ok_total} err_seq={err_total}"
                        )?;
                    }
                    return Err(error);
                }
                max_send_us = max_send_us.max(send_started.elapsed().as_micros() as u64);
                ok_n += 1;
                ok_total += 1;
                sent += 1;
                if mapped_edge {
                    writeln!(
                        io::stdout(),
                        "INPUT_EDGE v1 kind=submitted seq={ok_total} mapped_seq={map_total} ok=1"
                    )?;
                }
                let gains = std::array::from_fn(|i| host.settings.read(4 + i * 4));
                // The ASB exchange above can block; an exited bound game must
                // not publish its stale mechanical/PCM/rumble response.
                if !host.requested()? {
                    break;
                }
                output.send(
                    &mut bridge.feedback,
                    gains,
                    triggers,
                    raw.signature(),
                    motion_request,
                )?;
                output.check_alive()?;
            }
            let now = ticks();
            if preview && !diag && now >= next_color && bridge.feedback.lightbar() != shown {
                shown = bridge.feedback.lightbar();
                if let Some(line) = bridge.feedback.lightbar_line(Instant::now(), true) {
                    writeln!(io::stdout(), "{line}")?;
                }
                next_color = now + 100;
            }
            if now >= next_pulse {
                if native.is_none() {
                    bridge.send_gated(&neutral, false)?
                }
                if let Some(guard) = &mut guard {
                    guard.check()?
                }
                writeln!(io::stdout(), "BTH_LOOPBACK_PULSE v1")?;
                if let Some(out) = &output {
                    writeln!(io::stdout(), "{}", out.telemetry(motion_live))?;
                }
                let now_instant = Instant::now();
                if let Some(line) = bridge.feedback.lightbar_line(now_instant, false) {
                    writeln!(io::stdout(), "{line}")?;
                }
                if let Some(line) = bridge.feedback.diag_line(now_instant) {
                    writeln!(io::stdout(), "{line}")?;
                }
                next_pulse = now + 300;
                if native.is_some() && now - started >= 1000 {
                    writeln!(
                        io::stdout(),
                        "INPUT_RATE elapsed_ms={} ds_writes={sent} {}",
                        now - started,
                        period.fields("loop_period")
                    )?;
                    started = now;
                    sent = 0;
                    if diag {
                        writeln!(
                            io::stdout(),
                            "INPUT_DIAG v1 raw={raw_n} map={map_n} ok={ok_n} err={err_n} max_us={max_send_us} raw_seq={raw_total} map_seq={map_total} ok_seq={ok_total} err_seq={err_total}"
                        )?;
                        raw_n = 0;
                        map_n = 0;
                        ok_n = 0;
                        err_n = 0;
                        max_send_us = 0;
                    }
                }
            }
            if let Some(cadence) = &mut cadence {
                let deadline = bridge.feedback.pulse_deadline();
                cadence.next(deadline)
            } else {
                thread::sleep(Duration::from_millis(20))
            }
        }
        Ok(())
    })();
    let result = stop_feedback(
        result,
        || output.as_mut().map_or(Ok(()), |o| o.close()),
        || motion.as_mut().map_or(Ok(()), |m| m.close()),
    );
    cleanup(result, bridge.send_gated(&neutral, false))
}

#[test]
fn lease_and_map() {
    assert!(live(u32::MAX - 3, 10));
    assert!(!live(100, 99));
    assert!(!live(200, 1700));
    assert!(live(200, 1699));
    let name = r"Local\BTHaptics.DsNative.v1.0123456789abcdef0123456789abcdef";
    assert!(valid_map(name, true));
    assert!(!valid_map(name, false));
    assert!(!valid_map(&name[1..], true));
}
#[test]
fn feedback_stops_before_motion_and_keeps_both_cleanup_errors() {
    use std::cell::RefCell;
    let order = RefCell::new(Vec::new());
    let result: Result<()> = stop_feedback(
        Ok(()),
        || {
            order.borrow_mut().push("output");
            Err("output cleanup failed".into())
        },
        || {
            order.borrow_mut().push("motion");
            Err("motion cleanup failed".into())
        },
    );
    assert_eq!(*order.borrow(), ["output", "motion"]);
    assert_eq!(result.unwrap_err().to_string(), "output cleanup failed");

    let order = RefCell::new(Vec::new());
    let result: Result<()> = stop_feedback(
        Err("primary failed".into()),
        || {
            order.borrow_mut().push("output");
            Ok(())
        },
        || {
            order.borrow_mut().push("motion");
            Err("motion cleanup failed".into())
        },
    );
    assert_eq!(*order.borrow(), ["output", "motion"]);
    assert_eq!(result.unwrap_err().to_string(), "primary failed");
}

#[test]
fn target_policy_path_and_isolation_are_rejected_before_opening() {
    let r4 = r"\\?\hid#vid_20bc&pid_5191&mi_02#x";
    let (product, capability) = validate_target("5191", r4, false).unwrap();
    assert_eq!(product, 0x5191);
    assert_eq!(capability.policy, Policy::R4);
    let error = validate_target("5191", r4, true).unwrap_err().to_string();
    assert!(error.contains("isolation_unsupported"), "{error}");
    let s6 = r"\\?\HID#VID_20bc&PID_5174&mi_02#x";
    assert_eq!(
        validate_target("5174", s6, true).unwrap().1.policy,
        Policy::S6
    );
    for (text, path) in [
        ("5191", r"\\?\hid#vid_20dd&pid_5191&mi_02#x"),
        ("5191", r"\\?\hid#vid_20bc&pid_51910#x"),
        ("5191", r"\\?\hid#vid_20bc&pid_5190#x"),
        ("5196", r"\\?\hid#vid_20bc&pid_5196&mi_02#x"),
        ("5192", r"\\?\hid#vid_20bc&pid_5192&mi_02#x"),
        ("519", r"\\?\hid#vid_20bc&pid_5191&mi_02#x"),
        ("5191", "-"),
    ] {
        assert!(validate_target(text, path, false).is_err(), "{text} {path}");
        let error = validate_target(text, path, true).unwrap_err().to_string();
        assert!(!error.contains("isolation_unsupported"), "{text} {path}");
    }
    for (policy, p1, owns, expected) in [
        (Policy::S6, false, true, true),
        (Policy::F4, false, true, true),
        (Policy::R4, false, true, false),
        (Policy::R4, true, true, true),
        (Policy::R4, true, false, false),
        (Policy::G4, true, true, false),
        (Policy::S6, true, false, false),
    ] {
        assert_eq!(effective_game_triggers(policy, p1, owns), expected);
    }
}

#[test]
fn bound_game_identity_is_exact_and_held_handle_does_not_accept_reused_pid() {
    assert_eq!(game_identity("12:34").unwrap(), (12, 34));
    for bad in ["", "12", "0:42", "12:0", "1:2:3", "-1:3", "1:+2"] {
        assert!(game_identity(bad).is_err(), "{bad}");
    }
    let pid = std::process::id();
    let birth = crate::ipc::current_birth().unwrap();
    assert!(Handle::host(pid, birth).unwrap().alive());
    assert!(Handle::host(pid, birth.wrapping_add(1)).is_err());
}
