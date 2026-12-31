// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
// Pure source-mode decisions. No DOM, storage or network access belongs here.
import { audioRoute, capabilityControls } from "./hardware-capabilities.js";

export const SOURCE_MODES = ["custom", "deep", "pure", "full"];

export const SOURCE_MODE_INFO = {
  custom: {
    label: "自定义来源",
    short: "保留现有音频与原生路由",
    description: "旧配置默认。继续使用现有响应方式、握把来源和通道开关，不会自动改变任何参数。"
  },
  deep: {
    label: "深感",
    short: "音频主来源 · 六通道或双握把连续",
    description: "使用 WASAPI 默认混音或选定游戏进程，经现有 Rust 管线驱动已开启的音频通道；北通鲲鹏可调六通道，飞智 APEX 5 仅支持连续双握把音频。复用低频延展与冲击保留参数，不宣称真实分轨。显式来源模式只使用本机音频，不使用外部适配器输入。"
  },
  pure: {
    label: "纯净",
    short: "游戏物理 XInput 直通",
    description: "本应用不启动音频、合成或输出工作线程，不写零、不主动向马达发送测试或触觉指令，不隐藏或虚拟化设备，也不读取游戏震动幅值。不使用音频或外部适配器输入。全局「手柄防休眠」心跳与只读状态/电量查询独立于本模式，可能仍会运行；纯净模式不会自动关闭该全局设置。请在游戏内开启震动。"
  },
  full: {
    label: "全感",
    short: "分区协同，非同一执行器叠加",
    description: "分区协同，非同一执行器传统+音频叠加：游戏独占物理握把，音频只驱动你已开启的肩键或扳机；应用不会向握把发送 0x16。显式来源模式只使用本机音频，不使用外部适配器输入。"
  }
};

const RESPONSE_LABELS = {
  continuous: "连续音量",
  rhythm: "节奏脉冲",
  adaptive: "自适应游戏触觉",
  forza: "地平线 5 遥测"
};

export function normalizeSourceMode(value) {
  return SOURCE_MODES.includes(value) ? value : "custom";
}

export function sourceModeOf(profile) {
  return normalizeSourceMode(profile?.sourceMode);
}

export function sourceModeLabel(mode) {
  return SOURCE_MODE_INFO[normalizeSourceMode(mode)].label;
}

// Replacing the audio parameters with a preset/game mix must not silently
// leave an explicit source mode. Legacy replacements without their own
// sourceMode inherit the current mode; an explicit different mode is shown to
// the caller so it can require confirmation.
export function replacementSourceMode(settings, current) {
  return settings?.sourceMode === undefined ? sourceModeOf(current) : sourceModeOf(settings);
}

export function sourceModeSwitchNotice(from, to) {
  const before = sourceModeLabel(from), after = sourceModeLabel(to);
  const explicit = sourceModeOf({ sourceMode: to }) !== "custom"
    ? "显式来源模式只使用本机音频（系统混音或选定游戏进程）；若已开启「允许本机游戏适配器」，切换时会关闭它。"
    : "";
  const effect = sourceModeOf({ sourceMode: to }) === "pure"
    ? "保存后本应用不会启动音频或输出工作线程，也不会主动写马达；游戏物理直通仍需在游戏内开启震动。"
    : sourceModeOf({ sourceMode: from }) === "pure"
      ? "保存后本应用可按新的来源模式启动音频或输出；纯净模式不会自动恢复，如需直通请再次明确切换。"
      : "只切换来源模式，不会自动开启你关闭的音频通道、增益或力反馈。";
  return `来源模式将从「${before}」切换为「${after}」。${effect}${explicit}确认切换吗？`;
}

