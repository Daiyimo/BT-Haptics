// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { applyDualSenseToForm, readDualSenseFromForm } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { bridgeReady } from "../../src/BT-Haptics.Web/wwwroot/dualsense.js";

test("DS settings round trip and older profiles leave experimental controls off", () => {
  const nodes = new Map();
  globalThis.document = { getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, {});
    return nodes.get(id);
  }};
  try {
    state.dualSense = { gains:[10,20,30,40], enabled:[true,false,true,true] };
    applyDualSenseToForm();
    assert.deepEqual(readDualSenseFromForm(), { ...state.dualSense,
      motionEnabled:false, touchEnabled:false, triggerEffects:false });
    assert.equal(nodes.get("dsGain1").disabled, true);
    nodes.get("dsMotion").checked = nodes.get("dsEffects").checked = nodes.get("dsTouch").checked = true;
    assert.deepEqual(readDualSenseFromForm(), { ...state.dualSense,
      motionEnabled:true, touchEnabled:true, triggerEffects:true });
  } finally { delete globalThis.document; state.dualSense = null; }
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
