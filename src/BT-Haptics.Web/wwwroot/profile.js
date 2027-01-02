// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { loadRack } from "./effect-rack.js";
import { readSticks, loadSticks } from "./stick-tuning.js";
import { request, toast } from "./api.js";
import { syncGripRoute, updateModeAvailability } from "./audio-controls.js";
import { effectFields, cloneDualSense, cloneProfile, flydigiGripStyle, flydigiInputSource, loadChannel, readProfileFromForm, sanitizeProfileForDevice } from "./channels.js";
import { gameMixes } from "./game-presets.js";
import { refreshAudioProcesses, refreshSetupAudio, renderSession, usesExplicitPlaybackEndpoint, usesGameAudio } from "./session-view.js";
import { changeAudioResponse, preserveActiveSourceMode, sourceModeOf, sourceModeSwitchNotice } from "./source-modes.js";
import { $, activeSession, hasModeProfile, demoProfile, state } from "./state.js";
import { setSharedTriggerFields } from "./trigger-tuning.js";
import { capabilityControls } from "./hardware-capabilities.js";
import { confirmDiscardUnsaved, editableDevice, liveMixIssue, markDirty, renderSaveState, selectedDevice, setRange } from "./ui.js";

function processSource(profile, device) {
  if (!profile) return false;
  if (device?.brand === "flydigi") return (profile.flydigiInputSource ?? "process") === "process";
  return profile.audioSourceExplicit !== true && ["adaptive", "rhythm"].includes(profile.audioResponse) &&
    !profile.adapterInput && !["rear", "apex-ring"].includes(profile.flydigiInputSource);
}

// Save six-channel switches across a continuous-mode save and reload.
export function changeResponse(profile, response) {
  const next = changeAudioResponse(profile, response);
  if (response !== profile.audioResponse) next.sourceMode = "custom";
  return next;
}

export function applyProfileToForm() {
  if (state.profile?.audioResponse === "continuous")
    state.profile = changeResponse(state.profile, "continuous");
  state.profile = sanitizeProfileForDevice(state.profile, editableDevice());
  const profile = state.profile;
  if (!profile) return;
  const controls = capabilityControls(editableDevice());
  $("audioResponse").value = profile.audioResponse || "continuous";
  if ($("flydigiGripStyle")) $("flydigiGripStyle").value = flydigiGripStyle(profile.flydigiGripStyle);
  if ($("flydigiInputSource")) $("flydigiInputSource").value = editableDevice()?.brand==="flydigi" ? flydigiInputSource(profile.flydigiInputSource === "system" && profile.audioSourceExplicit !== true ? "process" : profile.flydigiInputSource) : ["rear","apex-ring"].includes(profile.flydigiInputSource)?profile.flydigiInputSource:profile.audioSourceExplicit===true?"system":"process";
  if ($("setupSystemAudio")) $("setupSystemAudio").checked = profile.audioSourceExplicit === true;
  $("blendEnabled").checked = !!profile.blendEnabled;
  $("blendRatio").value = profile.adaptiveShare ?? 50;
  for (const key of effectFields) setRange("mix-" + key, profile.effects?.[key] ?? 100, "mix-" + key + "-value");
  $("mix-dynamic").checked = !!profile.effects?.dynamicFrequency;
  $("adaptiveGripCurve").value = profile.adaptiveGripCurve || "linear";
  $("adaptiveShoulderEcho").checked = controls.shoulders && !!profile.adaptiveShoulderEcho;
  $("adaptiveResistance").checked = controls.force && !!profile.adaptiveResistance;
  $("quickMix").value = gameMixes.some(game => game.id === profile.gamePreset) ? profile.gamePreset : "";
  $("gripEnabled").checked = controls.grips && !!profile.grip;
  $("gripSource").value = controls.grips && profile.audioGrip ? "audio" : "native";
  setRange("gripGain", profile.gripGain, "gripGainValue");
  setRange("gripSensitivity", profile.gripSensitivity ?? profile.sensitivity, "gripSensitivityValue");
  setRange("gripThreshold", profile.gripThreshold, "gripThresholdValue");

  $("triggerEnabled").checked = controls.triggers &&
    (profile.audioResponse === "adaptive" ? !!profile.adaptiveTriggers : !!profile.trigger);
  $("triggerPress").checked = controls.triggers && !!profile.triggerPress;
  setSharedTriggerFields(profile, editableDevice());

  $("shoulderEnabled").checked = controls.shoulders && !!profile.shoulder;
  $("shoulderPress").checked = controls.shoulders && !!profile.shoulderPress;
  setRange("shoulderGain", profile.shoulderGain, "shoulderGainValue");
  setRange("shoulderSensitivity", profile.shoulderSensitivity ?? profile.sensitivity, "shoulderSensitivityValue");
  setRange("shoulderThreshold", profile.shoulderThreshold, "shoulderThresholdValue");

  setRange("dialogueStrength", profile.dialogueStrength ?? (profile.dialogue ? 60 : 0), "dialogueStrengthValue");
  $("focusEffects").checked = profile.focusEffects !== false;
  $("bgmSuppression").checked = profile.bgm ?? (profile.gripBgm || profile.shoulderBgm) ?? false;
  $("dialogueLowLatency").checked = !!profile.lowLatencyDialogue;
  $("voiceFilter").value = profile.voiceFilter ?? "off";
  $("impactProtection").checked = profile.impactProtection !== false;
  for (const key of ["harmonicSuppression","autoGain","adapterInput"]) $(key).checked = !!profile[key];
  updateModeAvailability();
  syncGripRoute();
  loadRack(profile.rack);
  loadChannel();
}

