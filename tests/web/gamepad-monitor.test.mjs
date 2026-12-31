// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import { audioRoute, capabilityControls, mappedInput } from "../../src/BT-Haptics.Web/wwwroot/hardware-capabilities.js";
import { s6 as s6Capabilities, apexMapped, deviceFor } from "./hardware-capabilities-fixtures.mjs";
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

function gamepadHarness({ localApex5Art = false } = {}) {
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
    attrs: {},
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
    removeAttribute(name) { delete this.attrs[name]; },
    setAttribute(name, value) { this.attrs[name] = String(value); },
    getAttribute(name) { return this.attrs[name] ?? ""; },
    toggleAttribute(name, force) {
      const on = force === undefined ? !(name in this.attrs) : !!force;
      if (on) this.attrs[name] = ""; else delete this.attrs[name];
      return on;
    },
    querySelector() { return makeNode("stub"); }, querySelectorAll() { return []; },
    getContext() { return context2d(); }, cloneNode() { return makeNode(tag); }
  });
  function makeDiagram() {
    const shapeNode = (tag, props) => {
      const node = makeNode(tag);
      for (const [key, value] of Object.entries(props)) node[key] = { baseVal: { value } };
      const setAttribute = node.setAttribute;
      node.setAttribute = function(name, value) {
        setAttribute.call(this, name, value);
        if (name in props) {
          const number = Number(value);
          if (Number.isFinite(number)) this[name] = { baseVal: { value: number } };
        }
      };
      return node;
    };
    const textNode = text => {
      const node = makeNode("text");
      node.textContent = text;
      return node;
    };
    const buttons = Array.from({ length: 18 }, (_, i) => {
      const node = makeNode("g");
      node.dataset.testButton = String(i);
      if (i === 10 || i === 11) {
        const outer = shapeNode("circle", { cx: 0, cy: 0, r: 38 });
        const knob = shapeNode("circle", { cx: 0, cy: 0, r: 25 });
        knob.classList.add("test-stick-knob");
        knob.dataset.stick = i === 10 ? "0" : "1";
        node.children = [outer, knob];
        node.firstElementChild = outer;
        node.lastElementChild = knob;
      } else if ([4, 5, 6, 7, 8, 9, 16, 17].includes(i)) {
        const rect = shapeNode("rect", { x: 0, y: 0, width: 20, height: 20 });
        const text = textNode("");
        node.children = [rect, text];
        node.firstElementChild = rect;
        node.lastElementChild = text;
      } else {
        const circle = shapeNode("circle", { cx: 0, cy: 0, r: 19 });
        const text = textNode("");
        node.children = [circle, text];
        node.firstElementChild = circle;
        node.lastElementChild = text;
      }
      node.querySelector = selector => selector === "text" ? node.children.find(child => child.tagName === "TEXT") : null;
      return node;
    });
    const overlayButtons = [0, 1, 2, 3, 8, 9, 10, 11, 12, 13, 14, 15, 16].map(i => buttons[i]);
    const shoulderButtons = [4, 5, 6, 7].map(i => buttons[i]);
    const sticks = [0, 1].map(i => {
      const node = makeNode("g");
      node.dataset.stick = String(i);
      return node;
    });
    const image = makeNode("image");
    const use = makeNode("use");
    const extra = makeNode("g");
    const overlay = makeNode("g");
    const shoulders = makeNode("g");
    const svg = makeNode("svg");
    svg.querySelectorAll = selector => selector.includes("[data-stick]") ? sticks
      : selector.includes(".test-native-overlay") ? overlayButtons
      : selector.includes(".test-native-shoulders") ? shoulderButtons
      : selector.includes("[data-test-button]") ? buttons : [];
    svg.querySelector = selector => selector === "image" ? svg.image : selector === "use" ? use
      : selector === ".test-native-extra" ? extra
      : selector === ".test-native-overlay" ? overlay
      : selector === ".test-native-shoulders" ? shoulders : makeNode("stub");
    svg.buttons = buttons;
    svg.overlayButtons = overlayButtons;
    svg.shoulderButtons = shoulderButtons;
    svg.sticks = sticks;
    svg.image = image;
    svg.replaceChild = (replacement, old) => { assert.equal(old, svg.image); svg.image = replacement; };
    svg.use = use;
    svg.extra = extra;
    svg.overlay = overlay;
    svg.shoulders = shoulders;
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
  if (localApex5Art) document.documentElement.classList.add("local-apex5-art");
  const state = { devices: [], selectedId: "", profile: null, savedSourceModes: {} };
  const sandbox = {
    state, document, window, M, Option: class Option {
      constructor(text, value) { this.textContent = text; this.value = value; }
    },
    navigator: { getGamepads: () => pads },
    performance: { now: () => clock.value },
    AbortController: globalThis.AbortController,
    activeSession: (session = state.session) => !!session && !["stopped", "error"].includes(session.state),
    selectedDevice: () => null,
    selectDevice: async () => {},
    runMotorTest: async (...args) => { motorCalls.push(args); },
    sourceModeMotorIssue,
    capabilityControls,
    audioRoute,
    mappedInputEvidence: mappedInput,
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
    svg: el("testController").children.filter(n => n.tagName === "SVG")[0]
  };
}

const target = { id: "dev-a", pid: "5174", name: "北通测试", nativeButtons: true, details: "测试", access: "ready" };
const reply = overrides => ({
  deviceId: "dev-a", state: "valid", available: true, message: "映射前物理输入已连接。",
  mask: 0x10, buttons: 0x10, axes: [0, 0, 0, 0], triggers: [0, 0], extraButtons: 1,
  lastValidAgeMs: 0, retryAfterMs: 100, ...overrides
});

function mappedTarget(overrides = {}) {
  const { group = "IG_00", receiver = true, ...rest } = overrides;
  const dto = apexMapped({ group, receiver });
  return {
    ...deviceFor(dto),
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）",
    details: `APEX5 · ${group} 固件映射只读`,
    access: "readonly", mappedPhysicalBindingVerified: true,
    mappedInput: dto.mappedInput, sessionAttached: false, ...rest
  };
}

