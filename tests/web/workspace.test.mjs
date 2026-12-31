// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import { sessionRateStatus } from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import { hardwareCapabilities, mappedInput } from "../../src/BT-Haptics.Web/wwwroot/hardware-capabilities.js";
import { s6, g4 as g4Capabilities, apex as apexCapabilities, deviceFor } from "./hardware-capabilities-fixtures.mjs";

const code = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/workspace.js", import.meta.url), "utf8");

test("status polling releases its lock before loading the active device", () => {
  const start = code.indexOf("export async function pollStatus()");
  const end = code.indexOf("function ownerWithoutLoadedProfile", start);
  assert.ok(start >= 0 && end > start, "pollStatus section must exist");
  const poll = code.slice(start, end);
  const release = poll.indexOf("statusPolling = false;");
  const load = poll.indexOf("await loadDeviceData(");
  assert.ok(release >= 0 && load > release, "loadDeviceData must run after statusPolling is released");
  assert.match(poll, /if \(loadOwner && revision === statusApplied/);
});

test("device data loading settles each request independently", () => {
  const start = code.indexOf("async function loadDeviceData(");
  const end = code.indexOf("export async function loadOptions", start);
  assert.ok(start >= 0 && end > start, "loadDeviceData section must exist");
  const load = code.slice(start, end);
  assert.match(load, /Promise\.allSettled\(\[/);
  assert.doesNotMatch(load, /Promise\.all\(/);
  assert.match(load, /部分配置读取失败/);
});

test("background refresh reacts to dsBridge changes and stale device results are dropped", () => {
  assert.match(code, /JSON\.stringify\(device\) === JSON\.stringify\(previousDevices\[i\]\)/);
  const start = code.indexOf("async function retryMissingData(");
  const end = code.indexOf("function renderDevices", start);
  const retry = code.slice(start, end);
  assert.match(retry, /device\.id === state\.selectedId/);
});

test("report rate settings target the selected device and refresh on the drivers route", () => {
  const start = code.indexOf("function reportRatePath");
  const end = code.indexOf("export async function commitPlaybackGain", start);
  assert.ok(start >= 0 && end > start, "report rate section must exist");
  const section = code.slice(start, end);
  assert.match(section, /\/report-rate\?deviceId=\$\{encodeURIComponent\(device\.id\)\}/);
  assert.match(section, /method: "PUT", body: JSON\.stringify\(\{ rateHz: rate \}\)/);
  assert.match(section, /event\.detail === "drivers" && !reportRateBusy/);
  assert.match(section, /device\.id !== state\.selectedId/);
  const html = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/index.html", import.meta.url), "utf8");
  assert.match(html, /id="reportRate"/);
  assert.match(html, /value="500"/);
  assert.match(html, /value="1000"/);
});

function reportRateHarness({ now = 1_000_000 } = {}) {
  const calls = [];
  const toasts = [];
  const listeners = {};
  const elements = new Map();
  const clock = { value: now };
  const RealDate = Date;
  class FakeDate extends RealDate {
    constructor(...args) { super(...(args.length ? args : [clock.value])); }
    static now() { return clock.value; }
  }
  const element = id => {
    if (!elements.has(id)) {
      elements.set(id, {
        textContent: "", title: "", hidden: false, disabled: false,
        value: "", className: "", dataset: {}
      });
    }
    return elements.get(id);
  };
  element("reportRate").addEventListener = (type, handler) => { listeners[type] = handler; };
  element("drivers").hidden = false;
  const state = {
    selectedId: "dev-a", serviceDisconnected: false,
    reportRate: { supported: true, rateHz: 500 },
    reportRateCache: {}, reportRateUnknown: false, reportRateLoading: false,
    reportRateError: "", reportRateWriteError: ""
  };
  const sandbox = {
    state, $: element, activeSession: () => false,
    selectedDevice: () => ({ id: state.selectedId, pid: "5173" }),
    CustomEvent: class {},
    Date: FakeDate,
    document: { addEventListener() {}, dispatchEvent() {}, querySelectorAll: () => [] },
    resetFormatScan() {}, renderSession() {}, renderDsChecks() {},
    request(path, options = {}) {
      return new Promise((resolve, reject) => calls.push({ path, options, resolve, reject }));
    },
    toast: (...args) => toasts.push(args),
    mappedInput
  };
  const source = code.replace(/^import .*;/gm, "").replace(/^export /gm, "");
  const workspace = runInContext(source + "\n({ bindReportRate, loadReportRate, pollStatus })",
    createContext(sandbox), { filename: "workspace.js" });
  workspace.bindReportRate();
  return { state, calls, toasts, elements, listeners, workspace, clock };
}

test("report rate reads yield to writes and writes guard device switching", () => {
  const loadStart = code.indexOf("export async function loadReportRate");
  const loadEnd = code.indexOf("export function bindReportRate", loadStart);
  const load = code.slice(loadStart, loadEnd);
  assert.match(load, /if \(reportRateBusy\) return;/);
  assert.doesNotMatch(load, /reportRateBusy = false/);
  const refreshStart = code.indexOf("export async function refreshDevices");
  const scan = code.indexOf("const scan = await request", refreshStart);
  assert.match(code.slice(scan, code.indexOf("if (background", scan)),
    /state\.saving \|\| reportRateBusy\) return/);
  assert.match(code.slice(code.indexOf("function ownerWithoutLoadedProfile")), /!reportRateBusy/);
});

test("report rate reconnect does not preempt a pending write", async () => {
  const { state, calls, elements, listeners, workspace } = reportRateHarness();
  elements.get("reportRate").value = "1000";
  const writing = listeners.change();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].options.method, "PUT");
  state.serviceDisconnected = true;
  const polling = workspace.pollStatus();
  const status = calls.find(call => call.path === "/api/status");
  assert.ok(status, "status poll must issue a request");
  status.resolve({ session: { state: "stopped" } });
  await polling;
  assert.equal(state.serviceDisconnected, false);
  assert.equal(calls.filter(call => call.path.includes("/report-rate")).length, 1,
    "reconnect must not issue a report-rate GET while the PUT is pending");
  calls[0].resolve({ supported: true, rateHz: 1000, message: "已保存 1000Hz。" });
  await writing;
  assert.deepEqual(state.reportRate, { supported: true, rateHz: 1000, message: "已保存 1000Hz。" });
  assert.equal(elements.get("reportRate").disabled, false);
  assert.equal(elements.get("reportRate").value, "1000");
  const before = calls.length;
  const reread = workspace.loadReportRate();
  const get = calls[before];
  assert.ok(get && get.options.method === undefined, "the write lock must be released after the PUT");
  assert.match(get.path, /\/report-rate\?deviceId=dev-a$/);
  get.resolve({ supported: true, rateHz: 1000 });
  await reread;
});

test("report rate write failure reloads the current device and recovers", async () => {
  const { state, calls, toasts, elements, listeners } = reportRateHarness();
  elements.get("reportRate").value = "1000";
  const writing = listeners.change();
  calls[0].reject(new Error("写入失败"));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(state.reportRateLoading, true, "the failure starts a fresh read instead of reusing the old value");
  assert.equal(state.reportRateWriteError, "写入失败");
  assert.equal(elements.get("reportRate").disabled, true,
    "a failed write must not leave the previous value writable");
  assert.match(elements.get("reportRateStatus").textContent, /上次写入失败：写入失败/);
  const get = calls.find(call => call.path.includes("/report-rate") && call.options.method === undefined);
  assert.ok(get, "a failed write must reload the current device after unlocking");
  assert.match(get.path, /deviceId=dev-a$/);
  assert.equal(toasts[0][0], "写入失败");
  get.resolve({ supported: true, rateHz: 500, message: "已恢复 500Hz。" });
  await writing;
  assert.deepEqual(state.reportRate, { supported: true, rateHz: 500, message: "已恢复 500Hz。" });
  assert.equal(state.reportRateWriteError, "写入失败", "the real write error is retained until the next write");
  assert.match(elements.get("reportRateStatus").textContent, /上次写入失败：写入失败/);
  assert.equal(elements.get("reportRate").disabled, false);
});

test("report rate write results are discarded after switching devices", async () => {
  const { state, calls, toasts, elements, listeners } = reportRateHarness();
  elements.get("reportRate").value = "1000";
  const writing = listeners.change();
  state.selectedId = "dev-b";
  state.reportRate = null;
  calls[0].resolve({ supported: true, rateHz: 1000, message: "A 写入成功。" });
  await new Promise(resolve => setImmediate(resolve));
  const get = calls.find(call => call.path.includes("/report-rate") && call.options.method === undefined);
  assert.ok(get, "switching devices must reload the newly selected device after unlocking");
  assert.match(get.path, /deviceId=dev-b$/);
  assert.equal(state.reportRate, null, "the stale PUT result must not be applied to the new device");
  assert.equal(toasts.length, 0, "the stale write must not announce success");
  get.resolve({ supported: true, rateHz: 500, message: "B 当前值。" });
  await writing;
  assert.deepEqual(state.reportRate, { supported: true, rateHz: 500, message: "B 当前值。" });
  assert.equal(elements.get("reportRate").disabled, false);
});

test("report rate cache is per device, ages with the clock, and a null read keeps the last confirmed value", async () => {
  const { state, calls, elements, listeners, workspace, clock } = reportRateHarness({ now: 1_000_000 });
  let loading = workspace.loadReportRate();
  let get = calls.find(call => call.path.includes("/report-rate"));
  get.resolve({ supported: true, rateHz: 500, message: "A 已确认。" });
  await loading;
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);
  assert.equal(state.reportRateCache["dev-a"].message, "A 已确认。");
  assert.equal(state.reportRateCache["dev-a"].verifiedAt, 1_000_000);

  clock.value += 65_000;
  calls.length = 0;
  loading = workspace.loadReportRate();
  get = calls.find(call => call.path.includes("/report-rate"));
  get.resolve({ supported: true, rateHz: null, message: "暂时读不到。" });
  await loading;
  assert.equal(state.reportRate, null);
  assert.equal(state.reportRateUnknown, true);
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);
  assert.equal(state.reportRateCache["dev-a"].verifiedAt, 1_000_000);
  assert.equal(elements.get("reportRate").disabled, true);
  assert.equal(elements.get("reportRate").value, "");
  assert.match(elements.get("reportRateStatus").textContent, /暂时读不到/);
  assert.match(elements.get("reportRateStatus").textContent, /最近确认 500Hz/);
  assert.match(elements.get("reportRateStatus").textContent, /1 分钟前/);
  assert.equal(calls.filter(call => call.options.method === "PUT").length, 0,
    "a null read must never be followed by an automatic write");

  elements.get("reportRate").value = "1000";
  await listeners.change();
  assert.equal(calls.filter(call => call.options.method === "PUT").length, 0,
    "an old confirmed value must not enable writing while the current value is unknown");

  state.selectedId = "dev-b";
  calls.length = 0;
  loading = workspace.loadReportRate();
  get = calls.find(call => call.path.includes("/report-rate"));
  assert.match(get.path, /deviceId=dev-b$/);
  get.resolve({ supported: true, rateHz: 1000, message: "B 已确认。" });
  await loading;
  assert.equal(state.reportRate.rateHz, 1000);
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);
  assert.equal(state.reportRateCache["dev-b"].rateHz, 1000);

  state.selectedId = "dev-a";
  calls.length = 0;
  loading = workspace.loadReportRate();
  get = calls.find(call => call.path.includes("/report-rate"));
  assert.match(get.path, /deviceId=dev-a$/);
  get.resolve({ supported: true, rateHz: null, message: "A 仍读不到。" });
  await loading;
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);
  assert.match(elements.get("reportRateStatus").textContent, /最近确认 500Hz/);
  assert.doesNotMatch(elements.get("reportRateStatus").textContent, /1000Hz/);
});

