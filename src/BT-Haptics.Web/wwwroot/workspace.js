// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request, toast } from "./api.js";
import { updateModeAvailability } from "./audio-controls.js";
import { cloneDualSense, cloneProfile } from "./channels.js";
import { renderDsChecks, resetFormatScan } from "./dualsense.js";
import { renderPresets } from "./presets.js";
import { applyDualSenseToForm, applyProfileToForm } from "./profile.js";
import { refreshAudioProcesses, refreshSetupAudio, renderSession, usesGameAudio } from "./session-view.js";
import { $, activeSession, demoProfile, state } from "./state.js";
import { renderSaveState, selectedDevice } from "./ui.js";
import { productImage } from "./gamepad-model.js";
import { hardwareCapabilities } from "./hardware-capabilities.js";

let browsingSession = null;
let statusRequest = 0;

let statusApplied = 0;

let statusPolling = false;

let reportRateRequest = 0;
let reportRateBusy = false;

function isFlydigiDevice(device) {
  return device?.brand === "flydigi" || device?.provider === "flydigi";
}

function requireRevision(result, label) {
  if (!result?.tag) throw new Error(`${label}响应缺少版本标识（ETag），请刷新设备后重试。`);
  return result;
}

function loadVersioned(path, label) {
  return request(path, {}, true).then(result => requireRevision(result, label));
}

