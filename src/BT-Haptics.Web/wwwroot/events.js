// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state, defaultBands, activeSession } from "./state.js";
import { toast, request } from "./api.js";
import { selectDevice, commitPlaybackGain, selectedDevice, editableDevice, usesGameAudio, markDirty, renderSaveState, syncGroupChannelField, refreshDevices, refreshSetupAudio, refreshAudioProcesses, renderSession, pollStatus, setRange, updateGripControls, updateModeAvailability, updateResistanceControls } from "./workspace.js";
import { commonChannel, saveProfile, applySavedProfile, resetProfile, applyProfileToForm, readProfileFromForm, readDualSenseFromForm, setMode, loadChannel, updateChannelFromForm } from "./profile.js";
import { manageDriver } from "./drivers.js";
import { addPreset, importPresets, savePresetList } from "./presets.js";
import { navigateTo, renderRoute } from "./routing.js";
import { checkRenderFormats, resetFormatScan } from "./dualsense.js";

async function toggleSession() {
  const device = selectedDevice();
  const mode = state.mode;
  const selection = state.loadRevision, edit = state.editRevision;
  const audioProcessId = usesGameAudio() ? state.audioProcessId : "";
  if (state.busy || state.motorTesting || (!activeSession() && (!device || !state.profile || state.loading || state.saving
      || (usesGameAudio() && (!audioProcessId || state.audioProcessesLoading))))) return;
  state.busy = true;
  $("setupFeedback").hidden = true;
  renderSession(state.session);
  try {
    if (activeSession()) {
      await request("/api/session/stop", {
        method: "POST", body: JSON.stringify({ sessionId: state.session.sessionId })
      });
    } else {
      if (state.dirty.has(mode) && !await saveProfile()) return;
      if (device.id !== state.selectedId || selection !== state.loadRevision || edit !== state.editRevision) return;
      // The service rescans and checks the exact device ID under the start lock.
      const tag = state.profileTags[mode];
      await request("/api/session/start", {
        method: "POST",
        headers: tag ? { "If-Match": tag } : {},
        body: JSON.stringify({ pid: device.pid, mode, deviceId: device.id, ...(audioProcessId && { audioProcessId }) })
      });
    }
    await pollStatus();
  } catch (error) {
    if (error.status === 412 && selection === state.loadRevision && edit === state.editRevision && !activeSession()) {
      const path = `/api/devices/${device.pid}/${mode === "audio" ? "profile" : "dualsense"}`;
      try {
        const latest = await request(path, {}, true);
        if (selection === state.loadRevision && edit === state.editRevision && !activeSession()) {
          applySavedProfile(mode, latest);
          if (usesGameAudio()) refreshAudioProcesses();
          renderSaveState();
          toast("其他窗口已更新配置，已载入最新参数。请核对后再启动。", true);
          return;
        }
      } catch (refreshError) {
        toast(refreshError.message, true);
        return;
      }
    }
    if (!activeSession() && [404, 409].includes(error.status)) await refreshDevices();
    toast(error.message, true);
  } finally {
    state.busy = false;
    renderSession(state.session);
  }
}
async function runMotorTest(device, channel) {
  if (state.busy || state.motorTesting || activeSession() || state.selectedId !== device.id)
    throw new Error("请等待当前设备操作结束再测试震动。");
  state.motorTesting = true;
  document.dispatchEvent(new CustomEvent("bth:motor-test", { detail: true }));
  renderSession(state.session);
  try {
    await request("/api/test/motor", {
      method: "POST", body: JSON.stringify({ pid: device.pid, deviceId: device.id, channel })
    });
  } finally {
    state.motorTesting = false;
    document.dispatchEvent(new CustomEvent("bth:motor-test", { detail: false }));
    renderSession(state.session);
  }
}

async function testSetupMotor() {
  const device = selectedDevice();
  if ($("setupMotorTest").disabled || !device) return;
  const feedback = $("setupFeedback");
  feedback.hidden = false;
  feedback.classList.remove("error");
  feedback.textContent = "正在测试左握把，请感受两次短脉冲。";
  try {
    await runMotorTest(device, 2);
    feedback.textContent = "已发送两次左握把测试脉冲。";
  } catch (error) {
    feedback.classList.add("error");
    feedback.textContent = error.message;
  }
}

function bindRange(id, outputId, suffix = "%") {
  $(id).addEventListener("input", () => {
    $(outputId).textContent = `${$(id).value}${suffix}`;
    markDirty(id.startsWith("dsGain") ? "dualsense" : "audio");
  });
}

