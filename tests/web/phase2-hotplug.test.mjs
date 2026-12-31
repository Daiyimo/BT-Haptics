// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import { productImage, artworkIssue } from "../../src/BT-Haptics.Web/wwwroot/gamepad-model.js";
import { hardwareCapabilities, mappedInput } from "../../src/BT-Haptics.Web/wwwroot/hardware-capabilities.js";
import { apex as apexCapability, apexMapped, deviceFor, s6 } from "./hardware-capabilities-fixtures.mjs";

const code = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/workspace.js", import.meta.url), "utf8");
const tick = () => new Promise(resolve => setImmediate(resolve));
const profileData = { audioResponse: "rhythm", sourceMode: "custom", kick: 16 };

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

function makeNode(tag, id = "") {
  const node = {
    tagName: String(tag).toUpperCase(), id, hidden: false, disabled: false, checked: false,
    textContent: "", title: "", value: "", className: "", type: "", src: "", alt: "",
    dataset: {}, style: {}, attrs: {}, children: [], options: [], listeners: {},
    classList: classListOf(),
    setAttribute(name, value) { this.attrs[name] = String(value); },
    getAttribute(name) { return this.attrs[name] ?? ""; },
    removeAttribute(name) { delete this.attrs[name]; },
    toggleAttribute(name, force) {
      const on = force === undefined ? !(name in this.attrs) : !!force;
      if (on) this.attrs[name] = ""; else delete this.attrs[name];
      return on;
    },
    append(...nodes) {
      for (const item of nodes) { item.parentElement = this; this.children.push(item); }
    },
    prepend(...nodes) {
      for (const item of nodes.reverse()) { item.parentElement = this; this.children.unshift(item); }
    },
    replaceChildren(...nodes) {
      this.children = [];
      this.options = [];
      this.append(...nodes);
    },
    add(option) { this.options.push(option); },
    addEventListener(type, handler) { (this.listeners[type] ||= []).push(handler); },
    querySelector() { return makeNode("stub"); },
    querySelectorAll() { return []; },
    cloneNode() { return makeNode(tag); }
  };
  return node;
}

function findClass(node, name) {
  if (!node) return null;
  if (String(node.className).split(/\s+/).includes(name)) return node;
  for (const child of node.children || []) {
    const found = findClass(child, name);
    if (found) return found;
  }
  return null;
}