test("late report rate responses do not leak into another device or its cache", async () => {
  const { state, calls, workspace } = reportRateHarness();
  state.reportRateCache = { "dev-b": { rateHz: 1000, message: "B", verifiedAt: 5 } };
  const loading = workspace.loadReportRate();
  const get = calls.find(call => call.path.includes("/report-rate"));
  state.selectedId = "dev-b";
  get.resolve({ supported: true, rateHz: 500, message: "A 迟到结果。" });
  await loading;
  assert.equal(state.reportRate, null);
  assert.equal(state.reportRateCache["dev-a"], undefined);
  assert.equal(state.reportRateCache["dev-b"].rateHz, 1000);

  calls.length = 0;
  const current = workspace.loadReportRate();
  const next = calls.find(call => call.path.includes("/report-rate"));
  assert.match(next.path, /deviceId=dev-b$/);
  next.resolve({ supported: true, rateHz: 1000 });
  await current;
  assert.equal(state.reportRate.rateHz, 1000);
});

test("late report rate responses are discarded after the service disconnects", async () => {
  const { state, calls, elements, workspace } = reportRateHarness();
  state.reportRateCache = { "dev-a": { rateHz: 500, message: "A", verifiedAt: 900_000 } };
  const loading = workspace.loadReportRate();
  const get = calls.find(call => call.path.includes("/report-rate"));
  const polling = workspace.pollStatus();
  const status = calls.find(call => call.path === "/api/status");
  status.reject(new Error("服务不可用"));
  await polling;
  assert.equal(state.serviceDisconnected, true);
  assert.equal(state.reportRateUnknown, true);
  assert.equal(elements.get("reportRate").disabled, true);
  get.resolve({ supported: true, rateHz: 1000, message: "断线前迟到结果。" });
  await loading;
  assert.equal(state.reportRate, null, "a late read must not overwrite the disconnected state");
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);
  assert.match(elements.get("reportRateStatus").textContent, /服务连接中断/);
  assert.match(elements.get("reportRateStatus").textContent, /最近确认 500Hz/);
});

