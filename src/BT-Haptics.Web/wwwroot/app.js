const $ = (id) => document.getElementById(id);
const defaultBands = [65, 90, 55, 10, 0, 0, 0];
const state = {
  devices: [],
  selectedId: "",
  demo: false,
  loading: false,
  saving: false,
  resetting: false,
  loadRevision: 0,
  editRevision: 0,
  profile: null,
  profileTags: {},
  presets: [],
  presetTag: null,
  presetsBusy: false,
  gainSaving: false,
  gainEditRevision: null,
  dualSense: null,
  options: null,
  session: null,
  activeDevice: null,
  inputRates: [],
  drivers: null,
  defaultPlayback: undefined,
  audioProcessId: "",
  audioProcessesLoading: false,
  audioProcessHint: "播放游戏声音后刷新并选择进程。",
  mode: "audio",
  dirty: new Set(),
  channelIndex: 0,
  busy: false,
  motorTesting: false
};

const demoDevice = {
  linear: true, linearEffects: true, direct: true, shoulders: true, forceTriggers: true, details: "演示"
};
const demoProfile = {
  shoulder: true, shoulderGain: 65, grip: true, audioGrip: true, gripGain: 50, trigger: true,
  base: 9, kick: 30, start: 12, frequency: 20, sensitivity: 100, shoulderThreshold: 2,
  gripThreshold: 5, triggerThreshold: 20
};

let toastTimer;
let statusTimer;
let statusRequest = 0;
let statusApplied = 0;
let statusPolling = false;
let playbackPolling = false;

const routes = {
  workspace: { page: "workspace", focus: "deviceTitle" },
  tuning: { page: "workspace", focus: "tuning" },
  presets: { page: "presets", focus: "presetsTitle" },
  "gamepad-test": { page: "gamepad-test", focus: "gamepadTestTitle" },
  drivers: { page: "drivers", focus: "driversTitle" }
};

function renderRoute(moveFocus = false) {
  const hash = window.location.hash.slice(1);
  const route = Object.hasOwn(routes, hash) ? routes[hash] : routes.workspace;
  for (const page of document.querySelectorAll("[data-page]")) page.hidden = page.id !== route.page;
  for (const link of document.querySelectorAll("[data-nav]")) {
    if (link.dataset.route === route.page) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  document.dispatchEvent(new CustomEvent("bth:route", { detail: route.page }));
  if (route.page === "workspace") refreshSetupAudio();
  if (!moveFocus && !hash) return;
  const target = $(route.focus);
  if (moveFocus) target.focus({ preventScroll: true });
  requestAnimationFrame(() => {
    if (window.location.hash.slice(1) !== hash) return;
    if (route.focus === "tuning") target.scrollIntoView({ block: "start", behavior: "instant" });
    else window.scrollTo({ top: 0, behavior: "instant" });
  });
}

function navigateTo(route) {
  const hash = `#${route}`;
  if (window.location.hash !== hash) window.history.pushState(null, "", hash);
  renderRoute(true);
}

async function request(path, options = {}, includeETag = false) {
  const method = options.method || "GET";
  const headers = new Headers(options.headers || {});
  if (method !== "GET") headers.set("X-BT-Haptics-Request", "1");
  if (options.body !== undefined && !headers.has("Content-Type")) headers.set("Content-Type", "application/json");
  const response = await fetch(path, { ...options, headers });
  let data = null;
  const contentType = response.headers.get("content-type") || "";
  if (contentType.includes("application/json")) data = await response.json();
  if (!response.ok) throw Object.assign(new Error(data?.error || `请求失败（${response.status}）`), { status: response.status });
  return includeETag ? { data, tag: response.headers.get("etag") } : data;
}

function toast(message, error = false) {
  const element = $("toast");
  element.textContent = message;
  element.classList.toggle("error", error);
  element.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => element.classList.remove("show"), 3200);
}

function selectedDevice() {
  return state.devices.find(device => device.id === state.selectedId) || null;
}

function editableDevice() {
  return state.demo ? demoDevice : selectedDevice();
}

function activeSession() {
  return state.session && !["stopped", "error"].includes(state.session.state);
}

function markDirty(mode = "audio") {
  if (!state.profile || state.loading || state.demo) return;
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
  for (const id of ["addPreset", "importPresets", "exportPresets"]) {
    $(id).disabled = state.demo || !state.profile || state.loading || state.saving || state.presetsBusy;
  }
  renderChannelOverrides();
}

