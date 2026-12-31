// SPDX-License-Identifier: GPL-3.0-only
//! The Rust engine exclusively owns the Go runtime, USB/IP listener and VIIPER bus.
use crate::{
    Result,
    feedback::Feedback,
    input::{Pad, Report},
    ipc,
};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

fn launch(library: &str, engine: Option<&str>, mode: &str) -> Result<Child> {
    let path = match engine {
        Some(value) => PathBuf::from(value),
        None => std::env::current_exe()?.with_file_name("bt-haptics-engine.exe"),
    };
    if !path.is_absolute() || !path.is_file() {
        return Err("Missing Rust engine. Specify --engine <absolute path>.".into());
    }
    Ok(ipc::command(path)
        .arg("--ds-usb-v1")
        .arg(std::path::absolute(Path::new(library))?)
        .arg(mode)
        .spawn()?)
}
fn finish(worker: &mut Child, rejected: bool) -> Result<()> {
    drop(worker.stdin.take());
    let status = ipc::wait_or_terminate(worker, 5000, 2000, "USB/IP engine")?;
    if status.success() || rejected && status.code() == Some(1) {
        Ok(())
    } else {
        Err("USB/IP engine failed or cleanup was not confirmed.".into())
    }
}
pub fn probe(library: &str, engine: Option<&str>) -> Result<()> {
    let mut worker = launch(library, engine, "--probe")?;
    finish(&mut worker, false)?;
    let mut response = String::new();
    worker
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut response)?;
    write!(io::stdout(), "{response}")?;
    Ok(())
}
pub fn loopback_test(library: &str, engine: Option<&str>) -> Result<()> {
    let mut bridge = Viiper::start(library, engine, false, || true)?.unwrap();
    ipc::cleanup(bridge.send(&Pad::default().report()), bridge.stop())?;
    writeln!(
        io::stdout(),
        "PASS: native loopback lifecycle with auto-attach disabled"
    )?;
    Ok(())
}
fn explain(code: u8, issue: u8) -> &'static str {
    match code {
        1 => "无法启动本机 USB/IP 回环服务，请检查本机网络及安全软件拦截记录。",
        2 => "VIIPER 无法创建 USB 总线，请退出其他虚拟手柄程序后重试。",
        3 | 4 => match issue {
            6 => "USB/IP 拒绝了挂接请求。请检查账户访问虚拟控制器的权限及安全软件拦截记录。",
            5 => "USB/IP 控制器被占用。请先关闭其他虚拟手柄程序，等待几秒后重试。",
            4 => {
                "USB/IP 直接挂接失败，且找不到备用工具 usbip.exe。请修复安装 usbip-win2 完整版后重启托盘程序。"
            }
            3 => {
                "无法打开 USB/IP 控制器。请检查设备管理器中的虚拟主控制器是否启用，刚安装后请重启 Windows。"
            }
            2 => "USB/IP 本机连接失败。请检查本机回环连接是否受限，关闭占用虚拟手柄的程序后重试。",
            1 => {
                "USB/IP 控制器未接受挂接请求。请核对 usbip-win2 驱动与客户端版本，更新后重启 Windows。"
            }
            _ => {
                "VIIPER 无法创建或挂接虚拟手柄。请关闭其他虚拟手柄程序，确认只启用了一个 USB/IP 控制器，刚安装后请重启 Windows。"
            }
        },
        _ => "VIIPER could not enable its feedback callback.",
    }
}

// A stalled worker must not strand the host on a partial reply. Read chunks
// on one pipe thread and give the entire exchange a single deadline.
struct Replies {
    rx: Receiver<Vec<u8>>,
    chunk: std::vec::IntoIter<u8>,
}
impl Replies {
    fn new(mut pipe: ChildStdout) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("usbip-replies".into())
            .spawn(move || {
                let mut bytes = [0; 4096];
                while let Ok(n) = pipe.read(&mut bytes) {
                    if n == 0 || tx.send(bytes[..n].to_vec()).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            rx,
            chunk: Default::default(),
        })
    }
    fn byte(&mut self, deadline: Instant) -> Result<u8> {
        if let Some(b) = self.chunk.next() {
            return Ok(b);
        }
        let chunk = self
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|e| match e {
                RecvTimeoutError::Timeout => "USB/IP engine reply timed out.",
                RecvTimeoutError::Disconnected => "USB/IP engine disconnected.",
            })?;
        self.chunk = chunk.into_iter();
        Ok(self.chunk.next().unwrap())
    }
}

