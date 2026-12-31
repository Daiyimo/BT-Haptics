// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { flydigiGripStyleAvailable, loadChannel, readProfileFromForm } from "./channels.js";
import { applyDsDecision, currentDsDecision } from "./dualsense.js";
import { audioRoute, capabilityControls } from "./hardware-capabilities.js";
import { applySourceMode, sourceModeDescription, sourceModeLabel, sourceModeOf, sourceModeStartBlocker, validateSourceProfile } from "./source-modes.js";
import { $, activeSession, state } from "./state.js";
import { renderTriggerTuning } from "./trigger-tuning.js";
import { editableDevice, selectedDevice } from "./ui.js";

export function updateFlydigiGripStyleControl(device = editableDevice()) {
  const row = $("flydigiGripStyleRow");
  const select = $("flydigiGripStyle");
  if (!row || !select) return;
  const supported = flydigiGripStyleAvailable(device) && $("audioResponse").value === "continuous";
  row.hidden = !supported;
  select.disabled = !supported || activeSession() || state.loading || state.saving
    || sourceModeOf(state.profile) === "pure";
  const receiverProcess=capabilityControls(device).caps.receiverProcessEligible===true;
  const source = $("flydigiInputSource");
  const native = device?.brand!=="flydigi" && device?.nativeRhythm===true && device?.direct===true && ["rhythm","adaptive"].includes($("audioResponse").value) && state.profile?.adapterInput!==true;
  const sourceRow=$("setupSourceRow");
  const visible=(supported||native)&&state.mode==="audio"&&sourceModeOf(state.profile)!=="pure";
  if(sourceRow)sourceRow.hidden=!visible;
  if(source) {
    source.disabled=!visible||!!activeSession()||state.loading||state.saving||state.busy;
    for(const key of ["rear","apex-ring","telemetry"]) {
      const option=source.querySelector('[value="'+key+'"]');
      if(option) option.disabled=receiverProcess||sourceModeOf(state.profile)!=="custom"||(key==="telemetry"&&!supported);
    }
    const system=source.querySelector('[value="system"]');
    if(system)system.disabled=receiverProcess||(!supported&&$("audioResponse").value==="adaptive");
  }
  if(source?.value==="telemetry") select.disabled=true;
  select.title = activeSession() ? "先停止当前音频会话，再切换层次风格" : "";
}

export function updateModeAvailability() {
  const device = editableDevice();
  const controls = capabilityControls(device);
  const decision = currentDsDecision(device);
  const rhythmSupported = state.demo || (controls.trusted && (controls.grips || controls.shoulders || controls.triggers));
  $("audioResponse").querySelector('[value="rhythm"]').disabled = !rhythmSupported;
  $("audioResponse").querySelector('[value="adaptive"]').disabled = !rhythmSupported;
  $("audioResponse").querySelector('[value="forza"]').disabled = !rhythmSupported;
  $("audioResponse").disabled = activeSession() || state.loading;
  updateFlydigiGripStyleControl(device);
  $("applyMusicRhythm").disabled = !rhythmSupported || activeSession() || state.loading || sourceModeOf(state.profile) === "pure";
  updateAudioResponseControls();
  updateSourceModeControls();
  const dualSenseButton = document.querySelector('.segmented button[data-mode="dualsense"]');
  const publicRelease = !document.documentElement.classList.contains("bridge-native");
  dualSenseButton.disabled = !decision.canSelect;
  dualSenseButton.title = decision.canSelect ? "" : decision.reason || "当前设备不支持 DualSense 兼容";
  document.querySelectorAll(".segmented button[data-mode]").forEach((button) => {
    button.setAttribute("aria-pressed", button.dataset.mode === state.mode ? "true" : "false");
  });
  $("audioPanels").hidden = state.mode !== "audio";
  $("dualsensePanel").hidden = state.mode !== "dualsense";
  $("stickJump").hidden = publicRelease || state.mode !== "dualsense";
  const continuous = $("audioResponse").value === "continuous";
  $("shoulderPanel").hidden = continuous || !controls.shoulders;
  $("triggerPanel").hidden = continuous || !controls.triggers;
  $("gripEnabled").disabled = $("gripSource").disabled = continuous;
  $("triggerPanel").querySelectorAll(".trigger-common [data-force]").forEach(input => input.hidden = !controls.force);
  $("channelPanel").hidden = !state.profile;
  $("audioPanels").inert = state.loading || !state.profile;
  applyDsDecision(decision);
  renderTriggerTuning();
}

