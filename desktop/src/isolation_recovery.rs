// SPDX-License-Identifier: GPL-3.0-only
//! Read-only guidance for a pending isolation transaction. Never execute an
//! old component or take recovery authorization from these UI hints.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, io::Read, os::windows::fs::MetadataExt, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Busy,
    MissingCli,
    CliFailed,
    Timeout,
    JournalRejected,
    ReadbackFailed,
    StateRejected,
    Permission,
    Unknown,
}

impl Failure {
    pub(crate) fn from_stderr(stderr: &[u8]) -> Self {
        let text = String::from_utf8_lossy(stderr);
        let line = text
            .lines()
            .find(|s| !s.trim().is_empty())
            .unwrap_or("")
            .trim();
        match line {
            "Another isolation guard is active." => Self::Busy,
            "未找到 HidHideCLI.exe。请修复安装 HidHide，勾选命令行工具后重启托盘程序。" => {
                Self::MissingCli
            }
            "HidHideCLI failed. Close the configuration client and retry." => Self::CliFailed,
            "HidHideCLI timeout." => Self::Timeout,
            "Damaged isolation.json. Review HidHide entries manually, then run Recover-Isolation.cmd." => {
                Self::JournalRejected
            }
            "HidHide restoration incomplete. Retry Recover-Isolation.cmd." => Self::ReadbackFailed,
            "Missing or inverse HidHide state." | "Unexpected HidHide response." => {
                Self::StateRejected
            }
            _ => Self::Unknown,
        }
    }