function mappedReply(overrides = {}) {
  return {
    deviceId: "apex-a", source: "ig00-hid-mapped", available: true, state: "valid",
    interfaceGroup: "IG_00",
    physicalBindingVerified: false, mappedPhysicalBindingVerified: true, outputVerified: false,
    buttons: 0x0001 | 0x0010 | 0x0100 | 0x0200 | 0x0400 | 0x0800 | 0x1000 | 0x8000,
    axes: [0.5, -0.5, 0, 0], hat: 2, z: 32768,
    triggers: null, extraButtons: null, message: "IG_00 只读映射输入已连接。",
    lastValidAgeMs: 0, retryAfterMs: 25, ...overrides
  };
}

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

const motorTarget = overrides => {
  const dto = s6Capabilities();
  if (overrides.pid) dto.model = { ...dto.model, productId: overrides.pid };
  return {
    ...target, ...deviceFor(dto), input: true, nativeRhythm: true, direct: true, shoulders: true,
    access: "ready", sessionAttached: false, ...overrides
  };
};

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

test("disconnected physical target warns and refuses even a retained browser alias", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const a = motorTarget({ id: "dev-a", pid: "5174", name: "设备 A" });
  h.state.devices = [a];
  h.state.selectedId = a.id;
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { [a.id]: "custom" };
  const pad = browserPad();
  h.pads.push(pad);
  h.dispatch("bth:device", a);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.rumbleButtons[0].disabled, false);
  h.state.devices = [];
  h.dispatch("bth:device", null);
  paint();
  assert.ok(h.rumbleButtons.every(button => button.disabled));
  assert.match(h.el("testRumbleHint").textContent, /无法确认浏览器震动目标/);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 0);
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

test("native image errors belong to one model node and cannot revoke newer overlays", () => {
  const h = gamepadHarness();
  const a = { id:"50", pid:"5149", modelCode:"KP50C", brand:"beitong", name:"鲲鹏50",
              art:"pad/5149", nativeButtons:false, input:true };
  const b = { id:"70", pid:"5173", modelCode:"KP70C", brand:"beitong", name:"鲲鹏70",
              art:"kunpeng706d.png", nativeButtons:true, input:true };
  const select = target => {
    h.state.devices = target ? [a,b] : [];
    h.state.selectedId = target?.id || "";
    h.dispatch("bth:device", target);
    h.dispatch("visibilitychange");
    h.clock.value += 25; h.runFrame();
  };
  select(a);
  const first=h.svg.image, overlay=h.svg.overlay, buttons=h.svg.buttons;
  assert.equal(first.getAttribute("href"),"/pad/5149");
  select(b);
  const second=h.svg.image;
  assert.notEqual(first,second);
  first.onerror();
  assert.equal(second.getAttribute("href"),"/kunpeng706d.png");
  assert.equal("hidden" in overlay.attrs,false);
  select(b);
  assert.equal(h.svg.image,second,"same URL does not replace or re-fetch");
  select(a);
  const third=h.svg.image;
  assert.notEqual(third,first);
  first.onerror(); second.onerror();
  assert.equal(third.getAttribute("href"),"/pad/5149");
  third.onerror();
  assert.equal(third.getAttribute("href"),"");
  assert.equal("hidden" in overlay.attrs,true);
  select(a);
  assert.equal(h.svg.image,third,"failed current URL stays suppressed");
  assert.equal(h.svg.image.getAttribute("href"),"");
  select(b);
  assert.equal(h.svg.image.getAttribute("href"),"/kunpeng706d.png");
  const recovered=h.svg.image;
  third.onerror();
  assert.equal(recovered.getAttribute("href"),"/kunpeng706d.png");
  assert.equal(h.svg.overlay,overlay);
  assert.equal(h.svg.buttons,buttons);
  select(null);
  assert.equal(h.svg.image.getAttribute("href"),"/kunpeng706d.png");
  assert.equal(h.el("testConnectionState").textContent,"未连接预览");
});

test("native test labels and shared artwork follow the target and return to the 706D preview when it disappears", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    input: true, verified: true, candidate: false, nativeRhythm: false, gripContinuous: true,
    shoulders: false, direct: false, channelCount: 2, access: "grip", sessionAttached: false
  };
  h.state.devices = [apex];
  h.state.selectedId = "apex-a";
  h.dispatch("bth:device", apex);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.el("testModeLabel").textContent, "FLYDIGI · UNBOUND XINPUT");
  assert.match(h.el("testModeHint").textContent, /未绑定 HID 映射/);
  assert.equal(h.el("testNativeMotorPanel").hidden, true);
  assert.equal("hidden" in h.svg.extra.attrs, true);
  assert.match(h.el("testLayoutHint").textContent, /未绑定 XInput 观察（HID 映射未验证）/);

  h.state.devices = [];
  h.dispatch("bth:device", null);
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.el("testModeLabel").textContent, "BEITONG · 706D PREVIEW");
  assert.equal(h.el("testDeviceName").textContent, "北通鲲鹏70 6D · 未连接预览／默认示意");
  assert.equal(h.el("testConnectionState").textContent, "未连接预览");
  assert.match(h.el("testModeHint").textContent, /未连接预览/);
  assert.equal(h.el("testNativeTarget").textContent, "输出目标：请先在侧栏选择手柄");
  assert.equal("hidden" in h.svg.extra.attrs, false);
  assert.equal(h.nativeButtons.every(button => button.disabled), true);
  assert.equal(h.rumbleButtons.every(button => button.disabled), true);
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);

  const beitong = motorTarget({
    id: "dev-a", pid: "5174", name: "北通测试", nativeButtons: true, art: "kunpeng706d.png"
  });
  h.state.devices = [beitong];
  h.state.selectedId = beitong.id;
  h.dispatch("bth:device", beitong);
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.el("testModeLabel").textContent, "BEITONG · NATIVE");
  assert.equal("hidden" in h.svg.extra.attrs, false, "Beitong keeps the M-only overlay");
});

