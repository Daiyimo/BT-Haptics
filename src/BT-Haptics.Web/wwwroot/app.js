const $ = (id) => document.getElementById(id);
const defaultBands = [65, 90, 55, 10, 0, 0, 0];
const state = {
  devices: [],
  selectedId: "",
  demo: false,
  loading: false,
  saving: false,
  loadRevision: 0,
  editRevision: 0,
  profile: null,
  presets: [],
  dualSense: null,
  options: null,
  session: null,
  drivers: null,
  mode: "audio",
  dirty: new Set(),
  channelIndex: 0,
  busy: false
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

const routes = {
  workspace: { page: "workspace", focus: "deviceTitle" },
  tuning: { page: "workspace", focus: "tuning" },
  presets: { page: "presets", focus: "presetsTitle" },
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

async function request(path, options = {}) {
  const method = options.method || "GET";
  const headers = new Headers(options.headers || {});
  if (method !== "GET") headers.set("X-BT-Haptics-Request", "1");
  if (options.body && !headers.has("Content-Type")) headers.set("Content-Type", "application/json");
  const response = await fetch(path, { ...options, headers });
  let data = null;
  const contentType = response.headers.get("content-type") || "";
  if (contentType.includes("application/json")) data = await response.json();
  if (!response.ok) throw new Error(data?.error || `请求失败（${response.status}）`);
  return data;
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
  for (const id of ["addPreset", "importPresets", "exportPresets"]) {
    $(id).disabled = state.demo || !state.profile || state.loading || state.saving;
  }
}

async function init() {
  try {
    await refreshDevices();
    statusTimer = setInterval(pollStatus, 500);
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
  const buttons = [$("refreshDevices"), $("demoRefresh")];
  if (buttons[0].disabled) return;
  for (const button of buttons) button.disabled = true;
  $("demoRefreshLabel").textContent = "正在检测…";
  try {
    await pollStatus();
    const previous = state.selectedId;
    state.devices = await request("/api/devices");
    if (previous && selectedDevice() && state.profile) {
      renderDevices();
      return;
    }
    if (state.demo && !state.devices.length) {
      renderDevices();
      if (event) toast("暂未检测到兼容手柄，可以继续离线试调。");
      return;
    }
    const next = selectedDevice() ?? (activeSession() ? null : state.devices[0]);
    if (state.dirty.size && !next) toast("手柄已断开，未保存的改动不会应用。", true);
    await loadDeviceData(next ?? null);
  } catch (error) {
    toast(error.message, true);
  } finally {
    for (const button of buttons) button.disabled = false;
    $("demoRefreshLabel").textContent = "重新检测";
  }
}

function renderDevices() {
  const list = $("deviceList");
  list.replaceChildren();
  $("deviceCount").textContent = `${state.devices.length} 台`;
  if (!state.devices.length) {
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
    button.querySelector(".device-meta").textContent = device.details + unit;
    button.addEventListener("click", () => selectDevice(device));
    list.append(button);
  }
}

async function selectDevice(device) {
  if (state.selectedId === device.id) return;
  if (activeSession() || state.busy || state.saving) {
    toast("请等待当前操作结束再切换设备。", true);
    return;
  }
  if (state.dirty.size && !confirm("切换设备会放弃当前未保存的修改。继续切换？")) return;
  await loadDeviceData(device);
}

async function loadDeviceData(device) {
  const revision = ++state.loadRevision;
  state.selectedId = device?.id ?? "";
  state.demo = !device;
  state.loading = !!device;
  state.dirty.clear();
  state.profile = null;
  state.presets = [];
  state.dualSense = null;
  renderDevices();
  renderPresets();
  $("deviceTitle").textContent = device?.name ?? "未连接手柄";
  $("deviceDetails").textContent = device ? `${device.details} · ${device.status}` : "先试调肩键、握把和扳机。接上手柄或接收器后，可重新检测设备。";
  $("deviceKicker").textContent = device ? "当前设备" : "离线演示";
  $("deviceHero").classList.toggle("offline-hero", !device);
  $("demoActions").hidden = !!device;
  $("demoNotice").hidden = !!device;
  $("demoProduct").hidden = !!device;
  $("liveProduct").hidden = !device;
  $("sessionActions").hidden = !device && !activeSession();
  $("livePanel").hidden = $("sessionActions").hidden;
  if (!device && !$("demoProductImage").hasAttribute("src")) $("demoProductImage").src = "/device-kp70c.jpg";
  $("deviceImage").toggleAttribute("hidden", !device?.art);
  $("deviceImagePlaceholder").toggleAttribute("hidden", !!device?.art);
  if (device?.art) {
    $("deviceImage").src = `/device-${device.art}`;
    $("deviceImage").alt = device.name;
  }
  updateModeAvailability();
  renderSaveState();
  renderSession(state.session);
  try {
    const data = device ? await Promise.all([
      request(`/api/devices/${device.pid}/profile`),
      request(`/api/devices/${device.pid}/presets`),
      request(`/api/devices/${device.pid}/dualsense`)
    ]) : [cloneProfile(demoProfile), [], { gains: [65, 65, 65, 65], enabled: [true, true, true, true] }];
    if (revision !== state.loadRevision) return;
    [state.profile, state.presets, state.dualSense] = data;
    state.loading = false;
    applyProfileToForm();
    applyDualSenseToForm();
    renderPresets();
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

async function pollStatus() {
  try {
    const status = await request("/api/status");
    state.session = status.session;
    state.drivers = status.drivers;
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
  } catch (error) {
    $("serviceState").textContent = "连接中断";
    $("topbarServiceState").textContent = "连接中断";
    $("serviceDot").className = "status-dot error";
    $("serviceCardDot").className = "status-dot error";
  }
}

function renderSession(session) {
  if (!session) return;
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
  $("liveMessage").textContent = session.message || (session.running ? "触觉输出正在运行。" : "启动后可查看音频输入与六通道输出。");
  $("engineLabel").textContent = session.engine;
  $("playbackEndpoint").textContent = session.playbackEndpoint
    ? `播放设备：${session.playbackEndpoint}`
    : "播放设备：启动后识别";
  $("playbackGain").disabled = !session.playbackGeneration;
  if (document.activeElement !== $("playbackGain")) $("playbackGain").value = session.playbackGain;
  $("playbackGainValue").textContent = `${session.playbackGain} dB`;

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
  drawWaveform(session.history || []);
  renderTriggerOutput(session);

  const button = $("sessionButton");
  const running = activeSession();
  const stopUnavailable = state.busy || ["stopping", "restoring"].includes(session.state);
  $("sessionActions").hidden = state.demo && !running;
  $("livePanel").hidden = $("sessionActions").hidden;
  const stop = $("topbarStop");
  stop.hidden = !running;
  stop.disabled = stopUnavailable;
  button.disabled = running ? stopUnavailable : state.busy || !selectedDevice() || !state.profile || state.loading || state.saving;
  button.classList.toggle("stop", running);
  button.querySelector("use").setAttribute("href", running ? "#i-stop" : "#i-play");
  button.querySelector("span").textContent = running
    ? "停止触觉会话"
    : state.mode === "dualsense" ? "启动 DualSense 兼容" : "启动音频震动";
  const device = editableDevice();
  document.querySelectorAll(".segmented button").forEach((item) => {
    const unsupported = item.dataset.mode === "dualsense" && !device?.forceTriggers;
    item.disabled = unsupported || running || ["starting", "stopping"].includes(session.state);
  });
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
  const dualSenseButton = document.querySelector('.segmented button[data-mode="dualsense"]');
  dualSenseButton.disabled = !device?.forceTriggers;
  dualSenseButton.title = device?.forceTriggers ? "" : "当前设备不支持 DualSense 兼容";
  if (state.mode === "dualsense" && !device?.forceTriggers) state.mode = "audio";
  document.querySelectorAll(".segmented button").forEach((button) => {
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
  for (const option of $("channelSelect").options) {
    const index = +option.value;
    option.hidden = index < 2 ? !device?.shoulders : index > 3 && !device?.direct;
    option.disabled = option.hidden;
  }
  if ($("channelSelect").selectedOptions[0]?.disabled) $("channelSelect").value = "2";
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

function applyProfileToForm() {
  const profile = state.profile;
  if (!profile) return;
  $("gripEnabled").checked = !!profile.grip;
  $("gripSource").value = profile.audioGrip ? "audio" : "native";
  setRange("gripGain", profile.gripGain, "gripGainValue");
  setRange("gripSensitivity", profile.gripSensitivity ?? profile.sensitivity, "gripSensitivityValue");
  setRange("gripThreshold", profile.gripThreshold, "gripThresholdValue");

  $("triggerEnabled").checked = !!profile.trigger;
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
  if (device?.direct) {
    profile.trigger = $("triggerEnabled").checked;
    profile.kick = Number($("triggerKick").value);
    profile.triggerSensitivity = Number($("triggerSensitivity").value);
    profile.triggerThreshold = Number($("triggerThreshold").value);
    if (device.linear) profile.triggerPress = $("triggerPress").checked;
    else {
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

async function saveProfile() {
  const device = selectedDevice();
  if (!state.profile || !device || state.loading || state.saving) return false;
  const mode = state.mode;
  const edit = state.editRevision;
  const selection = state.loadRevision;
  const payload = mode === "audio" ? readProfileFromForm() : readDualSenseFromForm();
  state.saving = true;
  renderSaveState();
  renderSession(state.session);
  try {
    const saved = await request(`/api/devices/${device.pid}/${mode === "audio" ? "profile" : "dualsense"}`, {
      method: "PUT", body: JSON.stringify(payload)
    });
    if (selection !== state.loadRevision || edit !== state.editRevision) return false;
    if (mode === "audio") {
      state.profile = saved;
      applyProfileToForm();
    } else {
      state.dualSense = saved;
      applyDualSenseToForm();
    }
    state.dirty.delete(mode);
    toast("配置已保存。");
    return true;
  } catch (error) {
    toast(error.message, true);
    return false;
  } finally {
    state.saving = false;
    renderSaveState();
    renderSession(state.session);
  }
}

function setMode(mode) {
  if (activeSession() || state.busy || state.saving) return;
  state.mode = mode;
  updateModeAvailability();
  renderSaveState();
  renderSession(state.session);
}

async function toggleSession() {
  const device = selectedDevice();
  const mode = state.mode;
  if (state.busy || (!activeSession() && (!device || !state.profile || state.loading || state.saving))) return;
  state.busy = true;
  renderSession(state.session);
  try {
    if (activeSession()) {
      await request("/api/session/stop", { method: "POST", body: "{}" });
    } else {
      if (state.dirty.has(mode) && !await saveProfile()) return;
      if (device.id !== state.selectedId) return;
      await request("/api/session/start", {
        method: "POST",
        body: JSON.stringify({ pid: device.pid, mode, deviceId: device.id })
      });
    }
    await pollStatus();
  } catch (error) {
    toast(error.message, true);
  } finally {
    state.busy = false;
    renderSession(state.session);
  }
}

function renderDrivers(drivers) {
  if (!drivers) return;
  $("hidHideChip").textContent = drivers.hidHideInstalled ? "已安装" : "未安装";
  $("hidHideChip").classList.toggle("success", drivers.hidHideInstalled);
  $("usbChip").textContent = drivers.usbInstalled ? "已安装" : "未安装";
  $("usbChip").classList.toggle("success", drivers.usbInstalled && drivers.usbReady);
  $("usbVersion").textContent = drivers.usbVersion
    ? `USB/IP ${drivers.usbVersion} · ${drivers.usbReady ? "驱动已就绪" : "驱动未就绪"}`
    : "创建虚拟 USB 手柄。";
  $("hidHideButton").textContent = drivers.hidHideInstalled ? "卸载 HidHide" : "安装 HidHide";
  $("usbButton").textContent = drivers.usbInstalled ? "卸载 USB/IP" : "安装 USB/IP";
  $("hidHideButton").disabled = !drivers.canInstall || !!activeSession();
  $("usbButton").disabled = !drivers.canInstall || !!activeSession();
  $("dualSenseState").textContent = drivers.hidHideInstalled && drivers.usbReady
    ? "驱动已就绪"
    : "需要 HidHide + USB/IP";
}

async function manageDriver(driver) {
  const drivers = state.drivers;
  if (!drivers) return;
  const installed = driver === "hidhide" ? drivers.hidHideInstalled : drivers.usbInstalled;
  const name = driver === "hidhide" ? "HidHide" : "USB/IP";
  const action = installed ? "uninstall" : "install";
  if (!confirm(`继续${action === "uninstall" ? "卸载" : "安装"} ${name}？请先退出其他使用该驱动的软件。`)) return;
  try {
    const result = await request("/api/drivers/manage", {
      method: "POST",
      body: JSON.stringify({ driver, action, confirm: true })
    });
    toast(result.message);
    await pollStatus();
  } catch (error) {
    toast(error.message, true);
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
  state.presets.forEach((preset, index) => {
    const row = document.createElement("div");
    row.className = "preset-row";
    const name = document.createElement("span");
    name.className = "preset-name";
    name.textContent = preset.name;
    const apply = document.createElement("button");
    apply.type = "button";
    apply.className = "secondary-button";
    apply.textContent = "应用";
    apply.addEventListener("click", () => {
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
    rename.addEventListener("click", () => renamePreset(index));
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "secondary-button danger";
    remove.textContent = "删除";
    remove.addEventListener("click", () => deletePreset(index));
    row.append(name, apply, rename, remove);
    list.append(row);
  });
}

async function addPreset() {
  if (!selectedDevice() || !state.profile) return;
  const name = prompt("预设名称", "");
  if (name === null) return;
  const trimmed = name.trim();
  if (!trimmed) return toast("请输入预设名称。", true);
  if (state.presets.some((preset) => preset.name.toLowerCase() === trimmed.toLowerCase()))
    return toast("这个名称已存在。", true);
  const profile = readProfileFromForm();
  state.presets.push({ name: trimmed, settings: profile });
  await persistPresets();
}

async function renamePreset(index) {
  const current = state.presets[index];
  const name = prompt("预设名称", current.name);
  if (name === null) return;
  const trimmed = name.trim();
  if (!trimmed) return toast("请输入预设名称。", true);
  if (state.presets.some((preset, itemIndex) => itemIndex !== index && preset.name.toLowerCase() === trimmed.toLowerCase()))
    return toast("这个名称已存在。", true);
  state.presets[index] = { ...current, name: trimmed };
  await persistPresets();
}

async function deletePreset(index) {
  const preset = state.presets[index];
  if (!confirm(`删除预设「${preset.name}」？`)) return;
  state.presets.splice(index, 1);
  await persistPresets();
}

async function persistPresets() {
  const device = selectedDevice();
  if (!device) return;
  state.presets = await request(`/api/devices/${device.pid}/presets`, {
    method: "PUT",
    body: JSON.stringify(state.presets)
  });
  renderPresets();
  toast("预设已保存。");
}

async function importPresets(file) {
  const device = selectedDevice();
  if (!file || !device) return;
  if (file.size > 2 * 1024 * 1024) return toast("预设文件不能超过 2 MB。", true);
  const text = await file.text();
  try {
    const pack = await request(`/api/devices/${device.pid}/presets/import`, {
      method: "POST",
      body: text
    });
    state.presets = pack.presets;
    renderPresets();
    toast(`已导入 ${pack.presets.length} 个预设。`);
  } catch (error) {
    toast(error.message, true);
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
  $("demoRefresh").addEventListener("click", refreshDevices);
  $("saveProfile").addEventListener("click", saveProfile);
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
  document.querySelectorAll(".segmented button").forEach((button) => {
    button.addEventListener("click", () => setMode(button.dataset.mode));
  });
  $("playbackGain").addEventListener("change", async () => {
    try {
      await request("/api/session/playback-gain", {
        method: "PUT",
        body: JSON.stringify({ gain: Number($("playbackGain").value) })
      });
      await pollStatus();
    } catch (error) {
      toast(error.message, true);
    }
  });

  for (const [id, output] of [
    ["gripGain", "gripGainValue"], ["gripSensitivity", "gripSensitivityValue"], ["gripThreshold", "gripThresholdValue"],
    ["shoulderGain", "shoulderGainValue"], ["shoulderSensitivity", "shoulderSensitivityValue"], ["shoulderThreshold", "shoulderThresholdValue"],
    ["dialogueStrength", "dialogueStrengthValue"], ["channelGain", "channelGainValue"], ["channelSensitivity", "channelSensitivityValue"],
    ["channelThreshold", "channelThresholdValue"]
  ]) bindRange(id, output);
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
    $(id).addEventListener("change", () => markDirty());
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
  $("presetFile").addEventListener("change", () => importPresets($("presetFile").files[0]));
  $("exportPresets").addEventListener("click", () => {
    const device = selectedDevice();
    if (device) window.location.href = `/api/devices/${device.pid}/presets/export`;
  });

  $("hidHideButton").addEventListener("click", () => manageDriver("hidhide"));
  $("usbButton").addEventListener("click", () => manageDriver("usb"));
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
}

bindEvents();
init();

