// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { loadChannel } from "./channels.js";
import { $, activeSession, state } from "./state.js";
import { renderTriggerTuning } from "./trigger-tuning.js";
import { editableDevice } from "./ui.js";

export function updateModeAvailability() {
  const device = editableDevice();
  const rhythmSupported = state.demo || !!device?.nativeRhythm;
  $("audioResponse").querySelector('[value="rhythm"]').disabled = !rhythmSupported;
  $("audioResponse").querySelector('[value="adaptive"]').disabled = !rhythmSupported;
  $("audioResponse").querySelector('[value="forza"]').disabled = !rhythmSupported;
  $("audioResponse").disabled = activeSession() || state.loading;
  $("applyMusicRhythm").disabled = !rhythmSupported || activeSession() || state.loading;
  updateAudioResponseControls();
  const dualSenseButton = document.querySelector('.segmented button[data-mode="dualsense"]');
  const publicRelease = !document.documentElement.classList.contains("bridge-native");
  dualSenseButton.disabled = publicRelease || !(device?.forceTriggers && device.shoulders);
  dualSenseButton.title = device?.forceTriggers && device.shoulders ? "" : "当前设备不支持 DualSense 兼容";
  if (state.mode === "dualsense" && (publicRelease || !(device?.forceTriggers && device.shoulders)) && !(activeSession() && state.activeDevice?.id === state.selectedId && state.session.engine === "DualSense 桥接")) state.mode = "audio";
  document.querySelectorAll(".segmented button[data-mode]").forEach((button) => {
    button.setAttribute("aria-pressed", button.dataset.mode === state.mode ? "true" : "false");
  });
  $("audioPanels").hidden = state.mode !== "audio";
  $("dualsensePanel").hidden = state.mode !== "dualsense";
  $("stickJump").hidden = publicRelease || state.mode !== "dualsense";
  const continuous = $("audioResponse").value === "continuous";
  $("shoulderPanel").hidden = continuous || !device?.shoulders;
  $("triggerPanel").hidden = continuous || !device?.direct;
  $("gripEnabled").disabled = $("gripSource").disabled = continuous;
  $("triggerPanel").querySelectorAll(".trigger-common [data-force]").forEach(input => input.hidden = !!device?.linear);
  $("channelPanel").hidden = !state.profile;
  $("audioPanels").inert = state.loading || !state.profile;
  $("dualsensePanel").inert = state.loading || !state.dualSense;
  for (let index = 0; index < 2; index++) $(`dsMotor${index}`).hidden = !device?.shoulders;
  renderTriggerTuning();
  const isolated = document.documentElement.classList.contains("bridge-isolated");
  $("dualSenseState").textContent = isolated ? "隔离预览 · HidHide + USB/IP" : "原生预览 · 实体手柄仍可见";
  if (isolated) $("dsIsolationNote").textContent = "启动后临时隐藏实体手柄，停止后撤销本次修改。请先退出游戏和其他映射工具，等桥接就绪再开游戏。";
}

export function updateGripControls() {
  const enabled = $("gripEnabled").checked && $("gripSource").value === "audio";
  for (const id of ["gripGain", "gripSensitivity", "gripThreshold"]) $(id).disabled = !enabled;
  $("gripHint").textContent = !$("gripEnabled").checked
    ? "握把输出已关闭。"
    : enabled ? "音频触觉模式：建议关闭游戏内的握把震动。" : "原生震动模式：强度由游戏控制。";
}

export function updateResistanceControls() {
  const adaptive = $("audioResponse").value === "adaptive";
  const enabled = adaptive && $("triggerEnabled").checked && editableDevice()?.forceTriggers;
  const resistance = $("adaptiveResistance");
  resistance.disabled = !enabled;
  $("audioPanels").classList.toggle("bass-resistance", !!enabled && resistance.checked);
  const hint = $("adaptiveResistanceHint");
  hint.hidden = !adaptive || !!editableDevice()?.linear;
  hint.textContent = !enabled ? "开启下方的扳机输出后，可选低频阻力。"
    : resistance.checked ? "短击先反冲，持续低频再增加阻力，静音后释放。请在扳机卡片或共用参数中调节基础阻力，设为 0 即不施力。"
    : "低频阻力已关闭，扳机只响应短击。";
}

function updateAudioResponseControls() {
  const response = $("audioResponse").value;
  const device = editableDevice();
  const racing = response === "forza";
  syncResponsePicker();
  renderMixSummary();
  $("audioPanels").classList.toggle("adaptive-mode", response === "adaptive" || racing);
  $("mixDampingField").hidden = racing || !!device?.linear;
  $("audioPanels").classList.toggle("native-audio", response !== "continuous");
  $("effectRack").hidden = response !== "adaptive";
  $("effectControls").hidden = response !== "adaptive" && !racing;
  $("adaptiveControls").hidden = response !== "adaptive";
  $("soundControls").hidden = !["rhythm","adaptive"].includes(response);
  updateResistanceControls();
  $("triggerPressRow").hidden = response === "continuous" || !device?.nativeRhythm;
  for (const option of $("channelSelect").options) {
    const index = Number(option.value);
    option.hidden = index < 2 ? response === "continuous" || !device?.shoulders
      : index > 3 && (response === "continuous" || !device?.direct);
    option.disabled = option.hidden;
  }
  if ($("channelSelect").selectedOptions[0]?.disabled) {
    $("channelSelect").value = "2";
    loadChannel();
  }
  for (const id of ["dialogueStrength", "bgmSuppression", "dialogueLowLatency"]) $(id).disabled = response !== "continuous";
  $("audioResponseHint").textContent = racing
    ? "在《地平线 5》中打开数据输出，地址填 127.0.0.1，端口填 5300。换挡和路面冲击作用于肩键与握把，LT / RT 按刹车和油门滑移估算。失联 200 ms 后退振。"
    : response === "adaptive" ? "在首页选择游戏进程。肩键响应短击，握把表现低频余震，扳机跟随冲击短促反弹。可分别调节强度、灵敏度与门限。按住才输出需要唯一匹配的 XInput 手柄。"
    : response === "rhythm"
    ? "默认按左右声道分六路输出。肩键表现短促细节，握把保留低频余震，扳机响应冲击。可在通道设置中分别调整频段。"
    : "连续模式仅启用音频握把，需要唯一匹配的 XInput 手柄。切回六通道时恢复原来的开关。";
}

export function renderMixSummary() {
  const spread = +$("mix-separation").value;
  $("mixSummary").textContent = spread ? `左右分离 ${spread}%` : "左右居中";
  for (const field of document.querySelectorAll("#effectControls input[type=range]"))
    field.style.setProperty("--amount", field.value + "%");
}

export function syncResponsePicker() {
  const select = $("audioResponse");
  for (const tile of document.querySelectorAll("[data-response]")) {
    const disabled = select.disabled || select.querySelector(`[value="${tile.dataset.response}"]`).disabled;
    if (tile.disabled !== disabled) tile.disabled = disabled;
    const pressed = String(tile.dataset.response === select.value);
    if (tile.getAttribute("aria-pressed") !== pressed) tile.setAttribute("aria-pressed", pressed);
  }
}
