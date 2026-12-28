// SPDX-License-Identifier: GPL-3.0-only
//! Latest-sample producer for engine/src/win/bridge.rs.
use crate::{
    Result,
    feedback::Feedback,
    ipc::{self, FRAME, Handle, Mapping, Timing, cleanup, ticks},
};
use std::{
    io::{self, Write},
    process::Child,
    sync::mpsc::{Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        Threading::{
            CreateEventW, CreateMutexW, OpenThread, ResumeThread, SetEvent, SuspendThread,
            THREAD_SUSPEND_RESUME,
        },
    },
    core::HSTRING,
};
const ACK_TIMEOUT: u64 = 1000;

fn diagnostic_line(line: &str) -> bool {
    if line.len() > 512
        || line
            .bytes()
            .any(|byte| !(byte.is_ascii_alphanumeric() || b" _=:,.-".contains(&byte)))
    {
        return false;
    }
    if let Some(code) = line.strip_prefix("BRIDGE_FAIL v1 code=") {
        return !code.is_empty()
            && code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    }
    ["BRIDGE_ENGINE ", "BRIDGE_DIAG ", "BRIDGE_EXIT "]
        .iter()
        .any(|prefix| {
            line.strip_prefix(prefix)
                .is_some_and(|rest| !rest.trim().is_empty())
        })
}

fn output_line(line: &str) -> Option<String> {
    if line.starts_with("AUDIO_ENDPOINT ") || line == "AUDIO_RECONNECT" {
        Some(format!("DS_{line}"))
    } else if line == "DS_AUDIO_ERROR" {
        Some(line.to_owned())
    } else if line.starts_with("STUDIO ") {
        line.split_whitespace()
            .nth(2)
            .map(|level| format!("DS_AUDIO_LEVEL {level}"))
    } else if diagnostic_line(line) {
        Some(line.to_owned())
    } else {
        None
    }
}

fn live_ack(ack: u64, now: u64) -> bool {
    ack > 0 && now.checked_sub(ack).is_some_and(|age| age < ACK_TIMEOUT)
}