function deviceCardHarness({ request = () => { throw new Error("device card tests must not issue requests"); } } = {}) {
  const elements = new Map();
  const listeners = {};
  const childCache = new WeakMap();
  const makeNode = (tag, id = "") => {
    const node = {
      tagName: tag.toUpperCase(), id, textContent: "", title: "", hidden: false,
      disabled: false, value: "", className: "", dataset: {}, children: [],
      options: [], type: "", src: "", alt: "", checked: false, style: {},
      classList: { toggle() {}, add() {}, remove() {} },
      setAttribute() {}, getAttribute() { return ""; }, removeAttribute() {},
      append(...nodes) { this.children.push(...nodes); },
      prepend(...nodes) { this.children.unshift(...nodes); },
      add(option) { this.options.push(option); },
      replaceChildren() { this.children = []; this.options = []; },
      addEventListener() {},
      querySelector(selector) { return findChild(this, selector) || cachedChild(this, selector); },
      querySelectorAll() { return []; },
      cloneNode() { return makeNode(tag); }
    };
    return node;
  };
  const findChild = (node, selector) => {
    if (selector.includes(" ")) return null;
    if (selector.startsWith(".")) {
      const name = selector.slice(1);
      return node.children.find(child => String(child.className).split(/\s+/).includes(name)) || null;
    }
    return node.children.find(child => child.tagName === selector.toUpperCase()) || null;
  };
  const cachedChild = (node, selector) => {
    let cache = childCache.get(node);
    if (!cache) {
      cache = new Map();
      childCache.set(node, cache);
    }
    if (!cache.has(selector)) cache.set(selector, makeNode("stub"));
    return cache.get(selector);
  };
  const element = id => {
    if (!elements.has(id)) elements.set(id, makeNode("div", id));
    return elements.get(id);
  };
  element("reportRate").addEventListener = (type, handler) => { listeners[type] = handler; };
  const list = element("deviceList");
  const document = {
    getElementById: element,
    createElement: tag => makeNode(tag),
    querySelectorAll: selector => selector === ".device-item"
      ? list.children.filter(child => String(child.className).split(/\s+/).includes("device-item"))
      : [],
    querySelector: () => null,
    addEventListener() {}, dispatchEvent() {},
    documentElement: { classList: { toggle() {} } }
  };
  const state = {
    devices: [], scanIssue: null, selectedId: "", demo: false,
    serviceDisconnected: false, inputRates: [], reportRate: null,
    reportRateCache: {}, reportRateUnknown: false, reportRateLoading: false,
    reportRateError: "", reportRateWriteError: ""
  };
  const sandbox = {
    state, $: element, document,
    Option: class Option { constructor(text, value) { this.textContent = text; this.value = value; } },
    productImage: () => "", artworkIssue: () => "设备识别异常",
    isFlydigi: () => false,
    activeSession: () => false,
    selectedDevice: () => state.devices.find(device => device.id === state.selectedId) || null,
    resetFormatScan() {}, renderSession() {}, renderDsChecks() {},
    updateModeAvailability() {},
    CustomEvent: class {},
    hardwareCapabilities,
    mappedInput,
    setTimeout, clearTimeout,
    request,
    toast() {}
  };
  const source = code.replace(/^import .*;/gm, "").replace(/^export /gm, "");
  const workspace = runInContext(
    source + "\n({ renderDevices, renderDeviceReadings, loadReportRate, bindReportRate, renderDevicePresentation, presentModelImage })",
    createContext(sandbox), { filename: "workspace.js" });
  return { state, elements, workspace, listeners };
}

test("failed exact model image clears src without retries or clearing the newer model", () => {
  const { workspace } = deviceCardHarness();
  const requests = [], parent = {};
  function makeImage(attrs = new Map(), dataset = {}) {
    return {
      dataset, hidden: false, naturalWidth: 0, onerror: null, parentNode: parent, isConnected: true,
      getAttribute: name => attrs.get(name) ?? null,
      removeAttribute: name => attrs.delete(name),
      set src(value) { requests.push(value); attrs.set("src", value); },
      cloneNode() { return makeImage(new Map(attrs), {...this.dataset}); },
      replaceWith(next) { this.parentNode = null; this.isConnected = false; next.parentNode = parent; }
    };
  }
  let image = makeImage();
  const notice = { hidden: true, textContent: "", title: "" };
  const kp50 = { id: "50", modelCode: "KP50C", name: "鲲鹏50" };
  const kp70 = { id: "70", modelCode: "KP70C", name: "鲲鹏70" };
  image = workspace.presentModelImage(image, notice, kp50, "/pad/5149");
  const first = image, firstError = first.onerror;
  firstError();
  assert.equal(first.getAttribute("src"), null);
  assert.equal(first.hidden, true);
  assert.equal(notice.hidden, false);
  assert.equal(first.dataset.failedArt, "/pad/5149");
  assert.equal(workspace.presentModelImage(first, notice, kp50, "/pad/5149"), first);
  assert.deepEqual(requests, ["/pad/5149"], "same failed image neither retries nor sets empty src");
  image = workspace.presentModelImage(first, notice, kp70, "/kunpeng706d.png");
  assert.notEqual(image, first, "different source gets a different event target");
  assert.equal(first.isConnected, false);
  firstError();
  assert.equal(image.getAttribute("src"), "/kunpeng706d.png", "old event cannot reach new pending node");
  assert.equal(image.naturalWidth, 0);
  assert.equal(image.hidden, false);
  assert.equal(notice.hidden, true);
  assert.equal(image.dataset.failedArt, undefined);
  image.naturalWidth = 738;
  image.onerror();
  assert.equal(image.getAttribute("src"), "/kunpeng706d.png", "decoded current image is retained");
  const second = image;
  image = workspace.presentModelImage(second, notice, kp50, "/pad/5149");
  assert.notEqual(image, first, "A→B→A creates a fresh request owner even at the same URL");
  firstError(); second.onerror?.();
  assert.equal(image.getAttribute("src"), "/pad/5149");
  image.onerror();
  assert.equal(image.getAttribute("src"), null);
  assert.equal(notice.hidden, false);
  image = workspace.presentModelImage(image, notice, { modelIdentityUncertain: true }, null, true);
  assert.equal(image.getAttribute("src"), null);
  assert.equal(notice.textContent, "识别异常");
  assert.deepEqual(requests, ["/pad/5149", "/kunpeng706d.png", "/pad/5149"], "no guessed or empty path");
});