test("unbound Beitong candidate never lights; explicit APEX5 browser observation is labeled and unbound", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const candidate = motorTarget({
    id: "dev-a", pid: "5174", name: "候选北通", nativeButtons: true,
    access: "candidate", candidate: true, outputVerified: false
  });
  h.state.devices = [candidate];
  h.state.selectedId = candidate.id;
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { [candidate.id]: "custom" };
  const pad = browserPad("5174", "北通 20bc:5174");
  pad.buttons[0].pressed = true;
  pad.buttons[0].value = 1;
  pad.axes = [.8, -.5, .4, .6];
  h.pads.push(pad);
  h.dispatch("bth:device", candidate);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.deepEqual(h.svg.sticks.map(node => node.getAttribute("transform")), ["translate(0 0)", "translate(0 0)"]);
  assert.equal(h.rumbleButtons[0].disabled, true);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 0);

  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    modelCode: "APEX5", input: true, access: "grip", outputVerified: false, nativeButtons: false, sessionAttached: false
  };
  const flydigiPad = browserPad("2501", "Xbox 360 Controller (XInput STANDARD GAMEPAD) Vendor: 045e Product: 02e0");
  flydigiPad.buttons[0].pressed = true;
  flydigiPad.buttons[0].value = 1;
  flydigiPad.axes = [.8, -.5, .4, .6];
  h.state.devices = [apex];
  h.state.selectedId = apex.id;
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { [apex.id]: "custom" };
  h.pads.splice(0, h.pads.length, flydigiPad);
  h.dispatch("bth:device", apex);
  h.dispatch("visibilitychange");
  paint();
  const select = h.el("testDeviceSelect");
  select.value = M.key(flydigiPad);
  for (const handler of select.listeners.change || []) await handler({ target: select });
  paint();
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.svg.buttons.some(node => node.classList.contains("tested")), true);
  assert.equal(h.svg.sticks[0].classList.contains("moved"), true);
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.match(h.el("testModeLabel").textContent, /XINPUT OBSERVATION \(NOT BOUND\)/);
  assert.match(h.el("testLayoutHint").textContent, /非物理绑定/);
  assert.equal(h.rumbleButtons[0].disabled, true);
  assert.equal(h.el("testMapping").textContent, "XInput 观察（非物理绑定）");
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(flydigiPad.effects.length, 0);
});

test("fresh strictly bound IG00 sample lights only the mapped APEX 5 diagram and Z", async () => {
  const h = gamepadHarness();
  const target = mappedTarget();
  assert.equal(target.input, false);
  assert.equal(target.mappedPhysicalBindingVerified, true);
  h.state.devices = [target];
  h.state.selectedId = target.id;
  h.dispatch("bth:device", target);
  assert.equal(h.requests.length, 1);
  assert.match(h.requests[0].path, /^\/api\/test\/input\/2501\?deviceId=apex-a$/);
  h.clock.value = 1_000;
  h.requests[0].resolve(mappedReply());
  await flush();
  h.dispatch("visibilitychange");
  h.clock.value = 1_025;
  h.runFrame();

  for (const index of [0, 4, 8, 9, 10, 11, 12, 15]) {
    assert.equal(h.svg.buttons[index].classList.contains("pressed"), true, `button ${index}`);
    assert.equal(h.svg.buttons[index].classList.contains("tested"), true, `tested ${index}`);
  }
  for (const index of [1, 6, 7, 16]) {
    assert.equal(h.svg.buttons[index].classList.contains("pressed"), false, `button ${index}`);
  }
  assert.equal(h.svg.sticks[0].classList.contains("moved"), true);
  assert.notEqual(h.svg.sticks[0].getAttribute("transform"), "translate(0 0)");
  assert.equal(h.svg.sticks[1].classList.contains("moved"), false);
  assert.equal(h.el("testZTrigger").hidden, false);
  assert.match(h.el("testZValue").textContent, /^50\.0/);
  assert.match(h.el("testZBar").style.width, /^50\.0/);
  for (const side of ["Lt", "Rt"]) {
    assert.match(h.el(`test${side}Label`).textContent, /不可读取/);
    assert.equal(h.el(`test${side}Value`).textContent, "—");
    assert.equal(h.el(`test${side}Bar`).style.width, "0%");
    assert.match(h.el(`test${side}Peak`).textContent, /不可独立读取/);
  }
  assert.match(h.el("testLayoutHint").textContent, /固件映射/);
  assert.match(h.el("testLayoutHint").textContent, /独立 LT\/RT、M、Home、体感不可读取/);
  assert.equal(h.el("testMapping").textContent, "IG_00 固件映射（只读）");
  assert.equal(h.el("testConnectionState").textContent, "IG_00 按键输入已更新（只读）");
  assert.match(h.el("testDeviceName").textContent, /IG_00 固件映射只读样本/);
  assert.equal(h.rumbleButtons[0].disabled, true);
  assert.equal(h.rumbleButtons[1].disabled, true);

  // Hot-unplug must clear the previous physical marks in the same device event,
  // not only after the next animation frame paints a different model.
  h.state.devices = [];
  h.state.selectedId = "";
  h.pads.splice(0, h.pads.length);
  h.dispatch("bth:device", null);
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.equal(h.el("testZTrigger").hidden, true);
  assert.match(h.el("testModeLabel").textContent, /706D PREVIEW/);
  assert.equal(h.nativeButtons.every(button => button.disabled), true);
});

test("expired mapped sample clears the diagram, Z and identity state without zero filling", async () => {
  const h = gamepadHarness();
  const target = mappedTarget();
  h.state.devices = [target];
  h.state.selectedId = target.id;
  h.dispatch("bth:device", target);
  h.clock.value = 1_000;
  h.requests[0].resolve(mappedReply());
  await flush();
  h.dispatch("visibilitychange");
  h.clock.value = 1_025;
  h.runFrame();
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.el("testZTrigger").hidden, false);

  h.clock.value = 1_250;
  h.runFrame();
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") ||
    node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.deepEqual(h.svg.sticks.map(node => node.getAttribute("transform")),
    ["translate(0 0)", "translate(0 0)"]);
  assert.equal(h.el("testZTrigger").hidden, true);
  assert.equal(h.el("testZValue").textContent, "—");
  for (const side of ["Lt", "Rt"]) {
    assert.match(h.el(`test${side}Label`).textContent, /不可读取/);
    assert.equal(h.el(`test${side}Value`).textContent, "—");
  }
  assert.equal(h.el("testConnectionState").textContent, "IG_00 样本已过期");
  assert.match(h.el("testDeviceName").textContent, /IG_00 样本已过期/);
  assert.match(h.el("testLayoutHint").textContent, /IG_00 样本已过期/);
  assert.doesNotMatch(h.el("testLayoutHint").textContent, /样本新鲜/);
});

