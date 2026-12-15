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