export async function refreshDevices(event, background = false, activity = false) {
  const buttons = [$("refreshDevices"), $("setupRefresh")];
  if (buttons[0].disabled || state.presetsBusy || state.motorTesting || state.resetting || reportRateBusy) return;
  for (const button of buttons) button.disabled = true;
  if (event) {
    refreshSetupAudio();
    if (!state.optionsTag) loadOptions().catch(error => toast(error.message, true));
  }
  try {
    await pollStatus();
    const previousDevices = state.devices;
    const previous = state.selectedId;
    const revision = state.loadRevision;
    // Only an explicit refresh or a real user interaction grants one throttled
    // battery refresh; background rescans must not wake the receiver by themselves.
    const scan = await request(`/api/devices?details=true${event || activity ? "&activity=1" : ""}`);
    if (revision !== state.loadRevision || state.motorTesting || state.resetting || state.saving || reportRateBusy) return;
    if (background && (activeSession() || state.dirty.size || state.loading || state.busy ||
        (scan.issue === state.scanIssue && scan.devices.length === previousDevices.length &&
         scan.devices.every((d,i) => d.id === previousDevices[i].id && d.art === previousDevices[i].art &&
           d.name === previousDevices[i].name && d.input === previousDevices[i].input &&
           d.sessionAttached === previousDevices[i].sessionAttached && d.status === previousDevices[i].status &&
           JSON.stringify(d.dsBridge) === JSON.stringify(previousDevices[i].dsBridge) &&
           JSON.stringify(d.hardwareCapabilities) === JSON.stringify(previousDevices[i].hardwareCapabilities) &&
           JSON.stringify(d.flydigiDiagnostics) === JSON.stringify(previousDevices[i].flydigiDiagnostics))))) return;
    state.devices = scan.devices;
    state.scanIssue = scan.issue;
    if (previous && selectedDevice() && (state.profile || state.profileTags.audio || state.dualSense ||
        state.profileTags.dualsense || state.presetTag)) {
      renderDevicePresentation(selectedDevice());
      renderDevices();
      renderSession(state.session);
      if (!state.loading && (!state.profile || !state.profileTags.audio || !state.dualSense ||
          !state.profileTags.dualsense || !state.presetTag)) await retryMissingData(selectedDevice());
      if (event && !$("drivers").hidden && !reportRateBusy) loadReportRate(selectedDevice());
      return;
    }
    if (state.demo && !state.devices.length) {
      renderDevices();
      renderDevicePresentation(null);
      if (event) toast(state.scanIssue || "暂未检测到兼容手柄，可以继续离线试调。", !!state.scanIssue);
      return;
    }
    const next = selectedDevice() ?? (activeSession() ? null : state.devices[0]);
    if (state.dirty.size && previous && next?.id !== previous) {
      if (!confirm("当前手柄已断开或切换，未保存的修改将丢失。继续切换？")) {
        state.devices = previousDevices;
        renderDevices();
        renderDevicePresentation(selectedDevice());
        toast("已保留当前设备和未保存修改。", true);
        return;
      }
      toast("未保存的修改未应用。", true);
    }
    await loadDeviceData(next ?? null);
  } catch (error) {
    toast(error.message, true);
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}

// Retry only missing sections. A full reload would discard unsaved tuning.
async function retryMissingData(device) {
  const revision = state.loadRevision;
  const current = () => revision === state.loadRevision && device.id === state.selectedId;
  const retry = async (section, label, apply) => {
    try {
      const result = await loadVersioned(`/api/devices/${device.settingsKey ?? device.pid}/${section}`, label);
      const blocked = section === "profile" ? state.dirty.has("audio")
        : section === "dualsense" ? state.dirty.has("dualsense") : state.presetsBusy;
      if (current() && !blocked) apply(result);
    } catch (error) {
      if (current()) toast(error.message, true);
    }
  };
  await Promise.all([
    !state.profileTags.audio && retry("profile", "配置", ({data, tag}) => {
      state.profile = data;
      state.profileTags.audio = tag;
      (state.savedSourceModes ??= {})[device.id] = data?.sourceMode ?? "custom";
      applyProfileToForm();
      if (usesGameAudio()) refreshAudioProcesses();
    }),
    !state.profileTags.dualsense && retry("dualsense", "DualSense 配置", ({data, tag}) => {
      state.dualSense = cloneDualSense(data);
      state.profileTags.dualsense = tag;
      applyDualSenseToForm();
    }),
    !state.presetTag && !state.presetsBusy && retry("presets", "预设列表", ({data, tag}) => {
      state.presets = data ?? [];
      state.presetTag = tag;
      renderPresets();
    })
  ]);
  if (revision !== state.loadRevision) return;
  updateModeAvailability();
  renderSaveState();
  renderSession(state.session);
}

function renderDevices() {
  const list = $("deviceList");
  const select = $("setupDevice");
  list.replaceChildren();
  select.replaceChildren();
  $("deviceCount").textContent = `${state.devices.length} 台`;
  if (!state.devices.length) {
    select.add(new Option(state.scanIssue ? "暂无可用手柄" : "未检测到兼容手柄", ""));
    select.disabled = true;
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = state.scanIssue || "请接入无线接收器或 USB 手柄，连接后按一下按键。";
    list.append(empty);
    return;
  }
  for (const device of state.devices) {
    const capabilities = hardwareCapabilities(device);
    const button = document.createElement("button");
    button.type = "button";
    button.className = "device-row";
    button.setAttribute("aria-current", device.id === state.selectedId ? "true" : "false");
    const icon = document.createElement("span");
    icon.className = "device-icon product-art";
    const image = document.createElement("img");
    image.src = productImage(device);
    image.alt = "";
    icon.append(image);
    if (!isFlydigiDevice(device) && !device.art?.startsWith("pad/"))
      icon.append(document.querySelector("#liveProduct .product-art svg").cloneNode(true));
    const copy = document.createElement("span");
    copy.className = "device-copy";
    const name = document.createElement("span");
    name.className = "device-name";
    const meta = document.createElement("span");
    meta.className = "device-meta";
    copy.append(name, meta);
    const dot = document.createElement("span");
    dot.className = "status-dot " + (device.input && (device.access === "ready" || device.access === "grip") ? "on" : "warn");
    button.append(icon, copy, dot);
    const sameModel = state.devices.filter(item => item.pid === device.pid);
    const unit = sameModel.length > 1 ? ` · 设备 ${sameModel.indexOf(device) + 1}` : "";
    const transport = device.transport === "receiver" ? "USB 接收器" : device.transport === "bluetooth" ? "蓝牙" : device.transport === "usb" ? "USB" : "";
    select.add(new Option(`${device.name} · ${transport || device.modelCode || "HID"}${unit}`, device.id));
    meta.textContent = [device.modelCode, transport, capabilities.meta].filter(Boolean).join(" · ");
    button.title = device.name + unit;
    name.textContent = (unit ? "设备 " + (sameModel.indexOf(device) + 1) + " · " : "") + device.name.replace(/^北通/, "");
    button.title = name.textContent + " · " + meta.textContent;
    button.addEventListener("click", () => selectDevice(device));
    const item = document.createElement("div");
    item.className = "device-item";
    item.dataset.deviceId = device.id;
    const battery = document.createElement("div");
    battery.className = "device-battery";
    battery.innerHTML = `<span>手柄电量</span><span class="battery-state"></span>
      <span class="battery-icon" aria-hidden="true"><i></i></span><strong class="battery-value"></strong>`;
    const profileRate = document.createElement("div");
    profileRate.className = "device-report-rate";
    profileRate.textContent = "配置档位 · 未读取";
    const rate = document.createElement("div");
    rate.className = "device-input-rate";
    const label = document.createElement("span");
    label.textContent = "Windows HID 收包率";
    const value = document.createElement("strong");
    value.className = "input-rate-value";
    value.textContent = "— 份/秒";
    const note = document.createElement("small");
    note.className = "input-rate-note";
    note.textContent = "等待状态数据";
    rate.append(label, value, note);
    const serial = serialRow(device, name.textContent);
    if (isFlydigiDevice(device)) {
      // APEX 5 has no verified battery, serial, vendor-button or report-rate
      // contract in this phase. Keep the rows hidden rather than presenting
      // "unsupported" data as if it were a measurable capability.
      for (const row of [battery, profileRate, rate, serial]) row.hidden = true;
      const capability = document.createElement("div");
      capability.className = "device-capability-note";
      capability.textContent = capabilities.note;
      item.append(button, battery, profileRate, rate, serial, capability);
    } else {
      item.append(button, battery, profileRate, rate, serial);
    }
    list.append(item);
  }
  if (!selectedDevice()) select.prepend(new Option("请选择手柄", ""));
  select.value = state.selectedId;
  renderDeviceReadings(state.serviceDisconnected);
}

function renderBattery(row, reading, disconnected) {
  const battery = disconnected ? null : reading?.battery;
  const percent = battery?.percent;
  const valid = Number.isInteger(percent) && percent >= 0 && percent <= 100;
  const stale = !disconnected && reading?.batteryStale === true;
  const auto = reading?.batteryAuto !== false;
  const age = Number.isFinite(reading?.batteryAgeMs) ? formatDuration(reading.batteryAgeMs) : "";
  const state = stale ? "stale" : !valid ? "unknown" : !auto ? "cached"
    : battery.charging ? "charging" : percent <= 20 ? "low" : "normal";
  const value = valid ? `${percent}%` : disconnected ? "—" : reading ? "暂不可读" : "读取中…";
  const title = disconnected ? "服务连接中断"
    : stale ? `电量已超过 45 秒未确认，当前未知${age ? `；最近确认 ${age}前` : ""}。${auto ? "" : "防休眠已关闭，空闲时不自动查询。"}`
    : valid ? (auto ? "手柄上报电量，约每 15 秒自动更新" : `防休眠已关闭，空闲时不自动查询${age ? `；最近确认 ${age}前` : ""}。`)
    : reading ? `未收到有效电量，手柄可能休眠或接口被占用${auto ? "" : "；防休眠已关闭，空闲时不自动查询"}`
    : "正在读取手柄电量";
  const number = row.querySelector(".battery-value");
  if (row.dataset.state === state && number.textContent === value && row.title === title) return;
  row.dataset.state = state;
  number.textContent = value;
  row.querySelector(".battery-state").textContent = stale ? "已过期"
    : !valid ? ""
    : !auto ? (age ? `已确认 ${age}前` : "已确认")
    : state === "charging" ? "充电中" : state === "low" ? "低电量" : "";
  row.querySelector(".battery-icon i").style.width = valid ? value : "0%";
  row.title = title;
}

function formatDuration(ms) {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  if (seconds < 60) return `${seconds} 秒`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} 分钟`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} 小时`;
  return `${Math.floor(hours / 24)} 天`;
}

