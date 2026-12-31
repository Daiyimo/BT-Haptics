// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  APEX5_LAYOUT, APEX5_LOCAL_LAYOUT, BEITONG_FALLBACK_POSITIONS, apex5LocalPositions,
  apex5Positions, isApex5, nativeArt, nativeShoulders,
  nativeTestLabel, nativeTestName, physicalBinding, productImage, productOverlay
} from "../../src/BT-Haptics.Web/wwwroot/gamepad-model.js";

const apex = {
  brand: "flydigi", provider: "flydigi", pid: "2501", modelCode: "APEX5",
  name: "飞智八爪鱼5（APEX 5）", art: "flydigi/apex5-generic", input: true,
  access: "grip", outputVerified: false, shoulders: false
};

test("only explicitly known models receive dedicated art; unknown and Flydigi fall back to neutral", () => {
  assert.equal(productImage(null), "/kunpeng706d.png");
  assert.equal(productImage(null, true), "/kunpeng706d.png");
  assert.equal(isApex5(apex), true);
  for(const d of [{brand:"flydigi",pid:"2501",name:"APEX5-like"},
    {...apex,pid:"2502"}, {...apex,hardwareCapabilities:{model:{brand:"flydigi",code:"APEX6"}}}]){
    assert.equal(isApex5(d),false); assert.equal(productImage(d,true,true),null);
  }
  assert.equal(productImage(apex), null);
  assert.equal(productImage(apex, true), null);
  assert.equal(productImage({ brand: "flydigi", pid: "2502", name: "未知飞智" }), null);
  assert.equal(productImage({ brand: "unknown", name: "未知手柄" }), null);
  assert.equal(productImage({ brand: "unknown", art: "pad/514A" }), null);
  assert.equal(productImage({ brand: "beitong", art: "pad/514A" }), "/pad/514A");
  assert.equal(productImage({ brand: "beitong", art: "pad/../../private" }), null);
  assert.equal(productImage({ brand: "beitong", art: "kunpeng706d.png" }), "/kunpeng706d.png");
  assert.equal(productOverlay(apex), false);
  assert.equal(productOverlay({ brand: "beitong", art: "kunpeng706d.png" }), true);
});

test("known Beitong models without trusted art use the neutral schematic instead of 706D", () => {
  const missing = {
    brand: "beitong", pid: "5175", modelCode: "KP20A", art: null,
    input: true, nativeButtons: true, face: null
  };
  assert.equal(productImage(missing), null);
  assert.equal(productImage(missing, true), null);
  assert.equal(productOverlay(missing), false);
  const neutral = nativeArt(missing);
  assert.equal(neutral.kind, "neutral");
  assert.equal(neutral.src, null);
  assert.equal(neutral.overlay, "none");
  assert.equal(neutral.positions, null);
  assert.equal(neutral.shoulders, null);

  const kp70c = {
    brand: "beitong", pid: "5173", modelCode: "KP70C", art: null,
    input: true, nativeButtons: true, face: null
  };
  assert.equal(productImage(kp70c), "/kunpeng706d.png");
  assert.equal(productImage(kp70c, true), "/kunpeng706d.png");
  const legacy = nativeArt(kp70c);
  assert.equal(legacy.kind, "beitong");
  assert.equal(legacy.src, "/kunpeng706d.png");
  assert.deepEqual(legacy.positions[0], [631, 290]);

  const explicit = { brand: "beitong", modelCode: "KP20A", art: "kunpeng706d.png" };
  assert.equal(productImage(explicit), null, "conflicting model code and asset must never borrow 706D");
  assert.equal(productImage({ brand: "beitong", modelCode: "KP20A", art: "pad/5126" }), "/pad/5126");
  assert.equal(productImage({ brand: "unknown", modelCode: "KP70C" }), null);
  const calibrated = nativeArt({
    brand: "beitong", art: "pad/5149", nativeButtons: false,
    face: {
      lx: 110, ly: 124, rx: 283, ry: 187, dx: 176, dy: 186, fx: 351, fy: 132, step: 26,
      viewX: 174, menuX: 285, navY: 236, homeX: 248, homeY: 236
    }
  });
  assert.equal(calibrated.src, "/pad/5149");
  assert.deepEqual(calibrated.positions[8], [352, 465.75]);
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

  assert.match(art.label, /型号图片缺失/);
  for (const device of [apex, {brand:"beitong",modelCode:"KP70C",art:"kunpeng706d.png"}]) {
    const ambiguous = {...device, modelIdentityUncertain:true, pid:"5125"};
    assert.equal(productImage(ambiguous, true, true), null);
    const missing = nativeArt(ambiguous, true);
    assert.equal(missing.src,null);
    assert.equal(missing.overlay,"none");
    assert.match(missing.label,/设备识别异常.*5125/);
  }
  assert.equal(nativeArt({ brand: "unknown", name: "未知" }).kind, "neutral");
  assert.equal(nativeArt({ brand: "unknown", name: "未知" }).src, null);
  const preview = nativeArt(null);
  assert.equal(preview.kind, "preview");
  assert.equal(preview.src, "/kunpeng706d.png");
  assert.equal(preview.x, 81);
  assert.equal(preview.y, 76);
  assert.equal(preview.width, 738);
  assert.equal(preview.height, 552);
  assert.equal(preview.useDpad, true);
  assert.deepEqual(preview.positions, BEITONG_FALLBACK_POSITIONS);
  assert.deepEqual(preview.positions[8], [368.5, 197.5]);
  assert.deepEqual(preview.shoulders[4], { x: 168, y: 62, w: 127, h: 30, text: "LB" });
  assert.equal(preview.label, "北通鲲鹏70 6D · 未连接预览／默认示意");

  const legacyBeitong = nativeArt({ brand: "beitong", art: "kunpeng706d.png", nativeButtons: true });
  assert.equal(legacyBeitong.kind, "beitong");
  assert.equal(legacyBeitong.src, "/kunpeng706d.png");
  assert.equal(legacyBeitong.x, 81);
  assert.deepEqual(legacyBeitong.positions[0], [631, 290], "legacy 706D A overlay stays at its original position");
  assert.deepEqual(legacyBeitong.positions[11], [539, 352], "legacy 706D right stick stays at its original position");
  assert.equal(legacyBeitong.positions[4], null);
  assert.deepEqual(legacyBeitong.shoulders[7], { x: 606, y: 20, w: 127, h: 34, text: "RT" });
});