function harness({ confirmResult = false } = {}) {
  const elements = new Map();
  const calls = [];
  const toasts = [];
  const events = [];
  const confirmations = [];
  const element = id => {
    if (!elements.has(id)) elements.set(id, makeNode("div", id));
    return elements.get(id);
  };
  element("drivers").hidden = true;
  const state = {
    devices: [], scanIssue: null, selectedId: "", selectedSnapshot: null, selectedByUser: false,
    demo: false, loading: false, saving: false, resetting: false, presetsBusy: false,
    motorTesting: false, busy: false, loadRevision: 0, editRevision: 0,
    profile: null, profileTags: {}, savedSourceModes: {}, presets: [], presetTag: null,
    dualSense: null, reportRate: null, reportRateCache: {}, reportRateUnknown: false,
    reportRateLoading: false, reportRateError: "", reportRateWriteError: "",
    serviceDisconnected: false, session: null, activeDevice: null, inputRates: [],
    drivers: null, options: null, optionsTag: '"options"', defaultPlayback: undefined,
    audioProcessId: "", suggestGame: false, audioProcessesLoading: false, audioProcessHint: "",
    mode: "audio", dirty: new Set(), sourceModeUndo: null, keepSourceModeUndo: false,
    channelIndex: 0, gainSaving: false, gainEditRevision: null
  };
  const document = {
    getElementById: element,
    createElement: tag => makeNode(tag),
    querySelectorAll: () => [],
    querySelector: () => null,
    addEventListener() {},
    dispatchEvent(event) { events.push(event); },
    documentElement: { classList: classListOf() }
  };
  const request = (path, options = {}, includeETag = false) => {
    let entry;
    const promise = new Promise((resolve, reject) => {
      entry = {
        path, options, includeETag, done: false,
        resolve(value) { entry.done = true; resolve(value); },
        reject(error) { entry.done = true; reject(error); }
      };
      calls.push(entry);
    });
    return promise;
  };
  const sandbox = {
    state, $: element, document, request,
    CustomEvent: class CustomEvent { constructor(type, init = {}) { this.type = type; this.detail = init.detail; } },
    Option: class Option { constructor(text, value) { this.textContent = text; this.value = value; } },
    setTimeout, clearTimeout, AbortController,
    activeSession: () => {
      const session = state.session;
      return !!session && (!["stopped", "error"].includes(session.state) || !!session.workerActive);
    },
    selectedDevice: () => state.devices.find(device => device.id === state.selectedId) || null,
    demoProfile: { audioResponse: "rhythm", sourceMode: "custom" },
    toast: (...args) => toasts.push(args),
    confirm: message => { confirmations.push(message); return confirmResult; },
    cloneProfile: value => JSON.parse(JSON.stringify(value)),
    cloneDualSense: value => JSON.parse(JSON.stringify(value)),
    applyProfileToForm() {}, applyDualSenseToForm() {},
    renderPresets() {}, renderSaveState() {}, renderSession() {}, updateModeAvailability() {},
    refreshAudioProcesses() {}, refreshSetupAudio() {}, renderDsChecks() {}, resetFormatScan() {},
    usesGameAudio: () => false, loadOptions: async () => {},
    productImage, artworkIssue, hardwareCapabilities, mappedInput
  };
  const source = code.replace(/^import .*;/gm, "").replace(/^export /gm, "");
  const workspace = runInContext(source + "\n({ refreshDevices, selectDevice, loadDeviceData, renderDevicePresentation, loadReportRate, bindReportRate, pollStatus })",
    createContext(sandbox), { filename: "workspace.js" });
  return { state, calls, toasts, events, confirmations, elements, element, workspace };
}

function statusReply(session = { state: "stopped" }, activeDevice = null) {
  return {
    session, activeDevice, inputRates: [], drivers: {}, keepAwake: {},
    version: "test", port: 18821, profileDirectory: "", logDirectory: "", configurationWarning: ""
  };
}

test("isolation recovery status survives disconnect and only fresh status clears it", async () => {
  const h = harness();
  const pending = h.workspace.pollStatus();
  h.calls.at(-1).resolve({...statusReply(), isolationRecovery: {
    reason: "隔离记录未通过校验", buildHint: "请使用开启隔离时的原构建"
  }});
  await pending;
  assert.equal(h.element("isolationRecovery").hidden, false);
  assert.equal(h.element("isolationRecoveryReason").textContent, "隔离记录未通过校验");
  assert.equal(h.element("isolationRecoveryBuild").textContent, "请使用开启隔离时的原构建");
  const disconnected = h.workspace.pollStatus();
  h.calls.at(-1).reject(new Error("offline"));
  await disconnected;
  assert.equal(h.element("isolationRecovery").hidden, false);
  const restored = h.workspace.pollStatus();
  h.calls.at(-1).resolve({...statusReply(), isolationRecovery: null});
  await restored;
  assert.equal(h.element("isolationRecovery").hidden, true);
  assert.equal(h.element("isolationRecoveryReason").textContent, "");
  assert.ok(h.calls.every(c => c.path === "/api/status" && !c.options.method));
});

async function resolveDeviceLoads(h, profile = profileData) {
  for (let round = 0; round < 8; round++) {
    let resolved = false;
    for (const call of h.calls.filter(call => !call.done)) {
      if (call.path.endsWith("/profile")) {
        call.resolve({ data: JSON.parse(JSON.stringify(profile)), tag: '"audio"' }); resolved = true;
      } else if (call.path.endsWith("/presets")) {
        call.resolve({ data: [], tag: '"presets"' }); resolved = true;
      } else if (call.path.endsWith("/dualsense")) {
        call.resolve({
          data: { gains: [65, 65, 65, 65], enabled: [true, true, true, true], triggerVibration: false },
          tag: '"ds"'
        }); resolved = true;
      }
    }
    if (!resolved) return;
    await tick();
    await tick();
  }
}

