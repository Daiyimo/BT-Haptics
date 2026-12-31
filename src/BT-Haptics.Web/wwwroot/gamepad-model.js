// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo

// A single artwork URL drives the list, the selected product and its test diagram.
const BEITONG_FACE_ART = /^pad\/[0-9a-f]{4}(?:\.svg)?$/i;

export function isFlydigi(device) {
  return device?.brand === "flydigi" || device?.provider === "flydigi";
}

export function isApex5(device) {
  if (!isFlydigi(device) || device.modelIdentityUncertain) return false;
  const model = device?.hardwareCapabilities?.model;
  if (model?.brand && model.brand !== "flydigi") return false;
  const pids = [device.pid,model?.productId].filter(Boolean);
  if (pids.some(p => String(p).toLowerCase() !== "2501")) return false;
  const codes = [device.modelCode,model?.code].filter(Boolean);
  return codes.length > 0 && codes.every(code => String(code).toUpperCase() === "APEX5");
}

// Only an explicitly identified model may receive a model-specific picture.
// Ambiguous identity and missing exact artwork are distinct text-only states.
export function isKnownBeitong(device) {
  if (!device || isFlydigi(device)) return false;
  const brand = device.brand ?? device.provider;
  if (brand === "unknown" || brand === "flydigi") return false;
  if (brand === "beitong") return true;
  const model = device.hardwareCapabilities?.model;
  if (model?.brand === "beitong") return true;
  if (model?.brand === "flydigi" || model?.brand === "unknown") return false;
  if (device.art === "kunpeng706d.png" || BEITONG_FACE_ART.test(device.art || "")) return true;
  if (typeof device.modelCode === "string" && /^KP/i.test(device.modelCode)) return true;
  if (device.nativeButtons === true) return true;
  if (typeof device.name === "string" && /北通|beitong|betop/i.test(device.name)) return true;
  return !!device.face && typeof device.face === "object";
}

function localApex5Enabled(value) {
  return value === true || value?.localApex5 === true;
}

export function productImage(device, localArt = globalThis.document?.documentElement?.classList?.contains("local-art"), localApex5 = false) {
  if (!device) return "/kunpeng706d.png";
  if (device.modelIdentityUncertain) return null;
  if (isApex5(device)) return localApex5Enabled(localApex5)
    ? "/apex5-local.png" : null;
  if (isFlydigi(device) || !isKnownBeitong(device)) return null;
  if (BEITONG_FACE_ART.test(device.art || "")) return "/" + device.art;
  const model = device.hardwareCapabilities?.model;
  const code = device.modelCode ?? model?.code;
  const explicit706d = (typeof code === "string" && code.toUpperCase() === "KP70C") ||
    (!code && device.art === "kunpeng706d.png");
  if (explicit706d) return "/kunpeng706d.png";
  // A known model without trusted art must not borrow the KP70C/706D image.
  return null;
}

export function artworkIssue(device) {
  if (device?.modelIdentityUncertain) return "设备识别异常：多个型号共用 PID " + String(device.pid || "未知") + "，无法确定具体型号。";
  if (!isApex5(device) && !isKnownBeitong(device)) return "设备识别异常：未确认型号，不显示手柄图。";
  return "型号图片缺失：" + String(device?.name || "当前设备") + "。";
}

export function productOverlay(device) {
  return productImage(device) === "/kunpeng706d.png";
}

// Shared coordinates for the project-drawn APEX 5 vector and its test overlay.
// The SVG asset uses these same centers; keep the two in sync.
export const APEX5_LAYOUT = Object.freeze({
  viewBox: "0 0 900 650",
  display: Object.freeze({ x: 330, y: 124, width: 240, height: 42 }),
  leftStick: Object.freeze({ x: 315, y: 315, r: 52 }),
  rightStick: Object.freeze({ x: 585, y: 375, r: 52 }),
  face: Object.freeze({
    a: Object.freeze({ x: 695, y: 385, r: 24 }),
    b: Object.freeze({ x: 755, y: 335, r: 24 }),
    x: Object.freeze({ x: 635, y: 335, r: 24 }),
    y: Object.freeze({ x: 695, y: 285, r: 24 })
  }),
  dpad: Object.freeze({
    up: Object.freeze({ x: 450, y: 300, r: 18 }),
    down: Object.freeze({ x: 450, y: 360, r: 18 }),
    left: Object.freeze({ x: 420, y: 330, r: 18 }),
    right: Object.freeze({ x: 480, y: 330, r: 18 })
  }),
  shoulders: Object.freeze({
    lt: Object.freeze({ x: 176, y: 40, w: 132, h: 58 }),
    rt: Object.freeze({ x: 592, y: 40, w: 132, h: 58 }),
    lb: Object.freeze({ x: 176, y: 112, w: 132, h: 40 }),
    rb: Object.freeze({ x: 592, y: 112, w: 132, h: 40 })
  }),
  center: Object.freeze({
    view: Object.freeze({ x: 386, y: 214, w: 58, h: 28 }),
    menu: Object.freeze({ x: 456, y: 214, w: 58, h: 28 }),
    home: Object.freeze({ x: 430, y: 252, w: 40, h: 26 })
  })
});

