// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request, toast } from "./api.js";
import { renderFlydigiCatalog } from "./flydigi-catalog.js";
import { cloneProfile, readProfileFromForm, sanitizeProfileForDevice } from "./channels.js";
import { updateGameAvailability } from "./game-presets.js";
import { applyLiveMix, applyProfileToForm, setMode } from "./profile.js";
import { navigateTo } from "./routing.js";
import { adapterInputSwitchNotice, applyReplacementSourceMode, sourceModeLabel, sourceModeOf, sourceModeSwitchNotice } from "./source-modes.js";
import { $, activeSession, state } from "./state.js";
import { refreshTriggerPresets } from "./trigger-tuning.js";
import { confirmDiscardUnsaved, editableDevice, markDirty, renderSaveState, savedMixLocked, selectedDevice } from "./ui.js";
import { capabilityControls } from "./hardware-capabilities.js";

export function presetApplyIssue(preset) {
  if (!state.demo && !selectedDevice()) return "设备已断开，草稿已保留；重新连接后再应用预设。";
  if (!state.profile) return "手柄配置尚未加载，请重新读取后再应用预设。";
  if (!state.profileTags?.audio) return "配置版本尚未加载，请重新读取后再应用预设。";
  if (!preset?.settings) return "预设数据不完整，请重新读取后再应用预设。";
  return "";
}

export function renderPresets() {
  renderFlydigiCatalog();
  updateGameAvailability();
  refreshTriggerPresets();
  const list = $("presetList");
  list.replaceChildren();
  const device = selectedDevice();
  $("presetDevice").textContent = device ? device.name : "连接手柄后即可管理该型号的预设。";
  $("presetOffline").hidden = !state.demo;
  if (!device) return;
  if (!state.presets.length) {
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = "尚未保存预设。调整参数后点击“另存为”。";
    list.append(empty);
    return;
  }
  state.presets.forEach((preset) => {
    const row = document.createElement("div");
    row.className = "preset-row";
    const name = document.createElement("span");
    name.className = "preset-name";
    name.textContent = preset.name;
    const apply = document.createElement("button");
    apply.type = "button";
    apply.className = "secondary-button";
    apply.textContent = "应用";
    apply.dataset.applyMix = "";
    apply.disabled = savedMixLocked() || !preset.settings;
    apply.addEventListener("click", () => {
      if (!selectedDevice() || selectedDevice().id !== device.id)
        return toast("设备已断开，草稿已保留；重新连接后再应用预设。", true);
      const issue = presetApplyIssue(preset);
      if (issue) return toast(issue, true);
      if (savedMixLocked() || !state.presets.includes(preset)) return;
      const response = preset.settings.audioResponse || "continuous";
      const controls = capabilityControls(device);
      if (response !== "continuous" && !(controls.trusted && (controls.grips || controls.shoulders || controls.triggers))
          && sourceModeOf(state.profile) !== "pure")
        return toast("此预设需要支持六通道直驱的手柄，当前配置已保留。", true);
      const live = activeSession() && ["rhythm","adaptive"].includes(response)
        && ["rhythm","adaptive"].includes(state.profile.audioResponse);
      if (activeSession() && !live && (state.mode !== "audio" || response !== state.profile.audioResponse))
        return toast("请先停止当前会话，再应用此音频预设。", true);
      if (!confirmDiscardUnsaved(`应用预设「${preset.name}」会替换未保存的音频参数。继续吗？`, "audio")) return;
      if (live) return applyLiveMix(preset.settings, preset.name);
      const plan = applyReplacementSourceMode(preset.settings, state.profile, editableDevice());
      if (!plan.ok) return toast(plan.issue, true);
      if (plan.changedMode && !confirm(sourceModeSwitchNotice(sourceModeOf(state.profile), sourceModeOf(plan.profile))))
        return;
      if (!plan.changedMode && plan.clearedAdapter && !confirm(adapterInputSwitchNotice(true)))
        return;
      if (state.mode !== "audio") setMode("audio");
      if (state.mode !== "audio" || state.saving || state.busy || state.resetting) return;
      state.profile = sanitizeProfileForDevice(cloneProfile(plan.profile), editableDevice());
      state.audioProcessId = "";
      state.suggestGame = !!state.profile.gamePreset;
      applyProfileToForm();
      markDirty();
      navigateTo("tuning");
      toast(sourceModeOf(state.profile) === "pure"
        ? `已应用「${preset.name}」的音频参数；当前仍为${sourceModeLabel("pure")}模式，保存后不会启动音频输出。`
        : `已应用「${preset.name}」，请保存配置。`);
    });
    const rename = document.createElement("button");
    rename.type = "button";
    rename.className = "secondary-button";
    rename.textContent = "重命名";
    rename.disabled = state.presetsBusy || state.resetting;
    rename.addEventListener("click", () => renamePreset(preset));
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "secondary-button danger";
    remove.textContent = "删除";
    remove.disabled = state.presetsBusy || state.resetting;
    remove.addEventListener("click", () => deletePreset(preset));
    row.append(name, apply, rename, remove);
    list.append(row);
  });
}

