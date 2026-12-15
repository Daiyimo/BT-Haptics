// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state, defaultBands, activeSession, demoProfile } from "./state.js";
import { request, toast } from "./api.js";
import { editableDevice, selectedDevice, usesGameAudio, setRange, markDirty, renderSaveState, renderSession, syncGroupChannelField, refreshAudioProcesses, refreshSetupAudio, updateGripControls, updateModeAvailability } from "./workspace.js";

// Keep the six-channel switches with the profile so a save/reload in grip mode
// cannot discard the user's independent shoulder and trigger choices.
export function changeResponse(profile, response) {
  const next = { ...profile, audioResponse: response };
  if (response === "continuous") {
    if (!next.previousChannels && (profile.audioResponse !== "continuous" ||
        profile.shoulder || profile.trigger || !profile.grip || !profile.audioGrip)) {
      const { shoulder, grip, audioGrip, trigger, triggerPress } = profile;
      next.previousChannels = { shoulder, grip, audioGrip, trigger, triggerPress };
    }
    Object.assign(next, { shoulder: false, grip: true, audioGrip: true, trigger: false, triggerPress: false });
  } else {
    if (profile.audioResponse === "continuous" && profile.previousChannels)
      Object.assign(next, profile.previousChannels);
    next.previousChannels = null;
    Object.assign(next, { dialogueStrength: 0, dialogue: false, bgm: false, gripBgm: false, shoulderBgm: false });
  }
  if (response !== "adaptive") next.gamePreset = null;
  return next;
}

function applyProfileToForm() {
  if (state.profile?.audioResponse === "continuous")
    state.profile = changeResponse(state.profile, "continuous");
  const profile = state.profile;
  if (!profile) return;
  $("audioResponse").value = profile.audioResponse || "continuous";
  $("adaptiveGripCurve").value = profile.adaptiveGripCurve || "linear";
  $("adaptiveShoulderEcho").checked = !!profile.adaptiveShoulderEcho;
  $("adaptiveResistance").checked = !!profile.adaptiveResistance;
  $("quickMix").value = gameMixes.some(game => game.id === profile.gamePreset) ? profile.gamePreset : "";
  $("gripEnabled").checked = !!profile.grip;
  $("gripSource").value = profile.audioGrip ? "audio" : "native";
  setRange("gripGain", profile.gripGain, "gripGainValue");
  setRange("gripSensitivity", profile.gripSensitivity ?? profile.sensitivity, "gripSensitivityValue");
  setRange("gripThreshold", profile.gripThreshold, "gripThresholdValue");
  updateGripControls();

  $("triggerEnabled").checked = profile.audioResponse === "adaptive" ? !!profile.adaptiveTriggers : !!profile.trigger;
  $("triggerPress").checked = !!profile.triggerPress;
  setSharedTriggerFields(profile, editableDevice());

  $("shoulderEnabled").checked = !!profile.shoulder;
  $("shoulderPress").checked = !!profile.shoulderPress;
  setRange("shoulderGain", profile.shoulderGain, "shoulderGainValue");
  setRange("shoulderSensitivity", profile.shoulderSensitivity ?? profile.sensitivity, "shoulderSensitivityValue");
  setRange("shoulderThreshold", profile.shoulderThreshold, "shoulderThresholdValue");

  setRange("dialogueStrength", profile.dialogueStrength ?? (profile.dialogue ? 60 : 0), "dialogueStrengthValue");
  $("bgmSuppression").checked = profile.bgm ?? (profile.gripBgm || profile.shoulderBgm) ?? false;
  $("dialogueLowLatency").checked = !!profile.lowLatencyDialogue;
  updateModeAvailability();
  loadChannel();
}

function cloneProfile(profile) {
  return {
    ...profile,
    triggers: profile.triggers ? {
      left: profile.triggers.left ? { ...profile.triggers.left } : null,
      right: profile.triggers.right ? { ...profile.triggers.right } : null
    } : null,
    channels: profile.channels
      ? profile.channels.map((channel) => channel ? {
        ...channel,
        curve: channel.curve ? [...channel.curve] : null,
        points: channel.points ? channel.points.map((point) => [...point]) : null
      } : null)
      : null
  };
}

function commonChannel(profile, index) {
  if (index < 2) {
    return {
      gain: profile.shoulderGain,
      sensitivity: profile.shoulderSensitivity ?? profile.sensitivity,
      threshold: profile.shoulderThreshold,
      curve: null,
      base: profile.base,
      kick: profile.kick,
      start: profile.start,
      frequency: profile.frequency,
      points: null,
      travel: 9
    };
  }
  if (index < 4) {
    return {
      gain: profile.gripGain,
      sensitivity: profile.gripSensitivity ?? profile.sensitivity,
      threshold: profile.gripThreshold,
      curve: null,
      base: profile.base,
      kick: profile.kick,
      start: profile.start,
      frequency: profile.frequency,
      points: null,
      travel: 9
    };
  }
  return {
    gain: profile.kick,
    sensitivity: profile.triggerSensitivity ?? profile.sensitivity,
    threshold: profile.triggerThreshold,
    curve: null,
    base: profile.base,
    kick: profile.kick,
    start: profile.start,
    frequency: profile.frequency,
    points: null,
    travel: 9
  };
}