// Local-only sidecar geometry measured from the authorized standard APEX 5
// front image (492x340, full frame including transparency). The photo is
// rendered uniformly into the 900x650 test viewBox; no Home key is inferred
// from the front logo, and unsupported LT/RT/Home hotspots stay hidden.
const LOCAL_APEX5_SCALE = 900 / 492;
const LOCAL_APEX5_Y = (650 - 340 * LOCAL_APEX5_SCALE) / 2;
const localPoint = (x, y) => Object.freeze({
  x: x * LOCAL_APEX5_SCALE, y: LOCAL_APEX5_Y + y * LOCAL_APEX5_SCALE
});
const localCircle = (x, y, r) => Object.freeze({
  ...localPoint(x, y), r: r * LOCAL_APEX5_SCALE
});
const localRect = (x, y, w, h, angle = 0) => Object.freeze({
  x: (x - w / 2) * LOCAL_APEX5_SCALE,
  y: LOCAL_APEX5_Y + (y - h / 2) * LOCAL_APEX5_SCALE,
  w: w * LOCAL_APEX5_SCALE, h: h * LOCAL_APEX5_SCALE,
  ...(angle ? { angle } : {})
});
const localShoulder = (x1, y1, x2, y2) => Object.freeze({
  x: x1 * LOCAL_APEX5_SCALE,
  y: LOCAL_APEX5_Y + y1 * LOCAL_APEX5_SCALE,
  w: (x2 - x1) * LOCAL_APEX5_SCALE,
  h: (y2 - y1) * LOCAL_APEX5_SCALE
});

export const APEX5_LOCAL_LAYOUT = Object.freeze({
  viewBox: "0 0 900 650",
  image: Object.freeze({
    x: 0, y: LOCAL_APEX5_Y, width: 900, height: 340 * LOCAL_APEX5_SCALE
  }),
  leftStick: localCircle(124, 100, 28),
  rightStick: localCircle(304, 175, 28),
  face: Object.freeze({
    a: localCircle(365, 130, 14),
    b: localCircle(395, 102, 14),
    x: localCircle(334, 101, 14),
    y: localCircle(364, 71, 14)
  }),
  dpad: Object.freeze({
    up: localCircle(185, 145, 11),
    down: localCircle(185, 197, 11),
    left: localCircle(159, 170, 11),
    right: localCircle(211, 170, 11)
  }),
  shoulders: Object.freeze({
    lb: Object.freeze({ ...localShoulder(87, 16, 175, 44), text: "LB" }),
    rb: Object.freeze({ ...localShoulder(311, 16, 400, 44), text: "RB" })
  }),
  center: Object.freeze({
    view: Object.freeze(localRect(185, 54, 28, 12, -38)),
    menu: Object.freeze(localRect(304, 54, 28, 12, 38)),
    home: null
  }),
  hiddenButtons: Object.freeze([6, 7, 16])
});

// Legacy Beitong models without calibrated face coordinates keep the original
// 706D fallback overlay positions. Do not reuse the APEX 5 coordinates here.
export const BEITONG_FALLBACK_POSITIONS = Object.freeze([
  [631,290], [681,242], [584,243], [633,193], null, null, null, null,
  [368.5,197.5], [537.5,197.5], [264,234], [539,352],
  [362,315], [362,391], [325,354], [399,354], [449.5,246]
]);

function shapeSpecs(layout) {
  const circle = p => Object.freeze({ kind: "circle", x: p.x, y: p.y, r: p.r });
  const rect = p => Object.freeze({
    kind: "rect", x: p.x, y: p.y, w: p.w, h: p.h, angle: p.angle || 0
  });
  const shapes = {
    0: circle(layout.face.a), 1: circle(layout.face.b),
    2: circle(layout.face.x), 3: circle(layout.face.y),
    8: rect(layout.center.view), 9: rect(layout.center.menu),
    10: circle(layout.leftStick), 11: circle(layout.rightStick),
    12: circle(layout.dpad.up), 13: circle(layout.dpad.down),
    14: circle(layout.dpad.left), 15: circle(layout.dpad.right)
  };
  if (layout.center.home) shapes[16] = rect(layout.center.home);
  return Object.freeze(shapes);
}

