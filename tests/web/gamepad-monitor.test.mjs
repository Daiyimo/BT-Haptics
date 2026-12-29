// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import * as M from "../../src/BT-Haptics.Web/wwwroot/gamepad-model.js";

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
  let nextFrame = 0;
  const context2d = () => new Proxy({}, { get: () => () => {}, set: () => true });
  const makeNode = (tag, id = "") => ({
    tagName: String(tag).toUpperCase(), id, hidden: false, textContent: "", title: "",
    value: "", checked: false, disabled: false, dataset: {}, style: {}, children: [], options: [],
    className: "", src: "", alt: "", type: "", parentElement: null, lastElementChild: null,
    classList: classListOf(),
    append(...nodes) { this.children.push(...nodes); this.lastElementChild = this.children.at(-1) ?? null; },
    prepend(...nodes) { this.children.unshift(...nodes); this.lastElementChild = this.children.at(-1) ?? null; },
    replaceChildren(...nodes) { this.children = nodes; this.lastElementChild = nodes.at(-1) ?? null; },
    add(option) { this.options.push(option); },
    insertAdjacentHTML() {
      this.lastElementChild = makeDiagram();
      this.children.push(this.lastElementChild);
    },
    addEventListener() {}, removeAttribute() {}, setAttribute() {}, getAttribute() { return ""; },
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
  const document = {
    hidden: false,
    documentElement: { classList: classListOf() },
    getElementById: el,
    createElement: tag => makeNode(tag),
    createTextNode: text => ({ textContent: text }),
    querySelectorAll: selector => selector === "[data-mkey-overlay]" ? mkeyNodes : [],
    querySelector: () => null,
    addEventListener(type, handler) { (listeners.document[type] ||= []).push(handler); },
    dispatchEvent() {}
  };
  const window = {
    addEventListener(type, handler) { (listeners.window[type] ||= []).push(handler); }
  };
  const state = { devices: [], selectedId: "" };
  const sandbox = {
    state, document, window, M, Option: class Option {
      constructor(text, value) { this.textContent = text; this.value = value; }
    },
    navigator: { getGamepads: () => [] },
    performance: { now: () => clock.value },
    AbortController: globalThis.AbortController,
    activeSession: () => false,
    selectedDevice: () => null,
    selectDevice: async () => {},
    runMotorTest: async () => {},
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
  const dispatch = (type, detail) => {
    for (const handler of listeners.document[type] || []) handler({ detail, target: {} });
  };
  const runFrame = () => {
    const entry = [...frames.entries()].at(-1);
    assert.ok(entry, "an animation frame must be scheduled");
    frames.delete(entry[0]);
    entry[1](clock.value);
  };
  const poll = () => intervals[0]();
  return { clock, requests, dispatch, runFrame, poll, el, mkeyNodes, svg: el("testController").lastElementChild };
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
