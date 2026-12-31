// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { setApiToken } from "../../src/BT-Haptics.Web/wwwroot/api.js";
import { toggleSession, runMotorTest } from "../../src/BT-Haptics.Web/wwwroot/events.js";
import {
  resetProfile, saveProfile, applyLiveMix, applyGripCompatible
} from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import {
  presetApplyIssue, savePresetList, addPreset, importPresets
} from "../../src/BT-Haptics.Web/wwwroot/presets.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";

function classListOf() {
  const classes = new Set();
  return {
    toggle(name, force) {
      const on = force === undefined ? !classes.has(name) : !!force;
      if (on) classes.add(name); else classes.delete(name);
      return on;
    },
    add(name) { classes.add(name); },
    remove(name) { classes.delete(name); },
    contains(name) { return classes.has(name); }
  };
}

function makeNode(id = "") {
  const node = {
    id, tagName: "DIV", value: "", checked: false, disabled: false, hidden: false, inert: false,
    textContent: "", title: "", max: "", min: "", style: {}, dataset: {},
    options: [], selectedOptions: [], children: [], firstChild: { textContent: "" },
    lastElementChild: null, parentElement: null, classList: classListOf(), listeners: {},
    setAttribute() {}, getAttribute() { return ""; }, removeAttribute() {}, toggleAttribute() {},
    addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); },
    dispatchEvent(event) {
      for (const handler of this.listeners[event.type] || []) handler(event);
      return true;
    },
    querySelector() { return makeNode(); },
    querySelectorAll() { return []; },
    getContext() { return new Proxy({}, { get: () => () => {}, set: () => true }); },
    replaceChildren() {}, add() {}, append() {}, prepend() {},
    click() { this.dispatchEvent({ type: "click", target: this }); }
  };
  return node;
}

function setup() {
  const nodes = new Map();
  const node = id => {
    if (!nodes.has(id)) nodes.set(id, makeNode(id));
    return nodes.get(id);
  };
  const document = {
    documentElement: { classList: classListOf() },
    getElementById: node,
    querySelector() { return makeNode(); },
    querySelectorAll() { return []; },
    addEventListener() {},
    dispatchEvent() {}
  };
  const previousDocument = globalThis.document;
  const previousFetch = globalThis.fetch;
  const previousConfirm = globalThis.confirm;
  const previousCustomEvent = globalThis.CustomEvent;
  const calls = [];
  globalThis.document = document;
  globalThis.confirm = () => true;
  if (!globalThis.CustomEvent) {
    globalThis.CustomEvent = class CustomEvent {
      constructor(type, init = {}) { this.type = type; this.detail = init.detail; }
    };
  }
  globalThis.fetch = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method || "GET", body: init.body });
    const status = {
      session: { state: "stopped" }, activeDevice: null, inputRates: [], drivers: {},
      keepAwake: {}, version: "test", port: 18821, profileDirectory: "", logDirectory: "",
      configurationWarning: ""
    };
    const payload = JSON.stringify(url === "/api/status" ? status : {});
    return {
      ok: true, status: 200,
      headers: { get: name => name.toLowerCase() === "content-type" ? "application/json" : null },
      json: async () => JSON.parse(payload)
    };
  };
  setApiToken("phase2-test-token");
  Object.assign(state, {
    devices: [], selectedId: "dev-a", selectedSnapshot: { id: "dev-a", name: "断线手柄", pid: "5174" },
    selectedByUser: false, demo: false, loading: false, saving: false, resetting: false,
    presetsBusy: false, motorTesting: false, busy: false, mode: "audio",
    profile: { audioResponse: "rhythm", sourceMode: "custom", kick: 16, channels: [] },
    profileTags: { audio: '"audio"' }, savedSourceModes: { "dev-a": "custom" },
    presets: [{ name: "P", settings: { audioResponse: "rhythm" } }], presetTag: '"presets"',
    dualSense: null, dirty: new Set(), session: null, activeDevice: null, serviceDisconnected: false,
    audioProcessId: "", audioProcessesLoading: false, drivers: null, editRevision: 0, loadRevision: 0
  });
  node("resetProfile").disabled = false;
  node("saveProfile").disabled = false;
  node("triggerSides").children = [makeNode(), makeNode()];
  return {
    calls, node,
    restore() {
      globalThis.document = previousDocument;
      globalThis.fetch = previousFetch;
      globalThis.confirm = previousConfirm;
      globalThis.CustomEvent = previousCustomEvent;
      setApiToken("");
      state.dirty.clear();
      state.selectedSnapshot = null;
    }
  };
}