function readProfileFromForm() {
  const profile = cloneProfile(state.profile);
  profile.audioResponse = $("audioResponse").value;
  profile.adaptiveGripCurve = $("adaptiveGripCurve").value;
  profile.adaptiveShoulderEcho = $("adaptiveShoulderEcho").checked;
  profile.adaptiveResistance = $("adaptiveResistance").checked;
  profile.shoulder = $("shoulderEnabled").checked;
  profile.shoulderGain = Number($("shoulderGain").value);
  profile.shoulderPress = $("shoulderPress").checked;
  profile.shoulderSensitivity = Number($("shoulderSensitivity").value);
  profile.shoulderThreshold = Number($("shoulderThreshold").value);
  profile.grip = $("gripEnabled").checked;
  profile.audioGrip = $("gripSource").value === "audio";
  profile.gripGain = Number($("gripGain").value);
  profile.gripSensitivity = Number($("gripSensitivity").value);
  profile.gripThreshold = Number($("gripThreshold").value);
  const device = editableDevice();
  profile.triggerPress = !$("triggerPressRow").hidden && $("triggerPress").checked;
  if (device?.direct) {
    if (profile.audioResponse === "adaptive") profile.adaptiveTriggers = $("triggerEnabled").checked;
    else profile.trigger = $("triggerEnabled").checked;
    profile.kick = Number($("triggerKick").value);
    profile.triggerSensitivity = Number($("triggerSensitivity").value);
    profile.triggerThreshold = Number($("triggerThreshold").value);
    for (const index of [4, 5]) {
      const channel = profile.channels?.[index];
      if (!channel?.followTriggerResponse) continue;
      channel.sensitivity = profile.triggerSensitivity;
      channel.threshold = profile.triggerThreshold;
    }
    if (!device.linear) {
      profile.base = Number($("triggerBase").value);
      profile.start = Number($("triggerStart").value);
      profile.frequency = Number($("triggerFrequency").value);
    }
  }
  profile.dialogueStrength = Number($("dialogueStrength").value);
  profile.dialogue = profile.dialogueStrength > 0;
  profile.bgm = $("bgmSuppression").checked;
  profile.gripBgm = false;
  profile.shoulderBgm = false;
  profile.lowLatencyDialogue = $("dialogueLowLatency").checked;
  profile.sensitivity = 100;
  return profile;
}

function loadChannel() {
  if (!state.profile) return;
  const index = Number($("channelSelect").value);
  state.channelIndex = index;
  const override = state.profile.channels?.[index] || null;
  const common = commonChannel(readProfileFromForm(), index);
  const channel = override?.followTriggerResponse && index >= 4
    ? { ...override, sensitivity: common.sensitivity, threshold: common.threshold }
    : override || common;
  $("channelOverride").checked = !!override;
  $("channelGain").closest(".range-field").hidden = index >= 4;
  for (const input of [$("channelGain"), $("channelSensitivity"), $("channelThreshold"), ...document.querySelectorAll("#bandGrid input")]) {
    input.disabled = !override;
  }
  setRange("channelGain", channel.gain, "channelGainValue");
  setRange("channelSensitivity", channel.sensitivity, "channelSensitivityValue");
  setRange("channelThreshold", channel.threshold, "channelThresholdValue");
  const bands = channel.curve || defaultBands;
  document.querySelectorAll("#bandGrid input").forEach((input, band) => {
    input.value = bands[band];
    input.parentElement.querySelector("output").textContent = `${bands[band]}%`;
  });
}

function updateChannelFromForm(editCurve = false) {
  if (!state.profile) return;
  const channels = state.profile.channels ? [...state.profile.channels] : new Array(6).fill(null);
  const index = state.channelIndex;
  if (!$("channelOverride").checked) {
    channels[index] = null;
  } else {
    const existing = channels[index] || commonChannel(readProfileFromForm(), index);
    const curve = [...document.querySelectorAll("#bandGrid input")].map((input) => Number(input.value));
    channels[index] = {
      ...existing,
      followTriggerResponse: index >= 4 && editCurve && !!existing.followTriggerResponse,
      gain: Number($("channelGain").value),
      sensitivity: Number($("channelSensitivity").value),
      threshold: Number($("channelThreshold").value),
      curve: editCurve ? curve : existing.curve,
      points: editCurve ? null : existing.points
    };
  }
  state.profile.channels = channels;
  markDirty();
}

function applyDualSenseToForm() {
  const profile = state.dualSense;
  if (!profile) return;
  $("dsMotion").checked = !!profile.motionEnabled;
  $("dsTouch").checked = !!profile.touchEnabled;
  $("dsEffects").checked = !!profile.triggerEffects;
  for (let index = 0; index < 4; index++) {
    setRange(`dsGain${index}`, profile.gains[index], `dsGain${index}Value`);
    $(`dsEnabled${index}`).checked = !!profile.enabled[index];
    $(`dsGain${index}`).disabled = !profile.enabled[index];
  }
}

