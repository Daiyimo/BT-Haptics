// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { bindSourceModeControls, changeAdapterInput } from "../../src/BT-Haptics.Web/wwwroot/events.js";
import { applyGripCompatible } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { readProfileFromForm, updateChannelFromForm } from "../../src/BT-Haptics.Web/wwwroot/channels.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";

function makeClassList() {
  return { toggle() {}, add() {}, remove() {}, contains() { return false; } };
}

function makeNode(id = "") {
  return {
    id, tagName: "DIV", value: "", checked: false, disabled: false, hidden: false, inert: false,
    textContent: "", title: "", max: "", min: "", style: {}, dataset: {},
    options: [], selectedOptions: [], children: [], firstChild: { textContent: "" },
    lastElementChild: null, parentElement: null, classList: makeClassList(), listeners: {},
    querySelector() { return makeNode(); },
    querySelectorAll() { return []; },
    closest(selector) {
      return selector === "[data-source-mode]" && this.dataset.sourceMode ? this : makeNode();
    },
    setAttribute() {}, getAttribute() { return ""; }, removeAttribute() {}, toggleAttribute() {},
    addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); },
    dispatchEvent(event) {
      for (const handler of this.listeners[event.type] || []) handler(event);
      return true;
    },
    contains(child) { return this.children.includes(child); },
    replaceChildren() {}, add() {}, append() {}, prepend() {}, click() {
      this.dispatchEvent({ type: "click", target: this });
    }
  };
}

function formHarness(profile) {
  const nodes = new Map();
  const node = id => {
    if (!nodes.has(id)) nodes.set(id, makeNode(id));
    return nodes.get(id);
  };
  const picker = node("sourceModePicker");
  for (const mode of ["deep", "full", "pure"]) {
    const button = makeNode();
    button.dataset.sourceMode = mode;
    picker.children.push(button);
  }
  node("triggerSides").children = [makeNode(), makeNode()];
  const dualSense = makeNode();
  const document = {
    documentElement: { classList: makeClassList() },
    getElementById: node,
    querySelector(selector) {
      return selector === '.segmented button[data-mode="dualsense"]' ? dualSense : null;
    },
    querySelectorAll(selector) {
      if (selector === "#sourceModePicker [data-source-mode]") return picker.children;
      return [];
    }
  };
  const values = {
    audioResponse: "rhythm", blendRatio: "50", adaptiveGripCurve: "linear",
    gripSource: "audio", gripGain: "77", gripSensitivity: "55", gripThreshold: "9",
    shoulderGain: "33", shoulderSensitivity: "66", shoulderThreshold: "11",
    triggerKick: "17", triggerSensitivity: "88", triggerThreshold: "21",
    triggerBase: "4", triggerStart: "2", triggerFrequency: "22",
    channelSelect: "2", channelGain: "61", channelSensitivity: "72", channelThreshold: "83",
    voiceFilter: "balanced", dialogueStrength: "60"
  };
  for (const [id, value] of Object.entries(values)) node(id).value = value;
  const checks = {
    gripEnabled: true, triggerPress: false, shoulderEnabled: false, triggerEnabled: false,
    focusEffects: true, impactProtection: true, bgmSuppression: true, blendEnabled: false,
    "mix-dynamic": false, adaptiveResistance: false, channelOverride: true, rackEnabled: false
  };
  for (const [id, checked] of Object.entries(checks)) node(id).checked = checked;

  const devices = [
    {
      id: "dev-a", pid: "5173", name: "设备 A", settingsKey: "5173",
      input: true, access: "ready", direct: true, shoulders: true, forceTriggers: true,
      nativeRhythm: true, linear: false, details: "测试 · S6", sessionAttached: false,
      dsBridge: {
        version: 1, policy: "S6", eligible: true, reason: null,
        shoulders: true, triggerKind: "force"
      }
    },
    {
      id: "dev-b", pid: "5174", name: "设备 B", settingsKey: "5174",
      input: true, access: "ready", direct: true, shoulders: true, forceTriggers: true,
      nativeRhythm: true, linear: false, details: "测试 · S6", sessionAttached: false,
      dsBridge: {
        version: 1, policy: "S6", eligible: true, reason: null,
        shoulders: true, triggerKind: "force"
      }
    }
  ];
  Object.assign(state, {
    devices, selectedId: "dev-a", demo: false, loading: false, saving: false, resetting: false,
    busy: false, motorTesting: false, mode: "audio", session: null, activeDevice: null,
    profile: structuredClone(profile), profileTags: { audio: '"tag-a"' },
    savedSourceModes: { "dev-a": "custom", "dev-b": "custom" },
    dirty: new Set(["audio"]), sourceModeUndo: null, keepSourceModeUndo: false,
    presets: [], presetTag: null, serviceDisconnected: false, drivers: null, dualSense: null,
    editRevision: 0, loadRevision: 0, channelIndex: 2, audioProcessId: "", suggestGame: false
  });
  const confirms = [];
  const previousDocument = globalThis.document;
  const previousConfirm = globalThis.confirm;
  globalThis.document = document;
  globalThis.confirm = message => { confirms.push(message); return true; };
  bindSourceModeControls();
  return { node, picker, confirms };
}

