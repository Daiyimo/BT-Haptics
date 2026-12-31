// SPDX-License-Identifier: GPL-3.0-only
//! Display-only startup stage evidence from the dedicated receiver engine.
//! Never constitutes READY, source permission or physical stop evidence.
use serde_json::{Value, json};

const PREFIX: &str = "FLYDIGI_RECEIVER_STARTUP_STAGE ";
const MOTION_MS: u32 = 3000;
fn phase_known(phase: &str) -> bool {
    matches!(
        phase,
        "source-prepare"
            | "owner"
            | "info-initial"
            | "uid-initial"
            | "motion-prepare"
            | "motion-window"
            | "info-after-motion"
            | "uid-after-motion"
            | "fresh-after-motion"
            | "prezero"
            | "info-after-zero"
            | "uid-after-zero"
            | "fresh-after-zero"
            | "observers"
            | "source-ready"
    )
}
pub(super) fn phase_message(phase: &str) -> &'static str {
    match phase {
        "source-prepare" => "正在准备指定音源，还不需要移动摇杆。",
        "owner" => "正在独占并核验无线接收器与映射输入。",
        "info-initial" | "info-after-motion" | "info-after-zero" => {
            "正在核验接收器固件与连接状态（INFO）。"
        }
        "uid-initial" | "uid-after-motion" | "uid-after-zero" => "正在核验同一实体手柄（UID）。",
        "motion-prepare" => "正在准备当前左摇杆活动确认，请稍候。",
        "motion-window" => "现在反复转动左摇杆，不要固定在一个方向。",
        "fresh-after-motion" | "fresh-after-zero" => "正在确认同一手柄的新鲜映射输入。",
        "prezero" => "正在执行启动前的零值检查（尚未开放非零输出）。",
        "observers" => "正在建立持续身份与输入监视。",
        "source-ready" => "正在确认指定音源与输出所有权；等待正式就绪。",
        _ => "正在准备无线手柄与指定音源。",
    }
}
pub(super) fn handle_stage(line: &str, status: &mut Value) -> bool {
    let Some(fields) = line.strip_prefix(PREFIX) else {
        return false;
    };
    let mut it = fields.split_ascii_whitespace();
    let Some(phase) = it.next().filter(|s| phase_known(s)) else {
        return true;
    };
    let tick = if phase == "motion-window" {
        let (Some(tick), Some(budget), None) = (it.next(), it.next(), it.next()) else {
            return true;
        };
        if budget != "3000" {
            return true;
        }
        let Ok(tick) = tick.parse::<u32>() else {
            return true;
        };
        Some(tick)
    } else {
        if it.next().is_some() {
            return true;
        }
        None
    };
    status["receiverStartupPhase"] = json!(phase);
    status["receiverStartupTick"] = json!(tick);
    status["message"] = json!(phase_message(phase));
    true
}
pub(super) fn snapshot(status: &mut Value, tick: u32) {
    let start = status["receiverStartupTick"]
        .as_u64()
        .and_then(|t| u32::try_from(t).ok());
    if let Some(object) = status.as_object_mut() {
        object.remove("receiverStartupTick");
    }
    status["receiverStartupRemainingMs"] =
        if status["state"] == "starting" && status["receiverStartupPhase"] == "motion-window" {
            json!(start.map(|s| MOTION_MS.saturating_sub(tick.wrapping_sub(s))))
        } else {
            Value::Null
        };
}
pub(super) fn failure_message(error: &str, status: &mut Value) -> Option<&'static str> {
    // Context from the exact failing engine-stage call covers failures before
    // the next progress message (e.g. physical revalidation/flush).
    if let Some((_, context)) = error.split_once("startup phase=")
        && let Some(phase) = context.split(';').next().filter(|p| phase_known(p))
    {
        status["receiverStartupPhase"] = json!(phase);
    }
    let phase = status["receiverStartupPhase"].as_str().unwrap_or_default();
    let code = error.split(':').next().unwrap_or_default();
    match code {
        "FLYDIGI_RECEIVER_INPUT_NO_REPORT" => {
            Some("启动确认期间未收到新映射输入；请确认手柄已唤醒并重新明确启动。不会自动重试。")
        }
        "FLYDIGI_RECEIVER_INPUT_NO_MOTION" => Some(
            "收到新映射输入，但左摇杆未达到活动确认阈值；下次等提示出现后反复转动，不要固定方向。不会自动重试。",
        ),
        "FLYDIGI_RECEIVER_STARTUP_REVOKED" => {
            Some("启动前授权、音源或设置已撤销；不会继续预检或自动重试。")
        }
        "FLYDIGI_GRIP_IO_TIMEOUT" if phase.starts_with("info-") => {
            Some("启动时接收器 INFO 读取/写入超时，未确认固件与连接；不会自动重试。")
        }
        "FLYDIGI_GRIP_IO_TIMEOUT" if phase.starts_with("uid-") => {
            Some("启动时接收器 UID 读取/写入超时，未确认实体手柄；不会自动重试。")
        }
        "FLYDIGI_GRIP_IO_TIMEOUT"
            if matches!(
                phase,
                "motion-prepare" | "motion-window" | "fresh-after-motion" | "fresh-after-zero"
            ) =>
        {
            Some("启动时映射输入读取超时，无法确认手柄新鲜输入；不会自动重试。")
        }
        "FLYDIGI_GRIP_IO_TIMEOUT" if phase == "prezero" => {
            Some("启动零值检查超时，未确认该次提交结果；不会自动重试。")
        }
        "FLYDIGI_RECEIVER_INPUT" | "FLYDIGI_RECEIVER_IG_REPORT" | "FLYDIGI_RECEIVER_IG_CAPS" => {
            Some("映射输入未通过启动检查；请确认左摇杆与当前手柄，重新明确启动。")
        }
        "FLYDIGI_RECEIVER_INFO" => Some("接收器固件或连接类型未通过严格核验；不会自动重试。"),
        "FLYDIGI_RECEIVER_UID" | "FLYDIGI_RECEIVER_REPAIRED" => {
            Some("未能确认同一实体手柄；不会自动重绑。")
        }
        "FLYDIGI_GRIP_LOCK_BUSY" | "FLYDIGI_RECEIVER_OWNER" => {
            Some("无法取得当前接收器独占权限；请先确认其他手柄应用或旧会话已退出。")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_motion_window_uses_cross_process_clock_and_never_publishes_ready() {
        let mut s = json!({"state":"starting","running":false});
        assert!(handle_stage(
            "FLYDIGI_RECEIVER_STARTUP_STAGE source-prepare",
            &mut s
        ));
        assert!(handle_stage(
            "FLYDIGI_RECEIVER_STARTUP_STAGE motion-prepare",
            &mut s
        ));
        assert_eq!(s["receiverStartupPhase"], "motion-prepare");
        assert!(handle_stage(
            "FLYDIGI_RECEIVER_STARTUP_STAGE motion-window 4294967200 3000",
            &mut s
        ));
        let mut view = s.clone();
        snapshot(&mut view, 904);
        assert_eq!(view["receiverStartupRemainingMs"], 2000);
        assert!(view.get("receiverStartupTick").is_none());
        let mut expired = s.clone();
        snapshot(&mut expired, 3904);
        assert_eq!(expired["receiverStartupRemainingMs"], 0);
        assert!(handle_stage(
            "FLYDIGI_RECEIVER_STARTUP_STAGE motion-window 0 4000",
            &mut s
        ));
        assert_eq!(s["receiverStartupTick"], 4294967200u32);
        assert_eq!(s["running"], false);
        assert!(handle_stage(
            "FLYDIGI_RECEIVER_STARTUP_STAGE uid-after-motion",
            &mut s
        ));
        snapshot(&mut s, 1000);
        assert!(s["receiverStartupRemainingMs"].is_null());
    }
    #[test]
    fn identical_io_timeout_has_stage_specific_messages_and_no_false_output_claim() {
        let mut s = json!({"state":"starting","running":false});
        for (phase, needle) in [
            ("info-initial", "INFO"),
            ("uid-after-zero", "UID"),
            ("motion-window", "映射输入"),
            ("prezero", "零值检查"),
        ] {
            let e = format!(
                "FLYDIGI_GRIP_IO_TIMEOUT: startup phase={phase}; HID read did not complete"
            );
            assert!(failure_message(&e, &mut s).unwrap().contains(needle));
            assert_eq!(s["receiverStartupPhase"], phase);
        }
        assert!(
            failure_message(
                "FLYDIGI_RECEIVER_INPUT_NO_MOTION: startup phase=motion-window; reports=50",
                &mut s
            )
            .unwrap()
            .contains("收到新映射输入")
        );
        assert!(
            failure_message(
                "FLYDIGI_RECEIVER_INPUT_NO_REPORT: startup phase=motion-window; reports=0",
                &mut s
            )
            .unwrap()
            .contains("未收到新映射输入")
        );
        assert_eq!(s["running"], false);
        assert!(s["directGripClear"].is_null());
    }
}