function inputRateView(reading, disconnected) {
  if (disconnected) return { state: "disconnected", value: "— 份/秒", note: "服务连接中断" };
  if (!reading) return { state: "waiting", value: "— 份/秒", note: "等待设备状态" };
  if (reading.stale) {
    const age = Number.isFinite(reading.sampleAgeMs)
      ? `，最近更新 ${formatDuration(reading.sampleAgeMs)}前` : "";
    return { state: "stale", value: "已过期", note: `超过 5 秒未更新${age}` };
  }
  if (Number.isFinite(reading.hertz)) {
    return {
      state: "valid",
      value: `${Math.round(reading.hertz).toLocaleString("en-US")} 份/秒`,
      note: "Windows HID 实测"
    };
  }
  if (reading.state === "unavailable") return { state: "unavailable", value: "暂不可测", note: "输入接口不可用" };
  if (reading.state === "starting") return { state: "starting", value: "测量中…", note: "" };
  return { state: "waiting", value: "— 份/秒", note: "等待状态数据" };
}

function renderDeviceReadings(disconnected = false) {
  for (const item of document.querySelectorAll(".device-item")) {
    const reading = state.inputRates.find(rate => rate.deviceId === item.dataset.deviceId);
    renderBattery(item.querySelector(".device-battery"), reading, disconnected);
    const element = item.querySelector(".device-input-rate");
    const view = inputRateView(reading, disconnected);
    element.dataset.state = view.state;
    element.querySelector(".input-rate-value").textContent = view.value;
    element.querySelector(".input-rate-note").textContent = view.note;
    element.title = disconnected ? view.note : reading?.message
      ?? "Windows HID 收包率：约 1 秒窗口内实收非空报告数 ÷ 真实经过时间；静止时可能下降或为 0；不是配置档位，也不等于无线链路真实频率。";
  }
  renderDeviceReportRates();
}

export async function selectDevice(device) {
  if (state.selectedId === device.id) return;
  if (state.busy || state.motorTesting || state.saving || state.presetsBusy || state.resetting || state.serviceDisconnected || reportRateBusy) {
    toast("请等待当前操作结束再切换设备。", true);
    return;
  }
  if (state.dirty.size && !confirm("切换设备会放弃当前未保存的修改。继续切换？")) return;
  browsingSession = activeSession() ? state.session.sessionId : null;
  await loadDeviceData(device);
}