// The route is persisted by the existing channel switches. Old profiles
// with native grips and audio accents are already split configurations.
export function syncGripRoute(changed) {
  const device = editableDevice();
  const controls = capabilityControls(device);
  const source = $("gripSource");
  const split = controls.force && controls.triggerIndependent;
  source.querySelector('[value="split"]').disabled = !split;
  const shoulders = $("shoulderEnabled"), triggers = $("triggerEnabled");
  if (changed === "gripSource") {
    $("gripEnabled").checked = true;
    if (source.value === "native") {
      shoulders.checked = triggers.checked = false;
    } else if (!shoulders.checked && !triggers.checked && source.value === "audio") {
      shoulders.checked = controls.shoulders && !!state.profile.shoulder;
      triggers.checked = $("audioResponse").value === "adaptive" ? !!state.profile.adaptiveTriggers : !!state.profile.trigger;
    } else if (!shoulders.checked && !triggers.checked && source.value === "split") {
      shoulders.checked = controls.shoulders;
      triggers.checked = true;
    }
  }
  if (source.value !== "audio") {
    if (!split && $("gripEnabled").checked) triggers.checked = false;
    source.value = split && ((controls.shoulders && shoulders.checked) || triggers.checked) ? "split" : "native";
  }
  triggers.disabled = !split && source.value === "native" && $("gripEnabled").checked;
  updateGripControls();
  updateResistanceControls();
  refreshOutputIssue(device);
}

export function updateGripControls() {
  const controls = capabilityControls(editableDevice());
  const enabled = $("gripEnabled").checked && $("gripSource").value === "audio";
  const typedTelemetry=editableDevice()?.brand==="flydigi"&&$("flydigiInputSource")?.value==="telemetry";
  for (const id of ["gripGain", "gripSensitivity", "gripThreshold"]) {
    const audioOnly=id!=="gripGain";
    $(id).disabled = !enabled || typedTelemetry&&audioOnly;
    const row=$(id).closest?.("label");if(row&&audioOnly)row.hidden=typedTelemetry;
  }
  $("gripHint").textContent = !$("gripEnabled").checked
    ? "握把输出已关闭。"
    : enabled ? "音频控制握把，建议关闭游戏内的震动。"
    : $("gripSource").value === "split" ? "游戏控制握把，程序补充已开启的其他通道。游戏不支持震动时，握把将无反馈。"
    : controls.shared ? "R4 的握把与扳机共用 0x16 指令，无法分区输出；游戏直通握把时不会驱动音频扳机。"
    : !controls.force ? "当前设备不支持独立机械扳机，请直接开启游戏内震动或仅使用握把。"
    : "纯原生模式只保留游戏震动。需要补充扳机反馈时，请开启下方扳机输出，切换到分区输出并启动。";
}

export function outputIssue(profile, device) {
  if (!profile) return "";
  const response = profile.audioResponse || "continuous";
  const route = audioRoute(device, profile);
  const shoulder = route.channels[0] && !!profile.shoulder;
  const grip = route.channels[2];
  const trigger = route.channels[4] && (response === "adaptive" ? !!profile.adaptiveTriggers : !!profile.trigger);
  if (shoulder || grip || trigger) return "";
  return "当前没有启用的音频触觉输出通道。如需程序震动，请开启握把或使用「恢复音频握把」；程序不会在后台打开你关闭的通道。";
}

export function refreshOutputIssue(device = editableDevice()) {
  const issue = state.profile ? outputIssue({
    audioResponse: $("audioResponse").value, shoulder: $("shoulderEnabled").checked,
    grip: $("gripEnabled").checked, audioGrip: $("gripSource").value === "audio",
    trigger: $("triggerEnabled").checked, adaptiveTriggers: $("triggerEnabled").checked
  }, device) : "";
  $("audioOutputIssue").textContent = issue;
  $("audioOutputIssue").hidden = !issue;
  $("restoreAudioGrip").hidden = !issue;
  // This shortcut would turn an explicit source mode into custom. In pure
  // mode it must not be a hidden way out; the source-mode picker is the
  // explicit, confirmed path.
  const pure = sourceModeOf(state.profile) === "pure"
    || sourceModeOf({ sourceMode: state.savedSourceModes?.[device?.id] }) === "pure";
  $("restoreAudioGrip").disabled = pure;
  $("restoreAudioGrip").title = pure ? "纯净模式请先在来源模式中明确切换并保存，再开启音频握把。" : "";
}

