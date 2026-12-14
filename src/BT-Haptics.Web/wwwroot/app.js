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
  serviceDisconnected: false,
  activeDevice: null,
  inputRates: [],
  drivers: null,
  defaultPlayback: undefined,
  audioProcessId: "",
  suggestGame: false,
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
let formatScan;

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
  if (!state.demo) return selectedDevice();
  return $("audioResponse").value === "adaptive"
    ? { ...demoDevice, nativeRhythm:true, linear:false, linearEffects:false } : demoDevice;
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
    statusTimer = setInterval(() => { if (!document.hidden) pollStatus(); }, 100);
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
    option.hidden = index < 2 ? !device?.shoulders : index > 3 && !device?.direct;
    option.disabled = option.hidden;
  }
  if ($("channelSelect").selectedOptions[0]?.disabled) {
    $("channelSelect").value = "2";
    loadChannel();
  }
  for (const id of ["dialogueStrength", "bgmSuppression", "dialogueLowLatency"]) $(id).disabled = response !== "continuous";
  $("audioResponseHint").textContent = response === "adaptive" ? "在首页选择游戏进程。肩键响应短击，握把表现低频余震，扳机跟随冲击短促反弹。可分别调节强度、灵敏度与门限。按住才输出需要唯一匹配的 XInput 手柄。"
    : response === "rhythm"
    ? "节奏模式检测各频段的新能量，短促输出后快速释放。反冲频率是单次脉冲内部的振动频率，不是音乐 BPM；此模式不叠加对白或背景音乐抑制。"
    : "连续音量模式会跟随持续声持续震动。三个输出部位的频段由各通道曲线决定，并非自动固定为高、中、低三分频。";
}

