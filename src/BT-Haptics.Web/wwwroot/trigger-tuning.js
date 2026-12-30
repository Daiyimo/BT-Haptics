// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state } from "./state.js";
import { editableDevice, markDirty, setRange } from "./ui.js";
import { audioRoute, capabilityControls } from "./hardware-capabilities.js";

export const triggerSides = ["left", "right"];

export function buildMusicRhythmProfile(settings, device) {
  const controls = capabilityControls(device);
  const next = buildRhythmTriggerProfile(settings, device);
  next.audioResponse = "rhythm";
  next.previousChannels = null;
  next.gamePreset = null;
  next.shoulder = controls.shoulders; next.shoulderGain = 35; next.shoulderSensitivity = 80; next.shoulderThreshold = 15;
  next.focusEffects = false; next.mixGrip = false; next.blendEnabled = false;
  next.grip = controls.grips; next.audioGrip = controls.grips; next.gripGain = 40; next.gripSensitivity = 90; next.gripThreshold = 12;
  next.shoulderPress = false; next.triggerPress = false;
  const curves = [[0,10,35,90,65,10,0], [85,100,30,0,0,0,0], [85,70,15,0,0,0,0]];
  next.channels = Array.from({length:6}, (_,i) => {
    if ((i < 2 && !controls.shoulders) || (i >= 2 && i < 4 && !controls.grips) ||
        (i >= 4 && !controls.triggers)) return next.channels?.[i] ?? null;
    return {
      gain:i<2?35:i<4?40:100, sensitivity:i<2?80:i<4?90:70,
      threshold:i<2?15:12, curve:[...curves[Math.floor(i/2)]], points:null,
      base:0,kick:18,start:controls.force?3:0,frequency:controls.force?20:0,
      travel:9,followTriggerResponse:i>=4
    };
  });
  if (controls.triggers) {
    next.triggers = {
      left:{strength:18,base:0,start:controls.force?3:0,frequency:controls.force?20:0,travel:9,followShared:false},
      right:{strength:18,base:0,start:controls.force?3:0,frequency:controls.force?20:0,travel:9,followShared:false}
    };
  }
  return next;
}

export const triggerStarts = { soft: ["轻柔", 15], balanced: ["均衡", 30], strong: ["强反馈", 50], rhythm: ["节奏跟随", 30] };

const audioResponseNames = { forza: "地平线 5 遥测", continuous: "连续", rhythm: "节奏", adaptive: "自适应" };

// Trigger presets only make sense in a mode that actually drives the triggers.
// A saved audio preset may also carry trigger channels, so it must match the
// active audio response before its trigger fields are copied in.
export function triggerPresetModeError(choice, profile, presets = []) {
  const response = profile?.audioResponse || "continuous";
  if (response === "continuous") return "连续模式不使用独立扳机方案，请先切换到节奏或自适应模式。";
  if (!choice.startsWith("preset-")) return null;
  const preset = presets[Number(choice.slice("preset-".length))];
  if (!preset) return "找不到该扳机预设，请刷新预设列表。";
  const presetResponse = preset.settings?.audioResponse || "continuous";
  if (presetResponse !== response)
    return `此预设属于${audioResponseNames[presetResponse] || presetResponse}模式，请先切换到对应音频模式再套用扳机设置。`;
  return null;
}

export function buildRhythmTriggerProfile(settings, device) {
  const controls = capabilityControls(device);
  const next = structuredClone(settings);
  next.trigger = controls.triggers;
  if (!controls.triggers) {
    next.adaptiveTriggers = false;
    next.triggerPress = false;
    next.adaptiveResistance = false;
    return next;
  }
  next.adaptiveResistance = false;
  next.triggerSensitivity = 70;
  next.triggerThreshold = 12;
  next.base = 0;
  next.start = controls.force ? 3 : 0;
  next.dialogue = false;
  next.dialogueStrength = 0;
  next.bgm = false;
  next.gripBgm = false;
  next.shoulderBgm = false;
  next.channels = Array.from({ length: 6 }, (_, index) => next.channels?.[index] ?? null);
  next.triggers ??= {};
  const shared = { strength: next.kick ?? 30, frequency: next.frequency ?? 20, travel: 9 };
  for (const [index, side] of [[4, "left"], [5, "right"]]) {
    const previous = next.channels[index] || {};
    const trigger = sideTrigger(next, side, device, shared);
    const strength = Math.max(0, Math.min(controls.force ? (device.linear ? 50 : 30) : 100, trigger.strength ?? shared.strength));
    const frequency = controls.force ? (trigger.frequency ?? shared.frequency) : 0;
    next.channels[index] = {
      ...previous, gain: 100, sensitivity: 70, followTriggerResponse:true,
      threshold: 12, curve: [90, 75, 20, 0, 0, 0, 0], points: null,
      base: 0, kick: strength, start: controls.force ? 3 : 0, frequency, travel: trigger.travel ?? 9
    };
    next.triggers[side] = {
      ...trigger, strength, base: 0, start: controls.force ? 3 : 0,
      frequency, travel: trigger.travel ?? 9, followShared: false
    };
  }
  return next;
}

