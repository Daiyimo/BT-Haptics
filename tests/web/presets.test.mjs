// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { presetApplyIssue, renderPresets } from "../../src/BT-Haptics.Web/wwwroot/presets.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { savedMixLocked } from "../../src/BT-Haptics.Web/wwwroot/ui.js";
import { s6, deviceFor } from "./hardware-capabilities-fixtures.mjs";

function fakeElement(tag) {
  const listeners = {};
  return {
    tag,
    textContent: "",
    hidden: false,
    disabled: false,
    value: "",
    title: "",
    className: "",
    dataset: {},
    children: [],
    options: [],
    classList: { toggle() {}, add() {}, remove() {} },
    replaceChildren() {
      this.children = [];
      this.options = [];
    },
    append(...nodes) {
      this.children.push(...nodes);
    },
    add(option) {
      this.options.push(option);
    },
    querySelectorAll() {
      return [];
    },
    addEventListener(type, listener) {
      listeners[type] = listener;
    },
    click() {
      listeners.click?.();
    }
  };
}

test("preset apply is disabled and guarded until profile and audio ETag are loaded", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const keys = [
    "devices", "selectedId", "demo", "loading", "saving", "resetting", "busy",
    "motorTesting", "presetsBusy", "serviceDisconnected", "mode", "dirty",
    "profile", "profileTags", "presets", "presetTag", "session", "activeDevice"
  ];
  const previous = Object.fromEntries(keys.map((key) => [key, state[key]]));
  const previousDocument = globalThis.document;
  const previousOption = globalThis.Option;
  const elements = new Map();
  globalThis.document = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, fakeElement(id));
      return elements.get(id);
    },
    createElement: fakeElement
  };
  globalThis.Option = class Option {
    constructor(text, value) {
      this.textContent = text;
      this.value = value;
    }
  };
  try {
    Object.assign(state, {
      devices: [{ ...deviceFor(s6()), id: "pad", name: "Pad" }],
      selectedId: "pad",
      demo: false,
      loading: false,
      saving: false,
      resetting: false,
      busy: false,
      motorTesting: false,
      presetsBusy: false,
      serviceDisconnected: false,
      mode: "audio",
      dirty: new Set(),
      profile: null,
      profileTags: {},
      presets: [{ name: "Rhythm", settings: { audioResponse: "rhythm", kick: 20 } }],
      presetTag: '"presets"',
      session: { state: "running", running: true, sessionId: "current", engine: "Rust · 六通道节奏" },
      activeDevice: { id: "pad" }
    });
    renderPresets();
    let apply = elements.get("presetList").children[0].children[1];
    assert.equal(apply.disabled, true);
    assert.doesNotThrow(() => apply.click());
    assert.equal(state.profile, null);
    assert.equal(state.dirty.size, 0);
    assert.match(elements.get("toast").textContent, /配置尚未加载/);

    state.profile = { audioResponse: "rhythm", kick: 1 };
    state.session = null;
    renderPresets();
    apply = elements.get("presetList").children[0].children[1];
    assert.equal(apply.disabled, true);
    apply.click();
    assert.equal(state.profile.kick, 1);
    assert.equal(state.dirty.size, 0);
    assert.match(elements.get("toast").textContent, /配置版本尚未加载/);
    assert.match(presetApplyIssue(state.presets[0]), /配置版本尚未加载/);

    state.profileTags = { audio: '"audio"' };
    assert.equal(presetApplyIssue(state.presets[0]), "");
    assert.equal(savedMixLocked(), false);

    state.presets = [{ name: "Broken", settings: null }];
    renderPresets();
    apply = elements.get("presetList").children[0].children[1];
    assert.equal(apply.disabled, true);
    assert.doesNotThrow(() => apply.click());
    assert.equal(state.profile.kick, 1);
    assert.match(elements.get("toast").textContent, /预设数据不完整/);
  } finally {
    Object.assign(state, previous);
    if (previousDocument === undefined) delete globalThis.document;
    else globalThis.document = previousDocument;
    if (previousOption === undefined) delete globalThis.Option;
    else globalThis.Option = previousOption;
    t.mock.timers.reset();
  }
});

test("a legacy audio preset cannot silently leave pure and an explicit switch needs confirmation", (t) => {
  const keys = [
    "devices", "selectedId", "demo", "loading", "saving", "resetting", "busy",
    "motorTesting", "presetsBusy", "serviceDisconnected", "mode", "dirty",
    "profile", "profileTags", "presets", "presetTag", "session", "activeDevice",
    "savedSourceModes", "sourceModeUndo", "keepSourceModeUndo", "editRevision", "loadRevision"
  ];
  const previous = Object.fromEntries(keys.map((key) => [key, state[key]]));
  const previousDocument = globalThis.document;
  const previousOption = globalThis.Option;
  const previousConfirm = globalThis.confirm;
  const elements = new Map();
  globalThis.document = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, fakeElement(id));
      return elements.get(id);
    },
    createElement: fakeElement
  };
  globalThis.Option = class Option {
    constructor(text, value) {
      this.textContent = text;
      this.value = value;
    }
  };
  const confirms = [];
  globalThis.confirm = message => { confirms.push(message); return false; };
  try {
    Object.assign(state, {
      devices: [{ ...deviceFor(s6()), id: "pad", name: "Pad" }],
      selectedId: "pad", demo: false, loading: false, saving: false, resetting: false,
      busy: false, motorTesting: false, presetsBusy: false, serviceDisconnected: false,
      mode: "audio", dirty: new Set(), profile: { audioResponse: "rhythm", sourceMode: "pure" },
      profileTags: { audio: '"audio"' }, presets: [], presetTag: '"presets"', session: null,
      activeDevice: null, savedSourceModes: { pad: "pure" }, sourceModeUndo: null,
      keepSourceModeUndo: false, editRevision: 0, loadRevision: 0
    });

    state.presets = [{ name: "Legacy", settings: { audioResponse: "rhythm", kick: 20 } }];
    renderPresets();
    elements.get("presetList").children[0].children[1].click();
    assert.equal(state.profile.sourceMode, "pure");
    assert.equal(state.dirty.size, 0);
    assert.match(elements.get("toast").textContent, /当前是纯净模式/);
    assert.equal(confirms.length, 0);

    state.presets = [{
      name: "Explicit deep",
      settings: { audioResponse: "rhythm", sourceMode: "deep", grip: true, audioGrip: true }
    }];
    renderPresets();
    elements.get("presetList").children[0].children[1].click();
    assert.equal(state.profile.sourceMode, "pure");
    assert.equal(state.dirty.size, 0);
    assert.equal(confirms.length, 1);
    assert.match(confirms[0], /来源模式将从「纯净」切换为「深感」/);
  } finally {
    Object.assign(state, previous);
    if (previousDocument === undefined) delete globalThis.document;
    else globalThis.document = previousDocument;
    if (previousOption === undefined) delete globalThis.Option;
    else globalThis.Option = previousOption;
    if (previousConfirm === undefined) delete globalThis.confirm;
    else globalThis.confirm = previousConfirm;
  }
});
