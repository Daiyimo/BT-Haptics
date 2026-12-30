// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import * as M from "../../src/BT-Haptics.Web/wwwroot/gamepad-model.js";
import { sourceModeMotorIssue } from "../../src/BT-Haptics.Web/wwwroot/source-modes.js";

const code = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/gamepad-monitor.js", import.meta.url), "utf8");
const flush = () => new Promise(resolve => setImmediate(resolve));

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

function gamepadHarness() {
  const clock = { value: 1_000 };
  const requests = [];
  const listeners = { document: {}, window: {} };
  const intervals = [];
  const frames = new Map();
  const elements = new Map();
  const motorCalls = [];
  const pads = [];
  let nextFrame = 0;
  const context2d = () => new Proxy({}, { get: () => () => {}, set: () => true });
  const makeNode = (tag, id = "") => ({
    tagName: String(tag).toUpperCase(), id, hidden: false, textContent: "", title: "",
    value: "", checked: false, disabled: false, dataset: {}, style: {}, children: [], options: [],
    className: "", src: "", alt: "", type: "", parentElement: null, lastElementChild: null,
    listeners: {},
    classList: classListOf(),
    append(...nodes) { this.children.push(...nodes); this.lastElementChild = this.children.at(-1) ?? null; },
    prepend(...nodes) { this.children.unshift(...nodes); this.lastElementChild = this.children.at(-1) ?? null; },
    replaceChildren(...nodes) { this.children = nodes; this.lastElementChild = nodes.at(-1) ?? null; },
    add(option) { this.options.push(option); },
    insertAdjacentHTML() {
      this.lastElementChild = makeDiagram();
      this.children.push(this.lastElementChild);
    },
    addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); },
    remove() {},
    click() {
      for (const handler of this.listeners.click || []) handler({ target: this, currentTarget: this });
    },
    removeAttribute() {}, setAttribute() {}, getAttribute() { return ""; },
    toggleAttribute() {}, querySelector() { return makeNode("stub"); }, querySelectorAll() { return []; },
    getContext() { return context2d(); }, cloneNode() { return makeNode(tag); }
  });
  function makeDiagram() {
    const buttons = Array.from({ length: 18 }, (_, i) => {
      const node = makeNode("g");
      node.dataset.testButton = String(i);
      return node;
    });
    const sticks = [0, 1].map(i => {
      const node = makeNode("g");
      node.dataset.stick = String(i);
      return node;
    });
    const image = makeNode("image");
    const use = makeNode("use");
    const extra = makeNode("g");
    const svg = makeNode("svg");
    svg.querySelectorAll = selector => selector.includes("[data-stick]") ? sticks
      : selector.includes("[data-test-button]") ? buttons : [];
    svg.querySelector = selector => selector === "image" ? image : selector === "use" ? use
      : selector === ".test-native-extra" ? extra : makeNode("stub");
    svg.buttons = buttons;
    return svg;
  }
  const el = id => {
    if (!elements.has(id)) {
      const node = makeNode(id === "testLeftStick" || id === "testRightStick" ? "canvas" : "div", id);
      if (id === "testRawCombo") {
        node.parentElement = makeNode("div");
      }
      if (id === "testExtraButtons") {
        node.children = Array.from({ length: 6 }, () => makeNode("span"));
      }
      elements.set(id, node);
    }
    return elements.get(id);
  };
  el("gamepad-test").hidden = false;
  const mkeyNodes = Array.from({ length: 6 }, (_, i) => {
    const node = makeNode("g");
    node.dataset.mkeyOverlay = String(i);
    return node;
  });
  const rumbleButtons = ["left", "right", "both"].map(kind => {
    const node = makeNode("button");
    node.dataset.testRumble = kind;
    return node;
  });
  const nativeButtons = Array.from({ length: 4 }, (_, channel) => {
    const node = makeNode("button");
    node.dataset.nativeMotor = String(channel);
    return node;
  });
  const modeButtons = ["native", "dualsense"].map(name => {
    const node = makeNode("button");
    node.dataset.testMode = name;
    return node;
  });
  const document = {
    hidden: false,
    documentElement: { classList: classListOf() },
    getElementById: el,
    createElement: tag => makeNode(tag),
    createTextNode: text => ({ textContent: text }),
    querySelectorAll: selector => selector === "[data-mkey-overlay]" ? mkeyNodes
      : selector === "[data-test-rumble]" ? rumbleButtons
      : selector === "[data-native-motor]" ? nativeButtons
      : selector === "[data-test-mode]" ? modeButtons : [],
    querySelector: selector => selector === '[data-test-mode="dualsense"]'
      ? modeButtons.find(button => button.dataset.testMode === "dualsense") : null,
    addEventListener(type, handler) { (listeners.document[type] ||= []).push(handler); },
    dispatchEvent() {}
  };
  const window = {
    addEventListener(type, handler) { (listeners.window[type] ||= []).push(handler); }
  };
  document.documentElement.classList.add("bridge-native");
  const state = { devices: [], selectedId: "", profile: null, savedSourceModes: {} };
  const sandbox = {
    state, document, window, M, Option: class Option {
      constructor(text, value) { this.textContent = text; this.value = value; }
    },
    navigator: { getGamepads: () => pads },
    performance: { now: () => clock.value },
    AbortController: globalThis.AbortController,
    activeSession: () => false,
    selectedDevice: () => null,
    selectDevice: async () => {},
    runMotorTest: async (...args) => { motorCalls.push(args); },
    sourceModeMotorIssue,
    request(path, options) {
      return new Promise((resolve, reject) => requests.push({ path, options, resolve, reject }));
    },
    setInterval(handler) { intervals.push(handler); return intervals.length; },
    requestAnimationFrame(handler) {
      const id = ++nextFrame;
      frames.set(id, handler);
      return id;
    },
    cancelAnimationFrame(id) { frames.delete(id); },
    setTimeout, clearTimeout
  };
  const source = code.replace(/^import .*;/gm, "").replace(/^export /gm, "");
  runInContext(source + "\nbindGamepadMonitor();", createContext(sandbox), { filename: "gamepad-monitor.js" });
  const dispatch = (type, detail, eventTarget = {}) => {
    for (const handler of listeners.document[type] || []) handler({ detail, target: eventTarget });
  };
  const runFrame = () => {
    const entry = [...frames.entries()].at(-1);
    assert.ok(entry, "an animation frame must be scheduled");
    frames.delete(entry[0]);
    entry[1](clock.value);
  };
  const poll = () => intervals[0]();
  return {
    clock, requests, dispatch, runFrame, poll, el, mkeyNodes, pads, state, motorCalls,
    rumbleButtons, nativeButtons, modeButtons, click: node => node.click(),
    svg: el("testController").children[0]
  };
}

