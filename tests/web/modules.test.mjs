// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { gameMixes, gameLevels, buildGameProfile } from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
import { buildMusicRhythmProfile } from "../../src/BT-Haptics.Web/wwwroot/trigger-tuning.js";
import { previewLevels } from "../../src/BT-Haptics.Web/wwwroot/six-channel-preview.js";

test("one module entry and no cyclic imports or window helpers", async () => {
  const root = new URL("../../src/BT-Haptics.Web/wwwroot/", import.meta.url);
  const source = name => readFileSync(new URL(name, root), "utf8");
  assert.deepEqual(source("index.html").match(/<script[^>]+>/g), ['<script type="module" src="/app.js">']);
  const visited = new Set();
  function visit(name, path) {
    assert.ok(!path.includes(name), [...path, name].join(" -> "));
    if (visited.has(name)) return;
    const code = source(name);
    assert.doesNotMatch(code, /Object\.assign\(window|window\.(state|GamepadTestModel)/);
    for (const [,dep] of code.matchAll(/^\s*import .*?["']\.\/([^"']+)["']/gm))
      visit(dep, [...path, name]);
    visited.add(name);
  }
  visit("app.js", []);
  for (const name of visited) if (name !== "app.js") await import(new URL(name, root));
});

test("all game mixes and music preview work without classic script globals", () => {
  for (const mix of gameMixes) {
    const profile = buildGameProfile(mix, gameLevels(mix));
    assert.equal(profile.gamePreset, mix.id);
    assert.equal(previewLevels(profile, "impact").length, 6);
  }
  const music = buildMusicRhythmProfile({}, { shoulders:true });
  assert.deepEqual(previewLevels(music, "impact"), [35,35,40,40,18,18]);
});

test("wwwroot API calls go through the authenticated client", () => {
  const root = new URL("../../src/BT-Haptics.Web/wwwroot/", import.meta.url);
  for (const name of readdirSync(root).filter(name => name.endsWith(".js") && name !== "api.js")) {
    const code = readFileSync(new URL(name, root), "utf8");
    assert.doesNotMatch(code, /\bfetch\s*\(/, `${name} must use api.js instead of fetch()`);
    assert.doesNotMatch(code, /window\.location\.href\s*=/, `${name} must not navigate to an API without a token header`);
  }
});
