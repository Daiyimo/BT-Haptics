// SPDX-License-Identifier: GPL-3.0-only
// Optional local differential test against BetopGame 2.6.2. No HID, Electron,
// native extensions, real timers or client configuration are loaded.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { openSync, readSync, closeSync } from "node:fs";
import { runInNewContext } from "node:vm";

if (!process.argv[2]) throw Error("Expected path to BetopGame resources/app/20261202.asar");
const fd = openSync(process.argv[2], "r");
function bytes(offset, size) {
  assert(Number.isSafeInteger(offset) && offset >= 0);
  assert(Number.isSafeInteger(size) && size > 0 && size < 2_000_000);
  const data = Buffer.alloc(size);
  assert.equal(readSync(fd, data, 0, size, offset), size);
  return data;
}
const header = bytes(0, 16);
const files = JSON.parse(bytes(16, header.readUInt32LE(12)).toString()).files;
function pinned(name, sha) {
  const { offset, size } = files[name];
  const data = bytes(8 + header.readUInt32LE(4) + Number(offset), size);
  assert.equal(createHash("sha256").update(data).digest("hex"), sha, "Unsupported client revision: " + name);
  return data.toString().replaceAll("\r", "");
}
const kp = pinned("kp70c.js", "7302e09c97bec33c40fd017c38e82d52a713a8a52c70e35cdabdc7dfde4f8325").split("\n");
const helper = pinned("profile_helper.js", "6159fb36eab6edcca98b79ae3a961f892e52b798ad3b579d8e9f54c013c479e2");
closeSync(fd);

// Only use the pinned serializer, field layout, diff, sync, acknowledgement
// and save decision. Never start the client or evaluate its transport code.
const pick = (a, b) => kp.slice(a - 1, b).join("\n");
const client = [
  "const profile_js = (() => {",
  helper.split("var testproj_o")[0],
  "return { profiledata_provider, calc_sum }; })();",
  "const ENUM_PROFILE_MODE = { INPUT: 0, OUTPUT: 1 };",
  pick(6, 8), pick(17, 21), pick(297, 303), pick(312, 312), pick(315, 315),
  pick(324, 326), pick(465, 802), pick(1412, 1413),
  pick(2216, 2228), pick(2351, 2368), pick(2783, 2818), pick(2865, 2985), pick(3140, 3145),
  "const appconfigfunc = {", pick(3171, 3208), pick(3396, 3406), "};",
  "function ack(data) {", pick(1709, 1710), "if (false) {}", pick(1928, 2085), "}",
].join("\n");

function scenario(temporary, pending, dongle, seed) {
  const events = [];
  let clock = 0;
  const now = () => clock, applog = () => {}, clearInterval = () => {}, setInterval = () => 1;
  // Simulate a successful save reply for the control groups, avoiding retries.
  const registerDataCB = (_, callback) => callback("021300");
  const chartoHex = v => (v & 255).toString(16).padStart(2, "0");
  const hextoChar = s => parseInt(s, 16);
  const hextoShort = s => hextoChar(s.slice(0, 2)) + 256 * hextoChar(s.slice(2));
  const store = { dataInit: true };
  const ready = { baseconfiginit: true, fwinfoinit: true, fwinfo_remote_init: true, presyncinit: true,
    syncinit: true, baseinfoinit: true, globalconfiginit: true };
  const appset = { connstatus: ["1"], dongle_mode: dongle, init_state: ready, reload_state: ready,
    data_state: { baseconfig_mask: (1 << Math.ceil(PROFILE_SIZE / 48)) - 1 } };
  const globalconfigData = { raw: [] }, globalconfigDataNew = globalconfigData;
  const original = Array.from({ length: PROFILE_SIZE }, (_, i) => (i * 37 + seed) & 255);
  for (const profile of [baseconfigData, baseconfigDataNew]) profile.attachRaw(original.slice());
  const fields = ["config_base_index0.light_rgb", "config_adv_led.light_rgb_left", "config_adv_led.light_rgb_right",
    "config_base_index0.light_type", "config_base_index0.light_off", "config_base_index0.shake_flick",
    "config_adv_led.light_type", "config_adv_led.light_off_left", "config_adv_led.light_off_right",
    "config_adv_led.animate_type"];
  function sendPack(device, name, hex) {
    if (device !== 0 || !["setProfileData", "saveAppConfig"].includes(name)) throw Error(name);
    const data = hex.match(/../g).map(hextoChar);
    events.push({ clock, name, data });
    if (name === "setProfileData") {
      const sum = profile_js.calc_sum(data.slice(4), 0, data.length - 4);
      ack(hex.slice(0, 8) + chartoHex(sum) + chartoHex(sum >> 8));
    }
  }
  function color(values, skipSave) {
    appconfigfunc.app_setBaseConfig(Object.fromEntries(fields.map((key, i) => [key, values[i]])), 0, skipSave);
  }
  const snapshot = fields.map(key => {
    const [section, field] = key.split(".");
    return baseconfigData.data[section][field];
  });
  if (pending) setModifyFlag();
  color([0x123456, 0xabcdef, 0x789abc, 1, 0, 0, 1, 0, 0, 2], temporary);
  const synced = fields.map(key => {
    const [section, field] = key.split(".");
    return baseconfigData.data[section][field];
  });
  for (clock = 500; clock <= 2500; clock += 500) _syncConfig();
  if (temporary && !pending) {
    color([0, 0, 0, 1, 1, 0, 1, 1, 1, 2], true);
    clock += 500;
    color(snapshot, true);
    for (; clock <= 6000; clock += 500) _syncConfig();
  }
  return JSON.stringify({ events, synced, restored: baseconfigData.raw.every((v, i) => v === original[i]) });
}

for (const dongle of [false, true]) {
  for (const [temporary, pending, seed] of [[false, false, 11], [true, false, 11], [true, false, 14], [true, true, 11]]) {
    const source = "(" + scenario.toString().replace("{", () => "{\n" + client + "\n") +
      ")(" + [temporary, pending, dongle, seed].join(",") + ")";
    const { events, synced, restored } = JSON.parse(runInNewContext(source, Object.create(null), { timeout: 1500 }));
    assert.deepEqual(synced, [0x123456, 0xabcdef, 0x789abc, 1, 0, 0, 1, 0, 0, 2]);
    const saves = events.filter(e => e.name === "saveAppConfig");
    const writes = events.filter(e => e.name === "setProfileData");
    const clean = temporary && !pending;
    assert.deepEqual(saves.map(e => e.clock), clean ? [] : [1000]);
    assert.equal(writes.length, clean ? 3 : 1);
    assert.equal(restored, clean);
    const original = Array.from({ length: 48 }, (_, i) => (i * 37 + seed) & 255);
    const expected = original.slice();
    expected.splice(4, 5, 1, 0x56, 0x34, 0x12, original[8] & ~0x41);
    expected.splice(20, 7, 1, 0xef, 0xcd, 0xab, 0xbc, 0x9a, 0x78);
    expected[28] = 8;
    expected[29] &= ~3;
    assert.deepEqual(writes[0].data.slice(4), expected);
    if (clean) {
      expected.fill(0, 5, 8);
      expected.fill(0, 21, 27);
      expected[8] |= 0x40;
      expected[28] |= 3;
      assert.deepEqual(writes[1].data.slice(4), expected);
      assert.deepEqual(writes[2].data.slice(4), original);
    }
    console.log(JSON.stringify({ dongle, temporary, pending, seed, syncs: writes.length, saves: saves.length, restored }));
  }
}
