// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
const triggerSides = ["left", "right"];
function buildMusicRhythmProfile(settings, device) {
  const next = buildRhythmTriggerProfile(settings, device);
  next.audioResponse = "rhythm";
  next.previousChannels = null;
  next.gamePreset = null;
  next.shoulder = !!device.shoulders; next.shoulderGain = 35; next.shoulderSensitivity = 80; next.shoulderThreshold = 15;
  next.grip = true; next.audioGrip = true; next.gripGain = 40; next.gripSensitivity = 90; next.gripThreshold = 12;
  next.shoulderPress = false; next.triggerPress = false;
  const curves = [[0,10,35,90,65,10,0], [85,100,30,0,0,0,0], [85,70,15,0,0,0,0]];
  next.channels = Array.from({length:6}, (_,i) => ({
    gain:i<2?35:i<4?40:100, sensitivity:i<2?80:i<4?90:70,
    threshold:i<2?15:12, curve:[...curves[Math.floor(i/2)]], points:null,
    base:0,kick:18,start:3,frequency:20,travel:9,followTriggerResponse:i>=4
  }));
  next.triggers = {left:{strength:18,base:0,start:3,frequency:20,travel:9,followShared:false},right:{strength:18,base:0,start:3,frequency:20,travel:9,followShared:false}};
  return next;
}
const triggerStarts = { soft: ["轻柔", 15], balanced: ["均衡", 30], strong: ["强反馈", 50], rhythm: ["节奏跟随", 30] };

function buildRhythmTriggerProfile(settings, device) {
  const next = structuredClone(settings);
  next.trigger = true;
  next.adaptiveResistance = false;
  next.triggerSensitivity = 70;
  next.triggerThreshold = 12;
  next.base = 0;
  next.start = 3;
  next.dialogue = false;
  next.dialogueStrength = 0;
  next.bgm = false;
  next.gripBgm = false;
  next.shoulderBgm = false;
  next.channels = Array.from({ length: 6 }, (_, index) => next.channels?.[index] ?? null);
  next.triggers ??= {};
  for (const [index, side] of [[4, "left"], [5, "right"]]) {
    const previous = next.channels[index] || {};
    const trigger = next.triggers[side] || {};
    const strength = Math.max(0, Math.min(device.linear ? 50 : 30, trigger.followShared ? next.kick ?? 30 : trigger.strength ?? next.kick ?? 30));
    const frequency = trigger.frequency ?? next.frequency ?? 20;
    next.channels[index] = {
      ...previous, gain: 100, sensitivity: 70, followTriggerResponse:true,
      threshold: 12, curve: [90, 75, 20, 0, 0, 0, 0], points: null,
      base: 0, kick: strength, start: 3, frequency, travel: trigger.travel ?? 9
    };
    next.triggers[side] = { ...trigger, strength, base: 0, start: 3, frequency, travel: trigger.travel ?? 9, followShared: false };
  }
  return next;
}
const triggerSharedFields = {
  kick: ["triggerKick", "triggerKickValue"],
  base: ["triggerBase", "triggerBaseValue"],
  start: ["triggerStart", "triggerStartValue"],
  frequency: ["triggerFrequency", "triggerFrequencyValue"],
  triggerSensitivity: ["triggerSensitivity", "triggerSensitivityValue"],
  triggerThreshold: ["triggerThreshold", "triggerThresholdValue"]
};

function sharedTrigger() {
  return {
    strength: +$("triggerKick").value, base: +$("triggerBase").value,
    start: +$("triggerStart").value, frequency: +$("triggerFrequency").value, travel: 9
  };
}

function sideTrigger(settings, side, device, shared) {
  const explicit = settings.triggers?.[side];
  if (explicit) return explicit.followShared ? shared : explicit;
  const previous = settings.channels?.[side === "left" ? 4 : 5];
  return previous ? {
    strength: device.linear ? previous.gain : previous.kick, base: previous.base,
    start: previous.start, frequency: previous.frequency, travel: previous.travel ?? 9
  } : shared;
}

