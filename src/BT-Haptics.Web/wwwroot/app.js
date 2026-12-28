// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { getApiToken, toast } from "./api.js";
import { selectedDevice } from "./ui.js";
import { bindEvents, runMotorTest } from "./events.js";
import { bindGamepadMonitor } from "./gamepad-monitor.js";
import { $, activeSession, state } from "./state.js";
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
      if (document.hidden || state.dirty.size || state.loading || state.busy || state.saving ||
          activeSession() || state.serviceDisconnected || $("offlinePreview").open) return;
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
  const steps = [
    ["连接你的手柄", "用数据线或 USB 接收器连接，切到 XInput 模式，再按 Home 唤醒。没检测到手柄时，先从托盘退出北通智控。", "controller"],
    ["感受两次轻震", "握住手柄，点「测试震动」。左握把会轻震两次。没有手柄也可以继续，稍后用「预览模式」看看效果。", "tune"],
    ["选择运行模式", "选「音频触觉」，播放游戏声音或音乐，点「启动音频震动」。新手柄默认跟随系统声音。"
      + (document.documentElement.classList.contains("bridge-native")
        ? "游戏支持 DualSense 时，也可在首页选「DualSense 兼容」。切换模式前先停止当前会话。"
        : "想只跟随一款游戏，可在专业配置选「自适应游戏触觉」。"), "play"],
    ["调到舒服的力度", "使用音频触觉时，拖动握把强度并保存。想调整扳机或肩键，切到专业配置。关闭网页后震动仍会继续，点顶部停止或从托盘退出。", "stop"]
  ];
  let step = 0;
  function show(index) {
    step = index;
    const [title, text, icon] = steps[step];
    $("guideStep").textContent = "新手教程  " + (step + 1) + " / " + steps.length;
    $("guideProgress").value = step + 1;
    $("guideTitle").textContent = title;
    $("guideText").textContent = text;
    $("guideIcon").setAttribute("href", "#i-" + icon);
    $("guideTest").hidden = step !== 1;
    $("guideTest").disabled = $("setupMotorTest").disabled || $("setupMotorTest").hidden;
    $("guideDevice").textContent = step < 2 ? selectedDevice()?.name || "等待手柄接入"
      : step === 2 ? "基础配置 · 启动音频震动" : "随时可以在顶部回看教程";
    $("guideBack").disabled = !step;
    $("guideNext").textContent = step === steps.length - 1 ? "完成" : "下一步";
  }
  $("guideTest").onclick = async () => {
    const device = selectedDevice();
    if (!device || $("setupMotorTest").disabled || $("setupMotorTest").hidden) return;
    $("guideText").textContent = "正在测试左握把…";
    try {
      await runMotorTest(device, 2);
      if (step === 1) $("guideText").textContent = "已发送两次短震。如果没感觉到震动，请确认选中了正确的手柄，并检查连接。";
    } catch (error) {
      if (step === 1) $("guideText").textContent = error.message;
    }
  };
  const open = () => { show(0); dialog.showModal(); $("guideNext").focus(); };
  $("guideOpen").onclick = open;
  $("guideClose").onclick = $("guideSkip").onclick = () => dialog.close();
  $("guideBack").onclick = () => show(step - 1);
  $("guideNext").onclick = () => step < steps.length - 1 ? show(step + 1) : dialog.close();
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
  bindEvents();
  bindGuide();
  init();
}