function applyProfileToForm() {
  const profile = state.profile;
  if (!profile) return;
  $("audioResponse").value = profile.audioResponse || "continuous";
  $("adaptiveGripCurve").value = profile.adaptiveGripCurve || "linear";
  $("adaptiveShoulderEcho").checked = !!profile.adaptiveShoulderEcho;
  $("adaptiveResistance").checked = !!profile.adaptiveResistance;
  $("quickMix").value = gameMixes.some(game => game.id === profile.gamePreset) ? profile.gamePreset : "";
  $("gripEnabled").checked = !!profile.grip;
  $("gripSource").value = profile.audioGrip ? "audio" : "native";
  setRange("gripGain", profile.gripGain, "gripGainValue");
  setRange("gripSensitivity", profile.gripSensitivity ?? profile.sensitivity, "gripSensitivityValue");
  setRange("gripThreshold", profile.gripThreshold, "gripThresholdValue");
  updateGripControls();

  $("triggerEnabled").checked = profile.audioResponse === "adaptive" ? !!profile.adaptiveTriggers : !!profile.trigger;
  $("triggerPress").checked = !!profile.triggerPress;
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
  profile.adaptiveGripCurve = $("adaptiveGripCurve").value;
  profile.adaptiveShoulderEcho = $("adaptiveShoulderEcho").checked;
  profile.adaptiveResistance = $("adaptiveResistance").checked;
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
  profile.triggerPress = !$("triggerPressRow").hidden && $("triggerPress").checked;
  if (device?.direct) {
    if (profile.audioResponse === "adaptive") profile.adaptiveTriggers = $("triggerEnabled").checked;
    else profile.trigger = $("triggerEnabled").checked;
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
  $("dsMotion").checked = profile.motionEnabled !== false;
  for (let index = 0; index < 4; index++) {
    setRange(`dsGain${index}`, profile.gains[index], `dsGain${index}Value`);
    $(`dsEnabled${index}`).checked = !!profile.enabled[index];
    $(`dsGain${index}`).disabled = !profile.enabled[index];
  }
}

function readDualSenseFromForm() {
  return {
    gains: [0, 1, 2, 3].map((index) => Number($(`dsGain${index}`).value)),
    enabled: [0, 1, 2, 3].map((index) => $(`dsEnabled${index}`).checked),
    motionEnabled: $("dsMotion").checked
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
    if (saved.data.gamePreset !== state.profile?.gamePreset || saved.data.audioResponse !== state.profile?.audioResponse) {
      state.audioProcessId = "";
      state.suggestGame = saved.data.audioResponse === "adaptive" && !!saved.data.gamePreset;
    }
    state.profile = saved.data;
    applyProfileToForm();
    if (usesGameAudio() && !state.busy) refreshAudioProcesses();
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
  const selection = state.loadRevision, edit = state.editRevision;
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
      if (device.id !== state.selectedId || selection !== state.loadRevision || edit !== state.editRevision) return;
      // The service rescans and checks the exact device ID under the start lock.
      const tag = state.profileTags[mode];
      await request("/api/session/start", {
        method: "POST",
        headers: tag ? { "If-Match": tag } : {},
        body: JSON.stringify({ pid: device.pid, mode, deviceId: device.id, ...(audioProcessId && { audioProcessId }) })
      });
    }
    await pollStatus();
  } catch (error) {
    if (error.status === 412 && selection === state.loadRevision && edit === state.editRevision && !activeSession()) {
      const path = `/api/devices/${device.pid}/${mode === "audio" ? "profile" : "dualsense"}`;
      try {
        const latest = await request(path, {}, true);
        if (selection === state.loadRevision && edit === state.editRevision && !activeSession()) {
          applySavedProfile(mode, latest);
          if (usesGameAudio()) refreshAudioProcesses();
          renderSaveState();
          toast("其他窗口已更新配置，已载入最新参数。请核对后再启动。", true);
          return;
        }
      } catch (refreshError) {
        toast(refreshError.message, true);
        return;
      }
    }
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

function resetFormatScan() {
  formatScan?.abort();
  formatScan = null;
  $("dsFormats").replaceChildren();
  $("dsFormatSummary").textContent = "只读取 Windows 播放设备的声道数和采样率，不录音、不切换设备。";
}

async function checkRenderFormats() {
  if (state.serviceDisconnected || formatScan) return;
  const scan = formatScan = new AbortController();
  $("dsCheckFormats").disabled = true;
  const summary = $("dsFormatSummary");
  summary.textContent = "正在检查 Windows 播放设备…";
  $("dsFormats").replaceChildren();
  try {
    const formats = await request("/api/audio/render-formats", {signal:scan.signal, cache:"no-store"});
    if (scan.signal.aborted) return;
    for (const format of formats) {
      const row = document.createElement("li");
      const info = format.channels && format.rateHz ? format.channels + " 声道 · " + format.rateHz / 1000 + " kHz" : "格式未知";
      row.textContent = format.name + " · " + info;
      $("dsFormats").append(row);
    }
    summary.textContent = formats.some(item => item.channels === 4)
      ? "发现四声道播放设备。仅凭声道数无法确认 DualSense 身份或游戏触觉信号。"
      : "未发现四声道播放设备。请在启动 DS 兼容后复查，普通游戏音频触觉仍可单独使用。";
  } catch (error) {
    if (!scan.signal.aborted) summary.textContent = "检查失败 · " + error.message;
  } finally {
    if (formatScan === scan) {
      formatScan = null;
      $("dsCheckFormats").disabled = state.serviceDisconnected;
    }
  }
}

function bridgeReady(session) {
  return !state.serviceDisconnected && session?.state === "running" && session.running &&
    session.dualSenseStage === "bridge-ready";
}

function renderDsChecks(session, drivers) {
  $("dsCheckFormats").disabled = state.serviceDisconnected || !!formatScan;
  if (state.serviceDisconnected) {
    for (const id of ["dsDriverCheck","dsBridgeCheck","dsInputCheck","dsFeedbackCheck","dsLiveState"])
      $(id).textContent = "服务连接中断";
    $("dsLiveRate").textContent = "— Hz";
    return;
  }
  $("dsDriverCheck").textContent = !drivers ? "等待检查"
    : !drivers.hidHideInstalled ? "缺少 HidHide"
    : drivers.usbControllerCount > 1 ? "USB/IP 控制器冲突"
    : !drivers.usbReady ? (drivers.usbMessage || "USB/IP 未就绪") : "HidHide 与 USB/IP 已就绪";
  const stages = {starting:"正在启动", isolating:"正在隔离实体手柄", "bridge-ready":"桥接报告已就绪",
    "stop-requested":"已请求停止，等待桥接确认", restoring:"正在恢复实体手柄", "bridge-stopped":"已退出，请确认实体手柄恢复",
    "restore-unconfirmed":"恢复未确认", "start-failed":"启动失败"};
  $("dsBridgeCheck").textContent = stages[session?.dualSenseStage] || "未启动";
  const hz = session?.virtualReportRateHz;
  $("dsInputCheck").textContent = bridgeReady(session) && Number.isFinite(hz) && hz > 0
    ? `桥接写入 ${hz.toFixed(1)} Hz，未验证游戏是否收到` : "尚无可确认的报告";
  $("dsFeedbackCheck").textContent = session?.dualSenseAudioWarning ? "桥接报告音频异常，请检查输出设备" : "未验证";
}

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

function savedMixLocked() {
  return !!(state.presetsBusy || state.busy || state.saving || state.motorTesting || state.resetting ||
    (activeSession() && (state.mode !== "audio" || state.profile?.audioResponse === "adaptive" ||
      state.session.engine === "Rust · 自适应游戏触觉")));
}

function renderPresets() {
  updateGameAvailability();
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
    apply.dataset.applyMix = "";
    apply.disabled = savedMixLocked();
    apply.addEventListener("click", () => {
      if (savedMixLocked() || !state.presets.includes(preset)) return;
      const response = preset.settings.audioResponse || "continuous";
      if (response !== "continuous" && !device.nativeRhythm)
        return toast("此预设需要支持六通道直驱的手柄，当前配置已保留。", true);
      if (activeSession() && (state.mode !== "audio" || response !== state.profile.audioResponse))
        return toast("请先停止当前会话，再应用此音频预设。", true);
      if (state.mode !== "audio") setMode("audio");
      if (state.mode !== "audio" || state.saving || state.busy) return;
      state.profile = cloneProfile(preset.settings);
      state.audioProcessId = "";
      state.suggestGame = !!state.profile.gamePreset;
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
  bindGameLibrary();
  bindSixChannelPreview();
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
    const current = state.profile;
    if (current.audioResponse === "adaptive") current.adaptiveTriggers = $("triggerEnabled").checked;
    else current.trigger = $("triggerEnabled").checked;
    current.audioResponse = $("audioResponse").value;
    if (current.audioResponse !== "adaptive") {
      current.gamePreset = null;
      state.audioProcessId = "";
      state.suggestGame = false;
    }
    $("triggerEnabled").checked = current.audioResponse === "adaptive" ? !!current.adaptiveTriggers : !!current.trigger;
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
    updateModeAvailability();
    markDirty();
    renderSession(state.session);
    refreshSetupAudio();
  });
  $("applyMusicRhythm").addEventListener("click", () => {
    if (activeSession() || state.loading || !state.profile) return;
    state.profile = buildMusicRhythmProfile(readProfileFromForm(), editableDevice());
    state.audioProcessId = "";
    state.suggestGame = false;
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

  $("dsMotion").addEventListener("change", () => markDirty("dualsense"));
  $("dsCheckFormats").addEventListener("click", checkRenderFormats);

  for (const id of ["gripEnabled", "gripSource", "triggerEnabled", "triggerPress", "shoulderEnabled", "shoulderPress", "bgmSuppression", "dialogueLowLatency","adaptiveGripCurve","adaptiveShoulderEcho","adaptiveResistance"]) {
    $(id).addEventListener("change", () => {
      if (id === "gripEnabled" || id === "gripSource") updateGripControls();
      if (id === "triggerEnabled" || id === "adaptiveResistance") updateResistanceControls();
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
    if ($("offlinePreview").open) return;
    if (!activeSession() && !state.busy && !state.loading && !state.saving && !state.dirty.size) refreshDevices();
  };
  window.addEventListener("focus", refreshIdleDevices);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) pollStatus(); });
  window.addEventListener("focus", refreshSetupAudio);
  window.addEventListener("gamepadconnected", refreshIdleDevices);
  window.addEventListener("gamepaddisconnected", refreshIdleDevices);
}

bindEvents();
init();

