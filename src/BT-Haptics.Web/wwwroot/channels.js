// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { readRack } from "./effect-rack.js";
import { audioRoute, capabilityControls } from "./hardware-capabilities.js";
import { sourceModeOf } from "./source-modes.js";
import { $, defaultBands, state } from "./state.js";
import { editableDevice, markDirty, setRange } from "./ui.js";

export const effectFields = ["impact", "tail", "recoil", "damping", "separation"];

export function flydigiGripStyleAvailable(device) {
  const controls = capabilityControls(device);
  return device?.brand === "flydigi" && device?.provider === "flydigi"
    && controls.trusted && (controls.caps.directGripEligible || controls.caps.receiverProcessEligible);
}

export function flydigiGripStyle(value) {
  return value === "rich" ? "rich" : "clear";
}

export function flydigiInputSource(value) { return ["system", "rear", "apex-ring", "telemetry"].includes(value) ? value : "process"; }

export function cloneProfile(profile) {
  return {
    ...profile,
    ...(profile.effects && { effects: { ...profile.effects } }),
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

export function cloneDualSense(profile) {
  if (!profile) return profile;
  const sticks = profile.sticks ? {
    ...profile.sticks,
    lt: profile.sticks.lt ? { ...profile.sticks.lt } : profile.sticks.lt,
    rt: profile.sticks.rt ? { ...profile.sticks.rt } : profile.sticks.rt,
    right: profile.sticks.right ? { ...profile.sticks.right } : profile.sticks.right
  } : profile.sticks;
  return {
    ...profile,
    gains: profile.gains ? [...profile.gains] : profile.gains,
    enabled: profile.enabled ? [...profile.enabled] : profile.enabled,
    sticks
  };
}

// Keep legacy arrays (channels[6], triggers per side) intact for compatibility,
// but never let an old top-level switch or remembered channel turn a position
// back on when the verified device policy does not support it.
export function sanitizeProfileForDevice(profile, device) {
  if (!profile) return profile;
  const controls = capabilityControls(device);
  const route = audioRoute(device, profile);
  const next = { ...profile };
  if (device?.brand === "flydigi" && device?.provider === "flydigi") {
    next.flydigiGripStyle = flydigiGripStyle(next.flydigiGripStyle);
    next.flydigiInputSource = flydigiInputSource(next.flydigiInputSource);
    next.adapterInput = false;
  } else {
    delete next.flydigiGripStyle;
    if (!(device?.nativeRhythm === true && device?.direct === true && sourceModeOf(next)==="custom" && ["rhythm","adaptive"].includes(next.audioResponse) && !next.adapterInput && ["rear","apex-ring"].includes(next.flydigiInputSource))) delete next.flydigiInputSource;
    else next.audioSourceExplicit=false;
  }
  if (!controls.shoulders) {
    next.shoulder = false;
    next.shoulderPress = false;
    next.adaptiveShoulderEcho = false;
  }
  if (!controls.grips) {
    next.grip = false;
    next.audioGrip = false;
    next.mixGrip = false;
  }
  if (!controls.triggers || !route.trigger) {
    next.trigger = false;
    next.adaptiveTriggers = false;
    next.triggerPress = false;
    next.adaptiveResistance = false;
  }
  if (!controls.force) next.adaptiveResistance = false;
  if (!controls.trusted) next.audioResponse = "continuous";
  if (next.previousChannels) {
    next.previousChannels = {
      ...next.previousChannels,
      shoulder: controls.shoulders && !!next.previousChannels.shoulder,
      grip: controls.grips && !!next.previousChannels.grip,
      audioGrip: controls.grips && !!next.previousChannels.audioGrip,
      trigger: controls.triggers && !!next.previousChannels.trigger,
      triggerPress: controls.triggers && !!next.previousChannels.triggerPress
    };
  }
  return next;
}

export function commonChannel(profile, index) {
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

export function readProfileFromForm() {
  const profile = cloneProfile(state.profile);
  const device = editableDevice();
  const controls = capabilityControls(device);
  profile.sourceMode = sourceModeOf(profile);
  profile.audioResponse = $("audioResponse").value;
  if ($("setupSystemAudio")) profile.audioSourceExplicit = $("setupSystemAudio").checked;
  if (flydigiGripStyleAvailable(device)) { profile.flydigiGripStyle = flydigiGripStyle($("flydigiGripStyle")?.value ?? profile.flydigiGripStyle); profile.flydigiInputSource = flydigiInputSource($("flydigiInputSource")?.value ?? profile.flydigiInputSource); profile.audioSourceExplicit = profile.flydigiInputSource === "system" && profile.audioSourceExplicit === true; }
  if (device?.brand !== "flydigi" && device?.nativeRhythm===true && device?.direct===true && sourceModeOf(profile)==="custom" && ["rhythm","adaptive"].includes(profile.audioResponse) && !profile.adapterInput) {
    const source=$("flydigiInputSource")?.value;
    if(["rear","apex-ring"].includes(source)) {profile.flydigiInputSource=source;profile.audioSourceExplicit=false;}
    else delete profile.flydigiInputSource;
  }
  profile.blendEnabled = $("blendEnabled").checked;
  profile.adaptiveShare = Number($("blendRatio").value);
  profile.rack = readRack();
  profile.effects = Object.fromEntries(effectFields.map(key => [key, Number($("mix-" + key).value)]));
  profile.effects.dynamicFrequency = $("mix-dynamic").checked;
  profile.adaptiveGripCurve = $("adaptiveGripCurve").value;
  profile.adaptiveShoulderEcho = $("adaptiveShoulderEcho").checked;
  profile.adaptiveResistance = $("adaptiveResistance").checked;
  profile.shoulder = controls.shoulders && $("shoulderEnabled").checked;
  profile.shoulderGain = Number($("shoulderGain").value);
  profile.shoulderPress = $("shoulderPress").checked;
  profile.shoulderSensitivity = Number($("shoulderSensitivity").value);
  profile.shoulderThreshold = Number($("shoulderThreshold").value);
  profile.grip = controls.grips && $("gripEnabled").checked;
  profile.audioGrip = $("gripSource").value === "audio";
  profile.mixGrip = profile.grip && $("gripSource").value === "split";
  profile.gripGain = Number($("gripGain").value);
  profile.gripSensitivity = Number($("gripSensitivity").value);
  profile.gripThreshold = Number($("gripThreshold").value);
  const route = audioRoute(device, {
    ...profile,
    shoulder: $("shoulderEnabled").checked,
    grip: $("gripEnabled").checked,
    audioGrip: $("gripSource").value === "audio",
    trigger: $("triggerEnabled").checked,
    adaptiveTriggers: $("triggerEnabled").checked
  });
  profile.triggerPress = !$("triggerPressRow").hidden && $("triggerPress").checked && route.trigger;
  if (route.trigger) {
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
    if (controls.force) {
      profile.base = Number($("triggerBase").value);
      profile.start = Number($("triggerStart").value);
      profile.frequency = Number($("triggerFrequency").value);
    }
  } else {
    profile.trigger = false;
    profile.adaptiveTriggers = false;
    profile.triggerPress = false;
  }
  // Keep a pure native selection when switching between rhythm and adaptive.
  if (profile.grip && $("gripSource").value === "native") {
    profile.trigger = profile.adaptiveTriggers = false;
    profile.shoulder = false;
  }
  // These controls are disabled outside continuous mode. A disabled DOM value
  // may still hold the last continuous-mode setting, so never read it into a
  // profile that Rust will reject as a non-continuous configuration.
  if (profile.audioResponse === "continuous") {
    profile.dialogueStrength = Number($("dialogueStrength").value);
    profile.dialogue = profile.dialogueStrength > 0;
    profile.bgm = $("bgmSuppression").checked;
    profile.gripBgm = false;
    profile.shoulderBgm = false;
  } else {
    profile.dialogueStrength = 0;
    profile.dialogue = false;
    profile.bgm = false;
    profile.gripBgm = false;
    profile.shoulderBgm = false;
    profile.previousChannels = null;
  }
  profile.focusEffects = $("focusEffects").checked;
  profile.lowLatencyDialogue = $("dialogueLowLatency").checked;
  profile.voiceFilter = $("voiceFilter").value;
  for (const key of ["impactProtection","harmonicSuppression","autoGain","adapterInput"]) profile[key] = $(key).checked;
  profile.sensitivity = 100;
  return profile;
}

export function loadChannel() {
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
  const telemetry=editableDevice()?.brand==="flydigi"&&$("flydigiInputSource")?.value==="telemetry";
  for (const input of [$("channelGain"), $("channelSensitivity"), $("channelThreshold"), ...document.querySelectorAll("#bandGrid input")]) {
    input.disabled = !override || telemetry&&input!==$("channelGain");
  }
  for(const id of ["channelSensitivity","channelThreshold"]) {const row=$(id).closest?.("label");if(row)row.hidden=telemetry;}
  if($("bandGrid"))$("bandGrid").hidden=telemetry;
  setRange("channelGain", channel.gain, "channelGainValue");
  setRange("channelSensitivity", channel.sensitivity, "channelSensitivityValue");
  setRange("channelThreshold", channel.threshold, "channelThresholdValue");
  const rhythmBands = [[5,18,52,92,55,10,0], [90,100,46,8,0,0,0], [22,55,90,46,12,0,0]];
  const bands = channel.curve || ($("audioResponse").value === "rhythm" ? rhythmBands[Math.floor(index / 2)] : defaultBands);
  document.querySelectorAll("#bandGrid input").forEach((input, band) => {
    input.value = bands[band];
    input.parentElement.querySelector("output").textContent = `${bands[band]}%`;
  });
}

export function updateChannelFromForm(editCurve = false) {
  if (!state.profile) return;
  const route = audioRoute(editableDevice(), readProfileFromForm());
  if (!route.channels[state.channelIndex]) return;
  const channels = state.profile.channels ? [...state.profile.channels] : new Array(6).fill(null);
  const index = state.channelIndex;
  if (!$("channelOverride").checked) {
    channels[index] = null;
  } else {
    const existing = channels[index] || commonChannel(readProfileFromForm(), index);
    const telemetry=editableDevice()?.brand==="flydigi"&&$("flydigiInputSource")?.value==="telemetry";
    const curve = [...document.querySelectorAll("#bandGrid input")].map((input) => Number(input.value));
    channels[index] = {
      ...existing,
      followTriggerResponse: index >= 4 && editCurve && !!existing.followTriggerResponse,
      gain: Number($("channelGain").value),
      sensitivity: telemetry ? existing.sensitivity : Number($("channelSensitivity").value),
      threshold: telemetry ? existing.threshold : Number($("channelThreshold").value),
      curve: !telemetry&&editCurve ? curve : existing.curve,
      points: !telemetry&&editCurve ? null : existing.points
    };
  }
  state.profile.channels = channels;
  markDirty();
}

export function syncGroupChannelField(id) {
  const fields = {shoulderGain:[0,"gain"],shoulderSensitivity:[0,"sensitivity"],shoulderThreshold:[0,"threshold"],
    gripGain:[2,"gain"],gripSensitivity:[2,"sensitivity"],gripThreshold:[2,"threshold"]};
  const field = fields[id];
  if (!field || !state.profile?.channels) return;
  for (const i of [field[0],field[0]+1]) {
    if (state.profile.channels[i]) state.profile.channels[i] = {...state.profile.channels[i],[field[1]]:Number($(id).value)};
  }
  loadChannel();
}
