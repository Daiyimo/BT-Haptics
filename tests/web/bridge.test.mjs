// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { dsAudioStatus } from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import { activeSession, state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { applyDualSenseToForm, readDualSenseFromForm } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { bridgeReady, dsStartIssue } from "../../src/BT-Haptics.Web/wwwroot/dualsense.js";

test("DS launch needs one writable 706D, XInput, loaded settings and the USB/IP driver", () => {
  const pad = { input: true, access: "ready", nativeRhythm: true };
  const drivers = { previewReady: true };
  const original = { dualSense: state.dualSense, profileTags: state.profileTags };
  try {
    assert.match(dsStartIssue(pad, [pad], drivers), /配置/);
    state.dualSense = {};
    state.profileTags = { dualsense: '"saved"' };
    assert.equal(dsStartIssue(pad, [pad], drivers), "");
    for (const pid of ["5190", "5191"]) {
      const elite = { ...pad, modelCode: "KP20EB", pid, shoulders: false, channelCount: 4 };
      assert.match(dsStartIssue(elite, [elite], drivers), /仅支持鲲鹏 70 6D/);
    }
    assert.match(dsStartIssue(pad, [pad], drivers, true), /HidHide/);
    const installed = { ...drivers, hidHideInstalled: true };
    assert.match(dsStartIssue(pad, [pad], installed, true), /命令行/);
    assert.equal(dsStartIssue(pad, [pad], { ...installed, hidHideCliAvailable: true }, true), "");
    assert.match(dsStartIssue(null, [], drivers), /70 6D/);
    assert.equal(dsStartIssue(pad, [pad, { ...pad, pid: "other" }], drivers), "");
    assert.match(dsStartIssue(pad, [pad, pad], drivers), /只连接一台/);
    assert.match(dsStartIssue({ ...pad, input: false }, [pad], drivers), /XInput/);
    assert.match(dsStartIssue({ ...pad, sessionAttached: true }, [pad], drivers), /接口/);
    assert.equal(dsStartIssue(pad, [pad], { previewReady: false, message: "缺少驱动" }), "缺少驱动");
  } finally { Object.assign(state, original); }
});

test("an error does not release the controller test lock while the worker is alive", () => {
  assert.equal(activeSession({ state: "error", workerActive: true }), true);
  assert.equal(activeSession({ state: "error", workerActive: false }), false);
});

test("DS settings round trip and older profiles leave experimental controls off", () => {
  const nodes = new Map();
  globalThis.document = { getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, {closest: () => ({})});
    return nodes.get(id);
  }};
  try {
    state.dualSense = { gains:[10,20,30,40], enabled:[true,false,true,true] };
    applyDualSenseToForm();
    assert.deepEqual(readDualSenseFromForm(), { ...state.dualSense,
      audioVibration:false, motionEnabled:false, touchEnabled:false, triggerEffects:false });
    assert.equal(nodes.get("dsGain1").disabled, true);
    nodes.get("dsAudioVibration").checked = nodes.get("dsMotion").checked = nodes.get("dsEffects").checked = nodes.get("dsTouch").checked = true;
    assert.deepEqual(readDualSenseFromForm(), { ...state.dualSense,
      audioVibration:true, motionEnabled:true, touchEnabled:true, triggerEffects:true });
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