test("reinsert or identity switch aborts the old mapped request and drops its late sample", async () => {
  const h = gamepadHarness();
  const first = mappedTarget();
  h.state.devices = [first];
  h.state.selectedId = first.id;
  h.dispatch("bth:device", first);
  h.clock.value = 1_000;
  const oldRequest = h.requests[0];
  const replacement = mappedTarget({ containerId: "02".repeat(16) });
  h.state.devices = [replacement];
  h.dispatch("bth:device", replacement);
  assert.equal(h.requests.length, 2, "the replacement starts a new single request");
  oldRequest.resolve(mappedReply({ buttons: 0xffff }));
  await flush();
  h.dispatch("visibilitychange");
  h.clock.value = 1_025;
  h.runFrame();
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") ||
    node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.equal(h.el("testZTrigger").hidden, true);
  assert.match(h.el("testConnectionState").textContent, /等待控制器样本/);
});

test("changed or missing mapped binding evidence clears old mapped highlights", async () => {
  const h = gamepadHarness();
  const target = mappedTarget();
  h.state.devices = [target];
  h.state.selectedId = target.id;
  h.dispatch("bth:device", target);
  h.clock.value = 1_000;
  h.requests[0].resolve(mappedReply());
  await flush();
  h.dispatch("visibilitychange");
  h.clock.value = 1_025;
  h.runFrame();
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.svg.sticks[0].classList.contains("moved"), true);
  assert.equal(h.el("testZTrigger").hidden, false);

  const changed = {
    ...target, mappedPhysicalBindingVerified: false,
    mappedInput: { ...target.mappedInput, mappedPhysicalBindingVerified: false, descriptor: null }
  };
  h.state.devices = [changed];
  h.dispatch("bth:device", changed);
  h.clock.value = 1_050;
  h.runFrame();
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") ||
    node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.equal(h.el("testZTrigger").hidden, true);
  assert.match(h.el("testLayoutHint").textContent, /未绑定 XInput 观察（HID 映射未验证）/);
});

test("forged mapped evidence never authorizes a mapped sample to light the diagram", async () => {
  const h = gamepadHarness();
  const target = mappedTarget();
  target.mappedInput = { ...target.mappedInput, source: "xinput" };
  target.input = true; // an old unique XInput observation may still be polled
  h.state.devices = [target];
  h.state.selectedId = target.id;
  h.dispatch("bth:device", target);
  assert.equal(h.requests.length, 1);
  h.requests[0].resolve(mappedReply({ buttons: 0xffff }));
  await flush();
  h.dispatch("visibilitychange");
  h.clock.value = 1_025;
  h.runFrame();
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") ||
    node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.equal(h.el("testZTrigger").hidden, true);
  assert.match(h.el("testLayoutHint").textContent, /未绑定 XInput 观察（HID 映射未验证）/);
});

test("explicit browser observation on a mapped APEX5 target lights only the standard layout and is clearly not bound", async () => {
  const h = gamepadHarness();
  const target = mappedTarget();
  const pad = browserPad("2501", "Xbox 360 Controller (XInput STANDARD GAMEPAD) Vendor: 045e Product: 02e0");
  pad.buttons[0].pressed = true;
  pad.buttons[0].value = 1;
  pad.buttons[6].pressed = true;
  pad.buttons[6].value = 1;
  pad.buttons[7].pressed = true;
  pad.buttons[7].value = 1;
  pad.buttons[16].pressed = true;
  pad.buttons[16].value = 1;
  pad.axes = [.8, -.5, .4, .6];
  h.state.devices = [target];
  h.state.selectedId = target.id;
  h.pads.push(pad);
  h.dispatch("bth:device", target);
  h.dispatch("visibilitychange");
  const select = h.el("testDeviceSelect");
  select.value = M.key(pad);
  for (const handler of select.listeners.change || []) await handler({ target: select });
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.svg.sticks[0].classList.contains("moved"), true);
  for (const index of [6, 7, 16]) {
    assert.equal(h.svg.buttons[index].classList.contains("pressed"), false, `unsupported button ${index}`);
  }
  assert.equal(h.el("testZTrigger").hidden, true);
  assert.equal(h.el("testPressed").children.some(node => node.textContent === "A"), true);
  assert.match(h.el("testLayoutHint").textContent, /非物理绑定/);
  assert.equal(h.el("testMapping").textContent, "XInput 观察（非物理绑定）");
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.match(h.el("testModeLabel").textContent, /FLYDIGI · XINPUT OBSERVATION \(NOT BOUND\)/);
  assert.match(h.el("testModeHint").textContent, /非物理绑定/);
  assert.match(h.el("testLtLabel").textContent, /浏览器逻辑/);
  assert.match(h.el("testRtLabel").textContent, /浏览器逻辑/);
  assert.equal(h.rumbleButtons[0].disabled, true);
});

test("DualSense compatibility ignores a Flydigi native observation target", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    modelCode: "APEX5", input: true, access: "grip", outputVerified: false, nativeButtons: false, sessionAttached: false
  };
  const dsPad = browserPad("0ce6", "054c:0ce6 DualSense");
  h.state.devices = [apex];
  h.state.selectedId = apex.id;
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { [apex.id]: "custom" };
  h.pads.push(dsPad);
  h.dispatch("bth:device", apex);
  h.dispatch("visibilitychange");
  paint();

  h.click(h.modeButtons[1]);
  paint();
  dsPad.buttons[0].pressed = true;
  dsPad.buttons[0].value = 1;
  dsPad.axes = [.8, -.5, .4, .6];
  paint();

  const ds = h.el("testController").children.filter(n => n.tagName === "SVG")[1];
  assert.equal(ds.buttons[0].classList.contains("pressed"), true);
  assert.equal(ds.sticks[0].classList.contains("moved"), true);
  assert.notEqual(ds.sticks[0].getAttribute("transform"), "translate(0 0)");
  assert.equal(h.el("testMapping").textContent, "标准布局");
  assert.match(h.el("testLayoutHint").textContent, /按下时对应位置亮起/);
  assert.doesNotMatch(h.el("testLayoutHint").textContent, /飞智|未绑定/);
  assert.doesNotMatch(h.el("testRumbleHint").textContent, /飞智/);
  assert.equal(h.rumbleButtons[0].disabled, false);
});