// Manual adapter-input changes are source-critical. Under custom they keep the
// legacy live behaviour. Under an explicit mode the user must explicitly leave
// that mode (only while stopped); a running session is never retargeted.
export function adapterInputChange(profile, checked, running, device) {
  if (!profile) return { ok: false, issue: "配置尚未加载。", profile: null, changedMode: false };
  const next = checked === true;
  if (next && device?.gripContinuous === true)
    return {
      ok: false, profile: null, changedMode: false,
      issue: "飞智 APEX 5 不支持北通旧外部适配器开关；如需授权 ApexAudio 来源，请在自定义来源中选择飞智输入来源。"
    };
  if (running && next !== (profile.adapterInput === true))
    return { ok: false, issue: "运行中不能切换外部适配器音源；请先停止当前会话。", profile: null, changedMode: false };
  if (sourceModeOf(profile) === "custom")
    return { ok: true, issue: "", profile: { ...profile, adapterInput: next, audioSourceExplicit: next ? false : profile.audioSourceExplicit }, changedMode: false };
  if (next === (profile.adapterInput === true))
    return { ok: true, issue: "", profile, changedMode: false };
  if (running)
    return {
      ok: false, profile: null, changedMode: false,
      issue: "当前来源模式只使用本机音频，运行中不能切换外部适配器输入；请先停止会话。"
    };
  return {
    ok: true, issue: "", changedMode: true,
    profile: { ...profile, adapterInput: next, sourceMode: "custom", audioSourceExplicit: next ? false : profile.audioSourceExplicit }
  };
}

export function adapterInputSwitchNotice(enabled) {
  return `显式来源模式只使用本机音频（系统混音或选定游戏进程）；${enabled ? "开启" : "关闭"}外部适配器输入会把来源模式改为「自定义来源」。确认切换吗？`;
}

export function sourceModeDescription(mode) {
  return SOURCE_MODE_INFO[normalizeSourceMode(mode)].description;
}

export function activeAudioTrigger(profile) {
  return profile?.audioResponse === "adaptive"
    ? profile?.adaptiveTriggers === true
    : profile?.trigger === true;
}

function hasNativeAudio(device) {
  const controls = capabilityControls(device);
  return device?.nativeRhythm === true && controls.trusted &&
    (controls.grips || controls.shoulders || controls.triggers);
}

function hasPhysicalInput(device) {
  const controls = capabilityControls(device);
  return controls.caps.trusted ? controls.caps.evidence.inputObserved === true : device?.input === true;
}

function isFlydigiDirect(device) {
  const caps=capabilityControls(device).caps;
  return caps.directGripEligible === true || caps.receiverProcessEligible === true;
}

function flydigiGripOnly(profile) {
  return profile?.audioResponse === "continuous" &&
    profile?.grip === true && profile?.audioGrip === true &&
    profile?.shoulder === false && profile?.trigger === false &&
    profile?.adaptiveTriggers !== true && profile?.adapterInput !== true &&
    profile?.shoulderPress !== true && profile?.triggerPress !== true;
}

function hasShoulder(profile, device) {
  return audioRoute(device, profile).channels[0] && profile?.shoulder === true;
}

function hasTrigger(profile, device) {
  return audioRoute(device, profile).channels[4] && activeAudioTrigger(profile);
}

export function hasAudioOutput(profile, device) {
  const route = audioRoute(device, profile);
  // Preset-editing compatibility for the legacy APEX 5 fixture only.
  // sourceModeStartBlocker/start_guard still reject any real non-pure start.
  if (device?.gripContinuous === true && profile?.grip === true && profile?.audioGrip === true)
    return true;
  return (route.channels[0] && profile?.shoulder === true)
    || route.channels[2]
    || (route.channels[4] && activeAudioTrigger(profile));
}

export function hasIndependentAccent(profile, device) {
  return hasShoulder(profile, device) || hasTrigger(profile, device);
}

