// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { audioRoute, capabilityControls } from "../../src/BT-Haptics.Web/wwwroot/hardware-capabilities.js";
import { buildGameProfile, gameLevels, gameMixes } from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
import { buildMusicRhythmProfile, buildRhythmTriggerProfile } from "../../src/BT-Haptics.Web/wwwroot/trigger-tuning.js";
import { previewLevels } from "../../src/BT-Haptics.Web/wwwroot/six-channel-preview.js";
import { readRack } from "../../src/BT-Haptics.Web/wwwroot/effect-rack.js";
import { runMotorTest } from "../../src/BT-Haptics.Web/wwwroot/events.js";
import { hasAudioOutput, sourceModeStartBlocker } from "../../src/BT-Haptics.Web/wwwroot/source-modes.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { s6, f4, r4, g4, apex, apexDirect, deviceFor } from "./hardware-capabilities-fixtures.mjs";

import { flydigiGripStyle, flydigiGripStyleAvailable, sanitizeProfileForDevice } from "../../src/BT-Haptics.Web/wwwroot/channels.js";
import { updateFlydigiGripStyleControl } from "../../src/BT-Haptics.Web/wwwroot/audio-controls.js";

const devices = {
  S6: deviceFor(s6()),
  F4: deviceFor(f4()),
  R4: { ...deviceFor(r4()), linearEffects: true },
  G4: deviceFor(g4())
};

test("verified controls and effective routes follow each policy and report ownership", () => {
  const s6 = capabilityControls(devices.S6);
  assert.deepEqual([s6.shoulders, s6.grips, s6.triggers, s6.force, s6.shared], [true, true, true, true, false]);
  const f4 = capabilityControls(devices.F4);
  assert.deepEqual([f4.shoulders, f4.grips, f4.triggers, f4.force, f4.mechanicalResistance], [false, true, true, true, true]);
  const r4 = capabilityControls(devices.R4);
  assert.deepEqual([r4.shoulders, r4.grips, r4.triggers, r4.force, r4.vibration, r4.mechanicalResistance, r4.shared], [false, true, true, false, true, false, true]);
  assert.equal(r4.triggerIndependent, false);
  assert.equal(r4.travel, true);
  const g4 = capabilityControls(devices.G4);
  assert.deepEqual([g4.shoulders, g4.grips, g4.triggers, g4.force, g4.mechanicalResistance, g4.shared], [false, true, false, false, false, false]);
  assert.deepEqual(audioRoute(devices.G4, { grip: true, audioGrip: true }).channels,
    [false, false, true, true, false, false]);

  const sharedGrip = audioRoute(devices.R4, { grip: true, audioGrip: false, trigger: true });
  assert.equal(sharedGrip.gameOwnsGrip, true);
  assert.equal(sharedGrip.trigger, false);
  assert.equal(sharedGrip.mechanicalResistance, false);
  assert.equal(sharedGrip.channels.some(Boolean), false);
  const sharedAudio = audioRoute(devices.R4, { grip: true, audioGrip: true, trigger: true });
  assert.deepEqual(sharedAudio.channels, [false, false, true, true, true, true]);
  assert.equal(sharedAudio.triggerIndependent, false);
  assert.equal(sharedAudio.travel, true);

  for (const key of ["S6", "F4"]) {
    const split = audioRoute(devices[key], { grip: true, audioGrip: false, shoulder: true, trigger: true });
    assert.deepEqual(split.channels.slice(2, 4), [false, false]);
    assert.deepEqual(split.channels.slice(4), [true, true]);
    assert.equal(split.channels[0], key === "S6");
  }
  const fallback = capabilityControls({ access: "ready", input: true });
  assert.deepEqual([fallback.shoulders, fallback.grips, fallback.triggers, fallback.fallbackGrip], [false, true, false, true]);
  const readonly = capabilityControls(devices.G4 === null ? {} : { ...deviceFor(apex()), access: "readonly" });
  assert.deepEqual([readonly.shoulders, readonly.grips, readonly.triggers], [false, false, false]);
});