async function driveRefresh(h, promise, devices, options = {}) {
  let settled = false;
  promise.then(() => { settled = true; }, () => { settled = true; });
  for (let round = 0; round < 80 && !settled; round++) {
    const status = h.calls.find(call => !call.done && call.path === "/api/status");
    if (status) status.resolve(statusReply(options.session, options.activeDevice));
    const scan = h.calls.find(call => !call.done && call.path.startsWith("/api/devices?details=true"));
    if (scan) scan.resolve({ devices, issue: options.issue ?? null });
    await resolveDeviceLoads(h, options.profile);
    await tick();
  }
  assert.equal(settled, true, "refreshDevices must settle");
  await promise;
}

const device = (id, pid, overrides = {}) => ({
  id, pid, name: id, modelCode: `KP-${id}`, art: "kunpeng706d.png", input: true, access: "ready",
  channelCount: 6, shoulders: true, direct: true, nativeRhythm: true, sessionAttached: false,
  ...overrides
});

test("initial selection follows capability priority and an active session prefers its real owner", async () => {
  const ready = device("ready", "5174");
  const grip = device("grip", "5175", { access: "grip" });
  const candidate = device("candidate", "5176", { access: "candidate", outputVerified: false });
  const standby = device("standby", "5177", { access: "standby" });
  const first = harness();
  await driveRefresh(first, first.workspace.refreshDevices(null, true), [standby, candidate, grip, ready]);
  assert.equal(first.state.selectedId, ready.id);
  assert.equal(first.state.demo, false);

  const second = harness();
  await driveRefresh(second, second.workspace.refreshDevices(null, true), [standby, candidate]);
  assert.equal(second.state.selectedId, candidate.id);

  const third = harness();
  await driveRefresh(third, third.workspace.refreshDevices(null, true), [standby]);
  assert.equal(third.state.selectedId, standby.id);

  const owner = device("owner", "5178", { access: "standby" });
  const active = harness();
  await driveRefresh(active, active.workspace.refreshDevices(null, true), [ready, owner], {
    session: { state: "running", sessionId: "session-1", engine: "Rust · XInput" },
    activeDevice: { id: owner.id, pid: owner.pid }
  });
  assert.equal(active.state.selectedId, owner.id, "the active session owner wins the first selection");
  assert.equal(active.state.selectedByUser, false);
  assert.ok(active.calls.some(call => call.path === `/api/devices/${owner.pid}/profile`));
});

test("initial empty scan loads offline demo once and preserves local tuning", async () => {
  const h = harness();
  await driveRefresh(h, h.workspace.refreshDevices(null, true), []);
  assert.equal(h.state.demo, true);
  assert.equal(h.state.selectedId, "");
  assert.equal(h.state.profile.sourceMode, "custom");
  assert.equal(h.state.dualSense.gains.length, 4);
  const revision = h.state.loadRevision;
  const localProfile = h.state.profile;
  h.state.profile.gripGain = 23;
  await driveRefresh(h, h.workspace.refreshDevices(null, true), []);
  assert.equal(h.state.loadRevision, revision);
  assert.equal(h.state.profile, localProfile);
  assert.equal(h.state.profile.gripGain, 23);
  assert.ok(!h.calls.some(call => /\/api\/devices\/[^/]+\/(profile|dualsense|presets)/.test(call.path)));
});

