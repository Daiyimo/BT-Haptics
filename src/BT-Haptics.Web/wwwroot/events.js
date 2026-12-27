// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { download, request, toast } from "./api.js";
import { renderBlendRatio, updateAudioResponseControls, renderMixSummary, syncGripRoute, updateResistanceControls } from "./audio-controls.js";
import { effectFields, commonChannel, loadChannel, readProfileFromForm, syncGroupChannelField, updateChannelFromForm } from "./channels.js";
import { checkRenderFormats, confirmVisiblePad, dsStartIssue, isolationRequested, setIsolationChoice } from "./dualsense.js";
import { bindGameLibrary } from "./game-library.js";
import { addPreset, importPresets, savePresetList } from "./presets.js";
import { applyGripCompatible, applyProfileToForm, applySavedProfile, changeResponse, resetProfile, saveProfile, setMode } from "./profile.js";
import { navigateTo, renderRoute, setView } from "./routing.js";
import { gameOnly, refreshAudioProcesses, refreshSetupAudio, renderSession, usesGameAudio } from "./session-view.js";
import { bindRack } from "./effect-rack.js";
import { bindSticks } from "./stick-tuning.js";
import { bindSixChannelPreview } from "./six-channel-preview.js";
import { $, activeSession, hasModeProfile, state } from "./state.js";
import { buildMusicRhythmProfile, buildRhythmTriggerProfile, refreshTriggerPresets, renderTriggerTuning, setSharedTriggerFields, setSideTrigger, sharedTrigger, sideTrigger, triggerPresetModeError, triggerSharedFields, triggerSides, triggerStarts } from "./trigger-tuning.js";
import { confirmDiscardUnsaved, editableDevice, markDirty, renderSaveState, selectedDevice, setRange } from "./ui.js";
import { commitPlaybackGain, loadOptions, pollStatus, refreshDevices, selectDevice } from "./workspace.js";