export const triggerSharedFields = {
  kick: ["triggerKick", "triggerKickValue"],
  base: ["triggerBase", "triggerBaseValue"],
  start: ["triggerStart", "triggerStartValue"],
  frequency: ["triggerFrequency", "triggerFrequencyValue"],
  triggerSensitivity: ["triggerSensitivity", "triggerSensitivityValue"],
  triggerThreshold: ["triggerThreshold", "triggerThresholdValue"]
};

export function sharedTrigger() {
  return {
    strength: +$("triggerKick").value, base: +$("triggerBase").value,
    start: +$("triggerStart").value, frequency: +$("triggerFrequency").value, travel: 9
  };
}

export function sideTrigger(settings, side, device, shared) {
  const controls = capabilityControls(device);
  const explicit = settings.triggers?.[side];
  if (explicit) return explicit.followShared ? shared : explicit;
  const previous = settings.channels?.[side === "left" ? 4 : 5];
  return previous ? {
    strength: controls.force ? (device.linear ? previous.gain : previous.kick) : previous.kick, base: previous.base,
    start: previous.start, frequency: previous.frequency, travel: previous.travel ?? 9
  } : shared;
}

export function setSideTrigger(side, values) {
  state.profile.triggers = { ...state.profile.triggers, [side]: values };
  markDirty();
  renderTriggerTuning();
}

export function renderTriggerTuning() {
  const device = editableDevice();
  const controls = capabilityControls(device);
  if (!controls.triggers || !state.profile) return;
  const grip = $("gripEnabled")?.checked ?? state.profile.grip;
  const audioGrip = $("gripSource")?.value === "audio" ?? state.profile.audioGrip;
  const route = audioRoute(device, { ...state.profile, grip, audioGrip });
  const travelEnabled = route.trigger && device?.linearEffects === true;
  const shared = sharedTrigger();
  $("triggerTransport").textContent = (state.demo ? "演示设备" : device.details.split("·").at(-1).trim()) +
    (controls.shared ? " · 扳机与握把共用 0x16；左右为独立调参，不是独立报告" : " · 左右独立调参；物理报告独立") +
    (!route.trigger ? " · 游戏占用握把，音频扳机已禁用" : "");
  for (const [index, side] of triggerSides.entries()) {
    const card = $("triggerSides").children[index];
    const values = sideTrigger(state.profile, side, device, shared);
    const independent = values !== shared;
    const toggle = card.querySelector("[data-independent]");
    toggle.checked = independent;
    toggle.disabled = state.loading || !route.trigger;
    card.classList.toggle("independent", independent);
    card.querySelector("[data-strength-label]").textContent = controls.force ? "反冲强度" : "振动强度";
    card.querySelector("[data-field=strength]").max = controls.force ? (device.linear ? "50" : "60") : "100";
    for (const field of card.querySelectorAll("[data-field]")) {
      field.disabled = !independent || state.loading || !route.trigger;
      field.value = values[field.dataset.field];
      const unit = field.dataset.field === "travel" || field.dataset.field === "strength" ? "%" : "";
      card.querySelector(`[data-value=${field.dataset.field}]`).textContent = field.value + unit;
    }
    for (const field of card.querySelectorAll("[data-force]")) field.hidden = !controls.force;
    card.querySelector("[data-travel]").hidden = !travelEnabled;
    const travel = card.querySelector("[data-travel-preview]");
    travel.hidden = !travelEnabled;
    travel.querySelector("meter").value = values.travel;
    travel.querySelector("output").textContent = `${values.travel}%`;
    card.querySelector(".trigger-side-details").hidden = !controls.force && !travelEnabled;
    card.querySelector("[data-copy]").disabled = state.loading;
  }
}

export function renderTriggerOutput(session) {
  for (const [index, side] of triggerSides.entries()) {
    const level = Math.max(0, Math.min(100, session?.[side === "left" ? "triggerLeft" : "triggerRight"] || 0));
    const card = $("triggerSides").children[index];
    card.querySelector("[data-output-bar]").style.width = `${level}%`;
    card.querySelector("[data-output]").textContent = `${level}%`;
  }
}

export function refreshTriggerPresets() {
  const select = $("triggerPreset");
  const current = select.value;
  select.replaceChildren();
  for (const [key, [name]] of Object.entries(triggerStarts)) select.add(new Option(name, key));
  for (const [index, preset] of state.presets.entries()) select.add(new Option(preset.name, `preset-${index}`));
  if ([...select.options].some(option => option.value === current)) select.value = current;
  else select.value = "balanced";
}

export function setSharedTriggerFields(settings, device) {
  const controls = capabilityControls(device);
  $("triggerKick").max = controls.force ? (device.linear ? 50 : 60) : 100;
  $("triggerKickLabel").firstChild.textContent = controls.force ? "共用反冲强度 " : "共用振动强度 ";
  for (const [key, [input, output]] of Object.entries(triggerSharedFields)) {
    const percent = key === "triggerSensitivity" || key === "triggerThreshold" || (key === "kick" && !controls.force);
    setRange(input, settings[key] ?? settings.sensitivity, output, percent ? "%" : "");
  }
}