    fn from_error(error: &anyhow::Error) -> Self {
        if let Some(reason) = error.downcast_ref::<Self>() {
            *reason
        } else if error.to_string() == "引擎响应超时。" {
            Self::Timeout
        } else if error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        {
            Self::Permission
        } else {
            Self::Unknown
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Busy => "另一隔离守卫仍在运行。请先正常停止对应会话、从托盘退出其他桥接程序。",
            Self::MissingCli => {
                "未找到 HidHide 命令行工具。请修复官方 HidHide 安装并勾选命令行工具。"
            }
            Self::CliFailed => {
                "HidHide 命令执行失败。请关闭 HidHide 配置窗口后重试；若仍失败，请保留错误信息。"
            }
            Self::Timeout => "等待恢复工具响应超时。不能确认隔离已恢复。",
            Self::JournalRejected => {
                "隔离记录未通过校验。可能来自不同构建、旧记录、设备标识不明确或记录损坏。"
            }
            Self::ReadbackFailed => "HidHide 恢复后回读仍未确认，请按原构建恢复步骤重试。",
            Self::StateRejected => {
                "HidHide 返回的状态不受支持或无法核对。请核对原有配置，不要清空名单。"
            }
            Self::Permission => {
                "无法访问恢复组件或记录。请检查当前 Windows 账号与原使用账号是否一致。"
            }
            Self::Unknown => {
                "尚未确认恢复原因。请使用原构建的恢复工具，并保留命令返回的最后一行错误。"
            }
        }
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}
impl std::error::Error for Failure {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SavedBuild {
    Current,
    Different,
    Unknown,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JournalHint {
    preview_hash: Option<String>,
}

fn is_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

// This only compares recorded PreviewHash metadata. A match is not a valid
// journal, authorization or proof that the actual HidHide state was restored.
// Never expose the recorded hash, device IDs, application paths or raw errors.
fn saved_build(root: &Path, current_hash: &str) -> SavedBuild {
    const LIMIT: u64 = 128 * 1024;
    let mut saved: Option<String> = None;
    for name in ["isolation.json", "isolation.json.bak"] {
        let path = root.join(name);
        let candidate = (|| -> Option<String> {
            let metadata = fs::symlink_metadata(&path).ok()?;
            // Skip reparse points and non-regular files in this diagnostic.
            if !metadata.is_file()
                || metadata.file_attributes() & 0x400 != 0
                || metadata.len() > LIMIT
            {
                return None;
            }
            let mut data = Vec::new();
            fs::File::open(path)
                .ok()?
                .take(LIMIT + 1)
                .read_to_end(&mut data)
                .ok()?;
            if data.len() as u64 > LIMIT {
                return None;
            }
            let text = std::str::from_utf8(&data)
                .ok()?
                .trim_start_matches('\u{feff}')
                .trim_start();
            if !text.starts_with('{') {
                return None;
            }
            let hash = serde_json::from_str::<JournalHint>(text)
                .ok()?
                .preview_hash?;
            is_hash(&hash).then(|| hash.to_ascii_uppercase())
        })();
        if let Some(candidate) = candidate {
            if saved.as_ref().is_some_and(|known| known != &candidate) {
                return SavedBuild::Unknown;
            }
            saved = Some(candidate);
        }
    }
    match saved {
        Some(hash) if hash.eq_ignore_ascii_case(current_hash) => SavedBuild::Current,
        Some(_) => SavedBuild::Different,
        None => SavedBuild::Unknown,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Notice {
    reason: Failure,
    build: SavedBuild,
}

impl Notice {
    pub(crate) fn after_failure(root: &Path, current_hash: &str, error: &anyhow::Error) -> Self {
        Self {
            reason: Failure::from_error(error),
            build: saved_build(root, current_hash),
        }
    }
}

pub(crate) fn status(
    root: &Path,
    launcher_hash: &str,
    notice: Option<Notice>,
    active: bool,
) -> Value {
    // An active isolated session intentionally retains its journal. Do not
    // instruct a user to run a recovery tool while the session is active.
    if active || !crate::isolation_pending(root) {
        return Value::Null;
    }
    let at_startup = notice.is_some();
    let notice = notice.unwrap_or(Notice {
        reason: Failure::Unknown,
        build: SavedBuild::Unknown,
    });
    let build = match notice.build {
        SavedBuild::Current if is_hash(launcher_hash) => format!(
            "启动时可读取记录中的桥接哈希与当前内置桥接匹配；当前构建的桥接文件夹编号为 {}。这不代表记录有效或恢复成功。",
            &launcher_hash[..32]
        ),
        SavedBuild::Different => "启动时可读取记录中的桥接哈希与当前内置桥接不同。请使用开启隔离时的原构建；即使版本号相同，重新发布的 EXE 也可能属于不同构建。".into(),
        _ => "暂时无法核对原桥接构建。请找回开启隔离时的原完整版，不要随意选择其他文件夹或组件。".into(),
    };
    let reason = if at_startup {
        format!("本次启动时的自动恢复结果：{}", notice.reason.message())
    } else {
        notice.reason.message().to_owned()
    };
    json!({"reason": reason, "buildHint": build})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, path::PathBuf};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = env::temp_dir().join(format!("bt-isolation-hint-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn write(&self, name: &str, hash: &str) {
            fs::write(
                self.0.join(name),
                json!({
                    "PreviewHash": hash,
                    "Devices": ["private-serial"],
                    "Apps": ["C:\\private\\old.exe"]
                })
                .to_string(),
            )
            .unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in ["isolation.json", "isolation.json.bak"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn isolation_diagnostics_classifies_only_known_messages() {
        for (line, reason) in [
            ("Another isolation guard is active.", Failure::Busy),
            (
                "未找到 HidHideCLI.exe。请修复安装 HidHide，勾选命令行工具后重启托盘程序。",
                Failure::MissingCli,
            ),
            (
                "HidHideCLI failed. Close the configuration client and retry.",
                Failure::CliFailed,
            ),
            ("HidHideCLI timeout.", Failure::Timeout),
            (
                "Damaged isolation.json. Review HidHide entries manually, then run Recover-Isolation.cmd.",
                Failure::JournalRejected,
            ),
            (
                "HidHide restoration incomplete. Retry Recover-Isolation.cmd.",
                Failure::ReadbackFailed,
            ),
            ("unexpected C:\\private\\token", Failure::Unknown),
        ] {
            assert_eq!(Failure::from_stderr(line.as_bytes()), reason);
            assert!(!reason.message().contains("private"));
        }
        assert_eq!(
            Failure::from_error(&anyhow::anyhow!("引擎响应超时。")),
            Failure::Timeout
        );
    }

    #[test]
    fn isolation_diagnostics_backup_only_same_version_rebuilt_never_claims_recovered() {
        let root = Fixture::new();
        let hash = "A".repeat(64);
        let launcher = "F".repeat(64);
        let reason: anyhow::Error = Failure::JournalRejected.into();
        assert!(status(&root.0, &launcher, None, false).is_null());
        root.write("isolation.json.bak", &"B".repeat(64));
        let notice = Notice::after_failure(&root.0, &hash, &reason);
        assert_eq!(notice.build, SavedBuild::Different);
        let public = status(&root.0, &launcher, Some(notice), false).to_string();
        assert!(public.contains("即使版本号相同"));
        assert!(!public.contains("private"));
        assert!(!public.contains(&"B".repeat(32)));
        assert!(crate::isolation_pending(&root.0));
        // A live isolation lease is not a recovery failure.
        assert!(status(&root.0, &launcher, Some(notice), true).is_null());
        root.write("isolation.json", &hash);
        assert_eq!(saved_build(&root.0, &hash), SavedBuild::Unknown);
        root.write("isolation.json.bak", &hash);
        let notice = Notice::after_failure(&root.0, &hash, &reason);
        assert_eq!(notice.build, SavedBuild::Current);
        assert!(
            status(&root.0, &launcher, Some(notice), false)["buildHint"]
                .as_str()
                .unwrap()
                .contains(&launcher[..32])
        );
        assert!(crate::isolation_pending(&root.0));
    }
}