const profile = {
  audioResponse: "rhythm", sourceMode: "custom", voiceFilter: "balanced",
  impactProtection: true, shoulder: false, shoulderGain: 33, shoulderSensitivity: 66,
  shoulderThreshold: 11, grip: true, audioGrip: true, mixGrip: false, gripGain: 77,
  gripSensitivity: 55, gripThreshold: 9, trigger: false, triggerPress: false,
  kick: 17, triggerSensitivity: 88, triggerThreshold: 21, base: 4,
  start: 2, frequency: 22, sensitivity: 100,
  channels: [
    null, null,
    {
      gain: 61, sensitivity: 72, threshold: 83, curve: [5, 18, 52, 92, 55, 10, 0],
      points: null, travel: 9, followTriggerResponse: false
    },
    null, null, null
  ],
  effects: { impact: 100, tail: 100, recoil: 100, damping: 100, separation: 100, dynamicFrequency: false }
};

test("source mode picker reads unsaved gains and nested values, and undo restores them", () => {
  const harness = formHarness(profile);
  try {
    // Edits still only in the live form (sliders and trigger inputs), plus a
    // nested channel override updated by the real channel input path.
    harness.node("gripGain").value = "88";
    harness.node("triggerSensitivity").value = "91";
    harness.node("triggerThreshold").value = "23";
    harness.node("triggerBase").value = "6";
    harness.node("triggerKick").value = "19";
    harness.node("channelGain").value = "95";
    updateChannelFromForm();
    state.profile.triggers = {
      left: { strength: 15, base: 8, start: 2, frequency: 20, travel: 9, followShared: false }
    };
    assert.equal(readProfileFromForm().base, 6);
    const deepButton = harness.picker.children.find(button => button.dataset.sourceMode === "deep");
    harness.picker.dispatchEvent({ type: "click", target: deepButton });
    assert.equal(state.profile.sourceMode, "deep");
    assert.equal(state.profile.gripGain, 88);
    assert.equal(state.profile.triggerSensitivity, 91);
    assert.equal(state.profile.triggerThreshold, 23);
    assert.equal(state.profile.base, 6);
    assert.equal(state.profile.kick, 19);
    assert.equal(state.profile.channels[2].gain, 95);
    assert.equal(state.profile.triggers.left.strength, 15);
    assert.equal(state.dirty.has("audio"), true);
    assert.equal(state.sourceModeUndo.deviceId, "dev-a");
    assert.match(harness.confirms.at(-1), /保存后生效/);

    // Undo through the real button event, not a direct helper call.
    harness.node("undoSourceMode").click();
    assert.equal(state.profile.sourceMode, "custom");
    assert.equal(state.profile.gripGain, 88);
    assert.equal(state.profile.triggerSensitivity, 91);
    assert.equal(state.profile.triggerThreshold, 23);
    assert.equal(state.profile.base, 6);
    assert.equal(state.profile.kick, 19);
    assert.equal(state.profile.channels[2].gain, 95);
    assert.equal(state.profile.triggers.left.strength, 15);
    assert.equal(state.dirty.has("audio"), true);
    assert.equal(state.sourceModeUndo, null);
  } finally {
    delete globalThis.document;
    delete globalThis.confirm;
  }
});

test("source mode undo is bound to its device and never overwrites another device", () => {
  const harness = formHarness(profile);
  try {
    harness.node("gripGain").value = "84";
    const deepButton = harness.picker.children.find(button => button.dataset.sourceMode === "deep");
    harness.picker.dispatchEvent({ type: "click", target: deepButton });
    assert.equal(state.profile.sourceMode, "deep");
    const snapshot = state.sourceModeUndo;
    assert.equal(snapshot.deviceId, "dev-a");

    // Simulate the real device switch: workspace loads another device's
    // profile and replaces the form. The old undo must not apply to it.
    state.selectedId = "dev-b";
    state.profile = structuredClone({ ...profile, gripGain: 44, channels: [null, null, { ...profile.channels[2], gain: 40 }, null, null, null] });
    state.sourceModeUndo = snapshot;
    harness.node("undoSourceMode").click();
    assert.equal(state.profile.sourceMode, "custom");
    assert.equal(state.profile.gripGain, 44);
    assert.equal(state.profile.channels[2].gain, 40);
    assert.equal(state.sourceModeUndo, null);
  } finally {
    delete globalThis.document;
    delete globalThis.confirm;
  }
});