test("device card labels Windows HID receive rate and separates zero, starting, unavailable, stale, disconnected, and waiting", () => {
  const { state, elements, workspace } = deviceCardHarness();
  const device = {
    id: "dev-a", pid: "5174", name: "北通鲲鹏", art: "pad/test",
    input: true, access: "ready"
  };
  state.devices = [device];
  state.selectedId = device.id;
  state.inputRates = [{ deviceId: device.id, hertz: 0, state: "measuring", battery: { percent: 50 } }];
  workspace.renderDevices();
  const item = elements.get("deviceList").children.find(child => child.className === "device-item");
  const rate = item.querySelector(".device-input-rate");
  assert.equal(rate.children[0].textContent, "Windows HID 收包率");
  assert.equal(rate.querySelector(".input-rate-value").textContent, "0 份/秒");
  assert.equal(rate.querySelector(".input-rate-note").textContent, "Windows HID 实测");
  assert.doesNotMatch(rate.querySelector(".input-rate-note").textContent, /约 1 秒/);
  assert.equal(rate.dataset.state, "valid");
  assert.match(rate.title, /约 1 秒窗口/);
  assert.match(rate.title, /不是配置档位/);

  state.inputRates = [{ deviceId: device.id, hertz: 2196.6, state: "measuring" }];
  workspace.renderDeviceReadings();
  assert.equal(rate.querySelector(".input-rate-value").textContent, "2,197 份/秒",
    "rates above 2000 must be shown without a cap");

  state.inputRates = [{ deviceId: device.id, hertz: null, state: "starting" }];
  workspace.renderDeviceReadings();
  assert.equal(rate.querySelector(".input-rate-value").textContent, "测量中…");
  assert.equal(rate.querySelector(".input-rate-note").textContent, "");
  assert.match(rate.title, /约 1 秒窗口/);
  assert.equal(rate.dataset.state, "starting");

  state.inputRates = [{ deviceId: device.id, hertz: null, state: "unavailable" }];
  workspace.renderDeviceReadings();
  assert.equal(rate.querySelector(".input-rate-value").textContent, "暂不可测");
  assert.equal(rate.querySelector(".input-rate-note").textContent, "输入接口不可用");
  assert.equal(rate.dataset.state, "unavailable");

  state.inputRates = [{
    deviceId: device.id, hertz: 500, state: "measuring", stale: true, sampleAgeMs: 7000
  }];
  workspace.renderDeviceReadings();
  assert.equal(rate.querySelector(".input-rate-value").textContent, "已过期");
  assert.match(rate.querySelector(".input-rate-note").textContent, /超过 5 秒未更新/);
  assert.match(rate.querySelector(".input-rate-note").textContent, /最近更新 7 秒前/);
  assert.equal(rate.dataset.state, "stale");

  workspace.renderDeviceReadings(true);
  assert.equal(rate.querySelector(".input-rate-value").textContent, "— 份/秒");
  assert.equal(rate.querySelector(".input-rate-note").textContent, "服务连接中断");
  assert.equal(rate.dataset.state, "disconnected");

  state.inputRates = [];
  workspace.renderDeviceReadings();
  assert.equal(rate.querySelector(".input-rate-value").textContent, "— 份/秒");
  assert.equal(rate.querySelector(".input-rate-note").textContent, "等待设备状态");
  assert.equal(rate.dataset.state, "waiting");

  const battery = item.querySelector(".device-battery");
  state.inputRates = [{
    deviceId: device.id, hertz: 500, state: "measuring",
    battery: { percent: 73 }, batteryAuto: false, batteryAgeMs: 65_000
  }];
  workspace.renderDeviceReadings();
  assert.equal(battery.dataset.state, "cached");
  assert.equal(battery.querySelector(".battery-value").textContent, "73%");
  assert.equal(battery.querySelector(".battery-state").textContent, "已确认 1 分钟前");
  assert.match(battery.title, /空闲时不自动查询/);
  assert.match(battery.title, /最近确认 1 分钟前/);

  state.inputRates = [{
    deviceId: device.id, hertz: 500, state: "measuring",
    battery: { percent: 73 }, batteryAuto: false, batteryAgeMs: 50_000, batteryStale: true
  }];
  workspace.renderDeviceReadings();
  assert.equal(battery.dataset.state, "stale");
  assert.equal(battery.querySelector(".battery-value").textContent, "73%");
  assert.equal(battery.querySelector(".battery-state").textContent, "已过期");
  assert.match(battery.title, /最近确认 50 秒前/);
});

test("legacy grip fallback rejects null and forged capability DTOs", () => {
  const { workspace, elements } = deviceCardHarness();
  const base = { id: "legacy", pid: "5174", name: "旧设备", input: true, access: "ready" };
  workspace.renderDevicePresentation(base);
  assert.equal(elements.get("previewAudio").textContent, "握把音频");
  workspace.renderDevicePresentation({ ...base, hardwareCapabilities: null });
  assert.equal(elements.get("previewAudio").textContent, "能力待确认");
  workspace.renderDevicePresentation({
    ...base, hardwareCapabilities: { ...deviceFor(s6()).hardwareCapabilities, version: 2 }
  });
  assert.equal(elements.get("previewAudio").textContent, "能力待确认");
  workspace.renderDevicePresentation(deviceFor(s6()));
  assert.equal(elements.get("previewAudio").textContent, "六通道音频");
});

test("device cards show verified profile rates from each device's cache without waking sleeping devices", () => {
  const { state, elements, workspace } = deviceCardHarness();
  const first = {
    id: "dev-a", pid: "5174", name: "北通鲲鹏", art: "pad/test",
    input: true, access: "ready"
  };
  const second = { ...first, id: "dev-b", name: "北通鲲鹏 2" };
  state.devices = [first, second];
  state.selectedId = first.id;
  state.reportRate = { supported: true, rateHz: 500, message: "A 已确认。" };
  state.reportRateCache = { "dev-b": { rateHz: 1000, message: "B 已确认。", verifiedAt: 900_000 } };
  workspace.renderDevices();
  const items = elements.get("deviceList").children.filter(child => child.className === "device-item");
  const cardA = items.find(item => item.dataset.deviceId === "dev-a").querySelector(".device-report-rate");
  const cardB = items.find(item => item.dataset.deviceId === "dev-b").querySelector(".device-report-rate");
  assert.equal(cardA.textContent, "配置档位 · 500 Hz");
  assert.equal(cardA.dataset.state, "confirmed");
  assert.equal(cardB.textContent, "配置档位 · 最近确认 1000 Hz，当前未知");
  assert.equal(cardB.dataset.state, "cached");

  state.reportRateCache["dev-a"] = { rateHz: 500, message: "A 已确认。", verifiedAt: 900_000 };
  state.reportRate = { supported: true, rateHz: null, message: "暂时读不到。" };
  state.reportRateUnknown = true;
  workspace.renderDeviceReadings();
  assert.equal(cardA.textContent, "配置档位 · 最近确认 500 Hz，当前未知");
  assert.equal(cardA.dataset.state, "cached");

  delete state.reportRateCache["dev-a"];
  state.reportRateUnknown = false;
  state.reportRate = { supported: false, message: "此设备不支持配置档位。" };
  workspace.renderDeviceReadings();
  assert.equal(cardA.textContent, "配置档位 · 不支持");
  assert.equal(cardA.dataset.state, "unsupported");

  state.reportRate = null;
  workspace.renderDeviceReadings();
  assert.equal(cardA.textContent, "配置档位 · 未读取");
  assert.equal(cardA.dataset.state, "unread");

  state.inputRates = [{
    deviceId: first.id, hertz: 1000, state: "measuring",
    message: "Windows HID 实收输入报告数／真实经过时间（约 1 秒窗口，最少 0.5 秒）。静止时可下降或为 0；此值不是配置档位，也不等于无线链路真实频率。"
  }];
  workspace.renderDeviceReadings();
  const rate = items[0].querySelector(".device-input-rate");
  assert.equal(rate.querySelector(".input-rate-note").textContent, "Windows HID 实测");
  assert.doesNotMatch(rate.querySelector(".input-rate-note").textContent, /约 1 秒/);
  assert.match(rate.title, /约 1 秒窗口/);
  assert.match(rate.title, /不是配置档位/);
});

