// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::{process::Stdio, thread, time::Instant};

pub fn execute(path: &Path, args: &[&str], input: Vec<u8>, seconds: u64) -> Result<String> {
    execute_with_diagnostics(path, args, input, seconds, |status, errors| {
        anyhow::anyhow!(
            "引擎操作失败（{status}）。{}",
            session::worker_error(errors)
        )
    })
}

pub(crate) fn recover_pending(path: &Path, data_dir: &str) -> Result<String> {
    execute_with_diagnostics(
        path,
        &["--recover-pending", "--data-dir", data_dir],
        vec![],
        25,
        |_, errors| isolation_recovery::Failure::from_stderr(errors).into(),
    )
}

fn execute_with_diagnostics(
    path: &Path,
    args: &[&str],
    input: Vec<u8>,
    seconds: u64,
    diagnose: impl FnOnce(std::process::ExitStatus, &[u8]) -> anyhow::Error,
) -> Result<String> {
    let mut child = hidden(path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let mut failed = |error: std::io::Error| {
        let _ = child.kill();
        let _ = child.wait();
        error
    };
    let write = thread::Builder::new()
        .spawn(move || stdin.write_all(&input))
        .map_err(&mut failed)?;
    let read = thread::Builder::new()
        .spawn(move || {
            let mut s = String::new();
            stdout.read_to_string(&mut s).map(|_| s)
        })
        .map_err(&mut failed)?;
    let diagnostics = thread::Builder::new()
        .spawn(move || {
            let mut data = Vec::new();
            stderr.read_to_end(&mut data).map(|_| data)
        })
        .map_err(&mut failed)?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => (),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.into());
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("引擎响应超时。")
        }
        thread::sleep(Duration::from_millis(10));
    };
    let errors = join_before(diagnostics, deadline).context("读取引擎诊断失败")??;
    if !status.success() {
        return Err(diagnose(status, &errors));
    }
    join_before(write, deadline).context("写入引擎失败")??;
    Ok(join_before(read, deadline).context("读取引擎失败")??)
}
fn join_before<T>(handle: thread::JoinHandle<T>, deadline: Instant) -> Result<T> {
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            bail!("引擎响应超时。");
        }
        thread::sleep(Duration::from_millis(10));
    }
    handle
        .join()
        .map_err(|_| anyhow::anyhow!("引擎操作线程异常。"))
}
pub fn audio(action: &str, request: &Value) -> Result<Value> {
    let preview = action == "preview";
    let mut profile = request["profile"].clone();
    ensure!(
        profile.is_object(),
        config::invalid("请提供有效的触觉配置。")
    );
    if preview && !(profile["blendEnabled"] == true && profile["audioResponse"] == "rhythm") {
        profile["audioResponse"] = json!("adaptive")
    }
    let mut input = config::preview_settings(&profile)?;
    if preview {
        let signal = request["signal"].as_str().unwrap_or("");
        ensure!(
            matches!(
                signal,
                "impact" | "background" | "bass" | "burst" | "ramp" | "release"
            ),
            config::invalid("请选择支持的预览信号。")
        );
        let rows: Vec<[u8; 6]> =
            serde_json::from_str(&execute(engine(), &["--preview", signal], input, 2)?)?;
        ensure!(
            rows.len() == 220 && rows.iter().flatten().all(|&n| n <= 100),
            "引擎预览数据异常。"
        );
        Ok(json!(rows))
    } else {
        let mode = request["profile"]["audioResponse"].as_str().unwrap_or("");
        let pcm = STANDARD
            .decode(request["pcm"].as_str().unwrap_or(""))
            .map_err(|_| config::invalid("音频编码无效。"))?;
        ensure!(
            matches!(mode, "adaptive" | "rhythm")
                && (1..=3072000).contains(&pcm.len())
                && pcm.len().is_multiple_of(8),
            config::invalid("请选择不超过 8 秒的音频。")
        );
        input.extend(pcm);
        let csv = execute(engine(), &["--replay", mode], input, 6)?;
        ensure!(csv.starts_with("ms,lb,rb,"), "回放未完成。");
        Ok(json!({"csv":csv}))
    }
}
pub fn list(action: &str) -> Result<Value> {
    #[cfg(test)]
    if let Some((value, delay)) = TEST_LIST.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        thread::sleep(delay);
        return Ok(value);
    }
    if action == "default-playback" {
        return Ok(json!({"name":execute(engine(),&["--default-playback"],vec![],2)?.trim()}));
    }
    let mut data = vec![];
    if action == "processes" {
        for line in execute(engine(), &["--audio-processes"], vec![], 2)?.lines() {
            if let [id, pid, name] = line.splitn(3, '\t').collect::<Vec<_>>()[..]
                && let Ok(pid) = pid.parse::<u32>()
            {
                data.push(json!({"id":id,"pid":pid,"name":name}));
            }
        }
        data.sort_by_key(|v| {
            (
                v["name"].as_str().unwrap().to_lowercase(),
                v["pid"].as_u64(),
            )
        });
    } else if action == "rear-endpoints" {
        for line in execute(engine(), &["--audio-rear-endpoints"], vec![], 2)?.lines() {
            let fields: Vec<_> = line.splitn(4, '\t').collect();
            ensure!(
                fields.len() == 4
                    && !fields[0].is_empty()
                    && fields[0].len() <= 256
                    && fields[0].bytes().all(|b| b.is_ascii_graphic()),
                "后置 PCM 端点格式无效。"
            );
            let mask = u32::from_str_radix(fields[1].trim_start_matches("0x"), 16)?;
            let rate = fields[2].parse::<u32>()?;
            ensure!(
                matches!(mask, 0x33 | 0x603) && (8_000..=384_000).contains(&rate),
                "后置 PCM 格式不受支持。"
            );
            ensure!(
                !data.iter().any(|v: &Value| v["id"] == fields[0]),
                "后置 PCM 端点重复。"
            );
            data.push(
                json!({"id":fields[0],"mask":mask,"rateHz":rate,"channels":4,"name":fields[3]}),
            );
        }
    } else {
        let output = execute(engine(), &["--list-render-formats"], vec![], 2)?;
        let mut lines = output.lines();
        ensure!(
            lines.next() == Some("ENDPOINT\tCHANNELS\tRATE_HZ\tMASK\tNAME"),
            "播放设备格式无效。"
        );
        for line in lines {
            let fields = line.splitn(5, '\t').collect::<Vec<_>>();
            ensure!(
                fields.len() >= 4
                    && !fields[0].is_empty()
                    && fields[0].len() <= 256
                    && fields[0].bytes().all(|b| b.is_ascii_graphic()),
                "播放设备信息不完整。"
            );
            let format = fields[1]
                .parse::<u32>()
                .ok()
                .zip(fields[2].parse::<u32>().ok())
                .filter(|(c, r)| *c > 0 && *r > 0);
            ensure!(
                !data.iter().any(|v: &Value| v["id"] == fields[0]),
                "播放设备重复。"
            );
            data.push(json!({"id":fields[0],"name":fields.get(4).filter(|s|!s.trim().is_empty()).unwrap_or(&"未命名播放设备"),"channels":format.map(|v|v.0),"rateHz":format.map(|v|v.1)}))
        }
    }
    Ok(json!(data))
}

#[cfg(test)]
static TEST_LIST: Mutex<Option<(Value, Duration)>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_list(value: Option<(Value, Duration)>) {
    *TEST_LIST.lock().unwrap_or_else(|e| e.into_inner()) = value;
}

#[test]
fn worker_diagnostics_translate_codes_without_echoing_stderr() {
    assert!(session::worker_error(b"Error: CONTROL open 32 secret").contains("拒绝访问"));
    assert!(!session::worker_error(b"unknown secret").contains("secret"));
}
#[test]
fn execute_returns_output_and_enforces_total_timeout() {
    let out = execute(Path::new("cmd.exe"), &["/C", "echo ok"], vec![], 2).unwrap();
    assert_eq!(out.trim(), "ok");
    let started = Instant::now();
    let error = execute(
        Path::new("powershell.exe"),
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 5",
        ],
        vec![],
        1,
    )
    .unwrap_err();
    assert!(error.to_string().contains("引擎响应超时。"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
}
