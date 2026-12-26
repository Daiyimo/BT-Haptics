// SPDX-License-Identifier: GPL-3.0-only
use crate::{
    Result,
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

struct Host {
    parent: Handle,
    settings: Mapping<32>,
}
impl Host {
    fn requested(&self) -> Result<bool> {
        if !self.parent.alive() {
            return Err("BTH_LOOPBACK_PARENT_LOST".into());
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

pub fn run(args: &[&str]) -> Result<()> {
    let (args, sticks) = match args {
        [base @ .., "--sticks", json] if base.first() == Some(&"--web-native-v1") => {
            (base, Some(*json))
        }
        _ => (args, None),
    };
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
        settings: Mapping::open(name)?,
    };
    let mut guard = None;
    let result = (|| -> Result<()> {
        if !host.requested()? {
            return Ok(());
        }
        let mut native = if let Some((text, path)) = target {
            if !text.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(INVALID.into());
            }
            let product = u16::from_str_radix(text, 16)?;
            let pad = Controller::open(product)?;
            let slot = pad.unique()?;
            let mut device = Native {
                pad,
                slot,
                product,
                path,
                mapper,
            };
            if let Some(cycle) = isolate {
                guard = Some(Guard::start(text, path, engine, cycle)?);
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
        let result = stream(&host, &mut bridge, native.as_mut(), guard.as_mut(), engine);
        cleanup(result, bridge.stop())
    })();
    cleanup(result, guard.map_or(Ok(()), |mut g| g.close()))?;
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
    bridge.send(&neutral)?;
    let mut motion = None;
    let mut output = None;
    let result = (|| -> Result<()> {
        if !host.requested()? {
            return Ok(());
        }
        if let Some(device) = &native {
            output = Some(Output::start(engine, device.product, device.path)?);
            motion = Some(Motion::new(device.path));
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
        while host.requested()? {
            if let (Some(device), Some(output), Some(motion)) =
                (&mut native, &mut output, &mut motion)
            {
                let now = Instant::now();
                let dt = previous.replace(now).map_or(0., |last| {
                    let dt = now.duration_since(last);
                    period.add(dt);
                    dt.as_secs_f64()
                });
                let raw = device.pad.read(device.slot)?;
                let flags = host.settings.read(28);
                let mut report = device.mapper.map(raw, dt, flags & 1 != 0);
                motion_live = flags & 2 != 0 && motion.apply(&mut report);
                bridge.send(&report)?;
                sent += 1;
                let gains = std::array::from_fn(|i| host.settings.read(4 + i * 4));
                output.send(
                    &mut bridge.feedback,
                    gains,
                    host.settings.read(20) == 1,
                    [raw.lt, raw.rt],
                    flags & 2 != 0,
                )?;
                output.check_alive()?;
            }
            let now = ticks();
            if now >= next_pulse {
                if native.is_none() {
                    bridge.send(&neutral)?
                }
                if let Some(guard) = &mut guard {
                    guard.check()?
                }
                writeln!(io::stdout(), "BTH_LOOPBACK_PULSE v1")?;
                if let Some(out) = &output {
                    writeln!(io::stdout(), "{}", out.telemetry(motion_live))?;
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
                }
            }
            if let Some(cadence) = &mut cadence {
                cadence.next()
            } else {
                thread::sleep(Duration::from_millis(20))
            }
        }
        Ok(())
    })();
    let result = cleanup(result, motion.map_or(Ok(()), |mut m| m.close()));
    let result = cleanup(result, output.map_or(Ok(()), |mut o| o.close()));
    cleanup(result, bridge.send(&neutral))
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
