// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { playRumble, rumbleOutput } from "../../src/BT-Haptics.Web/wwwroot/gamepad-model.js";

test("dual-rumble keeps separate channels when both interfaces exist", async () => {
  const calls = [];
  const output = rumbleOutput({
    vibrationActuator: {
      effects: ["dual-rumble"],
      playEffect: async (effect, options) => { calls.push([effect, options]); return "complete"; }
    },
    hapticActuators: [{ pulse: () => assert.fail("unexpected pulse") }]
  });
  for (const side of ["left", "right", "both"]) assert.equal(await playRumble(output, side), true);
  assert.deepEqual(calls, [[.5, 0], [0, .5], [.5, .5]].map(([strongMagnitude, weakMagnitude]) =>
    ["dual-rumble", { startDelay: 0, duration: 400, strongMagnitude, weakMagnitude }]));
});

test("pulse cannot address a single side and reports interruptions", async () => {
  const calls = [];
  const output = rumbleOutput({
    vibrationActuator: { effects: ["trigger-rumble"], playEffect() {} },
    hapticActuators: [{}, { pulse: async (...args) => { calls.push(args); return false; } }]
  });
  assert.equal(output.type, "pulse");
  for (const side of ["left", "right", "both"]) assert.equal(await playRumble(output, side), false);
  assert.deepEqual(calls, [[.5, 400]]);
});

test("unsupported devices do not offer vibration", () => {
  assert.equal(rumbleOutput(null), null);
  assert.equal(rumbleOutput({ hapticActuators: [], vibrationActuator: {} }), null);
});