test("unique running Beitong audio owner may observe generic mapped input, never rumble", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const a = motorTarget({ id:"a", pid:"5174", nativeButtons:true, sessionAttached:true });
  h.state.devices = [a];
  h.state.selectedId = a.id;
  h.state.profile = { sourceMode:"custom" };
  h.state.savedSourceModes = { [a.id]:"custom" };
  h.state.activeDevice = {id:a.id};
  h.state.session = {state:"running", engine:"Rust · 六通道节奏"};
  const pad = browserPad("5174", "Xbox Controller (XInput STANDARD GAMEPAD)");
  pad.buttons[0] = {pressed:true,value:1};
  h.pads.push(pad);
  h.dispatch("bth:session", h.state.session);
  h.dispatch("bth:device", a);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.el("testDeviceSelect").value, M.key(pad));
  assert.equal(h.svg.buttons.some(b => b.classList.contains("pressed")), false);
  assert.ok(h.rumbleButtons.every(button => button.disabled));
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 0);

  h.state.session = {state:"running", engine:"DualSense 桥接"};
  h.dispatch("bth:session", h.state.session);
  paint();
  assert.equal(h.el("testDeviceSelect").value, "");
  assert.ok(h.rumbleButtons.every(button => button.disabled));
});

test("browser generic XInput fallback requires a unique clean Beitong target and rejects explicit identity conflicts", async () => {
  const a = motorTarget({ id: "dev-a", pid: "5174", name: "设备 A" });
  const setup = (devices, selectedId, pad) => {
    const h = gamepadHarness();
    const paint = () => { h.clock.value += 25; h.runFrame(); };
    h.state.devices = devices;
    h.state.selectedId = selectedId;
    h.state.profile = { sourceMode: "custom" };
    h.state.savedSourceModes = Object.fromEntries(devices.map(device => [device.id, "custom"]));
    h.pads.push(pad);
    h.dispatch("bth:device", devices.find(device => device.id === selectedId) || devices[0]);
    h.dispatch("visibilitychange");
    paint();
    return { h, paint };
  };

  const generic = browserPad("5174", "Xbox 360 Controller (XInput STANDARD GAMEPAD)");
  const valid = setup([a], a.id, generic);
  assert.equal(valid.h.el("testDeviceSelect").value, M.key(generic));
  assert.equal(valid.h.rumbleButtons[0].disabled, false);
  valid.h.click(valid.h.rumbleButtons[0]);
  await flush();
  await flush();
  assert.equal(generic.effects.length, 1);

  const wrongPid = browserPad("5175", "北通 20bc:5175");
  const different = setup([a], a.id, wrongPid);
  assert.equal(different.h.el("testDeviceSelect").value, "");
  assert.equal(different.h.rumbleButtons[0].disabled, true);
  different.h.rumbleButtons[0].disabled = false;
  different.h.click(different.h.rumbleButtons[0]);
  await flush();
  assert.equal(wrongPid.effects.length, 0);
  const wrongSelect = different.h.el("testDeviceSelect");
  wrongSelect.value = M.key(wrongPid);
  for (const handler of wrongSelect.listeners.change || []) await handler({ target: wrongSelect });
  different.paint();
  different.h.rumbleButtons[0].disabled = false;
  different.h.click(different.h.rumbleButtons[0]);
  await flush();
  assert.equal(wrongPid.effects.length, 0, "a conflicting explicit PID must fail closed even after manual selection");

  const vendorConflict = browserPad(
    "045e", "Xbox 360 Controller (XInput STANDARD GAMEPAD) Vendor: 045e Product: 02e0"
  );
  const conflict = setup([a], a.id, vendorConflict);
  assert.equal(conflict.h.el("testDeviceSelect").value, "");
  assert.equal(conflict.h.rumbleButtons[0].disabled, true);
  conflict.h.rumbleButtons[0].disabled = false;
  conflict.h.click(conflict.h.rumbleButtons[0]);
  await flush();
  assert.equal(vendorConflict.effects.length, 0);

  const b = motorTarget({ id: "dev-b", pid: "5174", name: "设备 B" });
  const genericSamePid = browserPad("5174", "Xbox 360 Controller (XInput STANDARD GAMEPAD)");
  const duplicated = setup([a, b], a.id, genericSamePid);
  assert.equal(duplicated.h.el("testDeviceSelect").value, "");
  assert.equal(duplicated.h.rumbleButtons[0].disabled, true);
  duplicated.h.rumbleButtons[0].disabled = false;
  duplicated.h.click(duplicated.h.rumbleButtons[0]);
  await flush();
  assert.equal(genericSamePid.effects.length, 0, "two same-PID physical entities must not use the generic fallback");

  const explicitSamePid = browserPad("5174", "北通 20bc:5174");
  const duplicatedExplicit = setup([a, b], a.id, explicitSamePid);
  assert.equal(duplicatedExplicit.h.el("testDeviceSelect").value, "");
  assert.equal(duplicatedExplicit.h.rumbleButtons[0].disabled, true);
  duplicatedExplicit.h.rumbleButtons[0].disabled = false;
  duplicatedExplicit.h.click(duplicatedExplicit.h.rumbleButtons[0]);
  await flush();
  assert.equal(explicitSamePid.effects.length, 0);

  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    modelCode: "APEX5", input: true, access: "grip", outputVerified: false, nativeButtons: false, sessionAttached: false
  };
  const flydigiPad = browserPad("2501", "Xbox 360 Controller (XInput STANDARD GAMEPAD)");
  const flydigi = setup([apex], apex.id, flydigiPad);
  assert.equal(flydigi.h.el("testDeviceSelect").value, "");
  assert.equal(flydigi.h.rumbleButtons[0].disabled, true);
  flydigi.h.rumbleButtons[0].disabled = false;
  flydigi.h.click(flydigi.h.rumbleButtons[0]);
  await flush();
  assert.equal(flydigiPad.effects.length, 0, "Flydigi still rejects generic XInput fallback and browser output");
});