export function updateResistanceControls() {
  const controls = capabilityControls(editableDevice());
  const adaptive = $("audioResponse").value === "adaptive" || isBlending();
  const enabled = adaptive && $("triggerEnabled").checked && controls.mechanicalResistance;
  const resistance = $("adaptiveResistance");
  resistance.disabled = !enabled;
  $("audioPanels").classList.toggle("bass-resistance", !!enabled && resistance.checked);
  const hint = $("adaptiveResistanceHint");
  hint.hidden = !adaptive || !controls.mechanicalResistance;
  hint.textContent = !enabled ? "开启下方的扳机输出后，可选低频阻力。"
    : resistance.checked ? "短击先反冲，持续低频再增加阻力，静音后释放。请在扳机卡片或共用参数中调节基础阻力，设为 0 即不施力。"
    : "低频阻力已关闭，扳机只响应短击。";
}

function isBlending() {
  return $("blendEnabled").checked && ["rhythm", "adaptive"].includes($("audioResponse").value);
}

export function renderBlendRatio() {
  const ratio = Number($("blendRatio").value);
  $("rhythmShare").textContent = (100 - ratio) + "%";
  $("adaptiveShare").textContent = ratio + "%";
  $("blendRatio").setAttribute("aria-valuetext", "节奏脉冲 " + (100 - ratio) + "%，自适应触觉 " + ratio + "%");
}

export function updateAudioResponseControls() {
  const response = $("audioResponse").value;
  const device = editableDevice();
  const controls = capabilityControls(device);
  const racing = response === "forza";
  const blend = isBlending();
  const adaptive = response === "adaptive" || blend;
  const directFlydigi = response === "continuous" && (controls.caps.directGripEligible === true || controls.caps.receiverProcessEligible===true);
  const typedTelemetry=directFlydigi&&!controls.caps.receiverProcessEligible&&$("flydigiInputSource")?.value==="telemetry";
  $("audioBlend").hidden = !["rhythm", "adaptive"].includes(response);
  $("blendControl").hidden = !blend;
  $("blendHint").textContent = !blend ? "用同一份声音同时计算节拍与游戏冲击，按比例合成各通道的反馈。"
    : "左侧更跟拍，右侧更突出打击与余震。滑杆只改变触觉比例，保存后生效。";
  renderBlendRatio();
  syncResponsePicker();
  renderMixSummary();
  $("audioPanels").classList.toggle("adaptive-mode", adaptive || racing);
  $("mixDampingField").hidden = racing || !controls.force;
  $("audioPanels").classList.toggle("native-audio", response !== "continuous");
  $("effectRack").hidden = !adaptive;
  $("effectControls").hidden = !adaptive && !racing;
  $("adaptiveControls").hidden = !adaptive;
  $("soundControls").hidden = typedTelemetry || !(["rhythm","adaptive"].includes(response) || directFlydigi);
  $("adapterInput").disabled = directFlydigi;
  const adapterLabel = $("adapterInput").closest?.("label");
  if (adapterLabel) adapterLabel.hidden = directFlydigi;
  if ($("adapterInputHint")) $("adapterInputHint").hidden = directFlydigi;
  if ($("flydigiSoundHint")) $("flydigiSoundHint").hidden = !directFlydigi;
  updateResistanceControls();
  $("triggerPressRow").hidden = response === "continuous" || !controls.triggers;
  const route = audioRoute(device, {
    ...(state.profile || {}),
    audioResponse: response,
    shoulder: $("shoulderEnabled").checked,
    grip: $("gripEnabled").checked,
    audioGrip: $("gripSource").value === "audio",
    trigger: $("triggerEnabled").checked,
    adaptiveTriggers: $("triggerEnabled").checked
  });
  for (const option of $("channelSelect").options) {
    const index = Number(option.value);
    option.hidden = !route.channels[index] || (index < 2 && response === "continuous");
    option.disabled = option.hidden;
  }
  const anyChannel = route.channels.some((available, index) =>
    available && !(index < 2 && response === "continuous"));
  $("channelSelect").disabled = !anyChannel || state.loading;
  if ($("channelSelect").selectedOptions[0]?.disabled) {
    const preferred = [2, 3, 0, 1, 4, 5].find(index => route.channels[index] && !(index < 2 && response === "continuous"));
    $("channelSelect").value = String(preferred ?? 2);
    loadChannel();
  }
  for (const id of ["dialogueStrength", "bgmSuppression", "dialogueLowLatency"]) $(id).disabled = response !== "continuous";
  updateFlydigiGripStyleControl(device);
  $("audioResponseHint").textContent = racing
    ? "在《地平线 5》中打开数据输出，地址填 127.0.0.1，端口填 5300。换挡和路面冲击作用于肩键与握把，LT / RT 按刹车和油门滑移估算。失联 200 ms 后退振。"
    : response === "adaptive" ? "启动前在首页选择游戏进程，运行中套用方案会沿用当前音源。开启音效优先可减少配乐误震，轻击不明显时可关闭。可分别调节强度、灵敏度与门限。按住才输出需要唯一匹配的 XInput 手柄。"
    : response === "rhythm"
    ? "开启音效优先可减弱居中的歌声，保留鼓点。轻击过弱时可关闭。冲刺后仍有余震时，可开启扳机「按住才输出」。"
    : "连续模式仅启用音频握把，需要唯一匹配的 XInput 手柄。切回原生模式时恢复原来的开关。";
  if (controls.caps.receiverProcessEligible) $("audioResponseHint").textContent =
    "无线日用候选：仅指定进程双握把连续音频，最多15分钟，强度≤26/255；扳机/DS未开放。";
  else if (controls.caps.directGripEligible) $("audioResponseHint").textContent =
    "飞智 direct HID 双握把：动态包络提取、持续伴奏抑制与短击优先，单侧幅值上限64/255；非真实多轨或独立载波，机械扳机和DS另行验证。";
  if(typedTelemetry) $("audioResponseHint").textContent="公开 Forza UDP 遥测只使用双握把增益；声音滤波、频段和门限不会改变遥测，切回音频仍保留原设置。";
  updateGripControls();
  refreshOutputIssue(device);
  const gripButton = $("gripCompatible");
  const savedPure = sourceModeOf({ sourceMode: state.savedSourceModes?.[device?.id] }) === "pure";
  const pure = sourceModeOf(state.profile) === "pure" || savedPure;
  const physical = selectedDevice();
  gripButton.disabled = state.loading || !state.profile || !device?.input || pure || device?.brand === "flydigi"
    || (!state.demo && !physical);
  gripButton.title = pure ? "纯净模式是独立保存的来源选择；请先切换到自定义来源并保存，再使用双握把兼容模式。"
    : !device ? "请先选择手柄"
    : !device.input ? "需要唯一在线且身份匹配的 XInput 手柄；请检查连接或断开同型号的其他手柄"
    : "连续音量只保留音频握把，关闭肩键、扳机和混合";
}

