// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dsMotionState, renderBasicMotion } from "../../src/BT-Haptics.Web/wwwroot/dualsense.js";
import { setDualSenseMotion } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";

const S6 = { policy: "S6", visibleControls: { motion: true } };
const F4 = { policy: "F4", visibleControls: { motion: false } };
const READY = {
  state: "running", running: true, dualSenseStage: "native-ready",
  triggerState: "扳机力反馈已关闭 · 收到体感帧",
  motionTelemetry: { state: "live", ageMs: 10 }
};
const WAITING = {
  ...READY,
  triggerState: "扳机力反馈已关闭 · 等待体感帧",
  motionTelemetry: { state: "waiting", ageMs: 10 }
};

function fakeDom(ids) {
  const nodes = new Map(ids.map(id => [id, { hidden: false, textContent: "", checked: false, disabled: false, title: "" }]));
  globalThis.document = { getElementById: id => nodes.get(id) ?? null };
  return nodes;
}

test("basic configuration exposes the S6 motion switch and real frame telemetry", () => {
  const html = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/index.html", import.meta.url), "utf8");
  const start = html.indexOf('id="basicPanel"');
  const basic = html.slice(start, html.indexOf("</section>", start));
  assert.match(basic, /id="basicDsMotion"/, "基础配置必须提供可见的体感开关入口");
  assert.match(basic, /id="basicDsMotionState"/, "基础配置必须显示实际体感接收状态");
  assert.doesNotMatch(basic, /id="basicDsMotion"[^>]*checked/, "体感不能默认开启");
  assert.match(html, /id="dsMotionLive"/, "实时状态区必须显示真实体感帧遥测");
  const css = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/styles.css", import.meta.url), "utf8");
  assert.doesNotMatch(css, /#workspace\.basic[^}]*basicDsMotionRow/, "基础视图不得隐藏体感入口");
});

test("motion status follows S6 capability, saved setting and actual received frames", () => {
  const saved = { disconnected: state.serviceDisconnected, mode: state.mode };
  state.serviceDisconnected = false;
  try {
    assert.equal(dsMotionState(READY, S6, { motionEnabled: true }), "收到体感帧");
    assert.equal(dsMotionState(WAITING, S6, { motionEnabled: true }), "等待体感帧");
    assert.equal(dsMotionState(READY, S6, { motionEnabled: false }), "体感关闭");
    assert.equal(dsMotionState(READY, F4, { motionEnabled: true }), "此型号不支持体感");
    assert.equal(dsMotionState({ state: "stopped", running: false }, S6, { motionEnabled: true }), "等待启动 DualSense 兼容");
    assert.equal(dsMotionState({ ...READY, dualSenseStage: "starting" }, S6, { motionEnabled: true }), "等待桥接就绪");
    // The explicit backend state wins over any Chinese triggerState text.
    assert.equal(dsMotionState({ ...WAITING, triggerState: "扳机力反馈已关闭 · 收到体感帧" }, S6, { motionEnabled: true }), "等待体感帧");
    // Missing, unknown, stale and expired telemetry must never look received.
    assert.equal(dsMotionState({ ...READY, motionTelemetry: undefined }, S6, { motionEnabled: true }), "等待体感帧");
    assert.equal(dsMotionState({ ...READY, motionTelemetry: undefined, triggerState: "扳机力反馈已关闭 · 等待体感帧" }, S6, { motionEnabled: true }), "等待体感帧");
    assert.equal(dsMotionState({ ...READY, motionTelemetry: { state: "unknown", ageMs: 10 } }, S6, { motionEnabled: true }), "等待体感帧");
    assert.equal(dsMotionState({ ...READY, motionTelemetry: { state: "stale", ageMs: 2000 } }, S6, { motionEnabled: true }), "等待体感帧");
    assert.equal(dsMotionState({ ...READY, motionTelemetry: { state: "live", ageMs: 1000 } }, S6, { motionEnabled: true }), "等待体感帧");
    assert.equal(dsMotionState({ ...READY, motionTelemetry: { state: "disabled", ageMs: 10 } }, S6, { motionEnabled: true }), "体感关闭");
  } finally {
    state.serviceDisconnected = saved.disconnected;
    state.mode = saved.mode;
  }
});

test("basic motion entry is shown only for S6 DS sessions and reports unsupported models", () => {
  const saved = { mode: state.mode, disconnected: state.serviceDisconnected };
  const nodes = fakeDom(["basicDsMotionRow", "basicDsMotionNote", "basicDsMotionState", "dsMotionLiveRow", "dsMotionLive", "basicDsMotion"]);
  state.serviceDisconnected = false;
  state.mode = "dualsense";
  try {
    nodes.get("basicDsMotion").checked = true;
    renderBasicMotion(S6, READY, { motionEnabled: true });
    assert.equal(nodes.get("basicDsMotionRow").hidden, false);
    assert.equal(nodes.get("basicDsMotionNote").hidden, false);
    assert.match(nodes.get("basicDsMotionNote").textContent, /仅 S6/);
    assert.match(nodes.get("basicDsMotionNote").textContent, /120 ms/);
    assert.equal(nodes.get("basicDsMotionState").textContent, "收到体感帧");
    assert.equal(nodes.get("dsMotionLive").textContent, "收到体感帧");
    assert.equal(nodes.get("dsMotionLiveRow").hidden, false);

    nodes.get("basicDsMotion").checked = true;
    renderBasicMotion(F4, READY, { motionEnabled: true });
    assert.equal(nodes.get("basicDsMotionRow").hidden, true);
    assert.equal(nodes.get("basicDsMotionNote").hidden, false);
    assert.equal(nodes.get("basicDsMotionNote").textContent, "此型号不支持体感。");
    assert.equal(nodes.get("basicDsMotionState").textContent, "此型号不支持体感");

    nodes.get("basicDsMotion").checked = false;
    renderBasicMotion(S6, READY, { motionEnabled: false });
    assert.equal(nodes.get("basicDsMotionRow").hidden, false);
    assert.equal(nodes.get("basicDsMotionState").textContent, "体感关闭");

    state.mode = "audio";
    renderBasicMotion(S6, READY, { motionEnabled: true });
    assert.equal(nodes.get("basicDsMotionRow").hidden, true);
    assert.equal(nodes.get("basicDsMotionNote").hidden, true);
    assert.equal(nodes.get("dsMotionLiveRow").hidden, true);
  } finally {
    delete globalThis.document;
    state.mode = saved.mode;
    state.serviceDisconnected = saved.disconnected;
  }
});

test("an unsaved motion checkbox reports a pending save instead of the saved off state", () => {
  const saved = { mode: state.mode, disconnected: state.serviceDisconnected };
  const nodes = fakeDom(["basicDsMotionRow", "basicDsMotionNote", "basicDsMotionState", "dsMotionLiveRow", "dsMotionLive", "basicDsMotion"]);
  state.serviceDisconnected = false;
  state.mode = "dualsense";
  try {
    nodes.get("basicDsMotion").checked = true;
    renderBasicMotion(S6, READY, { motionEnabled: false });
    assert.equal(nodes.get("basicDsMotionState").textContent, "待保存");
    assert.equal(nodes.get("dsMotionLive").textContent, "待保存");
    nodes.get("basicDsMotion").checked = false;
    renderBasicMotion(S6, READY, { motionEnabled: true });
    assert.equal(nodes.get("basicDsMotionState").textContent, "待保存");
    nodes.get("basicDsMotion").checked = true;
    renderBasicMotion(S6, READY, { motionEnabled: true });
    assert.equal(nodes.get("basicDsMotionState").textContent, "收到体感帧");
  } finally {
    delete globalThis.document;
    state.mode = saved.mode;
    state.serviceDisconnected = saved.disconnected;
  }
});

test("basic and professional motion checkboxes edit the same saved field", () => {
  const nodes = fakeDom(["dsMotion", "basicDsMotion"]);
  try {
    setDualSenseMotion(true);
    assert.equal(nodes.get("dsMotion").checked, true);
    assert.equal(nodes.get("basicDsMotion").checked, true);
    setDualSenseMotion(false);
    assert.equal(nodes.get("dsMotion").checked, false);
    assert.equal(nodes.get("basicDsMotion").checked, false);
  } finally {
    delete globalThis.document;
  }
});

test("basic motion entry is wired into session rendering and the shared save event", () => {
  const view = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/session-view.js", import.meta.url), "utf8");
  assert.match(view, /renderBasicMotion\(ds \? currentDsDecision/);
  const events = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/events.js", import.meta.url), "utf8");
  assert.match(events, /\["dsMotion","basicDsMotion"\]/);
  assert.match(events, /setDualSenseMotion\(box\.checked\)/);
});
