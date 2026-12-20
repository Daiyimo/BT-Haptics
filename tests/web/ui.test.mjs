// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { activeSession, state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { confirmDiscardUnsaved } from "../../src/BT-Haptics.Web/wwwroot/ui.js";

test("confirmDiscardUnsaved asks only for the dirty mode", () => {
  state.dirty.clear();
  let calls = 0;
  const ask = () => { calls += 1; return false; };
  try {
    assert.equal(confirmDiscardUnsaved("替换？", "audio", ask), true);
    assert.equal(calls, 0);
    state.dirty.add("audio");
    assert.equal(confirmDiscardUnsaved("替换？", "audio", ask), false);
    assert.equal(calls, 1);
    assert.equal(confirmDiscardUnsaved("替换？", "dualsense", ask), true);
    assert.equal(calls, 1);
  } finally {
    state.dirty.clear();
  }
});

test("activeSession keeps a retained worker stoppable after an error", () => {
  const previous = state.session;
  try {
    state.session = { state: "error", workerActive: true };
    assert.equal(activeSession(), true);
    state.session = { state: "error", workerActive: false };
    assert.equal(activeSession(), false);
    state.session = { state: "running" };
    assert.equal(activeSession(), true);
    state.session = null;
    assert.equal(activeSession(), false);
  } finally {
    state.session = previous;
  }
});

test("browser XInput aliases use a uniquely matched device and never guess between pads", async () => {
  const { displayName } = await import("../../src/BT-Haptics.Web/wwwroot/gamepad-model.js");
  const pad = { index:0, mapping:"standard", id:"支持 Windows 的 XBOX 360 手柄 (XInput STANDARD GAMEPAD)" };
  const device = {pid:"5174", name:"北通鲲鹏70 6D升级款", input:true};
  assert.equal(displayName(pad, [device], 1), device.name);
  assert.match(displayName(pad, [device, device], 2), /按键确认/);
  assert.match(displayName(pad, [{...device, sessionAttached:true}], 1), /按键确认/);
  assert.equal(displayName({...pad, id:"20BC:5174"}, [device], 2), device.name);
  assert.equal(displayName({...pad, id:"DualSense"}, [device], 1), "DualSense");
});

test("local reports drive buttons, triggers and axes before a browser connection", async () => {
  const {reportPad} = await import("../../src/BT-Haptics.Web/wwwroot/gamepad-model.js");
  const report = {available:true, buttons:1, axes:[0.5,0,-1,0.3], triggers:[0,128]};
  const pad = reportPad(report, "北通");
  assert.equal(pad.buttons[0].pressed, true);
  assert.equal(pad.buttons[7].value, 128/255);
  assert.deepEqual(pad.axes, report.axes);
  assert.equal(reportPad(report, "北通", 0).buttons[0].pressed, false);
  assert.equal(reportPad({...report, available:false}, "北通"), null);
});
