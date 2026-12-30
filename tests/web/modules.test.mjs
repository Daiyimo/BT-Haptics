// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { gameMixes, gameLevels, buildGameProfile } from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
import { buildMusicRhythmProfile } from "../../src/BT-Haptics.Web/wwwroot/trigger-tuning.js";
import { previewLevels, replayBins } from "../../src/BT-Haptics.Web/wwwroot/six-channel-preview.js";
import { s6, deviceFor } from "./hardware-capabilities-fixtures.mjs";

test("WAV replay bins keep peak, ordering and partial final block", () => {
  const rows = ["ms,lb,rb,left,right,lt,rt,speech","2.5,255,0,0,0,0,0,100","5,0,0,128,0,0,0,100",
    "7.5,0,0,0,0,0,0,100","10,0,0,0,0,0,255,100","12.5,0,0,0,0,51,0,100"];
  assert.deepEqual(replayBins(rows.join("\r\n")), [[100,0,50,0,0,100],[0,0,0,0,20,0]]);
  const profile = buildGameProfile(gameMixes[0],gameLevels(gameMixes[0]));
  assert.equal(profile.voiceFilter,"balanced");
  assert.equal(profile.impactProtection,true);
  assert.ok(!profile.adapterInput);
});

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
  const music = buildMusicRhythmProfile({}, deviceFor(s6()));
  assert.deepEqual(previewLevels(music, "impact"), [35,35,40,40,18,18]);
});

test("rhythm starters keep system audio and separate dash and singing settings", () => {
  const build = id => {
    const game = gameMixes.find(item => item.id === id);
    return buildGameProfile(game, gameLevels(game));
  };
  for (const id of ["hollow-knight","star-rail","rhythm-action"]) {
    const p = build(id);
    assert.equal(p.audioResponse, "rhythm");
    assert.ok(p.trigger && p.focusEffects && p.harmonicSuppression && !p.adaptiveResistance);
    assert.equal(p.triggerPress, id === "hollow-knight");
  }
  assert.equal(build("star-rail").voiceFilter, "strict");
  assert.equal(build("dead-cells").audioResponse, "adaptive");
  assert.equal(buildMusicRhythmProfile(build("star-rail"), {shoulders:true}).focusEffects, false);
});

test("Zelda effects-first preset keeps focus, harmonic suppression and impact protection", () => {
  const game = gameMixes.find(item => item.id === "zelda-totk");
  assert.ok(game, "Zelda preset must be selectable");
  const profile = buildGameProfile(game, gameLevels(game));
  assert.equal(profile.audioResponse, "rhythm");
  assert.equal(profile.focusEffects, true);
  assert.equal(profile.harmonicSuppression, true);
  assert.equal(profile.impactProtection, true);
  assert.ok(!profile.autoGain);
  assert.equal(profile.shoulder, false);
  assert.equal(profile.dialogueStrength, 0);
  assert.equal(profile.gamePreset, "zelda-totk");
});

test("wwwroot API calls go through the authenticated client", () => {
  const root = new URL("../../src/BT-Haptics.Web/wwwroot/", import.meta.url);
  for (const name of readdirSync(root).filter(name => name.endsWith(".js") && name !== "api.js")) {
    const code = readFileSync(new URL(name, root), "utf8");
    assert.doesNotMatch(code, /\bfetch\s*\(/, `${name} must use api.js instead of fetch()`);
    assert.doesNotMatch(code, /window\.location\.href\s*=/, `${name} must not navigate to an API without a token header`);
  }
});