function serialRow(device, name) {
  const row = document.createElement("div");
  row.className = "device-serial";
  const value = document.createElement("span");
  value.setAttribute("aria-live", "polite");
  const button = document.createElement("button");
  button.type = "button";
  button.className = "serial-link";
  row.append(value, button);
  let pending, expiry;
  function hide() {
    clearTimeout(expiry);
    pending?.abort();
    pending = null;
    value.textContent = "设备序列号";
    value.removeAttribute("title");
    button.textContent = "查看 SN";
    button.setAttribute("aria-label", name + " · 查看 SN");
    button.setAttribute("aria-expanded", "false");
  }
  hide();
  button.onclick = async () => {
    if (pending) return hide();
    const controller = pending = new AbortController();
    button.setAttribute("aria-expanded", "true");
    button.setAttribute("aria-label", name + " · 收起 SN");
    button.textContent = "收起";
    value.textContent = "正在读取…";
    try {
      const { serial } = await request('/api/devices/' + device.id + '/serial',
        { cache: "no-store", signal: controller.signal, timeoutMs: 3000 });
      if (pending !== controller || !row.isConnected) return;
      value.textContent = serial ? "SN " + serial
        : device.transport === "receiver" ? "接收器未提供 SN" : "设备未提供 SN";
      if (!serial && /^[0-9a-f]{64}$/i.test(device.id)) {
        const local = document.createElement("small");
        local.textContent = "本机编号 " + device.id.slice(0, 8);
        value.title = "编号用于区分本机设备，换接口或接收器后可能变化。";
        value.append(local);
      }
    } catch {
      if (pending !== controller || !row.isConnected) return;
      value.textContent = "SN 暂不可读";
    }
    expiry = setTimeout(hide, 15000);
  };
  return row;
}

function renderDevicePresentation(device) {
  document.dispatchEvent(new CustomEvent("bth:device", { detail: device }));
  $("previewAudio").textContent = device?.channelCount === 2 ? "握把音频" : device?.shoulders === false ? "四通道音频" : "六通道音频";
  $("brandModel").textContent = device?.name ?? "北通鲲鹏系列";
  document.documentElement.classList.toggle("four-channel", device?.shoulders === false);
  document.documentElement.classList.toggle("grip-only", device?.gripContinuous === true);
  document.documentElement.classList.toggle("rumble-triggers", !!device?.linear);
  $("deviceDetails").textContent = device ? device.status : state.scanIssue || "接上手柄或接收器后，点击刷新检测。";
  const capabilities = hardwareCapabilities(device);
  const capabilitySummary = $("deviceCapabilities");
  if (capabilitySummary) {
    capabilitySummary.hidden = !device;
    capabilitySummary.textContent = device ? capabilities.summary : "";
    capabilitySummary.dataset.source = capabilities.source;
    capabilitySummary.dataset.trusted = String(capabilities.trusted);
  }
  const evidence = $("flydigiEvidence");
  const evidenceText = $("flydigiEvidenceText");
  if (evidence && evidenceText) {
    const diag = device?.flydigiDiagnostics;
    evidence.hidden = !isFlydigiDevice(device) || !diag;
    if (!evidence.hidden) {
      const slots = (diag.xinputSlots || []).map(s => "槽位 " + s.slot + "：" + (s.online ? "在线" : "离线") + "  " + (s.vendorId ?? "?") + ":" + (s.productId ?? "?"));
      const collections = (diag.collections || []).map(c => "MI_" + c.mi + " · UsagePage " + (c.usagePage ?? "未知") + " · Usage " + (c.usage ?? "未知") + " · I/O/F " + (c.inputReportBytes ?? "?") + "/" + (c.outputReportBytes ?? "?") + "/" + (c.featureReportBytes ?? "?"));
      evidenceText.textContent = ["USB 父设备：" + (diag.usbParentPresent ? "有" : "未确认") + "；MI_00：" + (diag.mi00Present ? "有" : "未确认") + "；FFA0：" + (diag.ffa0Collections ?? 0),
        "连接方式：USB / 2.4G 未区分；物理绑定未验证；禁止马达输出", ...slots, ...collections].join("\n");
    } else evidenceText.textContent = "";
  }
  $("demoActions").hidden = !!device;
  $("demoProduct").hidden = !!device;
  $("liveProduct").hidden = !device;
  $("livePanel").hidden = !device && !activeSession();
  const product = device ? $("liveProduct") : $("demoProduct");
  const image = device ? $("deviceImage") : $("demoProductImage");
  const url = productImage(device);
  if (image.getAttribute("src") !== url) image.src = url;
  product.classList.toggle("illustrated", !!device?.art?.startsWith("pad/"));
  const overlay = product.querySelector(".product-art svg");
  if (typeof overlay?.toggleAttribute === "function") overlay.toggleAttribute("hidden", isFlydigiDevice(device));
  if (device) image.alt = device.name;
  updateModeAvailability();
}