export function presetNameError(name, current = null) {
  if (!name) return "请输入预设名称。";
  if (name.length > 40) return "预设名称不能超过 40 个字符。";
  if (state.presets.some((preset) => preset !== current && preset.name.toLowerCase() === name.toLowerCase()))
    return "这个名称已存在。";
  return null;
}

export async function addPreset() {
  if (!selectedDevice() || !state.profile || state.presetsBusy || state.resetting) return;
  const name = prompt("预设名称", "");
  if (name === null) return;
  const trimmed = name.trim();
  const error = presetNameError(trimmed);
  if (error) return toast(error, true);
  await savePresetList([...state.presets, { name: trimmed, settings: readProfileFromForm() }]);
}

async function renamePreset(current) {
  if (state.presetsBusy || state.resetting || !state.presets.includes(current)) return;
  const name = prompt("预设名称", current.name);
  if (name === null) return;
  const trimmed = name.trim();
  const error = presetNameError(trimmed, current);
  if (error) return toast(error, true);
  await savePresetList(state.presets.map((preset) => preset === current ? { ...preset, name: trimmed } : preset));
}

async function deletePreset(preset) {
  if (state.presetsBusy || state.resetting || !state.presets.includes(preset)) return;
  if (!confirm(`删除预设「${preset.name}」？`)) return;
  await savePresetList(state.presets.filter((item) => item !== preset));
}

export async function savePresetList(presets) {
  await persistPresets(async (path) => {
    const saved = await request(path, {
      method: "PUT",
      headers: { "If-Match": state.presetTag },
      body: JSON.stringify(presets)
    }, true);
    return { presets: saved.data, tag: saved.tag, message: "预设已保存。" };
  });
}

export async function importPresets(file) {
  if (!file) return;
  if (file.size > 2 * 1024 * 1024) return toast("预设文件不能超过 2 MB。", true);
  await persistPresets(async (path) => {
    const text = await file.text();
    const { data, tag } = await request(`${path}/import`, { method: "POST", headers: { "If-Match": state.presetTag }, body: text }, true);
    return { presets: data.presets, tag, message: `已导入 ${data.imported} 个预设。` };
  });
}

async function persistPresets(send) {
  const device = selectedDevice();
  if (!device || state.loading || state.presetsBusy || state.resetting) return;
  if (!state.presetTag) return toast("请先重新读取最新预设后再修改。", true);
  const selection = state.loadRevision;
  const path = `/api/devices/${device.settingsKey ?? device.pid}/presets`;
  state.presetsBusy = true;
  renderPresets();
  renderSaveState();
  try {
    const result = await send(path);
    if (selection === state.loadRevision && selectedDevice()?.id === device.id) {
      state.presets = result.presets;
      state.presetTag = result.tag;
    }
    toast(result.message);
  } catch (error) {
    if ([412, 428].includes(error.status) && selection === state.loadRevision) {
      state.presetTag = null;
      try {
        const latest = await request(path, {}, true);
        if (selection === state.loadRevision) {
          state.presets = latest.data;
          state.presetTag = latest.tag;
        }
        toast("已读取最新预设。本次修改未应用，请核对后重试。", true);
      } catch {
        toast("本次修改未应用，读取最新预设失败。", true);
      }
    } else toast(error.message, true);
  } finally {
    state.presetsBusy = false;
    renderPresets();
    renderSaveState();
  }
}
