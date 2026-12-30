// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setApiToken } from "../../src/BT-Haptics.Web/wwwroot/api.js";
import { diagnosticsV1Summary, lightbarLabel, refreshAudioProcesses, sessionRateStatus } from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import { dsInputStatus } from "../../src/BT-Haptics.Web/wwwroot/dualsense.js";
import { outputIssue, refreshOutputIssue } from "../../src/BT-Haptics.Web/wwwroot/audio-controls.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";

test("stale audio process responses do not overwrite the latest request", async () => {
  const select = {
    children: [], value: "",
    replaceChildren(...items) { this.children = items; },
    add(item) { this.children.push(item); }
  };
  const elements = new Map([
    ["workspace", { hidden: false }],
    ["audioResponse", { value: "adaptive" }],
    ["setupAudioProcess", select]
  ]);
  const saved = {
    session: state.session, mode: state.mode, profile: state.profile, selectedId: state.selectedId,
    loadRevision: state.loadRevision, audioProcessId: state.audioProcessId, suggestGame: state.suggestGame,
    audioProcessesLoading: state.audioProcessesLoading, audioProcessHint: state.audioProcessHint, catalogMatchAllowed:state.catalogMatchAllowed
  };
  const originalFetch = globalThis.fetch;
  const pending = [];
  globalThis.Option = class { constructor(text, value) { this.text = text; this.value = value; } };
  globalThis.document = { hidden: false, getElementById: id => elements.get(id) ?? {} };
  globalThis.fetch = (path, options) => new Promise((resolve, reject) => pending.push({ path, options, resolve, reject }));
  setApiToken("test-token");
  state.session = null;
  state.mode = "audio";
  state.profile = { audioResponse: "adaptive", gamePreset: null };
  state.selectedId = "dev-a";
  state.loadRevision = 7;
  state.audioProcessId = "";
  state.suggestGame = false;
  state.catalogMatchAllowed = false;
  state.audioProcessesLoading = false;
  state.audioProcessHint = "";
  try {
    const older = refreshAudioProcesses();
    const newer = refreshAudioProcesses();
    assert.equal(pending.length, 2, "both refreshes must issue a request");
    pending[1].resolve(new Response(JSON.stringify([{ id: "new:2", pid: 2, name: "新进程" }]), {
      status: 200, headers: { "content-type": "application/json" }
    }));
    await newer;
    pending[0].resolve(new Response(JSON.stringify([{ id: "old:1", pid: 1, name: "旧进程" }]), {
      status: 200, headers: { "content-type": "application/json" }
    }));
    await older;
    assert.deepEqual(select.children.map(option => option.text), ["请选择游戏或音频播放器进程", "新进程 · PID 2"]);
    assert.equal(state.audioProcessesLoading, false);
    assert.equal(state.audioProcessHint, "播放游戏或音乐后选择对应进程；其他应用声音不会被采集。");
  } finally {
    globalThis.fetch = originalFetch;
    delete globalThis.document;
    delete globalThis.Option;
    setApiToken("");
    Object.assign(state, saved);
  }
});

test("lightbar labels distinguish request colors, black, release and missing data", () => {
  assert.equal(lightbarLabel(null), null);
  assert.deepEqual(lightbarLabel({ state: "rgb", r: 12, g: 34, b: 56 }),
    { css: "rgb(12, 34, 56)", text: "主机请求色 · RGB 12,34,56" });
  assert.equal(lightbarLabel({ state: "black", r: 0, g: 0, b: 0 }).text, "主机请求色 · 黑色（关闭灯条）");
  assert.ok(lightbarLabel({ state: "released" }).text.includes("已释放控制权"));
  assert.ok(lightbarLabel({ state: "none" }).text.includes("待确认"));
  assert.equal(lightbarLabel({ state: "bogus" }), null);
});

