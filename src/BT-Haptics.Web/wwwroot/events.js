// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { download, request, toast } from "./api.js";
import { bindReceiverValidation } from "./receiver-validation.js";
import { prepareReceiverProcess } from "./receiver-process.js";
import { bindApexProvider } from "./apex-provider.js";
import { renderBlendRatio, updateAudioResponseControls, updateModeAvailability, renderMixSummary, syncGripRoute, updateResistanceControls } from "./audio-controls.js";
import { effectFields, commonChannel, loadChannel, readProfileFromForm, sanitizeProfileForDevice, syncGroupChannelField, updateChannelFromForm } from "./channels.js";
import { checkRenderFormats, confirmVisiblePad, dsStartIssue, isolationRequested, setIsolationChoice } from "./dualsense.js";
import { bindGameLibrary } from "./game-library.js";
import { addPreset, importPresets, savePresetList } from "./presets.js";
import { applyGripCompatible, applyProfileToForm, applySavedProfile, changeResponse, resetProfile, saveProfile, setDualSenseMotion, setMode } from "./profile.js";
import { navigateTo, renderRoute, setView } from "./routing.js";
import { gameOnly, refreshAudioProcesses, refreshRearEndpoints, refreshSetupAudio, renderSession, apexTarget, validApexTarget, rearTarget, telemetryTarget, sourceTargetBlocked, usesGameAudio, usesExplicitPlaybackEndpoint, audioSourceScope, playbackEndpointTarget, refreshPlaybackEndpoints, dsGameTarget, dsGameBlocked, refreshDsGameProcesses } from "./session-view.js";
import { adapterInputChange, adapterInputSwitchNotice, applyReplacementSourceMode, applySourceMode, markManualSourceMode, restoreSourceModeUndo, sourceModeDescription, sourceModeLabel, sourceModeMotorIssue, sourceModeOf, sourceModeStartBlocker, sourceModeSwitchNotice, sourceModeUndoSnapshot } from "./source-modes.js";
import { bindRack } from "./effect-rack.js";
import { bindSticks } from "./stick-tuning.js";
import { bindSixChannelPreview } from "./six-channel-preview.js";
import { $, activeSession, hasModeProfile, state } from "./state.js";
import { audioRoute, capabilityControls } from "./hardware-capabilities.js";
import { buildMusicRhythmProfile, buildRhythmTriggerProfile, refreshTriggerPresets, renderTriggerTuning, setSharedTriggerFields, setSideTrigger, sharedTrigger, sideTrigger, triggerPresetModeError, triggerSharedFields, triggerSides, triggerStarts } from "./trigger-tuning.js";
import { confirmDiscardUnsaved, editableDevice, markDirty, renderSaveState, selectedDevice, setRange } from "./ui.js";
import { bindOptions, bindReportRate, commitPlaybackGain, pollStatus, refreshDevices, selectDevice } from "./workspace.js";