const target = { id: "dev-a", pid: "5174", name: "北通测试", nativeButtons: true, details: "测试", access: "ready" };
const reply = overrides => ({
  deviceId: "dev-a", state: "valid", available: true, message: "映射前物理输入已连接。",
  mask: 0x10, buttons: 0x10, axes: [0, 0, 0, 0], triggers: [0, 0], extraButtons: 1,
  lastValidAgeMs: 0, retryAfterMs: 100, ...overrides
});

test("late physical button replies are aged from the request start and never light the diagram", async () => {
  const { clock, requests, dispatch, runFrame, poll, el, mkeyNodes, svg } = gamepadHarness();
  dispatch("bth:device", target);
  assert.equal(requests.length, 1);
  assert.match(requests[0].path, /^\/api\/test\/buttons\/5174\?deviceId=dev-a$/);

  // The reply arrives 600ms after the request but claims a 10ms old sample.
  clock.value = 1_600;
  requests[0].resolve(reply({ lastValidAgeMs: 10 }));
  await flush();
  dispatch("visibilitychange");
  runFrame();
  assert.equal(el("testMultiKeys").dataset.state, "stale");
  assert.equal(svg.buttons.some(node => node.classList.contains("tested") || node.classList.contains("pressed")), false,
    "an expired reply must not light the physical diagram");
  assert.equal(el("testExtraButtons").children.some(node => node.classList.contains("tested")), false);
  assert.equal(mkeyNodes.some(node => node.classList.contains("tested")), false);

  // A valid reply still honours retryAfterMs instead of polling every 25ms.
  poll();
  assert.equal(requests.length, 1);
  clock.value = 1_650;
  poll();
  assert.equal(requests.length, 1);
  clock.value = 1_701;
  poll();
  assert.equal(requests.length, 2);
});

test("fresh replies light the diagram and replies without age fields keep the legacy anchor", async () => {
  const { clock, requests, dispatch, runFrame, poll, el, mkeyNodes, svg } = gamepadHarness();
  dispatch("bth:device", target);
  clock.value = 1_000;
  requests[0].resolve(reply());
  await flush();
  dispatch("visibilitychange");
  runFrame();
  assert.equal(el("testMultiKeys").dataset.state, "valid");
  assert.equal(svg.buttons[4].classList.contains("tested"), true);
  assert.equal(svg.buttons[4].classList.contains("pressed"), true);
  assert.equal(el("testExtraButtons").children[0].classList.contains("tested"), true);
  assert.equal(mkeyNodes[4].classList.contains("tested"), true);

  poll();
  assert.equal(requests.length, 1);
  clock.value = 1_100;
  poll();
  assert.equal(requests.length, 2);

  // Servers that predate lastValidAgeMs/retryAfterMs still work: the sample is
  // anchored to the response and the default 120ms retry applies.
  clock.value = 1_700;
  requests[1].resolve(reply({ lastValidAgeMs: undefined, retryAfterMs: undefined, mask: 0x20, buttons: 0x20 }));
  await flush();
  dispatch("visibilitychange");
  runFrame();
  assert.equal(svg.buttons[5].classList.contains("tested"), true);
  clock.value = 1_819;
  poll();
  assert.equal(requests.length, 2);
  clock.value = 1_820;
  poll();
  assert.equal(requests.length, 3);
});