test("layered diagnostics keep missing layers pending and use the input chain for DS", () => {
  const audio = diagnosticsV1Summary({ layers: { audioIn: { state: "observed", count: 3 } } }, false);
  assert.equal(audio.find(row => row.layer === "audioIn").label, "已观测 3 次");
  for (const row of audio.filter(row => row.layer !== "audioIn")) {
    assert.equal(row.state, "pending");
    assert.equal(row.label, "待确认");
  }
  const input = diagnosticsV1Summary({ layers: {} }, true);
  assert.deepEqual(input.map(row => row.layer), ["physical", "mapped", "submitted", "virtualObserved", "gameAction"]);
  assert.ok(input.every(row => row.state === "pending" && row.label === "待确认"));
  assert.equal(diagnosticsV1Summary(null, false)[0].state, "pending");
  const failed = diagnosticsV1Summary({ layers: { writeOk: { state: "failed", count: 1, failed: 2 } } }, false);
  const write = failed.find(row => row.layer === "writeOk");
  assert.equal(write.state, "failed");
  assert.equal(write.label, "检测到异常 2 次");
});

test("silent audio profiles report a reason and do not auto-enable channels", () => {
  const device = { access: "ready", input: true, shoulders: true, direct: true };
  assert.match(outputIssue({ audioResponse: "rhythm", shoulder: false, grip: false, trigger: false }, device), /没有启用的音频触觉输出通道/);
  assert.equal(outputIssue({ audioResponse: "continuous", grip: true, audioGrip: true }, device), "");
  assert.equal(outputIssue({ audioResponse: "rhythm", grip: true, audioGrip: false, shoulder: false, trigger: false }, device) === "", false);
});

test("restoring the grip hides the warning before saving the profile", () => {
  const saved = state.profile;
  const form = { audioResponse: { value: "rhythm" }, gripEnabled: { checked: false },
    gripSource: { value: "native" }, shoulderEnabled: {}, triggerEnabled: {},
    audioOutputIssue: {}, restoreAudioGrip: {} };
  state.profile = { audioResponse: "rhythm", grip: false, audioGrip: false };
  globalThis.document = { getElementById: id => form[id] };
  try {
    refreshOutputIssue({ access: "ready", input: true });
    assert.equal(form.audioOutputIssue.hidden, false);
    form.gripEnabled.checked = true;
    form.gripSource.value = "audio";
    refreshOutputIssue({ access: "ready", input: true });
    assert.equal(form.audioOutputIssue.hidden, true);
    assert.equal(form.restoreAudioGrip.hidden, true);
    assert.equal(state.profile.grip, false);
  } finally {
    delete globalThis.document;
    state.profile = saved;
  }
});

test("the restore-grip shortcut is disabled in pure mode, including a saved pure target", () => {
  const savedProfile = state.profile;
  const savedModes = state.savedSourceModes;
  const form = { audioResponse: { value: "rhythm" }, gripEnabled: { checked: false },
    gripSource: { value: "native" }, shoulderEnabled: {}, triggerEnabled: {},
    audioOutputIssue: {}, restoreAudioGrip: {} };
  globalThis.document = { getElementById: id => form[id] };
  try {
    state.savedSourceModes = { dev: "custom" };
    state.profile = { audioResponse: "rhythm", grip: false, audioGrip: false, sourceMode: "pure" };
    refreshOutputIssue({ id: "dev" });
    assert.equal(form.restoreAudioGrip.hidden, false);
    assert.equal(form.restoreAudioGrip.disabled, true);
    assert.match(form.restoreAudioGrip.title, /来源模式/);

    // The saved profile still owns pure while the form has unsaved edits.
    state.savedSourceModes.dev = "pure";
    state.profile = { audioResponse: "rhythm", grip: false, audioGrip: false, sourceMode: "custom" };
    refreshOutputIssue({ id: "dev" });
    assert.equal(form.restoreAudioGrip.disabled, true);

    state.savedSourceModes.dev = "custom";
    refreshOutputIssue({ id: "dev" });
    assert.equal(form.restoreAudioGrip.disabled, false);
    assert.equal(form.restoreAudioGrip.title, "");
  } finally {
    delete globalThis.document;
    state.profile = savedProfile;
    state.savedSourceModes = savedModes;
  }
});

test("terminal diagnostics keep the export panel available after a session stops", () => {
  const source = readFileSync(
    new URL("../../src/BT-Haptics.Web/wwwroot/session-view.js", import.meta.url),
    "utf8"
  );
  const start = source.indexOf("function renderDiagnosticsV1(");
  const end = source.indexOf("function renderDiagnostics(", start);
  const panel = source.slice(start, end);
  assert.match(panel, /panel\.hidden = !data \|\| state\.serviceDisconnected;/);
  assert.doesNotMatch(panel, /activeSession|session\.running|session\.state/);
});

