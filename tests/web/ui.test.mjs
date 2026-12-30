// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { activeSession, state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import {
  confirmDiscardUnsaved, displayDevice, editableDevice, renderSaveState, selectedDevice
} from "../../src/BT-Haptics.Web/wwwroot/ui.js";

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
  const { displayName, matchesProduct } = await import("../../src/BT-Haptics.Web/wwwroot/gamepad-model.js");
  const pad = { index:0, mapping:"standard", id:"支持 Windows 的 XBOX 360 手柄 (XInput STANDARD GAMEPAD)" };
  const device = {pid:"5174", name:"北通鲲鹏70 6D升级款", input:true};
  assert.equal(displayName(pad, [device], 1), device.name);
  assert.match(displayName(pad, [device, device], 2), /按键确认/);
  assert.match(displayName(pad, [{...device, sessionAttached:true}], 1), /按键确认/);
  assert.equal(displayName({...pad, id:"20BC:5174"}, [device], 2), device.name);
  assert.equal(displayName({...pad, id:"DualSense"}, [device], 1), "DualSense");
  assert.ok(matchesProduct({id:"Gamepad (Vendor: 20bc Product: 5174)"}, device));
  assert.ok(matchesProduct({id:"VID_20BC&PID_5174"}, device));
  assert.ok(!matchesProduct({id:"20BC:51740"}, device));
  assert.ok(!matchesProduct(pad, device));
});

