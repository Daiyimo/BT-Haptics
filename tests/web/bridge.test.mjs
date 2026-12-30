// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { dsAudioStatus } from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import { activeSession, state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { applyDualSenseToForm, readDualSenseFromForm } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { cloneDualSense } from "../../src/BT-Haptics.Web/wwwroot/channels.js";
import { bridgeReady, dsStartIssue } from "../../src/BT-Haptics.Web/wwwroot/dualsense.js";
import { dsDecision, dsBridge, reasonMessage } from "../../src/BT-Haptics.Web/wwwroot/ds-bridge.js";

const SPECS = {
  S6: { shoulders: true, triggerKind: "force", motion: true, isolation: true },
  F4: { shoulders: false, triggerKind: "force", motion: false, isolation: false },
  R4: { shoulders: false, triggerKind: "rumble", motion: false, isolation: false },
  G4: { shoulders: false, triggerKind: "none", motion: false, isolation: false }
};

function device(policy, overrides = {}) {
  const spec = SPECS[policy];
  return {
    id: "fixture", pid: policy === "S6" ? "5173" : policy === "F4" ? "515F" : policy === "G4" ? "5145" : "5191",
    input: true, access: "ready", direct: true, nativeRhythm: true, sessionAttached: false,
    shoulders: spec.shoulders, forceTriggers: policy === "S6" || policy === "F4",
    dsBridge: {
      version: 1, policy, eligible: true, reason: null,
      shoulders: spec.shoulders, triggerKind: spec.triggerKind,
      pulseEmulation: false, motion: spec.motion, isolation: spec.isolation
    },
    ...overrides
  };
}

function readyDrivers() {
  return { previewReady: true, hidHideInstalled: true, hidHideCliAvailable: true };
}

function decision(pad, extra = {}) {
  const pads = extra.devices ?? (pad ? [pad] : []);
  return dsDecision({
    device: pad, devices: pads, drivers: readyDrivers(), hasDualSense: true,
    serviceDisconnected: false, bridgeNative: true, forcedIsolation: false,
    isolationRequested: false, active: false, demo: false, loading: false, ...extra
  });
}

test("DS launch needs one writable eligible device, XInput, loaded settings and the USB/IP driver", () => {
  const pad = device("S6");
  const drivers = readyDrivers();
  const original = { dualSense: state.dualSense, profileTags: state.profileTags };
  try {
    assert.match(dsStartIssue(pad, [pad], drivers), /配置/);
    state.dualSense = {};
    state.profileTags = { dualsense: '"saved"' };
    assert.equal(dsStartIssue(pad, [pad], drivers), "");
    for (const pid of ["5190", "5191"]) {
      const elite = { ...device("R4"), pid };
      assert.equal(dsStartIssue(elite, [elite], drivers), "");
    }
    assert.match(dsStartIssue(pad, [pad], { previewReady: true }, true), /HidHide/);
    const installed = { previewReady: true, hidHideInstalled: true };
    assert.match(dsStartIssue(pad, [pad], installed, true), /命令行/);
    assert.equal(dsStartIssue(pad, [pad], { ...installed, hidHideCliAvailable: true }, true), "");
    assert.match(dsStartIssue(null, [], drivers), /接入|刷新/);
    assert.equal(dsStartIssue(pad, [pad, device("F4")], drivers), "");
    assert.match(dsStartIssue(pad, [pad, pad], drivers), /只连接一只/);
    assert.match(dsStartIssue({ ...pad, input: false }, [pad], drivers), /刷新/);
    assert.match(dsStartIssue({ ...pad, sessionAttached: true }, [pad], drivers), /刷新/);
    assert.equal(dsStartIssue(pad, [pad], { previewReady: false, message: "缺少驱动" }), "缺少驱动");
  } finally { Object.assign(state, original); }
});