async function toggleSession() {
  const device = selectedDevice();
  const mode = state.mode;
  const selection = state.loadRevision, edit = state.editRevision;
  const audioProcessId = usesGameAudio() ? state.audioProcessId : "";
  if (state.busy || state.motorTesting || state.resetting || (!activeSession() && (!device || !hasModeProfile(mode) || state.loading || state.saving
      || (usesGameAudio() && (!audioProcessId || state.audioProcessesLoading))))) return;
  const isolatePhysical = mode === "dualsense" && isolationRequested();
  if (!activeSession() && mode === "dualsense") {
    if (!isolatePhysical && !await confirmVisiblePad()) return;
    // Polling continues behind the dialog. Never interpret confirmation as a stop
    // or start another device if the selection changed in the meantime.
    if (activeSession() || state.busy || mode !== state.mode || selection !== state.loadRevision
        || edit !== state.editRevision || device.id !== state.selectedId || state.loading || state.saving
        || dsStartIssue(selectedDevice(), state.devices, state.drivers, isolatePhysical)) return;
  }
  state.busy = true;
  $("setupFeedback").hidden = true;
  renderSession(state.session);
  try {
    if (activeSession()) {
      await request("/api/session/stop", {
        method: "POST", timeoutMs: state.session.engine === "DualSense 桥接" ? 50000 : 15000,
        body: JSON.stringify({ sessionId: state.session.sessionId })
      });
    } else {
      if (state.dirty.has(mode) && !await saveProfile()) return;
      if (device.id !== state.selectedId || selection !== state.loadRevision || edit !== state.editRevision) return;
      if (gameOnly()) {
        toast("当前由游戏控制震动，请在游戏设置里开启震动。");
        return;
      }
      // The service rescans and checks the exact device ID under the start lock.
      const tag = state.profileTags[mode];
      await request("/api/session/start", {
        method: "POST",
        headers: tag ? { "If-Match": tag } : {},
        body: JSON.stringify({ pid: device.pid, mode, deviceId: device.id,
          ...(mode === "dualsense" && { isolatePhysical }), ...(audioProcessId && { audioProcessId }) })
      });
    }
    await pollStatus();
  } catch (error) {
    if (error.status === 412 && selection === state.loadRevision && edit === state.editRevision && !activeSession()) {
      const path = `/api/devices/${device.settingsKey ?? device.pid}/${mode === "audio" ? "profile" : "dualsense"}`;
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

export async function runMotorTest(device, channel) {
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

export function bindEvents() {
  for (const key of effectFields) bindRange("mix-" + key, "mix-" + key + "-value");
  $("mix-dynamic").addEventListener("change", () => markDirty("audio"));
  $("blendEnabled").addEventListener("change", () => {
    if ($("blendEnabled").checked && $("gripEnabled").checked && $("gripSource").value !== "audio") {
      $("gripSource").value = "audio";
      $("gripSource").dispatchEvent(new Event("change"));
      toast("已切到音频握把，建议关闭游戏内震动。");
    }
    updateAudioResponseControls();
    markDirty();
  });
  $("blendRatio").addEventListener("input", () => { renderBlendRatio(); markDirty(); });
  bindRack();
  bindSticks();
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
  $("basicView").onclick = () => {
    if (location.hash === "#tuning") navigateTo("workspace");
    setView(true);
  };
  $("proView").onclick = () => setView(false);
  $("basicGain").oninput = () => {
    $("gripGain").value = $("basicGain").value;
    $("basicValue").textContent = $("basicGain").value + "%";
    $("gripGain").dispatchEvent(new Event("input", { bubbles: true }));
  };
  $("basicSave").onclick = saveProfile;
  $("basicReset").onclick = () => {
    if (state.mode === "dualsense") setMode("audio");
    resetProfile();
  };
  $("setupMotorTest").addEventListener("click", testSetupMotor);
  $("setupGamepadTest").addEventListener("click", () => {
    const mode = state.mode === "dualsense" ? "dualsense" : "native";
    document.querySelector(`[data-test-mode="${mode}"]`).click();
  });
  $("saveProfile").addEventListener("click", saveProfile);
  $("resetProfile").addEventListener("click", () => resetProfile());
  $("restoreProfile").addEventListener("click", () => resetProfile(true));
  $("restorePresets").addEventListener("click", async () => {
    const device = selectedDevice(), revision = state.loadRevision, tag = state.presetTag;
    if (!device || !tag || state.presetsBusy || state.resetting) return;
    try {
      const presets = await request('/api/devices/' + (device.settingsKey ?? device.pid) + '/backup/presets', {cache:"no-store"});
      if (revision !== state.loadRevision || state.presetsBusy || tag !== state.presetTag) return;
      if (confirm("将当前预设列表替换为上一版（" + presets.length + " 个预设）？")) await savePresetList(presets);
    } catch (error) { toast(error.message, true); }
  });
  $("dsCancel").onclick = () => $("dsConfirm").close("cancel");
  $("dsContinue").onclick = () => $("dsConfirm").close("continue");
  $("dsIsolation").onchange = event => {
    setIsolationChoice(event.target.checked);
    renderSession(state.session);
  };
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
  $("effectControls").addEventListener("input", renderMixSummary);
  $("responsePicker").addEventListener("click", event => {
    const tile = event.target.closest("[data-response]");
    const select = $("audioResponse");
    if (!tile || tile.disabled || select.disabled || !state.profile || tile.dataset.response === select.value) return;
    select.value = tile.dataset.response;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
  $("audioResponse").addEventListener("change", () => {
    const response = $("audioResponse").value;
    // Read the switches using the old mode, especially the two trigger toggles.
    $("audioResponse").value = state.profile.audioResponse || "continuous";
    const current = readProfileFromForm();
    state.profile = changeResponse(current, response);
    if (response !== "adaptive") {
      state.audioProcessId = "";
      state.suggestGame = false;
    }
    applyProfileToForm();
    markDirty();
    renderSession(state.session);
    refreshSetupAudio();
  });
  $("applyMusicRhythm").addEventListener("click", () => {
    if (activeSession() || state.loading || !state.profile || state.resetting) return;
    if (!confirmDiscardUnsaved("套用音乐节奏方案会替换未保存的音频参数。继续吗？", "audio")) return;
    state.profile = buildMusicRhythmProfile(readProfileFromForm(), editableDevice());
    state.audioProcessId = "";
    state.suggestGame = false;
    applyProfileToForm(); markDirty();
    toast("已套用六通道音乐节奏方案，保存配置后启动；左右参数与频段曲线已一起更新。");
  });
  $("gripCompatible").addEventListener("click", applyGripCompatible);
  $("restoreAudioGrip").addEventListener("click", () => {
    if (!state.profile || state.loading || state.saving || state.resetting) return;
    $("gripEnabled").checked = true;
    $("gripSource").value = "audio";
    $("gripEnabled").dispatchEvent(new Event("change"));
    updateAudioResponseControls();
    markDirty();
    toast("已开启音频握把。保存配置后生效。");
  });
  $("exportDiagnostics").addEventListener("click", async () => {
    try {
      await download("/api/session/diagnostics/export", "BT-Haptics-diagnostics.json");
      toast("已导出分层诊断 JSON。");
    } catch (error) {
      toast(error.message, true);
    }
  });
  for (const [input] of Object.values(triggerSharedFields)) {
    $(input).addEventListener("input", () => {
      setSharedTriggerFields(readProfileFromForm(), editableDevice());
      if (state.channelIndex >= 4) loadChannel();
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

  for (const id of ["dsMotion","dsTouch","dsEffects","dsAudioVibration"]) $(id).addEventListener("change", () => markDirty("dualsense"));
  $("dsCheckFormats").addEventListener("click", checkRenderFormats);

  for (const id of ["gripEnabled", "gripSource", "triggerEnabled", "triggerPress", "shoulderEnabled", "shoulderPress", "bgmSuppression", "dialogueLowLatency","adaptiveGripCurve","adaptiveShoulderEcho","adaptiveResistance",
    "focusEffects","voiceFilter","impactProtection","harmonicSuppression","autoGain","adapterInput"]) {
    $(id).addEventListener("change", () => {
      markDirty();
      if (["gripEnabled","gripSource","shoulderEnabled","triggerEnabled"].includes(id)) {
        syncGripRoute(id);
        updateAudioResponseControls();
        renderSession(state.session);
        if (usesGameAudio() && !state.audioProcessId) refreshAudioProcesses();
      } else if (id === "adaptiveResistance") {
        if ($("adaptiveResistance").checked && state.profile && editableDevice()?.forceTriggers) {
          const shared = sharedTrigger();
          const values = triggerSides.map(side => sideTrigger(state.profile, side, editableDevice(), shared));
          if (values.every(value => !value.base)) {
            // Only fill an entirely silent pair on an explicit off -> on action.
            const base = shared.base || 9;
            setRange("triggerBase", base, "triggerBaseValue", "");
            state.profile.triggers = Object.fromEntries(triggerSides.map((side, i) =>
              [side, { ...values[i], base, followShared: values[i] === shared }]));
            renderTriggerTuning();
            toast("左右基础阻力已设为 " + base + "，可在扳机卡片中调整。");
          }
        }
        updateResistanceControls();
      }
    });
  }
  $("channelSelect").addEventListener("change", loadChannel);
  $("followTriggerResponse").addEventListener("click", () => {
    for (const index of [4, 5]) {
      const channel = state.profile?.channels?.[index];
      if (channel) state.profile.channels[index] = { ...channel, followTriggerResponse: true };
    }
    loadChannel();
    markDirty();
  });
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
    if (index >= 4 && channels[index]) channels[index].followTriggerResponse = true;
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
  $("exportPresets").addEventListener("click", async () => {
    const device = selectedDevice();
    if (!device || state.resetting) return;
    try { await download(`/api/devices/${device.settingsKey ?? device.pid}/presets/export`, "bt-haptics-presets.json"); }
    catch (error) { toast(error.message, true); }
  });

  $("startAtLogin").addEventListener("change", async () => {
    $("startAtLogin").disabled = true;
    try {
      const saved = await request("/api/options", {
        method: "PUT", headers: { "If-Match": state.optionsTag },
        body: JSON.stringify({ ...state.options, startAtLogin: $("startAtLogin").checked })
      }, true);
      state.options = saved.data;
      state.optionsTag = saved.tag;
      $("startAtLogin").checked = !!state.options.startAtLogin;
      toast("启动设置已保存。");
    } catch (error) {
      $("startAtLogin").checked = !!state.options?.startAtLogin;
      try { await loadOptions(); } catch { /* keep the last confirmed value */ }
      toast(error.message, true);
    } finally {
      $("startAtLogin").disabled = !state.optionsTag;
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
}

function applyTriggerPreset() {
  const device = editableDevice();
  if (!device?.direct || !state.profile || state.loading || state.resetting) return;
  const choice = $("triggerPreset").value;
  const modeError = triggerPresetModeError(choice, state.profile, state.presets);
  if (modeError) return toast(modeError, true);
  if (!confirmDiscardUnsaved("套用扳机方案会替换未保存的音频参数。继续吗？", "audio")) return;
  const builtIn = triggerStarts[choice];
  if (choice === "rhythm") {
    state.profile = buildRhythmTriggerProfile(readProfileFromForm(), device);
    if (state.profile.audioResponse === "adaptive") state.profile.adaptiveTriggers = true;
    applyProfileToForm();
  } else if (builtIn) {
    if (device.forceTriggers) {
      $("triggerEnabled").checked = true;
      syncGripRoute("triggerEnabled");
      renderSession(state.session);
    }
    const strength = builtIn[1];
    const current = sharedTrigger();
    setRange("triggerKick", strength, "triggerKickValue", device.linear ? "%" : "");
    state.profile.triggers = Object.fromEntries(triggerSides.map(side => [side,
      { ...sideTrigger(state.profile, side, device, current), strength, followShared: false }
    ]));
  } else {
    const preset = state.presets[Number(choice.slice("preset-".length))]?.settings;
    if (!preset) return;
    setSharedTriggerFields(preset, device);
    $("triggerEnabled").checked = preset.audioResponse === "adaptive" ? !!preset.adaptiveTriggers : !!preset.trigger;
    $("triggerPress").checked = !!preset.triggerPress;
    $("adaptiveResistance").checked = preset.audioResponse === "adaptive" && !!preset.adaptiveResistance;
    syncGripRoute("triggerEnabled");
    const channels = state.profile.channels ? [...state.profile.channels] : new Array(6).fill(null);
    channels[4] = preset.channels?.[4] ?? null;
    channels[5] = preset.channels?.[5] ?? null;
    state.profile.channels = channels;
    state.profile.triggers = preset.triggers ?? null;
    loadChannel();
  }
  markDirty();
  renderTriggerTuning();
  toast(state.demo ? "已套用到演示参数。" : "已套用扳机方案，保存配置后生效。");
}

function bindTriggerTuning() {
  const container = $("triggerSides");
  const names = ["左扳机 LT", "右扳机 RT"];
  for (const [index, side] of triggerSides.entries()) {
    const otherSide = triggerSides[1 - index];
    const card = $("triggerSideTemplate").content.firstElementChild.cloneNode(true);
    card.querySelector("h4").textContent = names[index];
    const toggle = card.querySelector("[data-independent]");
    toggle.setAttribute("aria-label", `${names[index]}独立调节`);
    toggle.addEventListener("change", () => {
      const device = editableDevice();
      if (!device || !state.profile) return;
      const value = toggle.checked ? sideTrigger(state.profile, side, device, sharedTrigger()) : { strength: 0, followShared: true };
      setSideTrigger(side, value);
    });
    for (const input of card.querySelectorAll("[data-field]")) {
      input.addEventListener("input", () => {
        const device = editableDevice();
        if (!device || !state.profile || input.disabled) return;
        const values = sideTrigger(state.profile, side, device, sharedTrigger());
        setSideTrigger(side, { ...values, [input.dataset.field]: +input.value });
      });
    }
    const copy = card.querySelector("[data-copy]");
    copy.textContent = index === 0 ? "复制到右扳机" : "复制到左扳机";
    copy.addEventListener("click", () => {
      const device = editableDevice();
      if (device && state.profile) setSideTrigger(otherSide, sideTrigger(state.profile, side, device, sharedTrigger()));
    });
    container.append(card);
  }
  $("applyTriggerPreset").addEventListener("click", applyTriggerPreset);
  refreshTriggerPresets();
}