test("game and music presets cannot fabricate unsupported outputs from old profiles", () => {
  const old = {
    shoulder: true, trigger: true, adaptiveTriggers: true, adaptiveResistance: true,
    base: 9, start: 12, frequency: 20, kick: 30,
    channels: [{ gain: 11 }, null, { gain: 22 }, null, { gain: 33 }, { gain: 44 }],
    triggers: { left: { strength: 15, base: 8 }, right: { strength: 7, base: 4 } }
  };
  const g4Profile = buildGameProfile(gameMixes[0], gameLevels(gameMixes[0]), old, devices.G4);
  assert.equal(g4Profile.shoulder, false);
  assert.equal(g4Profile.trigger, false);
  assert.equal(g4Profile.adaptiveTriggers, false);
  assert.equal(g4Profile.adaptiveResistance, false);
  assert.equal(g4Profile.kick, 0);
  assert.equal(g4Profile.base, 0);
  assert.equal(g4Profile.start, 0);
  assert.equal(g4Profile.frequency, 0);
  assert.deepEqual(g4Profile.channels.slice(4), old.channels.slice(4));

  const r4Profile = buildGameProfile(gameMixes[0], gameLevels(gameMixes[0]), old, devices.R4);
  assert.equal(r4Profile.shoulder, false);
  assert.equal(r4Profile.adaptiveResistance, false);
  assert.equal(r4Profile.base, 0);
  assert.equal(r4Profile.start, 0);
  assert.equal(r4Profile.frequency, 0);
  assert.equal(r4Profile.triggers.left.base, 0);
  assert.equal(r4Profile.triggers.left.start, 0);
  assert.equal(r4Profile.triggers.left.frequency, 0);
  assert.equal(r4Profile.trigger, false); // adaptive game mix uses adaptiveTriggers
  assert.equal(r4Profile.adaptiveTriggers, true);

  const horizon = gameMixes.find(mix => mix.id === "horizon");
  const f4Profile = buildGameProfile(horizon, gameLevels(horizon), old, devices.F4);
  assert.equal(f4Profile.shoulder, false);
  assert.equal(f4Profile.adaptiveTriggers, true);
  assert.ok(f4Profile.base > 0);
  const s6Profile = buildGameProfile(gameMixes[0], gameLevels(gameMixes[0]), old, devices.S6);
  assert.equal(s6Profile.shoulder, true);

  const g4Music = buildMusicRhythmProfile(old, devices.G4);
  assert.equal(g4Music.shoulder, false);
  assert.equal(g4Music.trigger, false);
  assert.equal(g4Music.adaptiveTriggers, false);
  assert.deepEqual(g4Music.channels.slice(4), old.channels.slice(4));
  assert.deepEqual(g4Music.triggers, old.triggers);

  const r4Music = buildMusicRhythmProfile(old, devices.R4);
  assert.equal(r4Music.trigger, true);
  assert.equal(r4Music.channels[4].base, 0);
  assert.equal(r4Music.channels[4].start, 0);
  assert.equal(r4Music.channels[4].frequency, 0);
  assert.ok(r4Music.channels[4].kick > 0);
  assert.equal(r4Music.channels[4].travel, 9);
  assert.equal(r4Music.triggers.left.base, 0);
  assert.equal(r4Music.triggers.left.frequency, 0);
});

test("preview shows only effective positions and keeps left/right independent tuning", () => {
  const profile = {
    audioResponse: "rhythm", shoulder: true, grip: true, audioGrip: true, trigger: true,
    shoulderGain: 42, gripGain: 52, kick: 16,
    triggers: { left: { strength: 15, base: 8, travel: 20 }, right: { strength: 7, base: 4, travel: 35 } }
  };
  assert.deepEqual(previewLevels(profile, "impact", false, devices.G4),
    [0, 0, 52, 52, 0, 0]);
  assert.deepEqual(previewLevels(profile, "impact", false, devices.F4),
    [0, 0, 52, 52, 15, 7]);
  assert.deepEqual(previewLevels({ ...profile, audioGrip: false }, "impact", false, devices.R4),
    [0, 0, 0, 0, 0, 0]);
  assert.deepEqual(previewLevels(profile, "impact", false, devices.R4),
    [0, 0, 52, 52, 15, 7]);
  assert.deepEqual(previewLevels(profile, "bass", false, devices.R4),
    [0, 0, 52, 52, 0, 0]);
  assert.deepEqual(previewLevels(profile, "impact", false, devices.S6),
    [42, 42, 52, 52, 15, 7]);
});

