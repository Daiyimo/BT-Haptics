// SPDX-License-Identifier: GPL-3.0-only
#[allow(dead_code)]
#[path = "../../engine/src/capability.rs"]
mod capability;
mod feedback;
#[path = "../../engine/src/flydigi_ds.rs"]
mod flydigi_ds;
#[path = "../../engine/src/flydigi_ds_ipc.rs"]
mod flydigi_ds_ipc;
mod flydigi_fusion;
mod flydigi_loopback;
mod flydigi_mock;
mod input;
mod ipc;
mod isolation;
mod loopback;
mod motion;
mod output;
#[path = "../../engine/src/win/pulse.rs"]
mod pulse;
#[path = "../../desktop/src/config/sticks.rs"]
mod sticks;
mod viiper;

use input::{Controller, Pad};
use ipc::{Cadence, Handle, cleanup};
use std::{
    io::{self, Write},
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use viiper::Viiper;
use windows::{
    Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
    core::BOOL,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

static CANCELLED: AtomicBool = AtomicBool::new(false);
unsafe extern "system" fn cancel(event: u32) -> BOOL {
    let recognized = matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT);
    if recognized {
        CANCELLED.store(true, Ordering::Release)
    }
    recognized.into()
}

fn preview(product: u16, library: &str, engine: Option<&str>) -> Result<()> {
    let _session = Handle::singleton(
        r"Local\KunpengDS5.Control",
        "Another BT-Haptics DualSense session is running.",
    )?;
    let pad = Controller::open(product)?;
    let slot = pad.unique()?;
    unsafe { SetConsoleCtrlHandler(Some(cancel), true)? };
    let clock = Instant::now();
    let mut bridge = Viiper::start(library, engine, true, || true)?.unwrap();
    let result = (|| -> Result<()> {
        bridge.send(&Pad::default().report())?;
        writeln!(
            io::stdout(),
            "PREVIEW_READY basic input and grip feedback; no auto-isolation, gyro, or adaptive triggers"
        )?;
        let mut cadence = Cadence::start();
        let mut sent = 0u64;
        let mut last = [0; 2];
        while !CANCELLED.load(Ordering::Acquire) {
            bridge.send(&pad.read(slot)?.report())?;
            sent += 1;
            let levels = bridge.feedback.grips(Instant::now());
            if levels != last {
                pad.write(slot, levels)?;
                last = levels;
            }
            cadence.next(None);
        }
        writeln!(
            io::stdout(),
            "INPUT_RATE elapsed_ms={} ds_writes={sent}",
            clock.elapsed().as_millis()
        )?;
        Ok(())
    })();
    let result = if pad.matches(slot) {
        cleanup(result, pad.write(slot, [0; 2]))
    } else {
        result
    };
    cleanup(result, bridge.stop())
}

fn run(args: &[&str]) -> Result<()> {
    if !cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        return Err("Windows x64 required.".into());
    }
    match args {
        [
            "--flydigi-ds-mock-loopback",
            library,
            engine,
            "--confirm-driverless-software-loopback",
        ] => return flydigi_loopback::run(library, engine),
        ["--self-test"] => {
            input::self_test()?;
            feedback::self_test();
            motion::self_test()?;
            isolation::self_test()?;
            writeln!(
                io::stdout(),
                "PASS: ASB input/feedback, motion, scaling, expiry and simulated isolation recovery"
            )?;
            return Ok(());
        }
        [
            "--isolation-guard"
            | "--recover-isolation"
            | "--recover-pending"
            | "--self-test-isolation-guard",
            ..,
        ] => return isolation::run(args),
        ["--test-output", engine] => return output::self_test(engine),
        ["--bench-feedback", engine] => return output::benchmark(engine),
        ["--web-loopback-v1" | "--web-native-v1", ..] => return loopback::run(args),
        _ => {}
    }
    let (args, engine) = match args {
        [rest @ .., "--engine", path] => (rest, Some(*path)),
        _ => (args, None),
    };
    const USAGE: &str = "Use --self-test or --probe-library <path>. Hardware preview: --preview --pid <hex> --library <path>. No automatic HidHide isolation.";
    match args {
        ["--loopback-test", dll] => viiper::loopback_test(dll, engine),
        ["--probe-library", dll] => viiper::probe(dll, engine),
        ["--preview", "--pid", text, "--library", dll] => {
            let text = text.trim();
            let pid = u16::from_str_radix(text, 16).map_err(|_| USAGE)?;
            if pid == 0 || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(USAGE.into());
            }
            preview(pid, dll, engine)
        }
        _ => Err(USAGE.into()),
    }
}
fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "{error}");
            ExitCode::FAILURE
        }
    }
}