test("policy decisions expose only supported controls and mutually exclusive trigger text", () => {
  const s6 = decision(device("S6"));
  assert.equal(s6.canSelect, true);
  assert.equal(s6.canStart, true);
  assert.equal(s6.reason, "");
  assert.equal(s6.visibleControls.shoulders, true);
  assert.equal(s6.visibleControls.motion, true);
  assert.equal(s6.visibleControls.triggerOption, "force");
  assert.equal(s6.visibleControls.isolation, true);
  assert.match(s6.visibleControls.audioOverlayNote, /肩部/);
  assert.match(s6.summary, /六通道/);

  const f4 = decision(device("F4"));
  assert.equal(f4.canStart, true);
  assert.equal(f4.visibleControls.shoulders, false);
  assert.equal(f4.visibleControls.motion, false);
  assert.equal(f4.visibleControls.triggerOption, "force");
  assert.equal(f4.visibleControls.isolation, false);
  assert.match(f4.visibleControls.audioOverlayNote, /握把/);
  assert.doesNotMatch(f4.visibleControls.audioOverlayNote, /肩部/);
  assert.match(f4.summary, /握把及自适应扳机/);
  assert.doesNotMatch(f4.visibleControls.triggerHint, /体感/);

  const r4 = decision(device("R4"));
  assert.equal(r4.canStart, true);
  assert.equal(r4.visibleControls.shoulders, false);
  assert.equal(r4.visibleControls.motion, false);
  assert.equal(r4.visibleControls.triggerOption, "none");
  assert.equal(r4.visibleControls.isolation, false);
  assert.match(r4.summary, /音频扳机振动/);
  assert.doesNotMatch(r4.summary, /模拟游戏/);
  assert.match(r4.visibleControls.triggerHint, /可叠加音频扳机振动/);
  assert.match(r4.visibleControls.triggerHint, /未开放游戏扳机模拟/);
  assert.doesNotMatch(r4.visibleControls.triggerHint, /不会输出/);

  const pulseDevice = device("R4");
  pulseDevice.dsBridge.pulseEmulation = true;
  const pulse = decision(pulseDevice);
  assert.equal(pulse.visibleControls.triggerOption, "pulse");
  assert.match(pulse.summary, /模拟游戏扳机振动（无阻力效果）/);
  assert.match(pulse.visibleControls.triggerHint, /无阻力/);
  assert.doesNotMatch(pulse.visibleControls.triggerHint, /体感轴向/);

  const g4 = decision(device("G4"));
  assert.equal(g4.canStart, true);
  assert.equal(g4.visibleControls.triggerOption, "none");
  assert.equal(g4.visibleControls.motion, false);
  assert.match(g4.summary, /仅启用握把反馈/);
  assert.doesNotMatch(g4.visibleControls.audioOverlayNote, /肩部/);
  assert.match(g4.visibleControls.triggerHint, /仅启用握把反馈/);
  assert.match(g4.visibleControls.triggerHint, /不会输出/);
});

test("invalid or contradictory DTOs block instead of falling back to old capability guesses", () => {
  const pad = device("R4");
  for (const broken of [
    { ...pad, dsBridge: undefined },
    { ...pad, dsBridge: { ...pad.dsBridge, version: 2 } },
    { ...pad, dsBridge: { ...pad.dsBridge, policy: "X4" } },
    { ...pad, dsBridge: { ...pad.dsBridge, shoulders: true } },
    { ...pad, dsBridge: { ...pad.dsBridge, triggerKind: "force" } },
    { ...pad, dsBridge: { ...pad.dsBridge, eligible: true, reason: "input_unavailable" } },
    { ...pad, dsBridge: { ...pad.dsBridge, eligible: false, reason: null } },
    { ...pad, shoulders: true },
    { ...pad, input: false }
  ]) {
    const view = decision(broken);
    assert.equal(dsBridge(broken), null);
    assert.equal(view.canSelect, false);
    assert.equal(view.canStart, false);
    assert.match(view.reason, /刷新|更新/);
  }
  const s6 = device("S6");
  const brokenPulse = { ...s6, dsBridge: { ...s6.dsBridge, pulseEmulation: true } };
  assert.equal(dsBridge(brokenPulse), null);
  assert.equal(decision(brokenPulse).canSelect, false);
});