// R4 and G4 share report 0x16 or have no independent accent channels. S6/F4
// devices are the only ones already validated for split ownership.
export function fullDeviceIssue(device) {
  if (!device) return "请先选择手柄。";
  const controls = capabilityControls(device);
  const caps = controls.caps;
  const policy = device.dsBridge?.policy;
  if (policy === "R4")
    return "R4 的握把与扳机共用传统震动指令（0x16），无法让游戏独占握把并同时由音频驱动肩/扳机。";
  if (policy === "G4")
    return "G4 没有独立肩/扳机音频位置，无法实现全感分区协同。";
  if (policy !== "S6" && policy !== "F4")
    return "全感模式仅支持已验证独立所有权的 S6/F4（forceTriggers）设备；未知或缺失的 policy 不会放行。";
  if (device.dsBridge?.version !== 1)
    return "设备能力声明版本未知，无法确认全感模式的独立所有权。";
  if (device.linear === true || device.sharedTriggers === true)
    return "当前设备为 shared linear 或共用扳机指令，游戏震动与扳机共用指令，无法实现全感分区协同。";
  if (device.forceTriggers !== true)
    return "全感模式仅支持已验证独立所有权的 S6/F4（forceTriggers）设备。";
  if (!hasPhysicalInput(device))
    return "全感模式需要唯一匹配的物理 XInput 输入，游戏才能直通握把。";
  if (device.direct !== true)
    return "全感模式需要可独立直通握把与音频位置的设备能力。";
  if (device.dsBridge?.eligible !== true
      || !Object.prototype.hasOwnProperty.call(device.dsBridge ?? {}, "reason")
      || device.dsBridge.reason !== null)
    return "全感模式需要已证实唯一在线、未占用且可用的物理手柄目标。";
  if (!hasNativeAudio(device))
    return "全感模式需要支持原生音频驱动的鲲鹏手柄。";
  const expectedShoulders = policy === "S6";
  if (device.shoulders !== expectedShoulders
      || device.dsBridge?.shoulders !== expectedShoulders
      || device.dsBridge?.triggerKind !== "force")
    return "设备能力与 S6/F4 独立所有权声明冲突，无法使用全感模式。";
  if (!caps.trusted || !controls.trusted || caps.model?.policy !== policy)
    return "全感模式需要已验证 hardwareCapabilities 的 S6/F4 设备；未知、缺失或矛盾的声明不会放行。";
  if (!controls.force || !controls.mechanicalResistance || !controls.triggerIndependent
      || caps.triggers?.sharedTriggers === true)
    return "全感模式仅支持已验证独立所有权的 S6/F4（forceTriggers）设备。";
  if (caps.evidence.directControl !== true || caps.evidence.inputObserved !== true
      || caps.evidence.sessionAttached === true)
    return "全感模式需要已验证的唯一物理 XInput 直通目标。";
  if (caps.output?.applicationEligible !== true || caps.output?.reason !== null
      || caps.evidence.controllerConnection !== "confirmed"
      || caps.evidence.physicalBinding === "ambiguous")
    return "全感模式需要已证实唯一在线、未占用且可用的物理手柄目标。";
  return "";
}