export function updateSourceModeControls() {
  const device = editableDevice();
  const profile = state.profile;
  const formProfile = profile && !state.loading ? readProfileFromForm() : profile;
  const current = sourceModeOf(formProfile);
  const running = activeSession();
  const locked = running || state.loading || state.saving || state.resetting || state.busy || state.motorTesting;
  const issue = formProfile ? (device?.brand === "flydigi" && current !== "pure"
    ? sourceModeStartBlocker(formProfile, device) : validateSourceProfile(formProfile, device)) : "";
  const unavailable = [];
  for (const button of document.querySelectorAll("#sourceModePicker [data-source-mode]")) {
    const mode = button.dataset.sourceMode;
    const plan = formProfile ? applySourceMode(formProfile, mode, device) : { ok: false, issue: "配置尚未加载。" };
    if (formProfile && mode !== current && !plan.ok)
      unavailable.push(`${sourceModeLabel(mode)}不可用：${plan.issue}`);
    button.setAttribute("aria-pressed", String(mode === current));
    button.disabled = !profile || locked || (mode !== current && !plan.ok);
    button.title = !profile ? "配置尚未加载。"
      : locked && running ? "请先停止当前会话并等待真实停止，再切换来源模式。"
      : locked ? "请等待当前操作结束。"
      : !plan.ok ? plan.issue : "";
  }
  $("sourceModeHint").textContent = !profile ? "请先读取手柄配置。"
    : running ? "当前会话运行中。请先停止并等待真实停止，再切换来源模式；不会自动启动或重启会话。"
    : locked ? "请等待当前操作结束，再切换来源模式。"
    : `${sourceModeLabel(current)}：${sourceModeDescription(current)}`;
  const warning = $("sourceModeIssue");
  warning.hidden = !issue && !unavailable.length && !(running && profile);
  warning.textContent = running && profile
    ? "请先停止当前会话并等待真实停止，再切换来源模式。"
    : issue ? "当前来源不可用：" + issue : unavailable.join(" ");
  const undo = $("undoSourceMode");
  const undoHere = state.sourceModeUndo?.deviceId === device?.id ? state.sourceModeUndo : null;
  undo.hidden = !undoHere;
  undo.disabled = !undoHere || locked;
  undo.title = undo.disabled && undoHere ? "请先等待当前操作结束。" : "";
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