function bindEvents() {
  bindGameLibrary();
  bindSixChannelPreview();
  bindTriggerTuning();
  $("refreshDevices").addEventListener("click", refreshDevices);
  $("setupRefresh").addEventListener("click", refreshDevices);
  $("setupProcessRefresh").addEventListener("click", refreshAudioProcesses);
  $("setupAudioProcess").addEventListener("change", event => {
    state.audioProcessId = event.target.value;
    renderSession(state.session);
  });
  $("setupDevice").addEventListener("change", async (event) => {
    const select = event.target;
    const device = state.devices.find(item => item.id === select.value);
    select.value = state.selectedId;
    if (device) await selectDevice(device);
  });
  $("setupMotorTest").addEventListener("click", testSetupMotor);
  $("setupGamepadTest").addEventListener("click", () => {
    const mode = activeSession() && state.mode === "dualsense" ? "dualsense" : "native";
    document.querySelector(`[data-test-mode="${mode}"]`).click();
  });
  $("saveProfile").addEventListener("click", saveProfile);
  $("resetProfile").addEventListener("click", resetProfile);
  $("sessionButton").addEventListener("click", toggleSession);
  $("topbarStop").addEventListener("click", toggleSession);
  for (const link of document.querySelectorAll("a[data-route]")) {
    link.addEventListener("click", (event) => {
      if (event.button !== 0 || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      event.preventDefault();
      navigateTo(link.dataset.route);
    });
  }
  window.addEventListener("popstate", () => renderRoute(true));
  window.addEventListener("hashchange", () => renderRoute(true));
  renderRoute();
  document.querySelectorAll(".segmented button[data-mode]").forEach((button) => {
    button.addEventListener("click", () => setMode(button.dataset.mode));
  });
  const gain = $("playbackGain");
  gain.addEventListener("pointerdown", () => {
    state.gainEditRevision = state.session?.playbackRevision ?? null;
  });
  gain.addEventListener("pointercancel", () => { state.gainEditRevision = null; });
  gain.addEventListener("blur", () => { state.gainEditRevision = null; });
  gain.addEventListener("input", () => {
    state.gainEditRevision ??= state.session?.playbackRevision ?? null;
    $("playbackGainValue").textContent = `${gain.value} dB`;
  });
  gain.addEventListener("change", async () => {
    const playbackRevision = state.gainEditRevision;
    state.gainEditRevision = null;
    await commitPlaybackGain(Number(gain.value), playbackRevision);
  });
  $("resetPlaybackGain").addEventListener("click", () => commitPlaybackGain(0, state.session?.playbackRevision));

  for (const [id, output] of [
    ["gripGain", "gripGainValue"], ["gripSensitivity", "gripSensitivityValue"], ["gripThreshold", "gripThresholdValue"],
    ["shoulderGain", "shoulderGainValue"], ["shoulderSensitivity", "shoulderSensitivityValue"], ["shoulderThreshold", "shoulderThresholdValue"],
    ["dialogueStrength", "dialogueStrengthValue"], ["channelGain", "channelGainValue"], ["channelSensitivity", "channelSensitivityValue"],
    ["channelThreshold", "channelThresholdValue"]
  ]) {
    bindRange(id, output);
    $(id).addEventListener("input", () => syncGroupChannelField(id));
  }
  $("audioResponse").addEventListener("change", () => {
    const current = state.profile;
    if (current.audioResponse === "adaptive") current.adaptiveTriggers = $("triggerEnabled").checked;
    else current.trigger = $("triggerEnabled").checked;
    current.audioResponse = $("audioResponse").value;
    if (current.audioResponse !== "adaptive") {
      current.gamePreset = null;
      state.audioProcessId = "";
      state.suggestGame = false;
    }
    $("triggerEnabled").checked = current.audioResponse === "adaptive" ? !!current.adaptiveTriggers : !!current.trigger;
    if ($("audioResponse").value !== "continuous") {
      $("dialogueStrength").value = 0; $("dialogueStrengthValue").textContent = "0%";
      $("bgmSuppression").checked = false;
    }
    if ($("audioResponse").value === "adaptive") {
      $("gripEnabled").checked = true;
      $("gripSource").value = "audio";
      $("shoulderEnabled").checked = !!editableDevice()?.shoulders;
      $("shoulderPress").checked = false;
      updateGripControls();
    }
    updateModeAvailability();
    markDirty();
    renderSession(state.session);
    refreshSetupAudio();
  });
  $("applyMusicRhythm").addEventListener("click", () => {
    if (activeSession() || state.loading || !state.profile) return;
    state.profile = buildMusicRhythmProfile(readProfileFromForm(), editableDevice());
    state.audioProcessId = "";
    state.suggestGame = false;
    applyProfileToForm(); markDirty();
    toast("已套用六通道音乐节奏方案，保存配置后启动；左右参数与频段曲线已一起更新。");
  });
  for (const [input] of Object.values(triggerSharedFields)) {
    $(input).addEventListener("input", () => {
      setSharedTriggerFields(readProfileFromForm(), editableDevice());
      renderTriggerTuning();
      markDirty();
    });
  }
  for (let index = 0; index < 4; index++) {
    bindRange(`dsGain${index}`, `dsGain${index}Value`);
    $(`dsEnabled${index}`).addEventListener("change", () => {
      $(`dsGain${index}`).disabled = !$(`dsEnabled${index}`).checked;
      markDirty("dualsense");
    });
  }

  for (const id of ["dsMotion","dsTouch","dsEffects"]) $(id).addEventListener("change", () => markDirty("dualsense"));
  $("dsCheckFormats").addEventListener("click", checkRenderFormats);

  for (const id of ["gripEnabled", "gripSource", "triggerEnabled", "triggerPress", "shoulderEnabled", "shoulderPress", "bgmSuppression", "dialogueLowLatency","adaptiveGripCurve","adaptiveShoulderEcho","adaptiveResistance"]) {
    $(id).addEventListener("change", () => {
      if (id === "gripEnabled" || id === "gripSource") updateGripControls();
      if (id === "triggerEnabled" || id === "adaptiveResistance") updateResistanceControls();
      markDirty();
    });
  }
  $("channelSelect").addEventListener("change", loadChannel);
  $("channelOverride").addEventListener("change", () => {
    if (!state.profile) return;
    const channels = state.profile.channels ? [...state.profile.channels] : new Array(6).fill(null);
    const index = state.channelIndex;
    if (index >= 4) {
      const side = triggerSides[index - 4];
      if (!state.profile.triggers?.[side]) {
        const value = channels[index] ? sideTrigger(state.profile, side, editableDevice(), sharedTrigger())
          : { strength: 0, followShared: true };
        state.profile.triggers = { ...state.profile.triggers, [side]: value };
      }
    }
    channels[index] = $("channelOverride").checked ? commonChannel(readProfileFromForm(), index) : null;
    state.profile.channels = channels;
    markDirty();
    renderTriggerTuning();
    loadChannel();
  });
  for (const id of ["channelGain", "channelSensitivity", "channelThreshold"]) {
    $(id).addEventListener("input", () => updateChannelFromForm());
  }
  document.querySelectorAll("#bandGrid input").forEach((input) => {
    input.addEventListener("input", () => {
      input.parentElement.querySelector("output").textContent = `${input.value}%`;
      updateChannelFromForm(true);
    });
  });

  $("addPreset").addEventListener("click", addPreset);
  $("importPresets").addEventListener("click", () => $("presetFile").click());
  $("presetFile").addEventListener("change", (event) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    importPresets(file);
  });
  $("exportPresets").addEventListener("click", () => {
    const device = selectedDevice();
    if (device) window.location.href = `/api/devices/${device.pid}/presets/export`;
  });

  $("hidHideButton").addEventListener("click", () => manageDriver("hidhide"));
  $("usbButton").addEventListener("click", () => manageDriver("usb"));
  $("usbUpgradeButton").addEventListener("click", () => manageDriver("usb", "upgrade"));
  $("startAtLogin").addEventListener("change", async () => {
    try {
      state.options = await request("/api/options", {
        method: "PUT",
        body: JSON.stringify({ ...state.options, startAtLogin: $("startAtLogin").checked })
      });
      $("startAtLogin").checked = !!state.options.startAtLogin;
      toast("启动设置已保存。");
    } catch (error) {
      $("startAtLogin").checked = !$("startAtLogin").checked;
      toast(error.message, true);
    }
  });

  window.addEventListener("beforeunload", (event) => {
    if (!state.dirty.size) return;
    event.preventDefault();
    event.returnValue = "";
  });
  const refreshIdleDevices = () => {
    if ($("offlinePreview").open) return;
    if (!activeSession() && !state.busy && !state.loading && !state.saving && !state.dirty.size) refreshDevices();
  };
  window.addEventListener("focus", refreshIdleDevices);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) pollStatus(); });
  window.addEventListener("focus", refreshSetupAudio);
  window.addEventListener("gamepadconnected", refreshIdleDevices);
  window.addEventListener("gamepaddisconnected", refreshIdleDevices);
}

export { runMotorTest };
export { testSetupMotor };
export { bindRange };
export { bindEvents };
export { toggleSession };
