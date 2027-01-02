// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request } from "./api.js";
import { dsDecision, isolationIssue } from "./ds-bridge.js";
import { $, activeSession, state } from "./state.js";
import { editableDevice } from "./ui.js";

export { isolationIssue };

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

export function dsInputStatus(session) {
  if (state.serviceDisconnected) return "服务连接中断";
  if (bridgeReady(session)) {
    const hz = session.virtualReportRateHz;
    // A measured zero is a valid bridge report rate, not missing data.
    return Number.isFinite(hz)
      ? `桥接写入 ${hz.toFixed(1)} Hz，未验证游戏是否收到`
      : "等待报告刷新率";
  }
  if (session?.state === "starting") return "测量中…";
  if (session?.running) return "等待报告刷新率";
  return "尚未启动 DS 桥接";
}

// The backend exports the raw BRIDGE_LEVELS motion state separately from the
// combined Chinese triggerState. Only a fresh explicit "live" sample counts as
// received; missing, unknown, stale or expired telemetry stays waiting.
const MOTION_TELEMETRY_MAX_AGE_MS = 1000;

// The basic view has no DS panel, so it needs the same saved-state and real
// frame telemetry in a compact form. Only S6 can report motion; an unchecked
// or unsaved setting must never look like received gyro/accel data.
export function dsMotionState(session, decision, profile = state.dualSense, pending = false) {
  if (state.serviceDisconnected) return "服务连接中断";
  if (!decision) return "";
  if (!decision.policy) return "选择支持的手柄后可用";
  if (!decision.visibleControls?.motion) return "此型号不支持体感";
  if (state.loading) return "正在读取配置…";
  if (!profile) return "未读取 DualSense 配置";
  if (pending) return "待保存";
  if (profile.motionEnabled !== true) return "体感关闭";
  if (!bridgeReady(session)) {
    if (session?.state === "starting") return "正在启动桥接";
    if (session?.state === "running") return "等待桥接就绪";
    if (["stopping", "restoring", "error"].includes(session?.state)) return "桥接未就绪";
    return "等待启动 DualSense 兼容";
  }
  const telemetry = session?.motionTelemetry;
  const motionState = telemetry?.state;
  const age = Number(telemetry?.ageMs);
  const fresh = Number.isFinite(age) && age >= 0 && age < MOTION_TELEMETRY_MAX_AGE_MS;
  if (fresh && motionState === "live") return "收到体感帧";
  if (fresh && motionState === "disabled") return "体感关闭";
  if (fresh && motionState === "unsupported") return "此型号不支持体感";
  return "等待体感帧";
}