test("session rates use the right label and unit for each engine", () => {
  const audio = sessionRateStatus({
    engine: "Rust · 六通道节奏", state: "running", running: true, outputRefreshRateHz: 22.9
  }, false);
  assert.equal(audio.label, "音频原生触觉指令发送率");
  assert.equal(audio.unit, "条/秒");
  assert.equal(audio.state, "valid");
  assert.equal(audio.text, "22.9 条/秒");

  const adaptive = sessionRateStatus({
    engine: "Rust · 自适应游戏触觉", state: "running", running: true, outputRefreshRateHz: 0
  }, false);
  assert.equal(adaptive.text, "0.0 条/秒");
  assert.equal(adaptive.state, "valid");

  for (const engine of ["Rust · FH5 遥测", "Rust · XInput"]) {
    const other = sessionRateStatus({
      engine, state: "running", running: true, outputRefreshRateHz: 8
    }, false);
    assert.equal(other.label, "触觉输出刷新率", engine);
    assert.equal(other.unit, "Hz", engine);
    assert.equal(other.text, "8.0 Hz", engine);
  }

  const virtual = sessionRateStatus({
    engine: "DualSense 桥接", state: "running", running: true,
    dualSenseStage: "native-ready", virtualReportRateHz: 250
  }, true);
  assert.equal(virtual.label, "虚拟 DS 报告刷新率");
  assert.equal(virtual.unit, "Hz");
  assert.equal(virtual.text, "250.0 Hz");

  const virtualZero = sessionRateStatus({
    engine: "DualSense 桥接", state: "running", running: true,
    dualSenseStage: "native-ready", virtualReportRateHz: 0
  }, true);
  assert.equal(virtualZero.state, "valid");
  assert.equal(virtualZero.text, "0.0 Hz");
});

test("session rate states distinguish idle, starting, waiting and disconnected", () => {
  const base = { engine: "Rust · 四通道节奏", state: "running", running: true };
  assert.equal(sessionRateStatus({ ...base, state: "stopped", running: false, outputRefreshRateHz: 12 }, false).state, "idle");
  assert.equal(sessionRateStatus({ ...base, state: "starting", running: false, outputRefreshRateHz: 12 }, false).text, "测量中…");
  assert.equal(sessionRateStatus({ ...base, outputRefreshRateHz: null }, false).text, "等待数据");
  assert.equal(sessionRateStatus({ ...base, outputRefreshRateHz: undefined }, false).state, "waiting");
  assert.equal(sessionRateStatus({ ...base, outputRefreshRateHz: 12 }, false, true).text, "连接中断");
  assert.equal(sessionRateStatus({
    engine: "DualSense 桥接", state: "running", running: true,
    dualSenseStage: "native-starting", virtualReportRateHz: 250
  }, true).state, "waiting");
});

test("DS input check treats a measured zero as a valid report rate", () => {
  const saved = state.serviceDisconnected;
  const ready = {
    engine: "DualSense 桥接", state: "running", running: true, dualSenseStage: "native-ready"
  };
  try {
    state.serviceDisconnected = false;
    assert.equal(dsInputStatus({ ...ready, virtualReportRateHz: 0 }), "桥接写入 0.0 Hz，未验证游戏是否收到");
    assert.equal(dsInputStatus({ ...ready, virtualReportRateHz: 250 }), "桥接写入 250.0 Hz，未验证游戏是否收到");
    assert.equal(dsInputStatus({ ...ready, virtualReportRateHz: null }), "等待报告刷新率");
    assert.equal(dsInputStatus({ ...ready, state: "starting", running: false }), "测量中…");
    assert.equal(dsInputStatus({ ...ready, state: "stopped", running: false }), "尚未启动 DS 桥接");
    assert.equal(dsInputStatus({ ...ready, dualSenseStage: "native-starting" }), "等待报告刷新率");
    state.serviceDisconnected = true;
    assert.equal(dsInputStatus({ ...ready, virtualReportRateHz: 250 }), "服务连接中断");
  } finally {
    state.serviceDisconnected = saved;
  }
});