test("background scans update the physical list without waking activity or discarding a dirty draft", async () => {
  const h = harness();
  const selected = device("selected", "5174");
  const owner = device("owner", "5175");
  h.state.devices = [selected];
  h.state.selectedId = selected.id;
  h.state.profile = { ...profileData, kick: 77 };
  h.state.profileTags = { audio: '"audio"', dualsense: '"ds"' };
  h.state.presetTag = '"presets"';
  h.state.dirty.add("audio");
  h.state.session = { state: "running", sessionId: "session-1", engine: "Rust · XInput" };
  h.state.activeDevice = { id: owner.id };
  const before = h.state.profile;
  const refresh = h.workspace.refreshDevices(null, true, false);
  assert.equal(h.element("refreshDevices").disabled, true, "refresh must hold its busy lock");
  const duplicate = h.workspace.refreshDevices(null, true);
  await duplicate;
  await driveRefresh(h, refresh, [selected, owner], {
    session: h.state.session, activeDevice: h.state.activeDevice
  });
  const scan = h.calls.find(call => call.path.startsWith("/api/devices?details=true"));
  assert.ok(scan);
  assert.doesNotMatch(scan.path, /activity=1/);
  assert.deepEqual(h.state.devices.map(item => item.id), [selected.id, owner.id]);
  assert.equal(h.state.selectedId, selected.id);
  assert.equal(h.state.profile, before);
  assert.equal(h.state.profile.kick, 77);
  assert.equal(h.state.dirty.has("audio"), true);
  assert.equal(h.calls.filter(call => call.path === "/api/status").length, 1,
    "a concurrent background refresh must not start a second scan");
  assert.equal(h.calls.some(call => call.path.startsWith("/api/devices/")), false,
    "a dirty draft or active owner must not trigger a device reload or write");
  assert.equal(h.element("refreshDevices").disabled, false);
  assert.equal(h.element("setupRefresh").disabled, false);
});

test("unchanged scans retain SN rows and explicit reading of a nonselected live device", async () => {
  const h = harness();
  const a = device("dev-a", "5173");
  const b = device("dev-b", "5174");
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [a, b]);
  const rows = h.element("deviceList").children.slice();
  const button = findClass(rows[1], "serial-link");
  const row = button.parentElement;
  row.isConnected = true;
  assert.equal(h.state.selectedId, a.id);
  const loading = button.onclick();
  const request = h.calls.find(call => call.path === "/api/devices/dev-b/serial");
  assert.ok(request);
  request.resolve({serial:"SIM-TWO"});
  await loading;
  assert.match(row.children[0].textContent, /SIM-TWO/);
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [{...a}, {...b}]);
  assert.equal(h.element("deviceList").children[1], rows[1]);
  assert.match(row.children[0].textContent, /SIM-TWO/);
  assert.equal(h.state.selectedId, a.id);
  await button.onclick();
  assert.doesNotMatch(row.children[0].textContent, /SIM-TWO/);
  const changed = {...b, dsBridge:{version:1, policy:"S6", eligible:false}};
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [a, changed]);
  assert.notEqual(h.element("deviceList").children[1], rows[1], "changed bridge capability must refresh");
  const afterBridge = h.element("deviceList").children[1];
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [a, {...changed, vendorId:"37D7"}]);
  assert.notEqual(h.element("deviceList").children[1], afterBridge, "changed identity must refresh");
});

test("explicit selection keeps the unsaved-edit confirmation and preserves the user's choice", async () => {
  const h = harness({ confirmResult: false });
  const a = device("dev-a", "5174");
  const b = device("dev-b", "5175");
  h.state.devices = [a, b];
  h.state.selectedId = a.id;
  h.state.profile = { ...profileData, kick: 31 };
  h.state.profileTags = { audio: '"audio"', dualsense: '"ds"' };
  h.state.presetTag = '"presets"';
  h.state.dirty.add("audio");
  const before = h.state.profile;
  await h.workspace.selectDevice(b);
  assert.equal(h.state.selectedId, a.id);
  assert.equal(h.state.profile, before);
  assert.equal(h.state.dirty.has("audio"), true);
  assert.match(h.confirmations.at(-1), /切换设备会放弃当前未保存的修改/);
  assert.equal(h.calls.some(call => call.path.startsWith("/api/devices/")), false);

  const accepting = harness({ confirmResult: true });
  accepting.state.devices = [a, b];
  accepting.state.selectedId = a.id;
  accepting.state.profile = { ...profileData, kick: 31 };
  accepting.state.profileTags = { audio: '"audio"', dualsense: '"ds"' };
  accepting.state.presetTag = '"presets"';
  accepting.state.dirty.add("audio");
  const choosing = accepting.workspace.selectDevice(b);
  await resolveDeviceLoads(accepting, { ...profileData, kick: 45 });
  await choosing;
  assert.equal(accepting.state.selectedId, b.id);
  assert.equal(accepting.state.selectedByUser, true);
  assert.equal(accepting.state.profile.kick, 45);
  assert.equal(accepting.state.dirty.size, 0);

  // Browsing another device during an active session must not let the owner
  // steal the selection or its draft.
  accepting.state.session = { state: "running", sessionId: "session-1", engine: "Rust · XInput" };
  accepting.state.activeDevice = { id: a.id };
  accepting.state.dirty.add("audio");
  const draft = accepting.state.profile;
  await driveRefresh(accepting, accepting.workspace.refreshDevices(null, true), [a, b], {
    session: accepting.state.session, activeDevice: accepting.state.activeDevice
  });
  assert.equal(accepting.state.selectedId, b.id);
  assert.equal(accepting.state.profile, draft);
  assert.equal(accepting.state.dirty.has("audio"), true);
});

