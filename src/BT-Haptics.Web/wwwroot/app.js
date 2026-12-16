// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { toast } from "./api.js";
import { bindEvents } from "./events.js";
import { bindGamepadMonitor } from "./gamepad-monitor.js";
import { $ } from "./state.js";
import { loadOptions, pollStatus, refreshDevices } from "./workspace.js";

async function init() {
  try {
    await refreshDevices();
    setInterval(() => { if (!document.hidden) pollStatus(); }, 100);
    await loadOptions();
  } catch (error) {
    toast(error.message, true);
    $("serviceState").textContent = "连接失败";
    $("topbarServiceState").textContent = "连接失败";
    $("serviceDot").className = "status-dot error";
    $("serviceCardDot").className = "status-dot error";
  }
}

bindGamepadMonitor();
bindEvents();
init();
