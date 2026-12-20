// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { toast } from "./api.js";
import { navigateTo } from "./routing.js";
import { bindEvents } from "./events.js";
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
  }
}

function bindGuide() {
  const dialog = $("quickGuide");
  const steps = [
    ["连接手柄", "用数据线或接收器连接，切到 XInput 模式，按 Home 唤醒。在「设备接入」里点选手柄。找不到设备时，先从托盘退出北通智控，再刷新。", "查看设备", "workspace", "setupDevice"],
    ["先试一下握把", "点击「测试震动」，左握把会轻震两次。也可以到手柄测试页逐个检查握把、扳机和支持振动的肩键。", "去测试", "gamepad-test", "testNativeMotorPanel"],
    ["选择声音来源", "玩游戏选「自适应游戏触觉」。让游戏先发出声音，再回到首页选择对应进程。听歌想跟着节拍震，可选「节奏脉冲」。", "选响应方式", "tuning", "audioResponsePanel"],
    ["减少音乐误震", "在自适应模式保留「音效优先」，或套用「死亡细胞」方案。若轻击不明显，可关掉音效优先。游戏内已有震动时，先关闭其中一处，避免叠加。", "看游戏方案", "presets", "gameCards"],
    ["启动与停止", "核对手柄和音源后点击启动。一次只向一台手柄输出。关闭网页后服务仍会运行，可点顶部停止，或从托盘退出。", "回到首页", "workspace", "sessionButton"]
  ];
  let step = 0;
  function show(index) {
    step = index;
    const [title, text, action] = steps[step];
    $("guideStep").textContent = "快速上手  " + (step + 1) + " / " + steps.length;
    $("guideProgress").value = step + 1;
    $("guideTitle").textContent = title;
    $("guideText").textContent = text;
    $("guideVisit").textContent = action;
    $("guideBack").disabled = !step;
    $("guideNext").textContent = step === steps.length - 1 ? "完成" : "下一步";
  }
  $("guideOpen").onclick = () => { show(step); dialog.showModal(); $("guideNext").focus(); };
  $("guideClose").onclick = () => dialog.close();
  $("guideBack").onclick = () => show(step - 1);
  $("guideNext").onclick = () => {
    if (step < steps.length - 1) show(step + 1);
    else { step = 0; dialog.close(); }
  };
  $("guideVisit").onclick = () => {
    const [, , , route, id] = steps[step];
    dialog.close();
    navigateTo(route);
    requestAnimationFrame(() => $(id).scrollIntoView({ block: "center" }));
  };
}

bindGuide();
bindGamepadMonitor();
bindEvents();
init();