function renderChannelOverrides() {
  const names = ["左肩键", "右肩键", "左握把", "右握把", "左扳机", "右扳机"];
  const overrides = names.filter((_,i) => state.profile?.channels?.[i]);
  const note = $("channelOverrideNotice");
  note.hidden = !overrides.length;
  note.textContent = `独立通道已启用：${overrides.join("、")}。肩键／握把的整组调节会同步到左右独立通道；频段曲线保留。扳机独立强度请在左右扳机卡片调节。`;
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

async function init() {
  try {
    await refreshDevices();
    statusTimer = setInterval(pollStatus, 100);
    await loadOptions();
  } catch (error) {
    toast(error.message, true);
    $("serviceState").textContent = "连接失败";
    $("topbarServiceState").textContent = "连接失败";
    $("serviceDot").className = "status-dot error";
    $("serviceCardDot").className = "status-dot error";
  }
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
    state.devices = await request("/api/devices");
    if (previous && selectedDevice() && state.profile) {
      renderDevicePresentation(selectedDevice());
      renderDevices();
      renderSession(state.session);
      return;
    }
    if (state.demo && !state.devices.length) {
      renderDevices();
      if (event) toast("暂未检测到兼容手柄，可以继续离线试调。");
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
    state.audioProcessId = keepSelection ? previous : "";
    select.replaceChildren(new Option(sources.length ? "请选择游戏进程" : "没有可选的音频进程", ""));
    for (const process of sources) select.add(new Option(`${process.name} · PID ${process.pid}`, process.id));
    select.value = state.audioProcessId;
    state.audioProcessHint = sources.length ? "播放游戏声音后可在列表中找到它。" : "请先让游戏播放声音，再刷新进程。";
    if (previous && !keepSelection) state.audioProcessHint = "之前选择的进程已离开列表，请重新选择。";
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
  $("setupPlaybackHint").textContent = adaptive && running ? "会话游戏进程" : current ? "会话正在使用的播放设备" : "Windows 默认播放设备";
}

function renderDevices() {
  const list = $("deviceList");
  const select = $("setupDevice");
  list.replaceChildren();
  select.replaceChildren();
  $("deviceCount").textContent = `${state.devices.length} 台`;
  if (!state.devices.length) {
    select.add(new Option("未检测到兼容手柄", ""));
    select.disabled = true;
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = "未检测到兼容手柄。";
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
  $("deviceDetails").textContent = device ? device.status : "接上手柄或接收器后，点击刷新检测。";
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
    if (usesGameAudio()) refreshAudioProcesses();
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
  state.options = await request("/api/options");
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
    const status = await request("/api/status");
    if (revision < statusApplied) return;
    statusApplied = revision;
    const wasActive = activeSession();
    state.session = status.session;
    if (wasActive && !activeSession()) refreshSetupAudio();
    state.activeDevice = status.activeDevice ?? null;
    state.inputRates = status.inputRates ?? [];
    renderInputRates();
    state.drivers = status.drivers;
    document.dispatchEvent(new CustomEvent("bth:session", { detail: status.session }));
    $("versionChip").textContent = status.version;
    $("serviceAddress").textContent = `127.0.0.1:${status.port}`;
    $("serviceState").textContent = "服务运行中";
    $("topbarServiceState").textContent = "服务运行中";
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
    $("serviceState").textContent = "连接中断";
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
  const reporting = session.running && Number.isFinite(hz);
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
  label.textContent = labels[session.state] || session.state;
  chip.className = `state-chip ${session.state}`;
  dot.className = `status-dot ${session.state === "running" ? "on" : session.state === "error" ? "error" : session.state === "stopped" ? "" : "warn"}`;
  $("liveTitle").textContent = virtual ? "DualSense 兼容状态" : "实时触觉状态";
  $("liveAudioGrid").hidden = virtual;
  $("liveAudioFooter").hidden = virtual;
  $("liveDualSense").hidden = !virtual;
  $("dsLiveState").textContent = session.running && virtual ? "已连接" : labels[session.state] || session.state;
  $("dsLiveRate").textContent = virtual && reporting ? `${hz.toFixed(1)} Hz` : "— Hz";
  $("liveMessage").textContent = session.message || (virtual
    ? session.running ? "虚拟 DualSense 已就绪，游戏输入与反馈由桥接传递。" : "启动兼容后可检查虚拟手柄连接和报告刷新率。"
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
  $("livePanel").hidden = state.demo && !running;
  const target = selectedDevice();
  const quickMotor = !!target?.nativeRhythm && target.input && !running;
  $("setupDevice").disabled = !state.devices.length || running || state.loading || stopUnavailable || state.saving || state.presetsBusy;
  $("setupMotorTest").hidden = !!target && !quickMotor;
  $("setupMotorTest").disabled = !quickMotor || stopUnavailable || state.loading;
  $("setupMotorTest").querySelector("span").textContent = state.motorTesting ? "测试中…" : "测试震动";
  $("setupGamepadTest").hidden = !target || quickMotor;
  const stop = $("topbarStop");
  stop.hidden = !running;
  stop.disabled = stopUnavailable;
  $("topbarStopLabel").textContent = virtual ? "停止 DS 兼容" : "停止音频震动";
  button.disabled = running ? stopUnavailable : state.busy || state.motorTesting || !selectedDevice() || !state.profile || state.loading || state.saving
    || (usesGameAudio() && (!state.audioProcessId || state.audioProcessesLoading));
  button.classList.toggle("stop", running);
  button.querySelector("use").setAttribute("href", running ? "#i-stop" : "#i-play");
  button.querySelector("span").textContent = running
    ? session.state === "restoring" ? "正在恢复实体手柄…" : session.state === "stopping" ? "正在停止…" : virtual ? "停止 DualSense 兼容" : "停止音频震动"
    : state.mode === "dualsense" ? "启动 DualSense 兼容" : "启动音频震动";
  const device = editableDevice();
  document.querySelectorAll(".segmented button[data-mode]").forEach((item) => {
    const unsupported = item.dataset.mode === "dualsense" && !device?.forceTriggers;
    item.disabled = unsupported || running || ["starting", "stopping"].includes(session.state);
  });
  $("audioResponse").disabled = running || state.loading;
  $("resetProfile").disabled = running || state.loading || state.saving || state.resetting || state.motorTesting || !state.profile;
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
  dualSenseButton.disabled = !device?.forceTriggers;
  dualSenseButton.title = device?.forceTriggers ? "" : "当前设备不支持 DualSense 兼容";
  if (state.mode === "dualsense" && !device?.forceTriggers && !(activeSession() && state.session.engine === "DualSense 桥接")) state.mode = "audio";
  document.querySelectorAll(".segmented button[data-mode]").forEach((button) => {
    button.setAttribute("aria-pressed", button.dataset.mode === state.mode ? "true" : "false");
  });
  $("audioPanels").hidden = state.mode !== "audio";
  $("dualsensePanel").hidden = state.mode !== "dualsense";
  $("shoulderPanel").hidden = !device?.shoulders;
  $("triggerPanel").hidden = !device?.direct;
  $("triggerPanel").querySelectorAll(".trigger-common [data-force]").forEach(input => input.hidden = !!device?.linear);
  $("triggerPressRow").hidden = !device?.linear;
  $("channelPanel").hidden = !state.profile;
  $("audioPanels").inert = state.loading || !state.profile;
  $("dualsensePanel").inert = state.loading || !state.profile;
  for (let index = 0; index < 2; index++) $(`dsMotor${index}`).hidden = !device?.shoulders;
  renderTriggerTuning();
  $("dualSenseState").textContent = state.drivers?.hidHideInstalled && state.drivers?.usbReady
    ? "驱动已就绪"
    : "需要 HidHide + USB/IP";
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

function updateAudioResponseControls() {
  const response = $("audioResponse").value;
  const device = editableDevice();
  $("audioPanels").classList.toggle("adaptive-mode", response === "adaptive");
  for (const option of $("channelSelect").options) {
    const index = Number(option.value);
    option.hidden = index < 2 ? !device?.shoulders : index > 3 && (response === "adaptive" || !device?.direct);
    option.disabled = option.hidden;
  }
  if ($("channelSelect").selectedOptions[0]?.disabled) {
    $("channelSelect").value = "2";
    loadChannel();
  }
  for (const id of ["dialogueStrength", "bgmSuppression", "dialogueLowLatency"]) $(id).disabled = response !== "continuous";
  $("audioResponseHint").textContent = response === "adaptive" ? "在首页音源选择游戏进程。自动门限跟随背景，肩键表达短击，握把补上重冲击的余震。此模式用前四通道的开关与增益。"
    : response === "rhythm"
    ? "节奏模式检测各频段的新能量，短促输出后快速释放。反冲频率是单次脉冲内部的振动频率，不是音乐 BPM；此模式不叠加对白或背景音乐抑制。"
    : "连续音量模式会跟随持续声持续震动。三个输出部位的频段由各通道曲线决定，并非自动固定为高、中、低三分频。";
}

function applyProfileToForm() {
  const profile = state.profile;
  if (!profile) return;
  $("audioResponse").value = profile.audioResponse || "continuous";
  $("gripEnabled").checked = !!profile.grip;
  $("gripSource").value = profile.audioGrip ? "audio" : "native";
  setRange("gripGain", profile.gripGain, "gripGainValue");
  setRange("gripSensitivity", profile.gripSensitivity ?? profile.sensitivity, "gripSensitivityValue");
  setRange("gripThreshold", profile.gripThreshold, "gripThresholdValue");
  updateGripControls();

  $("triggerEnabled").checked = !!profile.trigger;
  $("triggerPress").checked = !!profile.triggerPress && !!editableDevice()?.linear;
  setSharedTriggerFields(profile, editableDevice());

  $("shoulderEnabled").checked = !!profile.shoulder;
  $("shoulderPress").checked = !!profile.shoulderPress;
  setRange("shoulderGain", profile.shoulderGain, "shoulderGainValue");
  setRange("shoulderSensitivity", profile.shoulderSensitivity ?? profile.sensitivity, "shoulderSensitivityValue");
  setRange("shoulderThreshold", profile.shoulderThreshold, "shoulderThresholdValue");

  setRange("dialogueStrength", profile.dialogueStrength ?? (profile.dialogue ? 60 : 0), "dialogueStrengthValue");
  $("bgmSuppression").checked = profile.bgm ?? (profile.gripBgm || profile.shoulderBgm) ?? false;
  $("dialogueLowLatency").checked = !!profile.lowLatencyDialogue;
  updateModeAvailability();
  loadChannel();
}

function cloneProfile(profile) {
  return {
    ...profile,
    triggers: profile.triggers ? {
      left: profile.triggers.left ? { ...profile.triggers.left } : null,
      right: profile.triggers.right ? { ...profile.triggers.right } : null
    } : null,
    channels: profile.channels
      ? profile.channels.map((channel) => channel ? {
        ...channel,
        curve: channel.curve ? [...channel.curve] : null,
        points: channel.points ? channel.points.map((point) => [...point]) : null
      } : null)
      : null
  };
}

function commonChannel(profile, index) {
  if (index < 2) {
    return {
      gain: profile.shoulderGain,
      sensitivity: profile.shoulderSensitivity ?? profile.sensitivity,
      threshold: profile.shoulderThreshold,
      curve: null,
      base: profile.base,
      kick: profile.kick,
      start: profile.start,
      frequency: profile.frequency,
      points: null,
      travel: 9
    };
  }
  if (index < 4) {
    return {
      gain: profile.gripGain,
      sensitivity: profile.gripSensitivity ?? profile.sensitivity,
      threshold: profile.gripThreshold,
      curve: null,
      base: profile.base,
      kick: profile.kick,
      start: profile.start,
      frequency: profile.frequency,
      points: null,
      travel: 9
    };
  }
  return {
    gain: profile.kick,
    sensitivity: profile.triggerSensitivity ?? profile.sensitivity,
    threshold: profile.triggerThreshold,
    curve: null,
    base: profile.base,
    kick: profile.kick,
    start: profile.start,
    frequency: profile.frequency,
    points: null,
    travel: 9
  };
}

function readProfileFromForm() {
  const profile = cloneProfile(state.profile);
  profile.audioResponse = $("audioResponse").value;
  profile.shoulder = $("shoulderEnabled").checked;
  profile.shoulderGain = Number($("shoulderGain").value);
  profile.shoulderPress = $("shoulderPress").checked;
  profile.shoulderSensitivity = Number($("shoulderSensitivity").value);
  profile.shoulderThreshold = Number($("shoulderThreshold").value);
  profile.grip = $("gripEnabled").checked;
  profile.audioGrip = $("gripSource").value === "audio";
  profile.gripGain = Number($("gripGain").value);
  profile.gripSensitivity = Number($("gripSensitivity").value);
  profile.gripThreshold = Number($("gripThreshold").value);
  const device = editableDevice();
  profile.triggerPress = !!device?.linear && $("triggerPress").checked;
  if (device?.direct) {
    profile.trigger = $("triggerEnabled").checked;
    profile.kick = Number($("triggerKick").value);
    profile.triggerSensitivity = Number($("triggerSensitivity").value);
    profile.triggerThreshold = Number($("triggerThreshold").value);
    if (!device.linear) {
      profile.base = Number($("triggerBase").value);
      profile.start = Number($("triggerStart").value);
      profile.frequency = Number($("triggerFrequency").value);
    }
  }
  profile.dialogueStrength = Number($("dialogueStrength").value);
  profile.dialogue = profile.dialogueStrength > 0;
  profile.bgm = $("bgmSuppression").checked;
  profile.gripBgm = false;
  profile.shoulderBgm = false;
  profile.lowLatencyDialogue = $("dialogueLowLatency").checked;
  profile.sensitivity = 100;
  return profile;
}

function loadChannel() {
  if (!state.profile) return;
  const index = Number($("channelSelect").value);
  state.channelIndex = index;
  const override = state.profile.channels?.[index] || null;
  const channel = override || commonChannel(readProfileFromForm(), index);
  $("channelOverride").checked = !!override;
  $("channelGain").closest(".range-field").hidden = index >= 4;
  for (const input of [$("channelGain"), $("channelSensitivity"), $("channelThreshold"), ...document.querySelectorAll("#bandGrid input")]) {
    input.disabled = !override;
  }
  setRange("channelGain", channel.gain, "channelGainValue");
  setRange("channelSensitivity", channel.sensitivity, "channelSensitivityValue");
  setRange("channelThreshold", channel.threshold, "channelThresholdValue");
  const bands = channel.curve || defaultBands;
  document.querySelectorAll("#bandGrid input").forEach((input, band) => {
    input.value = bands[band];
    input.parentElement.querySelector("output").textContent = `${bands[band]}%`;
  });
}

function updateChannelFromForm(editCurve = false) {
  if (!state.profile) return;
  const channels = state.profile.channels ? [...state.profile.channels] : new Array(6).fill(null);
  const index = state.channelIndex;
  if (!$("channelOverride").checked) {
    channels[index] = null;
  } else {
    const existing = channels[index] || commonChannel(readProfileFromForm(), index);
    const curve = [...document.querySelectorAll("#bandGrid input")].map((input) => Number(input.value));
    channels[index] = {
      ...existing,
      gain: Number($("channelGain").value),
      sensitivity: Number($("channelSensitivity").value),
      threshold: Number($("channelThreshold").value),
      curve: editCurve ? curve : existing.curve,
      points: editCurve ? null : existing.points
    };
  }
  state.profile.channels = channels;
  markDirty();
}

function applyDualSenseToForm() {
  const profile = state.dualSense;
  if (!profile) return;
  for (let index = 0; index < 4; index++) {
    setRange(`dsGain${index}`, profile.gains[index], `dsGain${index}Value`);
    $(`dsEnabled${index}`).checked = !!profile.enabled[index];
    $(`dsGain${index}`).disabled = !profile.enabled[index];
  }
}

function readDualSenseFromForm() {
  return {
    gains: [0, 1, 2, 3].map((index) => Number($(`dsGain${index}`).value)),
    enabled: [0, 1, 2, 3].map((index) => $(`dsEnabled${index}`).checked)
  };
}

async function resetProfile() {
  if ($("resetProfile").disabled) return;
  const selection = state.loadRevision, edit = state.editRevision, mode = state.mode;
  state.resetting = true; renderSaveState();
  try {
    const defaults = state.demo ? {profile:cloneProfile(demoProfile),dualSense:{gains:[65,65,65,65],enabled:[true,true,true,true]}}
      : await request(`/api/devices/${selectedDevice().pid}/defaults`);
    if (selection !== state.loadRevision || edit !== state.editRevision || mode !== state.mode || activeSession()) return;
    if (mode === "audio") { state.profile = defaults.profile; applyProfileToForm(); }
    else { state.dualSense = defaults.dualSense; applyDualSenseToForm(); }
    markDirty(mode);
    toast(state.demo ? "演示参数已恢复默认。" : "当前模式已恢复默认，点击保存配置后生效。");
  } catch(error) { toast(error.message,true); }
  finally { state.resetting = false; renderSaveState(); }
}

async function saveProfile() {
  const device = selectedDevice();
  if (!state.profile || !device || state.loading || state.saving) return false;
  const mode = state.mode;
  const edit = state.editRevision;
  const selection = state.loadRevision;
  const path = `/api/devices/${device.pid}/${mode === "audio" ? "profile" : "dualsense"}`;
  const tag = state.profileTags[mode];
  const payload = mode === "audio" ? readProfileFromForm() : readDualSenseFromForm();
  state.saving = true;
  renderSaveState();
  renderSession(state.session);
  try {
    const saved = await request(path, {
      method: "PUT",
      headers: tag ? { "If-Match": tag } : {},
      body: JSON.stringify(payload)
    }, true);
    if (selection !== state.loadRevision) return false;
    state.profileTags[mode] = saved.tag;
    if (edit !== state.editRevision) return false;
    applySavedProfile(mode, saved);
    toast("配置已保存。");
    return true;
  } catch (error) {
    if ([412, 428].includes(error.status) && selection === state.loadRevision && edit === state.editRevision &&
        confirm(`${error.message}\n载入最新配置会放弃此页尚未保存的修改。现在载入？`)) {
      try {
        const latest = await request(path, {}, true);
        if (selection === state.loadRevision && edit === state.editRevision) {
          applySavedProfile(mode, latest);
          toast("已载入最新配置。");
        }
      } catch (refreshError) {
        toast(refreshError.message, true);
      }
    } else toast(error.message, true);
    return false;
  } finally {
    state.saving = false;
    renderSaveState();
    renderSession(state.session);
  }
}

function applySavedProfile(mode, saved) {
  if (mode === "audio") {
    state.profile = saved.data;
    applyProfileToForm();
  } else {
    state.dualSense = saved.data;
    applyDualSenseToForm();
  }
  state.profileTags[mode] = saved.tag;
  state.dirty.delete(mode);
}

function setMode(mode) {
  if (activeSession() || state.busy || state.motorTesting || state.saving) return;
  state.mode = mode;
  updateModeAvailability();
  renderSaveState();
  renderSession(state.session);
  refreshSetupAudio();
}

async function toggleSession() {
  const device = selectedDevice();
  const mode = state.mode;
  const audioProcessId = usesGameAudio() ? state.audioProcessId : "";
  if (state.busy || state.motorTesting || (!activeSession() && (!device || !state.profile || state.loading || state.saving
      || (usesGameAudio() && (!audioProcessId || state.audioProcessesLoading))))) return;
  state.busy = true;
  $("setupFeedback").hidden = true;
  renderSession(state.session);
  try {
    if (activeSession()) {
      await request("/api/session/stop", {
        method: "POST", body: JSON.stringify({ sessionId: state.session.sessionId })
      });
    } else {
      if (state.dirty.has(mode) && !await saveProfile()) return;
      if (device.id !== state.selectedId) return;
      const connected = await request("/api/devices");
      if (!connected.some(item => item.id === device.id)) {
        await refreshDevices();
        toast("手柄连接方式已改变，设备列表已更新，请确认所选设备后再启动。", true);
        return;
      }
      await request("/api/session/start", {
        method: "POST",
        body: JSON.stringify({ pid: device.pid, mode, deviceId: device.id, ...(audioProcessId && { audioProcessId }) })
      });
    }
    await pollStatus();
  } catch (error) {
    if (!activeSession() && [404, 409].includes(error.status)) await refreshDevices();
    toast(error.message, true);
  } finally {
    state.busy = false;
    renderSession(state.session);
  }
}

async function runMotorTest(device, channel) {
  if (state.busy || state.motorTesting || activeSession() || state.selectedId !== device.id)
    throw new Error("请等待当前设备操作结束再测试震动。");
  state.motorTesting = true;
  document.dispatchEvent(new CustomEvent("bth:motor-test", { detail: true }));
  renderSession(state.session);
  try {
    await request("/api/test/motor", {
      method: "POST", body: JSON.stringify({ pid: device.pid, deviceId: device.id, channel })
    });
  } finally {
    state.motorTesting = false;
    document.dispatchEvent(new CustomEvent("bth:motor-test", { detail: false }));
    renderSession(state.session);
  }
}

async function testSetupMotor() {
  const device = selectedDevice();
  if ($("setupMotorTest").disabled || !device) return;
  const feedback = $("setupFeedback");
  feedback.hidden = false;
  feedback.classList.remove("error");
  feedback.textContent = "正在测试左握把，请感受两次短脉冲。";
  try {
    await runMotorTest(device, 2);
    feedback.textContent = "已发送两次左握把测试脉冲。";
  } catch (error) {
    feedback.classList.add("error");
    feedback.textContent = error.message;
  }
}

function renderDrivers(drivers) {
  if (!drivers) return;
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

function renderPresets() {
  refreshTriggerPresets();
  const list = $("presetList");
  list.replaceChildren();
  const device = selectedDevice();
  $("presetDevice").textContent = device ? device.name : "连接手柄后即可管理该型号的预设。";
  $("presetOffline").hidden = !state.demo;
  if (!device) return;
  if (!state.presets.length) {
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = "尚未保存预设。调整参数后点击“另存为”。";
    list.append(empty);
    return;
  }
  state.presets.forEach((preset) => {
    const row = document.createElement("div");
    row.className = "preset-row";
    const name = document.createElement("span");
    name.className = "preset-name";
    name.textContent = preset.name;
    const apply = document.createElement("button");
    apply.type = "button";
    apply.className = "secondary-button";
    apply.textContent = "应用";
    apply.disabled = state.presetsBusy;
    apply.addEventListener("click", () => {
      if (state.presetsBusy || !state.presets.includes(preset)) return;
      state.profile = cloneProfile(preset.settings);
      applyProfileToForm();
      markDirty();
      navigateTo("tuning");
      toast(`已应用「${preset.name}」，请保存配置。`);
    });
    const rename = document.createElement("button");
    rename.type = "button";
    rename.className = "secondary-button";
    rename.textContent = "重命名";
    rename.disabled = state.presetsBusy;
    rename.addEventListener("click", () => renamePreset(preset));
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "secondary-button danger";
    remove.textContent = "删除";
    remove.disabled = state.presetsBusy;
    remove.addEventListener("click", () => deletePreset(preset));
    row.append(name, apply, rename, remove);
    list.append(row);
  });
}

function presetNameError(name, current = null) {
  if (!name) return "请输入预设名称。";
  if (name.length > 40) return "预设名称不能超过 40 个字符。";
  if (state.presets.some((preset) => preset !== current && preset.name.toLowerCase() === name.toLowerCase()))
    return "这个名称已存在。";
  return null;
}

async function addPreset() {
  if (!selectedDevice() || !state.profile || state.presetsBusy) return;
  const name = prompt("预设名称", "");
  if (name === null) return;
  const trimmed = name.trim();
  const error = presetNameError(trimmed);
  if (error) return toast(error, true);
  await savePresetList([...state.presets, { name: trimmed, settings: readProfileFromForm() }]);
}

async function renamePreset(current) {
  if (state.presetsBusy || !state.presets.includes(current)) return;
  const name = prompt("预设名称", current.name);
  if (name === null) return;
  const trimmed = name.trim();
  const error = presetNameError(trimmed, current);
  if (error) return toast(error, true);
  await savePresetList(state.presets.map((preset) => preset === current ? { ...preset, name: trimmed } : preset));
}

async function deletePreset(preset) {
  if (state.presetsBusy || !state.presets.includes(preset)) return;
  if (!confirm(`删除预设「${preset.name}」？`)) return;
  await savePresetList(state.presets.filter((item) => item !== preset));
}

async function savePresetList(presets) {
  await persistPresets(async (path) => {
    const saved = await request(path, {
      method: "PUT",
      headers: state.presetTag ? { "If-Match": state.presetTag } : {},
      body: JSON.stringify(presets)
    }, true);
    return { presets: saved.data, tag: saved.tag, message: "预设已保存。" };
  });
}

async function importPresets(file) {
  if (!file) return;
  if (file.size > 2 * 1024 * 1024) return toast("预设文件不能超过 2 MB。", true);
  await persistPresets(async (path) => {
    const text = await file.text();
    const { data, tag } = await request(`${path}/import`, { method: "POST", body: text }, true);
    return { presets: data.presets, tag, message: `已导入 ${data.imported} 个预设。` };
  });
}

async function persistPresets(send) {
  const device = selectedDevice();
  if (!device || state.loading || state.presetsBusy) return;
  const selection = state.loadRevision;
  const path = `/api/devices/${device.pid}/presets`;
  state.presetsBusy = true;
  renderPresets();
  renderSaveState();
  try {
    const result = await send(path);
    if (selection === state.loadRevision) {
      state.presets = result.presets;
      state.presetTag = result.tag;
    }
    toast(result.message);
  } catch (error) {
    if ([412, 428].includes(error.status) && selection === state.loadRevision) {
      state.presetTag = null;
      try {
        const latest = await request(path, {}, true);
        if (selection === state.loadRevision) {
          state.presets = latest.data;
          state.presetTag = latest.tag;
        }
        toast("已读取最新预设。本次修改未应用，请核对后重试。", true);
      } catch {
        toast("本次修改未应用，读取最新预设失败。", true);
      }
    } else toast(error.message, true);
  } finally {
    state.presetsBusy = false;
    renderPresets();
    renderSaveState();
  }
}

function bindRange(id, outputId, suffix = "%") {
  $(id).addEventListener("input", () => {
    $(outputId).textContent = `${$(id).value}${suffix}`;
    markDirty(id.startsWith("dsGain") ? "dualsense" : "audio");
  });
}

function bindEvents() {
  bindTriggerTuning();
  $("refreshDevices").addEventListener("click", refreshDevices);
  $("setupRefresh").addEventListener("click", refreshDevices);
  $("setupProcessRefresh").addEventListener("click", refreshAudioProcesses);
  $("setupAudioProcess").addEventListener("change", event => {
    state.audioProcessId = event.target.value;
    renderSession(state.session);
  });
  $("setupDevice").addEventListener("change", async (event) => {
    const select = event.target;
    const device = state.devices.find(item => item.id === select.value);
    select.value = state.selectedId;
    if (device) await selectDevice(device);
  });
  $("setupMotorTest").addEventListener("click", testSetupMotor);
  $("setupGamepadTest").addEventListener("click", () => {
    const mode = activeSession() && state.mode === "dualsense" ? "dualsense" : "native";
    document.querySelector(`[data-test-mode="${mode}"]`).click();
  });
  $("saveProfile").addEventListener("click", saveProfile);
  $("resetProfile").addEventListener("click", resetProfile);
  $("sessionButton").addEventListener("click", toggleSession);
  $("topbarStop").addEventListener("click", toggleSession);
  for (const link of document.querySelectorAll("a[data-route]")) {
    link.addEventListener("click", (event) => {
      if (event.button !== 0 || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      event.preventDefault();
      navigateTo(link.dataset.route);
    });
  }
  window.addEventListener("popstate", () => renderRoute(true));
  window.addEventListener("hashchange", () => renderRoute(true));
  renderRoute();
  document.querySelectorAll(".segmented button[data-mode]").forEach((button) => {
    button.addEventListener("click", () => setMode(button.dataset.mode));
  });
  const gain = $("playbackGain");
  gain.addEventListener("pointerdown", () => {
    state.gainEditRevision = state.session?.playbackRevision ?? null;
  });
  gain.addEventListener("pointercancel", () => { state.gainEditRevision = null; });
  gain.addEventListener("blur", () => { state.gainEditRevision = null; });
  gain.addEventListener("input", () => {
    state.gainEditRevision ??= state.session?.playbackRevision ?? null;
    $("playbackGainValue").textContent = `${gain.value} dB`;
  });
  gain.addEventListener("change", async () => {
    const playbackRevision = state.gainEditRevision;
    state.gainEditRevision = null;
    await commitPlaybackGain(Number(gain.value), playbackRevision);
  });
  $("resetPlaybackGain").addEventListener("click", () => commitPlaybackGain(0, state.session?.playbackRevision));

  for (const [id, output] of [
    ["gripGain", "gripGainValue"], ["gripSensitivity", "gripSensitivityValue"], ["gripThreshold", "gripThresholdValue"],
    ["shoulderGain", "shoulderGainValue"], ["shoulderSensitivity", "shoulderSensitivityValue"], ["shoulderThreshold", "shoulderThresholdValue"],
    ["dialogueStrength", "dialogueStrengthValue"], ["channelGain", "channelGainValue"], ["channelSensitivity", "channelSensitivityValue"],
    ["channelThreshold", "channelThresholdValue"]
  ]) {
    bindRange(id, output);
    $(id).addEventListener("input", () => syncGroupChannelField(id));
  }
  $("audioResponse").addEventListener("change", () => {
    if ($("audioResponse").value !== "continuous") {
      $("dialogueStrength").value = 0; $("dialogueStrengthValue").textContent = "0%";
      $("bgmSuppression").checked = false;
    }
    if ($("audioResponse").value === "adaptive") {
      $("gripEnabled").checked = true;
      $("gripSource").value = "audio";
      $("shoulderEnabled").checked = !!editableDevice()?.shoulders;
      $("shoulderPress").checked = false;
      updateGripControls();
    }
    updateAudioResponseControls();
    markDirty();
    renderSession(state.session);
    refreshSetupAudio();
  });
  $("applyMusicRhythm").addEventListener("click", () => {
    if (activeSession() || state.loading || !state.profile) return;
    state.profile = buildMusicRhythmProfile(readProfileFromForm(), editableDevice());
    applyProfileToForm(); markDirty();
    toast("已套用六通道音乐节奏方案，保存配置后启动；左右参数与频段曲线已一起更新。");
  });
  for (const [input] of Object.values(triggerSharedFields)) {
    $(input).addEventListener("input", () => {
      setSharedTriggerFields(readProfileFromForm(), editableDevice());
      renderTriggerTuning();
      markDirty();
    });
  }
  for (let index = 0; index < 4; index++) {
    bindRange(`dsGain${index}`, `dsGain${index}Value`);
    $(`dsEnabled${index}`).addEventListener("change", () => {
      $(`dsGain${index}`).disabled = !$(`dsEnabled${index}`).checked;
      markDirty("dualsense");
    });
  }

  for (const id of ["gripEnabled", "gripSource", "triggerEnabled", "triggerPress", "shoulderEnabled", "shoulderPress", "bgmSuppression", "dialogueLowLatency"]) {
    $(id).addEventListener("change", () => {
      if (id === "gripEnabled" || id === "gripSource") updateGripControls();
      markDirty();
    });
  }
  $("channelSelect").addEventListener("change", loadChannel);
  $("channelOverride").addEventListener("change", () => {
    if (!state.profile) return;
    const channels = state.profile.channels ? [...state.profile.channels] : new Array(6).fill(null);
    const index = state.channelIndex;
    if (index >= 4) {
      const side = triggerSides[index - 4];
      if (!state.profile.triggers?.[side]) {
        const value = channels[index] ? sideTrigger(state.profile, side, editableDevice(), sharedTrigger())
          : { strength: 0, followShared: true };
        state.profile.triggers = { ...state.profile.triggers, [side]: value };
      }
    }
    channels[index] = $("channelOverride").checked ? commonChannel(readProfileFromForm(), index) : null;
    state.profile.channels = channels;
    markDirty();
    renderTriggerTuning();
    loadChannel();
  });
  for (const id of ["channelGain", "channelSensitivity", "channelThreshold"]) {
    $(id).addEventListener("input", () => updateChannelFromForm());
  }
  document.querySelectorAll("#bandGrid input").forEach((input) => {
    input.addEventListener("input", () => {
      input.parentElement.querySelector("output").textContent = `${input.value}%`;
      updateChannelFromForm(true);
    });
  });

  $("addPreset").addEventListener("click", addPreset);
  $("importPresets").addEventListener("click", () => $("presetFile").click());
  $("presetFile").addEventListener("change", (event) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    importPresets(file);
  });
  $("exportPresets").addEventListener("click", () => {
    const device = selectedDevice();
    if (device) window.location.href = `/api/devices/${device.pid}/presets/export`;
  });

  $("hidHideButton").addEventListener("click", () => manageDriver("hidhide"));
  $("usbButton").addEventListener("click", () => manageDriver("usb"));
  $("usbUpgradeButton").addEventListener("click", () => manageDriver("usb", "upgrade"));
  $("startAtLogin").addEventListener("change", async () => {
    try {
      state.options = await request("/api/options", {
        method: "PUT",
        body: JSON.stringify({ ...state.options, startAtLogin: $("startAtLogin").checked })
      });
      $("startAtLogin").checked = !!state.options.startAtLogin;
      toast("启动设置已保存。");
    } catch (error) {
      $("startAtLogin").checked = !$("startAtLogin").checked;
      toast(error.message, true);
    }
  });

  window.addEventListener("beforeunload", (event) => {
    if (!state.dirty.size) return;
    event.preventDefault();
    event.returnValue = "";
  });
  const refreshIdleDevices = () => {
    if (!activeSession() && !state.busy && !state.loading && !state.saving && !state.dirty.size) refreshDevices();
  };
  window.addEventListener("focus", refreshIdleDevices);
  window.addEventListener("focus", refreshSetupAudio);
  window.addEventListener("gamepadconnected", refreshIdleDevices);
  window.addEventListener("gamepaddisconnected", refreshIdleDevices);
}

bindEvents();
init();