export function applyDualSenseToForm() {
  const profile = state.dualSense;
  if (!profile) return;
  loadSticks(profile.sticks);
  $("dsAudioVibration").checked = !!profile.audioVibration;
  if ($("dsSystemAudio")) { $("dsSystemAudio").checked = profile.audioSourceExplicit === true; $("dsSystemAudioRow").hidden = !profile.audioVibration; }
  setDualSenseMotion(!!profile.motionEnabled);
  $("dsTouch").checked = !!profile.touchEnabled;
  $("dsEffects").checked = !!profile.triggerEffects;
  if($("dsNativePriority"))$("dsNativePriority").checked=profile.nativePriority===true;
  $("dsTriggerVibration").checked = !!profile.triggerVibration;
  for (let index = 0; index < 4; index++) {
    setRange(`dsGain${index}`, profile.gains[index], `dsGain${index}Value`);
    $(`dsEnabled${index}`).checked = !!profile.enabled[index];
    $(`dsGain${index}`).disabled = !profile.enabled[index];
  }
}

// The basic and professional views are two entries for the same saved field.
export function setDualSenseMotion(checked) {
  const value = checked === true;
  const professional = $("dsMotion");
  if (professional) professional.checked = value;
  const basic = $("basicDsMotion");
  if (basic) basic.checked = value;
  return value;
}

export function readDualSenseFromForm() {
  const sticks = readSticks();
  return {
    gains: [0, 1, 2, 3].map((index) => Number($(`dsGain${index}`).value)),
    enabled: [0, 1, 2, 3].map((index) => $(`dsEnabled${index}`).checked),
    ...(sticks.enabled || state.dualSense?.sticks ? { sticks } : {}),
    audioVibration: $("dsAudioVibration").checked,
    audioSourceExplicit: $("dsSystemAudio")?.checked === true && $("dsAudioVibration").checked,
    motionEnabled: $("dsMotion")?.checked ?? $("basicDsMotion")?.checked ?? false, touchEnabled: $("dsTouch").checked,
    triggerEffects: $("dsEffects").checked, triggerVibration: $("dsTriggerVibration").checked,
    nativePriority: $("dsNativePriority")?.checked===true
  };
}

