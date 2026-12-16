// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import test from "node:test";
import assert from "node:assert/strict";
import { download, request, setApiToken } from "../../src/BT-Haptics.Web/wwwroot/api.js";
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
  setApiToken("test-token");
  try {
    const result = await request("/api/test", { method: "POST", body: "{}" }, true);
    assert.equal(seen.options.headers.get("X-BT-Haptics-Token"), "test-token");
    assert.equal(seen.options.headers.get("X-BT-Haptics-Request"), "1");
    assert.equal(seen.options.headers.get("Content-Type"), "application/json");
    assert.deepEqual(result, { data: { ok: true }, tag: '"abc"' });
  } finally {
    globalThis.fetch = originalFetch;
    setApiToken("");
  }
});

test("request preserves HTTP status on API errors", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response(JSON.stringify({ error: "冲突" }), {
    status: 412, headers: { "content-type": "application/json" }
  });
  setApiToken("test-token");
  try {
    await assert.rejects(request("/api/session/start", { method: "POST", body: "{}" }),
      error => error.status === 412 && error.message === "冲突");
  } finally {
    globalThis.fetch = originalFetch;
    setApiToken("");
  }
});

test("request requires a local token before it calls fetch", async () => {
  const originalFetch = globalThis.fetch;
  let called = false;
  globalThis.fetch = async () => { called = true; throw new Error("fetch must not be called"); };
  setApiToken("");
  try {
    await assert.rejects(request("/api/status"), error =>
      error.message === "缺少本地访问令牌，请从托盘菜单重新打开配置页面。");
    assert.equal(called, false);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("request turns a timeout into a readable error and aborts fetch", async () => {
  const originalFetch = globalThis.fetch;
  let aborted = false;
  globalThis.fetch = (path, options) => new Promise((_, reject) => {
    options.signal.addEventListener("abort", () => {
      aborted = true;
      reject(Object.assign(new Error("aborted"), { name: "AbortError" }));
    });
  });
  setApiToken("test-token");
  try {
    await assert.rejects(request("/api/status", { timeoutMs: 20 }), error =>
      /请求超时（20 毫秒）/.test(error.message));
    assert.equal(aborted, true);
  } finally {
    globalThis.fetch = originalFetch;
    setApiToken("");
  }
});

test("request forwards a caller abort signal", async () => {
  const originalFetch = globalThis.fetch;
  const controller = new AbortController();
  globalThis.fetch = (path, options) => new Promise((_, reject) => {
    options.signal.addEventListener("abort", () =>
      reject(Object.assign(new Error("cancelled"), { name: "AbortError" })));
  });
  setApiToken("test-token");
  try {
    const pending = request("/api/audio/render-formats", { signal: controller.signal, timeoutMs: 5000 });
    controller.abort();
    await assert.rejects(pending, error => error.name === "AbortError");
  } finally {
    globalThis.fetch = originalFetch;
    setApiToken("");
  }
});

test("download sends the token and uses the server supplied filename", async () => {
  const originalFetch = globalThis.fetch;
  let seen;
  globalThis.fetch = async (path, options) => {
    seen = { path, options };
    return new Response("{\"version\":1}", {
      status: 200,
      headers: {
        "content-type": "application/json",
        "content-disposition": "attachment; filename*=UTF-8''%E9%A2%84%E8%AE%BE.json"
      }
    });
  };
  setApiToken("test-token");
  try {
    const file = await download("/api/devices/5173/presets/export", "fallback.json");
    assert.equal(seen.options.headers.get("X-BT-Haptics-Token"), "test-token");
    assert.equal(file.name, "预设.json");
    assert.equal(await file.blob.text(), "{\"version\":1}");
  } finally {
    globalThis.fetch = originalFetch;
    setApiToken("");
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