function setSideTrigger(side, values) {
  state.profile.triggers = { ...state.profile.triggers, [side]: values };
  markDirty();
  renderTriggerTuning();
}

function renderTriggerTuning() {
  const device = editableDevice();
  if (!device?.direct || !state.profile) return;
  const shared = sharedTrigger();
  $("triggerTransport").textContent = state.demo ? "演示设备" : device.details.split("·").at(-1).trim();
  for (const [index, side] of triggerSides.entries()) {
    const card = $("triggerSides").children[index];
    const values = sideTrigger(state.profile, side, device, shared);
    const independent = values !== shared;
    const toggle = card.querySelector("[data-independent]");
    toggle.checked = independent;
    toggle.disabled = state.loading;
    card.classList.toggle("independent", independent);
    card.querySelector("[data-strength-label]").textContent = device.linear ? "输出强度" : "反冲强度";
    card.querySelector("[data-field=strength]").max = device.linear ? "100" : "60";
    for (const field of card.querySelectorAll("[data-field]")) {
      field.disabled = !independent || state.loading;
      field.value = values[field.dataset.field];
      const unit = field.dataset.field === "travel" || (field.dataset.field === "strength" && device.linear) ? "%" : "";
      card.querySelector(`[data-value=${field.dataset.field}]`).textContent = field.value + unit;
    }
    for (const field of card.querySelectorAll("[data-force]")) field.hidden = device.linear;
    card.querySelector("[data-travel]").hidden = !device.linearEffects;
    const travel = card.querySelector("[data-travel-preview]");
    travel.hidden = !device.linearEffects;
    travel.querySelector("meter").value = values.travel;
    travel.querySelector("output").textContent = `${values.travel}%`;
    card.querySelector(".trigger-side-details").hidden = device.linear && !device.linearEffects;
    card.querySelector("[data-copy]").disabled = state.loading;
  }
}

function renderTriggerOutput(session) {
  for (const [index, side] of triggerSides.entries()) {
    const level = Math.max(0, Math.min(100, session?.[side === "left" ? "triggerLeft" : "triggerRight"] || 0));
    const card = $("triggerSides").children[index];
    card.querySelector("[data-output-bar]").style.width = `${level}%`;
    card.querySelector("[data-output]").textContent = `${level}%`;
  }
}

function refreshTriggerPresets() {
  const select = $("triggerPreset");
  const current = select.value;
  select.replaceChildren();
  for (const [key, [name]] of Object.entries(triggerStarts)) select.add(new Option(name, key));
  for (const [index, preset] of state.presets.entries()) select.add(new Option(preset.name, `preset-${index}`));
  if ([...select.options].some(option => option.value === current)) select.value = current;
  else select.value = "balanced";
}

function setSharedTriggerFields(settings, device) {
  $("triggerKick").max = device.linear ? 100 : 60;
  $("triggerKickLabel").firstChild.textContent = device.linear ? "共用输出强度 " : "共用反冲强度 ";
  for (const [key, [input, output]] of Object.entries(triggerSharedFields)) {
    const percent = key === "triggerSensitivity" || key === "triggerThreshold" || (key === "kick" && device.linear);
    setRange(input, settings[key] ?? settings.sensitivity, output, percent ? "%" : "");
  }
}

function applyTriggerPreset() {
  const device = editableDevice();
  if (!device?.direct || !state.profile || state.loading) return;
  const choice = $("triggerPreset").value;
  const builtIn = triggerStarts[choice];
  if (choice === "rhythm") {
    state.profile = buildRhythmTriggerProfile(readProfileFromForm(), device);
    if (state.profile.audioResponse === "adaptive") state.profile.adaptiveTriggers = true;
    applyProfileToForm();
  } else if (builtIn) {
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
    if ($("audioResponse").value === "adaptive") {
      $("adaptiveResistance").checked = preset.audioResponse === "adaptive" && !!preset.adaptiveResistance;
      updateResistanceControls();
    }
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

if (typeof module !== "undefined" && module.exports) module.exports = { buildRhythmTriggerProfile, buildMusicRhythmProfile };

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