pub struct Viiper {
    worker: Child,
    output: Replies,
    pub feedback: Feedback,
    rejected: bool,
    last_input: Report,
}
impl Viiper {
    pub fn start(
        library: &str,
        engine: Option<&str>,
        attach: bool,
        requested: impl Fn() -> bool,
    ) -> Result<Option<Self>> {
        let mut worker = launch(
            library,
            engine,
            if attach { "--attach" } else { "--loopback" },
        )?;
        let output = match Replies::new(worker.stdout.take().unwrap()) {
            Ok(output) => output,
            Err(error) => return ipc::cleanup(Err(error.into()), finish(&mut worker, false)),
        };
        let mut bridge = Self {
            worker,
            output,
            feedback: Feedback::new(),
            rejected: false,
            last_input: Pad::default().report(),
        };
        let startup = (|| -> Result<bool> {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut code = bridge.output.byte(deadline)?;
            if code == 6 && attach {
                if !requested() {
                    return Ok(false);
                }
                writeln!(io::stdout(), "BTH_DS_ATTACH_RETRY")?;
                std::thread::sleep(Duration::from_millis(450));
                if !requested() {
                    return Ok(false);
                }
                bridge.worker.stdin.as_mut().unwrap().write_all(&[1])?;
                code = bridge.output.byte(deadline)?;
            }
            if code == 0 {
                return Ok(true);
            }
            let issue = bridge.output.byte(deadline)?;
            bridge.rejected = true;
            Err(explain(code, issue).into())
        })();
        match startup {
            Ok(true) => Ok(Some(bridge)),
            Ok(false) => {
                bridge.stop()?;
                Ok(None)
            }
            Err(e) => ipc::cleanup(Err(e), bridge.stop()),
        }
    }
    pub fn send(&mut self, frame: &Report) -> Result<()> {
        self.send_gated(frame, true)
    }
    // The trigger switch is sampled at the input-request boundary. A batch that
    // straddles an off->on edge first runs a flush exchange while disarmed so
    // old latch content is consumed, then arms and runs the actual exchange.
    pub fn send_gated(&mut self, frame: &Report, triggers: bool) -> Result<()> {
        self.feedback.gate(triggers);
        self.flush_pending()?;
        self.submit_input(frame)
    }
    // The checked preview has already completed its pre-arm flush and
    // revalidated the input deadline. Never start another implicit flush
    // between that validation and submitting the report.
    pub(crate) fn submit_preview_input(&mut self, frame: &Report, armed: bool) -> Result<()> {
        self.feedback.gate(armed);
        if self.feedback.needs_flush() {
            self.feedback.abort_batch();
            return Err("Flydigi preview arm was not confirmed before submission.".into());
        }
        self.submit_input(frame)
    }
    fn submit_input(&mut self, frame: &Report) -> Result<()> {
        let result = self.exchange(frame);
        match &result {
            Ok(()) => {
                self.last_input = *frame;
                self.feedback.finish_batch();
            }
            Err(_) => self.feedback.abort_batch(),
        }
        result
    }
    // Flydigi's attach=false preview is the only caller. Its owner first
    // confirms a disarmed neutral exchange, then may consume the old latch
    // separately. Never flush a held input from this preview entry.
    pub(crate) fn prepare_preview_arm(&mut self) -> Result<()> {
        self.feedback.gate(true);
        if self.feedback.needs_flush() && self.last_input != Pad::default().report() {
            self.feedback.abort_batch();
            return Err("Flydigi preview pre-arm requires confirmed neutral input.".into());
        }
        self.flush_pending()
    }
    fn flush_pending(&mut self) -> Result<()> {
        if self.feedback.needs_flush() {
            // Flush with the previously submitted input so the new input
            // (including a new button press edge) is only submitted once,
            // after the stale trigger latch has been consumed and confirmed.
            let flush = self.last_input;
            match self.exchange(&flush) {
                Ok(()) => self.feedback.finish_batch(),
                Err(error) => {
                    self.feedback.abort_batch();
                    return Err(error);
                }
            }
        }
        Ok(())
    }
    fn exchange(&mut self, frame: &Report) -> Result<()> {
        let sent = Instant::now();
        self.worker
            .stdin
            .as_mut()
            .ok_or("USB/IP engine disconnected.")?
            .write_all(frame)?;
        let deadline = sent + Duration::from_millis(500);
        let mut packet = [0; 128];
        for count in 0..=32 {
            let len = usize::from(self.output.byte(deadline)?);
            if len == 0 {
                return Ok(());
            }
            if count == 32 || !(3..=128).contains(&len) {
                return Err("Invalid ASB response.".into());
            }
            for b in &mut packet[..len] {
                *b = self.output.byte(deadline)?;
            }
            self.feedback.accept(&packet[..len], sent);
        }
        unreachable!()
    }
    pub fn stop(&mut self) -> Result<()> {
        if self.worker.stdin.is_none() {
            return Ok(());
        }
        finish(&mut self.worker, self.rejected)
    }
}
impl Drop for Viiper {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn truncated_packet_times_out_even_with_an_open_pipe() {
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(vec![33, 1]).unwrap();
        let mut replies = Replies {
            rx,
            chunk: Default::default(),
        };
        let deadline = Instant::now() + Duration::from_millis(10);
        assert_eq!(replies.byte(deadline).unwrap(), 33);
        assert_eq!(replies.byte(deadline).unwrap(), 1);
        assert!(
            replies
                .byte(deadline)
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        drop(tx);
        assert!(
            replies
                .byte(deadline)
                .unwrap_err()
                .to_string()
                .contains("disconnected")
        );
    }

