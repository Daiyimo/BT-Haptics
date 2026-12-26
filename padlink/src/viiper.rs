// SPDX-License-Identifier: GPL-3.0-only
//! The Rust engine exclusively owns the Go runtime, USB/IP listener and VIIPER bus.
use crate::{
    Result,
    feedback::Feedback,
    input::{Pad, Report},
    ipc,
};
use std::{
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout},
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
    let Some(status) = ipc::wait(worker, 5000)? else {
        ipc::terminate(worker, 2000);
        return Err("USB/IP engine shutdown timeout. Check virtual device state.".into());
    };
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

pub struct Viiper {
    worker: Child,
    output: BufReader<ChildStdout>,
    pub feedback: Feedback,
    rejected: bool,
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
        let output = BufReader::new(worker.stdout.take().unwrap());
        let mut bridge = Self {
            worker,
            output,
            feedback: Feedback::new(),
            rejected: false,
        };
        let startup = (|| -> Result<bool> {
            let mut code = bridge.code()?;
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
                code = bridge.code()?;
            }
            if code == 0 {
                return Ok(true);
            }
            let issue = bridge.code()?;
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
    fn code(&mut self) -> Result<u8> {
        let mut byte = [0];
        self.output
            .read_exact(&mut byte)
            .map_err(|_| "USB/IP engine disconnected.")?;
        Ok(byte[0])
    }
    pub fn send(&mut self, frame: &Report) -> Result<()> {
        let sent = Instant::now();
        self.worker
            .stdin
            .as_mut()
            .ok_or("USB/IP engine disconnected.")?
            .write_all(frame)?;
        let mut packet = [0; 128];
        for count in 0..=32 {
            let len = usize::from(self.code()?);
            if len == 0 {
                return Ok(());
            }
            if count == 32 || !(3..=128).contains(&len) {
                return Err("Invalid ASB response.".into());
            }
            self.output.read_exact(&mut packet[..len])?;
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