// Validate a profile already carrying an explicit sourceMode. This must not
// repair the route: an unsupported saved mode is shown, not silently changed.
export function validateSourceProfile(profile, device) {
  if (!profile) return "配置尚未加载。";
  const mode = sourceModeOf(profile);
  if (mode === "custom") {
    if (device?.gripContinuous === true && profile.adapterInput === true)
      return "飞智 APEX 5 不支持北通旧外部适配器开关；请关闭「允许本机游戏适配器」。ApexAudio 通过自定义来源的独立入口使用。";
    if (device?.gripContinuous === true && isFlydigiDirect(device)) {
      return flydigiGripOnly(profile)
        ? ""
        : "飞智 APEX 5 直连握把仅允许双握把连续音频（握把开启、音频握把开启，关闭肩键/扳机/适配器输入）；不会自动修改配置。";
    }
    if (device?.gripContinuous === true && !hasPhysicalInput(device))
      return "飞智 APEX 5 候选、待验证：尚未通过唯一物理容器与 XInput 精确身份校验，未启用输出。";
    return "";
  }
  if (profile.adapterInput === true)
    return "显式来源模式只使用本机音频（系统混音或选定游戏进程），不能启用外部适配器输入；请关闭「允许本机游戏适配器」或切回自定义来源。";
  if (mode === "pure") {
    return hasPhysicalInput(device)
      ? ""
      : "纯净模式需要唯一匹配的物理 XInput 输入；当前未检测到。";
  }
  if (mode === "deep" && device?.gripContinuous === true) {
    if (["rear","apex-ring","telemetry"].includes(profile.flydigiInputSource)) return "后置 PCM、外部实时混音和遥测仅支持自定义来源；请选择系统或指定进程混音。";
    if (!isFlydigiDirect(device) && !hasPhysicalInput(device))
      return "飞智 APEX 5 深感需要唯一在线且身份匹配的 XInput 手柄；请检查连接或断开同型号的其他手柄。";
    if (profile.audioResponse !== "continuous")
      return "飞智 APEX 5 深感只支持连续双握把音频；请重新应用深感，或切回自定义。";
    if (!profile.grip || !profile.audioGrip)
      return "飞智 APEX 5 深感配置不完整：需要开启握把音频输出（握把开启、音频握把开启）。";
    if (profile.shoulder || profile.trigger || profile.adaptiveTriggers)
      return "飞智 APEX 5 深感只支持双握把连续音频，不支持肩键或扳机音频位置。请重新应用深感，或切回自定义。";
    return "";
  }
  if (mode === "full") {
    const deviceIssue = fullDeviceIssue(device);
    if (deviceIssue) return deviceIssue;
  }
  if (!hasNativeAudio(device))
    return "当前设备不支持原生音频直驱，无法使用该音频来源模式。";
  if (mode === "deep") {
    if (!["rhythm", "adaptive"].includes(profile.audioResponse))
      return "深感配置不完整：需要节奏脉冲或自适应音频来源。请重新应用深感，或切回自定义。";
    if (profile.grip && !profile.audioGrip)
      return "深感配置不完整：握把仍由游戏/原生控制。请重新应用深感，或切回自定义。";
    if (!hasAudioOutput(profile, device))
      return "深感模式需要至少一个已启用的音频输出通道；不会自动开启已关闭的通道。";
    return "";
  }
  if (mode === "full") {
    if (!["rhythm", "adaptive"].includes(profile.audioResponse))
      return "全感配置不完整：需要节奏脉冲或自适应音频来源。请重新应用全感，或切回自定义。";
    if (!profile.grip || profile.audioGrip)
      return "全感配置不完整：握把必须由游戏独占（握把开启、音频握把关闭）。";
    if (!hasIndependentAccent(profile, device))
      return "全感模式需要至少一个已启用的肩键或扳机音频位置；不会自动开启已关闭的通道。";
    return "";
  }
  return "";
}

function changedFields(before, after) {
  const rows = [];
  if (before.flydigiInputSource !== after.flydigiInputSource) rows.push("飞智输入来源：" + (before.flydigiInputSource || "system") + " → " + (after.flydigiInputSource || "system"));
  if (sourceModeOf(before) !== sourceModeOf(after))
    rows.push(`来源模式：${sourceModeLabel(sourceModeOf(before))} → ${sourceModeLabel(sourceModeOf(after))}`);
  if (before.audioResponse !== after.audioResponse) {
    const noRestore = before.audioResponse === "continuous"
      && ["rhythm", "adaptive"].includes(after.audioResponse)
      ? "（只保留已开启的音频通道，不自动启用关闭项）" : "";
    rows.push(`音频响应：${RESPONSE_LABELS[before.audioResponse] || before.audioResponse} → ${RESPONSE_LABELS[after.audioResponse] || after.audioResponse}${noRestore}`);
  }
  if ((before.dialogueStrength ?? 0) !== (after.dialogueStrength ?? 0)
      || !!before.dialogue !== !!after.dialogue
      || !!before.bgm !== !!after.bgm
      || !!before.gripBgm !== !!after.gripBgm
      || !!before.shoulderBgm !== !!after.shoulderBgm)
    rows.push("连续模式专属的对白/背景抑制设置已清除（仅连续模式可用）。");
  if (before.previousChannels && !after.previousChannels)
    rows.push("连续模式记住的旧通道开关不会自动启用，已一并清除。");
  if (before.adapterInput !== after.adapterInput)
    rows.push(`外部适配器输入：${before.adapterInput ? "开启" : "关闭"} → ${after.adapterInput ? "开启" : "关闭"}（显式来源模式只使用本机音频）`);
  if (!!before.grip !== !!after.grip)
    rows.push(`握把开关：${before.grip ? "开启" : "关闭"} → ${after.grip ? "开启" : "关闭"}（全感下仅表示游戏握把，不产生应用握把输出）`);
  if (!!before.audioGrip !== !!after.audioGrip)
    rows.push(after.audioGrip ? "握把输出：切到音频触觉。" : "握把输出：切到游戏直通；本应用不再写握把。");
  if (!!before.mixGrip !== !!after.mixGrip)
    rows.push(after.mixGrip ? "握把路由：标记为游戏控制的分区输出。" : "握把路由：取消游戏控制的分区标记。");
  if (before.gamePreset && !after.gamePreset)
    rows.push("游戏方案标记已清除（音频响应方式改变）。");
  return rows;
}

