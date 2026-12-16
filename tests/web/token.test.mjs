// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";

const moduleUrl = new URL("../../src/BT-Haptics.Web/wwwroot/token.js", import.meta.url).href;

test("a new launch token wins over stale read-only session storage", async () => {
  globalThis.sessionStorage = {
    getItem: () => "previous-launch",
    setItem() { throw new Error("storage full"); },
    removeItem() { throw new Error("read only"); }
  };
  try {
    const mod = await import(`${moduleUrl}?readonly`);
    assert.equal(mod.getApiToken(), "previous-launch");
    mod.setApiToken("new-launch");
    assert.equal(mod.getApiToken(), "new-launch");
    mod.setApiToken("");
    assert.equal(mod.getApiToken(), "");
  } finally { delete globalThis.sessionStorage; }
});

test("captures a fragment token into sessionStorage and cleans the address", async () => {
  const stored = new Map();
  let replaced = null;
  const location = { hash: "#bth-token=AbC123&view=tuning", pathname: "/release/", search: "?x=1" };
  globalThis.window = {};
  globalThis.sessionStorage = {
    getItem: key => stored.get(key) ?? null,
    setItem: (key, value) => stored.set(key, value),
    removeItem: key => stored.delete(key)
  };
  globalThis.location = location;
  globalThis.history = {
    replaceState: (_state, _title, url) => {
      replaced = url;
      location.hash = url.includes("#") ? url.slice(url.indexOf("#")) : "";
    }
  };
  try {
    const mod = await import(`${moduleUrl}?capture`);
    assert.equal(mod.getApiToken(), "AbC123");
    assert.equal(stored.get("bth-api-token"), "AbC123");
    assert.equal(replaced, "/release/?x=1#view=tuning");
    assert.equal(location.hash, "#view=tuning");
    location.hash = "";
    assert.equal(mod.captureApiToken(), "AbC123");
  } finally {
    delete globalThis.window;
    delete globalThis.sessionStorage;
    delete globalThis.location;
    delete globalThis.history;
  }
});

test("keeps the token in memory when storage is unavailable", async () => {
  delete globalThis.window;
  delete globalThis.sessionStorage;
  delete globalThis.location;
  delete globalThis.history;
  const mod = await import(`${moduleUrl}?memory`);
  mod.setApiToken("in-memory");
  assert.equal(mod.getApiToken(), "in-memory");
  mod.setApiToken("");
  assert.equal(mod.getApiToken(), "");
});