test("retryAfterMs is clamped to at least 25ms even when the server reports zero", async () => {
  const { clock, requests, dispatch, poll } = gamepadHarness();
  dispatch("bth:device", target);
  clock.value = 1_000;
  requests[0].resolve(reply({ retryAfterMs: 0 }));
  await flush();
  clock.value = 1_024;
  poll();
  assert.equal(requests.length, 1);
  clock.value = 1_025;
  poll();
  assert.equal(requests.length, 2);
});

const motorTarget = overrides => ({
  ...target, input: true, nativeRhythm: true, direct: true, shoulders: true,
  access: "ready", sessionAttached: false, ...overrides
});

function browserPad(pid = "5174", id = `北通 20bc:${pid}`) {
  const pad = {
    index: 0, id, connected: true, mapping: "standard",
    buttons: Array.from({ length: 18 }, () => ({ pressed: false, value: 0 })),
    axes: [0, 0, 0, 0], effects: []
  };
  pad.vibrationActuator = {
    effects: ["dual-rumble"],
    playEffect: async (...args) => { pad.effects.push(args); return "complete"; }
  };
  return pad;
}

test("native motor tests fail closed for pure forms, persisted pure, and switched targets", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const a = motorTarget({ id: "dev-a", pid: "5174", name: "设备 A" });
  const b = motorTarget({ id: "dev-b", pid: "5175", name: "设备 B" });
  h.state.devices = [a, b];
  h.state.selectedId = "dev-a";
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { "dev-a": "custom", "dev-b": "pure" };
  h.dispatch("bth:device", a);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.nativeButtons[0].disabled, false);
  h.click(h.nativeButtons[0]);
  await flush();
  assert.equal(h.motorCalls.length, 1);

  // An unsaved pure form must stop the real handler, even if a stale button
  // remains enabled after the user toggles the picker.
  h.state.profile = { sourceMode: "pure" };
  paint();
  assert.equal(h.nativeButtons[0].disabled, true);
  assert.match(h.el("testNativeMotorHint").textContent, /纯净模式不发送测试震动/);
  h.nativeButtons[0].disabled = false;
  h.click(h.nativeButtons[0]);
  await flush();
  assert.equal(h.motorCalls.length, 1);

  // A previously saved pure profile also blocks while its unsaved form says custom.
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes["dev-a"] = "pure";
  paint();
  assert.equal(h.nativeButtons[0].disabled, true);
  h.nativeButtons[0].disabled = false;
  h.click(h.nativeButtons[0]);
  await flush();
  assert.equal(h.motorCalls.length, 1);

  // Switching to device B must use B's state (pure), never A's custom state.
  h.state.selectedId = "dev-b";
  h.state.profile = { sourceMode: "custom" };
  h.dispatch("bth:device", b);
  paint();
  assert.equal(h.nativeButtons[0].disabled, true);
  h.nativeButtons[0].disabled = false;
  h.click(h.nativeButtons[0]);
  await flush();
  assert.equal(h.motorCalls.length, 1);

  // Conversely, B's custom mode must not inherit A's pure block.
  h.state.savedSourceModes["dev-b"] = "custom";
  paint();
  assert.equal(h.nativeButtons[0].disabled, false);
  h.click(h.nativeButtons[0]);
  await flush();
  assert.equal(h.motorCalls.length, 2);

  // A stale target whose id no longer matches the selected device fails closed.
  h.state.selectedId = "dev-a";
  paint();
  assert.equal(h.nativeButtons[0].disabled, true);
  assert.match(h.nativeButtons[0].title, /测试目标已切换/);

  // Unknown saved mode is not treated as custom while the target loads.
  h.state.selectedId = "dev-a";
  h.state.profile = { sourceMode: "custom" };
  h.dispatch("bth:device", a);
  h.state.savedSourceModes = {};
  paint();
  assert.equal(h.nativeButtons[0].disabled, true);
  assert.match(h.el("testNativeMotorHint").textContent, /来源模式/);
  h.nativeButtons[0].disabled = false;
  h.click(h.nativeButtons[0]);
  await flush();
  assert.equal(h.motorCalls.length, 2);
});