// The one audio-response transition shared by the response picker and source
// mode application. Leaving continuous always clears continuous-only fields.
// Only an explicit response-picker change may restore previousChannels; source
// mode application opts out so it never silently re-enables closed channels.
export function changeAudioResponse(profile, response, { restorePreviousChannels = true } = {}) {
  const next = { ...profile, audioResponse: response };
  if (response === "continuous") {
    if (!next.previousChannels && (profile.audioResponse !== "continuous" ||
        profile.shoulder || profile.trigger || !profile.grip || !profile.audioGrip)) {
      const { shoulder, grip, audioGrip, trigger, triggerPress } = profile;
      next.previousChannels = { shoulder, grip, audioGrip, trigger, triggerPress };
    }
    Object.assign(next, { shoulder: false, grip: true, audioGrip: true, trigger: false, triggerPress: false });
  } else {
    if (restorePreviousChannels && profile.audioResponse === "continuous" && profile.previousChannels)
      Object.assign(next, profile.previousChannels);
    next.previousChannels = null;
    Object.assign(next, { dialogueStrength: 0, dialogue: false, bgm: false, gripBgm: false, shoulderBgm: false });
  }
  if (response !== profile.audioResponse) next.gamePreset = null;
  return next;
}

// Plan a user-requested mode application. It only changes routing fields and
// the explicit mode; gains, enable switches, force feedback and press gates
// are never turned on. Refusals explain what the user must enable themselves.
export function applySourceMode(profile, requested, device) {
  if (!profile) return { ok: false, issue: "配置尚未加载。", profile: null, changes: [] };
  const mode = normalizeSourceMode(requested);
  const before = profile;
  let next = { ...profile, sourceMode: mode };
  if (mode === "custom") {
    if (device?.gripContinuous === true && next.adapterInput === true) next.adapterInput = false;
    return { ok: true, issue: "", profile: next, changes: changedFields(before, next) };
  }
  if (mode === "pure") {
    if (!hasPhysicalInput(device))
      return {
        ok: false, profile: null, changes: [],
        issue: "纯净模式需要唯一匹配的物理 XInput 输入；当前未检测到。"
      };
    if (next.adapterInput === true) next.adapterInput = false;
    return { ok: true, issue: "", profile: next, changes: changedFields(before, next) };
  }
  if (mode === "deep" && device?.gripContinuous === true) {
    if (!isFlydigiDirect(device) && !hasPhysicalInput(device))
      return {
        ok: false, profile: null, changes: [],
        issue: "飞智 APEX 5 深感需要唯一在线且身份匹配的 XInput 手柄；当前未检测到。"
      };
    // APEX 5 exposes two supported grip motors; its mechanical trigger
    // feedback is a separate, currently locked capability. Deep mode is a
    // continuous two-grip audio mode: it never enables a closed grip output
    // and it never advertises shoulder/trigger/native rhythm channels.
    next = { ...profile, ...(["rear","apex-ring","telemetry"].includes(profile.flydigiInputSource) && { flydigiInputSource: "process", audioSourceExplicit:false }), sourceMode: mode, audioResponse: "continuous", previousChannels: null,
      dialogueStrength: 0, dialogue: false, bgm: false, gripBgm: false, shoulderBgm: false,
      shoulder: false, trigger: false, adaptiveTriggers: false, triggerPress: false,
      triggerVibration: false, audioGrip: true, mixGrip: false, adapterInput: false, gamePreset: null };
    if (next.grip !== true)
      return {
        ok: false, profile: null, changes: [],
        issue: "飞智 APEX 5 深感需要已开启的握把音频输出；不会自动开启已关闭的握把。"
      };
    if (!hasAudioOutput(next, device))
      return {
        ok: false, profile: null, changes: [],
        issue: "深感模式需要至少一个已启用的音频输出通道；不会自动开启已关闭的通道。"
      };
    return { ok: true, issue: "", profile: next, changes: changedFields(before, next) };
  }
  if (mode === "full") {
    const issue = fullDeviceIssue(device);
    if (issue) return { ok: false, profile: null, changes: [], issue };
  }
  if (!hasNativeAudio(device))
    return {
      ok: false, profile: null, changes: [],
      issue: "当前设备不支持原生音频直驱，无法应用该音频来源模式。"
    };
  if (mode === "deep") {
    if (!["rhythm", "adaptive"].includes(next.audioResponse))
      next = changeAudioResponse(profile, "rhythm", { restorePreviousChannels: false });
    else
      next = { ...next, previousChannels: null, dialogueStrength: 0, dialogue: false,
        bgm: false, gripBgm: false, shoulderBgm: false };
    next.sourceMode = mode;
    next.audioGrip = true;
    next.mixGrip = false;
    if (next.adapterInput === true) next.adapterInput = false;
    if (!hasAudioOutput(next, device))
      return {
        ok: false, profile: null, changes: [],
        issue: "深感模式需要至少一个已启用的音频输出通道；不会自动开启已关闭的握把、肩键或扳机。"
      };
    return { ok: true, issue: "", profile: next, changes: changedFields(before, next) };
  }
  if (!["rhythm", "adaptive"].includes(next.audioResponse))
    next = changeAudioResponse(profile, "rhythm", { restorePreviousChannels: false });
  else
    next = { ...next, previousChannels: null, dialogueStrength: 0, dialogue: false,
      bgm: false, gripBgm: false, shoulderBgm: false };
  next.sourceMode = mode;
  next.grip = true;
  next.audioGrip = false;
  next.mixGrip = true;
  if (next.adapterInput === true) next.adapterInput = false;
  if (!hasIndependentAccent(next, device))
    return {
      ok: false, profile: null, changes: [],
      issue: "全感模式需要至少一个已启用的肩键或扳机音频位置；不会自动开启已关闭的通道。"
    };
  return { ok: true, issue: "", profile: next, changes: changedFields(before, next) };
}

