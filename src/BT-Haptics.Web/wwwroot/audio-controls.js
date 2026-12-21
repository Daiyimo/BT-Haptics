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
  if (!isolated) $("dsIsolationNote").textContent = "实体手柄仍可见，可能出现双输入。使用 Steam 时建议在「环境与设置」安装 HidHide，退出托盘程序后用 --isolated 启动完整版。";
  if (document.documentElement.classList.contains("bridge-cycle"))
    $("dsIsolationNote").textContent = "已选择临时隔离和 USB 端口重连。开始与停止时接收器会短暂离线，需要管理员权限。";
  else if (isolated) $("dsIsolationNote").textContent = "启动时用 HidHide 临时隐藏实体手柄，停止后恢复。先退出游戏和 Steam，桥接就绪后再打开 Steam。在游戏属性的「控制器」中禁用 Steam 输入，避免重复映射。";
}

// The route is persisted by the existing channel switches. Old profiles
// with native grips and audio accents are already split configurations.
export function syncGripRoute(changed) {
  const device = editableDevice();
  const source = $("gripSource");
  const split = !!device?.forceTriggers;
  source.querySelector('[value="mixed"]').disabled = !split;
  const shoulders = $("shoulderEnabled"), triggers = $("triggerEnabled");
  if (changed === "gripSource") {
    $("gripEnabled").checked = true;
    if (source.value === "native") {
      shoulders.checked = triggers.checked = false;
    } else if (!shoulders.checked && !triggers.checked && source.value === "audio") {
      shoulders.checked = !!device?.shoulders && !!state.profile.shoulder;
      triggers.checked = $("audioResponse").value === "adaptive" ? !!state.profile.adaptiveTriggers : !!state.profile.trigger;
    } else if (!shoulders.checked && !triggers.checked && source.value === "mixed") {
      shoulders.checked = !!device?.shoulders;
      triggers.checked = true;
    }
  }
  if (source.value !== "audio") {
    if (!split && $("gripEnabled").checked) triggers.checked = false;
    source.value = split && ((device.shoulders && shoulders.checked) || triggers.checked) ? "mixed" : "native";
  }
  triggers.disabled = !split && source.value === "native" && $("gripEnabled").checked;
  updateGripControls();
  updateResistanceControls();
}

export function updateGripControls() {
  const enabled = $("gripEnabled").checked && $("gripSource").value === "audio";
  for (const id of ["gripGain", "gripSensitivity", "gripThreshold"]) $(id).disabled = !enabled;
  $("gripHint").textContent = !$("gripEnabled").checked
    ? "握把输出已关闭。"
    : enabled ? "音频控制握把，建议关闭游戏内的震动。"
    : $("gripSource").value === "mixed" ? "游戏控制握把，程序补充已开启的其他通道。游戏不支持震动时，握把将无反馈。"
    : editableDevice()?.linear ? "握把和扳机共用指令，无法分开混合。请直接开启游戏内震动。"
    : "纯原生模式只保留游戏震动。需要补充扳机反馈时，请开启下方扳机输出，切换到混合震动并启动。";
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
    : response === "adaptive" ? "启动前在首页选择游戏进程，运行中套用方案会沿用当前音源。开启音效优先可减少配乐误震，轻击不明显时可关闭。可分别调节强度、灵敏度与门限。按住才输出需要唯一匹配的 XInput 手柄。"
    : response === "rhythm"
    ? "开启音效优先可减弱居中的歌声，保留鼓点。轻击过弱时可关闭。冲刺后仍有余震时，可开启扳机「按住才输出」。"
    : "连续模式仅启用音频握把，需要唯一匹配的 XInput 手柄。切回原生模式时恢复原来的开关。";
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