    #[test]
    fn enable_flush_does_not_submit_new_press_before_confirmation() {
        let src = r#"import sys
import msvcrt,os
msvcrt.setmode(sys.stdin.fileno(),os.O_BINARY)
msvcrt.setmode(sys.stdout.fileno(),os.O_BINARY)
sys.stdout.buffer.write(b"R")
sys.stdout.buffer.flush()
count=0
first=True
while True:
 s=sys.stdin.buffer.read(33)
 if len(s)<33:break
 if s[7]&32:count+=1
 if count==int(sys.argv[1]) and (first or s[7]&32):
  f=bytearray(33)
  f[:4]=bytes([1,30,0,8])
  f[19:23]=bytes([33,3,0,56])
  sys.stdout.buffer.write(bytes([33])+f)
 sys.stdout.buffer.write(bytes([0]))
 sys.stdout.buffer.flush()
 first=False
print("PROBE face_reports="+str(count),file=sys.stderr)
"#;
        for reply_on in [0usize, 1, 2] {
            let mut child = Command::new("python")
                .args(["-c", src, &reply_on.to_string()])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            // Wait for the interpreter to start before timing any exchange.
            let mut stdout = child.stdout.take().unwrap();
            let mut ready = [0u8; 1];
            stdout.read_exact(&mut ready).unwrap();
            assert_eq!(ready, *b"R");
            let output = Replies::new(stdout).unwrap();
            let mut v = Viiper {
                worker: child,
                output,
                feedback: Feedback::new(),
                rejected: false,
                last_input: Pad::default().report(),
            };
            let mut frame = Pad::default().report();
            v.send_gated(&frame, reply_on == 0).unwrap();
            frame[7] = 32; // face button press edge
            v.send_gated(&frame, true).unwrap();
            frame[7] = 0;
            v.send_gated(&frame, true).unwrap();
            let active = v.feedback.levels([0; 4], true, [0; 2], Instant::now())[4];
            assert_eq!(
                active,
                if reply_on <= 1 { 255 } else { 0 },
                "reply_on={reply_on}"
            );
            v.stop().unwrap();
            let mut err = String::new();
            v.worker
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut err)
                .unwrap();
            assert!(
                err.contains("PROBE face_reports=1"),
                "reply_on={reply_on}: {err}"
            );
        }
    }

