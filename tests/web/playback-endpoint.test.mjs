// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { buildGameProfile, gameMixes, gameLevels } from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
import { applyReplacementSourceMode } from "../../src/BT-Haptics.Web/wwwroot/source-modes.js";
import * as sessionView from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { setApiToken } from "../../src/BT-Haptics.Web/wwwroot/api.js";

const originalDocument = globalThis.document;

const device = {
  id: "pad", brand: "beitong", provider: "beitong", nativeRhythm: true, direct: true,
  shoulders: true, forceTriggers: true, input: true, linear: false,
  hardwareCapabilities: { version: 1, model: { brand: "beitong", code: "KP70C", policy: "S6" },
    evidence: { physicalDevice: "present", receiver: "present", controllerConnection: "confirmed", inputObserved: true, directControl: true, sessionAttached: false, hardwareVerified: false },
    controls: { shoulders: true, grips: true, triggers: true, force: true } }
};

function installForm(overrides = {}) {
  const elements = {
    audioResponse: { value: "adaptive" },
    gripEnabled: { checked: false },
    gripSource: { value: "audio" },
    flydigiInputSource: { value: "process" },
    setupSystemAudio: { checked: true },
    workspace: { hidden: false },
    ...overrides
  };
  globalThis.document = { hidden: false, getElementById: id => elements[id] ?? {} };
  return elements;
}

function withState(values, run) {
  const saved = {};
  for (const key of Object.keys(values)) { saved[key] = state[key]; state[key] = values[key]; }
  try { return run(); } finally {
    Object.assign(state, saved);
    if (originalDocument === undefined) delete globalThis.document; else globalThis.document = originalDocument;
  }
}

test("a game preset keeps the explicitly chosen playback source instead of forcing a process", () => {
  const current = { audioResponse: "continuous", audioSourceExplicit: true, grip: true, audioGrip: true };
  const settings = buildGameProfile(gameMixes[0], gameLevels(gameMixes[0]), current, device);
  assert.equal(settings.audioSourceExplicit, true);
  const plan = applyReplacementSourceMode(settings, current, device);
  assert.equal(plan.ok, true);
  assert.equal(plan.profile.audioSourceExplicit, true);
  const unapproved = buildGameProfile(gameMixes[0], gameLevels(gameMixes[0]), { audioResponse: "continuous", audioSourceExplicit: false }, device);
  assert.equal(unapproved.audioSourceExplicit, false);
});

test("adaptive audio with explicit system playback uses the playback source, not a process list", () => {
  installForm();
  withState({ mode: "audio", profile: { audioResponse: "adaptive", audioSourceExplicit: true, sourceMode: "custom" }, devices: [device], selectedId: "pad", loadRevision: 3, audioProcessId: "", audioProcessesLoading: false, playbackEndpointSelection: null, playbackEndpoints: [], playbackEndpointsLoaded: false, playbackEndpointsLoading: false }, () => {
    assert.equal(sessionView.audioSourceScope(), "system");
    assert.equal(sessionView.usesGameAudio(), false);
    assert.equal(sessionView.sourceTargetBlocked(), false);
  });
});

test("an explicit headphone endpoint is used as chosen and never silently falls back", () => {
  installForm();
  withState({ mode: "audio", profile: { audioResponse: "adaptive", audioSourceExplicit: true, sourceMode: "custom" }, devices: [device], selectedId: "pad", loadRevision: 3, audioProcessId: "", audioProcessesLoading: false, playbackEndpointsLoading: false }, () => {
    assert.equal(typeof sessionView.playbackEndpointTarget, "function");
    state.playbackEndpointSelection = { deviceId: "pad", revision: 3, id: "{headphones}" };
    state.playbackEndpoints = [{ id: "{headphones}", name: "耳机 (Realtek)", channels: 2, rateHz: 48000 }];
    state.playbackEndpointsLoaded = true;
    assert.equal(sessionView.playbackEndpointTarget()?.name, "耳机 (Realtek)");
    assert.equal(sessionView.sourceTargetBlocked(), false);
    state.playbackEndpoints = [];
    assert.equal(sessionView.playbackEndpointTarget(), null);
    assert.equal(sessionView.sourceTargetBlocked(), true);
    state.playbackEndpointSelection = null;
    assert.equal(sessionView.sourceTargetBlocked(), false);
  });
});