pub struct Output {
    map: Mapping<1552>,
    stop: Handle,
    gate: Handle,
    frame: [u8; 29],
    request: u64,
    received: bool,
    process: Option<(Child, Receiver<String>)>,
}
impl Output {
    pub fn start(engine: &str, product: u16, path: &str) -> Result<Self> {
        let name = format!(
            r"Local\BTHaptics.Feedback.v2.{}",
            uuid::Uuid::new_v4().simple()
        );
        let map = Mapping::create(&name)?;
        let stop = Handle(unsafe {
            CreateEventW(None, true, false, &HSTRING::from(format!("{name}_stop")))?
        });
        let gate =
            Handle(unsafe { CreateMutexW(None, false, &HSTRING::from(format!("{name}_lock")))? });
        let mut output = Self {
            map,
            stop,
            gate,
            frame: [0; 29],
            request: 0,
            received: false,
            process: None,
        };
        output.frame[22..24].copy_from_slice(b"B2");
        output.publish()?;
        let mut child = ipc::command(engine)
            .args([
                "--bridge-feedback-v2",
                &name,
                &std::process::id().to_string(),
                &format!("{product:04X}"),
                path,
            ])
            .spawn()?;
        let lines = ipc::lines(&mut child);
        output.process = Some((child, lines));
        let began = Instant::now();
        loop {
            match output
                .process
                .as_ref()
                .unwrap()
                .1
                .recv_timeout(Duration::from_millis(15))
            {
                Ok(line) if line == "FEEDBACK_READY v1" => return Ok(output),
                Ok(line) if diagnostic_line(&line) => {
                    writeln!(io::stdout(), "{line}")?;
                }
                Err(RecvTimeoutError::Timeout) if began.elapsed() < Duration::from_secs(3) => {
                    output.publish()?
                }
                Err(RecvTimeoutError::Timeout) => return Err("Feedback startup timeout.".into()),
                _ => return Err("Native feedback unavailable.".into()),
            }
        }
    }
    fn check_worker(&mut self) -> Result<()> {
        if let Some((child, _)) = &mut self.process
            && child.try_wait()?.is_some()
        {
            return Err("Native feedback stopped unexpectedly.".into());
        }
        Ok(())
    }
    fn publish(&mut self) -> Result<()> {
        self.check_worker()?;
        let lock = self.gate.lock(20)?;
        self.frame[..8].copy_from_slice(&ticks().to_le_bytes());
        self.map.publish(&self.frame, self.request, &lock);
        Ok(())
    }
    pub fn send(
        &mut self,
        feedback: &mut Feedback,
        gains: [i32; 4],
        enabled: bool,
        (buttons, lt, rt): (u16, u8, u8),
        motion: bool,
    ) -> Result<u64> {
        self.received = feedback.received_trigger();
        self.frame[24] = u8::from(motion) | (u8::from(enabled) << 1);
        self.frame[25..27].copy_from_slice(&buttons.to_le_bytes());
        self.frame[27..29].copy_from_slice(&[lt, rt]);
        self.frame[8..22].copy_from_slice(&feedback.levels(
            gains,
            enabled,
            [lt, rt],
            Instant::now(),
        ));
        self.request = self.request.wrapping_add(1);
        self.publish()?;
        Ok(self.request)
    }
    pub fn check_alive(&mut self) -> Result<()> {
        self.check_worker()?;
        if let Some((_, rx)) = &self.process {
            for line in rx.try_iter() {
                if let Some(line) = output_line(&line) {
                    writeln!(io::stdout(), "{line}")?;
                }
            }
        }
        let ack = self.map.ack(32);
        if !live_ack(ack, ticks()) {
            return Err("Native feedback worker stopped responding.".into());
        }
        Ok(())
    }
    pub fn telemetry(&self, motion: bool) -> String {
        let v = self.frame;
        format!(
            "BRIDGE_LEVELS {} {} {} {} {} {} {} {}",
            v[8], v[9], v[10], v[11], v[16], v[20], motion as u8, self.received as u8
        )
    }
    pub fn close(&mut self) -> Result<()> {
        let Some((mut worker, rx)) = self.process.take() else {
            return Ok(());
        };
        let signal = unsafe { SetEvent(self.stop.0) };
        let status = ipc::wait_or_terminate(&mut worker, 1500, 1000, "Native feedback")?;
        signal?;
        let mut closed = false;
        while let Ok(line) = rx.recv_timeout(Duration::from_secs(1)) {
            if line.starts_with("PERF ") {
                let _ = writeln!(io::stdout(), "{line}");
            }
            if diagnostic_line(&line) {
                let _ = writeln!(io::stdout(), "{line}");
            }
            if line == "FEEDBACK_CLOSED v1" {
                closed = true
            }
        }
        if !status.success() || !closed {
            return Err("Native feedback cleanup unconfirmed.".into());
        }
        Ok(())
    }
    fn sample(&self, expected: &str) -> Result<()> {
        let started = Instant::now();
        let rx = &self.process.as_ref().unwrap().1;
        loop {
            let remaining = Duration::from_secs(1).saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err("Feedback sample timeout.".into());
            }
            let line = rx.recv_timeout(remaining)?;
            if line == expected {
                return Ok(());
            }
            if diagnostic_line(&line) {
                writeln!(io::stdout(), "{line}")?;
                continue;
            }
            return Err(format!("Feedback sample mismatch: {line}").into());
        }
    }
    fn wait_ack(&self, request: u64, spin: bool) -> Result<()> {
        let start = Instant::now();
        while self.map.ack(40) != request {
            if start.elapsed() > Duration::from_secs(1) {
                return Err("Feedback acknowledgement timed out.".into());
            }
            if spin {
                std::hint::spin_loop()
            } else {
                thread::sleep(Duration::from_millis(1))
            }
        }
        Ok(())
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        if let Err(e) = self.close() {
            let _ = writeln!(io::stderr(), "Bridge cleanup after failure: {e}");
        }
    }
}