test("empty native test restores the original 706D preview without fake input or motor state", () => {
  const h = gamepadHarness();
  h.dispatch("visibilitychange");
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.svg.image.getAttribute("x"), "81");
  assert.equal(h.svg.image.getAttribute("y"), "76");
  assert.equal(h.svg.image.getAttribute("width"), "738");
  assert.equal(h.svg.image.getAttribute("height"), "552");
  assert.equal(h.el("testModeLabel").textContent, "BEITONG · 706D PREVIEW");
  assert.equal(h.el("testDeviceName").textContent, "北通鲲鹏70 6D · 未连接预览／默认示意");
  assert.equal(h.el("testConnectionState").textContent, "未连接预览");
  assert.equal(h.el("testMapping").textContent, "未连接预览");
  assert.match(h.el("testLayoutHint").textContent, /未连接预览/);
  assert.match(h.el("testModeHint").textContent, /未连接预览/);
  assert.equal("hidden" in h.svg.extra.attrs, false, "the static M-key area stays visible but unlit");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.equal(h.nativeButtons.every(button => button.disabled), true);
  assert.equal(h.rumbleButtons.every(button => button.disabled), true);
  assert.equal(h.el("testExtraButtons").hidden, true);
});

test("browser-only unknown input switches to neutral observation and removal restores the preview", async () => {
  const h = gamepadHarness();
  const unknown = browserPad("9999", "Unknown USB Gamepad");
  unknown.buttons[0].pressed = true;
  unknown.buttons[0].value = 1;
  unknown.axes = [.8, -.5, .4, .6];
  h.pads.push(unknown);
  h.dispatch("visibilitychange");
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.match(h.el("testDeviceName").textContent, /未识别浏览器输入/);
  assert.match(h.el("testLayoutHint").textContent, /设备识别异常.*XInput 数字观察/);
  assert.equal(h.el("testMapping").textContent, "未识别输入观察");

  const select = h.el("testDeviceSelect");
  select.value = M.key(unknown);
  for (const handler of select.listeners.change || []) await handler({ target: select });
  assert.equal(h.svg.image.getAttribute("href"), "",
    "selection change must update the artwork before the next animation frame");
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.match(h.el("testDeviceName").textContent, /未绑定浏览器输入/);
  assert.equal(h.el("testMapping").textContent, "XInput 数字观察");
  assert.equal(h.el("testPressed").children.some(node => node.textContent === "A"), true);
  assert.equal(h.rumbleButtons.every(button => button.disabled), true);

  h.pads.splice(0, h.pads.length);
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.el("testDeviceName").textContent, "北通鲲鹏70 6D · 未连接预览／默认示意");
  assert.equal(h.el("testModeLabel").textContent, "BEITONG · 706D PREVIEW");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
});

test("recognized KP70C, APEX5, other Beitong and disconnect map to the selected model artwork", () => {
  const h = gamepadHarness();
  const kp70c = motorTarget({
    id: "kp70c", pid: "5173", name: "北通鲲鹏70 6D升级款", art: "kunpeng706d.png", nativeButtons: true
  });
  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    modelCode: "APEX5", art: "flydigi/apex5-generic", input: true, access: "readonly",
    outputVerified: false, nativeButtons: false, sessionAttached: false
  };
  const other = motorTarget({
    id: "kp50", pid: "5149", name: "北通鲲鹏50 星穹紫", art: "pad/5149", nativeButtons: false,
    face: {
      lx: 110, ly: 124, rx: 283, ry: 187, dx: 176, dy: 186, fx: 351, fy: 132, step: 26,
      viewX: 174, menuX: 285, navY: 236, homeX: 248, homeY: 236
    }
  });
  h.state.devices = [kp70c, apex, other];
  h.state.savedSourceModes = { kp70c: "custom", "apex-a": "custom", kp50: "custom" };
  h.state.profile = { sourceMode: "custom" };

  h.state.selectedId = kp70c.id;
  h.dispatch("bth:device", kp70c);
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.el("testModeLabel").textContent, "BEITONG · NATIVE");
  assert.equal("hidden" in h.svg.extra.attrs, false);

  h.state.selectedId = apex.id;
  h.dispatch("bth:device", apex);
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.el("testModeLabel").textContent, "FLYDIGI · UNBOUND XINPUT");
  assert.equal("hidden" in h.svg.extra.attrs, true);

  h.state.selectedId = other.id;
  h.dispatch("bth:device", other);
  assert.equal(h.svg.image.getAttribute("href"), "/pad/5149");
  assert.equal(h.el("testModeLabel").textContent, "BEITONG · XINPUT");
  assert.equal("hidden" in h.svg.extra.attrs, true);

  h.state.devices = [];
  h.state.selectedId = "";
  h.dispatch("bth:device", null);
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.el("testDeviceName").textContent, "北通鲲鹏70 6D · 未连接预览／默认示意");
  assert.equal(h.nativeButtons.every(button => button.disabled), true);
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
});

test("selecting an unbound browser input on a known target never paints the physical artwork", async () => {
  const h = gamepadHarness();
  const target = motorTarget({
    id: "dev-a", pid: "5174", name: "北通鲲鹏70 6D", art: "kunpeng706d.png", nativeButtons: true
  });
  const unknown = browserPad("9999", "Unknown USB Gamepad");
  unknown.buttons[0].pressed = true;
  unknown.buttons[0].value = 1;
  unknown.axes = [.8, -.5, .4, .6];
  h.state.devices = [target];
  h.state.selectedId = target.id;
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { [target.id]: "custom" };
  h.pads.push(unknown);
  h.dispatch("bth:device", target);
  h.dispatch("visibilitychange");
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");

  const select = h.el("testDeviceSelect");
  select.value = M.key(unknown);
  for (const handler of select.listeners.change || []) await handler({ target: select });
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") || node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.match(h.el("testDeviceName").textContent, /未绑定浏览器输入/);
  assert.equal(h.el("testMapping").textContent, "XInput 数字观察");
  assert.equal(h.el("testPressed").children.some(node => node.textContent === "A"), true);

  const bound = browserPad("5174", "北通 20bc:5174");
  h.pads.splice(0, h.pads.length, bound);
  h.clock.value += 25;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.el("testDeviceSelect").value, M.key(bound));
});

