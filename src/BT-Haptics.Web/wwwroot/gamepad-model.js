// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo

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

export function displayName(pad, devices, count) {
  const native = devices.filter(d => /20bc/i.test(pad.id) && pad.id.toUpperCase().includes(d.pid));
  if (native.length) return native[0].name + (native.length > 1 ? " · 按键确认" : "");
  if (pad.mapping === "standard" && /xinput|xbox\s*360/i.test(pad.id) && !/vendor:/i.test(pad.id) && devices.length) {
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