test("a disconnected target becomes a display-only snapshot and blocks physical actions until the same ID returns", async () => {
  const h = harness();
  const a = device("dev-a", "5174");
  const b = device("dev-b", "5175");
  h.state.devices = [a];
  const loading = h.workspace.loadDeviceData(a);
  await resolveDeviceLoads(h);
  await loading;
  h.state.profile = { ...profileData, kick: 63 };
  h.state.dirty.add("audio");
  h.workspace.bindReportRate();
  h.state.reportRate = { supported: true, rateHz: 500 };
  h.state.reportRateCache = { [a.id]: { rateHz: 500, verifiedAt: 1 } };
  h.element("reportRate").value = "1000";
  const serialButton = findClass(h.element("deviceList"), "serial-link");
  assert.ok(serialButton, "the rendered device row must have a real serial handler");
  const before = h.state.profile;
  const beforeCalls = h.calls.length;
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [b]);
  assert.deepEqual(h.state.devices.map(item => item.id), [b.id]);
  assert.equal(h.state.selectedId, a.id);
  assert.equal(h.state.selectedSnapshot.id, a.id);
  assert.equal(h.state.demo, false);
  assert.equal(h.state.profile, before);
  assert.equal(h.state.profile.kick, 63);
  assert.equal(h.state.dirty.has("audio"), true);
  assert.equal(h.state.reportRate, null);
  assert.equal(h.state.selectedByUser, false);
  assert.equal(h.events.at(-1).type, "bth:device");
  assert.equal(h.events.at(-1).detail, null, "a snapshot must never be sent as a physical target");
  assert.equal(h.element("deviceSnapshotNotice").hidden, false);
  assert.match(h.element("deviceSnapshotNotice").textContent, /已断开.*已保留草稿/);
  assert.match(h.element("deviceSnapshotNotice").textContent, /保存|复位|预设|启动|测试/);
  assert.equal(h.element("liveProduct").classList.contains("snapshot"), true);
  assert.equal(h.calls.slice(beforeCalls).some(call => call.path.startsWith("/api/devices/")), false);

  await serialButton.onclick();
  assert.equal(h.calls.some(call => /\/serial(?:\?|$)/.test(call.path)), false);
  for (const handler of h.element("reportRate").listeners.change || []) await handler();
  assert.equal(h.calls.some(call => /\/report-rate/.test(call.path)), false);
  await h.workspace.loadReportRate(a);
  assert.equal(h.calls.some(call => /\/report-rate/.test(call.path)), false);
  assert.match(h.element("reportRateStatus").textContent, /设备已断开/);

  const afterDisconnect = h.calls.length;
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [a]);
  assert.equal(h.state.selectedId, a.id);
  assert.equal(h.state.selectedSnapshot, null);
  assert.equal(h.state.demo, false);
  assert.equal(h.state.profile, before);
  assert.equal(h.state.dirty.has("audio"), true);
  assert.equal(h.events.at(-1).type, "bth:device");
  assert.equal(h.events.at(-1).detail?.id, a.id);
  assert.equal(h.calls.slice(afterDisconnect).some(call => call.path.startsWith("/api/devices/")), false,
    "same-ID reconnect restores the draft without an automatic write or reload");
  assert.equal(h.calls.slice(afterDisconnect).some(call => call.options?.method && call.options.method !== "GET"), false);
});