// One source of truth for the native-test artwork and its target geometry.
export function nativeArt(device, localApex5 = false) {
  if (!device) {
    return {
      kind: "preview", src: "/kunpeng706d.png", x: 81, y: 76, width: 738, height: 552,
      useDpad: true, overlay: "beitong", positions: BEITONG_FALLBACK_POSITIONS,
      shoulders: nativeShoulders({ brand: "beitong" }),
      shapes: shapeSpecs(APEX5_LAYOUT), hiddenButtons: [], angles: {},
      label: "北通鲲鹏70 6D · 未连接预览／默认示意"
    };
  }
  if (!device.modelIdentityUncertain && isApex5(device)) {
    const local = localApex5Enabled(localApex5);
    const layout = local ? APEX5_LOCAL_LAYOUT : APEX5_LAYOUT;
    return {
      kind: local ? "apex5-local" : "apex5",
      src: local ? "/apex5-local.png" : null,
      x: local ? APEX5_LOCAL_LAYOUT.image.x : 0,
      y: local ? APEX5_LOCAL_LAYOUT.image.y : 0,
      width: local ? APEX5_LOCAL_LAYOUT.image.width : 900,
      height: local ? APEX5_LOCAL_LAYOUT.image.height : 650,
      useDpad: false, overlay: local ? "apex5-local" : "apex5",
      positions: local ? apex5LocalPositions() : apex5Positions(),
      shoulders: nativeShoulders(device, local),
      shapes: shapeSpecs(layout),
      hiddenButtons: local ? APEX5_LOCAL_LAYOUT.hiddenButtons : [],
      angles: local ? {
        8: layout.center.view.angle, 9: layout.center.menu.angle
      } : {},
      label: local ? "飞智 APEX 5 本地标准外观图（用户本机提供）"
        : "型号图片缺失：飞智八爪鱼 5。仅显示输入数值。"
    };
  }
  if (isKnownBeitong(device)) {
    const src = productImage(device, false);
    if (src !== "/kunpeng706d.png" && !src?.startsWith("/pad/")) {
      return {
        kind: "neutral", src: null, x: 0, y: 0, width: 900, height: 650,
        useDpad: false, overlay: "none", positions: null, shoulders: null,
        shapes: shapeSpecs(APEX5_LAYOUT), hiddenButtons: [], angles: {},
        label: artworkIssue(device)
      };
    }
    const positions = nativePositions(device?.face);
    return {
      kind: "beitong", src,
      x: positions ? 47.5 : 81, y: positions ? 52.75 : 76,
      width: positions ? 805 : 738, height: positions ? 598.5 : 552,
      useDpad: !src?.startsWith("/pad/"), overlay: "beitong",
      positions: positions || BEITONG_FALLBACK_POSITIONS, shoulders: nativeShoulders(device),
      shapes: shapeSpecs(APEX5_LAYOUT), hiddenButtons: [], angles: {},
      label: (device?.name || "北通手柄") + "与按键高亮"
    };
  }
  return {
    kind: "neutral", src: null, x: 0, y: 0, width: 900, height: 650,
    useDpad: false, overlay: "none", positions: null, shoulders: null,
    shapes: shapeSpecs(APEX5_LAYOUT), hiddenButtons: [], angles: {}, label: artworkIssue(device)
  };
}

export function nativeTestName(device) {
  if (!device) return "北通 706D 预览";
  if (isFlydigi(device)) return "飞智 XInput 观察";
  if (isKnownBeitong(device)) return device.nativeButtons === true ? "北通原生测试" : "北通 XInput 测试";
  return "手柄输入测试";
}

export function nativeTestLabel(device) {
  if (!device) return "BEITONG · 706D PREVIEW";
  if (isFlydigi(device)) return "FLYDIGI · UNBOUND XINPUT";
  if (isKnownBeitong(device)) return device.nativeButtons === true ? "BEITONG · NATIVE" : "BEITONG · XINPUT";
  return "XINPUT · INPUT TEST";
}

