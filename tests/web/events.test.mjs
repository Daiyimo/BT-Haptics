// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const source = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/events.js", import.meta.url), "utf8");

test("window focus refreshes devices without granting battery activity", () => {
  const start = source.indexOf("const refreshIdleDevices");
  const end = source.indexOf('window.addEventListener("focus", refreshIdleDevices)', start);
  assert.ok(start >= 0 && end > start, "focus refresh handler must exist");
  const focus = source.slice(start, end);
  assert.match(focus, /refreshDevices\(null, false, false\)/);
  assert.doesNotMatch(focus, /refreshDevices\(null, false, true\)/);
  assert.doesNotMatch(focus, /activity=1/);
});
