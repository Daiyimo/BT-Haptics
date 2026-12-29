// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";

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
  assert.match(code, /JSON\.stringify\(d\.dsBridge\) === JSON\.stringify\(previousDevices\[i\]\.dsBridge\)/);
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

function reportRateHarness() {
  const calls = [];
  const toasts = [];
  const listeners = {};
  const elements = new Map();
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
    reportRate: { supported: true, rateHz: 500 }
  };
  const sandbox = {
    state, $: element, activeSession: () => false,
    selectedDevice: () => ({ id: state.selectedId, pid: "5173" }),
    CustomEvent: class {},
    document: { addEventListener() {}, dispatchEvent() {}, querySelectorAll: () => [] },
    resetFormatScan() {}, renderSession() {}, renderDsChecks() {},
    request(path, options = {}) {
      return new Promise((resolve, reject) => calls.push({ path, options, resolve, reject }));
    },
    toast: (...args) => toasts.push(args)
  };
  const source = code.replace(/^import .*;/gm, "").replace(/^export /gm, "");
  const workspace = runInContext(source + "\n({ bindReportRate, loadReportRate, pollStatus })",
    createContext(sandbox), { filename: "workspace.js" });
  workspace.bindReportRate();
  return { state, calls, toasts, elements, listeners, workspace };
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
  const get = calls.find(call => call.path.includes("/report-rate") && call.options.method === undefined);
  assert.ok(get, "a failed write must reload the current device after unlocking");
  assert.match(get.path, /deviceId=dev-a$/);
  assert.equal(toasts[0][0], "写入失败");
  get.resolve({ supported: true, rateHz: 500, message: "已恢复 500Hz。" });
  await writing;
  assert.deepEqual(state.reportRate, { supported: true, rateHz: 500, message: "已恢复 500Hz。" });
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
    productImage: () => ""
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
  const scan = calls.find(call => call.path === "/api/devices?details=true");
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