// Read-only binding boundary for the next phase. Phase 2 has no verified
// Flydigi container/slot mapping, so observation mode must never light a
// physical diagram or authorize output. A future IG00 binder can change this
// decision without changing the monitor's rendering paths.
export function physicalBinding(device) {
  if (!device) return { mode: "none", verified: false, brand: "unknown", reason: "no-target" };
  if (isFlydigi(device)) return { mode: "observation", verified: false, brand: "flydigi", reason: "unbound-xinput" };
  if (isKnownBeitong(device)) {
    if (device.access === "readonly" || device.candidate === true ||
        device.outputVerified === false || device.verified === false) {
      return { mode: "observation", verified: false, brand: "beitong", reason: "unverified-candidate" };
    }
    return {
      mode: device.nativeButtons === true ? "native" : "mapped",
      verified: device.verified !== false, brand: "beitong", reason: null
    };
  }
  return { mode: "observation", verified: false, brand: "unknown", reason: "unknown-model" };
}

export function nativePositions(face) {
  if (!face) return null;
  const {lx,ly,rx,ry,dx,dy,fx,fy,step,viewX,menuX,navY,homeX,homeY} = face;
  const positions = [
    [fx,fy+step], [fx+step,fy], [fx-step,fy], [fx,fy-step],
    null,null,null,null, [viewX,navY], [menuX,navY], [lx,ly], [rx,ry],
    [dx,dy-22], [dx,dy+22], [dx-22,dy], [dx+22,dy], [homeX,homeY]
  ];
  // Match the centered 460 × 342 product image in the 900 × 650 test viewBox.
  return positions.map(p => p && [450 + (p[0]-230)*1.75, 352 + (p[1]-171)*1.75]);
}

function positionsFromLayout(L) {
  const positions = [];
  positions[0] = [L.face.a.x, L.face.a.y];
  positions[1] = [L.face.b.x, L.face.b.y];
  positions[2] = [L.face.x.x, L.face.x.y];
  positions[3] = [L.face.y.x, L.face.y.y];
  positions[8] = [L.center.view.x + L.center.view.w / 2, L.center.view.y + L.center.view.h / 2];
  positions[9] = [L.center.menu.x + L.center.menu.w / 2, L.center.menu.y + L.center.menu.h / 2];
  positions[10] = [L.leftStick.x, L.leftStick.y];
  positions[11] = [L.rightStick.x, L.rightStick.y];
  positions[12] = [L.dpad.up.x, L.dpad.up.y];
  positions[13] = [L.dpad.down.x, L.dpad.down.y];
  positions[14] = [L.dpad.left.x, L.dpad.left.y];
  positions[15] = [L.dpad.right.x, L.dpad.right.y];
  positions[16] = L.center.home
    ? [L.center.home.x + L.center.home.w / 2, L.center.home.y + L.center.home.h / 2] : null;
  return positions;
}

export function apex5Positions() {
  return positionsFromLayout(APEX5_LAYOUT);
}

export function apex5LocalPositions() {
  return positionsFromLayout(APEX5_LOCAL_LAYOUT);
}

export function nativeShoulders(device, localApex5 = false) {
  if (isApex5(device)) {
    if (localApex5Enabled(localApex5)) {
      const s = APEX5_LOCAL_LAYOUT.shoulders;
      return { 4: { ...s.lb, text: "LB" }, 5: { ...s.rb, text: "RB" } };
    }
    const s = APEX5_LAYOUT.shoulders;
    return {
      4: { ...s.lb, text: "LB" }, 5: { ...s.rb, text: "RB" },
      6: { ...s.lt, text: "LT" }, 7: { ...s.rt, text: "RT" }
    };
  }
  if (isKnownBeitong(device)) {
    return {
      4: { x: 168, y: 62, w: 127, h: 30, text: "LB" }, 5: { x: 606, y: 62, w: 127, h: 30, text: "RB" },
      6: { x: 168, y: 20, w: 127, h: 34, text: "LT" }, 7: { x: 606, y: 20, w: 127, h: 34, text: "RT" }
    };
  }
  return null;
}

const nativeLabels = ["A", "B", "X", "Y", "LB", "RB", "LT", "RT", "View", "Menu", "LS", "RS", "↑", "↓", "←", "→", "Home"];
const dsLabels = ["×", "○", "□", "△", "L1", "R1", "L2", "R2", "Create", "Options", "L3", "R3", "↑", "↓", "←", "→", "PS", "触摸板按下"];
function isDualSense(id) {
  return /dualsense/i.test(id) || /(?:054c.*(?:0ce6|0df2)|(?:0ce6|0df2).*054c)/i.test(id);
}
function isPlayStation(id) {
  return isDualSense(id) || /054c|playstation|dualshock/i.test(id);
}
function candidates(pads, mode) {
  return Array.from(pads || []).filter(pad => pad?.connected && (mode === "dualsense" ? isDualSense(pad.id) : !isPlayStation(pad.id)));
}

