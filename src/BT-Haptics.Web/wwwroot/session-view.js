// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { request } from "./api.js";
import { renderReceiverValidation } from "./receiver-validation.js";
import { renderApexProvider, managedApexTargetAllowed } from "./apex-provider.js";
import { syncResponsePicker, updateFlydigiGripStyleControl, updateModeAvailability, updateSourceModeControls } from "./audio-controls.js";
import { hardwareCapabilities } from "./hardware-capabilities.js";
import { applyDsDecision, bridgeReady, currentDsDecision, dsStartIssue, isolationRequested, renderBasicMotion, renderDsChecks } from "./dualsense.js";
import { runningResult, runningSuggestion, safeGameName } from "./game-detection-model.js";
import { gameMixes, suggestedProcess, updateGameAvailability } from "./game-presets.js";
import { flydigiReadOnlyOutput, sourceModeOf, sourceModeStartBlocker } from "./source-modes.js";
import { $, activeSession, hasModeProfile, state } from "./state.js";
import { renderTriggerOutput } from "./trigger-tuning.js";
import { editableDevice, renderSaveState, savedMixLocked, selectedDevice } from "./ui.js";

let playbackPolling = false;
let audioProcessRequest = 0;
let playbackEndpointRequest = 0;
let rearRequest = 0;
let dsGameRequest=0;
export function flydigiSource() {
  if(state.mode!=="audio")return "system";
  const d=editableDevice(),value=$("flydigiInputSource")?.value;
  if(d?.brand==="flydigi")return value||"process";
  if(d?.nativeRhythm===true&&d?.direct===true&&sourceModeOf(state.profile)==="custom"&&["rhythm","adaptive"].includes($("audioResponse").value)&&state.profile?.adapterInput!==true&&["rear","apex-ring"].includes(value))return value;
  return "system";
}
export function usesRearPcm() { return !!state.profile && !gameOnly() && flydigiSource() === "rear"; }
export function rearTarget() { return usesRearPcm() && state.rearSelection?.deviceId === state.selectedId && state.rearSelection?.revision === state.loadRevision ? state.rearSelection.target : null; }
export function usesApexRing() {return !!state.profile && !gameOnly() && flydigiSource()==="apex-ring";}
export function validApexTarget(mapping, identity) {
 const name=typeof mapping==="string"&&mapping.startsWith("Local\\")?mapping.slice(6):"";
 if (!name || mapping.length>127 || name.trim()!==name || /[\\/\x00-\x1f\x7f-\x9f]/u.test(name) || typeof identity!=="string" || !/^\d{1,10}:\d{1,20}$/.test(identity)) return false;
 try {const [pid,birth]=identity.split(":").map(BigInt);return pid>0n&&pid<=4294967295n&&birth>0n&&birth<=18446744073709551615n;}catch{return false;}
}
export function apexTarget() { const s=state.apexRingSelection;return usesApexRing() && s?.deviceId===state.selectedId && s?.revision===state.loadRevision && validApexTarget(s.mapping,s.identity)&&managedApexTargetAllowed(s.mapping,s.identity)?s:null; }
export function usesExplicitPlaybackEndpoint() {
  return state.mode === "audio" && !!state.profile && !gameOnly() && editableDevice()?.brand !== "flydigi" &&
    audioSourceScope() === "system" && state.profile.audioSourceExplicit === true;
}
export function playbackEndpointTarget() {
  if (!usesExplicitPlaybackEndpoint()) return null;
  const selection = state.playbackEndpointSelection;
  if (!selection || selection.deviceId !== state.selectedId || selection.revision !== state.loadRevision) return null;
  return (state.playbackEndpoints || []).find(endpoint => endpoint.id === selection.id) || null;
}
export function playbackEndpointBlocked() {
  return usesExplicitPlaybackEndpoint() && !!state.playbackEndpointSelection &&
    (state.playbackEndpointsLoading || !playbackEndpointTarget());
}
export function usesTelemetry(){return state.mode==="audio"&&!!state.profile&&!gameOnly()&&(flydigiSource()==="telemetry"||editableDevice()?.brand!=="flydigi"&&$("audioResponse").value==="forza");}
export function telemetryTarget(){
 if(!usesTelemetry())return null;
 const legacy=editableDevice()?.brand!=="flydigi"&&$("audioResponse").value==="forza";
 const selected=$("setupTelemetryFormat")?.value;
 const format=selected||(legacy?"fh5":""),raw=legacy&&!selected?"5300":$("setupTelemetryPort")?.value,senderRaw=$("setupTelemetrySender")?.value;
 if(!["fh5","fh6","fm-sled","fm-dash"].includes(format)||!/^\d+$/.test(raw??"")||!/^\d+$/.test(senderRaw??""))return null;
 const port=Number(raw),senderPort=Number(senderRaw);
 if(port<1024||port>65535||senderPort<0||senderPort>65535||(format==="fh6"&&port>=5200&&port<=5300))return null;
 return {telemetryFormat:format,telemetryPort:port,telemetrySenderPort:senderPort};
}
export function usesLegacyAdapter() {
  return state.mode === "audio" && !!state.profile && !gameOnly() && editableDevice()?.brand !== "flydigi" &&
    state.profile.adapterInput === true && sourceModeOf(state.profile) === "custom" &&
    ["rhythm","adaptive"].includes($("audioResponse").value);
}
export function audioSourceScope() {
  if (state.mode !== "audio" || !state.profile || gameOnly()) return "";
  if (editableDevice()?.brand === "flydigi") {
    const source = flydigiSource();
    return source === "system" && state.profile.audioSourceExplicit !== true ? "" : source;
  }
  const response = $("audioResponse").value;
  if (response === "forza") return "telemetry";
  if (usesLegacyAdapter()) return "adapter";
  if (["rear","apex-ring"].includes(flydigiSource())) return flydigiSource();
  if (state.profile.audioSourceExplicit !== true && ["adaptive","rhythm"].includes(response)) return "process";
  return state.profile.audioSourceExplicit === true ? "system" : "";
}
export function sourceTargetBlocked() { return (usesGameAudio() && (!state.audioProcessId || state.audioProcessesLoading)) || (usesRearPcm() && (!rearTarget() || state.rearLoading)) || (usesApexRing() && !apexTarget()) || (usesTelemetry()&&!telemetryTarget()) || playbackEndpointBlocked() || systemSourceBlocked(); }
export function systemSourceBlocked() {
  return state.mode === "audio" && !!state.profile && !gameOnly() && !audioSourceScope();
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

export function gameOnly() {
  if (state.mode === "audio" && sourceModeOf(state.profile) === "pure") return true;
  return state.mode === "audio" && !!state.profile && $("gripEnabled").checked && $("gripSource").value === "native";
}

export function usesGameAudio() {
  return audioSourceScope() === "process";
}

export function dsGameTarget() {
  const s=state.dsGameSelection;
  return state.mode==="dualsense" && s?.deviceId===state.selectedId && s?.revision===state.loadRevision ? s.id : null;
}
export function dsGameBlocked() {
  if(state.mode!=="dualsense")return false;
  const sel=state.dsGameSelection;
  return sel?.deviceId===state.selectedId&&sel?.revision===state.loadRevision ? sel.id==="" : !!$("setupDsGame");
}
export function resolvedDsGameId(previous,deviceId,revision,sources,match,allowManual=true){
  const same=previous?.deviceId===deviceId&&previous?.revision===revision;
  if(same){if(previous.id==="")return "";if(previous.id==="manual")return previous.user?"manual":match||(allowManual?"manual":"");
    if(previous.id)return sources.some(x=>x.id===previous.id)&&(previous.user||match===previous.id)?previous.id:"";}
  return match||(allowManual?"manual":"");
}
export async function refreshDsGameProcesses() {
  if (state.mode!=="dualsense"||activeSession()||!$("setupDsGame"))return;
  const seq=++dsGameRequest,deviceId=state.selectedId,revision=state.loadRevision,selection=state.dsGameSelection;
  const current=()=>seq===dsGameRequest&&selection===state.dsGameSelection&&deviceId===state.selectedId&&revision===state.loadRevision&&state.mode==="dualsense"&&!activeSession();
  try {
    const [data,snapshot]=await Promise.all([
      request("/api/audio/processes",{cache:"no-store"}).catch(()=>[]),
      request("/api/games/running",{cache:"no-store"}).catch(()=>null)
    ]);
    if(!current())return;
    const detected=runningResult(snapshot),sources=Array.isArray(data)?data.filter(x=>typeof x.id==="string"&&/^[1-9]\d{0,9}:[1-9]\d{0,19}$/.test(x.id)&&typeof x.name==="string"):[];
    for(const p of detected.rows)if(!sources.some(x=>x.id===p.id))sources.push(p);
    const previous=state.dsGameSelection,select=$("setupDsGame");
    select.replaceChildren(new Option("不绑定游戏 · 手动停止","manual"),new Option("请选择游戏实例",""));
    for(const p of sources)select.add(new Option(p.name+" · PID "+p.pid,p.id));
    const match=runningSuggestion(snapshot,sources)?.id||"";
    const id=resolvedDsGameId(previous,deviceId,revision,sources,match,detected.kind==="none");
    state.dsGameSelection={deviceId,revision,id,user:previous?.deviceId===deviceId&&previous?.revision===revision&&previous?.user===true};
    state.dsGameProcesses=sources;
    select.value=id;
    renderSession(state.session);
  } catch {
    if(!current())return;
    if(dsGameTarget()&&dsGameTarget()!=="manual"){
      state.dsGameSelection={deviceId,revision,id:"",user:true};
      $("setupDsGame").value="";
    }
    renderSession(state.session);
  }
}
export function refreshSetupAudio() {
  if (state.mode === "dualsense") { renderSetupPlayback();refreshDsGameProcesses();return; }
  if (state.mode === "audio" && sourceModeOf(state.profile) === "pure") return renderSetupPlayback();
  if ($("audioResponse").value === "forza") return renderSetupPlayback();
  if (usesTelemetry()||usesApexRing()||usesLegacyAdapter()) renderSetupPlayback();
  else if (usesRearPcm()) refreshRearEndpoints();
  else if (usesGameAudio()) refreshAudioProcesses();
  else if (audioSourceScope() === "system") { if (usesExplicitPlaybackEndpoint()) refreshPlaybackEndpoints(); refreshDefaultPlayback(); }
  else renderSetupPlayback();
}

export function uniqueCatalogProcess(rows,sources){
  const pairs=[];
  for(const p of sources||[]){
    const name=safeGameName(p.name);if(!name)continue;
    const games=(rows||[]).filter(g=>g?.evidence==="catalog-metadata-only"&&Array.isArray(g.matchingExecutables)&&g.matchingExecutables.includes(name));
    if(games.length===1) pairs.push({id:p.id,game:games[0].name});
    else if(games.length>1)return null;
  }
  return pairs.length===1?pairs[0]:null;
}
async function runningMatch(sources) {
  try {return runningSuggestion(await request("/api/games/running",{cache:"no-store"}),sources);}
  catch {return null;}
}
export async function refreshAudioProcesses() {
  if (activeSession() || !usesGameAudio() || $("workspace").hidden || document.hidden) return;
  const requestId = ++audioProcessRequest;
  const manualEpoch=state.audioSelectionEpoch??0;
  const revision = state.loadRevision;
  const selectedId = state.selectedId;
  const mode = state.mode;
  const audioResponse = state.profile?.audioResponse;
  const gamePreset = state.profile?.gamePreset;
  const flydigiSelection = flydigiSource();
  const current = () => manualEpoch===(state.audioSelectionEpoch??0) && !activeSession() && flydigiSelection === flydigiSource() && requestId === audioProcessRequest && revision === state.loadRevision
    && selectedId === state.selectedId && mode === state.mode && audioResponse === state.profile?.audioResponse
    && gamePreset === state.profile?.gamePreset && usesGameAudio();
  state.audioProcessesLoading = true;
  renderSession(state.session);
  const select = $("setupAudioProcess");
  try {
    const sources = await request("/api/audio/processes", { cache: "no-store" });
    if (!current()) return;
    const previous = state.audioProcessId;
    let keepSelection = sources.some(process => process.id === previous);
    const wasAuto=!!previous&&state.audioProcessAutoId===previous;
    if(keepSelection&&wasAuto){
      const still=await runningMatch(sources);if(!current())return;
      keepSelection=still?.id===previous;
    }
    const game = gameMixes.find(item => item.id === state.profile?.gamePreset);
    let suggested="",catalog=null;
    if(!previous && sources.length && (game ? state.suggestGame : state.catalogMatchAllowed!==false)) {
      catalog=await runningMatch(sources);
      if(!current())return;
      if(catalog && (!game || suggestedProcess(game,sources)===catalog.id))suggested=catalog.id;
    }
    if (suggested || keepSelection) {state.suggestGame = false;state.catalogMatchAllowed=false;}
    state.audioProcessId = keepSelection ? previous : suggested;
    state.audioProcessAutoId = suggested || (keepSelection&&wasAuto?previous:"");
    select.replaceChildren(new Option(sources.length ? "请选择游戏或音频播放器进程" : "没有可选的音频进程", ""));
    for (const process of sources) select.add(new Option(`${process.name} · PID ${process.pid}`, process.id));
    select.value = state.audioProcessId;
    state.audioProcessHint = sources.length ? "播放游戏或音乐后选择对应进程；其他应用声音不会被采集。" : "请先让目标游戏或播放器发声，再刷新；不会切到全电脑声音。";
    if (previous && !keepSelection) state.audioProcessHint = "之前的进程已离开或不再唯一匹配，请重新选择。";
    if (suggested) state.audioProcessHint = catalog ? "唯一进程候选："+catalog.game+"。只是进程识别候选，请核对后主动启动。" : "已匹配游戏进程，请核对后启动。";
  } catch (error) {
    if (!current()) return;
    state.audioProcessId = "";
    select.replaceChildren(new Option("音频进程不可用", ""));
    state.audioProcessHint = error.message + "；当前没有授权目标，不会自动采集全电脑声音。";
  } finally {
    if (requestId === audioProcessRequest) {
      state.audioProcessesLoading = false;
      renderSession(state.session);
    }
  }
}

export async function refreshPlaybackEndpoints() {
  if (activeSession() || !usesExplicitPlaybackEndpoint() || $("workspace").hidden || document.hidden) return;
  const serial = ++playbackEndpointRequest, revision = state.loadRevision, deviceId = state.selectedId;
  const valid = () => serial === playbackEndpointRequest && revision === state.loadRevision && deviceId === state.selectedId && usesExplicitPlaybackEndpoint() && !activeSession();
  state.playbackEndpointsLoading = true;
  renderSession(state.session);
  const select = $("setupPlaybackEndpoint");
  try {
    const data = await request("/api/audio/render-formats", { cache: "no-store" });
    if (!valid()) return;
    const seen = new Set();
    state.playbackEndpoints = (Array.isArray(data) ? data : []).filter(endpoint => {
      if (!endpoint || typeof endpoint.id !== "string" || !/^[\x21-\x7e]{1,256}$/.test(endpoint.id)) return false;
      if (seen.has(endpoint.id) || typeof endpoint.name !== "string") return false;
      if (!Number.isInteger(endpoint.channels) || endpoint.channels < 1 || !Number.isInteger(endpoint.rateHz) || endpoint.rateHz < 8000 || endpoint.rateHz > 384000) return false;
      seen.add(endpoint.id);
      return true;
    });
    state.playbackEndpointsLoaded = true;
    select.replaceChildren(new Option("Windows 默认播放设备", ""));
    for (const endpoint of state.playbackEndpoints) select.add(new Option(`${endpoint.name || "未命名播放设备"} · ${endpoint.channels} 声道 · ${endpoint.rateHz} Hz · 播放设备`, endpoint.id));
    const selected = state.playbackEndpointSelection?.id || "";
    if (selected && !state.playbackEndpoints.some(endpoint => endpoint.id === selected)) select.add(new Option("已选播放设备不可用（不会回退）", selected));
    select.value = selected;
    state.playbackEndpointHint = selected
      ? (state.playbackEndpoints.some(endpoint => endpoint.id === selected) ? "仅采集所选播放设备的全部声音；不会更改 Windows 输出设备。" : "所选播放设备已不可用；请重新选择，不会回退。")
      : (state.playbackEndpoints.length ? "请选择播放设备（不是进程）；未选择时使用 Windows 默认播放设备，不会更改 Windows 输出。" : "未找到可选的播放设备；不会回退。");
  } catch (error) {
    if (!valid()) return;
    state.playbackEndpoints = [];
    state.playbackEndpointsLoaded = true;
    select.replaceChildren(new Option("播放设备读取失败", ""));
    if (state.playbackEndpointSelection?.id) {
      select.add(new Option("已选播放设备不可用（不会回退）", state.playbackEndpointSelection.id));
      select.value = state.playbackEndpointSelection.id;
    }
    state.playbackEndpointHint = error.message + "；播放设备读取失败，所选端点不会被替换。";
  } finally {
    if (serial === playbackEndpointRequest) {
      state.playbackEndpointsLoading = false;
      renderSession(state.session);
    }
  }
}

export async function refreshRearEndpoints() {
  if (activeSession() || !usesRearPcm() || $("workspace").hidden || document.hidden) return;
  const serial = ++rearRequest, revision = state.loadRevision, deviceId = state.selectedId;
  const valid = () => serial === rearRequest && revision === state.loadRevision && deviceId === state.selectedId && usesRearPcm() && !activeSession();
  const select = $("setupRearEndpoint");
  state.rearLoading = true;
  renderSession(state.session);
  try {
    const data = await request("/api/audio/rear-endpoints", { cache: "no-store" });
    if (!valid()) return;
    const previous = rearTarget();
    state.rearEndpoints = Array.isArray(data) ? data.filter(d=>typeof d.id==="string" && [0x33,0x603].includes(d.mask) && d.channels===4) : [];
    select.replaceChildren(new Option("请选择明确的四声道播放端点", ""));
    for (const d of state.rearEndpoints) select.add(new Option(`${d.name} · ${d.rateHz} Hz · 后置`, d.id));
    const keep = state.rearEndpoints.find(d=>d.id===previous?.id && d.mask===previous?.mask && d.rateHz===previous?.rateHz);
    state.rearSelection = keep ? {deviceId, revision, target:keep} : null;
    select.value = keep?.id || "";
    state.rearHint = state.rearEndpoints.length ? "手动选择；仅使用确认格式的后两声道，不代表游戏原生触觉。" : "未找到符合标准掩码的四声道播放端点；不会回退。";
  } catch {
    if (valid()) { state.rearSelection=null; state.rearEndpoints=[]; select.replaceChildren(new Option("端点读取失败","")); state.rearHint="四声道端点读取失败；不会回退。"; }
  } finally { if (serial === rearRequest) { state.rearLoading=false; renderSession(state.session); } }
}

export function telemetryStatus(session={}) {
  const north=!!session?.nativeTelemetryFormat || ["Rust · FH5 遥测","Rust · Forza 遥测"].includes(session?.engine);
  const t=north?session?.nativeTelemetry:session?.flydigiTelemetry;
  const phase={waiting:"等待首个合法包",active:"收到游戏遥测",stale:"遥测已过期", "race-off":"非驾驶状态",invalid:"无效遥测包"}[t?.phase]||"等待遥测状态";
  const counts=Number.isSafeInteger(t?.accepted)&&Number.isSafeInteger(t?.rejected)?`有效包 ${t.accepted} · 拒绝 ${t.rejected}`:"尚无包计数";
  return {north,phase,counts,format: north?(session?.nativeTelemetryFormat||"fh5").toUpperCase():"Forza",port:north?(session?.nativeTelemetryPort||5300):null};
}
function renderSetupPlayback() {
  renderApexProvider(usesApexRing() || activeSession() && state.session.audioSourceScope === "apex-ring");
  if ($("setupRearRow")) $("setupRearRow").hidden = true;
  if ($("setupApexRingRow")) $("setupApexRingRow").hidden=true;
  if ($("setupTelemetryRow")) $("setupTelemetryRow").hidden=true;
  if ($("setupPlaybackEndpointRow")) $("setupPlaybackEndpointRow").hidden = true;
  const running = activeSession();
  const ds = state.mode === "dualsense";
  if($("setupDsGameRow")){$("setupDsGameRow").hidden=!ds;$("setupDsGame").disabled=!!running||state.busy;$("setupDsGameRefresh").disabled=!!running||state.busy;}
  const sourceChoice = $("setupSystemAudio");
  if (sourceChoice) {
    $("setupSystemAudioRow").hidden = ds || gameOnly() || usesLegacyAdapter() || usesRearPcm() || usesApexRing() ||
      (editableDevice()?.brand === "flydigi" ? !["system","process"].includes(flydigiSource()) : $("audioResponse").value === "forza");
    sourceChoice.disabled = !!running || state.busy || state.loading || state.saving;
    sourceChoice.checked = state.profile?.audioSourceExplicit === true && (editableDevice()?.brand !== "flydigi" || flydigiSource() === "system");
  }
  $("setupPlaybackLabel").textContent = ds ? "虚拟手柄" : "播放设备";
  $("setupDsSettings").hidden = !ds;
  if (ds) {
    $("setupProcessRow").hidden = true;
    $("setupPlaybackRow").hidden = false;
    $("setupSoundSettings").hidden = true;
    const output = $("setupPlayback");
    const issue = dsStartIssue(selectedDevice(), state.devices, state.drivers, isolationRequested());
    const label = running ? "Sony DualSense · USB/IP" : issue ? "DualSense · 未就绪" : "DualSense · 可启动";
    if (output.value !== label) output.value = label;
    output.title = label;
    $("setupPlaybackHint").textContent = running ? $("dsLiveState").textContent
      : issue || (dsGameTarget()&&dsGameTarget()!=="manual"?"已选择游戏实例；退出游戏后自动停止桥接。":"未绑定游戏时，游戏退出后需手动停止桥接。");
    return;
  }
  if (!running && state.mode === "audio" && sourceModeOf(state.profile) === "pure") {
    $("setupPlaybackLabel").textContent = "震动来源";
    $("setupProcessRow").hidden = true;
    $("setupPlaybackRow").hidden = false;
    $("setupSoundSettings").hidden = true;
    $("setupPlayback").value = $("setupPlayback").title = "游戏物理 XInput 直通";
    $("setupPlaybackHint").textContent = "本应用不启动音频、合成或输出线程，不写零、不主动向马达发送测试或触觉指令，不虚拟化或隐藏设备；请在游戏内开启震动，游戏震动幅值未被采集。全局「手柄防休眠」心跳与只读状态/电量查询独立于本模式，可能仍会运行，且不会被纯净模式自动关闭。";
    return;
  }
  if (!running && gameOnly()) {
    $("setupPlaybackLabel").textContent = "震动来源";
    $("setupProcessRow").hidden = true;
    $("setupPlaybackRow").hidden = false;
    $("setupSoundSettings").hidden = true;
    $("setupPlayback").value = $("setupPlayback").title = "游戏原生震动";
    $("setupPlaybackHint").textContent = "在游戏内开启震动即可，无需启动音频触觉。";
    return;
  }
  if(usesTelemetry() || running&&state.session.flydigiRequestedSource==="telemetry"){
    $("setupPlaybackLabel").textContent="公开 Forza UDP 遥测（非音频）";
    if(editableDevice()?.brand!=="flydigi"&&!$("setupTelemetryFormat").value){$("setupTelemetryFormat").value="fh5";$("setupTelemetryPort").value="5300";}
    $("setupProcessRow").hidden=true;$("setupPlaybackRow").hidden=!running;$("setupTelemetryRow").hidden=running;$("setupSoundSettings").hidden=true;
    for(const key of ["setupTelemetryFormat","setupTelemetryPort","setupTelemetrySender"]) $(key).disabled=running||state.busy;
    const t=telemetryTarget(),status=telemetryStatus(state.session);
    if(running)$("setupPlayback").value="本机 UDP · "+status.format+" · "+status.phase;
    $("setupPlaybackHint").textContent=running?`本机来源未认证游戏进程；${status.port?"127.0.0.1:"+status.port+" · ":""}${status.counts}`:t?`游戏 Data Out 目标 127.0.0.1:${t.telemetryPort}；仅锁定本机会话来源，未认证游戏进程。`:"请选择明确游戏格式及端口；FH6 不使用 5200–5300。";
    return;
  }
  if (usesApexRing() || (running && state.session.flydigiRequestedSource === "apex-ring")) {
    $("setupPlaybackLabel").textContent="ApexAudio 外部实时混音";
    $("setupProcessRow").hidden=true;
    $("setupApexRingRow").hidden=running;
    $("setupPlaybackRow").hidden=!running;
    $("setupApexMapping").disabled=running||state.busy;
    $("setupApexIdentity").disabled=running||state.busy;
    if(running) $("setupPlayback").value=state.session.playbackEndpointName||"正在核验提供端";
    $("setupSoundSettings").hidden=false;
    $("setupPlaybackHint").textContent=running?"仅读取已选提供端混音；不等同于确认游戏独立轨。":"仅连接已运行且明确授权的提供端；组选择由提供端负责。失效时停止，不会回退。";
    return;
  }
  if (usesRearPcm() || (running && state.session.flydigiRequestedSource === "rear")) {
    $("setupPlaybackLabel").textContent = "四声道后置 PCM";
    $("setupProcessRow").hidden = true;
    $("setupRearRow").hidden = running;
    $("setupPlaybackRow").hidden = !running;
    $("setupRearEndpoint").disabled = state.rearLoading || state.busy || running;
    $("setupRearRefresh").disabled = state.rearLoading || state.busy || running;
    $("setupSoundSettings").hidden = false;
    if (running) $("setupPlayback").value = state.session.playbackEndpointName || "正在确认指定后置端点";
    $("setupPlaybackHint").textContent = running ? "仅后两声道；非已验证游戏原生信号。" : state.rearLoading ? "读取四声道端点…" : state.rearHint || "刷新后明确选择端点。";
    return;
  }
  if (usesLegacyAdapter() || running && state.session.audioSourceScope === "adapter") {
    $("setupPlaybackLabel").textContent = "本机外部适配器（BTH1）";
    $("setupProcessRow").hidden = true;
    $("setupPlaybackRow").hidden = false;
    $("setupSoundSettings").hidden = true;
    $("setupPlayback").value = $("setupPlayback").title = "UDP 127.0.0.1:5301";
    $("setupPlaybackHint").textContent = "仅接收已授权本机提供端，未认证具体游戏；无有效数据、端口占用或过期时不使用系统音频。";
    return;
  }
  // Live presets switch the DSP without changing the captured endpoint.
  const adaptive = running ? (state.session.playbackEndpoint
    ? state.session.playbackEndpoint.startsWith("game-process:")
    : state.session.audioSourceScope === "process" || (state.session.audioSourceScope !== "system" && state.session.engine === "Rust · 自适应游戏触觉")) : usesGameAudio();
  const picking = adaptive && !running && !state.demo;
  const current = running && state.session.playbackEndpointName;
  const explicitEndpoint = usesExplicitPlaybackEndpoint();
  const selectedEndpoint = explicitEndpoint ? playbackEndpointTarget() : null;
  const endpointMissing = explicitEndpoint && !!state.playbackEndpointSelection && !selectedEndpoint;
  $("setupPlaybackLabel").textContent = adaptive ? "音频进程" : "播放设备";
  $("setupPlaybackEndpointRow").hidden = !(explicitEndpoint && !running);
  const endpointSelect = $("setupPlaybackEndpoint");
  if (endpointSelect) {
    const selectedId = state.playbackEndpointSelection?.id || "";
    if (Array.from(endpointSelect.options || []).some(option => option.value === selectedId)) endpointSelect.value = selectedId;
    endpointSelect.disabled = state.playbackEndpointsLoading || state.busy || running;
    $("setupPlaybackEndpointRefresh").disabled = state.playbackEndpointsLoading || state.busy || running;
  }
  $("setupProcessRow").hidden = !picking;
  $("setupPlaybackRow").hidden = picking;
  $("setupSoundSettings").hidden = adaptive && running;
  $("setupAudioProcess").disabled = state.audioProcessesLoading || state.busy;
  $("setupProcessRefresh").disabled = state.audioProcessesLoading || state.busy;
  if (picking) {
    $("setupPlaybackHint").textContent = state.audioProcessesLoading ? "正在读取 Windows 音频进程…" : state.audioProcessHint;
    return;
  }
  const source = current || (explicitEndpoint && state.playbackEndpointSelection
    ? (selectedEndpoint?.name || (state.playbackEndpointsLoading ? "正在核对播放设备…" : "所选播放设备不可用"))
    : state.defaultPlayback || (state.defaultPlayback === undefined
      ? "正在识别播放设备…" : "暂未识别到播放设备"));
  const output = $("setupPlayback");
  const label = adaptive && running && !current ? "正在打开游戏进程…" : source;
  if (output.value !== label) output.value = label;
  output.title = label;
  $("setupPlaybackHint").textContent = adaptive && running ? "播放增益按游戏进程名和方案保存"
    : explicitEndpoint && !running
      ? (state.playbackEndpointsLoading ? "正在读取播放设备…" : endpointMissing ? "所选播放设备不可用；请重新选择，不会回退。" : state.playbackEndpointHint)
      : explicitEndpoint && running && !current ? "正在等待所选播放设备…"
      : current ? "会话正在使用的播放设备" : "Windows 默认播放设备";
}

export function flydigiSetupCopy(source) {
  switch (source) {
    case "process": return {title:"跟随指定进程",start:"让游戏或音乐播放器先发出声音，选中上方进程后启动。其他电脑声音不会触发。"};
    case "rear": return {title:"四声道后置 PCM",start:"明确选择四声道端点后启动；尚非已验证游戏原生触觉。"};
    case "apex-ring": return {title:"外部授权 PCM / 分组混音",start:"准备并授权外部提供端、选择明确 PCM 分组或已授权映射，然后启动。无源不回退。"};
    case "telemetry": return {title:"Forza 公开 UDP 遥测",start:"在游戏设置开启 Data Out，填入上方本机地址、端口和对应协议后启动。无需播放声音。"};
    default: return {title:"全电脑声音",start:"明确勾选全电脑声音后，点「开始全电脑音频」。系统提示音等也会触发。"};
  }
}
function renderBasic(target, running, ds) {
  const response = $("audioResponse").value;
  const pure = !ds && state.mode === "audio" && sourceModeOf(state.profile) === "pure";
  const grip = !ds && !pure && !!state.profile && !$("gripGain").disabled;
  const native = gameOnly();
  const ready = !!target && !state.serviceDisconnected;
  const flydigi = target?.brand === "flydigi" && target?.provider === "flydigi";
  const ownRun = running && state.activeDevice?.id === target?.id;
  const flydigiCopy = flydigi || usesRearPcm() || usesApexRing() ? flydigiSetupCopy(ownRun ? state.session?.audioSourceScope : flydigiSource()) : null;
  const snapshot = !target && !state.demo && !!state.selectedId;
  const text = (id, value) => { if ($(id).textContent !== value) $(id).textContent = value; };
  const icon = ds ? "#i-controller" : "#i-tune";
  if ($("basicIcon").getAttribute("href") !== icon) $("basicIcon").setAttribute("href", icon);
  text("basicTitle", snapshot ? "手柄已断开" : !ready ? "先试试预览模式" : ds ? "DualSense 兼容" : pure ? "物理直通（纯净）" : native ? "游戏原生震动"
    : flydigiCopy ? flydigiCopy.title : response === "forza" ? "地平线 5 遥测" : usesLegacyAdapter() ? "授权本机适配器" : usesGameAudio() ? "跟随指定进程" : "全电脑声音");
  text("basicHint", state.serviceDisconnected ? "请从托盘重新打开控制台。"
    : snapshot ? "草稿已保留；重新连接同一手柄后恢复。当前不能保存、复位或启动。"
    : !target ? "无需手柄即可预览。连接后会自动识别手柄。"
    : ds && running ? "在「手柄测试」确认按键输入。停止兼容后可切回音频触觉。"
    : ds ? "启动后，支持 DualSense 的游戏可识别虚拟手柄。摇杆和扳机参数可在专业配置中调整。"
    : pure ? "本应用不接管游戏震动，也不主动写马达；全局防休眠心跳与只读状态/电量查询独立运行，不会被自动关闭。请在游戏内开启震动，页面保持停止态。"
    : native ? "在游戏中开启震动，或恢复推荐配置体验音频触觉。"
    : response === "forza" ? "请在专业配置查看游戏数据输出设置。"
    : $("gripSource").value === "split" ? "握把由游戏控制，音频只补充其他部位。可在专业配置中调整。"
    : running ? "点保存应用力度。关闭网页后仍会运行，点顶部按钮停止。"
    : flydigiCopy ? flydigiCopy.start
    : usesLegacyAdapter() ? "启动已授权的本机适配器；等待数据时不产生音频震动。" : usesGameAudio() ? "让游戏或音乐播放器先发出声音，选择相应进程后启动。其他电脑声音不会触发。"
    : usesExplicitPlaybackEndpoint() ? (state.playbackEndpointSelection ? "仅采集所选播放设备的全部声音；不会更改 Windows 输出设备。" : "当前使用 Windows 默认播放设备；可在「播放设备」中选择耳机，不会更改 Windows 输出。")
    : "明确勾选全电脑声音，点「开始全电脑音频」。系统提示音等也会触发。");
  $("basicStrength").hidden = !grip || !ready;
  $("basicGain").disabled = !grip || !ready || state.loading || state.saving || state.resetting;
  if ($("basicGain").value !== $("gripGain").value) {
    $("basicGain").value = $("gripGain").value;
    text("basicValue", $("basicGain").value + "%");
  }
  $("basicSave").hidden = !ready || (!grip && !state.dirty.has(state.mode));
  $("basicSave").disabled = $("saveProfile").disabled;
  $("basicReset").hidden = ds || !ready || running || (grip && response === (target?.nativeRhythm ? "rhythm" : "continuous"));
  $("basicReset").disabled = $("resetProfile").disabled || state.busy;
  if ($("quickGuide").open) document.dispatchEvent(new Event("bth:guide"));
}

export function dsAudioStatus(session) {
  switch (session.dualSenseAudio) {
    case "starting": return "正在连接系统音频…";
    case "ready": return `系统音频输入 ${session.dualSenseAudioLevel ?? 0}%`;
    case "reconnecting": return "正在重连系统音频…";
    case "error": return "音频不可用，DS 继续运行";
    default: return "Sony DualSense · USB/IP";
  }
}

// Only the audio-driven native engines are described as audio native haptics.
// The FH5 telemetry engine and the XInput/continuous engine keep the generic
// output-rate label because they are not driven by the audio capture path.
const AUDIO_NATIVE_ENGINES = [
  "Rust · 四通道节奏",
  "Rust · 六通道节奏",
  "Rust · 自适应游戏触觉",
];

export function sessionRateStatus(session, virtual, disconnected = false) {
  const audioNative = !virtual && AUDIO_NATIVE_ENGINES.includes(session?.engine);
  const label = virtual ? "虚拟 DS 报告刷新率"
    : audioNative ? "音频原生触觉指令发送率" : "触觉输出刷新率";
  const unit = audioNative ? "条/秒" : "Hz";
  const value = virtual ? session?.virtualReportRateHz : session?.outputRefreshRateHz;
  const running = session?.running === true;
  const ready = virtual
    ? session?.state === "running" && running && session?.dualSenseStage === "native-ready"
    : running;
  const fresh = Number.isFinite(value);
  let status = "idle";
  let text = "—";
  if (disconnected) {
    status = "disconnected";
    text = "连接中断";
  } else if (ready && fresh) {
    status = "valid";
    text = `${value.toFixed(1)} ${unit}`;
  } else if (session?.state === "starting") {
    status = "starting";
    text = "测量中…";
  } else if (running) {
    status = "waiting";
    text = "等待数据";
  }
  return { label, unit, state: status, text, value: fresh ? value : null, audioNative };
}

export function receiverStartupText(session) {
  if (!session || !(session.receiverProcess === true || session.receiverValidation === true) || session.state !== "starting" || session.receiverStartupPhase !== "motion-window") return null;
  const ms = session.receiverStartupRemainingMs;
  if (!Number.isInteger(ms) || ms < 0 || ms > 3000) return "正在等待左摇杆活动确认状态，不会提前开启输出。";
  if (ms === 0) return "本次左摇杆确认窗口已结束，正在等待核验结果。";
  return `现在反复转动左摇杆，不要固定在一个方向（剩余 ${(ms / 1000).toFixed(1)} 秒）。`;
}

export function renderSession(session) {
  renderReceiverValidation();
  if (!session) return;
  const otherTarget = activeSession() && state.activeDevice && state.activeDevice.id !== state.selectedId;
  const sound = !otherTarget && !state.serviceDisconnected && session.sound;
  const sides = ["无","左","右","双侧"];
  const sources = ["系统或进程","等待适配器 · 无有效输出","独立音轨","原生触觉","端口占用 · 无有效输出"];
  const flydigiSound = editableDevice()?.brand === "flydigi";
  if (flydigiSound) {
    const enabled = state.profile?.voiceFilter === "balanced" || state.profile?.voiceFilter === "strict"
      || state.profile?.harmonicSuppression || state.profile?.autoGain;
    $("soundStatus").textContent = !enabled ? "双握把分层包络 · 可选声音前端未启用"
      : sound ? [sound.unavailable ? "语音模型不可用 · 已回退" : "声音前端运行中",
          state.profile?.voiceFilter !== "off" ? "语音检测 " + sound.voice + "%" : "语音抑制关闭",
          "保护 " + sides[sound.protected], "静音 " + sides[sound.muted], "自动增益 " + sound.gainDb + " dB"].join(" · ")
        : "等待真实声音前端状态";
  } else {
  $("soundStatus").textContent = sound
    ? [sources[sound.source], sound.unavailable ? "语音模型不可用，已放行" : "语音概率 " + sound.voice + "%",
        "保护 " + sides[sound.protected], "抑制 " + sides[sound.muted], "补偿 " + sound.gainDb + " dB"].join(" · ")
    : "本地识别对白，建议开启冲击保护。强力档可能减弱对白中的细小动作。";
  }
  $("sessionTargetNotice").hidden = !otherTarget;
  $("sessionTargetNotice").textContent = otherTarget
    ? `${state.activeDevice.name} 正在运行。修改只保存到当前所选设备，停止按钮控制正在运行的手柄。`
    : "";
  const rate = $("outputRefreshRate");
  const sessionActive = activeSession(session);
  const runningMode = session.engine === "DualSense 桥接" ? "dualsense" : "audio";
  if (sessionActive && !otherTarget && state.mode !== runningMode) {
    state.mode = runningMode;
    updateModeAvailability();
    renderSaveState();
  }
  const virtual = sessionActive ? runningMode === "dualsense" : state.mode === "dualsense";
  const pureSource = !virtual && state.mode === "audio" && sourceModeOf(state.profile) === "pure";
  const sourceBlock = !virtual && state.mode === "audio"
    ? sourceModeStartBlocker(state.profile, editableDevice()) : "";
  const dsReady = virtual && bridgeReady(session);
  const rateStatus = sessionRateStatus(session, virtual, state.serviceDisconnected);
  $("refreshRateLabel").textContent = rateStatus.label;
  rate.textContent = rateStatus.text;
  rate.title = rateStatus.state === "valid"
    ? virtual ? "由桥接报告的 ds_writes 与实际测量时长计算，表示虚拟 DualSense 输入报告的写入频率，不代表游戏已收到。"
      : rateStatus.audioNative ? "约一秒内音频原生触觉通道成功发送的指令条数；同一轮可能发送多条，不代表马达或输入刷新率。"
      : "最近一秒成功提交到手柄的触觉输出次数；输出不变时会减少发送，不代表 USB 硬件回报率。"
    : rateStatus.state === "waiting" ? "等待引擎上报新的刷新率；超过约 3 秒未更新的旧值不再显示。"
    : rateStatus.state === "starting" ? "会话正在启动，等待第一份有效测量。"
    : rateStatus.state === "disconnected" ? "服务连接中断，无法确认当前会话状态。"
    : "启动触觉会话后测量。";
  const chip = $("sessionChip");
  const label = chip.querySelector("span:last-child");
  const dot = chip.querySelector(".status-dot");
  const legacyRace=telemetryStatus(session).north;
  const typedRace=session.flydigiRequestedSource==="telemetry"||session.flydigiEffectiveSource==="telemetry";
  const racing=legacyRace||typedRace;
  const labels = {
    stopped: "未启动",
    starting: "启动中",
    running: "运行中",
    waiting: racing && session.padBound ? "等待遥测" : "等待绑定",
    reconnecting: "重连音频",
    stopping: "停止中",
    restoring: "恢复设备",
    error: "异常"
  };
  label.textContent = state.serviceDisconnected ? "连接中断" : labels[session.state] || session.state;
  const remaining = session.receiverRemainingSeconds;
  if (!state.serviceDisconnected && session.receiverProcess === true && ["running", "starting"].includes(session.state)
      && Number.isInteger(remaining) && remaining >= 0 && remaining <= 900) {
    label.textContent += " · 剩余 " + String(Math.floor(remaining / 60)).padStart(2, "0")
      + ":" + String(remaining % 60).padStart(2, "0");
  }
  chip.className = `state-chip ${session.state}`;
  dot.className = `status-dot ${session.state === "running" ? "on" : session.state === "error" ? "error" : session.state === "stopped" ? "" : "warn"}`;
  $("liveTitle").textContent = virtual ? "DualSense 兼容状态" : "实时触觉状态";
  $("liveAudioGrid").hidden = virtual;
  $("liveAudioFooter").hidden = virtual || racing;
  $("waveform").setAttribute("aria-label", racing ? "最近遥测反馈强度" : "最近音频输入电平");
  $("waveform").hidden=typedRace;
  $("waveAxis").hidden=typedRace;
  const typedTelemetry=$("flydigiTelemetryLiveNote");
  typedTelemetry.hidden=!(sessionActive&&(typedRace||legacyRace));
  if(typedRace||legacyRace){
    const status=telemetryStatus(session);
    typedTelemetry.textContent=status.format+" · "+(status.port?"127.0.0.1:"+status.port+" · ":"")+status.phase+" · "+status.counts+"。仅本机来源，不认证游戏进程；实际输出见右侧。";
  }
  $("liveDualSense").hidden = !virtual;
  $("dsLiveState").textContent = dsReady ? "桥接已就绪" : label.textContent;
  $("dsAudioStatus").textContent = virtual && sessionActive && !state.serviceDisconnected
    ? dsAudioStatus(session) : "Sony DualSense · USB/IP";
  renderDsChecks(session, state.drivers);
  $("dsLiveRate").textContent = virtual ? rateStatus.text : "— Hz";
  $("liveMessage").textContent = state.serviceDisconnected ? "服务连接中断，无法确认当前会话状态。" : receiverStartupText(session) || session.message || (virtual
    ? dsReady ? "桥接报告已就绪。请在手柄测试确认游戏输入，并在游戏内分别测试触觉和扳机。" : "启动兼容后可检查虚拟手柄连接和报告刷新率。"
    : session.running ? "音频触觉输出正在运行。"
    : pureSource ? "纯净模式：游戏物理 XInput 直通，本应用未启动会话。"
    : "启动后可查看音频输入与各通道输出。");
  $("engineLabel").textContent = session.engine;
  $("livePanel").classList.toggle("idle", session.state === "stopped" && !state.serviceDisconnected);
  renderSetupPlayback();
  // The ordinary player sees the countdown beside the source/start controls,
  // not only in the live diagnostics panel further down the page.
  if (!otherTarget && !state.serviceDisconnected && ["starting", "error"].includes(session.state)
      && (session.receiverProcess === true || session.receiverValidation === true)) {
    $("setupPlaybackHint").textContent = receiverStartupText(session) || session.message || "正在准备无线手柄。";
  }
  const gain = $("playbackGain");
  gain.disabled = session.receiverProcess===true || session.receiverValidation===true || otherTarget || virtual || racing || !session.playbackGeneration || session.playbackGainPending || state.gainSaving;
  $("audioGainWarning").hidden = virtual || racing || !session.running || session.playbackGain <= 6;
  $("resetPlaybackGain").disabled = gain.disabled;
  if (state.gainEditRevision === null || state.gainEditRevision !== session.playbackRevision) {
    gain.value = session.playbackGain;
    $("playbackGainValue").textContent = session.playbackGainPending ? "正在恢复增益…" : `${session.playbackGain} dB`;
  }

  renderRace(session, virtual, legacyRace && sessionActive && session.nativeTelemetryFormat !== "fm-sled");
  renderDiagnostics(session, virtual, racing);
  renderDiagnosticsV1(session, virtual);
  const lightbar = virtual && session.running && !otherTarget && !state.serviceDisconnected
    ? lightbarLabel(session.lightbar) : null;
  const lightbarBox = $("dsLightbar");
  if (lightbarBox) {
    lightbarBox.hidden = !lightbar;
    $("dsLightbarSwatch").style.color = lightbar?.css ?? "transparent";
    $("dsLightbarText").textContent = lightbar?.text ?? "";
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
  if (!virtual && !typedRace) drawWaveform(session.history || [],legacyRace);
  const historySeconds = Number.isFinite(session.historyDurationSeconds) ? Math.max(0, session.historyDurationSeconds) : 0;
  $("waveHistoryStart").textContent = historySeconds ? `−${historySeconds.toFixed(1)} 秒` : "—";
  $("waveHistoryMiddle").textContent = historySeconds ? `−${(historySeconds / 2).toFixed(1)} 秒` : "—";
  renderTriggerOutput(otherTarget ? {} : session);

  const button = $("sessionButton");
  const running = activeSession();
  const stopUnavailable = state.busy || state.motorTesting || ["stopping", "restoring"].includes(session.state);
  $("dsAudioRow").hidden = state.mode !== "dualsense";
  $("dsAudioVibration").disabled = !!running || state.busy || state.loading || state.saving || !state.dualSense;
  if ($("dsSystemAudio")) {
    $("dsSystemAudio").disabled = $("dsAudioVibration").disabled || !$("dsAudioVibration").checked;
    $("dsSystemAudioRow").hidden = !$("dsAudioVibration").checked;
  }
  $("previewOpen").disabled = !!running || state.busy || state.loading || state.motorTesting || pureSource;
  $("nodeSolo").disabled = $("previewOpen").disabled;
  $("engineTrial").disabled = $("previewOpen").disabled;
  $("previewOpen").title = running ? "请先停止当前会话，再进入离线预览"
    : pureSource ? "纯净模式不运行音频处理；切回自定义或深感后再试算"
    : "无需连接手柄，单独试调各通道";
  $("livePanel").hidden = otherTarget || (state.demo && !running);
  const target = selectedDevice();
  const missingTarget = !state.demo && !target && !!state.selectedId;
  updateGameAvailability();
  const presetLocked = savedMixLocked();
  for (const apply of $("presetList").querySelectorAll("[data-apply-mix]")) {
    if (apply.disabled !== presetLocked) apply.disabled = presetLocked;
  }
  const quickMotor = !pureSource && !!target?.nativeRhythm && target.access === "ready" && !target.sessionAttached && !running;
  $("setupDevice").disabled = !state.devices.length || state.loading || stopUnavailable || state.saving || state.presetsBusy;
  const ds = state.mode === "dualsense";
  if($("setupDsGameRow")){$("setupDsGameRow").hidden=!ds;$("setupDsGame").disabled=!!running||state.busy;$("setupDsGameRefresh").disabled=!!running||state.busy;}
  $("setupMotorTest").hidden = ds || pureSource || (!!target && !quickMotor);
  $("setupMotorTest").disabled = !quickMotor || stopUnavailable || state.loading;
  $("setupMotorTest").querySelector("span").textContent = state.motorTesting ? "测试中…" : "测试震动";
  $("setupGamepadTest").hidden = !ds && (!target || quickMotor);
  const stop = $("topbarStop");
  stop.hidden = !running;
  stop.disabled = stopUnavailable;
  const retryStop = session.state === "error" && session.workerActive;
  $("topbarStopLabel").textContent = retryStop ? "重试停止" : virtual ? "停止 DS 兼容" : racing ? "停止遥测" : "停止音频震动";
  const bridgeIssue = ds && !running ? dsStartIssue(target, state.devices, state.drivers, isolationRequested()) : "";
  const readOnly = !running && !virtual && !pureSource && target ? flydigiReadOnlyOutput(target) : null;
  const reasonEl = $("setupOutputBlockReason");
  if (reasonEl) {
    reasonEl.textContent = readOnly?.reason || "";
    reasonEl.hidden = !readOnly;
  }
  button.title = bridgeIssue || readOnly?.reason || (!running ? sourceBlock : "");
  button.disabled = running ? stopUnavailable : state.busy || state.motorTesting || !target || !hasModeProfile() || state.loading || state.saving || state.resetting || !!bridgeIssue
    || (!running && dsGameBlocked()) || (!running && !!sourceBlock) || (gameOnly() && !state.dirty.has("audio")) || (!running && sourceTargetBlocked());
  button.classList.toggle("stop", running);
  button.querySelector("use").setAttribute("href", running ? "#i-stop" : "#i-play");
  button.querySelector("span").textContent = running
    ? retryStop ? "重试停止" : session.state === "restoring" ? "正在恢复实体手柄…" : session.state === "stopping" ? "正在停止…" : virtual ? "停止 DualSense 兼容" : racing ? "停止遥测" : "停止音频震动"
    : pureSource ? "物理直通 · 无需启动"
    : readOnly ? readOnly.label : sourceBlock ? "来源模式不可用"
    : gameOnly() ? (state.dirty.has("audio") ? "保存原生模式" : "游戏控制震动")
    : state.mode === "dualsense" ? (dsGameBlocked()?"请先重新选择游戏":dsGameTarget()&&dsGameTarget()!=="manual"?"启动 DualSense（游戏绑定）":"启动 DualSense 兼容") : systemSourceBlocked() ? "请先明确选择音源" : ($("audioResponse").value === "forza" || usesTelemetry()) ? "启动遥测" : audioSourceScope() === "system" ? "开始全电脑音频" : usesLegacyAdapter() ? "启动专用适配器" : usesGameAudio() ? (hardwareCapabilities(editableDevice()).receiverProcessEligible ? "启动无线指定进程 · 15分钟" : "启动指定进程触觉") : "启动音频震动";
  const device = editableDevice();
  const dsState = currentDsDecision(device);
  applyDsDecision(dsState);
  document.querySelectorAll(".segmented button[data-mode]").forEach((item) => {
    const unsupported = item.dataset.mode === "dualsense" && !dsState.canSelect;
    item.disabled = unsupported || running || ["starting", "stopping"].includes(session.state);
    if (item.dataset.mode === "dualsense") item.title = dsState.canSelect ? "" : dsState.reason || "";
  });
  $("audioResponse").disabled = running || state.loading;
  updateFlydigiGripStyleControl(device);
  syncResponsePicker();
  $("resetProfile").disabled = running || state.loading || state.saving || state.resetting || state.motorTesting || !hasModeProfile() || missingTarget;
  $("restoreProfile").disabled = state.demo || $("resetProfile").disabled;
  renderBasic(target, running, ds);
  renderBasicMotion(ds ? currentDsDecision(editableDevice()) : null, session, state.dualSense);
  $("applyMusicRhythm").disabled = running || state.loading || pureSource || (!state.demo && !device?.nativeRhythm);
  updateSourceModeControls();
}

function drawWaveform(history,legacyRace=false) {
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
    context.fillText(legacyRace?"等待遥测数据":"等待音频输入", 18, height / 2 + 5);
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

function renderRace(session, virtual, live) {
  const dashboard = $("raceDashboard");
  if($("raceFormat"))$("raceFormat").textContent=(session.nativeTelemetryFormat||"fh5").toUpperCase();
  if($("racePort"))$("racePort").textContent="UDP · 127.0.0.1:"+(session.nativeTelemetryPort||5300);
  const visible = !virtual && selectedDevice()?.brand!=="flydigi" && (live || (!activeSession(session) && $("audioResponse").value === "forza"));
  dashboard.hidden = !visible;
  if (!visible) return;
  const slot = $(live ? "liveRaceSlot" : "raceSlot");
  if (dashboard.parentElement !== slot) slot.append(dashboard);
  const data = live && !state.serviceDisconnected && session.running && session.state === "running"
    ? session.diagnostics?.race : null;
  dashboard.classList.toggle("receiving", !!data);
  $("raceState").textContent = state.serviceDisconnected ? "服务已断开" : data ? "正在接收" :
    !live ? "尚未启动" : session.state === "stopping" ? "停止中" : "等待有效数据";
  $("raceSpeed").textContent = data?.speedKmh ?? "—";
  $("raceGear").textContent = data ? (data.gear === 0 ? "R" : data.gear === 11 ? "N" : data.gear) : "—";
  const sweep = Math.min(100, (data?.speedKmh ?? 0) / 4);
  $("speedSweep").setAttribute("stroke-dasharray", sweep + " 100");
  for (const key of ["throttle", "brake"]) {
    $(key === "throttle" ? "raceThrottle" : "raceBrake").value = data?.[key] ?? 0;
    $(key + "Value").textContent = data ? data[key] + "%" : "—";
  }
}

const channelNames = ["左肩", "右肩", "左握把", "右握把", "左扳机", "右扳机"];

export function lightbarLabel(lightbar) {
  if (!lightbar) return null;
  const clamp = n => Math.max(0, Math.min(255, Math.round(Number(n) || 0)));
  const { state, r, g, b } = lightbar;
  if (state === "rgb") {
    const [red, green, blue] = [clamp(r), clamp(g), clamp(b)];
    return { css: `rgb(${red}, ${green}, ${blue})`, text: `主机请求色 · RGB ${red},${green},${blue}` };
  }
  if (state === "black") return { css: "#000", text: "主机请求色 · 黑色（关闭灯条）" };
  if (state === "released") return { css: "transparent", text: "主机请求色 · 已释放控制权，历史已清除" };
  if (state === "none") return { css: "transparent", text: "主机请求色 · 待确认（尚未收到指令）" };
  return null;
}

const audioLayers = ["audioIn", "dspOut", "gatedOut", "scheduled", "writeOk", "felt"];
const inputLayers = ["physical", "mapped", "submitted", "virtualObserved", "gameAction"];
const layerNames = {
  audioIn: "音频输入", dspOut: "DSP 输出", gatedOut: "门控后电平", scheduled: "调度指令", writeOk: "成功写入",
  felt: "实体触感", physical: "实体按键", mapped: "映射后输入", submitted: "已提交",
  virtualObserved: "虚拟端可见", gameAction: "游戏动作"
};

export function diagnosticsV1Summary(data, virtual) {
  const layers = virtual ? inputLayers : audioLayers;
  return layers.map(layer => {
    const item = data?.layers?.[layer];
    const observed = item?.state === "observed" && item.count > 0;
    const failed = item?.state === "failed" || item?.failed > 0;
    return {
      layer, name: layerNames[layer], count: observed ? item.count : 0,
      failed: failed ? (item?.failed ?? 0) : 0,
      state: failed ? "failed" : observed ? "observed" : "pending",
      label: failed ? `检测到异常 ${item?.failed ?? 0} 次` : observed ? `已观测 ${item.count} 次` : "待确认"
    };
  });
}

function renderDiagnosticsV1(session, virtual) {
  const panel = $("diagnosticsV1Panel");
  const data = session.diagnosticsV1;
  panel.hidden = !data || state.serviceDisconnected;
  if (panel.hidden) return;
  const run = String(data.runId || "").slice(0, 8);
  $("diagnosticsV1Summary").textContent = `会话 ${run} · 丢弃 ${data.dropped || 0} · 最近 ${((data.tMonoMs || 0) / 1000).toFixed(1)} 秒`;
  const host = $("diagnosticsV1Rows");
  host.replaceChildren(...diagnosticsV1Summary(data, virtual).map(row => {
    const item = document.createElement("div");
    item.dataset.layer = row.layer;
    item.className = `diag-layer ${row.state}`;
    item.textContent = `${row.name} · ${row.label}`;
    return item;
  }));
}

function renderDiagnostics(session, virtual, racing) {
  const data = session.diagnostics;
  const panel = $("outputDiagnostics");
  panel.hidden = virtual || !data || state.serviceDisconnected;
  if (panel.hidden) return;
  const peak = Math.max(...data.peaks);
  $("diagnosticSummary").textContent = peak ? channelNames[data.peaks.indexOf(peak)] + " · 峰值 " + peak + "%" : "当前静默";
  if (!panel.open) return;
  const rows = $("diagnosticRows");
  if (!rows.children.length) {
    for (const label of channelNames) {
      const row = document.createElement("div");
      const name = document.createElement("strong");
      name.textContent = label;
      const graph = document.createElement("canvas");
      graph.width = 480; graph.height = 60;
      graph.setAttribute("aria-label", label + "输出趋势");
      row.append(name, graph, document.createElement("output"), document.createElement("span"), document.createElement("small"));
      rows.append(row);
    }
  }
  const adaptive = session.engine === "Rust · 自适应游戏触觉";
  const gripOnly = selectedDevice()?.gripContinuous === true;
  for (const [i, row] of Array.from(rows.children).entries()) {
    row.hidden = gripOnly ? (i < 2 || i >= 4) : (i < 2 && selectedDevice()?.shoulders === false);
    const [, graph, value, reason, count] = row.children;
    value.textContent = "峰值 " + data.peaks[i] + "%";
    count.textContent = "触发 " + data.counts[i] + " 次";
    row.classList.toggle("has-signal", data.peaks[i] > 0);
    const source = racing ? (i < 2 ? "换挡或路面冲击" : "悬架冲击") :
      adaptive ? (i < 2 ? "瞬态冲击" : "余震或短击") : "节奏脉冲";
    reason.textContent = ["无有效信号", "已关闭或强度为零", "等待按下", "未绑定手柄", source,
      "持续阻力", racing ? "滑移估算" : "扳机反冲"][data.reasons[i]];
    const ctx = graph.getContext("2d");
    ctx.clearRect(0, 0, 480, 60);
    ctx.fillStyle = getComputedStyle(graph).color;
    for (let k = 0; k < 48; k++) {
      const height = Math.round((data.history[k + data.history.length - 48]?.[i] ?? 0) * .56);
      ctx.globalAlpha = height ? .55 + .45 * k / 47 : .24;
      ctx.fillRect(k * 10 + 1, 58 - Math.max(2,height), 7, Math.max(2,height));
    }
  }
}
