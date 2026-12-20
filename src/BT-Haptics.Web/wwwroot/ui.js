// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, activeSession, hasModeProfile, demoDevice, state } from "./state.js";

export function savedMixLocked() {
  return !!(state.presetsBusy || state.busy || state.saving || state.motorTesting || state.resetting ||
    (activeSession() && (state.mode !== "audio" || state.profile?.audioResponse === "adaptive" ||
      state.session.engine === "Rust · 自适应游戏触觉")));
}

export function selectedDevice() {
  return state.devices.find(device => device.id === state.selectedId) || null;
}

export function editableDevice() {
  return state.demo ? demoDevice : selectedDevice();
}

function defaultConfirm(message) {
  return typeof globalThis.confirm === "function" ? globalThis.confirm(message) : false;
}

// Actions that replace a mode must not silently discard edits that were not saved yet.
export function confirmDiscardUnsaved(message, mode = state.mode, ask = defaultConfirm) {
  return !state.dirty.has(mode) || !!ask(message);
}

function renderChannelOverrides() {
  const fixed = [4, 5].filter(i => state.profile?.channels?.[i] && !state.profile.channels[i].followTriggerResponse);
  $("followTriggerResponse").hidden = !fixed.length;
  $("triggerResponseScope").textContent = fixed.length === 2
    ? "左右扳机都使用独立灵敏度和门限。恢复跟随后保留各自频段曲线。"
    : fixed.length ? `共用灵敏度和门限只影响${fixed[0] === 4 ? "右" : "左"}扳机。`
    : "左右扳机均跟随共用灵敏度和门限。";
  const names = ["左肩键", "右肩键", "左握把", "右握把", "左扳机", "右扳机"];
  const overrides = names.filter((_,i) => (i >= 2 || editableDevice()?.shoulders !== false) && state.profile?.channels?.[i]);
  const note = $("channelOverrideNotice");
  note.hidden = !overrides.length;
  note.textContent = `独立通道已启用：${overrides.join("、")}。肩键／握把的整组调节会同步到左右独立通道；频段曲线保留。扳机独立强度请在左右扳机卡片调节。`;
}

export function markDirty(mode = "audio") {
  if (state.loading || !hasModeProfile(mode)) return;
  if (state.demo) return renderChannelOverrides();
  state.dirty.add(mode);
  state.editRevision++;
  renderSaveState();
}

export function renderSaveState() {
  const dirty = state.dirty.has(state.mode);
  const ready = hasModeProfile();
  const status = $("saveState");
  status.textContent = state.demo ? "仅供演示" : state.loading ? "正在读取配置" : !ready ? "配置未加载"
    : state.saving ? "正在保存" : dirty ? "有未保存修改" : "配置已保存";
  status.classList.toggle("dirty", dirty);
  $("saveProfile").disabled = state.demo || !ready || state.loading || state.saving || state.resetting || !dirty;
  $("resetProfile").disabled = !ready || state.loading || state.saving || state.resetting || activeSession() || state.motorTesting;
  $("restoreProfile").disabled = state.demo || $("resetProfile").disabled;
  for (const id of ["addPreset", "importPresets"]) {
    $(id).disabled = state.demo || !state.profile || state.loading || state.saving || state.resetting || state.presetsBusy || !state.presetTag;
  }
  $("exportPresets").disabled = state.demo || !state.profile || state.loading || state.saving || state.resetting || state.presetsBusy;
  $("restorePresets").disabled = $("exportPresets").disabled || !state.presetTag;
  $("restorePresets").title = state.presetTag ? "" : "请先刷新设备，重新读取预设列表";
  renderChannelOverrides();
}

export function setRange(id, value, outputId, suffix = "%") {
  const input = $(id);
  input.value = value;
  if (outputId) $(outputId).textContent = `${input.value}${suffix}`;
}