// Firefox exposes pulse() on hapticActuators. It has no left/right channel
// selector, so never substitute a combined pulse for a single-side test.
export function rumbleOutput(pad) {
  const dual = pad?.vibrationActuator;
  if (typeof dual?.playEffect === "function" && (!dual.effects || dual.effects.includes("dual-rumble"))) {
    return { type: "dual", actuator: dual };
  }
  const pulse = pad?.hapticActuators?.find(a => typeof a?.pulse === "function");
  return pulse ? { type: "pulse", actuator: pulse } : null;
}

export async function playRumble(output, side) {
  if (output.type === "pulse") {
    if (side !== "both") return false;
    return await output.actuator.pulse(.5, 400) === true;
  }
  const result = await output.actuator.playEffect("dual-rumble", {
    startDelay: 0, duration: 400, strongMagnitude: side === "right" ? 0 : .5, weakMagnitude: side === "left" ? 0 : .5
  });
  return result === "complete";
}
// Prefer browser game input when available, but a device-specific report
// is enough to run the tester before the first browser gamepad event.
export function reportPad(report, name, bits = report?.buttons) {
  if (!report?.available || !Number.isInteger(bits)) return null;
  const buttons = Array.from({ length: 16 }, (_, i) => {
    const digital = !!(bits & (1 << i));
    const raw = report.triggers?.[i - 6];
    const value = (i === 6 || i === 7) && Number.isFinite(raw)
      ? Math.min(255, Math.max(0, raw)) / 255 : Number(digital);
    return { value, pressed: digital || value >= 10 / 255 };
  });
  return { id: name, mapping: "standard", buttons, axes: report.axes?.map(axis) ?? [] };
}

function mappedGroup(report, expectedGroup) {
  if (expectedGroup !== undefined && expectedGroup !== null &&
      (typeof expectedGroup !== "string" || !/^IG_0[0-9A-F]$/.test(expectedGroup))) return null;
  const supplied = report?.interfaceGroup;
  const group = supplied === undefined ? "IG_00" : supplied;
  if (typeof group !== "string" || !/^IG_0[0-9A-F]$/.test(group)) return null;
  if (expectedGroup && group !== expectedGroup) return null;
  return group;
}

// Validate the read-only IG_0x mapped-input sample before it can reach the
// APEX 5 diagram. The server never reports independent LT/RT, Home, M, motion
// or output eligibility here; reject a sample that tries to add any of them.
export function mappedInputReport(report, deviceId, expectedGroup = null) {
  if (!report || typeof report !== "object" || Array.isArray(report)) return null;
  if (report.deviceId !== deviceId || report.source !== "ig00-hid-mapped" ||
      report.mappedPhysicalBindingVerified !== true || report.physicalBindingVerified !== false ||
      report.outputVerified !== false || report.available !== true || report.state !== "valid" ||
      report.triggers !== null || report.extraButtons !== null || typeof report.message !== "string" ||
      !Number.isInteger(report.lastValidAgeMs) || report.lastValidAgeMs < 0 ||
      !Number.isInteger(report.retryAfterMs) || report.retryAfterMs < 0 ||
      (report.sampleSequence !== undefined && (!Number.isSafeInteger(report.sampleSequence) || report.sampleSequence <= 0))) return null;
  const interfaceGroup = mappedGroup(report, expectedGroup);
  if (!interfaceGroup) return null;
  if (!Number.isInteger(report.buttons) || report.buttons < 0 || report.buttons > 0xffff ||
      (report.buttons & 0x00c0) !== 0) return null;
  if (!Array.isArray(report.axes) || report.axes.length !== 4 ||
      report.axes.some(value => !Number.isFinite(value) || value < -1 || value > 1)) return null;
  if (!(report.hat === null || (Number.isInteger(report.hat) && report.hat >= 1 && report.hat <= 8))) return null;
  if (!Number.isInteger(report.z) || report.z < 0 || report.z > 65535) return null;
  return {
    interfaceGroup,
    buttons: report.buttons, axes: report.axes.slice(), hat: report.hat, z: report.z,
    lastValidAgeMs: report.lastValidAgeMs, retryAfterMs: report.retryAfterMs, message: report.message,
    ...(report.sampleSequence !== undefined ? { sampleSequence: report.sampleSequence } : {})
  };
}