test("local APEX5 sidecar uses photo geometry and restores baseline shapes on model switch", () => {
  const h = gamepadHarness({ localApex5Art: true });
  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    modelCode: "APEX5", art: "flydigi/apex5-generic", input: true, access: "readonly",
    outputVerified: false, nativeButtons: false, sessionAttached: false
  };
  const kp70c = motorTarget({
    id: "kp70c", pid: "5173", name: "北通鲲鹏70 6D", art: "kunpeng706d.png", nativeButtons: true
  });
  h.state.devices = [apex, kp70c];
  h.state.selectedId = apex.id;
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { [apex.id]: "custom", [kp70c.id]: "custom" };
  h.dispatch("bth:device", apex);
  h.dispatch("visibilitychange");
  h.clock.value += 25;
  h.runFrame();

  const local = M.nativeArt(apex, true);
  const scale = 900 / 492;
  const offset = (650 - 340 * scale) / 2;
  const near = (actual, expected) => Math.abs(Number(actual) - expected) < 1e-6;
  assert.equal(h.svg.image.getAttribute("href"), "/apex5-local.png");
  assert.equal(h.svg.image.getAttribute("x"), "0");
  assert.ok(near(h.svg.image.getAttribute("y"), offset));
  assert.equal(h.svg.image.getAttribute("width"), "900");
  assert.ok(near(h.svg.image.getAttribute("height"), 340 * scale));
  assert.equal(h.svg.classList.contains("test-local-apex5-art"), true);
  assert.equal("hidden" in h.svg.extra.attrs, true);

  const leftStick = h.svg.buttons[10];
  assert.ok(near(leftStick.firstElementChild.getAttribute("cx"), 124 * scale));
  assert.ok(near(leftStick.firstElementChild.getAttribute("cy"), offset + 100 * scale));
  assert.ok(near(leftStick.firstElementChild.getAttribute("r"), 28 * scale));
  assert.ok(near(leftStick.lastElementChild.getAttribute("r"), 28 * scale * .68));
  assert.equal(leftStick.getAttribute("transform"), "translate(0 0)");
  const faceA = h.svg.buttons[0];
  assert.ok(near(faceA.firstElementChild.getAttribute("cx"), 365 * scale));
  assert.ok(near(faceA.firstElementChild.getAttribute("r"), 14 * scale));
  const view = h.svg.buttons[8];
  assert.ok(near(view.firstElementChild.getAttribute("x"), local.shapes[8].x));
  assert.ok(near(view.firstElementChild.getAttribute("width"), local.shapes[8].w));
  assert.match(view.firstElementChild.getAttribute("transform"), /rotate\(-38 /);
  assert.equal("hidden" in h.svg.buttons[16].attrs, true, "the front logo is not a Home hotspot");
  assert.equal("hidden" in h.svg.buttons[6].attrs, true, "photo-specific LT hotspot stays hidden");
  assert.equal("hidden" in h.svg.buttons[7].attrs, true, "photo-specific RT hotspot stays hidden");
  assert.equal("hidden" in h.svg.buttons[4].attrs, false);
  assert.equal("hidden" in h.svg.buttons[5].attrs, false);

  h.state.selectedId = kp70c.id;
  h.dispatch("bth:device", kp70c);
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.svg.classList.contains("test-local-apex5-art"), false);
  assert.ok(near(h.svg.buttons[10].firstElementChild.getAttribute("r"), M.APEX5_LAYOUT.leftStick.r));
  assert.ok(near(h.svg.buttons[0].firstElementChild.getAttribute("r"), M.APEX5_LAYOUT.face.a.r));
  assert.ok(near(h.svg.buttons[8].firstElementChild.getAttribute("x"),
    368.5 - M.APEX5_LAYOUT.center.view.w / 2));
  assert.ok(near(h.svg.buttons[8].firstElementChild.getAttribute("width"), M.APEX5_LAYOUT.center.view.w));
  assert.equal(h.svg.buttons[8].firstElementChild.getAttribute("transform"), "");
  assert.equal("hidden" in h.svg.buttons[16].attrs, false);
  assert.equal("hidden" in h.svg.buttons[6].attrs, false);
  assert.equal("hidden" in h.svg.buttons[7].attrs, false);
});

test("explicit browser APEX5 observation works without mapped evidence and rejects nonstandard/source switches", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const apex = {
    id: "apex-a", pid: "2501", name: "飞智八爪鱼5（APEX 5）", brand: "flydigi", provider: "flydigi",
    modelCode: "APEX5", input: true, access: "readonly", outputVerified: false,
    nativeButtons: false, sessionAttached: false
  };
  const other = motorTarget({
    id: "kp70c", pid: "5173", name: "北通鲲鹏70 6D", art: "kunpeng706d.png", nativeButtons: true
  });
  const pad = browserPad("2501", "Xbox 360 Controller (XInput STANDARD GAMEPAD) Vendor: 045e Product: 02e0");
  pad.buttons[0].pressed = true; pad.buttons[0].value = 1;
  pad.buttons[6].pressed = true; pad.buttons[6].value = 1;
  pad.buttons[7].pressed = true; pad.buttons[7].value = 1;
  pad.buttons[16].pressed = true; pad.buttons[16].value = 1;
  pad.axes = [.8, -.5, .4, .6];
  h.state.devices = [apex, other];
  h.state.selectedId = apex.id;
  h.state.profile = { sourceMode: "custom" };
  h.state.savedSourceModes = { [apex.id]: "custom", [other.id]: "custom" };
  h.pads.push(pad);
  h.dispatch("bth:device", apex);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.el("testDeviceSelect").value, "", "Flydigi browser input is never auto-bound");
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed")), false);

  const select = h.el("testDeviceSelect");
  select.value = M.key(pad);
  for (const handler of select.listeners.change || []) await handler({ target: select });
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.svg.sticks[0].classList.contains("moved"), true);
  for (const index of [6, 7, 16]) {
    assert.equal(h.svg.buttons[index].classList.contains("pressed"), false, `unsupported button ${index}`);
  }
  assert.equal(h.el("testMapping").textContent, "XInput 观察（非物理绑定）");
  assert.equal(h.el("testConnectionState").textContent, "浏览器 XInput 观察（非物理绑定）");
  assert.match(h.el("testModeLabel").textContent, /XINPUT OBSERVATION \(NOT BOUND\)/);
  assert.match(h.el("testLayoutHint").textContent, /非物理绑定/);
  assert.match(h.el("testModeHint").textContent, /非物理绑定/);
  assert.match(h.el("testLtLabel").textContent, /浏览器逻辑/);
  assert.equal(h.nativeButtons.every(button => button.disabled), true);
  assert.equal(h.rumbleButtons.every(button => button.disabled), true);
  h.rumbleButtons[0].disabled = false;
  h.click(h.rumbleButtons[0]);
  await flush();
  assert.equal(pad.effects.length, 0);

  pad.mapping = "raw";
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") ||
    node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.doesNotMatch(h.el("testModeLabel").textContent, /OBSERVATION/);

  pad.mapping = "standard";
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.svg.sticks[0].classList.contains("moved"), true);

  h.click(h.modeButtons[1]);
  paint();
  h.click(h.modeButtons[0]);
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") ||
    node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
  assert.doesNotMatch(h.el("testModeLabel").textContent, /OBSERVATION/);

  h.state.devices = [];
  h.state.selectedId = "";
  h.pads.splice(0, h.pads.length);
  h.dispatch("bth:device", null);
  paint();
  assert.equal(h.svg.image.getAttribute("href"), "/kunpeng706d.png");
  assert.equal(h.el("testMapping").textContent, "未连接预览");
  assert.equal(h.svg.buttons.some(node => node.classList.contains("pressed") ||
    node.classList.contains("tested")), false);
  assert.equal(h.svg.sticks.some(node => node.classList.contains("moved")), false);
});

