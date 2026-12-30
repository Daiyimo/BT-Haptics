// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { soloRack } from "./effect-rack.js";
import { request } from "./api.js";
import { readProfileFromForm } from "./channels.js";
import { buildGameProfile, gameLevels, gameMixes } from "./game-presets.js";
import { readDualSenseFromForm } from "./profile.js";
import { $, activeSession, state } from "./state.js";
import { editableDevice } from "./ui.js";
import { audioRoute, capabilityControls } from "./hardware-capabilities.js";

// Illustration stays local. Engine mode renders a fixed, device-free Rust trace.
const previewDuration = 2200;

const previewBound = (n, max = 100) => Number.isFinite(n) ? Math.round(Math.min(max, Math.max(0, n))) : 0;

export function previewLevels(profile, signal, ds = false, device = null) {
  if (ds) return [0,1,2,3].map(i => profile.enabled?.[i] === false ? 0 :
    previewBound(profile.gains?.[i] ?? 65, i < 2 ? 100 : 200));
  const adaptive = profile.audioResponse === "adaptive";
  const enabled = adaptive ? profile.adaptiveTriggers : profile.trigger;
  const controls = device ? capabilityControls(device) : null;
  const route = device ? audioRoute(device, profile) : null;
  const force = side => {
    if (route && (!route.trigger || !route.channels[side === "left" ? 4 : 5])) return 0;
    const override = profile.triggers?.[side];
    const channel = profile.channels?.[side === "left" ? 4 : 5];
    const local = override ? (override.followShared ? null : override) : channel;
    if (!enabled) return 0;
    if (signal === "bass") return adaptive && profile.adaptiveResistance ? previewBound(local?.base ?? profile.base,36) : 0;
    return previewBound(local?.strength ?? local?.kick ?? profile.kick,
      controls && !controls.force ? 100 : 60);
  };
  const level = i => {
    const shoulder = i < 2;
    if (route && !route.channels[i]) return 0;
    if (shoulder ? !profile.shoulder : !profile.grip || profile.audioGrip === false) return 0;
    return previewBound(profile.channels?.[i]?.gain ?? (shoulder ? profile.shoulderGain : profile.gripGain));
  };
  return [level(0),level(1),level(2),level(3),force("left"),force("right")];
}

export function previewSample(gains, signal, ms, echo = false) {
  const output = gains.map(() => 0);
  if (!(ms >= 0 && ms < previewDuration)) return output;
  if (signal === "sweep") {
    const i = Math.floor(ms / 360);
    if (i < output.length) output[i] = previewBound(gains[i] * Math.max(0, 1 - (ms % 360) / 300));
    return output;
  }
  if (signal !== "impact" && signal !== "bass") return output;
  for (let side = 0; side < 2; side++) {
    const t = ms - (side === 0 ? 200 : 1030);
    if (t < 0 || t > 720) continue;
    const pulse = Math.exp(-t / 85);
    const rebound = echo && t >= 105 ? 0.25 * Math.exp(-(t - 105) / 60) : 0;
    const bass = Math.min(1,t / 150,(720-t)/200);
    const sustained = signal === "bass";
    output[side] = previewBound(gains[side] * (sustained ? 0.24 * Math.max(0,1-t/400) : pulse + rebound));
    output[side+2] = previewBound(gains[side+2] * (sustained ? bass : pulse * .08));
    if (gains.length === 6) output[side+4] = previewBound(gains[side+4] * (sustained ? bass : pulse));
  }
  return output;
}

export function previewFrame(profile, signal, ms, device = null) {
  return previewSample(previewLevels(profile,signal,false,device), signal, ms, profile.adaptiveShoulderEcho);
}

async function decodeWav(file) {
  if (!file || file.size > 16 * 1024 * 1024 || !/\.wav$/i.test(file.name)) throw Error("请选择 16 MB 以内的 WAV 文件");
  const buffer = await new OfflineAudioContext(2,1,48000).decodeAudioData(await file.arrayBuffer());
  if (buffer.length > 384000 || buffer.numberOfChannels > 2) throw Error("请选择 8 秒以内的单声道或立体声 WAV");
  const l = buffer.getChannelData(0), r = buffer.getChannelData(buffer.numberOfChannels - 1);
  const stereo = new Float32Array(2 * buffer.length);
  for (let i=0; i<buffer.length; i++) { stereo[2*i]=l[i]; stereo[2*i+1]=r[i]; }
  const bytes = new Uint8Array(stereo.buffer);
  let data = "";
  for (let i=0; i<bytes.length; i+=16384) data += String.fromCharCode(...bytes.subarray(i,i+16384));
  return btoa(data);
}

