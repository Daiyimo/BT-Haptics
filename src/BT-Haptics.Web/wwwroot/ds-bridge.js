// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
// Pure DualSense bridge policy decisions shared by device refresh and runtime redraws.

export const DS_REASONS = {
  unsupported_product: "当前设备还没有可用的 DS 输出方案",
  session_attached: "请先停止当前桥接，等待手柄重新出现",
  ambiguous_device: "同型号请只连接一只，再刷新",
  control_unavailable: "退出北通智控，检查 USB 或接收器，再刷新",
  input_unavailable: "切至 XInput 模式并唤醒手柄",
  standby: "手动唤醒手柄后刷新"
};

const POLICIES = {
  S6: {
    shoulders: true,
    triggerKind: "force",
    motion: true,
    isolation: true,
    summary: "六通道 · 肩键、握把及自适应扳机",
    audioOverlayNote: "游戏控制扳机时，音频仅作用于可用的握把和肩部。"
  },
  F4: {
    shoulders: false,
    triggerKind: "force",
    motion: false,
    isolation: false,
    summary: "四通道 · 握把及自适应扳机",
    audioOverlayNote: "游戏控制扳机时，音频仅作用于握把。"
  },
  R4: {
    shoulders: false,
    triggerKind: "rumble",
    motion: false,
    isolation: false,
    summary: "四通道 · 握把反馈，支持音频扳机振动",
    audioOverlayNote: "游戏控制扳机时，音频仅作用于握把。"
  },
  G4: {
    shoulders: false,
    triggerKind: "none",
    motion: false,
    isolation: false,
    summary: "此型号当前仅启用握把反馈，按键和扳机输入可用",
    audioOverlayNote: "音频仅作用于握把。"
  }
};

const TRIGGER_HINTS = {
  force: "扳机力反馈默认关闭。启用并保存后，还需要游戏发送 DualSense 扳机指令。普通震动不会自动转换成扳机阻力。体感轴向与比例尚待实测。",
  pulse: "模拟游戏扳机振动（无阻力效果）。保存后，游戏扳机脉冲会按行程转换为线性扳机振动，不提供阻力、卡点或完整 DualSense 效果。",
  none: "此型号当前仅启用握把反馈，按键和扳机输入可用；音频扳机振动也不会输出。"
};

export function reasonMessage(reason) {
  return DS_REASONS[reason] || "设备信息无效或当前不可用，请刷新设备后重试。";
}

export function isolationIssue(drivers) {
  if (!drivers) return "正在检测 HidHide…";
  if (drivers.hidHideInstalled == null) return "无法确认 HidHide 安装状态，请检查「环境与设置」。";
  if (!drivers.hidHideInstalled) return "尚未安装 HidHide，可在「环境与设置」下载。";
  if (!drivers.hidHideCliAvailable) return "未找到 HidHide 命令行工具，请修复安装。";
  return "";
}

// Validate the public DTO before trusting any capability. A missing object,
// unknown version or internal contradiction blocks the UI instead of guessing.
export function dsBridge(device) {
  const ds = device?.dsBridge;
  if (!ds || typeof ds !== "object" || Array.isArray(ds)) return null;
  if (ds.version !== 1) return null;
  const spec = POLICIES[ds.policy];
  if (!spec) return null;
  if (typeof ds.eligible !== "boolean") return null;
  if (ds.reason !== null && (typeof ds.reason !== "string" || !ds.reason)) return null;
  if (ds.eligible && ds.reason !== null) return null;
  if (!ds.eligible && ds.reason === null) return null;
  if (ds.shoulders !== spec.shoulders || ds.triggerKind !== spec.triggerKind ||
      ds.motion !== spec.motion || ds.isolation !== spec.isolation) return null;
  if (typeof ds.pulseEmulation !== "boolean") return null;
  if (ds.policy !== "R4" && ds.pulseEmulation) return null;
  if (ds.eligible) {
    if (device.input !== true || device.access !== "ready" || device.direct !== true ||
        device.nativeRhythm !== true || device.sessionAttached === true ||
        device.shoulders !== spec.shoulders) return null;
  }
  return ds;
}

export function dsDecision({
  device = null,
  devices = [],
  drivers = null,
  hasDualSense = false,
  serviceDisconnected = false,
  bridgeNative = true,
  forcedIsolation = false,
  isolationRequested = false,
  active = false,
  demo = false,
  loading = false
} = {}) {
  const bridge = dsBridge(device);
  const spec = bridge ? POLICIES[bridge.policy] : null;
  const visibleControls = spec ? {
    shoulders: spec.shoulders,
    grips: true,
    motion: spec.motion,
    triggerOption: spec.triggerKind === "force" && device?.dsBridge?.triggerKind === "force"
      ? "force" : bridge?.triggerKind === "rumble" && bridge.pulseEmulation ? "pulse" : "none",
    isolation: spec.isolation,
    sticks: true,
    touch: true,
    audioOverlayNote: spec.audioOverlayNote,
    triggerHint: TRIGGER_HINTS[
      spec.triggerKind === "force" ? "force" : bridge?.triggerKind === "rumble" && bridge.pulseEmulation ? "pulse" : "none"
    ]
  } : {
    shoulders: false, grips: false, motion: false, triggerOption: "none", isolation: false,
    sticks: false, touch: false, audioOverlayNote: "", triggerHint: ""
  };
  const summary = spec
    ? spec.summary + (bridge.policy === "R4" && bridge.pulseEmulation
      ? " · 模拟游戏扳机振动（无阻力效果）" : "")
    : "当前设备没有可用的 DualSense 输出方案";
  let reason = "";
  let canSelect = false;
  let canStart = false;
  if (!bridgeNative) {
    reason = "当前构建未启用 DualSense 桥接，请使用完整版。";
  } else if (!bridge) {
    reason = "设备信息无效，请刷新设备或更新到最新版本。";
  } else if (active) {
    reason = "请先停止当前会话。";
  } else {
    canSelect = true;
    if (demo) {
      reason = "演示模式不会启动真实会话。";
    } else if (loading) {
      reason = "正在读取配置…";
    } else if (!device) {
      reason = "接入一台兼容手柄并切换到 XInput 后刷新。";
    } else if (devices.filter(item => item.pid === device.pid).length !== 1) {
      reason = "同型号请只连接一只，再刷新。";
    } else if (!bridge.eligible || bridge.reason !== null) {
      reason = reasonMessage(bridge.reason);
    } else if (serviceDisconnected) {
      reason = "本地服务连接中断，请从托盘重新打开。";
    } else if (!hasDualSense) {
      reason = "未读取到 DualSense 配置，请刷新手柄。";
    } else if ((forcedIsolation || isolationRequested) && !spec.isolation) {
      reason = forcedIsolation
        ? "当前启动器强制隔离，此型号不支持；请使用普通桥接构建。"
        : "当前型号不支持实体手柄隔离。请关闭此设备的隔离后继续，或改用普通桥接构建。";
    } else if ((forcedIsolation || isolationRequested) && isolationIssue(drivers)) {
      reason = isolationIssue(drivers);
    } else if (!drivers?.previewReady) {
      reason = drivers?.message || "正在检查 USB/IP 控制器…";
    } else {
      canStart = true;
    }
  }
  return {
    canSelect,
    canStart,
    reason,
    visibleControls,
    summary,
    policy: bridge?.policy ?? null,
    validBridge: !!bridge,
    bridge
  };
}