// Replace audio parameters from a preset/game mix without silently changing
// source ownership. Legacy mixes inherit the current explicit mode, but an
// audio mix is refused while pure: switching away from pure must be a separate
// confirmed action. Explicit modes on a mix still go through the same device
// capability and channel guards as the source-mode picker.
export function applyReplacementSourceMode(settings, current, device) {
  if (!settings) return { ok: false, issue: "预设数据不完整，请重新读取后再应用。", profile: null, changes: [], changedMode: false };
  const currentMode = sourceModeOf(current);
  const explicit = settings.sourceMode !== undefined;
  const requested = explicit ? sourceModeOf(settings) : currentMode;
  if (!explicit && currentMode === "pure")
    return {
      ok: false, profile: null, changes: [], changedMode: false,
      issue: "当前是纯净模式，音频预设或游戏方案不会替换它。请先在来源模式中明确切换到其他模式并保存，再应用音频方案。"
    };
  const sameSystem = current?.audioSourceExplicit === true && settings.audioSourceExplicit === true;
  const replacement = { ...settings, sourceMode: requested, audioSourceExplicit: sameSystem };
  if (device?.brand === "flydigi" && replacement.flydigiInputSource === "system" && !sameSystem) replacement.flydigiInputSource = "process";
  const plan = applySourceMode(replacement, requested, device);
  let clearedAdapter = false;
  if (plan.ok && requested !== "custom") {
    clearedAdapter = plan.profile.adapterInput === true
      || (settings.adapterInput !== false && (current.adapterInput === true || settings.adapterInput === true));
    if (plan.profile.adapterInput !== false) plan.profile.adapterInput = false;
  }
  return { ...plan, changedMode: requested !== currentMode, clearedAdapter };
}

