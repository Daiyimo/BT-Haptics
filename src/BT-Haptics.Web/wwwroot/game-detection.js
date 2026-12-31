// SPDX-License-Identifier: GPL-3.0-only
import { request } from "./api.js";
import { $, state } from "./state.js";
import { selectedDevice } from "./ui.js";
import { dsGameTarget, usesGameAudio } from "./session-view.js";
import { capabilityControls } from "./hardware-capabilities.js";
import { runningResult, sessionEvidence } from "./game-detection-model.js";

export function bindGameDetection() {
  const page=$("game-detection"); if(!page)return;
  let generation=0, timer=0, controller=null, iconId="", objectUrl="", iconReady=false;
  const visible=()=>!document.hidden&&!page.hidden;
  function clearIcon() {
    iconId="";iconReady=false;const img=$("gameDetectionIcon");img.hidden=true;img.removeAttribute("src");
    if(objectUrl)URL.revokeObjectURL(objectUrl);objectUrl="";
    $("gameDetectionIconState").textContent="无可确认的游戏小图";
  }
  function stop() {
    ++generation;clearTimeout(timer);controller?.abort();controller=null;clearIcon();
  }
  async function icon(row,gen,signal){
    if(!row){clearIcon();return;}if(iconId===row.id&&iconReady)return;
    clearIcon();iconId=row.id;
    try{
      const data=await request("/api/games/process-icon/"+encodeURIComponent(row.id).replace(/%3A/i,":"),{cache:"no-store",signal});
      if(gen!==generation||iconId!==row.id)return;
      if(typeof data?.ico!=="string"||!data.ico.length||data.ico.length>175000){$("gameDetectionIconState").textContent="当前游戏进程没有可用的本地图标";iconReady=true;return;}
      const bytes=Uint8Array.from(atob(data.ico),c=>c.charCodeAt(0));
      const url=URL.createObjectURL(new Blob([bytes],{type:"image/x-icon"}));objectUrl=url;
      const img=$("gameDetectionIcon");img.alt=row.titles[0]+"的进程图标";
      img.src=url;await img.decode();
      if(gen===generation&&iconId===row.id&&url===objectUrl){img.hidden=false;iconReady=true;$("gameDetectionIconState").textContent="来自当前游戏 EXE 的图标";}
    }catch{if(gen===generation&&iconId===row.id){clearIcon();$("gameDetectionIconState").textContent="本地图标不可用";}}
  }
  function paint(result,audio){
    const row=result.kind==="unique"?result.rows[0]:null;
    const kind={none:"未发现已知游戏",unique:"发现唯一进程候选",ambiguous:"识别冲突，不能确定唯一游戏",unavailable:"识别不可用或快照不完整"}[result.kind];
    $("gameDetectionStatus").textContent=kind+(row?"："+row.titles[0]:"");
    $("gameDetectionMatches").replaceChildren(...result.rows.map(r=>{
      const li=document.createElement("li");li.textContent=r.titles.join(" / ")+" · "+r.name+" · PID "+r.pid;return li;
    }));
    $("gameDetectionAudio").textContent=!row?"没有唯一游戏可核对":audio===null?"音频会话状态不可用":audio.some(p=>p.id===row.id)?"该实例有 Windows 音频会话；不代表正在发声":"已发现进程，尚未看到此实例的音频会话";
    const chosen=state.mode==="dualsense"?dsGameTarget():usesGameAudio()?state.audioProcessId:null;
    $("gameDetectionSelected").textContent=chosen==="manual"?"DS 手动模式，不绑定游戏":row&&chosen===row.id?"工作台已选中该进程实例":chosen?"工作台已有其他或未确认的目标":"工作台尚未选中游戏进程";
    $("gameDetectionActive").textContent=state.serviceDisconnected?"服务已断开，当前会话不可确认":sessionEvidence(state.session,result,state.activeDevice?.id,state.selectedId);
    const d=selectedDevice(),c=capabilityControls(d);
    $("gameDetectionTrigger").textContent=!d?"未选择设备":d.brand==="flydigi"&&(d.modelCode==="APEX5"||d.hardwareCapabilities?.model?.code==="APEX5")?"八爪鱼5有机械力反馈扳机；本版本未开放写入，有线和无线都不会由游戏识别启用":c.mechanicalResistance?"设备支持机械力反馈；目录命中不代表游戏已发来扳机信号":c.triggers?"该设备有扳机震动能力，不能据此确认游戏已发来力反馈":"未确认可控扳机";
    return row;
  }
  async function refresh() {
    if(!visible())return;
    const gen=++generation;clearTimeout(timer);controller?.abort();
    controller=new AbortController();const options={signal:controller.signal,cache:"no-store",timeoutMs:4000};
    try{
      const [snapshot,audio]=await Promise.all([request("/api/games/running",options),request("/api/audio/processes",options).catch(()=>null)]);
      if(gen!==generation||!visible())return;
      const row=paint(runningResult(snapshot),Array.isArray(audio)?audio:null);await icon(row,gen,options.signal);
    }catch{if(gen===generation&&visible()){paint({kind:"unavailable",rows:[]},null);clearIcon();}}
    finally{if(gen===generation&&visible())timer=setTimeout(refresh,4000);}
  }
  function route(){stop();if(visible()){paint({kind:"unavailable",rows:[]},null);$("gameDetectionStatus").textContent="正在识别…";refresh();}}
  $("gameDetectionRefresh").addEventListener("click",refresh);
  document.addEventListener("bth:route",route);
  document.addEventListener("visibilitychange",route);
  window.addEventListener("pagehide",stop);
}
