// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $, state, defaultBands, activeSession, demoDevice, demoProfile } from "./state.js";
import { request, toast } from "./api.js";
import { cloneProfile, applyProfileToForm, applyDualSenseToForm, applySavedProfile, readProfileFromForm, readDualSenseFromForm, setMode, loadChannel, updateChannelFromForm } from "./profile.js";
import { renderPresets, savedMixLocked } from "./presets.js";
import { resetFormatScan, renderDsChecks, bridgeReady } from "./dualsense.js";
import { renderDrivers } from "./drivers.js";
let statusRequest = 0;
let statusApplied = 0;
let statusPolling = false;
let playbackPolling = false;
function selectedDevice() {
  return state.devices.find(device => device.id === state.selectedId) || null;
}

function editableDevice() {
  if (!state.demo) return selectedDevice();
  return $("audioResponse").value === "adaptive"
    ? { ...demoDevice, nativeRhythm:true, linear:false, linearEffects:false } : demoDevice;
}
function renderChannelOverrides() {
  const fixed = [4, 5].filter(i => state.profile?.channels?.[i] && !state.profile.channels[i].followTriggerResponse);
  $("followTriggerResponse").hidden = !fixed.length;
  $("triggerResponseScope").textContent = fixed.length === 2
    ? "左右扳机都使用独立灵敏度和门限。恢复跟随后保留各自频段曲线。"
    : fixed.length ? `共用灵敏度和门限只影响${fixed[0] === 4 ? "右" : "左"}扳机。`
    : "左右扳机均跟随共用灵敏度和门限。";
  const names = ["左肩键", "右肩键", "左握把", "右握把", "左扳机", "右扳机"];
  const overrides = names.filter((_,i) => state.profile?.channels?.[i]);
  const note = $("channelOverrideNotice");
  note.hidden = !overrides.length;
  note.textContent = `独立通道已启用：${overrides.join("、")}。肩键／握把的整组调节会同步到左右独立通道；频段曲线保留。扳机独立强度请在左右扳机卡片调节。`;
}
function markDirty(mode = "audio") {
  if (!state.profile || state.loading) return;
  if (state.demo) return renderChannelOverrides();
  state.dirty.add(mode);
  state.editRevision++;
  renderSaveState();
}

function renderSaveState() {
  const dirty = state.dirty.has(state.mode);
  const status = $("saveState");
  status.textContent = state.demo ? "仅供演示" : state.loading ? "正在读取配置" : !state.profile ? "配置未加载"
    : state.saving ? "正在保存" : dirty ? "有未保存修改" : "配置已保存";
  status.classList.toggle("dirty", dirty);
  $("saveProfile").disabled = state.demo || !state.profile || state.loading || state.saving || !dirty;
  $("resetProfile").disabled = !state.profile || state.loading || state.saving || state.resetting || activeSession() || state.motorTesting;
  $("restoreProfile").disabled = state.demo || $("resetProfile").disabled;
  for (const id of ["addPreset", "importPresets", "exportPresets", "restorePresets"]) {
    $(id).disabled = state.demo || !state.profile || state.loading || state.saving || state.presetsBusy;
  }
  renderChannelOverrides();
}


