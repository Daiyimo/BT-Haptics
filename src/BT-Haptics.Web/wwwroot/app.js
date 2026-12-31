// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { bindGameDetection } from "./game-detection.js";
import { getApiToken, toast } from "./api.js";
import { selectedDevice } from "./ui.js";
import { dsStartIssue, isolationRequested } from "./dualsense.js";
import { GUIDE_STEPS, guideContent } from "./guide.js";
import { bindEvents, runMotorTest } from "./events.js";
import { bindGamepadMonitor } from "./gamepad-monitor.js";
import { $, state } from "./state.js";
import { loadOptions, pollStatus, refreshDevices } from "./workspace.js";

async function init() {
  try {
    await refreshDevices();
    let scanTimer;
    const scheduleScan = () => {
      clearTimeout(scanTimer);
      scanTimer = setTimeout(() => refreshDevices(null, true), 150);
    };
    window.addEventListener("gamepadconnected", scheduleScan);
    window.addEventListener("gamepaddisconnected", scheduleScan);
    setInterval(() => { if (!document.hidden) pollStatus(); }, 100);
    // A sleeping dongle can wake before the browser grants Gamepad API access.
    let lastScan = performance.now();
    setInterval(() => {
      if (document.hidden || state.busy || state.saving ||
          state.serviceDisconnected || $("offlinePreview").open) return;
      const waiting = !state.devices.length || state.devices.some(d => !d.input &&
        state.devices.filter(other => other.pid === d.pid).length === 1);
      if (performance.now() - lastScan < (waiting ? 700 : 4500)) return;
      lastScan = performance.now();
      refreshDevices(null, true);
    }, 250);
    await loadOptions();
  } catch (error) {
    toast(error.message, true);
    $("startAtLogin").title = "设置读取失败，请刷新设备重试";
    $("keepAwake").title = "设置读取失败，请刷新设备重试";
  }
}

function bindGuide() {
  const dialog = $("quickGuide");
  const key = "bth-guide-seen";
  let step = 0;
  function show(index) {
    step = Math.max(0, Math.min(GUIDE_STEPS - 1, index));
    const device = selectedDevice();
    const motorAvailable = !!device && !$("setupMotorTest").disabled && !$("setupMotorTest").hidden;
    const dsAvailable = !!device && document.documentElement.classList.contains("bridge-native") &&
      !dsStartIssue(device, state.devices, state.drivers, isolationRequested());
    const plan = guideContent(device, {motorAvailable, dsAvailable}, step);
    const text = (id,value) => { if ($(id).textContent !== value) $(id).textContent = value; };
    text("guideStep", "新手教程  " + (step + 1) + " / " + GUIDE_STEPS);
    $("guideProgress").max = GUIDE_STEPS;
    $("guideProgress").value = step + 1;
    text("guideTitle", plan.title);
    if (!state.motorTesting) text("guideText", plan.text);
    $("guideIcon").setAttribute("href", "#i-" + plan.icon);
    $("guideTest").hidden = !plan.test;
    $("guideTest").disabled = !plan.test;
    text("guideDevice", plan.device);
    $("guideBack").disabled = !step;
    text("guideNext", step === GUIDE_STEPS - 1 ? "完成" : "下一步");
  }
  document.addEventListener("bth:guide", () => { if (dialog.open) show(step); });
  $("guideTest").onclick = async () => {
    const device = selectedDevice();
    if (!device || $("setupMotorTest").disabled || $("setupMotorTest").hidden) return;
    $("guideText").textContent = "正在测试左握把…";
    try {
      await runMotorTest(device, 2);
      if (step === 0) $("guideText").textContent = "已发送两次短震。如果没感觉到震动，请确认选中了正确的手柄，并检查连接。";
    } catch (error) {
      if (step === 0) $("guideText").textContent = error.message;
    }
  };
  const open = () => { show(0); dialog.showModal(); $("guideNext").focus(); };
  $("guideOpen").onclick = open;
  $("guideClose").onclick = $("guideSkip").onclick = () => dialog.close();
  $("guideBack").onclick = () => show(step - 1);
  $("guideNext").onclick = () => step < GUIDE_STEPS - 1 ? show(step + 1) : dialog.close();
  dialog.onclose = () => {
    try { localStorage.setItem(key, "1"); } catch { /* Storage is optional. */ }
    $("guideOpen").focus({ preventScroll: true });
  };
  let seen = false;
  try { seen = localStorage.getItem(key) === "1"; } catch { /* Still allow onboarding. */ }
  if (!seen && ["", "#workspace"].includes(location.hash)) open();
}

if (!getApiToken()) {
  document.body.replaceChildren($("accessHelp").content.cloneNode(true));
} else {
  bindGamepadMonitor();
  bindGameDetection();
  bindEvents();
  bindGuide();
  init();
}