export function replayBins(csv) {
  const bins = [];
  csv.trim().split(/\r?\n/).slice(1).forEach((row,i) => {
    if (i % 4 === 0) bins.push(Array(6).fill(0));
    const peak = bins.at(-1);
    row.split(",").slice(1,7).forEach((v,j) => { peak[j] = Math.max(peak[j],previewBound(Number(v)*100/255)); });
  });
  if (!bins.length) throw Error("无有效指令");
  return bins;
}

export function bindSixChannelPreview() {
  let duration = previewDuration, csv = "";
  const dialog = $("offlinePreview"), game = $("previewGame"), signal = $("previewSignal");
  const play = $("previewPlay"), pause = $("previewPause"), stop = $("previewStop");
  const motion = $("previewMotion"), progress = $("previewProgress"), status = $("previewStatus");
  const labels = ["左肩","右肩","左握把","右握把","左扳机","右扳机"];
  let frame = null, elapsed = 0, ds = false, current, dsSettings, profile;
  let gains = [], bars = [], trace = null, pending = null;
  const engine = $("previewEngine");
  const useEngine = () => !ds && engine.value === "dsp";
  const samples = [["background","背景声中快速换侧"],["burst","连续短击"],["ramp","低频渐强"],["release","突然静音"]];
  samples.push(["wav","本地 WAV 回放"]);
  for (const [id,label] of samples) signal.add(new Option(label,id));

  game.add(new Option("当前音频参数","current"));
  for (const mix of gameMixes) game.add(new Option(mix.name,mix.id));
  // Paint once per engine response. Only the cursor moves during playback.
  function showTrace() {
    bars.forEach(({level}, i) => {
      const plot = document.createElement("div");
      plot.className = "trial-plot";
      const canvas = document.createElement("canvas");
      canvas.width = trace.length * 3;
      canvas.height = 80;
      const ctx = canvas.getContext("2d");
      ctx.fillStyle = getComputedStyle(dialog).getPropertyValue("--red").trim();
      let peak = 0;
      trace.forEach((levels, t) => {
        peak = Math.max(peak, levels[i]);
        const height = Math.ceil(.76 * levels[i]);
        if (height) ctx.fillRect(t*3, 79-height, 3, height);
      });
      canvas.setAttribute("aria-label", labels[i] + "全程强度轨迹");
      plot.append(canvas);
      const caption = document.createElement("small");
      caption.textContent = "全程峰值 " + peak + "%";
      level.after(plot, caption);
    });
  }

  function draw(ms) {
    if (trace) $("previewMeters").style.setProperty("--playhead", 100 * (ms ?? elapsed) / duration + "%");
    const levels = ms === null ? gains.map(() => 0) :
      trace ? trace[Math.min(trace.length - 1, Math.floor(ms / 10))] :
      previewSample(gains,signal.value,ms,!ds && profile.adaptiveShoulderEcho);
    bars.forEach(({level, value},i) => {
      if (level.value === levels[i]) return;
      level.value = levels[i];
      value.textContent = levels[i] + "%";
    });
    if (ds) $("previewTilt").textContent = !motion.checked ? "关闭" :
      (ms === null ? 0 : Math.round(30 * Math.sin(ms * 2 * Math.PI / previewDuration))) + "°";
  }

  function halt(message, paused = false) {
    pending?.abort();
    pending = null;
    if (frame !== null) cancelAnimationFrame(frame);
    frame = null;
    if (!paused) elapsed = 0;
    progress.value = elapsed;
    draw(null);
    play.textContent = paused ? "继续预览" : "播放预览";
    play.disabled = false;
    pause.disabled = true;
    stop.disabled = !paused;
    status.textContent = message;
  }

  function load() {
    halt("就绪");
    trace = null;
    $("previewEngineField").hidden = ds;
    $("previewReset").hidden = useEngine();
    for (const option of signal.options) {
      const unavailable = option.value === "sweep" ? useEngine() : !useEngine() && samples.some(([id]) => option.value === id);
      option.disabled = option.hidden = unavailable;
    }
    if (signal.selectedOptions[0]?.disabled) signal.value = "impact";
    $("previewWavField").hidden = signal.value !== "wav";
    $("previewExport").hidden = true;
    csv = "";
    progress.max = duration = previewDuration;
    $("previewAudio").setAttribute("aria-pressed",String(!ds));
    $("previewDs").setAttribute("aria-pressed",String(ds));
    $("previewGameField").hidden = ds;
    $("previewMotionField").hidden = !ds;
    const mix = gameMixes.find(item => item.id === game.value);
    const device = editableDevice();
    profile = ds ? dsSettings : mix ? buildGameProfile(mix,gameLevels(mix), current || {}, device) : current;
    if (useEngine() && !(profile.blendEnabled && profile.audioResponse === "rhythm") && profile.audioResponse !== "adaptive" && !(signal.value === "wav" && profile.audioResponse === "rhythm"))
      profile = { ...profile, audioResponse:"adaptive", adaptiveTriggers:profile.trigger, adaptiveResistance:false };
    const route = ds ? null : audioRoute(device, profile);
    const controls = ds ? null : capabilityControls(device);
    gains = previewLevels(profile,signal.value,ds,device);
    $("previewMeters").replaceChildren();
    bars = gains.map((gain,i) => {
      const row = document.createElement("div");
      const name = document.createElement("strong");
      row.hidden = !!route && !route.channels[i];
      name.textContent = labels[i] + (controls?.shared && i >= 4 ? " · 共用 0x16" : "");
      const value = document.createElement("span");
      value.textContent = "0%";
      const level = document.createElement("meter");
      level.min = 0; level.max = 100; level.value = 0;
      level.setAttribute("aria-label",labels[i] + "模拟输出");
      const slider = document.createElement("input");
      slider.type = "range";
      slider.min = 0;
      slider.max = i >= 4
        ? (controls?.force ? (signal.value === "bass" ? 36 : 60) : 100)
        : ds && i >= 2 ? 200 : 100;
      slider.value = gain;
      slider.setAttribute("aria-label",labels[i] + "预览强度");
      const setting = document.createElement("output");
      setting.textContent = gain;
      slider.addEventListener("input", () => {
        gains[i] = Number(slider.value);
        setting.textContent = slider.value;
        if (frame !== null) draw(elapsed);
      });
      row.append(name,value,level);
      if (!useEngine()) row.append(slider,setting);
      $("previewMeters").append(row);
      return {level,value};
    });
    const sideSummary = !ds && controls?.triggers
      ? ` 左/右扳机 ${gains[4]}% / ${gains[5]}%，阈值 ${profile.channels?.[4]?.threshold ?? profile.triggerThreshold} / ${profile.channels?.[5]?.threshold ?? profile.triggerThreshold}，响应 ${profile.audioResponse}` +
        (controls.shared ? "（共用报告，左右仅独立调参）" : "")
      : "";
    $("previewHint").textContent = (useEngine()
      ? "红色轨迹记录整段试算，竖线标出播放位置。每 10 ms 取一次峰值，按键视为按下，未计入硬件扳机力度。"
      : ds
      ? "四路增益与模拟倾角。未启动桥接，无法验证游戏输入或扳机。"
      : "拖动滑块试调模拟强度。换信号或方案会重置滑块。") + sideSummary;
    draw(null);
  }

  async function start() {
    if (frame !== null || pending || !dialog.open) return;
    if (useEngine() && !trace) {
      const controller = pending = new AbortController();
      play.disabled = true;
      stop.disabled = false;
      status.textContent = "引擎计算中…";
      try {
        const wav = signal.value === "wav";
        const body = wav ? {profile, pcm:await decodeWav($("previewWav").files[0])} : {signal:signal.value, profile};
        if (controller !== pending) return;
        const result = await request(wav ? "/api/audio/replay" : "/api/audio/preview", { method: "POST", timeoutMs: 8500,
          signal: controller.signal, body: JSON.stringify(body) });
        if (controller !== pending || !dialog.open) return;
        trace = wav ? replayBins(result.csv) : result;
        if (wav) {
          csv = result.csv;
          $("previewExport").hidden = false;
          progress.max = duration = trace.length * 10;
        }
        showTrace();
        pending = null;
      } catch (error) {
        if (controller === pending) halt("计算失败 · " + error.message);
        return;
      }
    }
    const base = performance.now() - elapsed;
    play.disabled = true;
    pause.disabled = stop.disabled = false;
    status.textContent = useEngine() ? (profile.blendEnabled ? "正在播放混合引擎结果" : profile.audioResponse === "rhythm" ? "正在播放节奏引擎结果" : "正在播放自适应引擎结果") : ds ? "正在模拟 DS5 反馈" : "正在模拟分区反馈";
    const step = now => {
      if (!dialog.open || document.hidden) return halt("预览已停止");
      elapsed = Math.max(0,now - base);
      if (elapsed >= duration) {
        if (!$("previewLoop").checked) return halt("预览结束");
        elapsed %= duration;
      }
      progress.value = elapsed;
      draw(elapsed);
      frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  }

  function openPreview(trial, solo = null) {
    if (activeSession() || state.busy || state.motorTesting || state.loading) return;
    // Snapshot once. No preview control is bound to the real settings form.
    current = state.profile ? readProfileFromForm() : null;
    if (current && (solo || !["rhythm", "adaptive"].includes(current.audioResponse))) current.blendEnabled = false;
    if (solo && current) current.rack = solo.rack;
    game.options[0].textContent = solo ? "单独 · " + solo.name : "当前音频参数";
    game.disabled = engine.disabled = $("previewDs").disabled = !!solo;
    dsSettings = state.dualSense ? readDualSenseFromForm() : {gains:[65,65,65,65]};
    ds = state.mode === "dualsense";
    motion.checked = dsSettings.motionEnabled !== false;
    game.options[0].disabled = !current;
    game.value = current && (trial || !state.demo) ? "current" : "pbz";
    engine.value = trial ? "dsp" : "demo";
    signal.value = solo?.signal || "impact";
    load();
    dialog.showModal();
  }
  $("previewOpen").addEventListener("click", () => openPreview(false));
  $("nodeSolo").addEventListener("click", () => openPreview(true, soloRack()));
  $("engineTrial").addEventListener("click", () => openPreview(true));
  $("previewAudio").addEventListener("click", () => { ds = false; load(); });
  $("previewDs").addEventListener("click", () => { ds = true; load(); });
  $("previewReset").addEventListener("click",load);
  game.addEventListener("change",load);
  engine.addEventListener("change",load);
  signal.addEventListener("change",load);
  $("previewWav").addEventListener("change",load);
  $("previewExport").addEventListener("click", () => {
    if (!csv) return;
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([csv],{type:"text/csv"}));
    link.download = "haptics-" + profile.audioResponse + ".csv";
    link.hidden = true;
    document.body.append(link);
    try { link.click(); }
    finally {
      link.remove();
      setTimeout(() => URL.revokeObjectURL(link.href), 1000);
    }
  });
  motion.addEventListener("change",() => draw(frame === null ? null : elapsed));
  play.addEventListener("click",start);
  pause.addEventListener("click",() => halt("已暂停，模拟输出已清零",true));
  stop.addEventListener("click",() => halt("预览已停止"));
  const close = () => {
    if (!dialog.open) return;
    halt("预览已停止");
    dialog.close();
  };
  $("previewClose").addEventListener("click",close);
  dialog.addEventListener("cancel",close);
  dialog.addEventListener("close",() => { if (!dialog.open) halt("预览已停止"); });
  document.addEventListener("bth:route", e => { if (e.detail !== "workspace") close(); });
  document.addEventListener("bth:session", () => { if (activeSession()) close(); });
  document.addEventListener("visibilitychange",() => { if (document.hidden && dialog.open) halt("预览已停止"); });
  window.addEventListener("pagehide",close);
}