test("leaving continuous never reads stale disabled dialogue or BGM controls", () => {
  const harness = formHarness({
    ...profile, audioResponse: "continuous", shoulder: false, trigger: false,
    dialogueStrength: 60, dialogue: true, bgm: true, gripBgm: true, shoulderBgm: true,
    previousChannels: { shoulder: true, grip: true, audioGrip: true, trigger: true, triggerPress: true }
  });
  try {
    harness.node("audioResponse").value = "rhythm";
    harness.node("dialogueStrength").value = "60";
    harness.node("bgmSuppression").checked = true;
    const next = readProfileFromForm();
    assert.equal(next.audioResponse, "rhythm");
    assert.equal(next.dialogueStrength, 0);
    assert.equal(next.dialogue, false);
    assert.equal(next.bgm, false);
    assert.equal(next.gripBgm, false);
    assert.equal(next.shoulderBgm, false);
    assert.equal(next.previousChannels, null);
  } finally {
    delete globalThis.document;
    delete globalThis.confirm;
  }
});

test("grip compatibility refuses pure before confirmation or any request", async () => {
  const harness = formHarness(profile);
  const originalFetch = globalThis.fetch;
  let requests = 0;
  globalThis.fetch = async () => { requests++; throw new Error("must not request"); };
  try {
    state.profile = { ...profile, sourceMode: "pure" };
    state.savedSourceModes["dev-a"] = "custom";
    await applyGripCompatible();
    assert.equal(requests, 0);
    assert.equal(harness.confirms.length, 0);

    // The saved profile is still pure while the unsaved form says custom.
    state.profile = { ...profile, sourceMode: "custom" };
    state.savedSourceModes["dev-a"] = "pure";
    await applyGripCompatible();
    assert.equal(requests, 0);
    assert.equal(harness.confirms.length, 0);
  } finally {
    globalThis.fetch = originalFetch;
    delete globalThis.document;
    delete globalThis.confirm;
  }
});

test("adapter checkbox requires an explicit custom switch and refuses a running change", () => {
  const harness = formHarness({ ...profile, sourceMode: "deep", adapterInput: false });
  const saved = {
    profile: state.profile, session: state.session, devices: state.devices,
    selectedId: state.selectedId, dirty: state.dirty, mode: state.mode
  };
  try {
    const node = harness.node("adapterInput");
    node.checked = true;
    assert.equal(changeAdapterInput(), true);
    assert.equal(state.profile.sourceMode, "custom");
    assert.equal(state.profile.adapterInput, true);
    assert.match(harness.confirms.at(-1), /改为「自定义来源」/);

    // Cancelling the explicit switch restores the checkbox and keeps the mode.
    state.profile = { ...profile, sourceMode: "deep", adapterInput: false };
    node.checked = true;
    const previous = harness.confirms.length;
    globalThis.confirm = message => { harness.confirms.push(message); return false; };
    assert.equal(changeAdapterInput(), false);
    assert.equal(harness.confirms.length, previous + 1);
    assert.equal(state.profile.sourceMode, "deep");
    assert.equal(node.checked, false);

    // A running explicit-mode session never retargets its audio source.
    globalThis.confirm = message => { harness.confirms.push(message); return true; };
    state.session = { state: "running", sessionId: "s", workerActive: true };
    node.checked = true;
    const confirms = harness.confirms.length;
    assert.equal(changeAdapterInput(), false);
    assert.equal(harness.confirms.length, confirms);
    assert.equal(state.profile.sourceMode, "deep");
    assert.equal(node.checked, false);

    // Custom keeps the legacy live adapter toggle.
    state.session = null;
    state.profile = { ...profile, sourceMode: "custom", adapterInput: false };
    node.checked = true;
    assert.equal(changeAdapterInput(), true);
    assert.equal(state.profile.sourceMode, "custom");
    assert.equal(state.profile.adapterInput, true);
  } finally {
    Object.assign(state, saved);
    delete globalThis.document;
    delete globalThis.confirm;
  }
});