test("Flydigi APEX 5 uses its own generic art and never a Betong or shared-alias binding", async () => {
  const { displayName, isFlydigi, matchesProduct, productImage } =
    await import("../../src/BT-Haptics.Web/wwwroot/gamepad-model.js");
  const apex = { brand: "flydigi", provider: "flydigi", pid: "2501", name: "飞智八爪鱼5（APEX 5）",
    input: true, art: "flydigi/apex5-generic" };
  assert.equal(isFlydigi(apex), true);
  assert.equal(matchesProduct({ id: "20bc-2501-BEITONG" }, apex), false);
  assert.equal(matchesProduct({ id: "Vendor: 37d7 Product: 2501" }, apex), false);
  assert.equal(productImage(apex), "/flydigi-apex5-generic.svg");
  assert.equal(productImage(apex, true), "/flydigi-apex5-generic.svg");
  const pad = { index: 0, mapping: "standard",
    id: "Xbox 360 Controller (XInput STANDARD GAMEPAD) Vendor: 045e Product: 02e0" };
  const name = displayName(pad, [apex], 1);
  assert.equal(name, pad.id);
  assert.ok(!name.includes("飞智"));
  assert.ok(!matchesProduct({ id: "Gamepad (Vendor: 045e Product: 02e0)" }, apex));
  assert.ok(!matchesProduct({ id: "Gamepad (Vendor: 37d7 Product: 2501)" }, apex));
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

test("product art and calibrated controls follow the selected controller", async () => {
  const { productImage, nativePositions } = await import("../../src/BT-Haptics.Web/wwwroot/gamepad-model.js");
  assert.equal(productImage(null), "/kunpeng706d.png");
  assert.equal(productImage({art:"pad/514A"}), "/pad/514A");
  assert.equal(productImage({art:"pad/../../private"}), "/public-pad.svg");
  assert.equal(nativePositions(null), null);
  const points = nativePositions({lx:110, ly:124, rx:283, ry:187, dx:176, dy:186,
    fx:351, fy:132, step:26, viewX:174, menuX:285, navY:236, homeX:248, homeY:236});
  assert.deepEqual(points[0], [661.75,329.25]);
  assert.deepEqual(points[8], [352,465.75]);
  assert.deepEqual(points[10], [240,269.75]);
  assert.deepEqual(points[12], [355.5,339.75]);
});

test("physical diagram uses only fresh native bits and isolates M mappings", async () => {
  const { physicalDiagramButtons, reportPad } = await import("../../src/BT-Haptics.Web/wwwroot/gamepad-model.js");
  const input = { available:true, state:"valid", buttons:0, mask:1 };
  // An M-only sample must not light mapped ABXY bits in the physical diagram.
  assert.equal(physicalDiagramButtons(input, { fresh:true }), 0);
  assert.equal(physicalDiagramButtons(input, { fresh:true, heldFaces:0 }), 0);
  // A face button genuinely held before M stays visible; M plus a non-face bit keeps that bit.
  assert.equal(physicalDiagramButtons({ ...input, buttons:1 }, { fresh:true, heldFaces:1 }), 1);
  assert.equal(physicalDiagramButtons({ ...input, buttons:0x10 }, { fresh:true }), 0x10);
  assert.equal(physicalDiagramButtons({ ...input, buttons:0x11 }, { fresh:true, heldFaces:1 }), 0x11);
  // Raw combination mode is the explicit user override for ambiguous firmware samples.
  assert.equal(physicalDiagramButtons({ ...input, buttons:1 }, { fresh:true, rawCombo:true }), 1);
  // Busy, no-report, stale and unavailable reports never light the diagram.
  for (const bad of [
    null,
    { ...input, available:false, state:"noReport", buttons:1 },
    { ...input, state:"busy", buttons:1 },
    { ...input, state:"stale", buttons:1 }
  ]) {
    assert.equal(physicalDiagramButtons(bad, { fresh:true }), 0);
    assert.equal(physicalDiagramButtons(bad, { fresh:false }), 0);
  }
  assert.equal(physicalDiagramButtons({ ...input, buttons:1 }, { fresh:false }), 0);
  // XInput/mapped game input remains independently visible in the button list.
  const game = reportPad({ available:true, buttons:0x0f }, "本机 XInput");
  assert.deepEqual(game.buttons.slice(0, 4).map(button => button.pressed), [true, true, true, true]);
  assert.equal(physicalDiagramButtons(null, { fresh:true }), 0);
});

test("a disconnected snapshot stays editable for its draft while save and reset actions are disabled", () => {
  const nodes = new Map();
  const classList = () => ({
    toggle() {}, add() {}, remove() {}, contains() { return false; }
  });
  const node = id => {
    if (!nodes.has(id)) nodes.set(id, {
      textContent: "", title: "", hidden: false, disabled: false, value: "", checked: false,
      style: {}, dataset: {}, children: [], firstChild: { textContent: "" },
      classList: classList(), append() {}, add() {}, replaceChildren() {},
      addEventListener() {}, setAttribute() {}, removeAttribute() {}, toggleAttribute() {},
      querySelector() { return node(id + "-child"); }
    });
    return nodes.get(id);
  };
  const previousDocument = globalThis.document;
  const previous = {
    devices: state.devices, selectedId: state.selectedId, selectedSnapshot: state.selectedSnapshot,
    demo: state.demo, loading: state.loading, saving: state.saving, resetting: state.resetting,
    motorTesting: state.motorTesting, presetsBusy: state.presetsBusy, mode: state.mode,
    profile: state.profile, presetTag: state.presetTag, dirty: new Set(state.dirty)
  };
  globalThis.document = {
    getElementById: node, createElement: () => node("created"),
    querySelectorAll: () => [], querySelector: () => node("query")
  };
  try {
    Object.assign(state, {
      devices: [], selectedId: "dev-a", selectedSnapshot: { id: "dev-a", name: "断线手柄", shoulders: true },
      demo: false, loading: false, saving: false, resetting: false, motorTesting: false,
      presetsBusy: false, mode: "audio", profile: { channels: [] }, presetTag: '"presets"',
      dirty: new Set(["audio"])
    });
    assert.equal(selectedDevice(), null);
    assert.equal(editableDevice().id, "dev-a");
    assert.equal(displayDevice().id, "dev-a");
    renderSaveState();
    assert.equal(node("saveState").textContent, "设备已断开 · 草稿已保留");
    for (const id of ["saveProfile", "basicSave", "resetProfile", "restoreProfile",
      "addPreset", "importPresets", "exportPresets", "restorePresets"]) {
      assert.equal(node(id).disabled, true, `${id} must be disabled for a snapshot`);
    }

    state.devices = [{ id: "dev-a", name: "已连接", shoulders: true }];
    state.selectedSnapshot = null;
    renderSaveState();
    assert.equal(selectedDevice().id, "dev-a");
    assert.equal(node("saveProfile").disabled, false);
    assert.equal(node("resetProfile").disabled, false);
    assert.equal(node("addPreset").disabled, false);
  } finally {
    globalThis.document = previousDocument;
    Object.assign(state, previous);
    state.dirty = previous.dirty;
  }
});
