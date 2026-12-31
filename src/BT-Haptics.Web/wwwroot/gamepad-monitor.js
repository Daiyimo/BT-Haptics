// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request } from "./api.js";
import { runMotorTest } from "./events.js";
import { sourceModeMotorIssue } from "./source-modes.js";
import { selectDevice } from "./workspace.js";
import * as M from "./gamepad-model.js";
import { activeSession, state } from "./state.js";
import { audioRoute, capabilityControls, mappedInput as mappedInputEvidence } from "./hardware-capabilities.js";

export function bindGamepadMonitor() {
  const softwarePanel=document.getElementById("flydigiDsSoftwarePanel");
  if(softwarePanel){
    softwarePanel.hidden=!document.documentElement.classList.contains("bridge-native");
    const button=document.getElementById("flydigiDsSoftwareCheck"),result=document.getElementById("flydigiDsSoftwareResult");
    button.addEventListener("click",async()=>{
      if(button.disabled)return;button.disabled=true;result.textContent="正在执行合成输入/反馈回环……";
      try{
        const r=await request("/api/test/flydigi-ds-software",{method:"POST",body:"{}",timeoutMs:16000});
        result.textContent=r.softwareValidated&&r.deviceTouched===false&&r.virtualDeviceAttached===false?`软件通过：${r.exactInputStages}段输入、独立反馈及归零；真实DS设备、独立LT/RT、机械扳机仍未验收。`:"软件自检未通过。";
      }catch(e){result.textContent=e.message;}finally{button.disabled=false;}
    });
  }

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
  let nativeDiagramKind = "preview";
  let keyRequest = null, physicalInput = null, physicalInputAt = 0, nativeKeyRetryAt = 0, physicalKeyState = "waiting";
  let gameRequest = null, gameInput = null, gameInputAt = 0, gameRetryAt = 0;
  let gameMappedSample = null, gameInputSource = null, gameInputState = "waiting", gameInputMessage = "";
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

  const physicalDiagram = () => mode === "native" && !!nativeTarget?.nativeButtons &&
    M.physicalBinding(nativeTarget).mode !== "observation";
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
    keyRequest = null;
    gameRequest?.abort();
    gameRequest = null;
    gameInput = null;
    gameMappedSample = null;
    diagramSeen = 0;
    gameInputSource = null;
    gameInputState = "waiting";
    gameInputMessage = "";
    gameRetryAt = 0;
    physicalInput = null;
    physicalInputAt = 0;
    physicalKeyState = "waiting";
    heldFaces = mappedFromM = heldBeforeM = 0;
    nativeKeyRetryAt = 0;
    nativeKeyMessage = "正在读取物理按键。";
  }
  function clearGameInput() {
    gameRequest?.abort();
    gameRequest = null;
    gameInput = null;
    gameInputAt = 0;
    gameMappedSample = null;
    diagramSeen = 0;
    gameInputSource = null;
    gameInputState = "waiting";
    gameInputMessage = "";
    gameRetryAt = 0;
  }
  const mappedTargetEvidence = target => M.isFlydigi(target) && target?.mappedPhysicalBindingVerified === true
    ? mappedInputEvidence(target) : null;
  function interfaceGroupFor(target) {
    const mapped = mappedTargetEvidence(target);
    if (mapped?.interfaceGroup) return mapped.interfaceGroup;
    const diagnostic = target?.flydigiDiagnostics?.interfaceGroup;
    return typeof diagnostic === "string" && /^IG_0[0-9A-F]$/.test(diagnostic)
      ? diagnostic : "HID";
  }
  function interfaceGroupLabel(target) {
    const group = interfaceGroupFor(target);
    return group === "HID" ? "HID 映射" : `${group} HID 映射`;
  }
  const mappedIdentityKey = target => JSON.stringify([
    target?.id, target?.containerId, target?.mappedPhysicalBindingVerified,
    target?.mappedInput ?? null, target?.hardwareCapabilities?.mappedInput ?? null
  ]);
  function mappedTiming(report, requestStartedAt, receivedAt) {
    // Server age is measured when the response is built. Anchoring to request
    // start is conservative: round-trip latency cannot extend freshness.
    const sampleAt = requestStartedAt - report.lastValidAgeMs;
    const fresh = receivedAt - sampleAt < PHYSICAL_FRESH_MS;
    const retryAfter = Math.max(16, report.retryAfterMs ?? KEY_RETRY_DEFAULT_MS);
    return { sampleAt, fresh, retryAt: Math.max(receivedAt, requestStartedAt + retryAfter) };
  }
  function mappedStateText(state, group = "HID") {
    return state === "valid" ? `${group} 按键输入已更新（只读）`
      : state === "waiting" ? `${group} 等待控制器样本`
      : state === "busy" ? `${group} 只读读取忙`
      : state === "timeout" ? `${group} 读取超时`
      : state === "disconnected" ? `${group} 已断开`
      : state === "invalid" ? `${group} 映射或报告无效`
      : state === "stale" ? `${group} 样本已过期` : `${group} 等待只读样本`;
  }

  function renderMultiKeys() {
    const panel = el("testMultiKeys");
    const nativeButtonsSupported = physicalDiagram() && M.isKnownBeitong(nativeTarget) && nativeTarget?.nativeButtons === true;
    panel.hidden = mode !== "native" || !nativeButtonsSupported;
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
    el("testMultiKeyHint").textContent = mode !== "native"
      ? "DualSense 兼容测试使用独立标准布局，不读取北通或飞智原生按键。"
      : !nativeTarget ? "在侧栏选择手柄以查看输入；未识别型号不读取物理按键。"
        : M.isFlydigi(nativeTarget) ? (mappedTargetEvidence(nativeTarget)
          ? `飞智 APEX 5 不读取厂商扩展 M 键；${interfaceGroupFor(nativeTarget)} 固件映射只读样本在下方「按键检查」单独显示。`
          : `飞智 APEX 5 当前未绑定 ${interfaceGroupLabel(nativeTarget)}，仅显示标准 XInput 观察。`)
        : !M.isKnownBeitong(nativeTarget) ? "未识别型号仅显示 XInput 输入，不读取物理按键。"
        : !nativeTarget.nativeButtons ? "所选型号尚未支持独立 M1–M6 物理输入。"
        : `${nativeTarget.name} · ${nativeTarget.details}。${nativeSessionActive ? "停止触觉或 DS 会话后可读取物理按键。" : stateMessage}`;
  }
  async function pollGameInput() {
    if (mode !== "native" || !nativeTarget || selected || page.hidden || document.hidden ||
        nativeSessionActive || nativeMotorBusy || nativeTarget.sessionAttached ||
        (nativeTarget.input !== true && !mappedTargetEvidence(nativeTarget)) ||
        gameRequest || performance.now() < gameRetryAt ||
        (!mappedTargetEvidence(nativeTarget) &&
          state.devices.filter(d => d.pid === nativeTarget.pid).length !== 1)) return;
    const target = nativeTarget;
    const mappedMode = !!mappedTargetEvidence(target);
    const group = mappedMode ? interfaceGroupFor(target) : "HID";
    const identity = mappedIdentityKey(target);
    const controller = gameRequest = new AbortController();
    const requestStartedAt = performance.now();
    try {
      const report = await request("/api/test/input/" + target.pid + "?deviceId=" + encodeURIComponent(target.id),
        { cache:"no-store", signal:controller.signal, timeoutMs:800 });
      if (controller.signal.aborted || target.id !== nativeTarget?.id ||
          mappedIdentityKey(nativeTarget) !== identity || selected) return;
      const receivedAt = performance.now();
      const mappedSource = report?.source === "ig00-hid-mapped";
      if (mappedSource || mappedMode) {
        const sample = mappedMode ? M.mappedInputReport(report, target.id, group) : null;
        const status = mappedMode ? M.mappedInputStatus(report, target.id, group) : null;
        gameInputSource = "mapped";
        if (sample) {
          const timing = mappedTiming(sample, requestStartedAt, receivedAt);
          gameRetryAt = timing.retryAt;
          if (timing.fresh) {
            const sameSequence = sample.sampleSequence != null &&
              sample.sampleSequence === gameMappedSample?.sampleSequence;
            gameInput = M.reportPad({ ...sample, available: true }, target.name);
            gameInputAt = sameSequence ? Math.min(gameInputAt, timing.sampleAt) : timing.sampleAt;
            gameMappedSample = sample;
            gameInputState = "valid";
            gameInputMessage = sample.message;
          } else {
            gameInput = null;
            gameInputAt = 0;
            gameMappedSample = null;
            gameInputState = "stale";
            gameInputMessage = `${group} 只读样本已过期，等待新鲜样本。`;
          }
        } else if (status) {
          gameInput = null;
          gameInputAt = 0;
          gameMappedSample = null;
          gameInputState = status.state;
          gameInputMessage = status.message;
          gameRetryAt = receivedAt + Math.max(KEY_RETRY_MIN_MS, status.retryAfterMs);
        } else {
          gameInput = null;
          gameInputAt = 0;
          gameMappedSample = null;
          gameInputState = "invalid";
          gameInputMessage = `${group} 映射样本或状态 DTO 无效，已丢弃。`;
          gameRetryAt = receivedAt + KEY_RETRY_DEFAULT_MS;
        }
      } else {
        gameMappedSample = null;
        gameInputSource = "xinput-observation";
        gameInput = report?.deviceId === target.id ? M.reportPad(report, target.name) : null;
        gameInputAt = receivedAt;
        gameInputState = gameInput ? "valid" : "waiting";
        gameInputMessage = "";
        gameRetryAt = gameInput ? 0 : gameInputAt + 120;
      }
    } catch {
      if (!controller.signal.aborted) {
        gameInput = null;
        gameMappedSample = null;
        gameInputSource = null;
        gameInputState = "busy";
        gameInputMessage = mappedMode
          ? `${group} 只读输入请求中断，请检查服务与手柄连接。`
          : "输入请求中断，请检查服务与手柄连接。";
        gameRetryAt = performance.now() + 250;
      }
    } finally {
      if (gameRequest === controller) gameRequest = null;
    }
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
    } finally {
      if (keyRequest === controller) keyRequest = null;
    }
  }

  function pads() {
    try { return M.candidates(navigator.getGamepads?.() || [], mode); }
    catch { return []; }
  }
  // A generic Xbox/XInput alias can be used only when it carries no explicit
  // vendor/product identity. Any explicit VID/PID or brand conflict must be
  // resolved by M.matchesProduct, never by this fallback.
  function isGenericXInputPad(pad) {
    if (!pad || pad.mapping !== "standard") return false;
    const id = String(pad.id || "");
    if (!/xinput|xbox/i.test(id)) return false;
    if (/(?:^|[^0-9a-z])(?:vid|pid|vendor|product)(?:[^0-9a-z]|$)/i.test(id)) return false;
    if (/(?:^|[^0-9a-f])[0-9a-f]{4}\s*[:&-]\s*[0-9a-f]{4}(?![0-9a-f])/i.test(id)) return false;
    return !/(?:20bc|37d7|045e|054c|beitong|betop|北通|flydigi|飞智|dualsense|playstation|sony)/i.test(id);
  }
  function canUseGenericXInputTarget(target, observationOnly = false) {
    if (mode !== "native" || !target) return false;
    const current = state.devices.find(device => device.id === target.id);
    // Read-only browser observation may continue for the unique selected
    // Beitong audio/telemetry owner, but never infer an alias for a virtual
    // DualSense session or authorize a motor call from this exception.
    const audioOwner = observationOnly && nativeSessionActive &&
      state.activeDevice?.id === current?.id && /^Rust · /.test(state.session?.engine || "");
    return !!current && current.id === state.selectedId &&
      state.devices.length === 1 && state.devices[0].id === current.id &&
      state.devices.filter(device => device.pid === current.pid).length === 1 &&
      M.isKnownBeitong(current) && !M.isFlydigi(current) &&
      current.input === true && ((!current.sessionAttached && !nativeSessionActive) || audioOwner) &&
      current.access !== "readonly" && current.candidate !== true &&
      current.outputVerified !== false && current.verified !== false &&
      M.physicalBinding(current).mode !== "observation";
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
    return nativeTarget && nativeTarget.id === state.selectedId &&
      state.devices.some(device => device.id === nativeTarget.id) ? nativeTarget : null;
  }
  function nativeMotorIssue() {
    if (mode !== "native") return "";
    const target = currentNativeTarget();
    if (!target) return "测试目标已切换，请等待当前设备配置加载后再测试震动。";
    if (M.isFlydigi(target) || target.access === "readonly" || target.candidate === true || target.outputVerified === false)
      return "候选只读设备尚未完成物理绑定，禁止应用马达输出。";
    return sourceIssueFor(target.id);
  }
  function matchingDevices(pad) {
    return pad ? state.devices.filter(device => M.matchesProduct(pad, device)) : [];
  }
  function browserRumbleIssue(pad) {
    if (mode !== "native") return "";
    if (!pad) {
      // A disconnect clears the selected browser pad before the browser
      // necessarily removes its alias. Keep the explicit identity warning.
      return pads().length && !state.devices.some(device => device.id === state.selectedId)
        ? "无法确认浏览器震动目标是哪一台已选设备，暂不发送测试震动。" : "";
    }
    const matches = matchingDevices(pad);
    if (matches.length > 1) {
      const issue = matches.map(device => sourceIssueFor(device.id)).find(Boolean);
      return issue || "无法确认浏览器震动目标是哪一台同型号手柄，暂不发送测试震动。";
    }
    let target = matches.length === 1 ? matches[0] : null;
    if (!target && selectedTargetId && isGenericXInputPad(pad)) {
      const candidate = state.devices.find(device => device.id === selectedTargetId) || null;
      if (candidate && canUseGenericXInputTarget(candidate)) target = candidate;
    }
    if (!target || target.id !== state.selectedId || !state.devices.some(device => device.id === target.id))
      return "无法确认浏览器震动目标是哪一台已选设备，暂不发送测试震动。";
    // The browser exposes only an XInput alias. It cannot prove the physical
    // container or unique slot of an APEX 5, so browser rumble always fails
    // closed for Flydigi and for any unverified/candidate target.
    if (M.isFlydigi(target))
      return "浏览器无法验证飞智 APEX 5 的物理容器与唯一 XInput 槽位；不通过浏览器发送震动。请使用本机身份验证后的双握把音频会话。";
    if (target.access === "readonly" || target.candidate === true || target.outputVerified === false || target.input !== true || target.sessionAttached === true)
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
  function buildDiagram(name) {
    const ds = name === "dualsense";
    const stick = (index, x, y, r = 38) => `<g class="test-svg-button test-stick" data-test-button="${index}"><circle cx="${x}" cy="${y}" r="${r}"/><circle class="test-stick-knob" data-stick="${index === 10 ? 0 : 1}" cx="${x}" cy="${y}" r="${r * .68}"/></g>`;
    const round = (index, x, y, text, r = 19) => `<g class="test-svg-button" data-test-button="${index}"><circle cx="${x}" cy="${y}" r="${r}"/><text x="${x}" y="${y + 5}">${text}</text></g>`;
    const rect = (index, x, y, w, h, text, angle = 0) => {
      const cx = x + w / 2, cy = y + h / 2;
      const rotate = angle ? ` transform="rotate(${angle} ${cx} ${cy})"` : "";
      return `<g class="test-svg-button" data-test-button="${index}"><rect x="${x}" y="${y}" width="${w}" height="${h}" rx="10"${rotate}/><text x="${cx}" y="${cy + 5}"${rotate}>${text}</text></g>`;
    };
    const mkey = (index, x, y) => `<g class="test-native-mkey" data-mkey-overlay="${index}"><title>背部多功能键 M${index + 1}</title><rect x="${x}" y="${y}" width="52" height="30" rx="4"/><text x="${x + 26}" y="${y + 20}">M${index + 1}</text></g>`;
    if (!ds) {
      // One stable native-test diagram. Its initial state is the original
      // KP70C/706D preview; artwork, geometry and visibility are updated in
      // place when the physical target or browser-only input changes.
      const L = M.APEX5_LAYOUT;
      const P = M.nativeArt(null);
      const at = index => P.positions[index];
      const sh = P.shoulders;
      return `<svg class="test-native-art test-beitong-art test-preview-art" viewBox="${L.viewBox}" role="img" aria-label="${P.label}">
        <image href="${P.src}" x="${P.x}" y="${P.y}" width="${P.width}" height="${P.height}"/>
        <use href="#kp70-dpad" x="${P.x}" y="${P.y}" visibility="visible"/>
        <g class="test-native-overlay">
          ${stick(10,at(10)[0],at(10)[1],L.leftStick.r)}${stick(11,at(11)[0],at(11)[1],L.rightStick.r)}
          ${round(0,at(0)[0],at(0)[1],"A",L.face.a.r)}${round(1,at(1)[0],at(1)[1],"B",L.face.b.r)}${round(2,at(2)[0],at(2)[1],"X",L.face.x.r)}${round(3,at(3)[0],at(3)[1],"Y",L.face.y.r)}
          ${rect(8,at(8)[0]-L.center.view.w/2,at(8)[1]-L.center.view.h/2,L.center.view.w,L.center.view.h,"View")}${rect(9,at(9)[0]-L.center.menu.w/2,at(9)[1]-L.center.menu.h/2,L.center.menu.w,L.center.menu.h,"Menu")}${rect(16,at(16)[0]-L.center.home.w/2,at(16)[1]-L.center.home.h/2,L.center.home.w,L.center.home.h,"")}
          ${round(12,at(12)[0],at(12)[1],"↑",L.dpad.up.r)}${round(13,at(13)[0],at(13)[1],"↓",L.dpad.down.r)}${round(14,at(14)[0],at(14)[1],"←",L.dpad.left.r)}${round(15,at(15)[0],at(15)[1],"→",L.dpad.right.r)}
        </g>
        <g class="test-native-shoulders">${rect(6,sh[6].x,sh[6].y,sh[6].w,sh[6].h,"LT")}${rect(7,sh[7].x,sh[7].y,sh[7].w,sh[7].h,"RT")}${rect(4,sh[4].x,sh[4].y,sh[4].w,sh[4].h,"LB")}${rect(5,sh[5].x,sh[5].y,sh[5].w,sh[5].h,"RB")}</g>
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
  function padBoundToNativeTarget(pad) {
    if (!pad || !nativeTarget) return false;
    if (selectedTargetId && selectedTargetId === nativeTarget.id) return true;
    const matches = state.devices.filter(device => M.matchesProduct(pad, device));
    return matches.length === 1 && matches[0].id === nativeTarget.id;
  }
  function neutralObservationActive() {
    return mode === "native" && nativeDiagramKind === "neutral" &&
      (!nativeTarget || (!!selected && !padBoundToNativeTarget(currentPad())));
  }
  function explicitApex5Observation() {
    if (mode !== "native" || !selected) return false;
    const target = currentNativeTarget();
    const pad = currentPad();
    return !!target && M.isApex5(target) && pad?.mapping === "standard";
  }
  function localApex5Available() {
    return document.documentElement?.classList?.contains?.("local-apex5-art") === true;
  }
  function nativeArtworkForCurrent() {
    if (mode !== "native") return M.nativeArt(nativeTarget, localApex5Available());
    const list = pads();
    const selectedPad = list.find(pad => M.key(pad) === selected) || null;
    if (selectedPad && !padBoundToNativeTarget(selectedPad))
      return M.isApex5(currentNativeTarget()) && selectedPad.mapping === "standard"
        ? M.nativeArt(currentNativeTarget(), localApex5Available())
        : M.nativeArt({ brand: "unknown", name: "未知浏览器输入" });
    if (!nativeTarget) {
      const browserOnlyUnknown = list.some(pad =>
        !state.devices.some(device => M.matchesProduct(pad, device)));
      return browserOnlyUnknown
        ? M.nativeArt({ brand: "unknown", name: "未知浏览器输入" })
        : M.nativeArt(null);
    }
    return M.nativeArt(nativeTarget, localApex5Available());
  }
  let testArtNotice = null;
  function applyNativeArtwork() {
    const art = nativeArtworkForCurrent();
    nativeDiagramKind = art.kind;
    if (art.kind === "neutral" || art.kind === "preview") diagramSeen = 0;
    const svg = diagrams.get("native");
    if (!svg) return;
    svg.setAttribute("aria-label", art.label);
    svg.classList.toggle("test-neutral-art", art.kind === "neutral");
    svg.classList.toggle("test-flydigi-art", art.kind === "apex5" || art.kind === "apex5-local");
    svg.classList.toggle("test-local-apex5-art", art.kind === "apex5-local");
    svg.classList.toggle("test-beitong-art", art.kind === "beitong" || art.kind === "preview");
    svg.classList.toggle("test-preview-art", art.kind === "preview");
    let image = svg.querySelector("image");
    const use = svg.querySelector("use");
    // Keep the SVG and calibrated button nodes stable, replacing only its
    // image on a URL change. A late error on a detached old image cannot
    // invalidate the new model's picture or button overlays.
    if (image && (image.dataset.modelUrl ?? image.getAttribute("href") ?? "") !== (art.src || "")) {
      const replacement = image.cloneNode(false);
      replacement.removeAttribute("href");
      svg.replaceChild(replacement, image);
      image = replacement;
    }
    if (image && image.dataset.modelUrl !== (art.src || "")) { image.dataset.modelUrl = art.src || ""; delete image.dataset.failedArt; }
    const failed = !!art.src && image?.dataset?.failedArt === art.src;
    if (image) {
      image.onerror = () => {
        if (svg.querySelector("image") === image && art.src && image.getAttribute("href") === art.src) { image.dataset.failedArt = art.src; applyNativeArtwork(); }
      };
      if (!art.src || failed) image.removeAttribute?.("href");
      else if (image.getAttribute("href") !== art.src) image.setAttribute("href", art.src);
      image.setAttribute("x", String(art.x));
      image.setAttribute("y", String(art.y));
      image.setAttribute("width", String(art.width));
      image.setAttribute("height", String(art.height));
      if (art.kind === "neutral") image.setAttribute("preserveAspectRatio", "xMidYMid meet");
      else image.removeAttribute?.("preserveAspectRatio");
    }
    const unavailable = !art.src || failed;
    if (!testArtNotice) {
      testArtNotice = document.createElement("p");
      testArtNotice.id = "testModelArtIssue";
      testArtNotice.className = "model-art-notice";
      testArtNotice.setAttribute("role", "status");
      el("testController").prepend(testArtNotice);
    }
    const issueText = unavailable && mode === "native" ? (failed ? "型号图片加载失败，不显示手柄图。" : art.label) : "";
    if (testArtNotice.textContent !== issueText) testArtNotice.textContent = issueText;
    testArtNotice.hidden = !issueText;
    svg.classList.toggle("test-no-art", unavailable);
    use?.setAttribute("visibility", (!unavailable && art.useDpad) ? "visible" : "hidden");
    use?.toggleAttribute?.("hidden", unavailable || !art.useDpad);
    svg.querySelector(".test-native-overlay")?.toggleAttribute?.("hidden", unavailable || art.kind === "neutral");
    svg.querySelector(".test-native-shoulders")?.toggleAttribute?.("hidden", unavailable || art.kind === "neutral");
    const hideExtra = unavailable || art.kind === "neutral" || art.kind === "apex5" || art.kind === "apex5-local" ||
      (art.kind === "beitong" && nativeTarget?.nativeButtons === false);
    svg.querySelector(".test-native-extra")?.toggleAttribute?.("hidden", hideExtra);
    const hidden = new Set(art.hiddenButtons || []);
    for (const node of svg.querySelectorAll(".test-native-overlay [data-test-button]")) {
      const index = Number(node.dataset.testButton);
      const shape = node.firstElementChild;
      const spec = art.shapes?.[index];
      const point = art.positions?.[index];
      node.toggleAttribute?.("hidden", hidden.has(index));
      node.setAttribute("transform", "translate(0 0)");
      if (!spec || !shape || !point) continue;
      const text = node.querySelector?.("text");
      if (spec.kind === "circle") {
        for (const child of node.children || []) {
          if (String(child.tagName).toUpperCase() !== "CIRCLE") continue;
          const knob = child.classList?.contains("test-stick-knob");
          child.setAttribute?.("cx", String(point[0]));
          child.setAttribute?.("cy", String(point[1]));
          child.setAttribute?.("r", String(spec.r * (knob ? .68 : 1)));
        }
        text?.setAttribute?.("x", String(point[0]));
        text?.setAttribute?.("y", String(point[1] + 5));
        text?.removeAttribute?.("transform");
        continue;
      }
      const cx = point[0], cy = point[1];
      shape.setAttribute?.("x", String(cx - spec.w / 2));
      shape.setAttribute?.("y", String(cy - spec.h / 2));
      shape.setAttribute?.("width", String(spec.w));
      shape.setAttribute?.("height", String(spec.h));
      text?.setAttribute?.("x", String(cx));
      text?.setAttribute?.("y", String(cy + 5));
      const angle = art.angles?.[index] ?? 0;
      if (angle) {
        shape.setAttribute?.("transform", `rotate(${angle} ${cx} ${cy})`);
        text?.setAttribute?.("transform", `rotate(${angle} ${cx} ${cy})`);
      } else {
        shape.removeAttribute?.("transform");
        text?.removeAttribute?.("transform");
      }
    }
    for (const node of svg.querySelectorAll(".test-native-shoulders [data-test-button]")) {
      const index = Number(node.dataset.testButton);
      node.toggleAttribute?.("hidden", hidden.has(index));
      const rect = art.shoulders?.[index];
      const shape = node.firstElementChild;
      if (!rect || !shape) continue;
      shape.setAttribute?.("x", String(rect.x));
      shape.setAttribute?.("y", String(rect.y));
      shape.setAttribute?.("width", String(rect.w));
      shape.setAttribute?.("height", String(rect.h));
      node.querySelector?.("text")?.setAttribute?.("x", String(rect.x + rect.w / 2));
      node.querySelector?.("text")?.setAttribute?.("y", String(rect.y + rect.h / 2 + 5));
    }
  }
  function updateDevices() {
    const list = pads();
    const nextSignature = mode + nativeSessionActive + (state.activeDevice?.id || "") + (state.session?.engine || "") + state.devices.map(d => d.id + d.input).join() + list.map(pad => `${M.key(pad)}:${pad.mapping}:${pad.buttons.length}:${pad.axes.length}`).join("|");
    if (nextSignature === signature) return;
    signature = nextSignature;
    if (selected && !list.some(pad => M.key(pad) === selected)) {
      selected = ""; selectedTargetId = ""; stopRumble(); clearGameInput(); reset();
    }
    if (mode === "native" && selectedTargetId && isGenericXInputPad(list.find(pad => M.key(pad) === selected)) &&
        !canUseGenericXInputTarget(nativeTarget, true)) {
      selected = ""; selectedTargetId = ""; stopRumble(); clearGameInput(); reset();
    }
    if (!selected) {
      const matches = nativeTarget && mode === "native"
        ? list.filter(pad => M.matchesProduct(pad, nativeTarget)) : [];
      if (matches.length === 1 && state.devices.filter(d => d.pid === nativeTarget.pid).length === 1) {
        selected = M.key(matches[0]);
        selectedTargetId = nativeTarget.id;
      }
      // Chromium often exposes a single receiver only as "Xbox ... (XInput STANDARD GAMEPAD)".
      // Never bind a browser alias without an authoritative physical target.
      else if (list.length === 1 && (mode === "dualsense"
        || (isGenericXInputPad(list[0]) && canUseGenericXInputTarget(nativeTarget, true)))) {
        selected = M.key(list[0]);
        selectedTargetId = mode === "native" ? (nativeTarget?.id || "") : "";
      }
    }
    if (selectedTargetId && (selectedTargetId !== state.selectedId
        || !state.devices.some(device => device.id === selectedTargetId))) {
      selectedTargetId = "";
    }
    if (selected || !nativeTarget ||
        (state.devices.filter(d => d.pid === nativeTarget.pid).length !== 1 &&
          !mappedTargetEvidence(nativeTarget))) {
      if (gameRequest || gameInput || gameMappedSample) clearGameInput();
    }
    const select = el("testDeviceSelect"); select.replaceChildren();
    const direct = mode === "native" && nativeTarget && !nativeSessionActive;
    const directLabel = mode === "native" && M.isFlydigi(nativeTarget)
      ? mappedTargetEvidence(nativeTarget) ? `本机 ${interfaceGroupFor(nativeTarget)} 只读（固件映射）` : "本机 XInput 观察（未绑定）"
      : "本机输入";
    select.add(new Option(direct ? nativeTarget.name + " · " + directLabel : list.length ? "请选择要测试的手柄" : "尚未识别到设备", ""));
    for (const pad of list) select.add(new Option(`${pad.index + 1} · ${M.displayName(pad, state.devices, list.length)}`, M.key(pad)));
    select.value = selected;
    applyNativeArtwork();
    updateModeLabels();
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
    const nativeMode = mode === "native";
    const flydigiTarget = nativeMode && M.isFlydigi(nativeTarget);
    const observationOnly = nativeMode && M.physicalBinding(nativeTarget).mode === "observation";
    const previewMode = nativeMode && nativeDiagramKind === "preview";
    const neutralObservation = nativeMode && neutralObservationActive();
    const apex5BrowserObservation = nativeMode && explicitApex5Observation();
    const unboundBrowser = nativeMode && !!selected && !padBoundToNativeTarget(currentPad()) &&
      !apex5BrowserObservation;
    const mappedMode = flydigiTarget && !!mappedTargetEvidence(nativeTarget);
    const mappedGroup = flydigiTarget ? interfaceGroupFor(nativeTarget) : "HID";
    const keyState = input ? "valid" : physicalKeyState === "valid" ? "stale" : physicalKeyState;
    const keyStateText = input ? "" : keyState === "stale" ? "物理按键数据已过期，等待重新读取。" : nativeKeyMessage;
    const local = !pad && !selected && mode === "native" &&
      (nativeTarget?.input === true || mappedMode) && !nativeSessionActive;
    const mappedReadOnly = mappedMode && !selected;
    const sampleAge = performance.now() - gameInputAt;
    const mappedFresh = mappedMode && local && !nativeMotorBusy && gameInputSource === "mapped" &&
      !!gameMappedSample && !!gameInput && sampleAge < PHYSICAL_FRESH_MS;
    const mappedEffectiveState = mappedFresh ? "valid"
      : gameInputState === "valid" ? "stale" : gameInputState;
    const mappedMessage = mappedEffectiveState === "stale"
      ? `${mappedGroup} 只读样本已过期，等待新鲜样本。` : gameInputMessage;
    // A mapped target that is no longer backed by a fresh matching sample must
    // not retain lit/moved/tested diagram state from an older generation.
    if ((mappedMode || observationOnly) && !mappedFresh && !apex5BrowserObservation) diagramSeen = 0;
    const xinput = local && !nativeMotorBusy && gameInput &&
      sampleAge < (mappedMode ? PHYSICAL_FRESH_MS : 200) && (!mappedMode || mappedFresh)
      ? gameInput : null;
    const diagramBlocked = (observationOnly && !mappedFresh && !apex5BrowserObservation) || previewMode ||
      neutralObservation || unboundBrowser;
    if (local) pad = xinput || M.reportPad(input, nativeTarget.name, nativeDiagramButtons(input));
    const standard = pad?.mapping === "standard";
    // Wait for the initial HID reply before interpreting a mapped M-button as ABXY.
    const mapped = standard && (local || !!input || !canReadNativeKeys() || physicalInputAt > 0 || nativeKeyRetryAt > 0);
    el("testController").classList.toggle("unmapped", !input && !standard);
    el("testLayoutHint").textContent = previewMode
      ? "未连接预览：仅展示北通鲲鹏70 6D 默认外观，不显示真实输入、按键高亮或马达数据。"
      : neutralObservation
      ? "未知型号或未绑定的浏览器输入：设备识别异常，不显示手柄图，仅作 XInput 数字观察，不伪造物理按键状态。"
      : apex5BrowserObservation
      ? "飞智 APEX 5 模型：当前显示显式选择的浏览器 XInput 标准布局观察（非物理绑定）；仅点亮 ABXY、方向键、双摇杆、LB/RB、View/Menu、LS/RS，LT/RT 为浏览器逻辑数值，Home/M/体感/独立原始扳机不可读取，不发送震动。"
      : mappedMode
      ? (selected || (pad && !local)
        ? "当前显示浏览器 XInput 数字观察；不点亮飞智 APEX 5 物理图。"
        : mappedFresh
          ? `飞智 APEX 5 经严格绑定的 ${mappedGroup} HID 只读读取固件映射（非物理原始）：ABXY、方向键、双摇杆、LB/RB、View/Menu、LS/RS 可亮；Z 为组合扳机，独立 LT/RT、M、Home、体感不可读取，输出仍未验证。`
          : `${mappedGroup} 固件映射只读未就绪（${mappedStateText(mappedEffectiveState, mappedGroup)}）：${mappedMessage || "等待控制器样本，物理图已清除。"}`)
      : flydigiTarget
      ? (local || pad
        ? `飞智 APEX 5 当前仅作未绑定 XInput 观察（${mappedGroup} 映射未验证）：下方数字和映射表可显示，未绑定物理图不点亮，不读取厂商扩展键。`
        : `飞智 APEX 5 当前仅作未绑定 XInput 观察（${mappedGroup} 映射未验证），等待输入。`)
      : observationOnly
      ? "该设备尚未完成唯一物理身份验证，仅显示 XInput 观察；未绑定物理图不点亮。"
      : input && local && !xinput
      ? "正在显示映射前的物理按键、摇杆和扳机。按任意键可让浏览器识别游戏输入。"
      : input ? (rawCombo.checked
      ? "显示原始组合键。与 M 同时出现的 ABXY 位可能来自固件联动。"
      : "图中显示普通按键和物理 M1–M6。M 键产生的映射结果可在下方「按键检查」查看。")
      : physicalOnly ? `${keyStateText} XInput 或映射后的游戏输入在下方「按键检查」单独显示，不会点亮物理图。`
      : mode === "dualsense" && standard ? "按下时对应位置亮起，绿色边框表示已测试。"
      : !pad ? "按一下手柄，或从「测试设备」选择手柄。" : mapped
        ? "图中显示所选手柄映射后的游戏输入，绿色边框表示已测试。M1–M6 需读取物理输入。"
      : standard ? "正在读取物理按键…"
      : "此设备未提供标准布局，请按 B 编号和原始轴值测试。";
    const shape = `${selected}:${pad?.mapping}:${pad?.buttons.length}`;
    if (shape !== layout) { layout = shape; buildButtons(pad); }
    el("testConnectionState").textContent = previewMode ? "未连接预览"
      : neutralObservation ? (pad ? "浏览器输入观察" : "等待手柄输入")
      : apex5BrowserObservation ? "浏览器 XInput 观察（非物理绑定）"
      : mappedMode && local ? mappedStateText(mappedEffectiveState, mappedGroup)
      : pad ? "手柄已连接" : local ? "正在连接手柄" : "等待手柄输入";
    el("testDeviceName").textContent = previewMode
      ? "北通鲲鹏70 6D · 未连接预览／默认示意"
      : neutralObservation
      ? (pad ? "未绑定浏览器输入 · " + pad.id : "未识别浏览器输入 · 不显示手柄图")
      : apex5BrowserObservation
      ? `${nativeTarget.name} · 浏览器 XInput 观察（显式选择，非物理绑定）`
      : local ? (mappedMode
        ? (mappedFresh
          ? `${nativeTarget.name} · ${mappedGroup} 固件映射只读样本`
          : nativeTarget.name + " · " + mappedStateText(mappedEffectiveState, mappedGroup) +
            (mappedMessage ? "：" + mappedMessage : "（仅用户打开测试时按需读取）"))
        : pad ? nativeTarget.name : nativeTarget.name + " · 请按 Home 唤醒手柄，或按任意键让浏览器识别。")
      : pad ? M.displayName(pad, state.devices, pads().length)
      : pads().length ? "从右侧选择设备，按一下手柄确认对应关系。"
      : mode === "dualsense" ? "先启动 DualSense 兼容，再按一下手柄按键。此处仅检测 DualSense 设备。"
      : "请接入手柄并按任意键。若 DS 兼容正在运行，请先停止并等待实体手柄恢复。";
    el("testMapping").textContent = previewMode ? "未连接预览"
      : neutralObservation ? (mappedMode ? "浏览器 XInput 观察"
        : flydigiTarget ? "XInput 观察（未绑定）"
        : pad ? "XInput 数字观察" : "未识别输入观察")
      : apex5BrowserObservation ? "XInput 观察（非物理绑定）"
      : mappedMode
      ? (local ? (mappedFresh ? `${mappedGroup} 固件映射（只读）` : `${mappedGroup} 固件映射 · 未就绪`)
        : selected ? "浏览器 XInput 观察" : `${mappedGroup} 固件映射 · 未就绪`)
      : !pad ? "—"
      : observationOnly ? (flydigiTarget && local && xinput ? "本机 XInput（未绑定观察）" : "XInput 观察（未绑定）")
      : local ? (xinput ? "本机 XInput" : "物理输入")
      : standard ? "标准布局" : "原始布局";
    const pressed = [];
    let gameButtons = 0;
    [...el("testButtons").children].forEach((node, i) => {
      const button = pad?.buttons?.[i];
      const unreadable = mappedReadOnly && (i === 6 || i === 7);
      const value = unreadable || !button ? 0 : M.buttonValue(button);
      const down = !unreadable && !!button && (button.pressed || value > .5);
      if (down) {
        if (standard && i < 32) gameButtons |= 1 << i;
        seen.add(i);
        pressed.push(M.label(i, mode, standard));
      }
      node.classList.toggle("pressed", down); node.classList.toggle("tested", seen.has(i));
      node.lastElementChild.textContent = unreadable || !button ? "—" : value.toFixed(3);
    });
    el("testButtonCount").textContent = `${seen.size} / ${pad?.buttons?.length || 0}`;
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
    const lit = diagramBlocked ? 0
      : apex5BrowserObservation ? (gameButtons & 0x0000ff3f)
      : mappedFresh ? (gameButtons & ~0x000100c0)
      : physicalOnly ? physicalButtons : physicalButtons | (mapped ? gameButtons & ~blocked : 0);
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
      // An unbound observation may show numeric axes and the mapping table,
      // but it must not move or light any part of the physical diagram.
      node.classList.toggle("moved", !diagramBlocked && Math.hypot(x, y) > .03);
      node.setAttribute("transform", `translate(${diagramBlocked ? 0 : x * 15} ${diagramBlocked ? 0 : y * 15})`);
    });
    for (let side = 0; side < 2; side++) {
      const tag = side ? "Rt" : "Lt";
      if (mappedReadOnly) {
        el(`test${tag}Label`).textContent = (side ? "RT" : "LT") + " · 不可读取";
        el(`test${tag}Value`).textContent = "—";
        el(`test${tag}Bar`).style.width = "0%";
        el(`test${tag}Peak`).textContent = "最大 —（不可独立读取）";
        drawStick(side, standard && pad.axes.length >= side * 2 + 2 ? M.axis(pad.axes[side * 2]) : 0,
          standard && pad.axes.length >= side * 2 + 2 ? M.axis(pad.axes[side * 2 + 1]) : 0,
          standard && pad.axes.length >= side * 2 + 2 && mappedFresh);
        continue;
      }
      const valid = standard && pad.buttons.length > side + 6;
      const value = valid ? M.buttonValue(pad.buttons[side + 6]) : 0;
      peaks[side] = Math.max(peaks[side], value);
      el(`test${tag}Label`).textContent = mode === "dualsense" ? side ? "R2" : "L2"
        : apex5BrowserObservation ? (side ? "RT · 浏览器逻辑" : "LT · 浏览器逻辑")
        : side ? "RT" : "LT";
      el(`test${tag}Value`).textContent = valid ? `${(value * 100).toFixed(1)}%` : "—";
      el(`test${tag}Bar`).style.width = `${value * 100}%`;
      el(`test${tag}Peak`).textContent = valid ? `最大 ${(peaks[side] * 100).toFixed(1)}%` : "最大 —";
      const axesValid = standard && pad.axes.length >= side * 2 + 2;
      drawStick(side, axesValid ? M.axis(pad.axes[side * 2]) : 0, axesValid ? M.axis(pad.axes[side * 2 + 1]) : 0, axesValid);
    }
    const mappedZ = mappedReadOnly && mappedFresh && gameMappedSample ? gameMappedSample.z : null;
    const zRow = el("testZTrigger");
    if (zRow) {
      zRow.hidden = mappedZ === null;
      if (mappedZ !== null) {
        el("testZValue").textContent = `${(mappedZ / 65535 * 100).toFixed(1)}%`;
        el("testZBar").style.width = `${mappedZ / 65535 * 100}%`;
      } else {
        el("testZValue").textContent = "—";
        el("testZBar").style.width = "0%";
      }
    }
    el("testRawInfo").textContent = `${pad?.buttons.length || 0} 键 · ${pad?.axes.length || 0} 轴`;
    el("testRaw").textContent = pad ? [
      ...pad.buttons.map((button, i) => mappedReadOnly && (i === 6 || i === 7)
        ? `B${i}: —（${i === 6 ? "LT" : "RT"} 不可读取）`
        : `B${i}: ${M.buttonValue(button).toFixed(3)}`),
      ...pad.axes.map((value, i) => `A${i}: ${M.axis(value).toFixed(4)}`),
      ...(mappedZ !== null ? [`Z(组合扳机): ${mappedZ}/65535`] : [])
    ].join("    ") : mappedReadOnly ? `等待 ${mappedGroup} 只读输入` : "等待设备输入";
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
    const hint = previewMode
      ? "未连接预览仅展示外观，不启用浏览器震动或原生马达测试。"
      : flydigiTarget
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
    el("testNativeMotorPanel").hidden = mode !== "native"
      || (nativeTarget && (!M.isKnownBeitong(nativeTarget) || nativeTarget.direct === false));
    el("testNativeTarget").textContent = mode !== "native"
      ? "输出目标：DualSense 兼容测试不使用原生马达"
      : nativeTarget ? `输出目标：${nativeTarget.name} · ${nativeTarget.details}` : "输出目标：请先在侧栏选择手柄";
    const motorIssue = nativeMotorIssue();
    const controls = capabilityControls(nativeTarget);
    const route = audioRoute(nativeTarget, state.profile || {});
    document.querySelectorAll("[data-native-motor]").forEach(button => {
      const channel = Number(button.dataset.nativeMotor);
      const supported = (controls.available(channel) ||
        (controls.fallbackGrip && (channel === 2 || channel === 3))) &&
        !(route.shared && route.gameOwnsGrip && channel >= 4);
      const ready = nativeTarget?.access === "ready" && !nativeTarget.sessionAttached;
      button.hidden = !supported;
      button.disabled = !supported || !ready || nativeSessionActive || nativeMotorBusy || rumbling || !!motorIssue;
      button.title = motorIssue ? motorIssue
        : !supported ? "所选设备的此通道不可用" : nativeSessionActive ? "请先停止当前会话"
        : route.shared && channel >= 4 ? "R4 扳机与握把共用 0x16；游戏占用握把时不会发送"
        : !ready ? "控制接口尚未就绪，请重新检测手柄" : "直接向手柄发送短脉冲，不播放声音";
    });
    if (mode === "native" && motorIssue && !nativeMotorBusy)
      el("testNativeMotorHint").textContent = motorIssue;
  }
  function tick(now) {
    frame = 0;
    if (page.hidden || document.hidden) return;
    updateDevices();
    if (mode === "native" && mappedTargetEvidence(nativeTarget) && !selected) pollGameInput();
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
  function nativeModeHint(target) {
    if (!target)
      return "当前为北通鲲鹏70 6D 未连接预览（默认示意）：仅展示外观，不显示真实输入、不点亮按键、不启用马达。";
    if (M.isFlydigi(target) && mappedTargetEvidence(target))
      return `飞智 APEX 5 已严格绑定 ${interfaceGroupFor(target)} HID 固件映射只读输入：仅用户打开测试时按需读取，只读不写；ABXY、方向键、双摇杆、LB/RB、View/Menu、LS/RS 来自固件映射，Z 为组合扳机，独立 LT/RT、M、Home、体感不可读取，XInput 槽位和真实输出仍未验证。`;
    if (M.isFlydigi(target))
      return `飞智 APEX 5 当前未绑定 ${interfaceGroupLabel(target)}：仅作标准 XInput 观察，显示按键、摇杆、逻辑扳机数值和映射表，不读取厂商 HID，不发送震动。`;
    if (M.isKnownBeitong(target))
      return "在侧栏选择手柄以读取北通物理按键；标准接口可能显示为 Xbox / XInput，可在下方选择要检查的游戏输入设备。";
    return "未识别型号仅显示浏览器 XInput 输入与映射表，不点亮物理手柄图，也不读取厂商扩展键。";
  }
  function updateModeLabels() {
    const neutral = neutralObservationActive();
    const explicitObservation = explicitApex5Observation();
    const mappedMode = !neutral && !explicitObservation && !!mappedTargetEvidence(nativeTarget);
    const mappedGroup = mappedMode ? interfaceGroupFor(nativeTarget) : "HID";
    const labelTarget = neutral ? { brand: "unknown" } : nativeTarget;
    const nativeButton = [...document.querySelectorAll("[data-test-mode]")]
      .find(item => item.dataset.testMode === "native");
    if (nativeButton) nativeButton.textContent = explicitObservation
      ? "飞智 APEX 5 · 浏览器 XInput 观察"
      : mappedMode ? `飞智 APEX 5 · ${mappedGroup} 只读映射` : M.nativeTestName(labelTarget);
    el("testModeLabel").textContent = mode === "dualsense" ? "DUALSENSE · COMPATIBILITY"
      : explicitObservation ? "FLYDIGI · XINPUT OBSERVATION (NOT BOUND)"
      : mappedMode ? `FLYDIGI · ${mappedGroup} MAPPED READ-ONLY` : M.nativeTestLabel(labelTarget);
    el("testModeHint").textContent = mode === "dualsense"
      ? "先在触觉调节页启动 DS 兼容，再测试虚拟手柄输入。若同时连接了实体 DualSense，请按设备列表选择并按键确认；浏览器无法区分同型号的实体与虚拟手柄。"
      : explicitObservation
      ? "当前为显式选择的浏览器 XInput 标准布局观察（非物理绑定，不读取或证明 APEX5 物理输入）；仅用于按键、摇杆和映射表显示，LT/RT 为浏览器逻辑数值，Home/M/体感/独立原始扳机不可读取，原生和浏览器震动仍禁用。"
      : nativeModeHint(labelTarget);
  }
  document.querySelectorAll("[data-test-mode]").forEach(button => button.addEventListener("click", () => {
    if (!diagrams.has(button.dataset.testMode)) return;
    stopRumble(); clearPhysicalInput(); clearGameInput(); mode = button.dataset.testMode; selected = ""; selectedTargetId = ""; signature = ""; reset(); diagram();
    document.querySelectorAll("[data-test-mode]").forEach(item => item.setAttribute("aria-pressed", String(item === button)));
    applyNativeArtwork();
    updateModeLabels();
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
    clearGameInput();
    selected = choice;
    selectedTargetId = mode === "native" && matches.length === 1 ? matches[0].id
      : mode === "native" && matches.length === 0 && isGenericXInputPad(pad)
        && canUseGenericXInputTarget(nativeTarget) ? nativeTarget.id : "";
    mappedFromM = heldBeforeM = 0;
    reset();
    applyNativeArtwork();
    updateModeLabels();
    render(currentPad());
  });
  el("dsLiveTest").addEventListener("click", () => document.querySelector('[data-test-mode="dualsense"]').click());
  el("testReset").addEventListener("click", () => { reset(); render(currentPad()); });
  document.addEventListener("bth:device", event => {
    const nextTarget = event.detail ?? null;
    if (nativeTarget?.id !== nextTarget?.id ||
        mappedIdentityKey(nativeTarget) !== mappedIdentityKey(nextTarget)) {
      rawCombo.checked = false;
      clearPhysicalInput();
      clearGameInput();
      if (mode === "native") {
        stopRumble();
        selected = "";
        selectedTargetId = "";
        signature = "";
        reset();
      }
      el("testNativeMotorHint").textContent = "输出目标已更新，请先停止其他会话再选择通道。";
    }
    nativeTarget = nextTarget;
    signature = "";
    pollInputs();
    applyNativeArtwork();
    updateModeLabels();
    // Paint the newly selected native target and clear old marks atomically.
    // Do not wait a frame with the previous sample on the replacement image.
    if (mode === "native") render(currentPad());
    else renderNativeMotors();
  });
  document.addEventListener("bth:session", event => {
    const active = activeSession(event.detail);
    if (nativeSessionActive !== active) {
      clearPhysicalInput();
      clearGameInput();
      reset();
    }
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
  window.addEventListener("pagehide", () => { clearPhysicalInput(); clearGameInput(); stopRumble(); });
  window.addEventListener("gamepadconnected", () => { signature = ""; });
  window.addEventListener("gamepaddisconnected", event => {
    signature = ""; stopRumble();
    if (event.gamepad && M.key(event.gamepad) === selected) { selected = ""; clearGameInput(); reset(); }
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
  applyNativeArtwork();
  updateModeLabels();
  diagram(); render(null);
}
