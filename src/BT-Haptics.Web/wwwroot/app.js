// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state } from "./state.js";
import { toast } from "./api.js";
import { bindEvents, runMotorTest } from "./events.js";
import { refreshDevices, loadOptions, pollStatus, updateResistanceControls, activeSession, selectedDevice, editableDevice,
  usesGameAudio, markDirty, renderSession, setRange } from "./workspace.js";
import { applyProfileToForm, readProfileFromForm, readDualSenseFromForm, loadChannel, setMode } from "./profile.js";
import { savePresetList, presetNameError } from "./presets.js";
import { navigateTo } from "./routing.js";

async function init() {
  try {
    await refreshDevices();
    setInterval(() => { if (!document.hidden) pollStatus(); }, 100);
    await loadOptions();
  } catch (error) {
    toast(error.message, true);
    $("serviceState").textContent = "连接失败";
    $("topbarServiceState").textContent = "连接失败";
    $("serviceDot").className = "status-dot error";
    $("serviceCardDot").className = "status-dot error";
  }
}

// Compatibility surface for the classic game/trigger widgets, which communicate
// through these helpers and the existing bth:* custom events.
Object.assign(window, {
  $, state, toast, activeSession, selectedDevice, editableDevice, usesGameAudio,
  markDirty, renderSession, setRange, applyProfileToForm, readProfileFromForm,
  readDualSenseFromForm, loadChannel, setMode, savePresetList, navigateTo,
  updateResistanceControls, runMotorTest, presetNameError
});

bindEvents();
init();
