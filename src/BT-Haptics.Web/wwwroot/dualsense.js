// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request } from "./api.js";
import { $, activeSession, state } from "./state.js";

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

// Remember only a deliberate choice for this device. Never activate HidHide on detection.
const isolationChoices = new Map();
const isolationKey = id => "bth-isolation:" + id;

export function isolationRequested() {
  if (document.documentElement.classList.contains("bridge-isolated")) return true;
  const id = state.selectedId;
  if (!id) return false;
  if (!isolationChoices.has(id)) {
    let enabled = false;
    try { enabled = localStorage.getItem(isolationKey(id)) === "1"; } catch {}
    isolationChoices.set(id, enabled);
  }
  return isolationChoices.get(id);
}

export function setIsolationChoice(enabled) {
  const id = state.selectedId;
  if (!id || activeSession() || state.busy || (enabled && isolationIssue(state.drivers))) return;
  isolationChoices.set(id, enabled);
  try {
    if (enabled) localStorage.setItem(isolationKey(id), "1");
    else localStorage.removeItem(isolationKey(id));
  } catch { /* Private browsing may allow only the in-memory preference. */ }
}

function isolationIssue(drivers) {
  if (!drivers) return "正在检测 HidHide…";
  if (drivers.hidHideInstalled == null) return "无法确认 HidHide 安装状态，请检查「环境与设置」。";
  if (!drivers.hidHideInstalled) return "尚未安装 HidHide，可在「环境与设置」下载。";
  if (!drivers.hidHideCliAvailable) return "未找到 HidHide 命令行工具，请修复安装。";
  return "";
}

function renderIsolation(session, drivers) {
  const active = activeSession(session);
  const ds = state.mode === "dualsense";
  $("dsIsolationRow").hidden = !ds;
  const dialog = $("dsConfirm");
  if (dialog.open && (active || !ds || state.serviceDisconnected || dialog.dataset.device !== state.selectedId))
    dialog.close("cancel");
  if (!ds) return;
  const forced = document.documentElement.classList.contains("bridge-isolated");
  const enabled = active ? !!session.dualSenseIsolation : isolationRequested();
  const issue = isolationIssue(drivers);
  const toggle = $("dsIsolation");
  toggle.checked = enabled;
  toggle.disabled = forced || active || state.busy || state.loading || state.serviceDisconnected
    || !state.selectedId || (!enabled && !!issue);
  let hint;
  if (state.serviceDisconnected) hint = "本地服务连接中断，暂时无法确认隔离状态。";
  else if (active) hint = !enabled ? "实体手柄仍可见。停止兼容后可调整隔离。"
    : bridgeReady(session) ? "实体手柄已隔离，停止兼容后自动恢复。"
    : session.state === "starting" ? "正在准备隔离…" : "等待确认实体手柄恢复。";
  else if (issue) hint = issue;
  else if (document.documentElement.classList.contains("bridge-cycle"))
    hint = "启动和停止时将临时重连 USB 端口，需要管理员权限。";
  else if (forced) hint = "启动器已指定隔离，停止兼容时自动恢复。";
  else if (!state.selectedId) hint = "已检测到 HidHide，连接支持的手柄后可开启。";
  else hint = enabled ? "启动时隐藏这台手柄，停止后恢复。请先退出游戏和 Steam。"
    : "已检测到 HidHide。开启后可避免游戏同时识别两个手柄。";
  if ($("dsIsolationNote").textContent !== hint) $("dsIsolationNote").textContent = hint;
  const label = enabled ? "隔离预览 · HidHide + USB/IP" : "原生预览 · 实体手柄仍可见";
  if ($("dualSenseState").textContent !== label) $("dualSenseState").textContent = label;
  $("dsDriverCheck").textContent = drivers?.usbMessage ? label + " · " + drivers.usbMessage
    : drivers?.message || "正在检查桥接环境…";
}

export function confirmVisiblePad() {
  const dialog = $("dsConfirm");
  if (dialog.open) return Promise.resolve(false);
  dialog.dataset.device = state.selectedId;
  dialog.returnValue = "cancel";
  $("dsConfirmHint").textContent = isolationIssue(state.drivers)
    || "想避免双输入？点「取消」，在首页开启「实体手柄隔离」后再启动。";
  dialog.showModal();
  return new Promise(resolve => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "continue"), { once: true });
  });
}

// Mirror the single-controller checks in StudioService.SelectBridgeTarget.
// The service still rescans under the session lock before opening a device.
export function dsStartIssue(device, devices, drivers, isolate = false) {
  if (state.serviceDisconnected) return "本地服务连接中断，请从托盘重新打开。";
  if (!device) return "接入一台鲲鹏 70 6D，切换至 XInput 后刷新。";
  if (devices.filter(d => d.pid === device.pid).length !== 1) return "相同 PID 的手柄请只连接一台，以便识别 XInput 输入。";
  if (device.shoulders === false) return "当前 DS 桥接仅支持鲲鹏 70 6D 系列。";
  if (!device.input) return "未匹配唯一的 XInput 输入，请检查手柄模式后刷新。";
  if (!device.nativeRhythm || device.access !== "ready" || device.sessionAttached)
    return "控制接口不可用。请退出北通智控后刷新。";
  if (!state.dualSense || !state.profileTags.dualsense) return "未读取到 DualSense 配置，请刷新手柄。";
  if (isolate && isolationIssue(drivers)) return isolationIssue(drivers);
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
  renderIsolation(session, drivers);
  $("dsCheckFormats").disabled = state.serviceDisconnected || !!formatScan;
  if (state.serviceDisconnected) {
    for (const id of ["dsDriverCheck","dsBridgeCheck","dsInputCheck","dsFeedbackCheck","dsLiveState"])
      $(id).textContent = "服务连接中断";
    $("dsLiveRate").textContent = "— Hz";
    return;
  }
  const stages = {
    "native-ready":"桥接已就绪", "native-stopping":"正在清理", "native-failed":"桥接异常",
    "native-stopped":"已停止", starting:"正在启动", "start-failed":"启动失败"
  };
  $("dsBridgeCheck").textContent = stages[session?.dualSenseStage] || "未启动";
  const hz = session?.virtualReportRateHz;
  $("dsInputCheck").textContent = bridgeReady(session) && Number.isFinite(hz) && hz > 0
    ? `桥接写入 ${hz.toFixed(1)} Hz，未验证游戏是否收到` : "尚无可确认的报告";
  $("dsFeedbackCheck").textContent = bridgeReady(session)
    ? (session.dualSenseAudio ? "游戏反馈 · " : "") + ["肩部","握把","扳机"].map((label,i) => {
        const k = ["shoulder","grip","trigger"][i];
        return label + " " + session[k+"Left"] + "/" + session[k+"Right"] + "%";
      }).join(" · ") + " · " + session.triggerState : "等待桥接";
}
