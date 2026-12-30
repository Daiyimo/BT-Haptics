// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import {request,toast} from "./api.js";
import {$,state,activeSession} from "./state.js";
let snapshot={stage:"idle"},pending=false,polling=false,groupsKey="";
const el=id=>$(id);
const endpoint="/api/apex-provider/";
const visible=()=>!!el("apexProviderPanel")&&!el("apexProviderPanel").hidden;
function sameDevice(){return snapshot.deviceId===state.selectedId;}
function stage(){return snapshot.stage||"idle";}
function show(id,yes){if(el(id))el(id).hidden=!yes;}
function label(id,text){if(el(id))el(id).textContent=text;}
function render(){
 if(!visible())return;
 const own=sameDevice(),stageName=stage(),terminal=["idle","stopped","error"].includes(stageName),ready=own&&stageName==="ready";
 const desc={idle:"未运行。",starting:"准备本机只读分轨宿主。","waiting-peer":"等待手动启动已授权适配器。","approve-peer":"提供端已连接，尚未授权读取游戏。",approving:"核验提供端及明确游戏实例。","select-groups":"请选择注册的独立 PCM 组。",selecting:"等待提供端确认所选组。",ready:"正在接收已选音频源。",stopping:"正在停止。",stopped:"已停止。",error:"提供端失效，未回退其他音源。"};
 label("apexProviderStatus",(own||terminal?"":"另一个手柄的提供端；请先停止。 ")+(desc[stageName]||stageName)+(snapshot.peerIdentity?" · 提供端 "+snapshot.peerIdentity:"")+(ready?" · 已收到有效 PCM 的组数 "+(snapshot.receivedGroups||0)+" · 不确定游戏声源语义":""));
 el("apexProviderPrepare").disabled=pending||activeSession()||!terminal||!el("apexProviderGame").value;
 el("apexProviderGame").disabled=pending||activeSession()||!terminal;
 el("apexProviderGameRefresh").disabled=pending||activeSession()||!terminal;
 show("apexProviderPipeRow",own&&stageName==="waiting-peer");
 if(own&&stageName==="waiting-peer")label("apexProviderArgs",`--control ${snapshot.control} --audio ${snapshot.audio}`);
 show("apexProviderApprove",own&&stageName==="approve-peer");el("apexProviderApprove").disabled=pending;
 show("apexProviderGroups",own&&stageName==="select-groups");el("apexProviderSelect").disabled=pending;
 if(own&&stageName==="select-groups"&&groupsKey!==snapshot.sessionId) {
  groupsKey=snapshot.sessionId;
  const list=el("apexProviderGroupList");list.replaceChildren();
  for(const g of snapshot.groups||[]){if(!g.hasPcm)continue;const row=document.createElement("label");row.className="field";const check=document.createElement("input");check.type="checkbox";check.dataset.groupId=g.id;row.append(check,document.createTextNode(" "+g.name+" · "+(g.category||"未分类")+" · "+g.id+(g.containsChildren?"（包含子组）":"")));list.append(row);}
  const mode=el("apexProviderMixMode");mode.querySelector('[value="independent"]').disabled=!snapshot.capabilities?.independentPcm;mode.querySelector('[value="whole"]').disabled=!snapshot.capabilities?.wholeMix;
  mode.value=snapshot.capabilities?.independentPcm?"independent":"whole";
 }
 show("apexProviderUse",ready&&!activeSession());el("apexProviderUse").disabled=pending;
 show("apexProviderStop",!terminal);el("apexProviderStop").disabled=pending;
}
export function renderApexProvider(enabled){
 if(!el("apexProviderPanel"))return;
 el("apexProviderPanel").hidden=!enabled;
 if(enabled)render();
}
function clearExpiredTarget(previous,next){
 if(previous.stage==="ready" && next.stage!=="ready" && !activeSession()
  && el("setupApexMapping")?.value===previous.mapping && el("setupApexIdentity")?.value===previous.identity){
  el("setupApexMapping").value="";el("setupApexIdentity").value="";
  el("setupApexIdentity").dispatchEvent(new Event("input",{bubbles:true}));
 }
}
async function refresh(){
 if(!visible()||document.hidden||polling||pending)return;
 polling=true;try{const data=await request(endpoint+"status",{cache:"no-store",timeoutMs:4000});if(!pending){const previous=snapshot;snapshot=data||{stage:"error"};clearExpiredTarget(previous,snapshot);render();}}catch{/* do not rearm or automatically start anything */}finally{polling=false;}
}
async function command(name,body){
 if(pending)return;pending=true;render();
 try{const previous=snapshot;snapshot=await request(endpoint+name,{method:"POST",body:JSON.stringify(body),timeoutMs:10000});clearExpiredTarget(previous,snapshot);}
 catch(e){toast(e.message,true);}
 finally{pending=false;render();refresh();}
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
  if(activeSession()||!el("apexProviderGame").value||!["idle","stopped","error"].includes(stage()))return;
  command("prepare",{deviceId:state.selectedId,gameProcessId:el("apexProviderGame").value});
 });
 el("apexProviderApprove").addEventListener("click",()=>{
  if(!sameDevice()||stage()!=="approve-peer")return;
  if(!confirm("确认你手动启动、信任并授权此提供端访问明确选择的游戏音频？\n"+snapshot.peerIdentity+"\n本应用不会自动运行适配器或注入游戏。"))return;
  command("approve",{sessionId:snapshot.sessionId,identity:snapshot.peerIdentity});
 });
 el("apexProviderSelect").addEventListener("click",()=>{
  if(!sameDevice()||stage()!=="select-groups")return;
  const ids=Array.from(el("apexProviderGroupList").querySelectorAll("input:checked"),x=>x.dataset.groupId);
  if(!ids.length){toast("请选择明确真实 PCM 组。",true);return;}
  if(ids.length>8){toast("最多选择 8 个真实 PCM 分组。",true);return;}
  command("select",{sessionId:snapshot.sessionId,mode:el("apexProviderMixMode").value,groupIds:ids});
 });
 el("apexProviderUse").addEventListener("click",()=>{
  if(!sameDevice()||stage()!=="ready"||activeSession()||!visible())return;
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