test("device cards and selected status show versioned capabilities with legacy fallback", () => {
  const { state, elements, workspace } = deviceCardHarness();
  const g4 = {
    id: "g4", pid: "5126", name: "北通鲲鹏20 智控游戏手柄", modelCode: "KP20A", art: "pad/test",
    input: true, direct: true, sessionAttached: false, access: "ready", transport: "unknown", channelCount: 4,
    dsBridge: { version: 1, policy: "G4", eligible: true, reason: null },
    hardwareCapabilities: g4Capabilities()
  };
  const apex = {
    id: "apex", pid: "2501", name: "飞智八爪鱼5（APEX 5）", modelCode: "APEX5", brand: "flydigi",
    provider: "flydigi", vendorId: "37D7", art: "flydigi/apex5-generic", input: true,
    direct: false, sessionAttached: false, access: "readonly", channelCount: 2,
    candidate: true, outputVerified: false,
    dsBridge: { version: 1, policy: null, eligible: false, reason: "unsupported_product" },
    hardwareCapabilities: apexCapabilities()
  };
  const legacy = {
    id: "legacy", pid: "5174", name: "北通鲲鹏70", modelCode: "KP70C", art: "pad/test",
    input: true, access: "ready", channelCount: 4
  };
  state.devices = [g4, apex, legacy];
  state.selectedId = g4.id;
  workspace.renderDevices();
  const items = elements.get("deviceList").children.filter(child => child.className === "device-item");
  const meta = item => {
    const button = item.children.find(child => child.className === "device-row");
    const copy = button.children.find(child => child.className === "device-copy");
    return copy.children.find(child => child.className === "device-meta");
  };
  assert.match(meta(items[0]).textContent, /物理 2 \/ 可控 2 · 仅握把/);
  assert.doesNotMatch(meta(items[0]).textContent, /4 通道/);
  assert.match(meta(items[1]).textContent, /只读 · 物理 4 \/ 可控 0/);
  assert.match(meta(items[2]).textContent, /4 通道（旧版声明）/);
  const apexNote = items[1].children.find(child => child.className === "device-capability-note");
  assert.match(apexNote.textContent, /4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）/);
  assert.match(apexNote.textContent, /音频候选双握把 2，当前可控 0/);
  assert.match(apexNote.textContent, /不是手柄只有2马达\/无力反馈/);
  workspace.renderDevicePresentation(g4);
  assert.equal(elements.get("deviceCapabilities").hidden, false);
  assert.match(elements.get("deviceCapabilities").textContent, /标称四通道 → 当前仅握把 2 位置/);
  assert.equal(elements.get("deviceCapabilities").dataset.source, "v1");
  assert.equal(elements.get("deviceCapabilities").dataset.trusted, "true");
  workspace.renderDevicePresentation(apex);
  assert.match(elements.get("deviceCapabilities").textContent, /只读候选，禁止应用输出/);
  workspace.renderDevicePresentation(legacy);
  assert.match(elements.get("deviceCapabilities").textContent, /能力待升级/);
  assert.equal(elements.get("deviceCapabilities").dataset.source, "legacy");
  assert.equal(elements.get("deviceCapabilities").dataset.trusted, "false");
  workspace.renderDevicePresentation(null);
  assert.equal(elements.get("deviceCapabilities").hidden, true);
});

test("device card report rates refresh after confirmed GET/PUT and old cached values never enable writing", async () => {
  const calls = [];
  const request = (path, options = {}) => new Promise((resolve, reject) => {
    calls.push({ path, options, resolve, reject });
  });
  const { state, elements, workspace, listeners } = deviceCardHarness({ request });
  workspace.bindReportRate();
  const first = {
    id: "dev-a", pid: "5174", name: "北通鲲鹏", art: "pad/test",
    input: true, access: "ready"
  };
  const second = { ...first, id: "dev-b", name: "北通鲲鹏 2" };
  state.devices = [first, second];
  state.selectedId = first.id;
  workspace.renderDevices();
  const items = elements.get("deviceList").children.filter(child => child.className === "device-item");
  const cardA = items.find(item => item.dataset.deviceId === "dev-a").querySelector(".device-report-rate");
  const cardB = items.find(item => item.dataset.deviceId === "dev-b").querySelector(".device-report-rate");
  assert.equal(cardA.textContent, "配置档位 · 未读取");

  const loading = workspace.loadReportRate();
  const get = calls.find(call => call.path.includes("/report-rate"));
  assert.match(get.path, /deviceId=dev-a$/);
  get.resolve({ supported: true, rateHz: 1000, message: "A 已确认。" });
  await loading;
  assert.equal(cardA.textContent, "配置档位 · 1000 Hz");
  assert.equal(cardA.dataset.state, "confirmed");
  assert.equal(elements.get("reportRate").disabled, false);

  elements.get("reportRate").value = "500";
  const writing = listeners.change();
  const put = calls.find(call => call.options.method === "PUT");
  assert.ok(put, "the confirmed rate must allow a write");
  put.resolve({ supported: true, rateHz: 500, message: "已保存 500Hz。" });
  await writing;
  assert.equal(cardA.textContent, "配置档位 · 500 Hz");

  calls.length = 0;
  const unknown = workspace.loadReportRate();
  const reread = calls.find(call => call.path.includes("/report-rate"));
  reread.resolve({ supported: true, rateHz: null, message: "暂时读不到。" });
  await unknown;
  assert.equal(cardA.textContent, "配置档位 · 最近确认 500 Hz，当前未知");
  assert.equal(elements.get("reportRate").disabled, true);
  const putsBefore = calls.filter(call => call.options.method === "PUT").length;
  elements.get("reportRate").value = "1000";
  await listeners.change();
  assert.equal(calls.filter(call => call.options.method === "PUT").length, putsBefore,
    "a cached value must not re-enable writing while the current rate is unknown");

  state.selectedId = second.id;
  state.reportRate = null;
  state.reportRateUnknown = false;
  state.reportRateLoading = false;
  workspace.renderDevices();
  assert.equal(cardB.textContent, "配置档位 · 未读取");
  assert.equal(cardA.textContent, "配置档位 · 最近确认 500 Hz，当前未知");
  assert.equal(elements.get("reportRate").disabled, true,
    "switching devices must not unlock writing from the previous device's confirmed value");
});