test("a process selection is never reported as a playback endpoint", () => {
  installForm();
  withState({ mode: "audio", profile: { audioResponse: "adaptive", audioSourceExplicit: false, sourceMode: "custom" }, devices: [device], selectedId: "pad", loadRevision: 3, audioProcessId: "12:34", audioProcessesLoading: false, playbackEndpointSelection: { deviceId: "pad", revision: 3, id: "{headphones}" }, playbackEndpoints: [{ id: "{headphones}", name: "耳机 (Realtek)", channels: 2, rateHz: 48000 }], playbackEndpointsLoaded: true, playbackEndpointsLoading: false }, () => {
    assert.equal(sessionView.audioSourceScope(), "process");
    assert.equal(sessionView.usesGameAudio(), true);
    assert.equal(sessionView.playbackEndpointTarget(), null);
  });
});

test("the playback endpoint list uses returned ids and a missing selection stays blocked", async () => {
  const savedState = { ...state };
  const originalDocument = globalThis.document, originalFetch = globalThis.fetch, originalOption = globalThis.Option;
  const select = { options: [], value: "", replaceChildren(...items) { this.options = items; }, add(item) { this.options.push(item); } };
  const elements = {
    workspace: { hidden: false }, receiverValidation: {}, receiverValidationSource: {},
    setupPlaybackEndpoint: select, audioResponse: { value: "adaptive" }, gripEnabled: { checked: false },
    gripSource: { value: "audio" }, flydigiInputSource: { value: "system" }, setupSystemAudio: { checked: true }
  };
  globalThis.document = { hidden: false, getElementById: id => elements[id] ?? {} };
  globalThis.Option = class Option { constructor(text, value) { this.text = text; this.value = value; } };
  setApiToken("test-token");
  let requestedPath = "";
  globalThis.fetch = async path => {
    requestedPath = path;
    return { ok: true, status: 200, headers: { get: name => name.toLowerCase() === "content-type" ? "application/json" : "" },
      json: async () => [
        { id: "{headphones}", name: "耳机", channels: 2, rateHz: 48000 },
        { id: "{other}", name: "扬声器", channels: 2, rateHz: 48000 },
        { id: "bad id", name: "无效", channels: 2, rateHz: 48000 }
      ] };
  };
  try {
    Object.assign(state, { mode: "audio", profile: { audioResponse: "adaptive", audioSourceExplicit: true, sourceMode: "custom" },
      devices: [device], selectedId: "pad", loadRevision: 3, session: null, audioProcessId: "", audioProcessesLoading: false,
      playbackEndpointSelection: { deviceId: "pad", revision: 3, id: "{headphones}" },
      playbackEndpoints: [], playbackEndpointsLoaded: false, playbackEndpointsLoading: false, playbackEndpointHint: "" });
    await sessionView.refreshPlaybackEndpoints();
    assert.equal(requestedPath, "/api/audio/render-formats");
    assert.deepEqual(state.playbackEndpoints.map(endpoint => endpoint.id), ["{headphones}", "{other}"]);
    assert.equal(select.value, "{headphones}");
    assert.equal(sessionView.playbackEndpointTarget()?.name, "耳机");
    state.playbackEndpointSelection = { deviceId: "pad", revision: 3, id: "{gone}" };
    await sessionView.refreshPlaybackEndpoints();
    assert.equal(sessionView.playbackEndpointTarget(), null);
    assert.equal(sessionView.sourceTargetBlocked(), true);
    assert.equal(select.value, "{gone}");
    assert.ok(select.options.some(option => option.value === "{gone}" && /不可用/.test(option.text)));
  } finally {
    Object.assign(state, savedState);
    if (originalDocument === undefined) delete globalThis.document; else globalThis.document = originalDocument;
    if (originalFetch === undefined) delete globalThis.fetch; else globalThis.fetch = originalFetch;
    if (originalOption === undefined) delete globalThis.Option; else globalThis.Option = originalOption;
    setApiToken("");
  }
});
