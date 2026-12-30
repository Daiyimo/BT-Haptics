// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { getApiToken, toast } from "./api.js";
import { selectedDevice } from "./ui.js";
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
  const steps = [
    ["连接你的手柄", "用数据线或 USB 接收器连接，切到 XInput 模式，再按 Home 唤醒。没检测到手柄时，确认连接方式，并检查同一设备是否被其厂商客户端占用。", "controller"],
    ["感受两次轻震", "握住手柄，点「测试震动」。左握把会轻震两次。没有手柄也可以继续，稍后用「预览模式」看看效果。", "tune"],
    ["选择运行模式", "选「音频触觉」，先选择正在播放声音的游戏或音乐播放器，再启动。希望电脑所有声音都能触发时，勾选「全电脑声音」，点「开始全电脑音频」。"
      + (document.documentElement.classList.contains("bridge-native")
        ? "游戏支持 DualSense 时，也可在首页选「DualSense 兼容」。切换模式前先停止当前会话。"
        : "独立适配器没有数据时，保持等待，不会改采其他声音。"), "play"],
    ["调到舒服的力度", "使用音频触觉时，拖动握把强度并保存。想调整扳机或肩键，切到专业配置。关闭网页后震动仍会继续，点顶部停止或从托盘退出。", "stop"]
  ];
  let step = 0;
  function show(index) {
    step = index;
    let [title, text, icon] = steps[step];
    const flydigi=selectedDevice()?.brand==="flydigi";
    if(flydigi) {
      if(step===1) { title="确认飞智输出路径"; text="八爪鱼5仅精确有线双握把连续音频可启动；无线/未知能力只读。当前Web不提供飞智单马达测试，可去手柄测试观察输入。"; }
      if(step===2) text="选「音频触觉」，先播放游戏或音乐，选相应进程后启动。要跟随全电脑声音，手动勾选并点「开始全电脑音频」。外部源无数据时等待，不切回系统混音。真实飞智DS兼容尚未开放。";
      if(step===3) text="使用音频触觉时拖动握把强度并保存，专业配置可选清晰/丰富，不支持物理扳机阻力；点顶部停止或从托盘退出。";
    }
    $("guideStep").textContent = "新手教程  " + (step + 1) + " / " + steps.length;
    $("guideProgress").value = step + 1;
    $("guideTitle").textContent = title;
    $("guideText").textContent = text;
    $("guideIcon").setAttribute("href", "#i-" + icon);
    $("guideTest").hidden = step !== 1 || flydigi;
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