test("switching devices resets the report rate view but keeps each device's confirmed cache", async () => {
  const { state, calls, elements, workspace } = configurationHarness();
  elements.get("drivers").hidden = false;
  const first = { ...configDevice, id: "dev-a", pid: "5173" };
  const second = { ...configDevice, id: "dev-b", pid: "5174" };
  state.devices = [first, second];
  state.selectedId = first.id;
  const loadFirst = workspace.loadDeviceData(first);
  let rate = calls.find(call => call.path.includes("/report-rate"));
  assert.match(rate.path, /deviceId=dev-a$/);
  rate.resolve({ supported: true, rateHz: 500, message: "A 已确认。" });
  calls.find(call => call.path.endsWith("/profile")).resolve({ data: {}, tag: '"a-profile"' });
  calls.find(call => call.path.endsWith("/presets")).resolve({ data: [], tag: '"a-presets"' });
  calls.find(call => call.path.endsWith("/dualsense")).resolve({
    data: { gains: [1, 1, 1, 1], enabled: [true, true, true, true] }, tag: '"a-ds"'
  });
  await loadFirst;
  await tick();
  assert.equal(state.reportRate.rateHz, 500);
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);

  calls.length = 0;
  const loadSecond = workspace.loadDeviceData(second);
  rate = calls.find(call => call.path.includes("/report-rate"));
  assert.match(rate.path, /deviceId=dev-b$/);
  assert.equal(state.reportRate, null);
  assert.equal(state.reportRateUnknown, false);
  rate.resolve({ supported: true, rateHz: 1000, message: "B 已确认。" });
  calls.find(call => call.path.endsWith("/profile")).resolve({ data: {}, tag: '"b-profile"' });
  calls.find(call => call.path.endsWith("/presets")).resolve({ data: [], tag: '"b-presets"' });
  calls.find(call => call.path.endsWith("/dualsense")).resolve({
    data: { gains: [1, 1, 1, 1], enabled: [true, true, true, true] }, tag: '"b-ds"'
  });
  await loadSecond;
  await tick();
  assert.equal(state.reportRate.rateHz, 1000);
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);
  assert.equal(state.reportRateCache["dev-b"].rateHz, 1000);

  calls.length = 0;
  const loadFirstAgain = workspace.loadDeviceData(first);
  rate = calls.find(call => call.path.includes("/report-rate"));
  rate.resolve({ supported: true, rateHz: null, message: "A 暂时读不到。" });
  calls.find(call => call.path.endsWith("/profile")).resolve({ data: {}, tag: '"a2-profile"' });
  calls.find(call => call.path.endsWith("/presets")).resolve({ data: [], tag: '"a2-presets"' });
  calls.find(call => call.path.endsWith("/dualsense")).resolve({
    data: { gains: [1, 1, 1, 1], enabled: [true, true, true, true] }, tag: '"a2-ds"'
  });
  await loadFirstAgain;
  await tick();
  assert.equal(state.reportRate, null);
  assert.equal(state.reportRateUnknown, true);
  assert.equal(state.reportRateCache["dev-a"].rateHz, 500);
  assert.match(elements.get("reportRateStatus").textContent, /最近确认 500Hz/);
  assert.doesNotMatch(elements.get("reportRateStatus").textContent, /1000Hz/);
});

function configurationHarness() {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) {
      elements.set(id, {
        id, textContent: "", title: "", hidden: false, disabled: false, value: "",
        className: "", dataset: {}, children: [], options: [], type: "", src: "", alt: "",
        checked: false, classList: { toggle() {}, add() {}, remove() {} },
        setAttribute() {}, getAttribute() { return ""; }, removeAttribute() {},
        append(...nodes) { this.children.push(...nodes); },
        prepend(...nodes) { this.children.unshift(...nodes); },
        add(option) { this.options.push(option); },
        replaceChildren() { this.children = []; this.options = []; },
        addEventListener() {}, querySelectorAll() { return []; },
        querySelector() { return element(id + "-child"); },
        cloneNode() { return element(id + "-clone"); }
      });
    }
    return elements.get(id);
  };
  element("drivers").hidden = true;
  const state = {
    devices: [], scanIssue: null, selectedId: "", demo: false, loading: false, saving: false,
    resetting: false, loadRevision: 0, editRevision: 0, profile: null, profileTags: {},
    presets: [], presetTag: null, presetsBusy: false, gainSaving: false, gainEditRevision: null,
    dualSense: null, options: null, optionsTag: '"options"', session: null,
    serviceDisconnected: false, activeDevice: null, inputRates: [], reportRate: null,
    drivers: null, defaultPlayback: undefined, audioProcessId: "", suggestGame: false,
    audioProcessesLoading: false, audioProcessHint: "", mode: "audio", dirty: new Set(),
    channelIndex: 0, busy: false, motorTesting: false
  };
  const calls = [];
  const toasts = [];
  const applied = { profile: 0, dualsense: 0 };
  let created = 0;
  const request = (path, options = {}, includeETag = false) =>
    new Promise((resolve, reject) => calls.push({ path, options, includeETag, resolve, reject }));
  const document = {
    getElementById: element,
    createElement: tag => element(`created-${tag}-${created++}`),
    querySelectorAll: () => [],
    querySelector: () => element("queried"),
    addEventListener() {},
    dispatchEvent() {},
    documentElement: { classList: { toggle() {} } }
  };
  const sandbox = {
    state, $: element, document, request,
    CustomEvent: class {},
    Option: class Option { constructor(text, value) { this.textContent = text; this.value = value; } },
    setTimeout, clearTimeout,
    activeSession: () => false,
    selectedDevice: () => state.devices.find(device => device.id === state.selectedId) || null,
    demoProfile: {},
    toast: (...args) => toasts.push(args),
    cloneProfile: value => JSON.parse(JSON.stringify(value)),
    cloneDualSense: value => JSON.parse(JSON.stringify(value)),
    applyProfileToForm: () => { applied.profile++; },
    applyDualSenseToForm: () => { applied.dualsense++; },
    renderPresets() {}, renderSaveState() {}, renderSession() {}, updateModeAvailability() {},
    refreshAudioProcesses() {}, refreshSetupAudio() {}, renderDsChecks() {}, resetFormatScan() {},
    usesGameAudio: () => false,
    loadOptions: async () => {},
    productImage: () => "", artworkIssue: () => "设备识别异常",
    isFlydigi: () => false,
    hardwareCapabilities,
    mappedInput
  };
  const source = code.replace(/^import .*;/gm, "").replace(/^export /gm, "");
  const workspace = runInContext(
    source + "\n({ refreshDevices, loadDeviceData, retryMissingData })",
    createContext(sandbox), { filename: "workspace.js" });
  return { state, calls, toasts, applied, elements, workspace };
}