test("R4 trigger-only without explicit audio grip is unavailable everywhere", () => {
  const triggerOnly = {
    audioResponse: "rhythm", shoulder: false, grip: false, audioGrip: false,
    trigger: true, adaptiveTriggers: true, kick: 20
  };
  assert.equal(hasAudioOutput(triggerOnly, devices.R4), false);
  assert.match(sourceModeStartBlocker({ ...triggerOnly, sourceMode: "custom" }, devices.R4), /没有设备支持的已启用音频输出位置/);
  assert.equal(audioRoute(devices.R4, triggerOnly).trigger, false);
  assert.deepEqual(audioRoute(devices.R4, triggerOnly).channels, [false, false, false, false, false, false]);
  assert.deepEqual(previewLevels(triggerOnly, "impact", false, devices.R4), [0, 0, 0, 0, 0, 0]);
  // audioGrip alone is not enough either: the grip switch must also be on.
  const noGripSwitch = { ...triggerOnly, audioGrip: true };
  assert.equal(hasAudioOutput(noGripSwitch, devices.R4), false);
  assert.deepEqual(audioRoute(devices.R4, noGripSwitch).channels, [false, false, false, false, false, false]);
  // Explicit grip + audioGrip keeps R4's shared vibration and legal travel,
  // while still marking the report as shared rather than independent.
  const shared = audioRoute(devices.R4, { ...triggerOnly, grip: true, audioGrip: true });
  assert.deepEqual(shared.channels, [false, false, true, true, true, true]);
  assert.equal(shared.triggerIndependent, false);
  assert.equal(shared.travel, true);
  assert.equal(hasAudioOutput({ ...triggerOnly, grip: true, audioGrip: true }, devices.R4), true);
});

test("legacy grip fallback is only for missing DTO actual devices", () => {
  const legacy = capabilityControls({ access: "ready", input: true });
  assert.deepEqual([legacy.fallbackGrip, legacy.grips, legacy.shoulders, legacy.triggers], [true, true, false, false]);
  const legacyRoute = audioRoute({ access: "ready", input: true }, { grip: true, audioGrip: true });
  assert.deepEqual(legacyRoute.channels, [false, false, true, true, false, false]);
  for (const device of [
    { access: "ready", input: true, hardwareCapabilities: null },
    { access: "ready", input: true, hardwareCapabilities: { version: 2 } },
    { access: "ready", input: true, hardwareCapabilities: { ...deviceFor(g4()).hardwareCapabilities, audio: { ...deviceFor(g4()).hardwareCapabilities.audio, maxChannels: 6 } } },
    { access: "readonly", input: true },
    { access: "ready", input: true, candidate: true },
    { access: "ready", input: true, outputVerified: false }
  ]) {
    const controls = capabilityControls(device);
    assert.equal(controls.fallbackGrip, false);
    assert.equal(controls.grips, false);
    assert.equal(controls.shoulders, false);
    assert.equal(controls.triggers, false);
  }
  const normal = capabilityControls(devices.S6);
  assert.deepEqual([normal.trusted, normal.shoulders, normal.grips, normal.triggers], [true, true, true, true]);
  const forged = capabilityControls({ ...deviceFor(g4()), hardwareCapabilities: { ...deviceFor(g4()).hardwareCapabilities, version: 2 } });
  assert.equal(forged.grips, false);
  assert.equal(forged.trusted, false);
});

test("effect rack masks unsupported targets while preserving stored nodes", () => {
  const savedDocument = globalThis.document;
  const saved = { devices: state.devices, selectedId: state.selectedId, profile: state.profile };
  const elements = {
    rackEnabled: { checked: true },
    gripEnabled: { checked: true },
    gripSource: { value: "audio" }
  };
  globalThis.document = { getElementById: id => elements[id] ?? null };
  try {
    state.devices = [{ ...devices.G4, id: "g4" }];
    state.selectedId = "g4";
    state.profile = { grip: true, audioGrip: true };
    const rack = readRack();
    assert.equal(rack.enabled, true);
    assert.deepEqual(rack.nodes.map(node => node.enabled), [false, false, true, false, false, false, false, false, false, false]);
    assert.deepEqual(rack.nodes.map(node => node.target), [0, 1, 1, 2, 2, 3, 0, 0, 1, 1]);
  } finally {
    globalThis.document = savedDocument;
    Object.assign(state, saved);
  }
});

