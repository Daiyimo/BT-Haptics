// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import test from "node:test";
import assert from "node:assert/strict";
import { changeResponse } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { cloneProfile, commonChannel } from "../../src/BT-Haptics.Web/wwwroot/channels.js";
import { renderSaveState, savedMixLocked } from "../../src/BT-Haptics.Web/wwwroot/ui.js";
import { presetNameError } from "../../src/BT-Haptics.Web/wwwroot/presets.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { buildRhythmTriggerProfile } from "../../src/BT-Haptics.Web/wwwroot/trigger-tuning.js";
import { s6, deviceFor } from "./hardware-capabilities-fixtures.mjs";

test("rhythm trigger preset respects muted legacy sides and explicit shared settings", () => {
  const profile = { kick: 24, frequency: 18, channels: [null, null, null, null,
    { kick: 0, frequency: 12 }, { kick: 9, frequency: 14 }],
    triggers: { right: { strength: 0, frequency: 20, followShared: true } } };
  const { triggers } = buildRhythmTriggerProfile(profile, deviceFor(s6()));
  assert.deepEqual([triggers.left.strength, triggers.left.frequency], [0, 12]);
  assert.deepEqual([triggers.right.strength, triggers.right.frequency], [24, 18]);
  assert.equal(profile.triggers.left, undefined);
});

test("grip-only mode is reversible even across a profile save", () => {
  const base = { audioResponse:"rhythm", shoulder:true, grip:false, audioGrip:false,
    trigger:true, triggerPress:true, adaptiveTriggers:false };
  const grip = changeResponse(base, "continuous");
  assert.deepEqual([grip.shoulder, grip.grip, grip.audioGrip, grip.trigger, grip.triggerPress],
    [false, true, true, false, false]);
  const loaded = changeResponse(JSON.parse(JSON.stringify(grip)), "continuous");
  const restored = changeResponse({...loaded, dialogueStrength:60, bgm:true}, "rhythm");
  for (const key of Object.keys(base)) assert.equal(restored[key],base[key]);
  assert.equal(restored.dialogueStrength,0);
  assert.equal(restored.bgm,false);
  assert.equal(restored.previousChannels,null);
});

test("cloneProfile deep-copies channel curves and trigger overrides", () => {
  const original = {
    channels: [{ gain: 50, curve: [1, 2, 3], points: [[0, 0], [1, 1]] }, null, null, null, null, null],
    triggers: { left: { strength: 20 }, right: null }
  };
  const copy = cloneProfile(original);
  copy.channels[0].curve[0] = 99;
  copy.channels[0].points[0][0] = 99;
  copy.triggers.left.strength = 99;

  assert.equal(original.channels[0].curve[0], 1);
  assert.equal(original.channels[0].points[0][0], 0);
  assert.equal(original.triggers.left.strength, 20);
});

test("commonChannel resolves shoulder, grip and trigger groups", () => {
  const profile = { shoulderGain: 60, gripGain: 70, kick: 30, sensitivity: 100,
    shoulderThreshold: 2, gripThreshold: 5, triggerThreshold: 20 };
  assert.equal(commonChannel(profile, 0).gain, 60);
  assert.equal(commonChannel(profile, 2).gain, 70);
  assert.equal(commonChannel(profile, 5).gain, 30);
});

test("presetNameError rejects empty, long and case-insensitive duplicate names", () => {
  const current = { name: "cinematic" };
  state.presets = [{ name: "Cinematic" }, current];
  assert.match(presetNameError(""), /请输入/);
  assert.match(presetNameError("x".repeat(41)), /40/);
  assert.match(presetNameError("cinematic"), /已存在/);
  state.presets = [current];
  assert.equal(presetNameError("cinematic", current), null);
  state.presets = [];
});

test("savedMixLocked prevents applying presets during active operations", () => {
  const previousTags = state.profileTags;
  state.profileTags = { audio: '"audio"' };
  state.presetsBusy = false;
  state.busy = false;
  state.saving = false;
  state.motorTesting = false;
  state.resetting = false;
  state.mode = "audio";
  state.selectedId = "pad";
  state.activeDevice = { id:"pad" };
  state.profile = { audioResponse: "rhythm" };
  state.session = { engine: "Rust · 六通道节奏", state: "running", running:true, sessionId:"current" };
  assert.equal(savedMixLocked(), false);
  state.presetsBusy = true;
  assert.equal(savedMixLocked(), true);
  state.presetsBusy = false;
  state.profile = { audioResponse: "adaptive" };
  state.session.engine = "Rust · 自适应游戏触觉";
  assert.equal(savedMixLocked(), false);
  state.session.engine = "DualSense 桥接";
  assert.equal(savedMixLocked(), true);
  state.session.engine = "Rust · 四通道节奏";
  state.selectedId = "other";
  assert.equal(savedMixLocked(), true);
  state.selectedId = "pad";
  state.session.sessionId = null;
  assert.equal(savedMixLocked(), true);
  state.selectedId = "";
  state.activeDevice = state.session = null;
  state.profile = null;
  state.profileTags = previousTags;
});

test("savedMixLocked requires a loaded profile and audio revision tag", () => {
  const previous = {
    profile: state.profile,
    profileTags: state.profileTags,
    session: state.session,
    selectedId: state.selectedId,
    activeDevice: state.activeDevice,
    presetsBusy: state.presetsBusy,
    busy: state.busy,
    saving: state.saving,
    motorTesting: state.motorTesting,
    resetting: state.resetting,
    serviceDisconnected: state.serviceDisconnected,
    mode: state.mode
  };
  try {
    Object.assign(state, {
      profile: null,
      profileTags: { audio: '"audio"' },
      session: null,
      selectedId: "",
      activeDevice: null,
      presetsBusy: false,
      busy: false,
      saving: false,
      motorTesting: false,
      resetting: false,
      serviceDisconnected: false,
      mode: "audio"
    });
    assert.equal(savedMixLocked(), true);
    state.profile = { audioResponse: "rhythm" };
    state.profileTags = {};
    assert.equal(savedMixLocked(), true);
    state.profileTags = { audio: '"audio"' };
    assert.equal(savedMixLocked(), false);
  } finally {
    Object.assign(state, previous);
  }
});

test("preset mutations stay disabled until a revision tag is loaded", () => {
  const nodes = new Map();
  globalThis.document = { getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, { classList: { toggle() {} } });
    return nodes.get(id);
  }};
  try {
    state.demo = false;
    state.profile = {};
    state.loading = false;
    state.saving = false;
    state.presetsBusy = false;
    state.session = null;
    state.presetTag = null;
    renderSaveState();
    assert.equal(nodes.get("addPreset").disabled, true);
    assert.equal(nodes.get("importPresets").disabled, true);
    assert.equal(nodes.get("exportPresets").disabled, false);
    state.presetTag = '"revision"';
    renderSaveState();
    assert.equal(nodes.get("addPreset").disabled, false);
    assert.equal(nodes.get("importPresets").disabled, false);
  } finally {
    delete globalThis.document;
    state.profile = null;
    state.presetTag = null;
  }
});
