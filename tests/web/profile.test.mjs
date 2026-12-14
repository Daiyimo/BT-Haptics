// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import test from "node:test";
import assert from "node:assert/strict";
import { cloneProfile, commonChannel } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { presetNameError, savedMixLocked } from "../../src/BT-Haptics.Web/wwwroot/presets.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";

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
  state.presetsBusy = false;
  state.busy = false;
  state.saving = false;
  state.motorTesting = false;
  state.resetting = false;
  state.mode = "audio";
  state.profile = { audioResponse: "continuous" };
  state.session = { engine: "Rust · 六通道节奏", state: "running" };
  assert.equal(savedMixLocked(), false);
  state.presetsBusy = true;
  assert.equal(savedMixLocked(), true);
  state.presetsBusy = false;
  state.session = null;
  state.profile = { audioResponse: "adaptive" };
  state.session = { engine: "Rust · 自适应游戏触觉", state: "running" };
  assert.equal(savedMixLocked(), true);
  state.profile = null;
});