const tick = () => new Promise(resolve => setImmediate(resolve));
const configDevice = {
  id: "pad", pid: "5173", name: "Pad", art: "pad/test",
  shoulders: true, direct: true, nativeRhythm: true
};

test("profile without ETag is a load failure and a later revision restores it", async () => {
  const { state, calls, toasts, applied, workspace } = configurationHarness();
  state.devices = [configDevice];
  state.selectedId = configDevice.id;
  const loading = workspace.loadDeviceData(configDevice);
  const profile = calls.find(call => call.path.endsWith("/profile"));
  const presets = calls.find(call => call.path.endsWith("/presets"));
  const dualsense = calls.find(call => call.path.endsWith("/dualsense"));
  assert.ok(profile && presets && dualsense);
  assert.equal(profile.includeETag, true);
  profile.resolve({ data: { audioResponse: "rhythm", kick: 5 }, tag: null });
  presets.resolve({ data: [{ name: "P", settings: {} }], tag: '"presets"' });
  dualsense.resolve({ data: { gains: [1, 1, 1, 1], enabled: [true, true, true, true] }, tag: '"ds"' });
  await loading;
  assert.equal(state.profile, null);
  assert.equal(state.profileTags.audio, undefined);
  assert.equal(state.presetTag, '"presets"');
  assert.match(toasts.at(-1)[0], /配置响应缺少版本标识/);
  assert.equal(applied.profile, 0);

  calls.length = 0;
  const refreshing = workspace.refreshDevices(true);
  const status = calls.find(call => call.path === "/api/status");
  assert.ok(status);
  status.resolve({
    session: { state: "stopped" }, activeDevice: null, inputRates: [], drivers: {},
    keepAwake: {}, version: "test", port: 18821, profileDirectory: "", logDirectory: ""
  });
  await tick();
  const scan = calls.find(call => call.path === "/api/devices?details=true&activity=1");
  assert.ok(scan);
  scan.resolve({ devices: [configDevice], issue: null });
  await tick();
  const retry = calls.find(call => call.path.endsWith("/profile"));
  assert.ok(retry, "refresh must retry the missing profile");
  retry.resolve({ data: { audioResponse: "rhythm", kick: 9 }, tag: '"audio"' });
  await refreshing;
  assert.equal(state.profile.kick, 9);
  assert.equal(state.profileTags.audio, '"audio"');
  assert.equal(applied.profile, 1);
});

test("loadDeviceData records each device's saved source mode and clears stale source undo", async () => {
  const { state, calls, workspace } = configurationHarness();
  const first = { ...configDevice, id: "dev-a", pid: "5173" };
  const second = { ...configDevice, id: "dev-b", pid: "5174" };
  state.devices = [first, second];
  state.selectedId = first.id;
  state.sourceModeUndo = { profile: { sourceMode: "custom" }, dirty: true, deviceId: first.id };
  state.savedSourceModes = {};

  const loadFirst = workspace.loadDeviceData(first);
  calls.find(call => call.path.endsWith("/profile")).resolve({ data: { sourceMode: "pure" }, tag: '"a-profile"' });
  calls.find(call => call.path.endsWith("/presets")).resolve({ data: [], tag: '"a-presets"' });
  calls.find(call => call.path.endsWith("/dualsense")).resolve({
    data: { gains: [1, 1, 1, 1], enabled: [true, true, true, true] }, tag: '"a-ds"'
  });
  await loadFirst;
  assert.equal(state.savedSourceModes["dev-a"], "pure");
  assert.equal(state.sourceModeUndo, null);

  calls.length = 0;
  const loadSecond = workspace.loadDeviceData(second);
  assert.equal(state.savedSourceModes["dev-b"], undefined,
    "the target's saved mode must be unknown until its own profile arrives");
  calls.find(call => call.path.endsWith("/profile")).resolve({ data: { sourceMode: "custom" }, tag: '"b-profile"' });
  calls.find(call => call.path.endsWith("/presets")).resolve({ data: [], tag: '"b-presets"' });
  calls.find(call => call.path.endsWith("/dualsense")).resolve({
    data: { gains: [1, 1, 1, 1], enabled: [true, true, true, true] }, tag: '"b-ds"'
  });
  await loadSecond;
  assert.equal(state.savedSourceModes["dev-a"], "pure");
  assert.equal(state.savedSourceModes["dev-b"], "custom");
  assert.equal(state.profile.sourceMode, "custom");
});

test("retry results do not overwrite a switched device or unsaved edits", async () => {
  const { state, calls, workspace } = configurationHarness();
  const other = { ...configDevice, id: "other" };
  state.devices = [configDevice, other];
  state.selectedId = configDevice.id;
  state.loadRevision = 5;
  state.dualSense = { gains: [1, 1, 1, 1], enabled: [true, true, true, true] };
  state.profileTags.dualsense = '"ds"';
  state.presetTag = '"presets"';
  let retry = workspace.retryMissingData(configDevice);
  let profile = calls.find(call => call.path.endsWith("/profile"));
  state.selectedId = other.id;
  profile.resolve({ data: { kick: 1 }, tag: '"audio"' });
  await retry;
  assert.equal(state.profile, null);
  assert.equal(state.profileTags.audio, undefined);

  state.selectedId = configDevice.id;
  calls.length = 0;
  retry = workspace.retryMissingData(configDevice);
  profile = calls.find(call => call.path.endsWith("/profile"));
  state.dirty.add("audio");
  profile.resolve({ data: { kick: 2 }, tag: '"audio"' });
  await retry;
  assert.equal(state.profile, null);
  assert.equal(state.profileTags.audio, undefined);

  state.dirty.clear();
  calls.length = 0;
  retry = workspace.retryMissingData(configDevice);
  profile = calls.find(call => call.path.endsWith("/profile"));
  profile.resolve({ data: { kick: 3 }, tag: '"audio"' });
  await retry;
  assert.equal(state.profile.kick, 3);
  assert.equal(state.profileTags.audio, '"audio"');
});

