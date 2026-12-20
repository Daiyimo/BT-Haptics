// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request } from "./api.js";
import { runMotorTest } from "./events.js";
import * as M from "./gamepad-model.js";
import { activeSession, state } from "./state.js";

export function bindGamepadMonitor() {
  "use strict";
  const el = id => document.getElementById(id);
  const page = el("gamepad-test");
  let mode = "native", selected = "", signature = "", layout = "", frame = 0;
  let seen = new Set(), peaks = [0, 0], trails = [[], []], circles = [[], []];
  let rateStart = 0, samples = 0, lastPaint = 0, rumbling = false;
  let lastActuator = null;
  let rumbleMessage = "";
  let pressedSignature = null;
  let nativeTarget = null, nativeSessionActive = false, nativeMotorBusy = false;
  let keyRequest = null, physicalInput = null, physicalInputAt = 0, nativeKeyRetryAt = 0;
  let nativeSeen = 0, diagramSeen = 0, extraSeen = 0;
  const extras = el("testExtraButtons");
  let nativeKeyMessage = "正在读取物理按键。";

  const physicalDiagram = () => mode === "native" && !!nativeTarget?.nativeButtons;
  const canReadNativeKeys = () => physicalDiagram() && !page.hidden && !document.hidden && !nativeSessionActive && !nativeMotorBusy;
  const currentPhysicalInput = () => canReadNativeKeys() && performance.now() - physicalInputAt < 250 ? physicalInput : null;
  // Preserve face buttons already held before M. A face bit first seen with
  // M can be ambiguous on some firmware. Raw inspection is display-only.
  let heldFaces = 0;
  const rawCombo = el("testRawCombo");
  const nativeDiagramButtons = input => (input?.buttons ?? 0) &
    (input?.mask && !rawCombo.checked ? ~0x0f | heldFaces : -1);

  function clearPhysicalInput() {
    keyRequest?.abort();
    physicalInput = null;
    physicalInputAt = 0;
    heldFaces = 0;
    nativeKeyRetryAt = 0;
    nativeKeyMessage = "正在读取物理按键。";
  }

  function renderMultiKeys() {
    const panel = el("testMultiKeys");
    panel.hidden = mode !== "native" || nativeTarget?.nativeButtons === false;
    const input = currentPhysicalInput();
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
    el("testMultiKeyHint").textContent = !nativeTarget ? "在侧栏选择要读取物理按键的北通手柄。"
      : !nativeTarget.nativeButtons ? "所选型号尚未支持独立 M1–M6 物理输入。"
      : `${nativeTarget.name} · ${nativeTarget.details}。${nativeSessionActive ? "停止触觉或 DS 会话后可读取物理按键。" : nativeKeyMessage}`;
  }
  async function pollMultiKeys() {
    if (keyRequest || performance.now() < nativeKeyRetryAt || !canReadNativeKeys()) return;
    const target = nativeTarget;
    const controller = new AbortController();
    keyRequest = controller;
    try {
      const input = await request(`/api/test/buttons/${target.pid}?deviceId=${encodeURIComponent(target.id)}`,
        { cache: "no-store", signal: controller.signal, timeoutMs: 3000 });
      if (controller.signal.aborted) return;
      if (!currentPhysicalInput()) heldFaces = 0;
      physicalInput = input.available && input.deviceId === target.id && Number.isInteger(input.buttons) ? input : null;
      const faces = (physicalInput?.buttons ?? 0) & 0x0f;
      heldFaces = physicalInput?.mask ? heldFaces & faces : faces;
      physicalInputAt = performance.now();
      nativeKeyMessage = input.deviceId !== target.id ? "未收到当前手柄的物理按键。"
        : input.message || input.error || "物理按键接口不可用。";
      nativeKeyRetryAt = physicalInput ? 0 : physicalInputAt + 500;
      nativeSeen |= physicalInput?.mask ?? 0;
      diagramSeen |= nativeDiagramButtons(physicalInput);
      extraSeen |= physicalInput?.extraButtons ?? 0;
    } catch (error) {
      if (controller.signal.aborted) return;
      physicalInput = null;
      nativeKeyRetryAt = performance.now() + 500;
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
  function stopRumble() {
    try { const result = lastActuator?.reset?.(); result?.catch?.(() => {}); } catch { /* Disconnected actuator. */ }
    lastActuator = null;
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
  function buildDiagram(name) {
    const ds = name === "dualsense";
    const stick = (index, x, y, r = 38) => `<g class="test-svg-button test-stick" data-test-button="${index}"><circle cx="${x}" cy="${y}" r="${r}"/><circle class="test-stick-knob" data-stick="${index === 10 ? 0 : 1}" cx="${x}" cy="${y}" r="${r * .68}"/></g>`;
    const round = (index, x, y, text, r = 19) => `<g class="test-svg-button" data-test-button="${index}"><circle cx="${x}" cy="${y}" r="${r}"/><text x="${x}" y="${y + 5}">${text}</text></g>`;
    const rect = (index, x, y, w, h, text) => `<g class="test-svg-button" data-test-button="${index}"><rect x="${x}" y="${y}" width="${w}" height="${h}" rx="10"/><text x="${x + w / 2}" y="${y + h / 2 + 5}">${text}</text></g>`;
    const mkey = (index, x, y) => `<g class="test-native-mkey" data-mkey-overlay="${index}"><title>背部多功能键 M${index + 1}</title><rect x="${x}" y="${y}" width="52" height="30" rx="4"/><text x="${x + 26}" y="${y + 20}">M${index + 1}</text></g>`;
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
    if (selected && !list.some(pad => M.key(pad) === selected)) { selected = ""; stopRumble(); reset(); }
    if (!selected) {
      const matches = nativeTarget && mode === "native"
        ? list.filter(pad => /20bc/i.test(pad.id) && pad.id.toUpperCase().includes(nativeTarget.pid)) : [];
      if (matches.length === 1 && state.devices.filter(d => d.pid === nativeTarget.pid).length === 1) selected = M.key(matches[0]);
      // Chromium often exposes a single receiver only as "Xbox ... (XInput STANDARD GAMEPAD)".
      else if (list.length === 1 && (mode === "dualsense" || (!nativeTarget && /20bc|beitong|betop|北通/i.test(list[0].id))
        || (nativeTarget?.input && !nativeTarget.sessionAttached && state.devices.length === 1 && list[0].mapping === "standard" && /xinput|xbox\s*360/i.test(list[0].id) && !/vendor:/i.test(list[0].id))))
        selected = M.key(list[0]);
    }
    const select = el("testDeviceSelect"); select.replaceChildren();
    select.add(new Option(list.length ? "请选择要测试的手柄" : "尚未识别到设备", ""));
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
    const standard = pad?.mapping === "standard";
    const input = currentPhysicalInput();
    // Wait for the initial HID reply before interpreting a mapped M-button as ABXY.
    const mapped = standard && (!!input || !canReadNativeKeys() || physicalInputAt > 0 || nativeKeyRetryAt > 0);
    el("testController").classList.toggle("unmapped", !input && !standard);
    el("testLayoutHint").textContent = input ? (rawCombo.checked
      ? "显示原始组合键。与 M 同时出现的 ABXY 位可能来自固件联动。"
      : "图中 M1–M6 对应物理按键，下方「按键检查」显示映射结果。先按住 ABXY 再按 M 可核对组合键。")
      : mode === "dualsense" && standard ? "按下时对应位置亮起，绿色边框表示已测试。"
      : !pad ? "按一下手柄，或从「测试设备」选择手柄。" : mapped ? "图中显示所选手柄映射后的游戏输入，绿色边框表示已测试。M1–M6 需读取物理输入。"
      : standard ? "正在读取物理按键…"
      : "此设备未提供标准布局，请按 B 编号和原始轴值测试。";
    const shape = `${selected}:${pad?.mapping}:${pad?.buttons.length}`;
    if (shape !== layout) { layout = shape; buildButtons(pad); }
    el("testConnectionState").textContent = pad ? "手柄已连接" : "等待手柄输入";
    el("testDeviceName").textContent = (pad && M.displayName(pad, state.devices, pads().length)) || (pads().length ? "从右侧选择设备，按一下手柄确认对应关系。" : mode === "dualsense"
      ? "先启动 DualSense 兼容，再按一下手柄按键。此处仅检测 DualSense 设备。"
      : "按一下手柄让浏览器识别；若 DS 兼容正在运行，请先停止并等待实体手柄恢复。若被 Steam 隐藏，请检查 Steam Input。" );
    if (!navigator.getGamepads) el("testDeviceName").textContent = "当前浏览器不支持 Gamepad API，请使用最新版 Chrome / Edge。";
    el("testMapping").textContent = pad ? standard ? "标准布局" : "原始布局" : "—";
    const pressed = [];
    [...el("testButtons").children].forEach((node, i) => {
      const value = M.buttonValue(pad.buttons[i]), down = pad.buttons[i].pressed || value > .5;
      if (down) { seen.add(i); pressed.push(M.label(i, mode, standard)); }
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
    const physicalButtons = nativeDiagramButtons(input);
    diagrams.get(mode).querySelectorAll("[data-test-button], [data-callout]").forEach(node => {
      const i = Number(node.dataset.testButton ?? node.dataset.callout), bit = 1 << i;
      // The physical report omits Home. Never substitute mapped face buttons for a valid report.
      const button = mapped && (!input || i === 16) ? pad.buttons[i] : null;
      const down = !!(physicalButtons & bit) || !!button && (button.pressed || M.buttonValue(button) > .5);
      if (down) diagramSeen |= bit;
      node.classList.toggle("pressed", down);
      node.classList.toggle("tested", !!(diagramSeen & bit));
    });
    const axes = input?.axes ?? (standard ? pad.axes : null);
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
    const supportsRumble = typeof pad?.vibrationActuator?.playEffect === "function"
      && (!pad.vibrationActuator.effects || pad.vibrationActuator.effects.includes("dual-rumble"));
    document.querySelectorAll("[data-test-rumble]").forEach(button => { button.disabled = !supportsRumble || rumbling || nativeMotorBusy || (mode === "native" && nativeSessionActive); });
    el("testRumbleHint").textContent = mode === "native" && nativeSessionActive ? "请先停止当前会话再测试实体马达。" : rumbleMessage || (supportsRumble ? "点击测试普通双马达反馈。左/右对应低频/高频通道，实际位置取决于手柄；音频触觉可能覆盖测试震动。" : pad ? "此设备或浏览器未提供普通双马达震动接口。" : "连接后检查浏览器是否支持震动。");
  }
  function renderNativeMotors() {
    document.querySelectorAll("[data-test-mode]").forEach(button => { button.disabled = nativeMotorBusy; });
    el("testNativeMotorPanel").hidden = mode !== "native" || nativeTarget?.direct === false;
    el("testNativeTarget").textContent = nativeTarget ? `输出目标：${nativeTarget.name} · ${nativeTarget.details}` : "输出目标：请先在侧栏选择北通设备";
    document.querySelectorAll("[data-native-motor]").forEach(button => {
      const channel = Number(button.dataset.nativeMotor);
      const supported = !!nativeTarget?.nativeRhythm && (channel < 2 ? nativeTarget.shoulders : nativeTarget.direct);
      const ready = nativeTarget?.access === "ready" && !nativeTarget.sessionAttached;
      button.hidden = channel < 2 && nativeTarget?.shoulders === false;
      button.disabled = !supported || !ready || nativeSessionActive || nativeMotorBusy || rumbling;
      button.title = !supported ? "所选设备的此通道不可用" : nativeSessionActive ? "请先停止当前会话"
        : !ready ? "控制接口尚未就绪，请重新检测手柄" : "直接向手柄发送短脉冲，不播放声音";
    });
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
    if (now - lastPaint >= 30) { render(pad); lastPaint = now; }
    frame = requestAnimationFrame(tick);
  }
  function sync() {
    if (frame) cancelAnimationFrame(frame);
    frame = 0; samples = 0; rateStart = 0;
    if (!page.hidden && !document.hidden) frame = requestAnimationFrame(tick);
    else {
      clearPhysicalInput();
      stopRumble();
    }
  }
  document.querySelectorAll("[data-test-mode]").forEach(button => button.addEventListener("click", () => {
    if (!diagrams.has(button.dataset.testMode)) return;
    stopRumble(); clearPhysicalInput(); mode = button.dataset.testMode; selected = ""; signature = ""; reset(); diagram();
    document.querySelectorAll("[data-test-mode]").forEach(item => item.setAttribute("aria-pressed", String(item === button)));
    el("testModeLabel").textContent = mode === "dualsense" ? "DUALSENSE · COMPATIBILITY" : "BEITONG · NATIVE";
    el("testModeHint").textContent = mode === "dualsense" ? "先在触觉调节页启动 DS 兼容，再测试虚拟手柄输入。若同时连接了实体 DualSense，请按设备列表选择并按键确认；浏览器无法区分同型号的实体与虚拟手柄。"
      : "在侧栏选择北通手柄以读取物理按键。标准接口可能显示为 Xbox / XInput，可在下方选择要检查的游戏输入设备。";
    updateDevices(); render(currentPad());
  }));
  el("testDeviceSelect").addEventListener("change", event => { stopRumble(); selected = event.target.value; reset(); render(currentPad()); });
  el("dsLiveTest").addEventListener("click", () => document.querySelector('[data-test-mode="dualsense"]').click());
  el("testReset").addEventListener("click", () => { reset(); render(currentPad()); });
  document.addEventListener("bth:device", event => {
    if (nativeTarget?.id !== event.detail?.id) {
      rawCombo.checked = false;
      clearPhysicalInput();
      if (mode === "native") {
        stopRumble();
        selected = "";
        signature = "";
        reset();
      }
      el("testNativeMotorHint").textContent = "输出目标已更新，请先停止其他会话再选择通道。";
    }
    nativeTarget = event.detail;
    const svg = diagrams.get("native");
    const image = svg.querySelector("image");
    const illustrated = /^pad\/[0-9A-F]{4}\.svg$/.test(nativeTarget?.art);
    const art = illustrated ? "/" + nativeTarget.art : "/kunpeng706d.png";
    if (image.getAttribute("href") !== art) image.setAttribute("href", art);
    svg.querySelector("use").setAttribute("visibility", illustrated ? "hidden" : "visible");
    svg.querySelector(".test-native-extra").toggleAttribute("hidden", nativeTarget?.nativeButtons === false);
    renderNativeMotors();
  });
  document.addEventListener("bth:session", event => {
    const active = activeSession(event.detail);
    if (nativeSessionActive !== active) clearPhysicalInput();
    nativeSessionActive = active;
    renderNativeMotors();
  });
  document.querySelectorAll("[data-native-motor]").forEach(button => button.addEventListener("click", async () => {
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
    const pad = currentPad(), actuator = pad?.vibrationActuator;
    if (!actuator?.playEffect || rumbling || nativeMotorBusy || (mode === "native" && nativeSessionActive)) return;
    const captured = selected; rumbling = true; lastActuator = actuator; render(pad);
    rumbleMessage = "正在测试…";
    try {
      const side = button.dataset.testRumble;
      const result = await actuator.playEffect("dual-rumble", { startDelay: 0, duration: 400, strongMagnitude: side === "right" ? 0 : .5, weakMagnitude: side === "left" ? 0 : .5 });
      if (captured === selected) rumbleMessage = result === "complete" ? "震动指令已完成，请根据实际手感确认。" : "震动已中断。";
    } catch { if (captured === selected) rumbleMessage = "震动调用失败，浏览器或设备可能不支持。"; }
    finally { rumbling = false; }
  }));
  document.addEventListener("bth:route", sync);
  setInterval(pollMultiKeys, 50);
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