// These are the only manual edits that invalidate an explicit source mode.
// Gain, sensitivity, thresholds, force feedback, press gates and effect tuning
// remain compatible with the selected mode.
export function isSourceCriticalField(field) {
  return [
    "audioResponse", "grip", "audioGrip", "mixGrip",
    "shoulder", "trigger", "adaptiveTriggers", "adapterInput"
  ].includes(field);
}

export function markManualSourceMode(profile) {
  if (!profile || sourceModeOf(profile) === "custom") return profile;
  return { ...profile, sourceMode: "custom" };
}

// The undo button must restore the pre-application form even if later edits
// touched nested channel/trigger objects, and must restore the dirty flag too.
export function sourceModeUndoSnapshot(profile, dirty, deviceId) {
  return { profile: JSON.parse(JSON.stringify(profile)), dirty: !!dirty, deviceId };
}

export function restoreSourceModeUndo(snapshot, deviceId) {
  if (!snapshot) return null;
  if (snapshot.deviceId !== undefined && snapshot.deviceId !== deviceId) return null;
  return { profile: JSON.parse(JSON.stringify(snapshot.profile)), dirty: !!snapshot.dirty };
}

// Live tuning may change gains, presets and channels, but it must not silently
// change who owns the grip or switch source modes under a running session.
// Legacy presets have no sourceMode field; they inherit the active explicit
// mode, while an explicit different mode requires a stop first.
export function preserveActiveSourceMode(next, current, device) {
  if (!next || !current) return { ok: false, issue: "配置尚未加载。", profile: null };
  const currentMode = sourceModeOf(current);
  const explicit = next.sourceMode !== undefined;
  const nextMode = sourceModeOf(next);
  if (explicit && nextMode !== currentMode)
    return { ok: false, issue: "请先停止当前会话再切换来源模式。", profile: null };
  if (currentMode === "custom") {
    return { ok: true, issue: "", profile: { ...next, sourceMode: "custom" } };
  }
  if (currentMode === "pure")
    return { ok: false, issue: "纯净模式没有运行中的音频会话。", profile: null };
  const candidate = { ...next, sourceMode: currentMode };
  if (current.adapterInput === true)
    return {
      ok: false, issue: "当前来源模式不应启用外部适配器输入；请先停止会话并关闭适配器输入。",
      profile: null
    };
  if (candidate.adapterInput === true)
    return {
      ok: false, profile: null,
      issue: "当前来源模式只使用本机音频；运行中不能启用外部适配器输入。请先停止会话并切换到自定义来源。"
    };
  candidate.adapterInput = false;
  if (device?.gripContinuous === true) {
    if (currentMode !== "deep")
      return { ok: false, issue: "飞智 APEX 5 不支持全感模式；请先停止会话并切换来源模式。", profile: null };
    if (candidate.audioResponse !== "continuous")
      return { ok: false, issue: "飞智 APEX 5 深感只使用连续双握把音频；请先停止会话再应用此预设。", profile: null };
    candidate.audioGrip = true;
    candidate.mixGrip = false;
    candidate.shoulder = false;
    candidate.trigger = false;
    candidate.adaptiveTriggers = false;
    if (candidate.grip !== true)
      return { ok: false, issue: "飞智 APEX 5 深感需要已开启的握把音频输出；不会自动开启已关闭的握把。", profile: null };
    if (!hasAudioOutput(candidate, device))
      return { ok: false, issue: "深感模式需要至少一个已启用的音频输出通道；不会自动开启已关闭的通道。", profile: null };
    return { ok: true, issue: "", profile: candidate };
  }
  if (!["rhythm", "adaptive"].includes(candidate.audioResponse))
    return { ok: false, issue: "当前来源模式使用音频响应；请先停止会话再应用此预设。", profile: null };
  if (!hasNativeAudio(device))
    return { ok: false, issue: "当前设备不支持原生音频直驱。", profile: null };
  if (currentMode === "deep") {
    candidate.audioGrip = true;
    candidate.mixGrip = false;
    if (!hasAudioOutput(candidate, device))
      return { ok: false, issue: "深感模式需要至少一个已启用的音频输出通道；不会自动开启已关闭的通道。", profile: null };
    return { ok: true, issue: "", profile: candidate };
  }
  const deviceIssue = fullDeviceIssue(device);
  if (deviceIssue) return { ok: false, issue: deviceIssue, profile: null };
  candidate.grip = true;
  candidate.audioGrip = false;
  candidate.mixGrip = true;
  if (!hasIndependentAccent(candidate, device))
    return { ok: false, issue: "全感模式需要至少一个已启用的肩键或扳机音频位置；不会自动开启已关闭的通道。", profile: null };
  return { ok: true, issue: "", profile: candidate };
}