test("browser rumble fails closed for pure and ambiguous targets while DS compatibility stays independent", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const a = motorTarget({ id: "dev-a", pid: "5174", name: "设备 A" });
  h.state.devices = [a];
  h.state.selectedId = "dev-a";
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { "dev-a": "custom" };
  const pad = browserPad();
  h.pads.push(pad);
  h.dispatch("bth:device", a);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.rumbleButtons[0].disabled, false);
  h.click(h.rumbleButtons[0]);
  await flush();
  await flush();
  assert.equal(pad.effects.length, 1);

  h.state.profile = { sourceMode: "pure" };
  paint();
  assert.equal(h.rumbleButtons[0].disabled, true);
  assert.match(h.el("testRumbleHint").textContent, /纯净模式不发送测试震动/);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 1, "the click handler itself must fail closed");

  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes["dev-a"] = "pure";
  paint();
  assert.equal(h.rumbleButtons[0].disabled, true);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 1);

  h.state.savedSourceModes["dev-a"] = "custom";
  paint();
  assert.equal(h.rumbleButtons[0].disabled, false);
  h.click(h.rumbleButtons[0]);
  await flush();
  await flush();
  assert.equal(pad.effects.length, 2);

  // Same-model devices make the browser target ambiguous; never guess.
  const b = motorTarget({ id: "dev-b", pid: "5174", name: "设备 B" });
  h.state.devices = [a, b];
  h.state.savedSourceModes["dev-b"] = "custom";
  paint();
  assert.equal(h.rumbleButtons[0].disabled, true);
  assert.match(h.el("testRumbleHint").textContent, /无法确认浏览器震动目标/);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 2);

  // Explicit DS compatibility is a separate saved configuration and keeps its flow.
  h.state.profile = { sourceMode: "pure" };
  h.state.savedSourceModes["dev-a"] = "pure";
  h.pads.splice(0, h.pads.length, browserPad("0ce6", "054c:0ce6 DualSense"));
  h.click(h.modeButtons[1]);
  paint();
  assert.match(h.el("testModeHint").textContent, /先在触觉调节页启动 DS 兼容/);
  assert.equal(h.rumbleButtons[0].disabled, false);
  h.click(h.rumbleButtons[0]);
  await flush();
  await flush();
  assert.equal(h.pads[0].effects.length, 1);
});

test("browser rumble never borrows another device's source mode for an unconfirmed target", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const a = motorTarget({ id: "dev-a", pid: "5174", name: "设备 A" });
  h.state.devices = [a];
  h.state.selectedId = "dev-a";
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { "dev-a": "custom" };
  const unknown = browserPad("9999", "未知手柄");
  h.pads.push(unknown);
  h.dispatch("bth:device", a);
  h.dispatch("visibilitychange");
  paint();
  const select = h.el("testDeviceSelect");
  select.value = M.key(unknown);
  for (const handler of select.listeners.change || []) await handler({ target: select });
  paint();
  assert.equal(h.rumbleButtons[0].disabled, true);
  assert.match(h.el("testRumbleHint").textContent, /无法确认浏览器震动目标/);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(unknown.effects.length, 0);
});

test("browser rumble fails closed for Flydigi APEX 5 and unverified candidates", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    input: true, verified: true, candidate: false, nativeRhythm: false, gripContinuous: true,
    shoulders: false, direct: false, channelCount: 2, access: "grip", sessionAttached: false
  };
  h.state.devices = [apex];
  h.state.selectedId = "apex-a";
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { "apex-a": "custom" };
  const pad = browserPad("2501", "Xbox 360 Controller (XInput STANDARD GAMEPAD) Vendor: 045e Product: 02e0");
  h.pads.push(pad);
  h.dispatch("bth:device", apex);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.rumbleButtons[0].disabled, true);
  assert.match(h.el("testRumbleHint").textContent, /无法确认浏览器震动目标|飞智 APEX 5/);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 0, "the browser must never bind an APEX 5 alias");

  const candidate = { ...apex, id: "apex-b", input: false, verified: false, candidate: true };
  h.state.devices = [candidate];
  h.state.selectedId = "apex-b";
  h.state.savedSourceModes = { "apex-b": "custom" };
  h.dispatch("bth:device", candidate);
  paint();
  assert.equal(h.rumbleButtons[0].disabled, true);
  assert.match(h.el("testRumbleHint").textContent, /飞智 APEX 5|尚未完成唯一物理身份验证/);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 0, "a candidate target must not be bound by the browser");
});
