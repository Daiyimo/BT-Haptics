// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import test from "node:test";
import assert from "node:assert/strict";
import { request } from "../../src/BT-Haptics.Web/wwwroot/api.js";
import { bridgeReady } from "../../src/BT-Haptics.Web/wwwroot/dualsense.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";

test("request adds the mutation marker and returns ETag metadata", async () => {
  const originalFetch = globalThis.fetch;
  let seen;
  globalThis.fetch = async (path, options) => {
    seen = { path, options };
    return new Response(JSON.stringify({ ok: true }), {
      status: 200, headers: { "content-type": "application/json", etag: '"abc"' }
    });
  };
  try {
    const result = await request("/api/test", { method: "POST", body: "{}" }, true);
    assert.equal(seen.options.headers.get("X-BT-Haptics-Request"), "1");
    assert.equal(seen.options.headers.get("Content-Type"), "application/json");
    assert.deepEqual(result, { data: { ok: true }, tag: '"abc"' });
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("request preserves HTTP status on API errors", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response(JSON.stringify({ error: "冲突" }), {
    status: 412, headers: { "content-type": "application/json" }
  });
  try {
    await assert.rejects(request("/api/session/start", { method: "POST", body: "{}" }),
      error => error.status === 412 && error.message === "冲突");
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("bridgeReady requires a connected running bridge session", () => {
  state.serviceDisconnected = false;
  const session = { state: "running", running: true, dualSenseStage: "native-ready" };
  assert.equal(bridgeReady(session), true);
  assert.equal(bridgeReady({ ...session, dualSenseStage: "starting" }), false);
  state.serviceDisconnected = true;
  assert.equal(bridgeReady(session), false);
  state.serviceDisconnected = false;
});
