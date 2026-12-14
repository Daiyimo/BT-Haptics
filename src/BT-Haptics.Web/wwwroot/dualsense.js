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
    session.dualSenseStage === "bridge-ready";
}

function renderDsChecks(session, drivers) {
  $("dsCheckFormats").disabled = state.serviceDisconnected || !!formatScan;
  if (state.serviceDisconnected) {
    for (const id of ["dsDriverCheck","dsBridgeCheck","dsInputCheck","dsFeedbackCheck","dsLiveState"])
      $(id).textContent = "服务连接中断";
    $("dsLiveRate").textContent = "— Hz";
    return;
  }
  $("dsDriverCheck").textContent = !drivers ? "等待检查"
    : !drivers.hidHideInstalled ? "缺少 HidHide"
    : drivers.usbControllerCount > 1 ? "USB/IP 控制器冲突"
    : !drivers.usbReady ? (drivers.usbMessage || "USB/IP 未就绪") : "HidHide 与 USB/IP 已就绪";
  const stages = {starting:"正在启动", isolating:"正在隔离实体手柄", "bridge-ready":"桥接报告已就绪",
    "stop-requested":"已请求停止，等待桥接确认", restoring:"正在恢复实体手柄", "bridge-stopped":"已退出，请确认实体手柄恢复",
    "restore-unconfirmed":"恢复未确认", "start-failed":"启动失败"};
  $("dsBridgeCheck").textContent = stages[session?.dualSenseStage] || "未启动";
  const hz = session?.virtualReportRateHz;
  $("dsInputCheck").textContent = bridgeReady(session) && Number.isFinite(hz) && hz > 0
    ? `桥接写入 ${hz.toFixed(1)} Hz，未验证游戏是否收到` : "尚无可确认的报告";
  $("dsFeedbackCheck").textContent = session?.dualSenseAudioWarning ? "桥接报告音频异常，请检查输出设备" : "未验证";
}

export { bridgeReady };
export { resetFormatScan };
export { checkRenderFormats };

export { renderDsChecks };
