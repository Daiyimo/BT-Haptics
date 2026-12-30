// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request } from "./api.js";
import { runMotorTest } from "./events.js";
import { sourceModeMotorIssue } from "./source-modes.js";
import { selectDevice } from "./workspace.js";
import * as M from "./gamepad-model.js";
import { activeSession, state } from "./state.js";

export function bindGamepadMonitor() {
  "use strict";
  const el = id => document.getElementById(id);
  const page = el("gamepad-test");
  let mode = "native", selected = "", signature = "", layout = "", frame = 0;
  let seen = new Set(), peaks = [0, 0], trails = [[], []], circles = [[], []];
  let rateStart = 0, samples = 0, lastPaint = 0, rumbling = false;
  let lastOutput = null;
  let rumbleMessage = "";
  let pressedSignature = null;
  let nativeTarget = null, nativeSessionActive = false, nativeMotorBusy = false;
  let selectedTargetId = "";
  let nativeDiagramBrand = "betong";
  let keyRequest = null, physicalInput = null, physicalInputAt = 0, nativeKeyRetryAt = 0, physicalKeyState = "waiting";
  let gameRequest = null, gameInput = null, gameInputAt = 0, gameRetryAt = 0;
  let nativeSeen = 0, diagramSeen = 0, extraSeen = 0;
  const extras = el("testExtraButtons");
  let nativeKeyMessage = "正在读取物理按键。";
  const PHYSICAL_FRESH_MS = 250;
  const KEY_RETRY_MIN_MS = 25;
  const KEY_RETRY_DEFAULT_MS = 120;

  // The server reports the sample age at response time, so the request start
  // is the latest instant that sample can be anchored to. Anchoring to the
  // response instead would silently extend a late reply's freshness by the
  // whole round trip. Servers that predate lastValidAgeMs keep the old anchor.
  function physicalButtonTiming(input, requestStartedAt, receivedAt) {
    const age = Number.isFinite(input?.lastValidAgeMs) ? Math.max(0, input.lastValidAgeMs) : null;
    const sampleAt = age === null ? receivedAt : requestStartedAt - age;
    const fresh = receivedAt - sampleAt < PHYSICAL_FRESH_MS;
    const retryAfter = Number.isFinite(input?.retryAfterMs)
      ? Math.max(KEY_RETRY_MIN_MS, input.retryAfterMs) : KEY_RETRY_DEFAULT_MS;
    return { sampleAt, fresh, retryAt: receivedAt + retryAfter };
  }

  const physicalDiagram = () => mode === "native" && !!nativeTarget?.nativeButtons;
  const canReadNativeKeys = () => physicalDiagram() && !page.hidden && !document.hidden && !nativeSessionActive && !nativeMotorBusy;
  const currentPhysicalInput = () => canReadNativeKeys() && performance.now() - physicalInputAt < PHYSICAL_FRESH_MS &&
    physicalInput?.available && (physicalInput.state === undefined || physicalInput.state === "valid") ? physicalInput : null;
  // Preserve face buttons already held before M. A face bit first seen with
  // M can be ambiguous on some firmware. Raw inspection is display-only.
  let heldFaces = 0, mappedFromM = 0, heldBeforeM = 0;
  const rawCombo = el("testRawCombo");
  const nativeDiagramButtons = input => M.physicalDiagramButtons(input, {
    rawCombo: rawCombo.checked, heldFaces, fresh: true
  });

  function clearPhysicalInput() {
    keyRequest?.abort();
    gameRequest?.abort();
    gameInput = null;
    gameRetryAt = 0;
    physicalInput = null;
    physicalInputAt = 0;
    physicalKeyState = "waiting";
    heldFaces = mappedFromM = heldBeforeM = 0;
    nativeKeyRetryAt = 0;
    nativeKeyMessage = "正在读取物理按键。";
  }

  function renderMultiKeys() {
    const panel = el("testMultiKeys");
    panel.hidden = mode !== "native" || nativeTarget?.nativeButtons === false;
    const input = currentPhysicalInput();
    const state = input ? "valid" : physicalKeyState === "valid" ? "stale" : physicalKeyState;
    panel.dataset.state = state;
    rawCombo.parentElement.hidden = !input;
    panel.classList.toggle("unavailable", !input);
    extras.hidden = !Number.isInteger(input?.extraButtons);
    for (let i = 0; i < extras.children.length; i++) {
      const node = extras.children[i], bit = 1 << i;
      const pressed = !!(input?.extraButtons & bit);
      node.classList.toggle("pressed", pressed);
      node.classList.toggle("tested", !!(extraSeen & bit));
      node.title = pressed ? "当前有信号" : extraSeen & bit ? "已检测到信号" : "尚未检测到信号";
    }
    const showAxes = input?.axes?.length === 4 && input?.triggers?.length === 2;
    el("testPhysicalValues").hidden = !showAxes;
    if (showAxes) {
      const values = i => `X ${M.axis(input.axes[i * 2]).toFixed(2)} · Y ${M.axis(input.axes[i * 2 + 1]).toFixed(2)}`;
      el("testPhysicalLeft").textContent = `左摇杆 ${values(0)} · LT ${input.triggers[0]}/255`;
      el("testPhysicalRight").textContent = `右摇杆 ${values(1)} · RT ${input.triggers[1]}/255`;
    }
    document.querySelectorAll("[data-mkey-overlay]").forEach(node => {
      const bit = 1 << Number(node.dataset.mkeyOverlay);
      node.classList.toggle("pressed", !!(input?.mask & bit));
      node.classList.toggle("tested", !!(nativeSeen & bit));
    });
    const stateMessage = !input && state === "stale" ? "物理按键数据已过期，等待重新读取。" : nativeKeyMessage;
    el("testMultiKeyHint").textContent = !nativeTarget ? "在侧栏选择要读取物理按键的北通手柄。"
      : M.isFlydigi(nativeTarget) ? "飞智 APEX 5 此阶段不读取厂商 HID 按键，仅显示标准 XInput 输入。"
      : !nativeTarget.nativeButtons ? "所选型号尚未支持独立 M1–M6 物理输入。"
      : `${nativeTarget.name} · ${nativeTarget.details}。${nativeSessionActive ? "停止触觉或 DS 会话后可读取物理按键。" : stateMessage}`;
  }
  async function pollGameInput() {
    if (mode !== "native" || !nativeTarget || selected || page.hidden || document.hidden ||
        nativeSessionActive || nativeMotorBusy || nativeTarget.sessionAttached || nativeTarget.input !== true ||
        gameRequest || performance.now() < gameRetryAt ||
        state.devices.filter(d => d.pid === nativeTarget.pid).length !== 1) return;
    const target = nativeTarget;
    const controller = gameRequest = new AbortController();
    try {
      const report = await request("/api/test/input/" + target.pid + "?deviceId=" + encodeURIComponent(target.id),
        { cache:"no-store", signal:controller.signal, timeoutMs:800 });
      if (controller.signal.aborted || target.id !== nativeTarget?.id || selected) return;
      gameInput = report?.deviceId === target.id ? M.reportPad(report, target.name) : null;
      gameInputAt = performance.now();
      gameRetryAt = gameInput ? 0 : gameInputAt + 120;
    } catch {
      if (!controller.signal.aborted) {
        gameInput = null;
        gameRetryAt = performance.now() + 250;
      }
    } finally { gameRequest = null; }
  }

  function pollInputs() {
    pollGameInput();
    pollMultiKeys();
  }

  async function pollMultiKeys() {
    if (keyRequest || performance.now() < nativeKeyRetryAt || !canReadNativeKeys()) return;
    const target = nativeTarget;
    const controller = new AbortController();
    const requestStartedAt = performance.now();
    keyRequest = controller;
    try {
      const input = await request(`/api/test/buttons/${target.pid}?deviceId=${encodeURIComponent(target.id)}`,
        { cache: "no-store", signal: controller.signal, timeoutMs: 3000 });
      if (controller.signal.aborted) return;
      const receivedAt = performance.now();
      const timing = physicalButtonTiming(input, requestStartedAt, receivedAt);
      const same = input.deviceId === target.id;
      const reported = same && input.available && (input.state === undefined || input.state === "valid") &&
        Number.isInteger(input.buttons);
      if (!currentPhysicalInput()) heldFaces = 0;
      physicalKeyState = reported && !timing.fresh ? "stale"
        : same ? (input.state || (input.available ? "valid" : "noReport")) : "waiting";
      physicalInput = reported && timing.fresh ? input : null;
      const faces = (physicalInput?.buttons ?? 0) & 0x0f;
      heldFaces = physicalInput?.mask ? heldFaces & faces : faces;
      physicalInputAt = physicalInput ? timing.sampleAt : 0;
      nativeKeyMessage = !same ? "未收到当前手柄的物理按键。"
        : input.message || input.error || "物理按键接口不可用。";
      // A valid reply is still throttled: without retryAfterMs the 25ms timer
      // would issue 40 requests per second.
      nativeKeyRetryAt = timing.retryAt;
      nativeSeen |= physicalInput?.mask ?? 0;
      diagramSeen |= nativeDiagramButtons(physicalInput);
      extraSeen |= physicalInput?.extraButtons ?? 0;
    } catch (error) {
      if (controller.signal.aborted) return;
      physicalInput = null;
      physicalKeyState = "busy";
      nativeKeyRetryAt = performance.now() + 250;
      nativeKeyMessage = error?.status ? (error.message || "物理按键接口不可用。")
        : (error?.message?.includes("请求超时") || error?.message?.includes("访问令牌")) ? error.message
        : "原生输入读取中断，请检查服务与手柄连接。";
    } finally { keyRequest = null; }
  }

  function pads() {
    try { return M.candidates(navigator.getGamepads?.() || [], mode); }
    catch { return []; }
  }
  function currentPad() { return pads().find(pad => M.key(pad) === selected); }
  function savedModeFor(id) {
    return state.savedSourceModes?.[id];
  }
  function modeKnownFor(id) {
    if (!id) return true;
    return Object.prototype.hasOwnProperty.call(state.savedSourceModes || {}, id);
  }
  // A source mode belongs to one exact device. During a device switch the
  // profile or saved-mode entry may not be loaded yet; fail closed until the
  // target's own state is known instead of reusing the previous controller.
  function sourceIssueFor(id) {
    if (!id) return "";
    if (!modeKnownFor(id)) return "正在读取当前设备的来源模式，暂不发送测试震动。";
    const current = state.selectedId === id ? state.profile : null;
    return sourceModeMotorIssue(current, savedModeFor(id));
  }
  function currentNativeTarget() {
    return nativeTarget && nativeTarget.id === state.selectedId ? nativeTarget : null;
  }
  function nativeMotorIssue() {
    if (mode !== "native") return "";
    const target = currentNativeTarget();
    if (!target) return "测试目标已切换，请等待当前设备配置加载后再测试震动。";
    return sourceIssueFor(target.id);
  }
  function matchingDevices(pad) {
    return pad ? state.devices.filter(device => M.matchesProduct(pad, device)) : [];
  }
  function browserRumbleIssue(pad) {
    if (mode !== "native") return "";
    if (!pad) return "";
    const matches = matchingDevices(pad);
    if (matches.length > 1) {
      const issue = matches.map(device => sourceIssueFor(device.id)).find(Boolean);
      return issue || "无法确认浏览器震动目标是哪一台同型号手柄，暂不发送测试震动。";
    }
    let target = matches.length === 1 ? matches[0] : null;
    if (!target && selectedTargetId)
      target = state.devices.find(device => device.id === selectedTargetId) || null;
    if (!target) return "无法确认浏览器震动目标是哪一台已选设备，暂不发送测试震动。";
    // The browser exposes only an XInput alias. It cannot prove the physical
    // container or unique slot of an APEX 5, so browser rumble always fails
    // closed for Flydigi and for any unverified/candidate target.
    if (M.isFlydigi(target))
      return "浏览器无法验证飞智 APEX 5 的物理容器与唯一 XInput 槽位；不通过浏览器发送震动。请使用本机身份验证后的双握把音频会话。";
    if (target.candidate === true || target.input !== true)
      return "目标设备尚未完成唯一物理身份验证；不通过浏览器发送震动。";
    return sourceIssueFor(target.id);
  }
  function stopRumble() {
    try {
      const result = lastOutput?.type === "pulse" ? lastOutput.actuator.pulse(0, 0) : lastOutput?.actuator.reset?.();
      result?.catch?.(() => {});
    } catch { /* Disconnected actuator. */ }
    lastOutput = null;
  }
  function reset() {
    nativeSeen = 0;
    diagramSeen = 0;
    extraSeen = 0;
    seen = new Set(); peaks = [0, 0]; trails = [[], []]; circles = [[], []];
    samples = 0; rateStart = 0; layout = "";
    rumbleMessage = "";
    pressedSignature = null;
    el("testSampleRate").textContent = "— FPS";
  }
  // Keep both SVG images mounted. Switching modes must work after the launcher
  // disconnects and must not issue a new no-store image request on every click.
  const diagrams = new Map();
  function diagram() {
    for (const [name, svg] of diagrams) svg.toggleAttribute("hidden", name !== mode);
  }
  function buildDiagram(name, brand = "betong") {
    const ds = name === "dualsense";
    const stick = (index, x, y, r = 38) => `<g class="test-svg-button test-stick" data-test-button="${index}"><circle cx="${x}" cy="${y}" r="${r}"/><circle class="test-stick-knob" data-stick="${index === 10 ? 0 : 1}" cx="${x}" cy="${y}" r="${r * .68}"/></g>`;
    const round = (index, x, y, text, r = 19) => `<g class="test-svg-button" data-test-button="${index}"><circle cx="${x}" cy="${y}" r="${r}"/><text x="${x}" y="${y + 5}">${text}</text></g>`;
    const rect = (index, x, y, w, h, text) => `<g class="test-svg-button" data-test-button="${index}"><rect x="${x}" y="${y}" width="${w}" height="${h}" rx="10"/><text x="${x + w / 2}" y="${y + h / 2 + 5}">${text}</text></g>`;
    const mkey = (index, x, y) => `<g class="test-native-mkey" data-mkey-overlay="${index}"><title>背部多功能键 M${index + 1}</title><rect x="${x}" y="${y}" width="52" height="30" rx="4"/><text x="${x + 26}" y="${y + 20}">M${index + 1}</text></g>`;
    if (!ds && brand === "flydigi") {
      // Project-drawn generic dual-grip diagram for the standard XInput layout.
      // No vendor artwork, M keys, or invented report-rate/channel controls.
      return `<svg class="test-native-art test-flydigi-art" viewBox="0 0 900 650" role="img" aria-label="飞智 APEX 5 双握把与标准按键高亮">
        <g class="test-flydigi-body">
          <path d="M250 170h400c110 0 180 80 205 185l28 125c18 80-40 120-100 72L665 465H235L117 552c-60 48-118 8-100-72l28-125c25-105 95-185 205-185Z" fill="#17253b" stroke="#5d7393" stroke-width="8"/>
          <path d="M235 465c40 55 92 74 145 72l-5 61c-54 22-109 10-152-44Z" fill="#122037" stroke="#5d7393" stroke-width="6"/>
          <path d="M665 465c-40 55-92 74-145 72l5 61c54 22 109 10 152-44Z" fill="#122037" stroke="#5d7393" stroke-width="6"/>
          <path d="M330 124h240v42H330Z" fill="#1b2d4a" stroke="#7e97b8" stroke-width="5"/>
          <text x="450" y="153" text-anchor="middle" font-size="22" fill="#b9cbe4">APEX 5 · XInput</text>
        </g>
        <g class="test-native-overlay">
          ${stick(10,315,315,52)}${stick(11,565,395,48)}
          ${round(0,695,285,"A",24)}${round(1,755,335,"B",24)}${round(2,635,335,"X",24)}${round(3,695,385,"Y",24)}
          ${rect(8,386,214,58,28,"View")}${rect(9,456,214,58,28,"Menu")}${rect(16,430,252,40,26,"")}
          ${round(12,450,300,"↑",18)}${round(13,450,360,"↓",18)}${round(14,420,330,"←",18)}${round(15,480,330,"→",18)}
        </g>
        <g class="test-native-shoulders">${rect(6,176,40,132,58,"LT")}${rect(7,592,40,132,58,"RT")}${rect(4,176,112,132,40,"LB")}${rect(5,592,112,132,40,"RB")}</g>
      </svg>`;
    }
    if (!ds) {
      return `<svg class="test-native-art" viewBox="0 0 900 650" role="img" aria-label="北通手柄与按键高亮">
        <image href="/kunpeng706d.png" x="81" y="76" width="738" height="552"/>
        <use href="#kp70-dpad" x="81" y="76"/>
        <g class="test-native-overlay">
          ${stick(10,264,234,61)}${stick(11,539,352,62)}
          ${round(0,631,290,"A",25)}${round(1,681,242,"B",25)}${round(2,584,243,"X",25)}${round(3,633,193,"Y",25)}
          ${rect(8,345,182,47,31,"View")}${rect(9,514,182,47,31,"Menu")}${rect(16,424,231,51,30,"Home")}
          ${round(12,362,315,"↑",19)}${round(13,362,391,"↓",19)}${round(14,325,354,"←",19)}${round(15,399,354,"→",19)}
        </g>
        <g class="test-native-shoulders">${rect(6,168,20,127,34,"LT")}${rect(7,606,20,127,34,"RT")}${rect(4,168,62,127,30,"LB")}${rect(5,606,62,127,30,"RB")}</g>
        <g class="test-native-extra" aria-label="背部多功能键状态">${mkey(0,334,514)}${mkey(1,394,514)}${mkey(2,454,514)}${mkey(3,514,514)}${mkey(4,394,552)}${mkey(5,454,552)}</g>
      </svg>`;
    }
    const callout = (i, x, y, w, tx, ty) => `<g class="test-callout" data-callout="${i}">
      <line x1="${x}" y1="${y}" x2="${tx}" y2="${ty}"/><circle cx="${tx}" cy="${ty}" r="4"/>
      <rect x="${x-w/2}" y="${y-16}" width="${w}" height="32" rx="9"/>
      <text x="${x}" y="${y+6}">${M.label(i, name)}</text></g>`;
    return `<svg class="test-ds-photo" viewBox="170 90 860 620" role="img" aria-label="PlayStation 官网 DualSense 白色手柄正视图与实时按键高亮">
      <image href="/ps5.png" x="0" y="0" width="1200" height="800"/>
      <g class="test-native-overlay">
        ${stick(10,490,396,55)}${stick(11,712,396,55)}
        ${round(0,825,349,"×",25)}${round(1,878,295,"○",25)}${round(2,773,294,"□",25)}${round(3,825,244,"△",25)}
        ${round(12,374,255,"↑",21)}${round(13,374,335,"↓",21)}${round(14,334,295,"←",21)}${round(15,414,295,"→",21)}
        ${rect(8,422,199,19,35,"")}${rect(9,758,199,19,35,"")}${rect(16,577,373,47,39,"PS")}
        ${rect(17,469,203,262,106,"触摸板按下")}
      </g>
      <g class="test-native-shoulders">${rect(6,329,104,90,28,"L2")}${rect(7,781,104,90,28,"R2")}${rect(4,329,139,90,24,"L1")}${rect(5,781,139,90,24,"R1")}</g>
      ${callout(8,483,132,90,431,197)}${callout(17,600,132,120,600,202)}${callout(9,717,132,90,768,197)}
      ${callout(10,490,525,60,490,452)}${callout(16,600,525,60,600,416)}${callout(11,712,525,60,712,452)}
    </svg>`;
  }
  function buildButtons(pad) {
    const standard = pad?.mapping === "standard";
    const count = pad?.buttons.length || 0;
    el("testButtons").replaceChildren();
    for (let i = 0; i < count; i++) {
      const item = document.createElement("div");
      item.className = "test-button";
      const name = document.createElement("strong"), value = document.createElement("span");
      name.textContent = M.label(i, mode, standard); value.textContent = "0.000";
      item.append(name, value); item.title = `B${i}`;
      el("testButtons").append(item);
    }
  }
  function updateDevices() {
    const list = pads();
    const nextSignature = mode + state.devices.map(d => d.id + d.input).join() + list.map(pad => `${M.key(pad)}:${pad.mapping}:${pad.buttons.length}:${pad.axes.length}`).join("|");
    if (nextSignature === signature) return;
    signature = nextSignature;
    if (selected && !list.some(pad => M.key(pad) === selected)) {
      selected = ""; selectedTargetId = ""; stopRumble(); reset();
    }
    if (!selected) {
      const matches = nativeTarget && mode === "native"
        ? list.filter(pad => M.matchesProduct(pad, nativeTarget)) : [];
      if (matches.length === 1 && state.devices.filter(d => d.pid === nativeTarget.pid).length === 1) {
        selected = M.key(matches[0]);
        selectedTargetId = nativeTarget.id;
      }
      // Chromium often exposes a single receiver only as "Xbox ... (XInput STANDARD GAMEPAD)".
      else if (list.length === 1 && (mode === "dualsense" || (!nativeTarget && /20bc|beitong|betop|北通/i.test(list[0].id))
        || (nativeTarget?.input && !nativeTarget.sessionAttached && !M.isFlydigi(nativeTarget)
          && state.devices.length === 1 && list[0].mapping === "standard" && /xinput|xbox\s*360/i.test(list[0].id) && !/vendor:/i.test(list[0].id)))) {
        selected = M.key(list[0]);
        selectedTargetId = mode === "native"
          ? (nativeTarget?.id || matchingDevices(list[0])[0]?.id || "") : "";
      }
    }
    if (selectedTargetId && !state.devices.some(device => device.id === selectedTargetId)) {
      selectedTargetId = "";
    }
    if (selected || !nativeTarget || state.devices.filter(d => d.pid === nativeTarget.pid).length !== 1) {
      gameRequest?.abort();
      gameInput = null;
    }
    const select = el("testDeviceSelect"); select.replaceChildren();
    const direct = mode === "native" && nativeTarget && !nativeSessionActive;
    select.add(new Option(direct ? nativeTarget.name + " · 本机输入" : list.length ? "请选择要测试的手柄" : "尚未识别到设备", ""));
    for (const pad of list) select.add(new Option(`${pad.index + 1} · ${M.displayName(pad, state.devices, list.length)}`, M.key(pad)));
    select.value = selected;
  }
  function drawStick(index, x, y, valid) {
    const canvas = el(index ? "testRightStick" : "testLeftStick"), ctx = canvas.getContext("2d");
    const cx = 140, cy = 140, r = 112;
    ctx.clearRect(0, 0, 280, 280);
    ctx.strokeStyle = "#e4e5e9"; ctx.lineWidth = 1;
    ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2); ctx.stroke();
    ctx.beginPath(); ctx.arc(cx, cy, r * .5, 0, Math.PI * 2); ctx.stroke();
    ctx.beginPath(); ctx.moveTo(12, cy); ctx.lineTo(268, cy); ctx.moveTo(cx, 12); ctx.lineTo(cx, 268); ctx.stroke();
    if (valid) {
      const trail = trails[index]; trail.push([x, y]); if (trail.length > 240) trail.shift();
      M.circleSample(circles[index], x, y);
      ctx.strokeStyle = "#ce3d3e66"; ctx.lineWidth = 1.5; ctx.beginPath();
      trail.forEach((point, i) => ctx[i ? "lineTo" : "moveTo"](cx + point[0] * r, cy + point[1] * r)); ctx.stroke();
      ctx.fillStyle = "#ce3d3e"; ctx.beginPath(); ctx.arc(cx + x * r, cy + y * r, 5, 0, Math.PI * 2); ctx.fill();
    }
    const side = index ? "Right" : "Left", result = M.circleResult(circles[index]);
    el(`test${side}Axes`).textContent = valid ? `X ${x.toFixed(3)} · Y ${y.toFixed(3)}` : "X — · Y —";
    el(`test${side}Center`).textContent = valid ? `当前位置偏移 ${(Math.hypot(x, y) * 100).toFixed(1)}%` : "当前位置偏移 —";
    el(`test${side}Circle`).textContent = result.error === null ? `圆周覆盖 ${result.coverage} / 24` : `圆度误差 ${result.error.toFixed(1)}% · ${result.coverage}/24 方向`;
  }
  function render(pad) {
    renderNativeMotors();
    renderMultiKeys();
    const input = currentPhysicalInput();
    const physicalOnly = physicalDiagram();
    const keyState = input ? "valid" : physicalKeyState === "valid" ? "stale" : physicalKeyState;
    const keyStateText = input ? "" : keyState === "stale" ? "物理按键数据已过期，等待重新读取。" : nativeKeyMessage;
    const local = !pad && !selected && mode === "native" && nativeTarget?.input === true && !nativeSessionActive;
    const xinput = local && !nativeMotorBusy && performance.now() - gameInputAt < 200 && gameInput;
    if (local) pad = xinput || M.reportPad(input, nativeTarget.name, nativeDiagramButtons(input));
    const standard = pad?.mapping === "standard";
    // Wait for the initial HID reply before interpreting a mapped M-button as ABXY.
    const mapped = standard && (local || !!input || !canReadNativeKeys() || physicalInputAt > 0 || nativeKeyRetryAt > 0);
    el("testController").classList.toggle("unmapped", !input && !standard);
    el("testLayoutHint").textContent = input && local && !xinput
      ? "正在显示映射前的物理按键、摇杆和扳机。按任意键可让浏览器识别游戏输入。"
      : input ? (rawCombo.checked
      ? "显示原始组合键。与 M 同时出现的 ABXY 位可能来自固件联动。"
      : "图中显示普通按键和物理 M1–M6。M 键产生的映射结果可在下方「按键检查」查看。")
      : physicalOnly ? `${keyStateText} XInput 或映射后的游戏输入在下方「按键检查」单独显示，不会点亮物理图。`
      : mode === "dualsense" && standard ? "按下时对应位置亮起，绿色边框表示已测试。"
      : !pad ? "按一下手柄，或从「测试设备」选择手柄。" : mapped ? (M.isFlydigi(nativeTarget)
        ? "图中显示标准 XInput 按键、摇杆和 LT/RT 模拟值；飞智 APEX 5 此阶段不显示厂商扩展键。"
        : "图中显示所选手柄映射后的游戏输入，绿色边框表示已测试。M1–M6 需读取物理输入。")
      : standard ? "正在读取物理按键…"
      : "此设备未提供标准布局，请按 B 编号和原始轴值测试。";
    const shape = `${selected}:${pad?.mapping}:${pad?.buttons.length}`;
    if (shape !== layout) { layout = shape; buildButtons(pad); }
    el("testConnectionState").textContent = pad ? "手柄已连接" : local ? "正在连接手柄" : "等待手柄输入";
    el("testDeviceName").textContent = local ? (pad ? nativeTarget.name : nativeTarget.name + " · 请按 Home 唤醒手柄，或按任意键让浏览器识别。")
      : pad ? M.displayName(pad, state.devices, pads().length)
      : pads().length ? "从右侧选择设备，按一下手柄确认对应关系。"
      : mode === "dualsense" ? "先启动 DualSense 兼容，再按一下手柄按键。此处仅检测 DualSense 设备。"
      : "请接入手柄并按任意键。若 DS 兼容正在运行，请先停止并等待实体手柄恢复。";
    el("testMapping").textContent = !pad ? "—" : local ? xinput ? (M.isFlydigi(nativeTarget) ? "本机 XInput（未绑定观察）" : "本机 XInput") : "物理输入" : standard ? "标准布局" : "原始布局";
    const pressed = [];
    let gameButtons = 0;
    [...el("testButtons").children].forEach((node, i) => {
      const value = M.buttonValue(pad.buttons[i]), down = pad.buttons[i].pressed || value > .5;
      if (down) {
        if (standard && i < 32) gameButtons |= 1 << i;
        seen.add(i);
        pressed.push(M.label(i, mode, standard));
      }
      node.classList.toggle("pressed", down); node.classList.toggle("tested", seen.has(i));
      node.lastElementChild.textContent = value.toFixed(3);
    });
    el("testButtonCount").textContent = `${seen.size} / ${pad?.buttons.length || 0}`;
    const pressedKey = pressed.join("|");
    if (pressedKey !== pressedSignature) {
      pressedSignature = pressedKey;
      const badges = pressed.map(name => {
        const badge = document.createElement("span");
        badge.className = "test-key-chip"; badge.textContent = name;
        return badge;
      });
      el("testPressed").replaceChildren(...(badges.length ? badges : [document.createTextNode("—")]));
    }
    // A 0x25 reply can contain valid M keys but empty ordinary button bits.
    // Combine ordinary inputs with the very same sample as the pressed list.
    // A mapped M action stays excluded until its mapped button is released.
    const physicalButtons = nativeDiagramButtons(input);
    mappedFromM &= gameButtons;
    if (input?.mask) {
      heldBeforeM &= gameButtons;
      mappedFromM |= gameButtons & ~physicalButtons & ~heldBeforeM;
    } else if (input) heldBeforeM = gameButtons & ~mappedFromM;
    else heldBeforeM = 0;
    const blocked = input && !rawCombo.checked ? mappedFromM : 0;
    const lit = physicalOnly ? physicalButtons : physicalButtons | (mapped ? gameButtons & ~blocked : 0);
    diagrams.get(mode).querySelectorAll("[data-test-button], [data-callout]").forEach(node => {
      const i = Number(node.dataset.testButton ?? node.dataset.callout), bit = 1 << i;
      const down = !!(lit & bit);
      if (down) diagramSeen |= bit;
      node.classList.toggle("pressed", down);
      node.classList.toggle("tested", !!(diagramSeen & bit));
    });
    const axes = standard && pad.axes.length >= 4 ? pad.axes : input?.axes;
    diagrams.get(mode).querySelectorAll("[data-stick]").forEach(node => {
      const offset = Number(node.dataset.stick) * 2;
      const x = M.axis(axes?.[offset]), y = M.axis(axes?.[offset + 1]);
      node.classList.toggle("moved", Math.hypot(x, y) > .03);
      node.setAttribute("transform", `translate(${x * 15} ${y * 15})`);
    });
    for (let side = 0; side < 2; side++) {
      const tag = side ? "Rt" : "Lt", valid = standard && pad.buttons.length > side + 6;
      const value = valid ? M.buttonValue(pad.buttons[side + 6]) : 0;
      peaks[side] = Math.max(peaks[side], value);
      el(`test${tag}Label`).textContent = mode === "dualsense" ? side ? "R2" : "L2" : side ? "RT" : "LT";
      el(`test${tag}Value`).textContent = valid ? `${(value * 100).toFixed(1)}%` : "—";
      el(`test${tag}Bar`).style.width = `${value * 100}%`;
      el(`test${tag}Peak`).textContent = valid ? `最大 ${(peaks[side] * 100).toFixed(1)}%` : "最大 —";
      const axesValid = standard && pad.axes.length >= side * 2 + 2;
      drawStick(side, axesValid ? M.axis(pad.axes[side * 2]) : 0, axesValid ? M.axis(pad.axes[side * 2 + 1]) : 0, axesValid);
    }
    el("testRawInfo").textContent = `${pad?.buttons.length || 0} 键 · ${pad?.axes.length || 0} 轴`;
    el("testRaw").textContent = pad ? [
      ...pad.buttons.map((button, i) => `B${i}: ${M.buttonValue(button).toFixed(3)}`),
      ...pad.axes.map((value, i) => `A${i}: ${M.axis(value).toFixed(4)}`)
    ].join("    ") : "等待设备输入";
    const output = M.rumbleOutput(pad);
    const pulseOnly = output?.type === "pulse";
    const rumbleIssue = browserRumbleIssue(pad);
    const rumbleBlocked = !!rumbleIssue || (mode === "native" && nativeSessionActive);
    document.querySelectorAll("[data-test-rumble]").forEach(button => {
      const both = button.dataset.testRumble === "both";
      button.disabled = !output || rumbling || nativeMotorBusy || rumbleBlocked || (pulseOnly && !both);
      if (both) {
        const label = pulseOnly ? "整体震动" : "双握把";
        if (button.textContent !== label) button.textContent = label;
      }
    });
    const flydigiTarget = M.isFlydigi(nativeTarget);
    const hint = flydigiTarget
      ? "飞智 APEX 5 的浏览器手柄别名无法验证物理容器与唯一 XInput 槽位；不通过浏览器发送震动。请使用本机身份验证后的双握把音频会话。"
      : pulseOnly ? (flydigiTarget
        ? "当前浏览器仅提供整体震动；飞智 APEX 5 不通过浏览器发送震动，请使用本机身份验证后的双握把音频会话。"
        : "当前浏览器仅提供整体震动。要分左右测试，请使用北通原生马达。")
      : output ? "左／右对应低频／高频通道，实际位置取决于手柄。"
      : local || !pad ? "按一下手柄按键，让浏览器识别设备后再测试。"
      : flydigiTarget ? "浏览器或设备未提供震动接口；飞智 APEX 5 不通过浏览器发送震动。"
      : "浏览器或设备未提供震动接口。北通手柄可使用原生马达测试。";
    el("testRumbleHint").textContent = rumbleIssue ? rumbleIssue
      : rumbleBlocked ? "请先停止当前会话再测试实体马达。" : rumbleMessage || hint;
  }
  function renderNativeMotors() {
    document.querySelectorAll("[data-test-mode]").forEach(button => { button.disabled = nativeMotorBusy; });
    el("testNativeMotorPanel").hidden = mode !== "native" || nativeTarget?.direct === false;
    el("testNativeTarget").textContent = nativeTarget ? `输出目标：${nativeTarget.name} · ${nativeTarget.details}` : "输出目标：请先在侧栏选择手柄";
    const motorIssue = nativeMotorIssue();
    document.querySelectorAll("[data-native-motor]").forEach(button => {
      const channel = Number(button.dataset.nativeMotor);
      const supported = !!nativeTarget?.nativeRhythm && (channel < 2 ? nativeTarget.shoulders : nativeTarget.direct);
      const ready = nativeTarget?.access === "ready" && !nativeTarget.sessionAttached;
      button.hidden = channel < 2 && nativeTarget?.shoulders === false;
      button.disabled = !supported || !ready || nativeSessionActive || nativeMotorBusy || rumbling || !!motorIssue;
      button.title = motorIssue ? motorIssue
        : !supported ? "所选设备的此通道不可用" : nativeSessionActive ? "请先停止当前会话"
        : !ready ? "控制接口尚未就绪，请重新检测手柄" : "直接向手柄发送短脉冲，不播放声音";
    });
    if (mode === "native" && motorIssue && !nativeMotorBusy)
      el("testNativeMotorHint").textContent = motorIssue;
  }
  function tick(now) {
    frame = 0;
    if (page.hidden || document.hidden) return;
    updateDevices();
    const pad = currentPad();
    if (pad) {
      if (!rateStart) rateStart = now;
      else samples++;
      if (now - rateStart >= 1000) { el("testSampleRate").textContent = `${(samples * 1000 / (now - rateStart)).toFixed(1)} FPS`; samples = 0; rateStart = now; }
    } else { samples = 0; rateStart = 0; el("testSampleRate").textContent = "— FPS"; }
    if (now - lastPaint >= 25) { render(pad); lastPaint = now; }
    frame = requestAnimationFrame(tick);
  }
  function sync() {
    if (frame) cancelAnimationFrame(frame);
    frame = 0; samples = 0; rateStart = 0;
    if (!page.hidden && !document.hidden) {
      updateDevices();
      pollInputs();
      frame = requestAnimationFrame(tick);
    }
    else {
      clearPhysicalInput();
      stopRumble();
    }
  }
  document.querySelectorAll("[data-test-mode]").forEach(button => button.addEventListener("click", () => {
    if (!diagrams.has(button.dataset.testMode)) return;
    stopRumble(); clearPhysicalInput(); mode = button.dataset.testMode; selected = ""; selectedTargetId = ""; signature = ""; reset(); diagram();
    document.querySelectorAll("[data-test-mode]").forEach(item => item.setAttribute("aria-pressed", String(item === button)));
    el("testModeLabel").textContent = mode === "dualsense" ? "DUALSENSE · COMPATIBILITY"
      : M.isFlydigi(nativeTarget) ? "FLYDIGI · APEX 5" : "BEITONG · NATIVE";
    el("testModeHint").textContent = mode === "dualsense" ? "先在触觉调节页启动 DS 兼容，再测试虚拟手柄输入。若同时连接了实体 DualSense，请按设备列表选择并按键确认；浏览器无法区分同型号的实体与虚拟手柄。"
      : "在侧栏选择手柄以读取北通物理按键；飞智 APEX 5 仅显示标准 XInput 输入与自绘双握把视图。标准接口可能显示为 Xbox / XInput，可在下方选择要检查的游戏输入设备。";
    updateDevices(); pollInputs(); render(currentPad());
  }));
  el("testDeviceSelect").addEventListener("change", async event => {
    const choice = event.target.value;
    const pad = mode === "native" && pads().find(item => M.key(item) === choice);
    const matches = pad ? state.devices.filter(device => M.matchesProduct(pad, device)) : [];
    if (matches.length === 1 && matches[0].id !== nativeTarget?.id) {
      // Use the same unsaved-edit and busy checks as the sidebar. A declined
      // switch must keep both the physical test target and the previous image.
      event.target.value = selected;
      await selectDevice(matches[0]);
      selectedTargetId = state.selectedId === matches[0].id ? matches[0].id : "";
      return;
    }
    stopRumble();
    selected = choice;
    selectedTargetId = mode === "native" && matches.length === 1 ? matches[0].id : "";
    mappedFromM = heldBeforeM = 0;
    reset();
    render(currentPad());
  });
  el("dsLiveTest").addEventListener("click", () => document.querySelector('[data-test-mode="dualsense"]').click());
  el("testReset").addEventListener("click", () => { reset(); render(currentPad()); });
  document.addEventListener("bth:device", event => {
    if (nativeTarget?.id !== event.detail?.id) {
      rawCombo.checked = false;
      clearPhysicalInput();
      if (mode === "native") {
        stopRumble();
        selected = "";
        selectedTargetId = "";
        signature = "";
        reset();
      }
      el("testNativeMotorHint").textContent = "输出目标已更新，请先停止其他会话再选择通道。";
    }
    nativeTarget = event.detail;
    signature = "";
    pollInputs();
    const flydigi = M.isFlydigi(nativeTarget);
    const brand = flydigi ? "flydigi" : "betong";
    if (nativeDiagramBrand !== brand) {
      const host = el("testController");
      diagrams.get("native")?.remove();
      host.insertAdjacentHTML("beforeend", buildDiagram("native", brand));
      diagrams.set("native", host.lastElementChild);
      nativeDiagramBrand = brand;
      diagram();
    }
    const svg = diagrams.get("native");
    if (flydigi) {
      svg.setAttribute("aria-label", (nativeTarget?.name || "飞智 APEX 5") + "与按键高亮");
    } else {
      const image = svg.querySelector("image");
      const use = svg.querySelector("use");
      const art = M.productImage(nativeTarget, false);
      const positions = M.nativePositions(nativeTarget?.face);
      if (image && image.getAttribute("href") !== art) image.setAttribute("href", art);
      svg.setAttribute("aria-label", (nativeTarget?.name || "北通手柄") + "与按键高亮");
      use?.setAttribute("visibility", art.startsWith("/pad/") ? "hidden" : "visible");
      // The 706D uses the original photo and direction pad. All other faces
      // occupy the same rectangle as their calibrated button coordinates.
      if (image) {
        image.setAttribute("x", positions ? "47.5" : "81");
        image.setAttribute("y", positions ? "52.75" : "76");
        image.setAttribute("width", positions ? "805" : "738");
        image.setAttribute("height", positions ? "598.5" : "552");
      }
      for (const node of svg.querySelectorAll(".test-native-overlay [data-test-button]")) {
        const point = positions?.[node.dataset.testButton];
        if (!point) {
          node.removeAttribute("transform");
          continue;
        }
        const shape = node.firstElementChild;
        const x = shape.cx?.baseVal.value ?? shape.x.baseVal.value + shape.width.baseVal.value / 2;
        const y = shape.cy?.baseVal.value ?? shape.y.baseVal.value + shape.height.baseVal.value / 2;
        node.setAttribute("transform", "translate(" + (point[0]-x) + " " + (point[1]-y) + ")");
      }
      svg.querySelector(".test-native-extra")?.toggleAttribute("hidden", nativeTarget?.nativeButtons === false);
    }
    if (mode === "native") el("testModeLabel").textContent = flydigi ? "FLYDIGI · APEX 5" : "BEITONG · NATIVE";
    renderNativeMotors();
  });
  document.addEventListener("bth:session", event => {
    const active = activeSession(event.detail);
    if (nativeSessionActive !== active) clearPhysicalInput();
    if (nativeSessionActive !== active) signature = "";
    nativeSessionActive = active;
    renderNativeMotors();
  });
  document.querySelectorAll("[data-native-motor]").forEach(button => button.addEventListener("click", async () => {
    const issue = nativeMotorIssue();
    if (issue) { el("testNativeMotorHint").textContent = issue; return; }
    if (button.disabled || !nativeTarget) return;
    const target = nativeTarget, channel = Number(button.dataset.nativeMotor);
    el("testNativeMotorHint").textContent = `正在静音测试${button.textContent}，请感受两次短脉冲…`;
    try {
      await runMotorTest(target, channel);
      el("testNativeMotorHint").textContent = `${button.textContent}测试指令已完成，请根据实际手感确认。`;
    } catch (error) { el("testNativeMotorHint").textContent = error.message; }
  }));
  document.addEventListener("bth:motor-test", event => {
    nativeMotorBusy = !!event.detail;
    if (nativeMotorBusy) clearPhysicalInput();
    renderNativeMotors();
  });
  document.querySelectorAll("[data-test-rumble]").forEach(button => button.addEventListener("click", async () => {
    const pad = currentPad(), output = M.rumbleOutput(pad);
    const issue = browserRumbleIssue(pad);
    if (issue) { rumbleMessage = issue; render(pad); return; }
    if (button.disabled || !output || rumbling || nativeMotorBusy || (mode === "native" && nativeSessionActive)) return;
    const captured = selected; rumbling = true; lastOutput = output; render(pad);
    rumbleMessage = "正在测试…";
    try {
      const done = await M.playRumble(output, button.dataset.testRumble);
      if (captured === selected) rumbleMessage = done ? "震动指令已完成，请根据实际手感确认。" : "震动已中断。";
    } catch { if (captured === selected) rumbleMessage = "震动调用失败，浏览器或设备可能不支持。"; }
    finally { rumbling = false; lastOutput = null; }
  }));
  document.addEventListener("bth:route", sync);
  setInterval(pollInputs, 25);
  document.addEventListener("visibilitychange", sync);
  window.addEventListener("pagehide", () => { clearPhysicalInput(); stopRumble(); });
  window.addEventListener("gamepadconnected", () => { signature = ""; });
  window.addEventListener("gamepaddisconnected", event => {
    signature = ""; stopRumble();
    if (event.gamepad && M.key(event.gamepad) === selected) { selected = ""; reset(); }
  });
  for (const name of ["native", "dualsense"]) {
    if (name === "dualsense" && !document.documentElement.classList.contains("bridge-native")) continue;
    const host = el("testController");
    host.insertAdjacentHTML("beforeend", buildDiagram(name));
    const svg = host.lastElementChild;
    diagrams.set(name, svg);
    if (name === "dualsense") {
      const photo = svg.querySelector("image");
      photo.addEventListener("error", () => photo.setAttribute("href", "/ds5.png"), { once: true });
    }
  }
  diagram(); render(null);
}