// Only the dry-run child process created by --test-output is ever suspended.
struct Suspended(Vec<Handle>);
impl Suspended {
    fn child(worker: &mut Child) -> Result<Self> {
        let mut threads = Self(Vec::new());
        let snapshot = Handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)? });
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        unsafe { Thread32First(snapshot.0, &mut entry)? };
        loop {
            if entry.th32OwnerProcessID == worker.id()
                && let Ok(handle) =
                    unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
            {
                let thread = Handle(handle);
                if unsafe { SuspendThread(thread.0) } != u32::MAX {
                    threads.0.push(thread)
                }
            }
            if unsafe { Thread32Next(snapshot.0, &mut entry) }.is_err() {
                break;
            }
        }
        if threads.0.is_empty() || worker.try_wait()?.is_some() {
            return Err("Could not suspend the owned feedback worker.".into());
        }
        Ok(threads)
    }
}
impl Drop for Suspended {
    fn drop(&mut self) {
        for handle in &self.0 {
            unsafe { ResumeThread(handle.0) };
        }
    }
}

pub fn self_test(engine: &str) -> Result<()> {
    let start = || Output::start(engine, 0, "-");
    let mut out = start()?;
    let mut feedback = Feedback::default();
    let mut audio = [0; 19];
    audio[0] = 2;
    audio[1] = 16;
    audio[7..9].fill(255);
    feedback.accept(&audio, Instant::now());
    let id = out.send(&mut feedback, [100; 4], false, (0, 0, 0), false)?;
    out.sample("SAMPLE [0, 0, 255, 0, 0, 0]")?;
    out.wait_ack(id, false)?;
    thread::sleep(Duration::from_millis(60));
    if out.map.ack(40) != id {
        return Err("Feedback acknowledgement advanced without a new request.".into());
    }
    out.close()?;

    let mut out = start()?;
    let mut feedback = Feedback::default();
    let mut hid = [0; 33];
    hid[..7].copy_from_slice(&[1, 30, 0, 13, 0, 200, 100]);
    hid[8] = 0x26;
    hid[9] = 1;
    hid[17] = 50;
    hid[19] = 0x21;
    hid[20] = 1;
    feedback.accept(&hid, Instant::now());
    // The right effect is limited to zone zero. At full release only
    // the pre-positioned static left wall should reach the worker.
    out.send(&mut feedback, [100; 4], true, (0, 0, 0), true)?;
    out.sample("SAMPLE [50, 100, 100, 200, 255, 0]")?;
    out.close()?;
    // A fresh dry-run worker cannot have a previous poll in its stdout queue.
    let mut out = start()?;
    feedback.accept(&hid, Instant::now());
    out.send(&mut feedback, [100; 4], true, (0, 0, 12), true)?;
    out.sample("SAMPLE [50, 100, 100, 200, 255, 255]")?;
    if out.telemetry(true) != "BRIDGE_LEVELS 50 100 100 200 8 10 1 1" {
        return Err("Six-channel feedback mismatch.".into());
    }
    out.close()?;

    let mut stalled = start()?;
    if ipc::wait(&mut stalled.process.as_mut().unwrap().0, 1500)?.is_none_or(|s| s.success()) {
        return Err("Expired feedback did not stop the worker.".into());
    }
    let _ = stalled.close();

    let mut hung = start()?;
    hung.send(&mut Feedback::default(), [0; 4], false, (0, 0, 0), false)?;
    let worker = &mut hung.process.as_mut().unwrap().0;
    let _suspended = Suspended::child(worker)?;
    let process = Handle(unsafe {
        windows::Win32::System::Threading::OpenProcess(
            windows::Win32::System::Threading::PROCESS_SYNCHRONIZE,
            false,
            worker.id(),
        )?
    });
    thread::sleep(Duration::from_millis(ACK_TIMEOUT + 200));
    let Err(primary) = hung.check_alive() else {
        return Err("A suspended feedback worker was not detected.".into());
    };
    if !primary.to_string().contains("stopped responding") {
        return Err(primary);
    }
    if hung.close().is_ok() {
        return Err("Suspended worker cleanup unexpectedly confirmed.".into());
    }
    if process.alive() {
        return Err("A stopped feedback worker was not killed.".into());
    }
    let cleanup_errors = cleanup::<()>(Err("cleanup".into()), Err("neutral".into()));
    if cleanup_errors.unwrap_err().to_string() != "cleanup" {
        return Err("Cleanup error priority mismatch.".into());
    }
    writeln!(
        io::stdout(),
        "PASS: native IPC dry run, channel order, close and expiry, stalled worker acknowledgement"
    )?;
    Ok(())
}

