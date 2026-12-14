// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state, activeSession } from "./state.js";
import { request } from "./api.js";
import { renderSession } from "./workspace.js";
let formatScan;
function resetFormatScan() {
  formatScan?.abort();
  formatScan = null;
  $("dsFormats").replaceChildren();
  $("dsFormatSummary").textContent = "只读取 Windows 播放设备的声道数和采样率，不录音、不切换设备。";
}

async function checkRenderFormats() {
  if (state.serviceDisconnected || formatScan) return;
  const scan = formatScan = new AbortController();
  $("dsCheckFormats").disabled = true;
  const summary = $("dsFormatSummary");
  summary.textContent = "正在检查 Windows 播放设备…";
  $("dsFormats").replaceChildren();
  try {
    const formats = await request("/api/audio/render-formats", {signal:scan.signal, cache:"no-store"});
    if (scan.signal.aborted) return;
    for (const format of formats) {
      const row = document.createElement("li");
      const info = format.channels && format.rateHz ? format.channels + " 声道 · " + format.rateHz / 1000 + " kHz" : "格式未知";
      row.textContent = format.name + " · " + info;
      $("dsFormats").append(row);
    }
    summary.textContent = formats.some(item => item.channels === 4)
      ? "发现四声道播放设备。仅凭声道数无法确认 DualSense 身份或游戏触觉信号。"
      : "未发现四声道播放设备。请在启动 DS 兼容后复查，普通游戏音频触觉仍可单独使用。";
  } catch (error) {
    if (!scan.signal.aborted) summary.textContent = "检查失败 · " + error.message;
  } finally {
    if (formatScan === scan) {
      formatScan = null;
      $("dsCheckFormats").disabled = state.serviceDisconnected;
    }
  }
}

function bridgeReady(session) {
  return !state.serviceDisconnected && session?.state === "running" && session.running &&
    session.dualSenseStage === "native-ready";
}

function renderDsChecks(session, drivers) {
  $("dsCheckFormats").disabled = state.serviceDisconnected || !!formatScan;
  if (state.serviceDisconnected) {
    for (const id of ["dsDriverCheck","dsBridgeCheck","dsInputCheck","dsFeedbackCheck","dsLiveState"])
      $(id).textContent = "服务连接中断";
    $("dsLiveRate").textContent = "— Hz";
    return;
  }
  $("dsDriverCheck").textContent = document.documentElement.classList.contains("bridge-isolated")
    ? "启动时检查 USB/IP 和 HidHide" : "启动时检查 USB/IP，不隐藏实体手柄";
  const stages = {
    "native-ready":"桥接已就绪", "native-stopping":"正在清理", "native-failed":"桥接异常",
    "native-stopped":"已停止", starting:"正在启动", "start-failed":"启动失败"
  };
  $("dsBridgeCheck").textContent = stages[session?.dualSenseStage] || "未启动";
  const hz = session?.virtualReportRateHz;
  $("dsInputCheck").textContent = bridgeReady(session) && Number.isFinite(hz) && hz > 0
    ? `桥接写入 ${hz.toFixed(1)} Hz，未验证游戏是否收到` : "尚无可确认的报告";
  $("dsFeedbackCheck").textContent = bridgeReady(session)
    ? ["肩部","握把","扳机"].map((label,i) => {
        const k = ["shoulder","grip","trigger"][i];
        return label + " " + session[k+"Left"] + "/" + session[k+"Right"] + "%";
      }).join(" · ") + " · " + session.triggerState : "等待桥接";
}

export { bridgeReady };
export { resetFormatScan };
export { checkRenderFormats };

export { renderDsChecks };