test("stale scan and load responses cannot overwrite a newer selection or revision", async () => {
  const h = harness();
  const a = device("dev-a", "5174");
  const b = device("dev-b", "5175");
  h.state.devices = [a];
  h.state.selectedId = a.id;
  const refresh = h.workspace.refreshDevices(null, true);
  await tick();
  const status = h.calls.find(call => !call.done && call.path === "/api/status");
  assert.ok(status);
  status.resolve(statusReply());
  await tick();
  const scan = h.calls.find(call => !call.done && call.path.startsWith("/api/devices?details=true"));
  assert.ok(scan);
  h.state.loadRevision++;
  scan.resolve({ devices: [a, b], issue: null });
  await refresh;
  assert.deepEqual(h.state.devices.map(item => item.id), [a.id]);
  assert.equal(h.state.selectedId, a.id);
  assert.equal(h.element("refreshDevices").disabled, false);

  const loads = harness();
  loads.state.devices = [a, b];
  loads.state.selectedId = a.id;
  const first = loads.workspace.loadDeviceData(a);
  const firstProfile = loads.calls.find(call => !call.done && call.path === `/api/devices/${a.pid}/profile`);
  assert.ok(firstProfile);
  const second = loads.workspace.loadDeviceData(b);
  for (const call of loads.calls.filter(call => !call.done && call.path.startsWith(`/api/devices/${a.pid}/`))) {
    if (call.path.endsWith("/profile")) call.resolve({ data: { ...profileData, kick: 1 }, tag: '"a"' });
    else if (call.path.endsWith("/presets")) call.resolve({ data: [], tag: '"a-p"' });
    else if (call.path.endsWith("/dualsense")) call.resolve({ data: { gains: [1, 1, 1, 1], enabled: [true, true, true, true] }, tag: '"a-d"' });
  }
  await tick();
  await resolveDeviceLoads(loads, { ...profileData, kick: 2 });
  await Promise.all([first, second]);
  assert.equal(loads.state.selectedId, b.id);
  assert.equal(loads.state.profile.kick, 2, "the latest device load must win");
});

test("preferred device treats a readonly observed Flydigi as an observation candidate", async () => {
  const h = harness();
  const standby = device("standby", "5177", { access: "standby" });
  const apex = device("apex", "2501", {
    name: "飞智八爪鱼5（APEX 5）", modelCode: "APEX5", art: "flydigi/apex5-generic",
    brand: "flydigi", provider: "flydigi", access: "readonly", input: true,
    candidate: true, outputVerified: false, nativeButtons: false
  });
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [standby, apex]);
  assert.equal(h.state.selectedId, apex.id);
  assert.equal(h.state.selectedByUser, false);
});

test("preferred device can choose verified mapped IG00 evidence without a slot observation", async () => {
  const h = harness();
  const standby = device("standby", "5177", { access: "standby" });
  const apex = deviceFor(apexMapped(), {
    id: "apex-mapped", name: "飞智 APEX 5", art: "flydigi/apex5-generic"
  });
  assert.equal(apex.input, false);
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [standby, apex]);
  assert.equal(h.state.selectedId, apex.id);
  assert.equal(h.state.selectedByUser, false);
});

test("real capability DTO ready and grip devices outrank an observed Flydigi", async () => {
  const ready = deviceFor(s6(), { id: "s6", name: "北通 S6", art: "kunpeng706d.png" });
  const gripDto = s6();
  gripDto.evidence = { ...gripDto.evidence, directControl: false };
  gripDto.output = { ...gripDto.output, applicationEligible: false };
  const grip = deviceFor(gripDto, { id: "grip", name: "北通握把", art: "pad/5149" });
  const apex = deviceFor(apexCapability(), { id: "apex", name: "飞智 APEX 5", art: "flydigi/apex5-generic" });
  const first = harness();
  await driveRefresh(first, first.workspace.refreshDevices(null, true), [apex, ready]);
  assert.equal(first.state.selectedId, ready.id);
  const second = harness();
  await driveRefresh(second, second.workspace.refreshDevices(null, true), [apex, grip]);
  assert.equal(second.state.selectedId, grip.id);
});