export async function resetProfile(backup = false) {
  if ($("resetProfile").disabled) return;
  const device = selectedDevice();
  if (!device && !state.demo) {
    toast("设备已断开，草稿已保留；重新连接后再恢复默认。", true);
    return;
  }
  if (!device && backup) return;
  const selection = state.loadRevision, edit = state.editRevision, mode = state.mode;
  if (!confirmDiscardUnsaved(backup
    ? "载入上一版会替换当前尚未保存的修改，继续？"
    : "恢复默认会替换当前尚未保存的修改，继续？", mode)) return;
  state.resetting = true; renderSaveState();
  try {
    const defaults = state.demo && !backup
      ? {profile:cloneProfile(demoProfile),dualSense:{gains:[65,65,65,65],enabled:[true,true,true,true],triggerVibration:false}}
      : backup
        ? { [mode === "audio" ? "profile" : "dualSense"]: await request('/api/devices/' + (device.settingsKey ?? device.pid) + '/backup/' + mode, {cache:"no-store"}) }
        : await request(`/api/devices/${device.settingsKey ?? device.pid}/defaults`);
    if (selection !== state.loadRevision || edit !== state.editRevision || mode !== state.mode || activeSession()
        || (device && selectedDevice()?.id !== device.id)) return;
    if (mode === "audio") {
      const nextMode = sourceModeOf(defaults.profile);
      if (nextMode !== sourceModeOf(state.profile)
          && !confirm(sourceModeSwitchNotice(sourceModeOf(state.profile), nextMode))) return;
      state.audioProcessId = "";
      state.playbackEndpointSelection = null;
      state.profile = defaults.profile;
      state.sourceModeUndo = null;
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

export async function saveProfile() {
  const device = selectedDevice();
  const mode = state.mode;
  if (!hasModeProfile(mode) || !device || state.loading || state.saving || state.resetting) return false;
  if(mode==="audio" && activeSession() && state.activeDevice?.id===device.id &&
      (state.session?.receiverProcess===true || state.session?.receiverValidation===true)){
    toast("先停止无线握把会话，再保存触觉设置。",true);
    return false;
  }
  const edit = state.editRevision;
  const selection = state.loadRevision;
  const path = `/api/devices/${device.settingsKey ?? device.pid}/${mode === "audio" ? "profile" : "dualsense"}`;
  const tag = state.profileTags[mode];
  const payload = mode === "audio" ? readProfileFromForm() : readDualSenseFromForm();
  state.saving = true;
  renderSaveState();
  renderSession(state.session);
  try {
    const saved = await request(`${path}?deviceId=${encodeURIComponent(device.id)}`, {
      method: "PUT",
      headers: tag ? { "If-Match": tag } : {},
      body: JSON.stringify(payload)
    }, true);
    if (selection !== state.loadRevision || selectedDevice()?.id !== device.id) return false;
    state.profileTags[mode] = saved.tag;
    if (edit !== state.editRevision) return false;
    applySavedProfile(mode, saved);
    const dsRunning = activeSession() && mode === "audio" && String(state.session.engine || "").startsWith("DualSense 桥接");
    toast(dsRunning ? "配置已保存，下次启动 DualSense 兼容时生效。" : "配置已保存。");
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

// Do not stage an unsaved replacement over a working session. The host checks
// device, session and profile revision together before writing to the worker.
export async function applyLiveMix(settings, name) {
  const device = selectedDevice(), tag = state.profileTags.audio;
  const sessionId = state.session?.sessionId;
  if (!device || !tag || !sessionId || liveMixIssue() || state.saving || state.busy) return;
  const kept = preserveActiveSourceMode(settings, state.profile, device);
  if (!kept.ok) return toast(kept.issue, true);
  settings = sanitizeProfileForDevice(kept.profile, device);
  const revision = state.loadRevision, edit = state.editRevision;
  state.saving = true;
  renderSaveState();
  renderSession(state.session);
  try {
    const path = "/api/devices/" + (device.settingsKey ?? device.pid) + "/profile?deviceId=" +
      encodeURIComponent(device.id) + "&sessionId=" + encodeURIComponent(sessionId);
    const saved = await request(path, {
      method:"PUT", headers:{ "If-Match":tag }, body:JSON.stringify(settings)
    }, true);
    if (revision !== state.loadRevision || device.id !== state.selectedId || selectedDevice()?.id !== device.id) return;
    state.profileTags.audio = saved.tag;
    if (edit !== state.editRevision) return toast("方案已保存，保留了随后在页面上的修改。");
    applySavedProfile("audio", saved);
    if (state.session?.sessionId !== sessionId || !activeSession())
      return toast("方案已保存，原音频会话已结束。");
    toast("「" + name + "」已生效并保存，继续采集" + (state.session.playbackEndpointName || "当前音源") + "。");
  } catch (error) {
    if (revision === state.loadRevision && edit === state.editRevision && device.id === state.selectedId
        && selectedDevice()?.id === device.id)
      $("quickMix").value = state.profile?.gamePreset || "";
    toast(error.status === 412 ? "配置已在其他窗口更新，请刷新页面后再套用。" : error.message, true);
  } finally {
    state.saving = false;
    renderSaveState();
    renderSession(state.session);
  }
}

// Explicit opt-in compatibility path for controllers that only vibrate through
// the XInput grips. The host snapshots the old profile, stops the active worker
// and writes a continuous grip-only profile under the current ETag.
export async function applyGripCompatible() {
  const device = selectedDevice(), mode = state.mode, tag = state.profileTags.audio;
  if (mode !== "audio" || !device || !tag || !device.input || state.loading || state.saving || state.resetting || state.busy) return;
  const savedMode = state.savedSourceModes?.[device.id];
  if (sourceModeOf(state.profile) === "pure" || sourceModeOf({ sourceMode: savedMode }) === "pure") {
    toast("纯净模式是独立保存的来源选择；请先切换到自定义来源并保存，再使用仅双握把兼容模式。", true);
    return;
  }
  if (!confirmDiscardUnsaved("仅双握把兼容模式会替换尚未保存的音频参数。继续吗？", "audio")) return;
  const observed = activeSession() && state.activeDevice?.id === device.id ? state.session?.sessionId ?? null : null;
  const sessionNote = observed
    ? "当前设备上正在运行的会话会先停止。"
    : "当前页面未观察到运行中的会话；如果另一页面刚启动会话，本次切换会被拒绝，请刷新后重试。";
  if (!confirm(`仅双握把兼容模式会切换到连续音量，只保留音频握把，关闭肩键、扳机、混合和对白/背景抑制。${sessionNote}音源改为系统默认播放设备。继续吗？`)) return;
  const selection = state.loadRevision, edit = state.editRevision;
  state.saving = true;
  renderSaveState();
  renderSession(state.session);
  try {
    const saved = await request(`/api/devices/${device.settingsKey ?? device.pid}/grip-compatible?deviceId=${encodeURIComponent(device.id)}`, {
      method: "POST", timeoutMs: state.session?.dualSenseIsolation ? 120000 : 25000, headers: tag ? { "If-Match": tag } : {}, body: JSON.stringify({ sessionId: observed })
    }, true);
    if (selection !== state.loadRevision || selectedDevice()?.id !== device.id) return;
    state.profileTags.audio = saved.tag;
    (state.savedSourceModes ??= {})[device.id] = sourceModeOf(saved.data);
    state.sourceModeUndo = null;
    state.keepSourceModeUndo = false;
    if (saved.tag === tag) {
      if (edit === state.editRevision) {
        state.profile = saved.data;
        applyProfileToForm();
        state.dirty.delete("audio");
      }
      state.playbackEndpointSelection = null;
      toast("当前已是仅双握把兼容模式。");
      return;
    }
    if (edit === state.editRevision) {
      state.profile = saved.data;
      state.audioProcessId = "";
      state.suggestGame = false;
      applyProfileToForm();
      state.dirty.delete("audio");
    } else markDirty("audio");
    state.playbackEndpointSelection = null;
    refreshSetupAudio();
    toast("已切换到仅双握把兼容模式。完整原配置已保存为上一版，可用「恢复备份」还原。");
  } catch (error) {
    toast(error.message, true);
  } finally {
    state.saving = false;
    renderSaveState();
    renderSession(state.session);
  }
}

export function applySavedProfile(mode, saved) {
  if (mode === "audio") {
    const device = selectedDevice() || editableDevice();
    const beforeProcess = processSource(state.profile, device);
    const afterProcess = processSource(saved.data, device);
    if (saved.data.gamePreset !== state.profile?.gamePreset || saved.data.audioResponse !== state.profile?.audioResponse || (saved.data.flydigiInputSource ?? "system") !== (state.profile?.flydigiInputSource ?? "system")) {
      state.rearSelection = null; state.apexRingSelection=null; if($("setupApexMapping")) $("setupApexMapping").value=""; if($("setupApexIdentity")) $("setupApexIdentity").value="";
      state.suggestGame = saved.data.audioResponse === "adaptive" && !!saved.data.gamePreset;
    }
    if (!beforeProcess || !afterProcess) state.audioProcessId = "";
    state.profile = sanitizeProfileForDevice(saved.data, device);
    if (device?.brand === "flydigi" || state.profile.audioSourceExplicit !== true || state.profile.audioResponse === "forza" || state.profile.adapterInput === true || ["rear", "apex-ring"].includes(state.profile.flydigiInputSource)) {
      state.playbackEndpointSelection = null;
    }
    const selected = selectedDevice();
    if (selected) (state.savedSourceModes ??= {})[selected.id] = sourceModeOf(saved.data);
    state.sourceModeUndo = null;
    state.keepSourceModeUndo = false;
    applyProfileToForm();
    if (usesGameAudio() && !state.busy) refreshAudioProcesses();
    else if (usesExplicitPlaybackEndpoint() && !state.busy) refreshSetupAudio();
  } else {
    state.dualSense = cloneDualSense(saved.data);
    applyDualSenseToForm();
  }
  state.profileTags[mode] = saved.tag;
  state.dirty.delete(mode);
}

export function setMode(mode) {
  if (activeSession() || state.busy || state.motorTesting || state.saving || state.resetting) return;
  state.mode = mode;
  state.sourceModeUndo = null;
  updateModeAvailability();
  renderSaveState();
  renderSession(state.session);
  refreshSetupAudio();
}