test("mapped IG_02 labels use the actual group and explicit browser observation overrides the direct sample", async () => {
  const h = gamepadHarness();
  const paint = () => { h.clock.value += 25; h.runFrame(); };
  const target = mappedTarget({ group: "IG_02", receiver: false });
  h.state.devices = [target];
  h.state.selectedId = target.id;
  h.dispatch("bth:device", target);
  h.clock.value = 1_000;
  assert.equal(h.requests.length, 1);
  h.requests[0].resolve(mappedReply({ interfaceGroup: "IG_02" }));
  await flush();
  h.dispatch("visibilitychange");
  h.clock.value = 1_025;
  h.runFrame();
  assert.equal(h.svg.image.getAttribute("href"), "");
  assert.equal(h.el("testMapping").textContent, "IG_02 固件映射（只读）");
  assert.equal(h.el("testConnectionState").textContent, "IG_02 按键输入已更新（只读）");
  assert.match(h.el("testDeviceName").textContent, /IG_02 固件映射只读样本/);
  assert.match(h.el("testModeLabel").textContent, /IG_02 MAPPED READ-ONLY/);
  assert.match(h.el("testLayoutHint").textContent, /IG_02 HID/);
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.el("testZTrigger").hidden, false);

  const pad = browserPad("2501", "Xbox 360 Controller (XInput STANDARD GAMEPAD) Vendor: 045e Product: 02e0");
  pad.buttons[0].pressed = true; pad.buttons[0].value = 1;
  pad.buttons[1].pressed = true; pad.buttons[1].value = 1;
  pad.axes = [.8, -.5, .4, .6];
  h.pads.push(pad);
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.el("testDeviceSelect").value, "", "mapped Flydigi is never auto-bound to a browser alias");
  const select = h.el("testDeviceSelect");
  select.value = M.key(pad);
  for (const handler of select.listeners.change || []) await handler({ target: select });
  paint();
  assert.equal(h.el("testMapping").textContent, "XInput 观察（非物理绑定）");
  assert.equal(h.el("testConnectionState").textContent, "浏览器 XInput 观察（非物理绑定）");
  assert.match(h.el("testModeLabel").textContent, /XINPUT OBSERVATION \(NOT BOUND\)/);
  assert.equal(h.svg.buttons[0].classList.contains("pressed"), true);
  assert.equal(h.svg.buttons[1].classList.contains("pressed"), true);
  for (const index of [4, 8, 9, 10, 11, 12, 15, 6, 7, 16]) {
    assert.equal(h.svg.buttons[index].classList.contains("pressed"), false, `direct sample must not leak into button ${index}`);
  }
  assert.equal(h.el("testZTrigger").hidden, true);
  assert.equal(h.rumbleButtons.every(button => button.disabled), true);

  select.value = "";
  for (const handler of select.listeners.change || []) await handler({ target: select });
  paint();
  h.poll();
  const next = h.requests.filter(request => !request.done && request.path.includes("/api/test/input/2501")).at(-1);
  assert.ok(next, "direct mapped polling resumes after clearing explicit browser selection");
  next.resolve(mappedReply({ interfaceGroup: "IG_02" }));
  await flush();
  h.dispatch("visibilitychange");
  paint();
  assert.equal(h.el("testMapping").textContent, "IG_02 固件映射（只读）");
  assert.equal(h.el("testConnectionState").textContent, "IG_02 按键输入已更新（只读）");
  assert.equal(h.svg.buttons[4].classList.contains("pressed"), true);
  assert.equal(h.el("testZTrigger").hidden, false);
});

test("mapped input responses require the evidence group and accept legacy fixtures only as IG_00", () => {
  const valid = mappedReply();
  assert.equal(M.mappedInputReport(valid, "apex-a", "IG_00").interfaceGroup, "IG_00");
  assert.equal(M.mappedInputReport(valid, "apex-a", "IG_02"), null);
  const ig02 = mappedReply({ interfaceGroup: "IG_02" });
  assert.equal(M.mappedInputReport(ig02, "apex-a", "IG_02").interfaceGroup, "IG_02");
  assert.equal(M.mappedInputReport(ig02, "apex-a", "IG_00"), null);
  const legacy = { ...valid };
  delete legacy.interfaceGroup;
  assert.equal(M.mappedInputReport(legacy, "apex-a", "IG_00").interfaceGroup, "IG_00");
  assert.equal(M.mappedInputReport(legacy, "apex-a", "IG_02"), null);
  const status = {
    deviceId: "apex-a", source: "ig00-hid-mapped", interfaceGroup: "IG_02", available: false,
    state: "waiting", physicalBindingVerified: false, mappedPhysicalBindingVerified: true,
    outputVerified: false, buttons: null, axes: null, hat: null, z: null, triggers: null,
    extraButtons: null, message: "IG_02 等待只读输入", lastValidAgeMs: null, retryAfterMs: 25
  };
  assert.equal(M.mappedInputStatus(status, "apex-a", "IG_02").interfaceGroup, "IG_02");
  assert.equal(M.mappedInputStatus(status, "apex-a", "IG_00"), null);
  const legacyStatus = { ...status };
  delete legacyStatus.interfaceGroup;
  assert.equal(M.mappedInputStatus(legacyStatus, "apex-a", "IG_00").interfaceGroup, "IG_00");
  assert.equal(M.mappedInputStatus(legacyStatus, "apex-a", "IG_02"), null);
});
