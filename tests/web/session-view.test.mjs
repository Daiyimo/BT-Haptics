// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { setApiToken } from "../../src/BT-Haptics.Web/wwwroot/api.js";
import { refreshAudioProcesses } from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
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
