const { test } = require('node:test');
const assert = require('node:assert/strict');
const { buildRhythmTriggerProfile } = require('../../src/BT-Haptics.Web/wwwroot/trigger-tuning.js');
test('rhythm plan isolates trigger filtering, removes sustained resistance and preserves existing motor settings', () => {
  const profile = { trigger: false, kick: 30, frequency: 25, dialogue: true, dialogueStrength: 80, bgm: true,
    channels: [{ gain: 65 }, null, { gain: 45 }, null, { gain: 55, points: [[0,0],[.5,1],[1,0]] }, null],
    triggers: { left: { strength: 50, base: 20, frequency: 27 }, right: { strength: 0, frequency: 18 } } };
  const before = structuredClone(profile);
  const rhythm = buildRhythmTriggerProfile(profile, { linear: false });
  assert.deepEqual(profile, before);
  assert.deepEqual(rhythm.channels.slice(0,4), profile.channels.slice(0,4));
  assert.equal(rhythm.trigger, true);
  assert.equal(rhythm.dialogueStrength, 0);
  assert.equal(rhythm.bgm, false);
  assert.equal(rhythm.channels[4].gain, 40);
  assert.equal(rhythm.channels[4].points, null);
  assert.deepEqual(rhythm.channels[4].curve, [90,75,20,0,0,0,0]);
  assert.equal(rhythm.triggers.left.base, 0);
  assert.equal(rhythm.triggers.left.strength, 30);
  assert.equal(rhythm.triggers.right.strength, 0);
  assert.equal(rhythm.triggers.left.frequency, 27);
  assert.equal(rhythm.triggers.right.frequency, 18);
});
test('legacy profiles without per-side overrides produce complete settings', () => {
  const rhythm = buildRhythmTriggerProfile({ kick: 24, frequency: 20 }, { linear: true });
  assert.equal(rhythm.channels.length, 6);
  assert.equal(rhythm.channels[5].sensitivity, 70);
  assert.equal(rhythm.triggers.right.strength, 24);
});