test("motor test handler rejects unsupported G4/F4 channels before any request", async () => {
  const saved = {
    devices: state.devices, selectedId: state.selectedId, profile: state.profile,
    savedSourceModes: state.savedSourceModes, mode: state.mode, busy: state.busy,
    motorTesting: state.motorTesting, loading: state.loading, session: state.session
  };
  const originalFetch = globalThis.fetch;
  let calls = 0;
  globalThis.fetch = async () => { calls++; throw new Error("must not request"); };
  try {
    state.mode = "audio";
    state.busy = state.motorTesting = state.loading = false;
    state.session = null;
    state.savedSourceModes = {};
    for (const [key, channel] of [["G4", 4], ["G4", 5], ["F4", 0], ["F4", 1]]) {
      const device = { ...devices[key], id: `pad-${key}` };
      state.devices = [device];
      state.selectedId = device.id;
      state.profile = { sourceMode: "custom", grip: true, audioGrip: true };
      state.savedSourceModes[device.id] = "custom";
      await assert.rejects(() => runMotorTest(device, channel), /通道不可用/);
    }
    assert.equal(calls, 0);
  } finally {
    globalThis.fetch = originalFetch;
    Object.assign(state, saved);
  }
});


test("Flydigi grip style is per verified wired route, legacy-safe and guarded during sessions", () => {
  const direct=apexDirect(), unknown=deviceFor(apex());
  assert.equal(flydigiGripStyleAvailable(direct),true);
  for(const device of [unknown,devices.S6,devices.F4,devices.R4,devices.G4,{...direct,directGripCandidate:false}])
    assert.equal(flydigiGripStyleAvailable(device),false);
  assert.equal(flydigiGripStyle(undefined),"clear");
  assert.equal(flydigiGripStyle("unknown"),"clear");
  assert.equal(sanitizeProfileForDevice({flydigiGripStyle:"rich",audioResponse:"continuous"},direct).flydigiGripStyle,"rich");
  assert.equal(sanitizeProfileForDevice({flydigiGripStyle:"rich",audioResponse:"continuous"},devices.S6).flydigiGripStyle,undefined);
  const beforeDoc=globalThis.document, before={session:state.session,loading:state.loading,saving:state.saving,profile:state.profile};
  const nodes={flydigiGripStyleRow:{},flydigiGripStyle:{},audioResponse:{value:"continuous"}};
  globalThis.document={getElementById:id=>nodes[id]};
  try {
    state.session=null;state.loading=false;state.saving=false;state.profile={sourceMode:"deep"};
    updateFlydigiGripStyleControl(direct);
    assert.equal(nodes.flydigiGripStyleRow.hidden,false);
    assert.equal(nodes.flydigiGripStyle.disabled,false);
    state.session={running:true,workerActive:true};
    updateFlydigiGripStyleControl(direct);
    assert.equal(nodes.flydigiGripStyle.disabled,true);
    state.session=null;state.profile={sourceMode:"pure"};
    updateFlydigiGripStyleControl(direct);
    assert.equal(nodes.flydigiGripStyle.disabled,true);
    updateFlydigiGripStyleControl(devices.S6);
    assert.equal(nodes.flydigiGripStyleRow.hidden,true);
  } finally {globalThis.document=beforeDoc;Object.assign(state,before);}
});


test("Flydigi catalog templates are independent continuous grip-only presets and never activate native/force paths", async()=>{
  const {flydigiTemplates,buildGameProfile,gameMixes,gameLevels}=await import("../../src/BT-Haptics.Web/wwwroot/game-presets.js");
  const d=apexDirect();
  for(const template of flydigiTemplates){
    const p=buildGameProfile(template,[],{sourceMode:"custom",flydigiInputSource:"process"},d);
    assert.equal(p.audioResponse,"continuous");assert.equal(p.flydigiInputSource,"process");
    assert.ok(p.grip&&p.audioGrip&&!p.shoulder&&!p.trigger&&!p.adaptiveTriggers&&!p.adaptiveResistance&&!p.adapterInput);
  }
  for(const game of gameMixes){
    const p=buildGameProfile(game,gameLevels(game),{sourceMode:"pure"},d);
    assert.equal(p.sourceMode,"pure");assert.equal(p.audioResponse,"continuous");
    assert.notEqual(p.adaptiveResistance,true);
  }
  const north=buildGameProfile(gameMixes[0],gameLevels(gameMixes[0]),{},devices.S6);
  assert.equal(north.audioResponse,"adaptive");
});