test("eligibility, conflicts, service, drivers, demo and isolation gate start with readable reasons", () => {
  const r4 = device("R4");
  for (const [reason, expected] of [
    ["unsupported_product", /还没有可用/],
    ["session_attached", /停止当前桥接/],
    ["ambiguous_device", /只连接一只/],
    ["control_unavailable", /北通智控/],
    ["input_unavailable", /XInput/],
    ["standby", /唤醒/]
  ]) {
    const ineligible = { ...r4, dsBridge: { ...r4.dsBridge, eligible: false, reason } };
    const view = decision(ineligible);
    assert.equal(view.canSelect, true, reason);
    assert.equal(view.canStart, false, reason);
    assert.match(view.reason, expected, reason);
    assert.equal(view.summary.includes("四通道"), true);
    assert.match(reasonMessage(reason), expected);
  }
  assert.match(decision(r4, { devices: [r4, { ...r4, id: "other" }] }).reason, /只连接一只/);
  assert.match(decision(r4, { serviceDisconnected: true }).reason, /连接中断/);
  assert.match(decision(r4, { hasDualSense: false }).reason, /配置/);
  assert.match(decision(r4, { drivers: { previewReady: false, message: "缺少驱动" } }).reason, /缺少驱动/);
  assert.match(decision(r4, { drivers: null }).reason, /USB\/IP/);
  assert.match(decision(r4, { active: true }).reason, /停止当前会话/);
  assert.equal(decision(r4, { active: true }).canSelect, false);
  assert.match(decision(r4, { bridgeNative: false }).reason, /完整版/);
  assert.equal(decision(r4, { bridgeNative: false }).canSelect, false);
  const demo = decision(device("S6"), { demo: true });
  assert.equal(demo.canSelect, true);
  assert.equal(demo.canStart, false);
  assert.match(demo.reason, /演示/);
  const isolated = decision(r4, { isolationRequested: true });
  assert.equal(isolated.canStart, false);
  assert.match(isolated.reason, /不支持实体手柄隔离/);
  const forced = decision(r4, { forcedIsolation: true });
  assert.equal(forced.canStart, false);
  assert.match(forced.reason, /强制隔离|普通桥接/);
  const s6 = decision(device("S6"), { isolationRequested: true });
  assert.equal(s6.canStart, true);
});

test("an error does not release the controller test lock while the worker is alive", () => {
  assert.equal(activeSession({ state: "error", workerActive: true }), true);
  assert.equal(activeSession({ state: "error", workerActive: false }), false);
});

test("DS settings round trip, deep copy and older profiles leave experimental controls off", () => {
  const nodes = new Map();
  globalThis.document = { getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, {closest: () => ({})});
    return nodes.get(id);
  }};
  try {
    state.dualSense = { gains:[10,20,30,40], enabled:[true,false,true,true] };
    applyDualSenseToForm();
    assert.deepEqual(readDualSenseFromForm(), { ...state.dualSense,
      audioVibration:false, audioSourceExplicit:false, motionEnabled:false, touchEnabled:false,
      triggerEffects:false, triggerVibration:false, nativePriority:false });
    assert.equal(nodes.get("dsGain1").disabled, true);
    nodes.get("dsAudioVibration").checked = nodes.get("dsMotion").checked = nodes.get("dsEffects").checked =
      nodes.get("dsTouch").checked = nodes.get("dsTriggerVibration").checked = nodes.get("dsNativePriority").checked = true;
    assert.deepEqual(readDualSenseFromForm(), { ...state.dualSense,
      audioVibration:true, audioSourceExplicit:false, motionEnabled:true, touchEnabled:true,
      triggerEffects:true, triggerVibration:true, nativePriority:true });
    const copied = cloneDualSense({ ...state.dualSense, triggerVibration: true,
      sticks: { enabled: true, inner: 12, lt: { inner: 15 }, rt: { limit: 75 }, right: { point3: 23 } } });
    copied.gains[0] = 99;
    copied.enabled[0] = false;
    copied.sticks.lt.inner = 1;
    copied.sticks.right.point3 = 2;
    assert.equal(state.dualSense.gains[0], 10);
    assert.equal(state.dualSense.enabled[0], true);
    assert.equal(copied.sticks.lt.inner, 1);
  } finally { delete globalThis.document; state.dualSense = null; }
});

test("combined audio status distinguishes silence, loss and DS-only sessions", () => {
  assert.match(dsAudioStatus({}), /USB/);
  assert.match(dsAudioStatus({dualSenseAudio:"ready", dualSenseAudioLevel:0}), / 0%/);
  assert.match(dsAudioStatus({dualSenseAudio:"ready", dualSenseAudioLevel:65}), / 65%/);
  assert.match(dsAudioStatus({dualSenseAudio:"reconnecting"}), /重连/);
  assert.match(dsAudioStatus({dualSenseAudio:"error"}), /DS 继续/);
});

test("software loopback, cleanup and disconnected Web never count as native ready", () => {
  const live = { state:"running", running:true, dualSenseStage:"native-ready" };
  assert.equal(bridgeReady(live), true);
  assert.equal(bridgeReady({...live,dualSenseStage:"loopback-ready"}), false);
  assert.equal(bridgeReady({...live,state:"stopping"}), false);
  state.serviceDisconnected = true;
  try { assert.equal(bridgeReady(live), false); }
  finally { state.serviceDisconnected = false; }
});