async function loadDeviceData(device) {
  const revision = ++state.loadRevision;
  if (state.selectedId !== device?.id) $("setupFeedback").hidden = true;
  state.selectedId = device?.id ?? "";
  $("quickMix").value = "";
  state.channelIndex = device?.shoulders === false ? 2 : 0;
  $("channelSelect").value = String(state.channelIndex);
  state.demo = !device;
  state.loading = !!device;
  state.dirty.clear();
  state.sourceModeUndo = null;
  state.keepSourceModeUndo = false;
  state.audioProcessId = "";
  state.suggestGame = false;
  state.profile = null;
  state.profileTags = {};
  if (device) delete (state.savedSourceModes ??= {})[device.id];
  state.presets = [];
  state.presetTag = null;
  state.dualSense = null;
  state.reportRate = null;
  state.reportRateUnknown = false;
  state.reportRateLoading = false;
  state.reportRateError = "";
  state.reportRateWriteError = "";
  reportRateRequest++;
  renderDevices();
  renderPresets();
  renderDevicePresentation(device);
  renderSaveState();
  renderSession(state.session);
  if (!$("drivers").hidden) loadReportRate(device);
  else renderReportRate(null, device ? "打开「环境与设置」后读取配置档位。" : "请先选择手柄。");
  try {
    const results = device ? await Promise.allSettled([
      loadVersioned(`/api/devices/${device.settingsKey ?? device.pid}/profile`, "配置"),
      loadVersioned(`/api/devices/${device.settingsKey ?? device.pid}/presets`, "预设列表"),
      loadVersioned(`/api/devices/${device.settingsKey ?? device.pid}/dualsense`, "DualSense 配置")
    ]) : [
      { status: "fulfilled", value: { data: cloneProfile(demoProfile), tag: null } },
      { status: "fulfilled", value: { data: [], tag: null } },
      { status: "fulfilled", value: { data: { gains: [65, 65, 65, 65], enabled: [true, true, true, true], triggerVibration: false }, tag: null } }
    ];
    if (revision !== state.loadRevision) return;
    const [profile, presetList, dualSense] = results;
    if (profile.status === "fulfilled") {
      state.profile = profile.value.data;
      state.profileTags.audio = profile.value.tag;
      if (device) (state.savedSourceModes ??= {})[device.id] =
        profile.value.data?.sourceMode ?? "custom";
    }
    if (presetList.status === "fulfilled") {
      state.presets = presetList.value.data ?? [];
      state.presetTag = presetList.value.tag;
    }
    if (dualSense.status === "fulfilled") {
      state.dualSense = cloneDualSense(dualSense.value.data);
      state.profileTags.dualsense = dualSense.value.tag;
    }
    state.loading = false;
    if (state.profile) applyProfileToForm();
    if (state.dualSense) applyDualSenseToForm();
    renderPresets();
    if (state.profile && usesGameAudio()) {
      state.suggestGame = !!state.profile.gamePreset;
      refreshAudioProcesses();
    }
    const names = ["配置", "预设列表", "DualSense 配置"];
    const failures = results.map((result, index) => result.status === "rejected"
      ? `${names[index]}（${result.reason?.message || "请求失败"}）` : "").filter(Boolean);
    if (failures.length) toast(`部分配置读取失败，已载入其余数据：${failures.join("；")}`, true);
  } catch (error) {
    if (revision === state.loadRevision) toast(error.message, true);
  } finally {
    if (revision === state.loadRevision) {
      state.loading = false;
      updateModeAvailability();
      renderSaveState();
      renderSession(state.session);
    }
  }
}

let optionsRequest = 0;
const optionKeys = ["startAtLogin", "keepAwake"];
function renderOptions(busy) {
  for (const key of optionKeys) {
    const input = $(key);
    input.disabled = busy || !state.optionsTag;
    if (busy || !state.optionsTag) continue;
    input.title = "";
    input.checked = state.options[key] === true;
  }
}

export async function loadOptions() {
  const revision = ++optionsRequest;
  renderOptions(true);
  try {
    const result = await request("/api/options", {}, true);
    if (revision !== optionsRequest) return;
    state.options = result.data;
    state.optionsTag = result.tag;
  } finally {
    if (revision === optionsRequest) renderOptions(false);
  }
}

export function bindOptions() {
  for (const key of optionKeys) {
    $(key).addEventListener("change", async () => {
      const revision = ++optionsRequest;
      renderOptions(true);
      try {
        const saved = await request("/api/options", {
          method: "PUT", headers: { "If-Match": state.optionsTag },
          body: JSON.stringify({ ...state.options, [key]: $(key).checked })
        }, true);
        if (revision !== optionsRequest) return;
        state.options = saved.data;
        state.optionsTag = saved.tag;
        toast(key === "keepAwake" ? "防休眠设置已保存。" : "启动设置已保存。");
      } catch (error) {
        if (revision !== optionsRequest) return;
        toast(error.message, true);
        try { await loadOptions(); } catch { /* retain the last confirmed values */ }
      } finally {
        if (revision === optionsRequest) renderOptions(false);
      }
    });
  }
}

function reportRatePath(device) {
  return `/api/devices/${device.settingsKey ?? device.pid}/report-rate?deviceId=${encodeURIComponent(device.id)}`;
}

function reportRateCacheFor(device) {
  if (!device) return null;
  const cache = state.reportRateCache ?? (state.reportRateCache = {});
  const entry = cache[device.id];
  return entry && Number.isInteger(entry.rateHz) ? entry : null;
}

