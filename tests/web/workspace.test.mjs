// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const code = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/workspace.js", import.meta.url), "utf8");

test("status polling releases its lock before loading the active device", () => {
  const start = code.indexOf("export async function pollStatus()");
  const end = code.indexOf("function ownerWithoutLoadedProfile", start);
  assert.ok(start >= 0 && end > start, "pollStatus section must exist");
  const poll = code.slice(start, end);
  const release = poll.indexOf("statusPolling = false;");
  const load = poll.indexOf("await loadDeviceData(");
  assert.ok(release >= 0 && load > release, "loadDeviceData must run after statusPolling is released");
  assert.match(poll, /if \(loadOwner && revision === statusApplied/);
});

test("device data loading settles each request independently", () => {
  const start = code.indexOf("async function loadDeviceData(");
  const end = code.indexOf("export async function loadOptions", start);
  assert.ok(start >= 0 && end > start, "loadDeviceData section must exist");
  const load = code.slice(start, end);
  assert.match(load, /Promise\.allSettled\(\[/);
  assert.doesNotMatch(load, /Promise\.all\(/);
  assert.match(load, /部分配置读取失败/);
});

test("background refresh reacts to dsBridge changes and stale device results are dropped", () => {
  assert.match(code, /JSON\.stringify\(d\.dsBridge\) === JSON\.stringify\(previousDevices\[i\]\.dsBridge\)/);
  const start = code.indexOf("async function retryMissingData(");
  const end = code.indexOf("function renderDevices", start);
  const retry = code.slice(start, end);
  assert.match(retry, /device\.id === state\.selectedId/);
});
