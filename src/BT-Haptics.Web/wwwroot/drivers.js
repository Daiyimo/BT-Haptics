// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state, activeSession } from "./state.js";
import { request, toast } from "./api.js";
import { pollStatus } from "./workspace.js";
import { renderDsChecks } from "./dualsense.js";

function renderDrivers(drivers) {
  if (!drivers) return;
  renderDsChecks(state.session, drivers);
  $("hidHideChip").textContent = drivers.hidHideInstalled ? "已安装" : "未安装";
  $("hidHideChip").classList.toggle("success", drivers.hidHideInstalled);
  $("usbChip").textContent = drivers.usbControllerCount > 1 ? "控制器冲突" : drivers.usbInstalled ? "已安装" : "未安装";
  $("usbChip").classList.toggle("success", drivers.usbInstalled && drivers.usbReady);
  $("usbVersion").textContent = drivers.usbVersion
    ? `USB/IP ${drivers.usbVersion} · ${drivers.usbMessage || (drivers.usbReady ? "驱动已就绪" : "驱动未就绪")}`
    : "创建虚拟 USB 手柄。";
  $("hidHideButton").textContent = drivers.hidHideInstalled ? "卸载 HidHide" : "安装 HidHide";
  $("usbButton").textContent = drivers.usbInstalled ? "卸载 USB/IP" : "安装 USB/IP";
  const driverBlocked = !drivers.canInstall || !!activeSession();
  $("hidHideButton").disabled = driverBlocked;
  $("usbButton").disabled = driverBlocked;
  $("usbUpgradeButton").hidden = !drivers.usbUpgradeAvailable || driverBlocked;
  $("usbUpgradeButton").disabled = driverBlocked;
  $("dualSenseState").textContent = drivers.hidHideInstalled && drivers.usbReady
    ? "驱动已就绪"
    : drivers.message || "需要 HidHide + USB/IP";
}

async function manageDriver(driver, actionOverride = null) {
  const drivers = state.drivers;
  if (!drivers) return;
  renderDsChecks(state.session, drivers);
  const installed = driver === "hidhide" ? drivers.hidHideInstalled : drivers.usbInstalled;
  const name = driver === "hidhide" ? "HidHide" : "USB/IP";
  const action = actionOverride || (installed ? "uninstall" : "install");
  const verb = action === "upgrade" ? "升级" : action === "uninstall" ? "卸载" : "安装";
  if (!confirm(`继续${verb} ${name}？请先退出其他使用该驱动的软件。`)) return;
  for (const id of ["hidHideButton", "usbButton", "usbUpgradeButton"]) $(id).disabled = true;
  try {
    const result = await request("/api/drivers/manage", {
      method: "POST",
      body: JSON.stringify({ driver, action, confirm: true })
    });
    toast(result.message);
  } catch (error) {
    toast(error.message, true);
  } finally {
    await pollStatus();
  }
}

export { renderDrivers };
export { manageDriver };