// Non-sample mapped states must be explicit and carry no zero-filled payload.
export function mappedInputStatus(report, deviceId, expectedGroup = null) {
  if (!report || typeof report !== "object" || Array.isArray(report)) return null;
  if (report.deviceId !== deviceId || report.source !== "ig00-hid-mapped" ||
      report.mappedPhysicalBindingVerified !== true || report.physicalBindingVerified !== false ||
      report.outputVerified !== false || report.available !== false ||
      !["waiting", "busy", "timeout", "disconnected", "invalid", "stale"].includes(report.state) ||
      report.buttons !== null || report.axes !== null || report.hat !== null || report.z !== null ||
      report.triggers !== null || report.extraButtons !== null || typeof report.message !== "string" ||
      !Number.isInteger(report.retryAfterMs) || report.retryAfterMs < 0 ||
      !(report.lastValidAgeMs === null ||
        (Number.isInteger(report.lastValidAgeMs) && report.lastValidAgeMs >= 0))) return null;
  const interfaceGroup = mappedGroup(report, expectedGroup);
  if (!interfaceGroup) return null;
  return {
    interfaceGroup,
    state: report.state, message: report.message, retryAfterMs: report.retryAfterMs,
    lastValidAgeMs: report.lastValidAgeMs
  };
}

// Only a fresh, verified native report may light the physical diagram.
// M can be reported together with mapped face bits on some firmware; keep
// ordinary non-face bits, and keep face bits only when they were already held
// before M. Raw combination mode is the explicit user override.
export function physicalDiagramButtons(input, { rawCombo = false, heldFaces = 0, fresh = false } = {}) {
  if (!fresh || !input?.available || (input.state && input.state !== "valid") || !Number.isInteger(input.buttons)) return 0;
  return input.buttons & (input.mask && !rawCombo ? ~0x0f | heldFaces : -1);
}

// A Windows XInput alias alone cannot identify which physical pad was picked.
export function matchesProduct(pad, device) {
  // A Flydigi browser identifier is not a physical container binding, and a
  // 20BC identifier must never match a Flydigi PID.
  if (isFlydigi(device) || !pad?.id) return false;
  const pair = pad.id.match(/(?:^|[^0-9a-f])20bc(?:\s*[:-]\s*|[,\s&]+(?:product|pid)\s*[:_]\s*)([0-9a-f]{4})(?![0-9a-f])/i);
  return !!pair && pair[1].toUpperCase() === device.pid;
}

export function displayName(pad, devices, count) {
  const native = devices.filter(d => matchesProduct(pad, d));
  if (native.length) return native[0].name + (native.length > 1 ? " · 按键确认" : "");
  // A browser XInput alias cannot prove the physical container of a Flydigi
  // APEX 5. Never use a generic alias to name or bind that device.
  if (pad.mapping === "standard" && /xinput|xbox\s*360/i.test(pad.id) && !/vendor:/i.test(pad.id)
      && devices.length && !devices.some(isFlydigi)) {
    if (count === 1 && devices.length === 1 && devices[0].input && !devices[0].sessionAttached) return devices[0].name;
    return "XInput 手柄 " + (pad.index + 1) + " · 按键确认";
  }
  return pad.id;
}
function key(pad) { return `${pad.index}:${pad.id}`; }
function label(index, mode, standard = true) {
  return standard ? (mode === "dualsense" ? dsLabels : nativeLabels)[index] || `B${index}` : `B${index}`;
}
function buttonValue(button) {
  return Math.max(0, Math.min(1, Number.isFinite(button?.value) ? button.value : button?.pressed ? 1 : 0));
}
function axis(value) { return Number.isFinite(value) ? Math.max(-1, Math.min(1, value)) : 0; }
function circleSample(bins, x, y) {
  const radius = Math.hypot(x, y);
  if (radius < .5) return;
  const index = Math.min(23, Math.floor((Math.atan2(y, x) + Math.PI) / (2 * Math.PI) * 24));
  bins[index] = Math.max(bins[index] || 0, radius);
}
function circleResult(bins) {
  const measured = bins.filter(Number.isFinite);
  return { coverage: measured.length, error: measured.length >= 20 ? measured.reduce((sum, r) => sum + Math.abs(r - 1), 0) / measured.length * 100 : null };
}

export { candidates, key, label, buttonValue, axis, circleSample, circleResult, isDualSense };