function syncGroupChannelField(id) {
  const fields = {shoulderGain:[0,"gain"],shoulderSensitivity:[0,"sensitivity"],shoulderThreshold:[0,"threshold"],
    gripGain:[2,"gain"],gripSensitivity:[2,"sensitivity"],gripThreshold:[2,"threshold"]};
  const field = fields[id];
  if (!field || !state.profile?.channels) return;
  for (const i of [field[0],field[0]+1]) {
    if (state.profile.channels[i]) state.profile.channels[i] = {...state.profile.channels[i],[field[1]]:Number($(id).value)};
  }
  loadChannel();
}
async function refreshDevices(event) {
  const buttons = [$("refreshDevices"), $("setupRefresh")];
  if (buttons[0].disabled || state.presetsBusy || state.motorTesting) return;
  for (const button of buttons) button.disabled = true;
  if (event) refreshSetupAudio();
  try {
    await pollStatus();
    const previousDevices = state.devices;
    const previous = state.selectedId;
    const scan = await request("/api/devices?details=true");
    state.devices = scan.devices;
    state.scanIssue = scan.issue;
    if (previous && selectedDevice() && state.profile) {
      renderDevicePresentation(selectedDevice());
      renderDevices();
      renderSession(state.session);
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

async function refreshDefaultPlayback() {
  if (playbackPolling || $("workspace").hidden || document.hidden) return;
  playbackPolling = true;
  try {
    const playback = await request("/api/audio/default-playback", { cache: "no-store" });
    state.defaultPlayback = playback?.name || "";
  } catch {
    state.defaultPlayback = "";
  } finally {
    playbackPolling = false;
    renderSetupPlayback();
  }
}

function usesGameAudio() {
  return state.mode === "audio" && !!state.profile && $("audioResponse").value === "adaptive";
}

function refreshSetupAudio() {
  if (usesGameAudio()) refreshAudioProcesses();
  else refreshDefaultPlayback();
}

async function refreshAudioProcesses() {
  if (state.audioProcessesLoading || activeSession() || !usesGameAudio() || $("workspace").hidden || document.hidden) return;
  state.audioProcessesLoading = true;
  renderSession(state.session);
  const select = $("setupAudioProcess");
  try {
    const sources = await request("/api/audio/processes", { cache: "no-store" });
    const previous = state.audioProcessId;
    const keepSelection = sources.some(process => process.id === previous);
    const game = gameMixes.find(item => item.id === state.profile?.gamePreset);
    const suggested = state.suggestGame && usesGameAudio() && !previous ? suggestedProcess(game, sources) : "";
    state.suggestGame = false;
    state.audioProcessId = keepSelection ? previous : suggested;
    select.replaceChildren(new Option(sources.length ? "请选择游戏进程" : "没有可选的音频进程", ""));
    for (const process of sources) select.add(new Option(`${process.name} · PID ${process.pid}`, process.id));
    select.value = state.audioProcessId;
    state.audioProcessHint = sources.length ? "播放游戏声音后可在列表中找到它。" : "请先让游戏播放声音，再刷新进程。";
    if (previous && !keepSelection) state.audioProcessHint = "之前选择的进程已离开列表，请重新选择。";
    if (suggested) state.audioProcessHint = "已匹配游戏进程，请核对后启动。";
  } catch (error) {
    state.audioProcessId = "";
    select.replaceChildren(new Option("音频进程不可用", ""));
    state.audioProcessHint = error.message;
  } finally {
    state.audioProcessesLoading = false;
    renderSession(state.session);
  }
}

function renderSetupPlayback() {
  const running = activeSession();
  const adaptive = running ? state.session.engine === "Rust · 自适应游戏触觉" : usesGameAudio();
  const picking = adaptive && !running && !state.demo;
  const current = running && state.session.playbackEndpointName;
  $("setupProcessRow").hidden = !picking;
  $("setupPlaybackRow").hidden = picking;
  $("setupSoundSettings").hidden = adaptive && running;
  $("setupAudioProcess").disabled = state.audioProcessesLoading || state.busy;
  $("setupProcessRefresh").disabled = state.audioProcessesLoading || state.busy;
  if (picking) {
    $("setupPlaybackHint").textContent = state.audioProcessesLoading ? "正在读取 Windows 音频进程…" : state.audioProcessHint;
    return;
  }
  const source = current || state.defaultPlayback || (state.defaultPlayback === undefined
    ? "正在识别播放设备…" : "暂未识别到播放设备");
  const output = $("setupPlayback");
  const label = adaptive && running && !current ? "正在打开游戏进程…" : source;
  if (output.value !== label) output.value = label;
  output.title = label;
  $("setupPlaybackHint").textContent = adaptive && running ? "播放增益按游戏进程名和方案保存" : current ? "会话正在使用的播放设备" : "Windows 默认播放设备";
}

function renderDevices() {
  const list = $("deviceList");
  const select = $("setupDevice");
  list.replaceChildren();
  select.replaceChildren();
  $("deviceCount").textContent = `${state.devices.length} 台`;
  if (!state.devices.length) {
    select.add(new Option(state.scanIssue ? "已发现手柄，接口不可用" : "未检测到兼容手柄", ""));
    select.disabled = true;
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = state.scanIssue || "未检测到兼容手柄。";
    list.append(empty);
    return;
  }
  for (const device of state.devices) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "device-row";
    button.setAttribute("aria-current", device.id === state.selectedId ? "true" : "false");
    const art = device.art ? `<img src="/device-${device.art}" alt="">` : `<svg><use href="#i-controller"></use></svg>`;
    button.innerHTML = `
      <span class="device-icon">${art}</span>
      <span class="device-copy">
        <span class="device-name"></span>
        <span class="device-meta"></span>
      </span>
      <span class="status-dot ${device.input && device.access === "ready" ? "on" : "warn"}"></span>`;
    button.querySelector(".device-name").textContent = device.name;
    const sameModel = state.devices.filter(item => item.pid === device.pid);
    const unit = sameModel.length > 1 ? ` · 设备 ${sameModel.indexOf(device) + 1}` : "";
    const transport = device.transport === "receiver" ? "USB 接收器" : device.transport === "bluetooth" ? "蓝牙" : device.transport === "usb" ? "USB" : "";
    select.add(new Option(`${device.name}${transport ? ` · ${transport}` : ""}${unit}`, device.id));
    button.querySelector(".device-meta").textContent = device.details + unit;
    button.addEventListener("click", () => selectDevice(device));
    const item = document.createElement("div");
    item.className = "device-item";
    const rate = document.createElement("div");
    rate.className = "device-input-rate";
    rate.dataset.deviceId = device.id;
    rate.innerHTML = `<span>实时回报率</span><strong class="input-rate-value">测量中…</strong><small class="input-rate-note"></small>`;
    item.append(button, rate);
    list.append(item);
  }
  if (!selectedDevice()) select.prepend(new Option("请选择手柄", ""));
  select.value = state.selectedId;
  renderInputRates();
}

function renderInputRates(disconnected = false) {
  for (const element of document.querySelectorAll(".device-input-rate")) {
    const reading = state.inputRates.find(rate => rate.deviceId === element.dataset.deviceId);
    const measured = !disconnected && Number.isFinite(reading?.hertz);
    element.querySelector(".input-rate-value").textContent = disconnected ? "— Hz"
      : measured ? `${Math.round(reading.hertz).toLocaleString("en-US")} Hz`
      : reading?.state === "unavailable" ? "暂不可测" : "测量中…";
    const note = disconnected ? "服务连接中断" : measured ? "输入实测 · 转动摇杆观察"
      : reading?.state === "unavailable" ? "输入接口不可用" : "等待原生输入接口";
    element.querySelector(".input-rate-note").textContent = note;
    element.title = disconnected ? note : reading?.message
      ?? "Windows HID 实收输入报告率，约 1 秒更新；静止时可能减少上报。";
  }
}

async function selectDevice(device) {
  if (state.selectedId === device.id) return;
  if (activeSession() || state.busy || state.motorTesting || state.saving || state.presetsBusy) {
    toast("请等待当前操作结束再切换设备。", true);
    return;
  }
  if (state.dirty.size && !confirm("切换设备会放弃当前未保存的修改。继续切换？")) return;
  await loadDeviceData(device);
}

function renderDevicePresentation(device) {
  document.dispatchEvent(new CustomEvent("bth:device", { detail: device }));
  $("deviceDetails").textContent = device ? device.status : state.scanIssue || "接上手柄或接收器后，点击刷新检测。";
  $("demoActions").hidden = !!device;
  $("demoProduct").hidden = !!device;
  $("liveProduct").hidden = !device;
  $("livePanel").hidden = !device && !activeSession();
  if (!device && !$("demoProductImage").hasAttribute("src")) $("demoProductImage").src = "/device-kp70c.jpg";
  $("deviceImage").toggleAttribute("hidden", !device?.art);
  $("deviceImagePlaceholder").toggleAttribute("hidden", !!device?.art);
  if (device?.art) {
    $("deviceImage").src = `/device-${device.art}`;
    $("deviceImage").alt = device.name;
  }
  updateModeAvailability();
}

async function loadDeviceData(device) {
  const revision = ++state.loadRevision;
  if (state.selectedId !== device?.id) $("setupFeedback").hidden = true;
  state.selectedId = device?.id ?? "";
  state.demo = !device;
  state.loading = !!device;
  state.dirty.clear();
  state.audioProcessId = "";
  state.suggestGame = false;
  state.profile = null;
  state.profileTags = {};
  state.presets = [];
  state.presetTag = null;
  state.dualSense = null;
  renderDevices();
  renderPresets();
  renderDevicePresentation(device);
  renderSaveState();
  renderSession(state.session);
  try {
    const [profile, presetList, dualSense] = device ? await Promise.all([
      request(`/api/devices/${device.pid}/profile`, {}, true),
      request(`/api/devices/${device.pid}/presets`, {}, true),
      request(`/api/devices/${device.pid}/dualsense`, {}, true)
    ]) : [
      { data: cloneProfile(demoProfile), tag: null },
      { data: [], tag: null },
      { data: { gains: [65, 65, 65, 65], enabled: [true, true, true, true] }, tag: null }
    ];
    if (revision !== state.loadRevision) return;
    state.profile = profile.data;
    state.presets = presetList.data;
    state.presetTag = presetList.tag;
    state.dualSense = dualSense.data;
    state.profileTags = { audio: profile.tag, dualsense: dualSense.tag };
    state.loading = false;
    applyProfileToForm();
    applyDualSenseToForm();
    renderPresets();
    if (usesGameAudio()) {
      state.suggestGame = !!state.profile.gamePreset;
      refreshAudioProcesses();
    }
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

async function loadOptions() {
  const result = await request("/api/options", {}, true);
  state.options = result.data;
  state.optionsTag = result.tag;
  $("startAtLogin").disabled = false;
  $("startAtLogin").checked = !!state.options.startAtLogin;
}

async function commitPlaybackGain(value, playbackRevision) {
  if (!playbackRevision || state.gainSaving) return;
  state.gainSaving = true;
  $("playbackGain").disabled = true;
  $("resetPlaybackGain").disabled = true;
  try {
    await request("/api/session/playback-gain", {
      method: "PUT", body: JSON.stringify({ gain: value, playbackRevision })
    });
  } catch (error) {
    toast(error.message, true);
  } finally {
    state.gainSaving = false;
    await pollStatus();
    renderSession(state.session);
  }
}

async function pollStatus() {
  if (statusPolling) return;
  statusPolling = true;
  const revision = ++statusRequest;
  try {
    const status = await request("/api/status", {signal: AbortSignal.timeout(3000)});
    if (revision < statusApplied) return;
    statusApplied = revision;
    const wasActive = activeSession();
    if (state.serviceDisconnected || state.session?.sessionId !== status.session.sessionId ||
        state.session?.dualSenseStage !== status.session.dualSenseStage) resetFormatScan();
    state.serviceDisconnected = false;
    state.session = status.session;
    if (wasActive && !activeSession()) refreshSetupAudio();
    state.activeDevice = status.activeDevice ?? null;
    state.inputRates = status.inputRates ?? [];
    renderInputRates();
    state.drivers = status.drivers;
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
    renderDrivers(status.drivers);
    const owner = state.activeDevice;
    if (activeSession() && owner && owner.id !== state.selectedId && !state.dirty.size
        && !state.loading && !state.saving && !state.presetsBusy && !state.motorTesting) {
      if (!state.devices.some(device => device.id === owner.id)) state.devices.push(owner);
      await loadDeviceData(owner);
    }
  } catch (error) {
    if (revision < statusApplied) return;
    statusApplied = revision;
    if (!state.serviceDisconnected) resetFormatScan();
    state.serviceDisconnected = true;
    $("serviceState").textContent = "连接中断";
    // Keep the session lock until a fresh status arrives. Never infer a stop
    // or a successful USB restore from a failed request.
    renderSession(state.session);
    renderDsChecks(null, null);
    renderInputRates(true);
    $("outputRefreshRate").textContent = "— Hz";
    $("outputRefreshRate").title = "服务连接中断";
    $("refreshRateNote").hidden = true;
    $("topbarServiceState").textContent = "连接中断";
    $("serviceDot").className = "status-dot error";
    $("serviceCardDot").className = "status-dot error";
  } finally {
    statusPolling = false;
  }
}

function renderSession(session) {
  if (!session) return;
  const otherTarget = activeSession() && state.activeDevice && state.activeDevice.id !== state.selectedId;
  $("sessionTargetNotice").hidden = !otherTarget;
  $("sessionTargetNotice").textContent = otherTarget
    ? `当前会话使用 ${state.activeDevice.name}。此页未保存的修改已保留；停止按钮控制正在运行的会话。`
    : "";
  const rate = $("outputRefreshRate");
  const sessionActive = !["stopped", "error"].includes(session.state);
  const runningMode = session.engine === "DualSense 桥接" ? "dualsense" : "audio";
  if (sessionActive && state.mode !== runningMode) {
    state.mode = runningMode;
    updateModeAvailability();
    renderSaveState();
  }
  const virtual = session.engine === "DualSense 桥接" || (!sessionActive && state.mode === "dualsense");
  const nativeRhythm = ["Rust · 六通道节奏", "Rust · 自适应游戏触觉"].includes(session.engine);
  $("refreshRateLabel").textContent = virtual ? "虚拟手柄刷新率" : nativeRhythm ? "触觉指令发送率" : "触觉输出刷新率";
  const hz = virtual ? session.virtualReportRateHz : session.outputRefreshRateHz;
  const dsReady = virtual && bridgeReady(session);
  const reporting = !state.serviceDisconnected && (virtual ? dsReady : session.running) && Number.isFinite(hz);
  const rateUnsupported = session.running && !virtual && session.engine === "兼容音频引擎" && !reporting;
  rate.textContent = reporting ? `${hz.toFixed(1)} Hz`
    : rateUnsupported ? "不支持测量" : session.running ? "等待数据" : session.state === "starting" ? "测量中…" : "— Hz";
  $("refreshRateNote").hidden = !rateUnsupported;
  $("refreshRateNote").textContent = rateUnsupported ? "兼容音频引擎未提供实际输出次数，不代表震动异常。" : "";
  rate.title = reporting ? virtual ? "由桥接报告的 ds_writes 与实际测量时长计算，表示虚拟 DualSense 输入报告的写入频率。"
    : nativeRhythm ? "约一秒内各原生通道成功发送的指令总数；同一轮可能发送多条，不代表马达或输入刷新率。"
    : "最近一秒成功提交到手柄的触觉输出次数；输出不变时会减少发送，不代表 USB 硬件回报率。"
    : rateUnsupported ? "当前扳机使用兼容音频引擎，它未提供实际输出次数，不能测量输出刷新率。" : session.running ? "等待引擎上报刷新率；过期数据不继续显示。" : "启动触觉会话后测量。";
  const chip = $("sessionChip");
  const label = chip.querySelector("span:last-child");
  const dot = chip.querySelector(".status-dot");
  const labels = {
    stopped: "未启动",
    starting: "启动中",
    running: "运行中",
    waiting: "等待绑定",
    reconnecting: "重连音频",
    stopping: "停止中",
    restoring: "恢复设备",
    error: "异常"
  };
  label.textContent = state.serviceDisconnected ? "连接中断" : labels[session.state] || session.state;
  chip.className = `state-chip ${session.state}`;
  dot.className = `status-dot ${session.state === "running" ? "on" : session.state === "error" ? "error" : session.state === "stopped" ? "" : "warn"}`;
  $("liveTitle").textContent = virtual ? "DualSense 兼容状态" : "实时触觉状态";
  $("liveAudioGrid").hidden = virtual;
  $("liveAudioFooter").hidden = virtual;
  $("liveDualSense").hidden = !virtual;
  $("dsLiveState").textContent = dsReady ? "桥接已就绪" : label.textContent;
  renderDsChecks(session, state.drivers);
  $("dsLiveRate").textContent = virtual && reporting ? `${hz.toFixed(1)} Hz` : "— Hz";
  $("liveMessage").textContent = state.serviceDisconnected ? "服务连接中断，无法确认当前会话状态。" : session.message || (virtual
    ? dsReady ? "桥接报告已就绪。请在手柄测试确认游戏输入，并在游戏内分别测试触觉和扳机。" : "启动兼容后可检查虚拟手柄连接和报告刷新率。"
    : session.running ? "音频触觉输出正在运行。" : "启动后可查看音频输入与六通道输出。");
  $("engineLabel").textContent = session.engine;
  renderSetupPlayback();
  const gain = $("playbackGain");
  gain.disabled = !session.playbackGeneration || session.playbackGainPending || state.gainSaving;
  $("audioGainWarning").hidden = virtual || !session.running || session.playbackGain <= 6;
  $("resetPlaybackGain").disabled = gain.disabled;
  if (state.gainEditRevision === null || state.gainEditRevision !== session.playbackRevision) {
    gain.value = session.playbackGain;
    $("playbackGainValue").textContent = session.playbackGainPending ? "正在恢复增益…" : `${session.playbackGain} dB`;
  }

  const values = {
    shoulderLeft: session.shoulderLeft,
    shoulderRight: session.shoulderRight,
    gripLeft: session.gripLeft,
    gripRight: session.gripRight,
    triggerLeft: session.triggerLeft,
    triggerRight: session.triggerRight
  };
  for (const [name, value] of Object.entries(values)) {
    $(`meter${name[0].toUpperCase()}${name.slice(1)}`).style.width = `${Math.max(0, Math.min(100, value))}%`;
    $(`value${name[0].toUpperCase()}${name.slice(1)}`).textContent = `${value}%`;
  }
  if (!virtual) drawWaveform(session.history || []);
  const historySeconds = Number.isFinite(session.historyDurationSeconds) ? Math.max(0, session.historyDurationSeconds) : 0;
  $("waveHistoryStart").textContent = historySeconds ? `−${historySeconds.toFixed(1)} 秒` : "—";
  $("waveHistoryMiddle").textContent = historySeconds ? `−${(historySeconds / 2).toFixed(1)} 秒` : "—";
  renderTriggerOutput(session);

  const button = $("sessionButton");
  const running = activeSession();
  const stopUnavailable = state.busy || state.motorTesting || ["stopping", "restoring"].includes(session.state);
  $("previewOpen").disabled = !!running || state.busy || state.loading || state.motorTesting;
  $("previewOpen").title = running ? "请先停止当前会话，再进入离线预览" : "无需连接手柄，单独试调各通道";
  $("livePanel").hidden = state.demo && !running;
  const target = selectedDevice();
  updateGameAvailability();
  const presetLocked = savedMixLocked();
  for (const apply of $("presetList").querySelectorAll("[data-apply-mix]")) {
    if (apply.disabled !== presetLocked) apply.disabled = presetLocked;
  }
  const quickMotor = !!target?.nativeRhythm && target.access === "ready" && !target.sessionAttached && target.input && !running;
  $("setupDevice").disabled = !state.devices.length || running || state.loading || stopUnavailable || state.saving || state.presetsBusy;
  $("setupMotorTest").hidden = !!target && !quickMotor;
  $("setupMotorTest").disabled = !quickMotor || stopUnavailable || state.loading;
  $("setupMotorTest").querySelector("span").textContent = state.motorTesting ? "测试中…" : "测试震动";
  $("setupGamepadTest").hidden = !target || quickMotor;
  const stop = $("topbarStop");
  stop.hidden = !running;
  stop.disabled = stopUnavailable;
  $("topbarStopLabel").textContent = virtual ? "停止 DS 兼容" : "停止音频震动";
  const bridgeBlocked = state.mode === "dualsense" && !state.drivers?.previewReady;
  button.title = !running && bridgeBlocked ? state.drivers?.message || "正在检查桥接环境…" : "";
  button.disabled = running ? stopUnavailable : state.busy || state.motorTesting || !target || !state.profile || state.loading || state.saving || bridgeBlocked
    || (usesGameAudio() && (!state.audioProcessId || state.audioProcessesLoading));
  button.classList.toggle("stop", running);
  button.querySelector("use").setAttribute("href", running ? "#i-stop" : "#i-play");
  button.querySelector("span").textContent = running
    ? session.state === "restoring" ? "正在恢复实体手柄…" : session.state === "stopping" ? "正在停止…" : virtual ? "停止 DualSense 兼容" : "停止音频震动"
    : state.mode === "dualsense" ? "启动 DualSense 兼容" : "启动音频震动";
  const device = editableDevice();
  document.querySelectorAll(".segmented button[data-mode]").forEach((item) => {
    const unsupported = item.dataset.mode === "dualsense" &&
      (!document.documentElement.classList.contains("bridge-native") || !device?.forceTriggers);
    item.disabled = unsupported || running || ["starting", "stopping"].includes(session.state);
  });
  $("audioResponse").disabled = running || state.loading;
  $("resetProfile").disabled = running || state.loading || state.saving || state.resetting || state.motorTesting || !state.profile;
  $("restoreProfile").disabled = state.demo || $("resetProfile").disabled;
  $("applyMusicRhythm").disabled = running || state.loading || (!state.demo && !device?.nativeRhythm);
}

function drawWaveform(history) {
  const canvas = $("waveform");
  const context = canvas.getContext("2d");
  const width = canvas.width;
  const height = canvas.height;
  context.clearRect(0, 0, width, height);
  context.fillStyle = "#fcfcfd";
  context.fillRect(0, 0, width, height);
  context.strokeStyle = "#ececf1";
  context.lineWidth = 1;
  for (let i = 1; i < 4; i++) {
    const y = (height / 4) * i;
    context.beginPath();
    context.moveTo(0, y);
    context.lineTo(width, y);
    context.stroke();
  }
  for (let i = 1; i < 8; i++) {
    const x = (width / 8) * i;
    context.beginPath();
    context.moveTo(x, 0);
    context.lineTo(x, height);
    context.stroke();
  }
  if (!history.length) {
    context.fillStyle = "#7c7f89";
    context.font = "14px 'Microsoft YaHei', 'Segoe UI', sans-serif";
    context.fillText("等待音频输入", 18, height / 2 + 5);
    return;
  }
  context.strokeStyle = "#ce3d3e";
  context.lineWidth = 2;
  context.beginPath();
  history.forEach((value, index) => {
    const x = (index / Math.max(1, history.length - 1)) * width;
    const y = height - 8 - (Math.max(0, Math.min(100, value)) / 100) * (height - 16);
    if (index === 0) context.moveTo(x, y);
    else context.lineTo(x, y);
  });
  context.stroke();
}

function updateModeAvailability() {
  const device = editableDevice();
  const rhythmSupported = state.demo || !!device?.nativeRhythm;
  $("audioResponse").querySelector('[value="rhythm"]').disabled = !rhythmSupported;
  $("audioResponse").querySelector('[value="adaptive"]').disabled = !rhythmSupported;
  $("audioResponse").disabled = activeSession() || state.loading;
  $("applyMusicRhythm").disabled = !rhythmSupported || activeSession() || state.loading;
  updateAudioResponseControls();
  const dualSenseButton = document.querySelector('.segmented button[data-mode="dualsense"]');
  const publicRelease = !document.documentElement.classList.contains("bridge-native");
  dualSenseButton.disabled = publicRelease || !device?.forceTriggers;
  dualSenseButton.title = device?.forceTriggers ? "" : "当前设备不支持 DualSense 兼容";
  if (state.mode === "dualsense" && (publicRelease || !device?.forceTriggers) && !(activeSession() && state.session.engine === "DualSense 桥接")) state.mode = "audio";
  document.querySelectorAll(".segmented button[data-mode]").forEach((button) => {
    button.setAttribute("aria-pressed", button.dataset.mode === state.mode ? "true" : "false");
  });
  $("audioPanels").hidden = state.mode !== "audio";
  $("dualsensePanel").hidden = state.mode !== "dualsense";
  const continuous = $("audioResponse").value === "continuous";
  $("shoulderPanel").hidden = continuous || !device?.shoulders;
  $("triggerPanel").hidden = continuous || !device?.direct;
  $("gripEnabled").disabled = $("gripSource").disabled = continuous;
  $("triggerPanel").querySelectorAll(".trigger-common [data-force]").forEach(input => input.hidden = !!device?.linear);
  $("channelPanel").hidden = !state.profile;
  $("audioPanels").inert = state.loading || !state.profile;
  $("dualsensePanel").inert = state.loading || !state.profile;
  for (let index = 0; index < 2; index++) $(`dsMotor${index}`).hidden = !device?.shoulders;
  renderTriggerTuning();
  const isolated = document.documentElement.classList.contains("bridge-isolated");
  $("dualSenseState").textContent = isolated ? "隔离预览 · HidHide + USB/IP" : "原生预览 · 实体手柄仍可见";
  if (isolated) $("dsIsolationNote").textContent = "启动后临时隐藏实体手柄，停止后撤销本次修改。请先退出游戏和其他映射工具，等桥接就绪再开游戏。";
}

function setRange(id, value, outputId, suffix = "%") {
  const input = $(id);
  input.value = value;
  if (outputId) $(outputId).textContent = `${input.value}${suffix}`;
}

function updateGripControls() {
  const enabled = $("gripEnabled").checked && $("gripSource").value === "audio";
  for (const id of ["gripGain", "gripSensitivity", "gripThreshold"]) $(id).disabled = !enabled;
  $("gripHint").textContent = !$("gripEnabled").checked
    ? "握把输出已关闭。"
    : enabled ? "音频触觉模式：建议关闭游戏内的握把震动。" : "原生震动模式：强度由游戏控制。";
}

function updateResistanceControls() {
  const adaptive = $("audioResponse").value === "adaptive";
  const enabled = adaptive && $("triggerEnabled").checked && editableDevice()?.nativeRhythm;
  const resistance = $("adaptiveResistance");
  resistance.disabled = !enabled;
  $("audioPanels").classList.toggle("bass-resistance", !!enabled && resistance.checked);
  const hint = $("adaptiveResistanceHint");
  hint.hidden = !adaptive;
  hint.textContent = !enabled ? "开启下方的扳机输出后，可选低频阻力。"
    : resistance.checked ? "短击先反冲，持续低频再增加阻力，静音后释放。请在扳机卡片或共用参数中调节基础阻力，设为 0 即不施力。"
    : "低频阻力已关闭，扳机只响应短击。";
}

function updateAudioResponseControls() {
  const response = $("audioResponse").value;
  const device = editableDevice();
  $("audioPanels").classList.toggle("adaptive-mode", response === "adaptive");
  $("audioPanels").classList.toggle("native-audio", response !== "continuous");
  $("adaptiveControls").hidden = response !== "adaptive";
  updateResistanceControls();
  $("triggerPressRow").hidden = !device?.linear && !(device?.nativeRhythm && response !== "continuous");
  for (const option of $("channelSelect").options) {
    const index = Number(option.value);
    option.hidden = index < 2 ? response === "continuous" || !device?.shoulders
      : index > 3 && (response === "continuous" || !device?.direct);
    option.disabled = option.hidden;
  }
  if ($("channelSelect").selectedOptions[0]?.disabled) {
    $("channelSelect").value = "2";
    loadChannel();
  }
  for (const id of ["dialogueStrength", "bgmSuppression", "dialogueLowLatency"]) $(id).disabled = response !== "continuous";
  $("audioResponseHint").textContent = response === "adaptive" ? "在首页选择游戏进程。肩键响应短击，握把表现低频余震，扳机跟随冲击短促反弹。可分别调节强度、灵敏度与门限。按住才输出需要唯一匹配的 XInput 手柄。"
    : response === "rhythm"
    ? "节奏模式检测各频段的新能量，短促输出后快速释放。扳机强度现只计算一次，旧方案可能更强，建议先调低试用。"
    : "连续模式仅启用音频握把，需要唯一匹配的 XInput 手柄。切回六通道时恢复原来的开关。";
}

export { state, activeSession };
export { setRange };
export { refreshDevices };
export { refreshDefaultPlayback };
export { usesGameAudio };
export { refreshSetupAudio };
export { refreshAudioProcesses };
export { renderSetupPlayback };
export { renderDevices };
export { renderInputRates };
export { selectDevice };
export { renderDevicePresentation };
export { loadDeviceData };
export { loadOptions };
export { commitPlaybackGain };
export { pollStatus };
export { renderSession };
export { drawWaveform };
export { updateModeAvailability };

export { updateGripControls };
export { updateResistanceControls };
export { updateAudioResponseControls };

export { selectedDevice, editableDevice, markDirty, renderSaveState, syncGroupChannelField };

export { renderChannelOverrides };