function readDualSenseFromForm() {
  return {
    gains: [0, 1, 2, 3].map((index) => Number($(`dsGain${index}`).value)),
    enabled: [0, 1, 2, 3].map((index) => $(`dsEnabled${index}`).checked),
    motionEnabled: $("dsMotion").checked, touchEnabled: $("dsTouch").checked, triggerEffects: $("dsEffects").checked
  };
}

async function resetProfile(backup = false) {
  if ($("resetProfile").disabled) return;
  const selection = state.loadRevision, edit = state.editRevision, mode = state.mode;
  state.resetting = true; renderSaveState();
  try {
    if (backup && state.dirty.has(mode) && !confirm("载入上一版会替换当前尚未保存的修改，继续？")) return;
    const defaults = backup
      ? { [mode === "audio" ? "profile" : "dualSense"]: await request('/api/devices/' + selectedDevice().pid + '/backup/' + mode, {cache:"no-store"}) }
      : state.demo ? {profile:cloneProfile(demoProfile),dualSense:{gains:[65,65,65,65],enabled:[true,true,true,true]}}
      : await request(`/api/devices/${selectedDevice().pid}/defaults`);
    if (selection !== state.loadRevision || edit !== state.editRevision || mode !== state.mode || activeSession()) return;
    if (mode === "audio") {
      state.audioProcessId = "";
      state.profile = defaults.profile;
      state.suggestGame = !!state.profile.gamePreset;
      applyProfileToForm();
      refreshSetupAudio();
    }
    else { state.dualSense = defaults.dualSense; applyDualSenseToForm(); }
    markDirty(mode);
    renderSession(state.session);
    toast(backup ? "已载入上一版，保存配置后生效。" : state.demo ? "演示参数已恢复默认。" : "当前模式已恢复默认，点击保存配置后生效。");
  } catch(error) { toast(error.message,true); }
  finally { state.resetting = false; renderSaveState(); }
}

async function saveProfile() {
  const device = selectedDevice();
  if (!state.profile || !device || state.loading || state.saving) return false;
  const mode = state.mode;
  const edit = state.editRevision;
  const selection = state.loadRevision;
  const path = `/api/devices/${device.pid}/${mode === "audio" ? "profile" : "dualsense"}`;
  const tag = state.profileTags[mode];
  const payload = mode === "audio" ? readProfileFromForm() : readDualSenseFromForm();
  state.saving = true;
  renderSaveState();
  renderSession(state.session);
  try {
    const saved = await request(path, {
      method: "PUT",
      headers: tag ? { "If-Match": tag } : {},
      body: JSON.stringify(payload)
    }, true);
    if (selection !== state.loadRevision) return false;
    state.profileTags[mode] = saved.tag;
    if (edit !== state.editRevision) return false;
    applySavedProfile(mode, saved);
    toast("配置已保存。");
    return true;
  } catch (error) {
    if ([412, 428].includes(error.status) && selection === state.loadRevision && edit === state.editRevision &&
        confirm(`${error.message}\n载入最新配置会放弃此页尚未保存的修改。现在载入？`)) {
      try {
        const latest = await request(path, {}, true);
        if (selection === state.loadRevision && edit === state.editRevision) {
          applySavedProfile(mode, latest);
          toast("已载入最新配置。");
        }
      } catch (refreshError) {
        toast(refreshError.message, true);
      }
    } else toast(error.message, true);
    return false;
  } finally {
    state.saving = false;
    renderSaveState();
    renderSession(state.session);
  }
}

function applySavedProfile(mode, saved) {
  if (mode === "audio") {
    if (saved.data.gamePreset !== state.profile?.gamePreset || saved.data.audioResponse !== state.profile?.audioResponse) {
      state.audioProcessId = "";
      state.suggestGame = saved.data.audioResponse === "adaptive" && !!saved.data.gamePreset;
    }
    state.profile = saved.data;
    applyProfileToForm();
    if (usesGameAudio() && !state.busy) refreshAudioProcesses();
  } else {
    state.dualSense = saved.data;
    applyDualSenseToForm();
  }
  state.profileTags[mode] = saved.tag;
  state.dirty.delete(mode);
}

function setMode(mode) {
  if (activeSession() || state.busy || state.motorTesting || state.saving) return;
  state.mode = mode;
  updateModeAvailability();
  renderSaveState();
  renderSession(state.session);
  refreshSetupAudio();
}

export { state, activeSession };
export { applyProfileToForm };
export { cloneProfile };
export { commonChannel };
export { readProfileFromForm };
export { loadChannel };
export { updateChannelFromForm };
export { applyDualSenseToForm };
export { readDualSenseFromForm };
export { resetProfile };
export { saveProfile };
export { applySavedProfile };
export { setMode };