pub fn benchmark(engine: &str) -> Result<()> {
    let mut out = Output::start(engine, 0, "-")?;
    let mut feedback = Feedback::default();
    let (mut ack, mut period) = (Timing::default(), Timing::default());
    let started = Instant::now();
    let mut next = started + FRAME;
    let mut previous = None;
    let mut frames = 0;
    while started.elapsed() < Duration::from_secs(3) {
        while Instant::now() < next {
            std::hint::spin_loop()
        }
        let sent = Instant::now();
        let request = out.send(&mut feedback, [100; 4], false, (0, 0, 0), false)?;
        out.wait_ack(request, true)?;
        let done = Instant::now();
        ack.add(done - sent);
        if let Some(last) = previous.replace(sent) {
            period.add(sent - last)
        }
        frames += 1;
        out.check_alive()?;
        next += FRAME;
        if next < done {
            next = done + FRAME
        }
    }
    writeln!(
        io::stdout(),
        "BRIDGE_BENCH mode=feedback-dry-run frames={frames} elapsed_ms={:.0} target_period_us=4000 {} {}",
        started.elapsed().as_secs_f64() * 1000.,
        ack.fields("ack_roundtrip"),
        period.fields("send_period")
    )?;
    out.close()
}

#[test]
fn ack_must_be_positive_recent_and_observed_before_now() {
    assert!(live_ack(1, 1));
    assert!(live_ack(1, 1000));
    assert!(!live_ack(1, 1001));
    assert!(!live_ack(0, 10));
    assert!(!live_ack(45, 44));
    assert!(!live_ack(u64::MAX, 44));
}

#[test]
fn r5_diagnostics_forward_controlled_fields_and_drop_raw_errors() {
    assert_eq!(
        output_line("AUDIO_ENDPOINT 1\tid\tname"),
        Some("DS_AUDIO_ENDPOINT 1\tid\tname".to_owned())
    );
    assert_eq!(
        output_line("STUDIO 1 32 0 0 0 0 0 0 2 2"),
        Some("DS_AUDIO_LEVEL 32".to_owned())
    );
    for line in [
        "BRIDGE_ENGINE v1 pid=5174 policy=S6 p1=0 dry_run=0",
        "BRIDGE_DIAG v1 frames_total=10 source=game game_owns=1 target=1,2,3,4,5,6 cmds_interval=76:0,16:1,56:0,35:0 writes_interval=1 audio_samples_total=2",
        "BRIDGE_EXIT v1 frames_total=10 source=game target=1,2,3,4,5,6 cmds_total=76:0,16:1,56:0,35:0 writes_total=1 audio_samples_total=2",
        "BRIDGE_FAIL v1 code=hid_write_error",
    ] {
        assert_eq!(output_line(line), Some(line.to_owned()), "{line}");
    }
    for bad in [
        "BRIDGE_FAIL v1 C:\\Users\\secret\\file",
        "BRIDGE_FAIL v1 code=bad/path",
        "BRIDGE_DIAG v1 bad\npath",
        "BRIDGE_DIAG ",
        "PERF hid_write count=1",
        "random",
    ] {
        assert_eq!(output_line(bad), None, "{bad}");
    }
}
