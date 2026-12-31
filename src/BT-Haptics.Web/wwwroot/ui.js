// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, activeSession, hasModeProfile, demoDevice, state } from "./state.js";
import { audioRoute } from "./hardware-capabilities.js";

export function liveMixIssue() {
  if (!activeSession()) return "";
  if (state.mode !== "audio" || state.session.engine === "DualSense 桥接")
    return "DS 兼容使用游戏原生反馈。请停止 DS 兼容后切换到音频触觉。";
  if (!state.activeDevice || state.activeDevice.id !== state.selectedId)
    return "请在左侧选择正在输出的手柄，再切换方案。";
  if (!state.session.running || !state.session.sessionId || !["running","waiting"].includes(state.session.state))
    return "请等待音频触觉就绪后再切换方案。";
  if (["Rust · FH5 遥测", "Rust · Forza 遥测"].includes(state.session.engine))
    return "赛车遥测使用独立数据源，请先停止遥测。";
  if (state.session.engine === "Rust · XInput")
    return "连续模式仅输出握把，请停止后切换到节奏脉冲或自适应游戏触觉。";
  return "";
}

export function savedMixLocked() {
  return !!(state.presetsBusy || state.busy || state.saving || state.motorTesting || state.resetting ||
    state.serviceDisconnected || !state.profile || !state.profileTags?.audio ||
    (activeSession() && (state.mode !== "audio" ||
      (state.session.engine !== "Rust · XInput" && liveMixIssue()))));
}

export function selectedDevice() {
  return state.devices.find(device => device.id === state.selectedId) || null;
}

export function selectedSnapshotDevice() {
  if (selectedDevice() || state.demo) return null;
  return state.selectedSnapshot?.id === state.selectedId ? state.selectedSnapshot : null;
}

export function displayDevice() {
  return selectedDevice() || selectedSnapshotDevice();
}

export function editableDevice() {
  // Draft editing keeps the last known capabilities, while every physical
  // action continues to use selectedDevice() and therefore fails closed.
  return state.demo ? demoDevice : displayDevice();
}

function defaultConfirm(message) {
  return typeof globalThis.confirm === "function" ? globalThis.confirm(message) : false;
}

// Actions that replace a mode must not silently discard edits that were not saved yet.
export function confirmDiscardUnsaved(message, mode = state.mode, ask = defaultConfirm) {
  return !state.dirty.has(mode) || !!ask(message);
}

function renderChannelOverrides() {
  const route = audioRoute(editableDevice(), state.profile);
  const fixed = [4, 5].filter(i => route.channels[i] && state.profile?.channels?.[i] && !state.profile.channels[i].followTriggerResponse);
  $("followTriggerResponse").hidden = !fixed.length;
  $("triggerResponseScope").textContent = fixed.length === 2
    ? "左右扳机都使用独立灵敏度和门限。恢复跟随后保留各自频段曲线。"
    : fixed.length ? `共用灵敏度和门限只影响${fixed[0] === 4 ? "右" : "左"}扳机。`
    : "左右扳机均跟随共用灵敏度和门限。";
  const names = ["左肩键", "右肩键", "左握把", "右握把", "左扳机", "右扳机"];
  const overrides = names.filter((_,i) => route.channels[i] && state.profile?.channels?.[i]);
  const note = $("channelOverrideNotice");
  note.hidden = !overrides.length;
  note.textContent = `独立通道已启用：${overrides.join("、")}。肩键／握把的整组调节会同步到左右独立通道；频段曲线保留。扳机独立强度请在左右扳机卡片调节。`;
}

export function markDirty(mode = "audio") {
  if (state.loading || !hasModeProfile(mode)) return;
  if (!state.keepSourceModeUndo) state.sourceModeUndo = null;
  if (state.demo) return renderChannelOverrides();
  state.dirty.add(mode);
  state.editRevision++;
  renderSaveState();
}

export function renderSaveState() {
  const dirty = state.dirty.has(state.mode);
  const ready = hasModeProfile();
  const missingTarget = !state.demo && !selectedDevice() && !!state.selectedId;
  const receiverRun=activeSession() && state.mode==="audio" && state.activeDevice?.id===state.selectedId &&
    (state.session?.receiverProcess===true || state.session?.receiverValidation===true);
  const status = $("saveState");
  status.textContent = missingTarget ? "设备已断开 · 草稿已保留"
    : state.demo ? "仅供演示" : state.loading ? "正在读取配置" : !ready ? "配置未加载"
    : receiverRun ? "停止无线会话后再调参或保存" : state.saving ? "正在保存" : dirty ? "有未保存修改" : "配置已保存";
  status.classList.toggle("dirty", dirty);
  $("saveProfile").disabled = receiverRun || state.demo || missingTarget || !ready || state.loading || state.saving || state.resetting || !dirty;
  $("basicSave").disabled = $("saveProfile").disabled;
  $("resetProfile").disabled = missingTarget || !ready || state.loading || state.saving || state.resetting || activeSession() || state.motorTesting;
  $("restoreProfile").disabled = state.demo || $("resetProfile").disabled;
  for (const id of ["addPreset", "importPresets"]) {
    $(id).disabled = state.demo || missingTarget || !state.profile || state.loading || state.saving || state.resetting || state.presetsBusy || !state.presetTag;
  }
  $("exportPresets").disabled = state.demo || missingTarget || !state.profile || state.loading || state.saving || state.resetting || state.presetsBusy;
  $("restorePresets").disabled = $("exportPresets").disabled || !state.presetTag;
  $("restorePresets").title = state.presetTag ? "" : "请先刷新设备，重新读取预设列表";
  renderChannelOverrides();
}

export function setRange(id, value, outputId, suffix = "%") {
  const input = $(id);
  input.value = value;
  if (outputId) $(outputId).textContent = `${input.value}${suffix}`;
}