export function renderBasicMotion(decision, session, profile = state.dualSense) {
  const dsMode = state.mode === "dualsense";
  const supported = dsMode && !!decision?.policy && decision.visibleControls?.motion === true;
  const checkbox = $("basicDsMotion");
  const formCheckbox = checkbox ?? $("dsMotion");
  const pending = !!formCheckbox && formCheckbox.checked !== (profile?.motionEnabled === true);
  const status = dsMode ? dsMotionState(session, decision, profile, pending) : "";
  const row = $("basicDsMotionRow");
  if (row) {
    row.hidden = !supported;
    row.title = "仅 S6 支持；需开启本开关并启动 DualSense 兼容；只有收到手柄在 120 ms 内的有效体感帧才显示「收到体感帧」，不会用摇杆模拟。";
  }
  const note = $("basicDsMotionNote");
  if (note) {
    note.hidden = !dsMode;
    note.textContent = supported
      ? "仅 S6 支持；需开启本开关并启动 DualSense 兼容；只有收到手柄在 120 ms 内的有效体感帧才显示「收到体感帧」，不会用摇杆模拟。"
      : !decision?.policy ? "选择支持的手柄后可用。" : "此型号不支持体感。";
  }
  if (checkbox) checkbox.disabled = state.loading || state.saving || state.resetting || state.serviceDisconnected || !profile;
  const statusNode = $("basicDsMotionState");
  if (statusNode) statusNode.textContent = status;
  const live = $("dsMotionLive");
  if (live) live.textContent = dsMode ? status : "—";
  const liveRow = $("dsMotionLiveRow");
  if (liveRow) liveRow.hidden = !dsMode;
  return status;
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

function browserClasses() {
  return typeof document !== "undefined" ? document.documentElement.classList : null;
}

export function currentDsDecision(device = editableDevice(), isolate = isolationRequested()) {
  const classes = browserClasses();
  return dsDecision({
    device,
    devices: state.devices,
    drivers: state.drivers,
    hasDualSense: !!state.dualSense && !!state.profileTags.dualsense,
    serviceDisconnected: state.serviceDisconnected,
    bridgeNative: classes ? classes.contains("bridge-native") : true,
    forcedIsolation: classes ? classes.contains("bridge-isolated") : false,
    isolationRequested: isolate,
    active: activeSession(),
    demo: state.demo,
    loading: state.loading
  });
}

export function applyDsDecision(decision) {
  const controls = decision.visibleControls;
  const text = (id, value) => {
    const node = $(id);
    if (node && node.textContent !== value) node.textContent = value;
  };
  text("dsSummary", decision.summary);
  text("dsAudioNote", controls.audioOverlayNote || "使用已保存的音频设置，跟随 Windows 默认播放设备的全部声音。");
  text("dsTriggerHint", controls.triggerHint || "");
  for (let index = 0; index < 2; index++) {
    const node = $(`dsMotor${index}`);
    if (node) node.hidden = !controls.shoulders;
  }
  for (const [id, visible] of [
    ["dsMotionRow", controls.motion],
    ["dsEffectsRow", controls.triggerOption === "force"],
    ["dsTriggerVibrationRow", controls.triggerOption === "pulse"]
  ]) {
    const node = $(id);
    if (node) node.hidden = !visible;
  }
  const panel = $("dualsensePanel");
  if (panel) panel.inert = state.loading || !state.dualSense || !decision.validBridge;
}

function renderIsolation(session, drivers, decision) {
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
  const capable = decision.visibleControls.isolation;
  const toggle = $("dsIsolation");
  toggle.checked = enabled;
  toggle.disabled = forced || active || state.busy || state.loading || state.serviceDisconnected
    || !state.selectedId || (!enabled && !!issue) || !capable;
  const clear = $("dsIsolationClear");
  if (clear) {
    clear.hidden = forced || active || capable || !enabled || state.busy || state.loading
      || state.serviceDisconnected || !state.selectedId;
  }
  let hint;
  if (state.serviceDisconnected) hint = "本地服务连接中断，暂时无法确认隔离状态。";
  else if (!capable) {
    hint = forced
      ? "当前启动器强制隔离，此型号不支持；请使用普通桥接构建。"
      : enabled
        ? "当前型号不支持实体手柄隔离。请关闭此设备的隔离后继续。"
        : "当前型号不支持实体手柄隔离；游戏可能同时看到实体和虚拟设备，无法保证游戏优先选中 DualSense。";
  }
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
  const label = !capable ? "原生预览 · 实体手柄仍可见"
    : enabled ? "隔离预览 · HidHide + USB/IP" : "原生预览 · 实体手柄仍可见";
  if ($("dualSenseState").textContent !== label) $("dualSenseState").textContent = label;
  $("dsDriverCheck").textContent = drivers?.usbMessage ? label + " · " + drivers.usbMessage
    : drivers?.message || "正在检查桥接环境…";
}

export function confirmVisiblePad() {
  const dialog = $("dsConfirm");
  if (dialog.open) return Promise.resolve(false);
  dialog.dataset.device = state.selectedId;
  dialog.returnValue = "cancel";
  const decision = currentDsDecision();
  $("dsConfirmHint").textContent = !decision.visibleControls.isolation
    ? "此型号不支持实体手柄隔离，游戏可能同时看到实体和虚拟手柄，无法保证游戏优先选中 DualSense。"
    : isolationIssue(state.drivers)
      || "想避免双输入？点「取消」，在首页开启「实体手柄隔离」后再启动。";
  dialog.showModal();
  return new Promise(resolve => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "continue"), { once: true });
  });
}

// Mirror the single-controller checks in StudioService.SelectBridgeTarget.
// The service still rescans under the session lock before opening a device.
export function dsStartIssue(device, devices, drivers, isolate = false) {
  const classes = browserClasses();
  const decision = dsDecision({
    device,
    devices,
    drivers,
    hasDualSense: !!state.dualSense && !!state.profileTags.dualsense,
    serviceDisconnected: state.serviceDisconnected,
    bridgeNative: classes ? classes.contains("bridge-native") : true,
    forcedIsolation: classes ? classes.contains("bridge-isolated") : false,
    isolationRequested: isolate,
    active: activeSession(),
    demo: state.demo,
    loading: state.loading
  });
  return decision.canStart ? "" : decision.reason;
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
  const decision = currentDsDecision(editableDevice(), isolationRequested());
  renderDriverStatus(drivers);
  renderIsolation(session, drivers, decision);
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
  $("dsInputCheck").textContent = dsInputStatus(session);
  const channels = decision.visibleControls.shoulders
    ? [["肩部","shoulder"],["握把","grip"],["扳机","trigger"]]
    : [["握把","grip"],["扳机","trigger"]];
  $("dsFeedbackCheck").textContent = bridgeReady(session)
    ? (session.dualSenseAudio ? "游戏反馈 · " : "") + channels.map(([label,key]) =>
        label + " " + session[key+"Left"] + "/" + session[key+"Right"] + "%"
      ).join(" · ") + " · " + session.triggerState : "等待桥接";
}