// Pure mode never starts an application worker. This helper is shared by the
// page renderer and the start handler so the button and network action agree.
export function flydigiReadOnlyOutput(device) {
  if (device?.brand !== "flydigi" && device?.provider !== "flydigi") return null;
  const { caps } = capabilityControls(device);
  if (caps.directGripEligible || caps.receiverProcessEligible) return null;
  const transport = caps.trusted ? caps.evidence?.transport : "unknown";
  if (caps.receiverPulseSample) return {
    label: "无线常规输出未开放",
    reason: caps.note + (caps.receiverValidationAvailable ? " 仅可在独立实验区逐次授权限幅验证。" : "")
  };
  if (transport === "receiver") return {
    label: "无线仅支持输入观察",
    reason: "当前连接为 2.4G 无线接收器，可观察按键和摇杆；本版本尚未验证无线触觉输出。切换音源不会开启震动。使用数据线直连后，仍须通过设备与固件检查才能启用双握把。"
  };
  return {
    label: transport === "usb" ? "有线输出未就绪" : "设备输出未确认",
    reason: "飞智设备的有线直接 HID 候选未通过严格扫描：仅保留只读诊断，禁止应用马达输出。"
  };
}

export function sourceModeStartBlocker(profile, device) {
  if (!profile) return "配置尚未加载。";
  if (sourceModeOf(profile) === "pure")
    return "纯净模式仅使用游戏物理 XInput 直通；请在游戏内开启震动，本应用不会启动音频或输出工作线程，也不会主动向马达发送测试指令。全局「手柄防休眠」心跳与只读状态/电量查询独立于本模式，且不会被纯净模式自动关闭。";
  if (device?.brand === "flydigi" || device?.provider === "flydigi") {
    const unavailable = flydigiReadOnlyOutput(device);
    if (unavailable) return unavailable.reason;
    if (capabilityControls(device).caps.receiverProcessEligible && profile.flydigiInputSource !== "process")
      return "无线日用候选只支持明确指定进程。请选择播放器或游戏进程；音源为所选进程及其子进程树，不会回退全电脑声音。";
    if (!["custom", "deep"].includes(sourceModeOf(profile)))
      return "飞智 APEX 5 仅支持自定义/深感双握把连续音频；全感、纯通、适配器输入及其他来源模式不会启动输出。";
  }
  const issue = validateSourceProfile(profile, device);
  if (issue) return issue;
  if (!hasAudioOutput(profile, device))
    return "当前没有设备支持的已启用音频输出位置；请先开启握把、肩键或扳机后再启动。不会自动开启已关闭的通道。";
  return "";
}

export const PURE_MOTOR_ISSUE = "纯净模式不发送测试震动；请在游戏内测试，或先切换到其他来源模式并保存。";

// Guard all application-initiated physical motor tests against both an unsaved
// pure form and a previously saved pure profile whose form is being edited.
export function sourceModeMotorIssue(profile, savedMode) {
  if (sourceModeOf(profile) === "pure" || sourceModeOf({ sourceMode: savedMode }) === "pure")
    return PURE_MOTOR_ISSUE;
  return "";
}
