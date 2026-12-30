// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  APEX5_LAYOUT, apex5Positions, isApex5, nativeArt, nativeShoulders,
  nativeTestLabel, nativeTestName, physicalBinding, productImage, productOverlay
} from "../../src/BT-Haptics.Web/wwwroot/gamepad-model.js";

const apex = {
  brand: "flydigi", provider: "flydigi", pid: "2501", modelCode: "APEX5",
  name: "飞智八爪鱼5（APEX 5）", art: "flydigi/apex5-generic", input: true,
  access: "grip", outputVerified: false, shoulders: false
};

test("only explicitly known models receive dedicated art; unknown and Flydigi fall back to neutral", () => {
  assert.equal(productImage(null), "/kunpeng706d.png");
  assert.equal(productImage(null, true), "/device-kp70c.jpg");
  assert.equal(isApex5(apex), true);
  assert.equal(productImage(apex), "/flydigi-apex5-generic.svg");
  assert.equal(productImage(apex, true), "/flydigi-apex5-generic.svg");
  assert.equal(productImage({ brand: "flydigi", pid: "2502", name: "未知飞智" }), "/public-pad.svg");
  assert.equal(productImage({ brand: "unknown", name: "未知手柄" }), "/public-pad.svg");
  assert.equal(productImage({ brand: "unknown", art: "pad/514A" }), "/public-pad.svg");
  assert.equal(productImage({ brand: "beitong", art: "pad/514A" }), "/pad/514A");
  assert.equal(productImage({ brand: "beitong", art: "pad/../../private" }), "/public-pad.svg");
  assert.equal(productImage({ brand: "beitong", art: "kunpeng706d.png" }), "/kunpeng706d.png");
  assert.equal(productOverlay(apex), false);
  assert.equal(productOverlay({ brand: "beitong", art: "kunpeng706d.png" }), true);
});

test("known Beitong models without trusted art use the neutral schematic instead of 706D", () => {
  const missing = {
    brand: "beitong", pid: "5175", modelCode: "KP20A", art: null,
    input: true, nativeButtons: true, face: null
  };
  assert.equal(productImage(missing), "/public-pad.svg");
  assert.equal(productImage(missing, true), "/public-pad.svg");
  assert.equal(productOverlay(missing), false);
  const neutral = nativeArt(missing);
  assert.equal(neutral.kind, "neutral");
  assert.equal(neutral.src, "/public-pad.svg");
  assert.equal(neutral.overlay, "none");
  assert.equal(neutral.positions, null);
  assert.equal(neutral.shoulders, null);

  const kp70c = {
    brand: "beitong", pid: "5173", modelCode: "KP70C", art: null,
    input: true, nativeButtons: true, face: null
  };
  assert.equal(productImage(kp70c), "/kunpeng706d.png");
  assert.equal(productImage(kp70c, true), "/device-kp70c.jpg");
  const legacy = nativeArt(kp70c);
  assert.equal(legacy.kind, "beitong");
  assert.equal(legacy.src, "/kunpeng706d.png");
  assert.deepEqual(legacy.positions[0], [631, 290]);

  const explicit = { brand: "beitong", modelCode: "KP20A", art: "kunpeng706d.png" };
  assert.equal(productImage(explicit), "/kunpeng706d.png");
  assert.equal(productImage({ brand: "beitong", modelCode: "KP20A", art: "pad/5126" }), "/pad/5126");
  assert.equal(productImage({ brand: "unknown", modelCode: "KP70C" }), "/public-pad.svg");
});

