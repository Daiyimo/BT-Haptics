// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo

// A single artwork URL drives the list, the selected product and its test diagram.
export function isFlydigi(device) {
  return device?.brand === "flydigi" || device?.provider === "flydigi";
}

export function productImage(device, localArt = globalThis.document?.documentElement?.classList?.contains("local-art")) {
  if (isFlydigi(device)) return "/flydigi-apex5-generic.svg";
  if (/^pad\/[0-9a-f]{4}(?:\.svg)?$/i.test(device?.art)) return "/" + device.art;
  return localArt ? "/device-kp70c.jpg" : "/kunpeng706d.png";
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