function rememberReportRate(device, result) {
  if (!device || result?.supported !== true || !Number.isInteger(result.rateHz)) return;
  const cache = state.reportRateCache ?? (state.reportRateCache = {});
  cache[device.id] = {
    rateHz: result.rateHz,
    message: result.message || "",
    verifiedAt: Date.now()
  };
  renderDeviceReportRates();
}

function forgetReportRate(device) {
  if (!device) return;
  const cache = state.reportRateCache ?? (state.reportRateCache = {});
  delete cache[device.id];
  renderDeviceReportRates();
}

function reportRateAge(since) {
  if (typeof since !== "number" || !Number.isFinite(since)) return "时间未知";
  return `${formatDuration(Date.now() - since)}前`;
}

function reportRateClock(since) {
  if (typeof since !== "number" || !Number.isFinite(since)) return "时间未知";
  const date = new Date(since);
  const pad = value => String(value).padStart(2, "0");
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

function reportRateConfirmedText(entry) {
  if (typeof entry.verifiedAt !== "number" || !Number.isFinite(entry.verifiedAt)) {
    return `最近确认 ${entry.rateHz}Hz，时间未知`;
  }
  return `最近确认 ${entry.rateHz}Hz，${reportRateClock(entry.verifiedAt)}（${reportRateAge(entry.verifiedAt)}）`;
}

function reportRateCardView(device) {
  if (!device) return { state: "unread", text: "配置档位 · 未读取", title: "尚未确认此设备的配置档位。" };
  const cache = reportRateCacheFor(device);
  const selected = device.id === state.selectedId;
  const current = selected && !state.serviceDisconnected && state.reportRate?.supported === true
    && Number.isInteger(state.reportRate.rateHz) && !state.reportRateUnknown && !state.reportRateLoading;
  if (current) {
    return {
      state: "confirmed",
      text: `配置档位 · ${state.reportRate.rateHz} Hz`,
      title: `已确认当前配置档位为 ${state.reportRate.rateHz} Hz。`
    };
  }
  if (cache) {
    return {
      state: "cached",
      text: `配置档位 · 最近确认 ${cache.rateHz} Hz，当前未知`,
      title: `${reportRateConfirmedText(cache)}；${selected && state.serviceDisconnected ? "服务连接中断。" : "当前档位未确认。"}`
    };
  }
  if (selected && state.serviceDisconnected) {
    return { state: "disconnected", text: "配置档位 · 当前未知（服务连接中断）", title: "服务连接中断，当前配置档位未知。" };
  }
  if (selected && state.reportRate?.supported === false) {
    return { state: "unsupported", text: "配置档位 · 不支持", title: state.reportRate.message || "此设备不支持配置档位。" };
  }
  if (selected && state.reportRateUnknown) {
    return { state: "unknown", text: "配置档位 · 当前未知", title: state.reportRateError || "当前配置档位未知。" };
  }
  if (selected && state.reportRateLoading) {
    return { state: "loading", text: "配置档位 · 读取中…", title: "正在读取配置档位。" };
  }
  return { state: "unread", text: "配置档位 · 未读取", title: "尚未确认此设备的配置档位。" };
}

function renderDeviceReportRates() {
  for (const item of document.querySelectorAll(".device-item")) {
    const device = (state.devices ?? []).find(entry => entry.id === item.dataset.deviceId);
    const element = item.querySelector(".device-report-rate");
    if (!element) continue;
    const view = reportRateCardView(device);
    if (element.dataset.state === view.state && element.textContent === view.text && element.title === view.title) continue;
    element.dataset.state = view.state;
    element.textContent = view.text;
    element.title = view.title;
  }
}

function renderReportRate(result = state.reportRate, message = "", tone = "") {
  const select = $("reportRate");
  const status = $("reportRateStatus");
  if (!select || !status) return;
  const device = selectedDevice();
  const cache = reportRateCacheFor(device);
  const unknown = state.reportRateUnknown === true;
  const loading = state.reportRateLoading === true;
  const supported = !!device && result?.supported === true;
  const rate = Number.isInteger(result?.rateHz) ? result.rateHz : null;
  const currentKnown = !!device && !unknown && !loading && supported && rate !== null;
  let text = message || (!unknown && !loading ? result?.message || "" : "");
  if (!text) {
    if (!device) text = "请先选择手柄。";
    else if (state.serviceDisconnected) text = "服务连接中断，当前配置档位未知。";
    else if (loading) text = "正在读取配置档位…";
    else if (unknown) text = state.reportRateError || "当前配置档位未知。";
    else if (result && !supported) text = "此设备不支持配置档位。";
    else if (currentKnown) text = `当前已确认 ${rate}Hz。`;
    else text = "正在读取配置档位…";
  }
  if (device && cache && !currentKnown && (unknown || loading)) {
    text += `（${reportRateConfirmedText(cache)}）`;
  }
  if (device && state.reportRateWriteError) {
    text += ` 上次写入失败：${state.reportRateWriteError}`;
  }
  if (status.textContent !== text) status.textContent = text;
  status.dataset.tone = tone || (currentKnown ? "ok" : device && (unknown || state.serviceDisconnected) ? "warn" : "");
  status.title = cache ? reportRateConfirmedText(cache) : "";
  select.disabled = reportRateBusy || !currentKnown || activeSession() || state.serviceDisconnected;
  if (!reportRateBusy) select.value = currentKnown ? String(rate) : "";
  renderDeviceReportRates();
}

export async function loadReportRate(device = selectedDevice()) {
  if (reportRateBusy) return;
  const revision = ++reportRateRequest;
  if (!device || state.demo) {
    state.reportRate = null;
    state.reportRateUnknown = false;
    state.reportRateLoading = false;
    state.reportRateError = "";
    renderReportRate(null, !device ? "请先选择手柄。" : "演示模式不读取真实手柄配置档位。");
    return;
  }
  if (isFlydigiDevice(device) || device.capabilities?.reportRate === false) {
    state.reportRate = { supported: false, message: "飞智 APEX 5 不支持读取或切换配置档位。" };
    state.reportRateUnknown = false;
    state.reportRateLoading = false;
    state.reportRateError = "";
    renderReportRate(state.reportRate);
    return;
  }
  if (state.serviceDisconnected) {
    state.reportRate = null;
    state.reportRateUnknown = true;
    state.reportRateLoading = false;
    state.reportRateError = "服务连接中断。";
    renderReportRate(null, "服务连接中断，无法读取配置档位。", "warn");
    return;
  }
  state.reportRate = null;
  state.reportRateUnknown = false;
  state.reportRateLoading = true;
  state.reportRateError = "";
  renderReportRate(null, "正在读取配置档位…");
  try {
    const result = await request(reportRatePath(device), { cache: "no-store", timeoutMs: 8000 });
    if (revision !== reportRateRequest || device.id !== state.selectedId || state.serviceDisconnected) return;
    state.reportRateLoading = false;
    state.reportRate = result;
    if (result?.supported === true && Number.isInteger(result.rateHz)) {
      state.reportRateUnknown = false;
      state.reportRateError = "";
      rememberReportRate(device, result);
    } else if (result?.supported === true) {
      state.reportRate = null;
      state.reportRateUnknown = true;
      state.reportRateError = result.message || "未收到有效配置档位。";
    } else {
      state.reportRateUnknown = false;
      state.reportRateError = "";
      forgetReportRate(device);
    }
    renderReportRate(result);
  } catch (error) {
    if (revision !== reportRateRequest || device.id !== state.selectedId || state.serviceDisconnected) return;
    state.reportRate = null;
    state.reportRateLoading = false;
    state.reportRateUnknown = true;
    state.reportRateError = error.message || "读取配置档位失败。";
    renderReportRate(null, state.reportRateError, "warn");
  }
}

export function bindReportRate() {
  $("reportRate").addEventListener("change", async () => {
    const device = selectedDevice();
    const select = $("reportRate");
    const rate = Number(select.value);
    if (!device || !state.reportRate?.supported || ![500, 1000].includes(rate) ||
        !Number.isInteger(state.reportRate?.rateHz) || state.reportRateUnknown || state.reportRateLoading ||
        reportRateBusy || activeSession() || state.serviceDisconnected) return;
    const revision = ++reportRateRequest;
    reportRateBusy = true;
    state.reportRateUnknown = false;
    state.reportRateLoading = false;
    state.reportRateError = "";
    state.reportRateWriteError = "";
    renderReportRate(state.reportRate, `正在写入手柄并保存为 ${rate}Hz…`);
    let saved = false;
    try {
      const result = await request(reportRatePath(device), {
        method: "PUT", body: JSON.stringify({ rateHz: rate }), timeoutMs: 10000
      });
      if (revision === reportRateRequest && device.id === state.selectedId && !state.serviceDisconnected) {
        if (result?.supported === true && result.rateHz === rate) {
          state.reportRate = result;
          state.reportRateUnknown = false;
          state.reportRateError = "";
          state.reportRateWriteError = "";
          rememberReportRate(device, result);
          saved = true;
        } else {
          const message = result?.message || `回读值 ${result?.rateHz ?? "未知"} 与目标 ${rate}Hz 不一致。`;
          state.reportRate = null;
          state.reportRateUnknown = true;
          state.reportRateError = message;
          state.reportRateWriteError = message;
          toast(message, true);
        }
      }
    } catch (error) {
      if (revision === reportRateRequest && device.id === state.selectedId && !state.serviceDisconnected) {
        const message = error.message || "写入配置档位失败。";
        state.reportRate = null;
        state.reportRateUnknown = true;
        state.reportRateError = message;
        state.reportRateWriteError = message;
        toast(message, true);
      }
    } finally {
      reportRateBusy = false;
    }
    if (!saved) return loadReportRate();
    renderReportRate(state.reportRate);
    toast(state.reportRate.message || `配置档位已保存为 ${rate}Hz。`);
  });
  document.addEventListener("bth:route", event => {
    if (event.detail === "drivers" && !reportRateBusy) loadReportRate();
  });
}

export async function commitPlaybackGain(value, playbackRevision) {
  if (!playbackRevision || state.gainSaving) return;
  state.gainSaving = true;
  $("playbackGain").disabled = true;
  $("resetPlaybackGain").disabled = true;
  try {
    await request("/api/session/playback-gain", {
      method: "PUT", body: JSON.stringify({ gain: value, playbackRevision })
    });
    // Playback gains share the options ETag with the Windows login setting.
    if (!$("startAtLogin").disabled) await loadOptions();
  } catch (error) {
    toast(error.message, true);
  } finally {
    state.gainSaving = false;
    await pollStatus();
    renderSession(state.session);
  }
}

export async function pollStatus() {
  if (statusPolling) return;
  statusPolling = true;
  const revision = ++statusRequest;
  let loadOwner = null;
  try {
    const status = await request("/api/status", {timeoutMs: 3000});
    if (revision < statusApplied) return;
    statusApplied = revision;
    const wasActive = activeSession();
    if (state.serviceDisconnected || state.session?.sessionId !== status.session.sessionId ||
        state.session?.dualSenseStage !== status.session.dualSenseStage) resetFormatScan();
    const wasDisconnected = state.serviceDisconnected;
    state.serviceDisconnected = false;
    state.session = status.session;
    const nowActive = activeSession();
    if ((wasDisconnected || wasActive !== nowActive) && !$("drivers").hidden) {
      if (nowActive) renderReportRate(state.reportRate, "请先停止会话并退出北通智控，再修改配置档位。", "warn");
      else loadReportRate();
    }
    if (wasActive && !nowActive) {
      refreshSetupAudio();
      // HidHide has released the physical interface. Clear cached attached-only entries.
      if (state.devices.some(d => d.sessionAttached)) setTimeout(() => refreshDevices(), 350);
    }
    state.activeDevice = status.activeDevice ?? null;
    state.inputRates = status.inputRates ?? [];
    renderDeviceReadings();
    state.drivers = status.drivers;
    const heartbeat = $("keepAwakeStatus");
    const message = status.keepAwake?.message || "暂时无法读取心跳状态";
    if (heartbeat.textContent !== message) heartbeat.textContent = message;
    heartbeat.dataset.tone = status.keepAwake?.responding ? "ok" : "";
    const warning = $("configurationWarning");
    if (warning.textContent !== (status.configurationWarning || "")) {
      warning.textContent = status.configurationWarning || "";
      warning.hidden = !status.configurationWarning;
    }
    document.dispatchEvent(new CustomEvent("bth:session", { detail: status.session }));
    $("versionChip").textContent = status.version;
    $("versionChip").title = status.build || status.version;
    $("serviceAddress").textContent = `127.0.0.1:${status.port}`;
    $("serviceState").textContent = "服务运行中";
    $("topbarServiceState").textContent = status.version ? `服务运行中 · v${status.version}` : "服务运行中";
    $("serviceDot").className = "status-dot on";
    $("serviceCardDot").className = "status-dot on";
    $("profilePath").textContent = status.profileDirectory;
    $("logPath").textContent = status.logDirectory;
    renderSession(status.session);
    loadOwner = ownerWithoutLoadedProfile();
  } catch (error) {
    if (revision < statusApplied) return;
    statusApplied = revision;
    if (!state.serviceDisconnected) resetFormatScan();
    state.serviceDisconnected = true;
    reportRateRequest++;
    state.reportRateUnknown = true;
    state.reportRateLoading = false;
    state.reportRateError = "服务连接中断。";
    $("keepAwakeStatus").textContent = "服务连接中断，无法确认心跳状态";
    $("keepAwakeStatus").dataset.tone = "warn";
    $("serviceState").textContent = "连接中断";
    // Keep the session lock until a fresh status arrives. Never infer a stop
    // or a successful USB restore from a failed request.
    renderSession(state.session);
    renderDsChecks(null, null);
    renderDeviceReadings(true);
    $("topbarServiceState").textContent = "连接中断";
    $("serviceDot").className = "status-dot error";
    $("serviceCardDot").className = "status-dot error";
    if (!$("drivers").hidden) renderReportRate(state.reportRate, "服务连接中断，无法读取配置档位。", "warn");
  } finally {
    statusPolling = false;
  }
  // Loading a device is a full page operation; never hold the status poll lock
  // while it runs. Recheck freshness and locks after releasing the poll.
  if (loadOwner && revision === statusApplied && ownerWithoutLoadedProfile()?.id === loadOwner.id) {
    if (!state.devices.some(device => device.id === loadOwner.id)) state.devices.push(loadOwner);
    await loadDeviceData(loadOwner);
  }
}

function ownerWithoutLoadedProfile() {
  const owner = state.activeDevice;
  if (browsingSession && browsingSession === state.session?.sessionId && selectedDevice()) return null;
  return activeSession() && owner && owner.id !== state.selectedId && !state.dirty.size
    && !state.loading && !state.saving && !state.presetsBusy && !state.motorTesting && !state.busy && !state.resetting && !reportRateBusy
    ? owner : null;
}
