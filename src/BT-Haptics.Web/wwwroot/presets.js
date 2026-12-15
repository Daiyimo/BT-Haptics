// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state, activeSession } from "./state.js";
import { request, toast } from "./api.js";
import { cloneProfile, applyProfileToForm } from "./profile.js";
import { markDirty, renderSaveState, renderSession, selectedDevice } from "./workspace.js";
import { readProfileFromForm, setMode } from "./profile.js";
import { navigateTo } from "./routing.js";

function savedMixLocked() {
  return !!(state.presetsBusy || state.busy || state.saving || state.motorTesting || state.resetting ||
    (activeSession() && (state.mode !== "audio" || state.profile?.audioResponse === "adaptive" ||
      state.session.engine === "Rust · 自适应游戏触觉")));
}

function renderPresets() {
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
    apply.disabled = savedMixLocked();
    apply.addEventListener("click", () => {
      if (savedMixLocked() || !state.presets.includes(preset)) return;
      const response = preset.settings.audioResponse || "continuous";
      if (response !== "continuous" && !device.nativeRhythm)
        return toast("此预设需要支持六通道直驱的手柄，当前配置已保留。", true);
      if (activeSession() && (state.mode !== "audio" || response !== state.profile.audioResponse))
        return toast("请先停止当前会话，再应用此音频预设。", true);
      if (state.mode !== "audio") setMode("audio");
      if (state.mode !== "audio" || state.saving || state.busy) return;
      state.profile = cloneProfile(preset.settings);
      state.audioProcessId = "";
      state.suggestGame = !!state.profile.gamePreset;
      applyProfileToForm();
      markDirty();
      navigateTo("tuning");
      toast(`已应用「${preset.name}」，请保存配置。`);
    });
    const rename = document.createElement("button");
    rename.type = "button";
    rename.className = "secondary-button";
    rename.textContent = "重命名";
    rename.disabled = state.presetsBusy;
    rename.addEventListener("click", () => renamePreset(preset));
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "secondary-button danger";
    remove.textContent = "删除";
    remove.disabled = state.presetsBusy;
    remove.addEventListener("click", () => deletePreset(preset));
    row.append(name, apply, rename, remove);
    list.append(row);
  });
}

function presetNameError(name, current = null) {
  if (!name) return "请输入预设名称。";
  if (name.length > 40) return "预设名称不能超过 40 个字符。";
  if (state.presets.some((preset) => preset !== current && preset.name.toLowerCase() === name.toLowerCase()))
    return "这个名称已存在。";
  return null;
}

async function addPreset() {
  if (!selectedDevice() || !state.profile || state.presetsBusy) return;
  const name = prompt("预设名称", "");
  if (name === null) return;
  const trimmed = name.trim();
  const error = presetNameError(trimmed);
  if (error) return toast(error, true);
  await savePresetList([...state.presets, { name: trimmed, settings: readProfileFromForm() }]);
}

async function renamePreset(current) {
  if (state.presetsBusy || !state.presets.includes(current)) return;
  const name = prompt("预设名称", current.name);
  if (name === null) return;
  const trimmed = name.trim();
  const error = presetNameError(trimmed, current);
  if (error) return toast(error, true);
  await savePresetList(state.presets.map((preset) => preset === current ? { ...preset, name: trimmed } : preset));
}

async function deletePreset(preset) {
  if (state.presetsBusy || !state.presets.includes(preset)) return;
  if (!confirm(`删除预设「${preset.name}」？`)) return;
  await savePresetList(state.presets.filter((item) => item !== preset));
}

async function savePresetList(presets) {
  await persistPresets(async (path) => {
    const saved = await request(path, {
      method: "PUT",
      headers: state.presetTag ? { "If-Match": state.presetTag } : {},
      body: JSON.stringify(presets)
    }, true);
    return { presets: saved.data, tag: saved.tag, message: "预设已保存。" };
  });
}

async function importPresets(file) {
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
  if (!device || state.loading || state.presetsBusy) return;
  const selection = state.loadRevision;
  const path = `/api/devices/${device.pid}/presets`;
  state.presetsBusy = true;
  renderPresets();
  renderSaveState();
  try {
    const result = await send(path);
    if (selection === state.loadRevision) {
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

export { state, activeSession };
export { savedMixLocked };
export { renderPresets };
export { presetNameError };
export { addPreset };
export { renamePreset };
export { deletePreset };
export { savePresetList };
export { importPresets };
export { persistPresets };
