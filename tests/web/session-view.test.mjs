// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setApiToken } from "../../src/BT-Haptics.Web/wwwroot/api.js";
import { diagnosticsV1Summary, lightbarLabel, refreshAudioProcesses } from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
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
    audioProcessesLoading: state.audioProcessesLoading, audioProcessHint: state.audioProcessHint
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
    assert.deepEqual(select.children.map(option => option.text), ["请选择游戏进程", "新进程 · PID 2"]);
    assert.equal(state.audioProcessesLoading, false);
    assert.equal(state.audioProcessHint, "播放游戏声音后可在列表中找到它。");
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
  const device = { shoulders: true, direct: true };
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
    refreshOutputIssue({});
    assert.equal(form.audioOutputIssue.hidden, false);
    form.gripEnabled.checked = true;
    form.gripSource.value = "audio";
    refreshOutputIssue({});
    assert.equal(form.audioOutputIssue.hidden, true);
    assert.equal(form.restoreAudioGrip.hidden, true);
    assert.equal(state.profile.grip, false);
  } finally {
    delete globalThis.document;
    state.profile = saved;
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