test("a disconnected snapshot can still stop its real session but cannot start or motor-test", async () => {
  const h = setup();
  try {
    state.session = { state: "running", sessionId: "session-1", engine: "Rust · XInput" };
    state.activeDevice = null;
    await toggleSession();
    assert.equal(h.calls[0].url, "/api/session/stop");
    assert.equal(h.calls[0].method, "POST");
    assert.deepEqual(JSON.parse(h.calls[0].body), { sessionId: "session-1" });
    assert.ok(h.calls.some(call => call.url === "/api/status" && call.method === "GET"));
    assert.equal(state.session.state, "stopped");

    h.calls.length = 0;
    state.session = null;
    await toggleSession();
    assert.equal(h.calls.length, 0, "a missing physical target must not start a session");

    const snapshotTarget = { id: "dev-a", pid: "5174", name: "断线手柄" };
    await assert.rejects(runMotorTest(snapshotTarget, 2), /设备已断开/);
    assert.equal(h.calls.length, 0);

    state.selectedSnapshot = null;
    state.devices = [{ ...snapshotTarget, candidate: true, access: "candidate", input: true }];
    await assert.rejects(runMotorTest(state.devices[0], 2), /候选或未绑定观察设备/);
    state.devices = [{ ...snapshotTarget, brand: "flydigi", provider: "flydigi", input: true }];
    await assert.rejects(runMotorTest(state.devices[0], 2), /候选或未绑定观察设备/);
    state.devices = [{ ...snapshotTarget, access: "readonly", input: true }];
    await assert.rejects(runMotorTest(state.devices[0], 2), /候选或未绑定观察设备/);
    assert.equal(h.calls.length, 0, "guarded handlers must fail before any physical request");
  } finally {
    h.restore();
  }
});

test("daily stop sends only the observed session ID and does not retry a stale stop against its replacement", async () => {
  const h = setup();
  try {
    const old = "11111111-1111-4111-8111-111111111111";
    const replacement = "22222222-2222-4222-8222-222222222222";
    const daily = id => ({ state: "running", running: true, workerActive: true,
      sessionId: id, receiverProcess: true, receiverRemainingSeconds: 899, engine: "Flydigi direct grip" });
    const originalMock = globalThis.fetch;
    state.session = daily(old);
    const stoppedIds = [];
    globalThis.fetch = async (url, init = {}) => {
      if (url !== "/api/session/stop") return originalMock(url, init);
      assert.equal(init.method, "POST");
      const { sessionId } = JSON.parse(init.body);
      stoppedIds.push(sessionId);
      if (sessionId === old) {
        // The host has already replaced the observed session; concurrent
        // polling may learn the replacement before the stale response arrives.
        state.session = daily(replacement);
        return { ok: false, status: 409,
          headers: { get: () => "application/json" },
          json: async () => ({ error: "会话已切换，请刷新后重试。" }) };
      }
      assert.equal(sessionId, replacement);
      return originalMock(url, init);
    };
    await toggleSession();
    assert.deepEqual(stoppedIds, [old], "a stale STOP is not authorization to stop the replacement");
    assert.equal(state.session.sessionId, replacement);
    assert.equal(state.session.state, "running");
    // Only a second explicit gesture may stop the newly observed session.
    await toggleSession();
    assert.deepEqual(stoppedIds, [old, replacement]);
    assert.equal(state.session.state, "stopped");
  } finally {
    h.restore();
  }
});

test("profile and preset handlers fail closed while only a disconnected draft exists", async () => {
  const h = setup();
  try {
    await resetProfile();
    assert.equal(await saveProfile(), false);
    await applyLiveMix({ audioResponse: "rhythm" }, "P");
    await applyGripCompatible();
    assert.match(presetApplyIssue(state.presets[0]), /设备已断开/);
    await savePresetList([]);
    await addPreset();
    await importPresets({ size: 1, text: async () => "[]" });
    assert.equal(h.calls.length, 0, "save/reset/live/preset paths must not write without a target");
    assert.equal(state.dirty.size, 0);
    assert.equal(state.saving, false);
    assert.equal(state.resetting, false);
  } finally {
    h.restore();
  }
});
