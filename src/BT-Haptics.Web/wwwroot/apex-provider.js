// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import {request,toast} from "./api.js";
import {$,state,activeSession} from "./state.js";
let snapshot={stage:"idle"},pending=false,polling=false,groupsKey="",generation=0,requestedVisible=false,lastStatusAt=0;
const el=id=>$(id);
const endpoint="/api/apex-provider/";
const visible=()=>!!el("apexProviderPanel")&&!el("apexProviderPanel").hidden;
function sameDevice(){return snapshot.deviceId===state.selectedId;}
function stage(){return snapshot.stage||"idle";}
function isTerminal(){return stage()==="idle"||(["stopped","error"].includes(stage())&&snapshot.relayReaped!==false);}
function shouldShow(){return requestedVisible||!isTerminal()||snapshot.cleanupUnknown===true;}
function updateVisibility(){if(el("apexProviderPanel"))el("apexProviderPanel").hidden=!shouldShow();}
export function managedApexTargetAllowed(mapping,identity){
  if(!/^Local\\BTHaptics-Apex-/i.test(mapping??"")) return true;
  return lastStatusAt!==0&&Date.now()-lastStatusAt<=3000&&!pending&&sameDevice()&&stage()==="ready"&&
    snapshot.mapping===mapping&&snapshot.identity===identity;
}
function show(id,yes){if(el(id))el(id).hidden=!yes;}
function label(id,text){if(el(id))el(id).textContent=text;}
export function providerModeAvailability(capabilities,groups){
 const pcm=(groups||[]).filter(g=>g.hasPcm===true).length;
 return {independent:capabilities?.groups===true&&capabilities?.independentPcm===true&&pcm>0,
  whole:capabilities?.wholeMix===true&&pcm===1};
}
export function providerPcmLabel(snapshot){
 if(snapshot?.cleanupUnknown)return "外部提供者停止未确认，请手动停止该受信任程序；未自动切换来源。";
 return ({waiting:"等待真实 PCM",active:"接收有效 PCM",silent:"收到静音 PCM",expired:"PCM 已断流"})[snapshot?.pcmPhase]||"等待真实 PCM";
}
function render(){
 if(!visible())return;
 const own=sameDevice(),stageName=stage(),terminal=isTerminal(),ready=own&&stageName==="ready"&&lastStatusAt!==0&&Date.now()-lastStatusAt<=3000;
 const desc={idle:"未运行。",starting:"准备本机只读分轨宿主。","waiting-peer":"等待手动启动已授权适配器。","approve-peer":"提供端已连接，尚未授权读取游戏。",approving:"核验提供端及明确游戏实例。","select-groups":"请选择注册的独立 PCM 组。",selecting:"等待提供端确认所选组。",ready:"正在接收已选音频源。",stopping:"正在停止。",unknown:"暂时无法确认提供端状态；不会使用旧映射。",stopped:"已停止。",error:"提供端失效，未回退其他音源。"};
 label("apexProviderStatus",(own||terminal?"":"另一只手柄的提供者，请先停止。 ")+(desc[stageName]||stageName)
  +(snapshot.peerImage?" · "+snapshot.peerImage.replaceAll(String.fromCharCode(92),"/").split("/").pop():"")+(snapshot.peerIdentity?" · "+snapshot.peerIdentity:"")
  +(ready?" · "+providerPcmLabel(snapshot)+" "+(snapshot.currentGroups||0)+" 组（累计 "+(snapshot.receivedGroups||0)+" 组）":"")
  +(ready?" · 源端丢块 "+(snapshot.producerDroppedBlocks||0)+"、过期帧 "+(snapshot.staleFrames||0)+"、窗口丢帧 "+(snapshot.windowDroppedFrames||0)+"、过期输出帧 "+(snapshot.expiredOutputFrames||0):"")
  +(snapshot.cleanupUnknown?" · "+providerPcmLabel(snapshot):""));
 const peerImage=snapshot.peerImage||"";
 if(el("apexProviderApprove"))el("apexProviderApprove").title=peerImage;
 el("apexProviderPrepare").disabled=pending||activeSession()||!terminal||!el("apexProviderGame").value;
 el("apexProviderGame").disabled=pending||activeSession()||!terminal;
 el("apexProviderGameRefresh").disabled=pending||activeSession()||!terminal;
 show("apexProviderPipeRow",own&&stageName==="waiting-peer");
 if(own&&stageName==="waiting-peer")label("apexProviderArgs",`--control ${snapshot.control} --audio ${snapshot.audio}`);
 show("apexProviderApprove",own&&stageName==="approve-peer");el("apexProviderApprove").disabled=pending;
 show("apexProviderGroups",own&&stageName==="select-groups");el("apexProviderSelect").disabled=pending||!Object.values(providerModeAvailability(snapshot.capabilities,snapshot.groups)).some(Boolean);
 if(own&&stageName==="select-groups"&&groupsKey!==snapshot.sessionId) {
  groupsKey=snapshot.sessionId;
  const list=el("apexProviderGroupList");list.replaceChildren();
    for(const g of snapshot.groups||[]){
    if(!g.hasPcm)continue;
    const row=document.createElement("div");row.className="field";
    const title=document.createElement("label"),check=document.createElement("input");check.type="checkbox";check.dataset.groupId=g.id;
    title.append(check,document.createTextNode(" "+g.name+" · "+(g.category||"未分类")+" · "+g.id+(g.containsChildren?"（包含子组；不重复叠加子组）":"")));
    const gain=document.createElement("input");gain.type="number";gain.min="0";gain.max="100";gain.step="1";gain.value="100";gain.dataset.gainGroup=g.id;
    gain.setAttribute("aria-label",g.name+" 触觉混合增益百分比");
    const gl=document.createElement("label");gl.append(document.createTextNode("增益 % "),gain);
    row.append(title,gl);list.append(row);
  }
  const availability=providerModeAvailability(snapshot.capabilities,snapshot.groups);
  const mode=el("apexProviderMixMode");
  mode.querySelector('[value="independent"]').disabled=!availability.independent;
  mode.querySelector('[value="whole"]').disabled=!availability.whole;
  mode.querySelector('[value="whole"]').title=availability.whole?"单一全混音 PCM":"只有明确支持且仅有一个 PCM 组时才可用";
  mode.title=availability.whole?"":"全混音须由提供者明确声明且仅有一个 PCM 组；不会推断来源。";
  mode.value=availability.independent?"independent":availability.whole?"whole":"";
 }
 show("apexProviderUse",ready&&!activeSession());el("apexProviderUse").disabled=pending;
 show("apexProviderStop",!terminal&&!!snapshot.sessionId);el("apexProviderStop").disabled=pending;
}
export function renderApexProvider(enabled){
 if(!el("apexProviderPanel"))return;
 requestedVisible=!!enabled;
 updateVisibility();
 if(visible())render();
}
function clearExpiredTarget(previous,next){
 if(previous.stage==="ready" && (next.stage!=="ready"||next.sessionId!==previous.sessionId||next.mapping!==previous.mapping||next.identity!==previous.identity) && !activeSession()
  && el("setupApexMapping")?.value===previous.mapping && el("setupApexIdentity")?.value===previous.identity){
  el("setupApexMapping").value="";el("setupApexIdentity").value="";
  el("setupApexIdentity").dispatchEvent(new Event("input",{bubbles:true}));
 }
}
async function refresh(){
 if(!el("apexProviderPanel")||document.hidden||polling||pending)return;
 // Discover a provider that was left alive by a closed page or source change.
 if(!visible()&&lastStatusAt&&Date.now()-lastStatusAt<2000)return;
 const requestGeneration=generation;polling=true;
 try{
  const data=await request(endpoint+"status",{cache:"no-store",timeoutMs:4000});
  if(!pending&&requestGeneration===generation){const previous=snapshot;snapshot=data||{stage:"error"};lastStatusAt=Date.now();clearExpiredTarget(previous,snapshot);updateVisibility();render();}
 }catch{
  if(!pending&&requestGeneration===generation&&stage()!=="idle"){
   const previous=snapshot;snapshot={...snapshot,stage:"unknown",mapping:null,identity:null,cleanupUnknown:true};lastStatusAt=0;
   clearExpiredTarget(previous,snapshot);updateVisibility();render();
  }
 }finally{polling=false;if(requestGeneration!==generation&&!pending)refresh();}
}
async function command(name,body){
 if(pending)return;pending=true;++generation;render();
 try{const previous=snapshot;snapshot=await request(endpoint+name,{method:"POST",body:JSON.stringify(body),timeoutMs:10000});lastStatusAt=Date.now();clearExpiredTarget(previous,snapshot);}
 catch(e){const previous=snapshot;snapshot={...snapshot,stage:"unknown",mapping:null,identity:null,cleanupUnknown:true};lastStatusAt=0;clearExpiredTarget(previous,snapshot);toast(e.message,true);}
 finally{pending=false;updateVisibility();render();refresh();}
}
export function bindApexProvider(){
 if(!el("apexProviderPanel"))return;
 el("apexProviderGameRefresh").addEventListener("click",async()=>{
  if(pending||activeSession())return;pending=true;const device=state.selectedId,revision=state.loadRevision;render();
  try{const list=await request("/api/audio/processes",{cache:"no-store"});if(device!==state.selectedId||revision!==state.loadRevision||!visible())return;
   const select=el("apexProviderGame");select.replaceChildren(new Option("请选择明确游戏进程",""));for(const p of list||[])select.add(new Option(`${p.name} · PID ${p.pid}`,p.id));
  }catch(e){toast(e.message,true);}finally{pending=false;render();}
 });
 el("apexProviderGame").addEventListener("change",render);
 el("apexProviderPrepare").addEventListener("click",()=>{
  if(activeSession()||!el("apexProviderGame").value||!isTerminal())return;
  command("prepare",{deviceId:state.selectedId,gameProcessId:el("apexProviderGame").value});
 });
 el("apexProviderApprove").addEventListener("click",()=>{
  if(!sameDevice()||stage()!=="approve-peer")return;
  if(!snapshot.peerImage){toast("无法核验实际提供者程序。",true);return;}
  if(!confirm("确认信任这个手动运行的本机程序，并授权它连接所选游戏音频。\n"+snapshot.peerImage+"\n"+snapshot.peerIdentity+"\n同 Windows 用户不是隔离沙箱；BT 不会自动启动或注入游戏。"))return;
  command("approve",{sessionId:snapshot.sessionId,identity:snapshot.peerIdentity});
 });
 el("apexProviderSelect").addEventListener("click",()=>{
  if(!sameDevice()||stage()!=="select-groups")return;
  const ids=Array.from(el("apexProviderGroupList").querySelectorAll("input:checked"),x=>x.dataset.groupId);
  if(!ids.length){toast("请选择明确真实 PCM 组。",true);return;}
  if(ids.length>8){toast("最多选择 8 个真实 PCM 分组。",true);return;}
  const mode=el("apexProviderMixMode").value;if(!providerModeAvailability(snapshot.capabilities,snapshot.groups)[mode]){toast("该来源模式不可用。",true);return;}
  const groupGains=Object.create(null);
  for(const input of el("apexProviderGroupList").querySelectorAll("input[data-gain-group]")){
    const id=input.dataset.gainGroup;if(!ids.includes(id))continue;
    if(!/^\d{1,3}$/.test(input.value)||Number(input.value)>100){toast("分组增益须为0–100的整数。",true);return;}
    const n=Number(input.value);if(n!==100)groupGains[id]=n;
  }
  command("select",{sessionId:snapshot.sessionId,mode,groupIds:ids,groupGains});
 });
 el("apexProviderUse").addEventListener("click",()=>{
  if(!sameDevice()||stage()!=="ready"||activeSession()||!visible()||!managedApexTargetAllowed(snapshot.mapping,snapshot.identity))return;
  el("setupApexMapping").value=snapshot.mapping;el("setupApexIdentity").value=snapshot.identity;
  el("setupApexIdentity").dispatchEvent(new Event("input",{bubbles:true}));
  toast("已选择明确提供端；请确认后手动启动触觉会话。");
 });
 el("apexProviderStop").addEventListener("click",()=>{
  if(activeSession()&&!confirm("停止提供端也将使采用该来源的触觉会话停止。确定？"))return;
  command("stop",{sessionId:snapshot.sessionId});
 });
 setInterval(refresh,500);
}