export async function toggleSession() {
  if (state.mode === "audio" && !activeSession() && sourceModeOf(state.profile) === "pure") {
    toast("纯净模式仅使用游戏物理 XInput 直通；请在游戏内开启震动，本应用不会发送启动请求，也不会主动向马达发送测试指令。全局「手柄防休眠」心跳与只读状态/电量查询独立于本模式，且不会被自动关闭。");
    return;
  }
  const device = selectedDevice();
  const mode = state.mode;
  const selection = state.loadRevision, edit = state.editRevision;
  const scope = mode === "dualsense" ? ($("dsAudioVibration").checked ? "ds-system" : "ds-native") : audioSourceScope();
  const audioProcessId = usesGameAudio() ? state.audioProcessId : "";
  const rear = rearTarget();
  const ring = apexTarget();
  const telemetry=telemetryTarget();
  const playbackEndpoint = playbackEndpointTarget();
  const dsTarget=mode==="dualsense"?dsGameTarget():null;
  if (state.busy || state.motorTesting || state.resetting || (!activeSession() && (!device || !hasModeProfile(mode) || state.loading || state.saving
      || sourceTargetBlocked() || dsGameBlocked()))) return;
  if (!activeSession() && (!device || selectedDevice()?.id !== device.id)) return;
  const isolatePhysical = mode === "dualsense" && isolationRequested();
  if (!activeSession() && mode === "dualsense") {
    if ($("dsAudioVibration").checked && $("dsSystemAudio")?.checked !== true) {
      toast("请先明确授权 DualSense 全电脑声音附加震动，或关闭附加音频。", true); return;
    }
    if (!isolatePhysical && !await confirmVisiblePad()) return;
    // Polling continues behind the dialog. Never interpret confirmation as a stop
    // or start another device if the selection changed in the meantime.
    if (activeSession() || state.busy || mode !== state.mode || selection !== state.loadRevision
        || edit !== state.editRevision || !device || device.id !== state.selectedId || selectedDevice()?.id !== device.id || state.loading || state.saving
        || dsTarget!==dsGameTarget() || dsGameBlocked() || dsStartIssue(selectedDevice(), state.devices, state.drivers, isolatePhysical)) return;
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
      if (!device || device.id !== state.selectedId || selectedDevice()?.id !== device.id
          || selection !== state.loadRevision || edit !== state.editRevision || (rear && rear !== rearTarget()) || (ring && ring !== apexTarget()) || (playbackEndpoint && playbackEndpoint.id !== playbackEndpointTarget()?.id) || (telemetry && JSON.stringify(telemetry)!==JSON.stringify(telemetryTarget())) || (audioProcessId && audioProcessId !== state.audioProcessId) || (mode === "audio" && (scope !== audioSourceScope() || sourceTargetBlocked())) || (mode === "dualsense" && (dsTarget!==dsGameTarget() || dsGameBlocked() || scope !== (state.dualSense?.audioVibration ? "ds-system" : "ds-native") || scope === "ds-system" && state.dualSense?.audioSourceExplicit !== true))) return;
      const sourceIssue = mode === "audio" ? sourceModeStartBlocker(state.profile, editableDevice()) : "";
      if (sourceIssue) {
        toast(sourceIssue, true);
        return;
      }
      if (gameOnly()) {
        toast("当前由游戏控制震动，请在游戏设置里开启震动。");
        return;
      }
      // The service rescans and checks the exact device ID under the start lock.
      const tag = state.profileTags[mode];
      let receiver = {};
      if (mode === "audio" && capabilityControls(device).caps.receiverProcessEligible) {
        if (scope !== "process" || !audioProcessId || !tag) return;
        const target={deviceId:device.id,audioProcessId,bindingRevision:device.receiverProcessGrip.bindingRevision};
        const current=()=>!activeSession()&&!document.hidden&&!$("workspace")?.hidden
          && state.mode===mode && state.loadRevision===selection && state.editRevision===edit
          && state.profileTags[mode]===tag && selectedDevice()?.id===target.deviceId
          && selectedDevice()?.receiverProcessGrip?.bindingRevision===target.bindingRevision
          && capabilityControls(selectedDevice()).caps.receiverProcessEligible
          && state.audioProcessId===target.audioProcessId && audioSourceScope()==="process" && !sourceTargetBlocked();
        const grant=await prepareReceiverProcess(target,current,(action,body)=>request("/api/session/receiver-process/"+action,
          {method:"POST",headers:{"If-Match":tag},body:JSON.stringify(body)}));
        if (!grant) return;
        if (!current()) {
          await request("/api/session/receiver-process/cancel",{method:"POST",body:JSON.stringify({confirmation:grant})}).catch(()=>{});
          return;
        }
        receiver={outputRoute:"receiverProcessV1",receiverBindingRevision:target.bindingRevision,receiverConfirmation:grant};
      }
      await request("/api/session/start", {
        method: "POST",
        headers: tag ? { "If-Match": tag } : {},
        body: JSON.stringify({ pid: device.pid, mode, deviceId: device.id, audioSourceScope: scope,...receiver,
          ...(mode === "dualsense" && { isolatePhysical, ...(dsTarget&&dsTarget!=="manual"&&{dsGameProcessId:dsTarget}) }), ...(audioProcessId && { audioProcessId }), ...(playbackEndpoint && scope === "system" && { audioEndpointId: playbackEndpoint.id }), ...(rear && { rearEndpointId:rear.id, rearChannelMask:rear.mask }), ...(ring && {apexMappingName:ring.mapping,apexProducerIdentity:ring.identity}),...(telemetry||{}) })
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
  const target = selectedDevice();
  if (!device || !target || target.id !== device.id || state.selectedId !== device.id)
    throw new Error("设备已断开，草稿已保留；重新连接后再测试震动。");
  if (state.busy || state.motorTesting || activeSession() || state.selectedId !== device.id)
    throw new Error("请等待当前设备操作结束再测试震动。");
  if (target.brand === "flydigi" || target.provider === "flydigi" || target.access === "readonly"
      || target.candidate === true || target.outputVerified === false)
    throw new Error("候选或未绑定观察设备禁止应用马达输出。");
  if (!state.profile || state.loading || !Object.prototype.hasOwnProperty.call(state.savedSourceModes || {}, device.id))
    throw new Error("当前设备的来源模式尚未确认，请重新读取配置后再测试震动。");
  const sourceIssue = sourceModeMotorIssue(state.profile, state.savedSourceModes?.[device.id]);
  if (sourceIssue) throw new Error(sourceIssue);
  const controls = capabilityControls(target);
  const route = audioRoute(target, state.profile || {});
  const supported = controls.available(channel) ||
    (controls.fallbackGrip && (channel === 2 || channel === 3));
  if (!supported || (route.shared && route.gameOwnsGrip && channel >= 4))
    throw new Error("所选设备的此通道不可用，不会发送马达测试指令。");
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

function chooseSourceMode(mode) {
  const device = editableDevice();
  if (!state.profile || state.loading || state.saving || state.resetting || state.busy || state.motorTesting) return;
  if (activeSession()) {
    toast("请先停止当前会话并等待真实停止，再切换来源模式。", true);
    return;
  }
  // Sliders, checkboxes and nested channel/trigger edits live in the real
  // form. Never snapshot or plan from the last state.profile assignment.
  const current = readProfileFromForm();
  if (mode === sourceModeOf(current)) return;
  const plan = applySourceMode(current, mode, device);
  if (!plan.ok) {
    toast(plan.issue, true);
    return;
  }
  const label = sourceModeLabel(mode);
  const impact = plan.changes.length ? plan.changes.join("\n") : "只更改来源模式标签。";
  if (!confirm(`切换到「${label}」？\n${sourceModeDescription(mode)}\n${impact}\n\n仅修改当前表单，保存后生效；上一版可用「恢复备份」找回。`)) return;
  const previous = sourceModeUndoSnapshot(current, state.dirty.has("audio"), device?.id);
  state.profile = plan.profile;
  state.sourceModeUndo = previous;
  state.keepSourceModeUndo = true;
  applyProfileToForm();
  markDirty("audio");
  state.keepSourceModeUndo = false;
  renderSession(state.session);
  if (usesGameAudio()) refreshAudioProcesses();
  toast(`已应用「${label}」来源模式，保存配置后生效。`);
}

// The adapter-input checkbox is source-critical: under an explicit mode it
// requires an explicit switch to custom, and a running session is never
// retargeted. Exported so the real event path can be exercised by tests.
export function changeAdapterInput() {
  const node = $("adapterInput");
  const current = state.profile;
  const checked = node.checked;
  const plan = adapterInputChange(current, checked, activeSession(), selectedDevice());
  if (!plan.ok) {
    node.checked = current?.adapterInput === true;
    toast(plan.issue, true);
    return false;
  }
  if (plan.changedMode && !confirm(adapterInputSwitchNotice(checked))) {
    node.checked = current?.adapterInput === true;
    return false;
  }
  state.profile = plan.profile;
  state.audioProcessId = ""; state.suggestGame = false;
  if (state.profile.adapterInput === true || state.profile.audioSourceExplicit !== true) state.playbackEndpointSelection = null;
  if ($("setupSystemAudio")) $("setupSystemAudio").checked = state.profile.audioSourceExplicit === true;
  markDirty();
  renderSession(state.session);
  return true;
}

function undoSourceMode() {
  const undo = state.sourceModeUndo;
  if (!undo || activeSession() || state.loading || state.saving || state.resetting || state.busy || state.motorTesting) return;
  const restored = restoreSourceModeUndo(undo, editableDevice()?.id);
  if (!restored) {
    state.sourceModeUndo = null;
    renderSaveState();
    return;
  }
  state.profile = restored.profile;
  state.dirty.delete("audio");
  if (restored.dirty) state.dirty.add("audio");
  state.editRevision++;
  state.sourceModeUndo = null;
  applyProfileToForm();
  renderSaveState();
  renderSession(state.session);
  if (usesGameAudio()) refreshAudioProcesses();
  toast("已撤销未保存的来源模式应用。");
}

// Bind the real picker/undo controls so regression tests can exercise the
// same event path without booting the whole page.
export function bindSourceModeControls() {
  $("sourceModePicker").addEventListener("click", event => {
    const button = event.target.closest("[data-source-mode]");
    if (!button || button.disabled || !$("sourceModePicker").contains(button)) return;
    chooseSourceMode(button.dataset.sourceMode);
  });
  $("undoSourceMode").addEventListener("click", undoSourceMode);
}

function bindRange(id, outputId, suffix = "%") {
  $(id).addEventListener("input", () => {
    $(outputId).textContent = `${$(id).value}${suffix}`;
    markDirty(id.startsWith("dsGain") ? "dualsense" : "audio");
  });
}

export function bindEvents() {
  bindReceiverValidation(pollStatus);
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
    state.audioSelectionEpoch=(state.audioSelectionEpoch??0)+1;
    state.audioProcessAutoId = "";
    state.catalogMatchAllowed = false;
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
  bindApexProvider();
  $("setupRearRefresh")?.addEventListener("click", refreshRearEndpoints);
  $("setupRearEndpoint")?.addEventListener("change", event => {
    const target = state.rearEndpoints?.find(d=>d.id===event.target.value);
    state.rearSelection = target ? {deviceId:state.selectedId, revision:state.loadRevision, target} : null;
    renderSession(state.session);
  });
  for(const key of ["setupTelemetryFormat","setupTelemetryPort","setupTelemetrySender"]) $(key)?.addEventListener("input",()=>renderSession(state.session));
  for (const key of ["setupApexMapping","setupApexIdentity"]) $(key)?.addEventListener("input",()=>{
    if(activeSession() || state.busy || state.loading) return;
    const mapping=$("setupApexMapping").value, identity=$("setupApexIdentity").value;
    state.apexRingSelection=validApexTarget(mapping,identity)?{deviceId:state.selectedId,revision:state.loadRevision,mapping,identity}:null;
    renderSession(state.session);
  });
  $("setupDsGameRefresh")?.addEventListener("click",refreshDsGameProcesses);
  $("setupDsGame")?.addEventListener("change",()=>{
    if(activeSession()||state.busy)return;
    const id=$("setupDsGame").value;
    state.dsGameSelection={deviceId:state.selectedId,revision:state.loadRevision,id:id==="manual"||state.dsGameProcesses?.some(x=>x.id===id)?id:"",user:true};
    renderSession(state.session);
  });
  $("flydigiInputSource")?.addEventListener("change", () => {
    if (activeSession() || state.loading || state.saving || state.busy || !state.profile) { applyProfileToForm(); return; }
    if (["rear","apex-ring","telemetry"].includes($("flydigiInputSource").value) && sourceModeOf(state.profile) !== "custom") { applyProfileToForm(); return; }
    state.audioProcessId = ""; state.playbackEndpointSelection = null; state.rearSelection = null; state.apexRingSelection=null; $("setupTelemetryFormat").value=""; $("setupApexMapping").value=""; $("setupApexIdentity").value=""; state.suggestGame = false;
    const selectedSource=$("flydigiInputSource").value, fly=editableDevice()?.brand==="flydigi";
    if(!fly && selectedSource==="telemetry") {applyProfileToForm();return;}
    if(!fly && !["rear","apex-ring"].includes(selectedSource)) delete state.profile.flydigiInputSource;
    else state.profile.flydigiInputSource=selectedSource;
    state.profile.audioSourceExplicit = selectedSource === "system";
    if ($("setupSystemAudio")) $("setupSystemAudio").checked = state.profile.audioSourceExplicit;
    updateAudioResponseControls(); loadChannel(); markDirty("audio"); renderSession(state.session); refreshSetupAudio();
  });
  $("setupSystemAudio")?.addEventListener("change", () => {
    if (activeSession() || state.loading || state.saving || state.busy || !state.profile) { applyProfileToForm(); return; }
    const enabled = $("setupSystemAudio").checked;
    state.profile.audioSourceExplicit = enabled;
    if (!enabled) state.playbackEndpointSelection = null;
    state.audioProcessId = ""; state.suggestGame = false;
    if (editableDevice()?.brand !== "flydigi") {
      delete state.profile.flydigiInputSource;
      if($("flydigiInputSource"))$("flydigiInputSource").value=enabled?"system":"process";
    }
    if (editableDevice()?.brand === "flydigi") {
      state.profile.flydigiInputSource = enabled ? "system" : "process";
      $("flydigiInputSource").value = state.profile.flydigiInputSource;
    }
    markDirty("audio"); renderSession(state.session); refreshSetupAudio();
  });
  $("setupPlaybackEndpoint")?.addEventListener("change", event => {
    if (activeSession() || state.loading || state.saving || state.busy || !state.profile || !usesExplicitPlaybackEndpoint()) { renderSession(state.session); return; }
    const id = event.target.value;
    state.playbackEndpointSelection = id ? { deviceId: state.selectedId, revision: state.loadRevision, id } : null;
    renderSession(state.session);
  });
  $("setupPlaybackEndpointRefresh")?.addEventListener("click", refreshPlaybackEndpoints);
  $("flydigiGripStyle")?.addEventListener("change", () => {
    if (activeSession() || state.loading || !state.profile) {
      applyProfileToForm();
      return;
    }
    markDirty("audio");
  });
  $("audioResponse").addEventListener("change", () => {
    const response = $("audioResponse").value;
    // Read the switches using the old mode, especially the two trigger toggles.
    $("audioResponse").value = state.profile.audioResponse || "continuous";
    const current = readProfileFromForm();
    state.profile = changeResponse(current, response);
    state.profile = sanitizeProfileForDevice(state.profile, editableDevice());
    if (response !== current.audioResponse) {
      state.audioProcessId = ""; state.suggestGame = false;
      if (response === "forza") { state.profile.audioSourceExplicit = false; state.playbackEndpointSelection = null; }
    }
    applyProfileToForm();
    markDirty();
    renderSession(state.session);
    refreshSetupAudio();
  });
  bindSourceModeControls();
  $("applyMusicRhythm").addEventListener("click", () => {
    if (activeSession() || state.loading || !state.profile || state.resetting) return;
    const device = editableDevice();
    const current = readProfileFromForm();
    if (sourceModeOf(current) === "pure") {
      toast("当前是纯净模式，音乐节奏方案属于音频参数。请先在来源模式中明确切换并保存，再套用音频方案。", true);
      return;
    }
    if (!confirmDiscardUnsaved("套用音乐节奏方案会替换未保存的音频参数。继续吗？", "audio")) return;
    const candidate = { ...buildMusicRhythmProfile(current, device), sourceMode: "custom", audioSourceExplicit: current.audioSourceExplicit === true };
    const plan = applyReplacementSourceMode(candidate, current, device);
    if (!plan.ok) return toast(plan.issue, true);
    if (plan.changedMode && !confirm(sourceModeSwitchNotice(sourceModeOf(current), sourceModeOf(plan.profile)))) return;
    if (!plan.changedMode && plan.clearedAdapter && !confirm(adapterInputSwitchNotice(true))) return;
    state.profile = plan.profile;
    state.audioProcessId = "";
    if (current.audioSourceExplicit !== true) state.playbackEndpointSelection = null;
    state.suggestGame = false;
    state.catalogMatchAllowed=false;
    applyProfileToForm(); markDirty();
    renderSession(state.session);
    refreshSetupAudio();
    toast("已套用六通道音乐节奏方案。请选择播放器进程，或明确开启全电脑声音后启动。");
  });
  $("gripCompatible").addEventListener("click", applyGripCompatible);
  $("restoreAudioGrip").addEventListener("click", () => {
    if (!state.profile || state.loading || state.saving || state.resetting) return;
    const device = selectedDevice();
    if (sourceModeOf(state.profile) === "pure"
        || sourceModeOf({ sourceMode: state.savedSourceModes?.[device?.id] }) === "pure") {
      toast("纯净模式请先在来源模式中明确切换并保存，再开启音频握把。", true);
      return;
    }
    $("gripEnabled").checked = true;
    $("gripSource").value = "audio";
    $("gripEnabled").dispatchEvent(new Event("change"));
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

  for (const id of ["dsTouch","dsEffects","dsTriggerVibration"]) $(id).addEventListener("change", () => markDirty("dualsense"));
  for (const id of ["dsMotion","basicDsMotion"]) {
    const box = $(id);
    if (!box) continue;
    box.addEventListener("change", () => {
      setDualSenseMotion(box.checked);
      markDirty("dualsense");
      renderSession(state.session);
    });
  }
  $("dsNativePriority")?.addEventListener("change",()=>markDirty("dualsense"));
  $("dsAudioVibration").addEventListener("change", () => {
    if ($("dsSystemAudio")) { $("dsSystemAudio").checked = false; $("dsSystemAudioRow").hidden = !$("dsAudioVibration").checked; }
    markDirty("dualsense"); renderSession(state.session);
  });
  $("dsSystemAudio")?.addEventListener("change", () => { markDirty("dualsense"); renderSession(state.session); });
  $("dsIsolationClear").addEventListener("click", () => {
    setIsolationChoice(false);
    renderSession(state.session);
  });
  $("dsCheckFormats").addEventListener("click", checkRenderFormats);

  for (const id of ["gripEnabled", "gripSource", "triggerEnabled", "triggerPress", "shoulderEnabled", "shoulderPress", "bgmSuppression", "dialogueLowLatency","adaptiveGripCurve","adaptiveShoulderEcho","adaptiveResistance",
    "focusEffects","voiceFilter","impactProtection","harmonicSuppression","autoGain","adapterInput"]) {
    $(id).addEventListener("change", () => {
      if (id === "adapterInput") {
        changeAdapterInput();
        return;
      }
      if (["gripEnabled", "gripSource", "triggerEnabled", "shoulderEnabled"].includes(id))
        state.profile = markManualSourceMode(state.profile);
      markDirty();
      if (["gripEnabled","gripSource","shoulderEnabled","triggerEnabled"].includes(id)) {
        syncGripRoute(id);
        updateModeAvailability();
        renderSession(state.session);
        if (usesGameAudio() && !state.audioProcessId) refreshAudioProcesses();
      } else if (id === "adaptiveResistance") {
        if ($("adaptiveResistance").checked && state.profile && capabilityControls(editableDevice()).mechanicalResistance) {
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
    if (!audioRoute(editableDevice(), readProfileFromForm()).channels[state.channelIndex]) {
      $("channelOverride").checked = false;
      return;
    }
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

  bindOptions();
  bindReportRate();

  window.addEventListener("beforeunload", (event) => {
    if (!state.dirty.size) return;
    event.preventDefault();
    event.returnValue = "";
  });
  const refreshIdleDevices = () => {
    if ($("offlinePreview").open) return;
    // A focus change may rescan the list, but it is not user activity: only an
    // explicit refresh click or a real same-device change may wake a device
    // whose keep-awake polling is off.
    if (!activeSession() && !state.busy && !state.loading && !state.saving && !state.dirty.size) refreshDevices(null, false, false);
  };
  window.addEventListener("focus", refreshIdleDevices);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) pollStatus(); });
  window.addEventListener("focus", refreshSetupAudio);
}

function applyTriggerPreset() {
  const device = editableDevice();
  const controls = capabilityControls(device);
  if (!controls.triggers || !state.profile || state.loading || state.resetting) return;
  const choice = $("triggerPreset").value;
  const current = readProfileFromForm();
  const modeError = triggerPresetModeError(choice, current, state.presets);
  if (modeError) return toast(modeError, true);
  const previousMode = sourceModeOf(current);
  if (previousMode === "pure") {
    toast("当前是纯净模式，扳机方案属于音频参数。请先在来源模式中明确切换并保存，再套用扳机方案。", true);
    return;
  }
  if (!confirmDiscardUnsaved("套用扳机方案会替换未保存的音频参数。继续吗？", "audio")) return;
  // Work from the real form so unsaved gains and nested channel/trigger edits
  // participate in the preset and in the mode-change confirmation below.
  state.profile = current;
  const builtIn = triggerStarts[choice];
  if (choice === "rhythm") {
    state.profile = buildRhythmTriggerProfile(current, device);
    if (state.profile.audioResponse === "adaptive") state.profile.adaptiveTriggers = true;
    applyProfileToForm();
  } else if (builtIn) {
    if (controls.force) {
      $("triggerEnabled").checked = true;
      syncGripRoute("triggerEnabled");
      renderSession(state.session);
    }
    const strength = builtIn[1];
    const current = sharedTrigger();
    setRange("triggerKick", strength, "triggerKickValue", controls.force && !device.linear ? "" : "%");
    state.profile.triggers = Object.fromEntries(triggerSides.map(side => [side,
      { ...sideTrigger(state.profile, side, device, current), strength, followShared: false }
    ]));
  } else {
    const preset = state.presets[Number(choice.slice("preset-".length))]?.settings;
    if (!preset) return;
    setSharedTriggerFields(preset, device);
    $("triggerEnabled").checked = preset.audioResponse === "adaptive" ? !!preset.adaptiveTriggers : !!preset.trigger;
    $("triggerPress").checked = !!preset.triggerPress;
    $("adaptiveResistance").checked = controls.force && preset.audioResponse === "adaptive" && !!preset.adaptiveResistance;
    syncGripRoute("triggerEnabled");
    const channels = state.profile.channels ? [...state.profile.channels] : new Array(6).fill(null);
    channels[4] = preset.channels?.[4] ?? null;
    channels[5] = preset.channels?.[5] ?? null;
    state.profile.channels = channels;
    state.profile.triggers = preset.triggers ?? null;
    loadChannel();
  }
  // Trigger presets change critical source fields just like manually toggling
  // the trigger checkbox. Never let them silently turn pure/deep/full into
  // custom; if the mode changes, ask first and restore the original form on
  // cancel.
  const nextProfile = markManualSourceMode(state.profile);
  if (sourceModeOf(nextProfile) !== previousMode
      && !confirm(sourceModeSwitchNotice(previousMode, sourceModeOf(nextProfile)))) {
    state.profile = current;
    applyProfileToForm();
    renderSaveState();
    return;
  }
  state.profile = nextProfile;
  updateModeAvailability();
  renderSession(state.session);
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