test("audio edits do not block DualSense or preset recovery", async () => {
  const { state, calls, applied, workspace } = configurationHarness();
  state.devices = [configDevice];
  state.selectedId = configDevice.id;
  const originalAudio = { audioResponse: "rhythm", kick: 5 };
  state.profile = originalAudio;
  state.dirty.add("audio");
  const retry = workspace.retryMissingData(configDevice);
  const profile = calls.find(call => call.path.endsWith("/profile"));
  const dualsense = calls.find(call => call.path.endsWith("/dualsense"));
  const presets = calls.find(call => call.path.endsWith("/presets"));
  assert.ok(profile && dualsense && presets);
  profile.resolve({ data: { audioResponse: "rhythm", kick: 99 }, tag: '"audio-new"' });
  dualsense.resolve({ data: { gains: [2, 2, 2, 2], enabled: [true, false, true, false] }, tag: '"ds-new"' });
  presets.resolve({ data: [{ name: "恢复", settings: {} }], tag: '"presets-new"' });
  await retry;
  assert.equal(state.profile, originalAudio);
  assert.equal(state.profile.kick, 5);
  assert.equal(state.profileTags.audio, undefined);
  assert.equal(applied.profile, 0);
  assert.deepEqual(state.dualSense, { gains: [2, 2, 2, 2], enabled: [true, false, true, false] });
  assert.equal(state.profileTags.dualsense, '"ds-new"');
  assert.equal(applied.dualsense, 1);
  assert.deepEqual(state.presets, [{ name: "恢复", settings: {} }]);
  assert.equal(state.presetTag, '"presets-new"');
  assert.equal(state.dirty.has("audio"), true);
});

test("DualSense edits do not block audio or preset recovery", async () => {
  const { state, calls, applied, workspace } = configurationHarness();
  state.devices = [configDevice];
  state.selectedId = configDevice.id;
  const originalDualSense = { gains: [3, 3, 3, 3], enabled: [true, true, false, false] };
  state.dualSense = originalDualSense;
  state.dirty.add("dualsense");
  const retry = workspace.retryMissingData(configDevice);
  const profile = calls.find(call => call.path.endsWith("/profile"));
  const dualsense = calls.find(call => call.path.endsWith("/dualsense"));
  const presets = calls.find(call => call.path.endsWith("/presets"));
  assert.ok(profile && dualsense && presets);
  profile.resolve({ data: { audioResponse: "rhythm", kick: 7 }, tag: '"audio-new"' });
  dualsense.resolve({ data: { gains: [9, 9, 9, 9], enabled: [false, false, false, false] }, tag: '"ds-new"' });
  presets.resolve({ data: [{ name: "恢复", settings: {} }], tag: '"presets-new"' });
  await retry;
  assert.equal(state.dualSense, originalDualSense);
  assert.deepEqual(state.dualSense.gains, [3, 3, 3, 3]);
  assert.equal(state.profileTags.dualsense, undefined);
  assert.equal(applied.dualsense, 0);
  assert.deepEqual(state.profile, { audioResponse: "rhythm", kick: 7 });
  assert.equal(state.profileTags.audio, '"audio-new"');
  assert.equal(applied.profile, 1);
  assert.deepEqual(state.presets, [{ name: "恢复", settings: {} }]);
  assert.equal(state.presetTag, '"presets-new"');
  assert.equal(state.dirty.has("dualsense"), true);
});

function statusCatchHarness(session, mode) {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) {
      elements.set(id, {
        id, textContent: "", title: "", hidden: false, disabled: false, value: "",
        className: "", dataset: {}, children: [], options: [], type: "", src: "", alt: "",
        checked: false, style: {}, classList: { toggle() {}, add() {}, remove() {} },
        setAttribute() {}, getAttribute() { return ""; }, removeAttribute() {},
        append() {}, prepend() {}, add() {}, replaceChildren() {},
        addEventListener() {}, querySelectorAll() { return []; }, querySelector() { return null; },
        cloneNode() { return element(id + "-clone"); }
      });
    }
    return elements.get(id);
  };
  element("drivers").hidden = true;
  const calls = [];
  const state = {
    session, mode, serviceDisconnected: false, activeDevice: null, inputRates: [],
    devices: [], dirty: new Set(), loading: false, saving: false, busy: false,
    resetting: false, presetsBusy: false, motorTesting: false, reportRate: null,
    reportRateUnknown: false, reportRateLoading: false, reportRateError: "",
    reportRateWriteError: ""
  };
  const request = (path, options = {}) => new Promise((resolve, reject) => {
    calls.push({ path, options, resolve, reject });
  });
  const sandbox = {
    state, $: element, request,
    document: {
      addEventListener() {}, dispatchEvent() {}, querySelectorAll() { return []; },
      querySelector() { return null; }, getElementById: element,
      createElement: tag => element("created-" + tag),
      documentElement: { classList: { toggle() {} } }
    },
    activeSession: () => false,
    mappedInput,
    selectedDevice: () => null,
    resetFormatScan() {}, renderDsChecks() {}, renderDeviceReadings() {}, renderReportRate() {},
    renderSession(sessionValue) {
      const virtual = state.mode === "dualsense";
      const rateStatus = sessionRateStatus(sessionValue, virtual, state.serviceDisconnected);
      element("refreshRateLabel").textContent = rateStatus.label;
      element("outputRefreshRate").textContent = rateStatus.text;
      element("outputRefreshRate").title = rateStatus.state === "disconnected"
        ? "服务连接中断，无法确认当前会话状态。" : "";
    }
  };
  const source = code.replace(/^import .*;/gm, "").replace(/^export /gm, "");
  const workspace = runInContext(
    source + "\n({ pollStatus })",
    createContext(sandbox), { filename: "workspace.js" });
  return { state, elements, workspace, calls };
}

test("pollStatus catch keeps the session rate label and unit from renderSession", async () => {
  const scenarios = [
    {
      mode: "audio", label: "音频原生触觉指令发送率", unit: "条/秒",
      session: { engine: "Rust · 六通道节奏", state: "running", running: true, outputRefreshRateHz: 22.9 }
    },
    {
      mode: "dualsense", label: "虚拟 DS 报告刷新率", unit: "Hz",
      session: {
        engine: "DualSense 桥接", state: "running", running: true,
        dualSenseStage: "native-ready", virtualReportRateHz: 250
      }
    }
  ];
  for (const scenario of scenarios) {
    const { state, elements, workspace, calls } = statusCatchHarness(scenario.session, scenario.mode);
    const polling = workspace.pollStatus();
    const status = calls.find(call => call.path === "/api/status");
    assert.ok(status, "status poll must issue a request");
    status.reject(new Error("服务不可用"));
    await polling;
    assert.equal(state.serviceDisconnected, true);
    const rate = elements.get("outputRefreshRate");
    assert.equal(rate.textContent, "连接中断");
    assert.notEqual(rate.textContent, "— Hz");
    assert.match(rate.title, /服务连接中断/);
    assert.equal(elements.get("refreshRateLabel").textContent, scenario.label);
    assert.equal(sessionRateStatus(scenario.session, scenario.mode === "dualsense", true).unit, scenario.unit);
    assert.equal(elements.get("serviceState").textContent, "连接中断");
    assert.equal(elements.get("topbarServiceState").textContent, "连接中断");
  }
});
