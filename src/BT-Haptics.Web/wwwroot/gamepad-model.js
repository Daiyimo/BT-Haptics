// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo

// A single artwork URL drives the list, the selected product and its test diagram.
const BEITONG_FACE_ART = /^pad\/[0-9a-f]{4}(?:\.svg)?$/i;

export function isFlydigi(device) {
  return device?.brand === "flydigi" || device?.provider === "flydigi";
}

export function isApex5(device) {
  if (!isFlydigi(device)) return false;
  const model = device?.hardwareCapabilities?.model;
  if (model?.brand && model.brand !== "flydigi") return false;
  const code = device?.modelCode ?? model?.code ?? null;
  if (code) return String(code).toUpperCase() === "APEX5";
  const pid = device?.pid ?? model?.productId ?? null;
  if (pid) return String(pid).toLowerCase() === "2501";
  return /APEX\s*5|八爪鱼\s*5/i.test(device?.name || "");
}

// Only an explicitly identified model may receive a model-specific picture.
// Unknown devices deliberately fall back to the project-drawn neutral artwork.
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

export function productImage(device, localArt = globalThis.document?.documentElement?.classList?.contains("local-art")) {
  if (!device) return localArt ? "/device-kp70c.jpg" : "/kunpeng706d.png";
  if (isApex5(device)) return "/flydigi-apex5-generic.svg";
  if (isFlydigi(device) || !isKnownBeitong(device)) return "/public-pad.svg";
  if (BEITONG_FACE_ART.test(device.art || "")) return "/" + device.art;
  const model = device.hardwareCapabilities?.model;
  const code = device.modelCode ?? model?.code;
  const explicit706d = (typeof code === "string" && code.toUpperCase() === "KP70C") ||
    device.art === "kunpeng706d.png";
  if (explicit706d) return localArt ? "/device-kp70c.jpg" : "/kunpeng706d.png";
  // A known model without trusted art must not borrow the KP70C/706D image.
  return "/public-pad.svg";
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

// Legacy Beitong models without calibrated face coordinates keep the original
// 706D fallback overlay positions. Do not reuse the APEX 5 coordinates here.
const BEITONG_FALLBACK_POSITIONS = [
  [631,290], [681,242], [584,243], [633,193], null, null, null, null,
  [368.5,197.5], [537.5,197.5], [264,234], [539,352],
  [362,315], [362,391], [325,354], [399,354], [449.5,246]
];

// One source of truth for the native-test artwork and its target geometry.
export function nativeArt(device) {
  if (isApex5(device)) {
    return {
      kind: "apex5", src: "/flydigi-apex5-generic.svg", x: 0, y: 0, width: 900, height: 650,
      useDpad: false, overlay: "apex5", positions: apex5Positions(), shoulders: nativeShoulders(device),
      label: "飞智 APEX 5 标准 XInput 布局示意图（项目自绘）"
    };
  }
  if (isKnownBeitong(device)) {
    const src = productImage(device, false);
    if (src !== "/kunpeng706d.png" && !src.startsWith("/pad/")) {
      return {
        kind: "neutral", src: "/public-pad.svg", x: 0, y: 0, width: 900, height: 650,
        useDpad: false, overlay: "none", positions: null, shoulders: null,
        label: (device?.name || "北通手柄") + " · 无型号图，中性输入示意"
      };
    }
    const positions = nativePositions(device?.face);
    return {
      kind: "beitong", src,
      x: positions ? 47.5 : 81, y: positions ? 52.75 : 76,
      width: positions ? 805 : 738, height: positions ? 598.5 : 552,
      useDpad: !src.startsWith("/pad/"), overlay: "beitong",
      positions: positions || BEITONG_FALLBACK_POSITIONS, shoulders: nativeShoulders(device),
      label: (device?.name || "北通手柄") + "与按键高亮"
    };
  }
  return {
    kind: "neutral", src: "/public-pad.svg", x: 0, y: 0, width: 900, height: 650,
    useDpad: false, overlay: "none", positions: null, shoulders: null, label: "未识别手柄输入示意"
  };
}

export function nativeTestName(device) {
  if (isFlydigi(device)) return "飞智 XInput 观察";
  if (isKnownBeitong(device)) return device.nativeButtons === true ? "北通原生测试" : "北通 XInput 测试";
  return "手柄输入测试";
}

export function nativeTestLabel(device) {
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

export function apex5Positions() {
  const L = APEX5_LAYOUT;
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
  positions[16] = [L.center.home.x + L.center.home.w / 2, L.center.home.y + L.center.home.h / 2];
  return positions;
}

export function nativeShoulders(device) {
  if (isApex5(device)) {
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

// Validate the read-only IG00 mapped-input sample before it can reach the
// APEX 5 diagram. The server never reports independent LT/RT, Home, M, motion
// or output eligibility here; reject a sample that tries to add any of them.
export function mappedInputReport(report, deviceId) {
  if (!report || typeof report !== "object" || Array.isArray(report)) return null;
  if (report.deviceId !== deviceId || report.source !== "ig00-hid-mapped" ||
      report.mappedPhysicalBindingVerified !== true || report.physicalBindingVerified !== false ||
      report.outputVerified !== false || report.available !== true || report.state !== "valid" ||
      report.triggers !== null || report.extraButtons !== null || typeof report.message !== "string" ||
      !Number.isInteger(report.lastValidAgeMs) || report.lastValidAgeMs < 0 ||
      !Number.isInteger(report.retryAfterMs) || report.retryAfterMs < 0) return null;
  if (!Number.isInteger(report.buttons) || report.buttons < 0 || report.buttons > 0xffff ||
      (report.buttons & 0x00c0) !== 0) return null;
  if (!Array.isArray(report.axes) || report.axes.length !== 4 ||
      report.axes.some(value => !Number.isFinite(value) || value < -1 || value > 1)) return null;
  if (!(report.hat === null || (Number.isInteger(report.hat) && report.hat >= 1 && report.hat <= 8))) return null;
  if (!Number.isInteger(report.z) || report.z < 0 || report.z > 65535) return null;
  return {
    buttons: report.buttons, axes: report.axes.slice(), hat: report.hat, z: report.z,
    lastValidAgeMs: report.lastValidAgeMs, retryAfterMs: report.retryAfterMs, message: report.message
  };
}

// Non-sample mapped states must be explicit and carry no zero-filled payload.
export function mappedInputStatus(report, deviceId) {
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
  return {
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
