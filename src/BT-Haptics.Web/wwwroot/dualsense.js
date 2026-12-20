// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request } from "./api.js";
import { $, state } from "./state.js";

let formatScan;

export function resetFormatScan() {
  formatScan?.abort();
  formatScan = null;
  $("dsFormats").replaceChildren();
  $("dsFormatSummary").textContent = "只读取 Windows 播放设备的声道数和采样率，不录音、不切换设备。";
}

export async function checkRenderFormats() {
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

export function bridgeReady(session) {
  return !state.serviceDisconnected && session?.state === "running" && session.running &&
    session.dualSenseStage === "native-ready";
}

// Mirror the single-controller checks in StudioService.SelectBridgeTarget.
// The service still rescans under the session lock before opening a device.
export function dsStartIssue(device, devices, drivers) {
  if (state.serviceDisconnected) return "本地服务连接中断，请从托盘重新打开。";
  if (!device) return "接入一台鲲鹏 70 6D，切换至 XInput 后刷新。";
  if (devices.filter(d => d.pid === device.pid).length !== 1) return "相同 PID 的手柄请只连接一台，以便识别 XInput 输入。";
  if (device.shoulders === false) return "当前 DS 桥接仅支持鲲鹏 70 6D 系列。";
  if (!device.input) return "未匹配唯一的 XInput 输入，请检查手柄模式后刷新。";
  if (!device.nativeRhythm || device.access !== "ready" || device.sessionAttached)
    return "控制接口不可用。请退出北通智控后刷新。";
  if (!state.dualSense || !state.profileTags.dualsense) return "未读取到 DualSense 配置，请刷新手柄。";
  if (!drivers?.previewReady) return drivers?.message || "正在检查 USB/IP 控制器…";
  return "";
}

function renderDriverStatus(drivers) {
  function show(id, text, tone = "") {
    const node = $(id);
    if (node.textContent !== text) node.textContent = text;
    if (node.dataset.tone !== tone) node.dataset.tone = tone;
  }
  if (state.serviceDisconnected || !drivers) {
    const message = state.serviceDisconnected ? "服务连接中断，无法检测" : "正在检测…";
    show("usbDriverStatus", message);
    show("hidHideDriverStatus", message);
    return;
  }
  const { usbInstalled, usbControllerCount: count, hidHideInstalled, hidHideCliAvailable } = drivers;
  const installation = installed => installed == null ? "无法确认安装状态" : installed ? "已安装" : "未安装";
  const usb = count === 1 ? "已安装 · 1 个 USB/IP 控制器已启用，启动时验证挂接"
    : count > 1 ? `已安装 · ${count} 个控制器冲突，请只启用一个`
    : count === 0 ? (usbInstalled === false ? "未安装 · 启动 DS 兼容需要此驱动" : `${installation(usbInstalled)} · 控制器未启用`)
    : `${installation(usbInstalled)} · 无法读取控制器状态`;
  show("usbDriverStatus", usb, count === 1 ? "ok" : "warn");
  const cli = hidHideCliAvailable ? " · 已找到命令行工具" : hidHideInstalled ? " · 未找到命令行工具，请修复安装 HidHide 后重启托盘程序" : "";
  show("hidHideDriverStatus", installation(hidHideInstalled) + cli,
    hidHideInstalled ? (hidHideCliAvailable ? "ok" : "warn") : "");
}

export function renderDsChecks(session, drivers) {
  renderDriverStatus(drivers);
  $("dsCheckFormats").disabled = state.serviceDisconnected || !!formatScan;
  if (state.serviceDisconnected) {
    for (const id of ["dsDriverCheck","dsBridgeCheck","dsInputCheck","dsFeedbackCheck","dsLiveState"])
      $(id).textContent = "服务连接中断";
    $("dsLiveRate").textContent = "— Hz";
    return;
  }
  $("dsDriverCheck").textContent = drivers?.message || "正在检查桥接环境…";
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