test("APEX 5 artwork, test overlay and layout coordinates share one source", () => {
  const art = nativeArt(apex);
  assert.equal(art.kind, "apex5");
  assert.equal(art.src, productImage(apex));
  assert.equal(art.overlay, "apex5");
  assert.deepEqual(art.positions, apex5Positions());
  assert.deepEqual(art.positions[0], [APEX5_LAYOUT.face.a.x, APEX5_LAYOUT.face.a.y]);
  assert.deepEqual(art.positions[3], [APEX5_LAYOUT.face.y.x, APEX5_LAYOUT.face.y.y]);
  assert.deepEqual(art.positions[10], [APEX5_LAYOUT.leftStick.x, APEX5_LAYOUT.leftStick.y]);
  assert.deepEqual(art.positions[11], [APEX5_LAYOUT.rightStick.x, APEX5_LAYOUT.rightStick.y]);
  assert.deepEqual(art.positions[12], [APEX5_LAYOUT.dpad.up.x, APEX5_LAYOUT.dpad.up.y]);
  assert.deepEqual(art.positions[15], [APEX5_LAYOUT.dpad.right.x, APEX5_LAYOUT.dpad.right.y]);
  assert.deepEqual(nativeShoulders(apex)[4], { ...APEX5_LAYOUT.shoulders.lb, text: "LB" });
  assert.deepEqual(nativeShoulders(apex)[7], { ...APEX5_LAYOUT.shoulders.rt, text: "RT" });
  assert.equal(art.positions[0][1] > art.positions[3][1], true, "A must sit below Y");
  assert.equal(art.positions[2][0] < art.positions[1][0], true, "X must sit left of B");

  const svg = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/flydigi-apex5-generic.svg", import.meta.url), "utf8");
  assert.match(svg, /<rect x="330" y="124" width="240" height="42"/);
  assert.match(svg, /<circle cx="315" cy="315" r="52"\/>/);
  assert.match(svg, /<circle cx="585" cy="375" r="52"\/>/);
  assert.match(svg, /<rect x="176" y="40" width="132" height="58"/);
  assert.match(svg, /<rect x="592" y="40" width="132" height="58"/);
  assert.match(svg, /<rect x="176" y="112" width="132" height="40"/);
  assert.match(svg, /<rect x="592" y="112" width="132" height="40"/);
  assert.match(svg, /<path d="M435 282h30v33h33v30h-33v33h-30v-33h-33v-30h33Z"/);
  assert.match(svg, /<text x="695" y="293">Y<\/text>/);
  assert.match(svg, /<text x="755" y="343">B<\/text>/);
  assert.match(svg, /<text x="635" y="343">X<\/text>/);
  assert.match(svg, /<text x="695" y="393">A<\/text>/);
  assert.doesNotMatch(svg, /<image\b|href=|data:image|M1|背部|背键|北通/);
  assert.match(svg, /项目自绘，非厂商素材/);

  const neutral = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/public-pad.svg", import.meta.url), "utf8");
  assert.match(neutral, /viewBox="0 0 900 675"/);
  assert.doesNotMatch(neutral, /北通|706D|kunpeng/i);
  assert.equal(nativeArt({ brand: "unknown", name: "未知" }).kind, "neutral");
  assert.equal(nativeArt({ brand: "unknown", name: "未知" }).src, "/public-pad.svg");
  assert.equal(nativeArt(null).src, "/public-pad.svg");

  const legacyBeitong = nativeArt({ brand: "beitong", art: "kunpeng706d.png", nativeButtons: true });
  assert.equal(legacyBeitong.kind, "beitong");
  assert.equal(legacyBeitong.src, "/kunpeng706d.png");
  assert.equal(legacyBeitong.x, 81);
  assert.deepEqual(legacyBeitong.positions[0], [631, 290], "legacy 706D A overlay stays at its original position");
  assert.deepEqual(legacyBeitong.positions[11], [539, 352], "legacy 706D right stick stays at its original position");
  assert.equal(legacyBeitong.positions[4], null);
  assert.deepEqual(legacyBeitong.shoulders[7], { x: 606, y: 20, w: 127, h: 34, text: "RT" });
});

test("native test names describe brand and capability instead of reusing a Beitong label", () => {
  assert.equal(nativeTestName(apex), "飞智 XInput 观察");
  assert.equal(nativeTestLabel(apex), "FLYDIGI · UNBOUND XINPUT");
  assert.equal(nativeTestName({ brand: "beitong", nativeButtons: true }), "北通原生测试");
  assert.equal(nativeTestName({ brand: "beitong", nativeButtons: false }), "北通 XInput 测试");
  assert.equal(nativeTestLabel({ brand: "beitong", nativeButtons: true }), "BEITONG · NATIVE");
  assert.equal(nativeTestName({ brand: "unknown" }), "手柄输入测试");
  assert.equal(nativeTestLabel({ brand: "unknown" }), "XINPUT · INPUT TEST");
});

test("physical binding is a fail-closed read-only boundary for future IG00 mapping", () => {
  assert.deepEqual(physicalBinding(apex), {
    mode: "observation", verified: false, brand: "flydigi", reason: "unbound-xinput"
  });
  assert.equal(physicalBinding({ brand: "beitong", candidate: true, nativeButtons: true }).mode, "observation");
  assert.equal(physicalBinding({ brand: "beitong", outputVerified: false, nativeButtons: true }).mode, "observation");
  assert.equal(physicalBinding({ brand: "beitong", access: "readonly", nativeButtons: true }).mode, "observation");
  assert.equal(physicalBinding({ brand: "beitong", nativeButtons: true }).mode, "native");
  assert.equal(physicalBinding({ brand: "beitong", nativeButtons: false }).mode, "mapped");
  assert.equal(physicalBinding({ brand: "unknown" }).mode, "observation");
  assert.equal(physicalBinding(null).mode, "none");

  const monitor = readFileSync(new URL("../../src/BT-Haptics.Web/wwwroot/gamepad-monitor.js", import.meta.url), "utf8");
  assert.match(monitor, /const art = M\.nativeArt\(nativeTarget\)/);
  assert.match(monitor, /viewBox="170 90 860 620"/);
  assert.match(monitor, /href="\/ps5\.png"/);
  assert.match(monitor, /M\.physicalBinding\(nativeTarget\)\.mode !== "observation"/);
});