    #[test]
    fn flydigi_preview_rechecks_ttl_after_prearm_flush_and_rejects_failed_flush() {
        use crate::{
            flydigi_ds::decode_v2_fresh, flydigi_ds_ipc::script_frame,
            flydigi_fusion::FlydigiPreviewSession,
            flydigi_loopback::send_preview_exchange_with_clock, input::FlydigiSample,
        };
        // This worker is only a byte-counting local pipe fixture. Its second
        // request is the pre-arm neutral flush. A deterministic clock models
        // its completion at 119/120ms exactly, independent of host scheduling.
        let src = r#"import sys,msvcrt,os
msvcrt.setmode(sys.stdin.fileno(),os.O_BINARY)
msvcrt.setmode(sys.stdout.fileno(),os.O_BINARY)
sys.stdout.buffer.write(b"R")
sys.stdout.buffer.flush()
count=0
lt=0
while True:
 s=sys.stdin.buffer.read(33)
 if len(s)<33:break
 count+=1
 if s[4]!=0:lt+=1
 sys.stdout.buffer.write(bytes([1 if sys.argv[1]=="fail" and count==2 else 0]))
 sys.stdout.buffer.flush()
print("PROBE reports="+str(count)+" lt="+str(lt),file=sys.stderr)
"#;
        for (age, fail, expected_reports, expected_lt) in
            [(119, false, 3, 1), (120, false, 3, 0), (119, true, 2, 0)]
        {
            let mut child = Command::new("python")
                .args(["-c", src, if fail { "fail" } else { "ok" }])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdout = child.stdout.take().unwrap();
            let mut ready = [0; 1];
            stdout.read_exact(&mut ready).unwrap();
            assert_eq!(ready, *b"R");
            let mut v = Viiper {
                worker: child,
                output: Replies::new(stdout).unwrap(),
                feedback: Feedback::new(),
                rejected: false,
                last_input: Pad::default().report(),
            };
            let t = Instant::now();
            let at = |ms| t + Duration::from_millis(ms);
            let mut lifecycle = FlydigiPreviewSession::new(7, t);
            assert!(send_preview_exchange_with_clock(&mut lifecycle, &mut v, || t).is_ok());
            let sample = |ms| FlydigiSample::Frame {
                decoded: decode_v2_fresh(&script_frame(2), true).unwrap(),
                arrived: at(ms),
            };
            assert_ne!(
                lifecycle.observe(sample(1), at(1), &mut v.feedback),
                Pad::default().report()
            );
            let mut stamps = [at(2), at(1 + age), at(1 + age)].into_iter();
            let result =
                send_preview_exchange_with_clock(&mut lifecycle, &mut v, || stamps.next().unwrap());
            assert_eq!(result.is_err(), fail);
            if fail {
                // Cleanup may send neutral later, but failed flush has made
                // this owner terminal and no actual press was sent.
                assert_eq!(
                    lifecycle.observe(sample(122), at(122), &mut v.feedback),
                    Pad::default().report()
                );
            } else if age == 120 {
                assert!(!lifecycle.active(at(121)));
                assert!(!lifecycle.needs_neutral(), "disarmed neutral was confirmed");
            } else {
                assert!(lifecycle.active(at(120)));
            }
            v.stop().unwrap();
            let mut err = String::new();
            v.worker
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut err)
                .unwrap();
            assert!(
                err.contains(&format!(
                    "PROBE reports={expected_reports} lt={expected_lt}"
                )),
                "age={age} fail={fail}: {err}"
            );
        }
    }
}