test("a clean automatic selection may follow another online device after disconnect", async () => {
  const h = harness();
  const a = device("dev-a", "5174");
  const b = device("dev-b", "5175", { access: "grip" });
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [a]);
  assert.equal(h.state.selectedId, a.id);
  assert.equal(h.state.selectedByUser, false);
  const before = h.calls.length;
  await driveRefresh(h, h.workspace.refreshDevices(null, true), [b]);
  assert.equal(h.state.selectedId, b.id);
  assert.equal(h.state.selectedSnapshot, null);
  assert.equal(h.state.selectedByUser, false);
  assert.equal(h.state.demo, false);
  assert.equal(h.events.at(-1).type, "bth:device");
  assert.equal(h.events.at(-1).detail?.id, b.id);
  const scan = h.calls.slice(before).find(call => call.path.startsWith("/api/devices?details=true"));
  assert.ok(scan);
  assert.doesNotMatch(scan.path, /activity=1/);
  assert.equal(h.calls.slice(before).some(call => call.options?.method && call.options.method !== "GET"), false);
});

test("manual, dirty and active-owner selections keep the disconnected snapshot", async () => {
  const manual = harness();
  const a = device("dev-a", "5174");
  const b = device("dev-b", "5175");
  await driveRefresh(manual, manual.workspace.refreshDevices(null, true), [a, b]);
  const choosing = manual.workspace.selectDevice(b);
  await resolveDeviceLoads(manual);
  await choosing;
  assert.equal(manual.state.selectedId, b.id);
  assert.equal(manual.state.selectedByUser, true);
  await driveRefresh(manual, manual.workspace.refreshDevices(null, true), [a]);
  assert.equal(manual.state.selectedId, b.id);
  assert.equal(manual.state.selectedSnapshot?.id, b.id);
  assert.equal(manual.state.demo, false);
  assert.equal(manual.state.devices.some(item => item.id === b.id), false);

  const dirty = harness();
  await driveRefresh(dirty, dirty.workspace.refreshDevices(null, true), [a]);
  dirty.state.profile = { ...profileData, kick: 77 };
  dirty.state.dirty.add("audio");
  const draft = dirty.state.profile;
  await driveRefresh(dirty, dirty.workspace.refreshDevices(null, true), [b]);
  assert.equal(dirty.state.selectedId, a.id);
  assert.equal(dirty.state.selectedSnapshot?.id, a.id);
  assert.equal(dirty.state.profile, draft);
  assert.equal(dirty.state.profile.kick, 77);
  assert.equal(dirty.state.dirty.has("audio"), true);
  assert.equal(dirty.state.demo, false);

  const active = harness();
  const owner = device("owner", "5178");
  const other = device("other", "5179");
  const session = { state: "running", sessionId: "session-1", engine: "Rust · XInput" };
  const activeDevice = { id: owner.id, pid: owner.pid };
  await driveRefresh(active, active.workspace.refreshDevices(null, true), [owner], { session, activeDevice });
  assert.equal(active.state.selectedId, owner.id);
  assert.equal(active.state.selectedByUser, false);
  await driveRefresh(active, active.workspace.refreshDevices(null, true), [other], { session, activeDevice });
  assert.equal(active.state.selectedId, owner.id);
  assert.equal(active.state.selectedSnapshot?.id, owner.id);
  assert.equal(active.state.demo, false);
});

test("snapshot notice is exposed as a polite status region", () => {
  const html = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/index.html", import.meta.url), "utf8");
  assert.match(html, /id="deviceSnapshotNotice"[^>]*role="status"[^>]*aria-live="polite"[^>]*hidden/);
});