test("optional local APEX 5 sidecar uses one URL and independent photo geometry", () => {
  const scale = 900 / 492;
  const offset = (650 - 340 * scale) / 2;
  assert.equal(productImage(apex, false, true), "/apex5-local.png");
  assert.equal(productImage(apex, false, { localApex5: true }), "/apex5-local.png");
  assert.equal(productImage(apex, true, false), null,
    "the old localArt boolean keeps its existing meaning");
  assert.equal(productImage(null, false, true), "/kunpeng706d.png");
  assert.equal(productImage({ brand: "unknown" }, false, true), null);
  assert.equal(productImage({ brand: "beitong", modelCode: "KP70C", art: "kunpeng706d.png" }, false, true),
    "/kunpeng706d.png");

  const local = nativeArt(apex, true);
  assert.equal(local.kind, "apex5-local");
  assert.equal(local.src, "/apex5-local.png");
  assert.equal(local.x, 0);
  assert.ok(Math.abs(local.y - offset) < 1e-9);
  assert.equal(local.width, 900);
  assert.ok(Math.abs(local.height - 340 * scale) < 1e-9);
  assert.deepEqual(local.positions, apex5LocalPositions());
  assert.ok(Math.abs(local.positions[10][0] - 124 * scale) < 1e-9);
  assert.ok(Math.abs(local.positions[10][1] - (offset + 100 * scale)) < 1e-9);
  assert.ok(Math.abs(local.positions[0][0] - 365 * scale) < 1e-9);
  assert.ok(Math.abs(local.positions[0][1] - (offset + 130 * scale)) < 1e-9);
  assert.deepEqual(local.positions[16], null);
  assert.deepEqual(local.hiddenButtons, [6, 7, 16]);
  assert.equal(local.shoulders[4].text, "LB");
  assert.equal(local.shoulders[5].text, "RB");
  assert.equal(local.shoulders[6], undefined);
  assert.equal(local.shoulders[7], undefined);
  assert.ok(Math.abs(local.shoulders[4].x - 87 * scale) < 1e-9);
  assert.ok(Math.abs(local.shoulders[4].w - 88 * scale) < 1e-9);
  assert.equal(local.angles[8], -38);
  assert.equal(local.angles[9], 38);
  assert.equal(local.shapes[10].r, 28 * scale);
  assert.equal(local.shapes[0].r, 14 * scale);
  assert.equal(local.shapes[12].r, 11 * scale);
  assert.equal(local.shapes[8].angle, -38);
  assert.equal(local.shapes[9].angle, 38);
  assert.equal(APEX5_LOCAL_LAYOUT.center.home, null);

  const generic = nativeArt(apex);
  assert.equal(generic.src, null);
  assert.equal(generic.kind, "apex5");
  assert.equal(generic.shapes[10].r, APEX5_LAYOUT.leftStick.r);
  assert.equal(generic.shapes[0].r, APEX5_LAYOUT.face.a.r);
  assert.deepEqual(nativeArt(null, true).positions, BEITONG_FALLBACK_POSITIONS);
  const legacy = nativeArt({ brand: "beitong", art: "kunpeng706d.png", nativeButtons: true }, true);
  assert.equal(legacy.src, "/kunpeng706d.png");
  assert.equal(legacy.shapes[10].r, APEX5_LAYOUT.leftStick.r);
});

test("native test names describe brand and capability instead of reusing a Beitong label", () => {
  assert.equal(nativeTestName(null), "北通 706D 预览");
  assert.equal(nativeTestLabel(null), "BEITONG · 706D PREVIEW");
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
  assert.match(monitor, /M\.nativeArt\(nativeTarget, localApex5Available\(\)\)/);
  assert.match(monitor, /M\.nativeArt\(null\)/);
  assert.match(monitor, /test-preview-art/);
  assert.match(monitor, /viewBox="170 90 860 620"/);
  assert.match(monitor, /href="\/ps5\.png"/);
  assert.match(monitor, /M\.physicalBinding\(nativeTarget\)\.mode !== "observation"/);
});
