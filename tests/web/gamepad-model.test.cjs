const { test } = require('node:test');
const assert = require('node:assert/strict');
const M = require('../../src/BT-Haptics.Web/wwwroot/gamepad-model.js');
const pad = (id, index = 0) => ({ id, index, connected: true });

test('native and DualSense lists remain separate, including sparse slots and Edge IDs', () => {
  const native = pad('Xbox 360 Controller (XInput STANDARD GAMEPAD)', 2);
  const ds = pad('Wireless Controller (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)', 3);
  const ps4 = pad('Wireless Controller (Vendor: 054c Product: 09cc)', 4);
  const all = [null, { ...native, connected: false }, native, ds, ps4];
  assert.deepEqual(M.candidates(all, 'native'), [native]);
  assert.deepEqual(M.candidates(all, 'dualsense'), [ds]);
  assert.notEqual(M.key(native), M.key(pad('Different controller', 2)));
});

test('standard labels use physical positions, while unmapped buttons stay raw', () => {
  assert.equal(M.label(0, 'native'), 'A');
  assert.equal(M.label(0, 'dualsense'), '×');
  assert.equal(M.label(2, 'dualsense'), '□');
  assert.equal(M.label(17, 'dualsense'), '触摸板按下');
  assert.equal(M.label(17, 'native'), 'B17');
  assert.equal(M.label(0, 'dualsense', false), 'B0');
});

test('analog triggers preserve partial pressure and invalid input cannot poison graphs', () => {
  assert.equal(M.buttonValue({ value: .371, pressed: false }), .371);
  assert.equal(M.buttonValue({ value: 9 }), 1);
  assert.equal(M.axis(NaN), 0);
  assert.equal(M.axis(-3), -1);
});

test('circle error requires a sufficiently complete sweep and never calls a center sample a sweep', () => {
  const bins = [];
  M.circleSample(bins, .01, .01);
  assert.equal(M.circleResult(bins).coverage, 0);
  M.circleSample(bins, 1, 0);
  assert.equal(M.circleResult(bins).error, null);
  for (let i = 0; i < 24; i++) {
    const angle = -Math.PI + (i + .5) / 24 * 2 * Math.PI;
    M.circleSample(bins, Math.cos(angle), Math.sin(angle));
  }
  assert.equal(M.circleResult(bins).coverage, 24);
  assert.ok(M.circleResult(bins).error < 1e-10);
});
