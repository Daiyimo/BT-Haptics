// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import {request,toast} from "./api.js";
import {$,state,activeSession} from "./state.js";
import {buildGameProfile,flydigiTemplates} from "./game-presets.js";
import {selectedDevice} from "./ui.js";
import {capabilityControls} from "./hardware-capabilities.js";
let rows=[],offset=0,busy=false,actions=null;const pageSize=20;
const api="/api/games/flydigi-catalog";
function canSave(){const d=selectedDevice();return !busy&&d?.brand==="flydigi"&&d?.gripContinuous===true&&capabilityControls(d).trusted&&!activeSession()&&!!state.profile&&!!state.presetTag&&!state.saving&&!state.loading&&!state.presetsBusy;}
async function saveTemplate(gameName=""){
 if(!canSave()){toast("请选择可用的飞智手柄并停止会话。",true);return;}
 const template=flydigiTemplates.find(t=>t.id===$("flydigiCatalogTemplate").value);
 if(!template)return;
 const name=Array.from((gameName?gameName+" · ":"")+template.name).slice(0,40).join("").trim();
 if(!actions)return;const issue=actions.presetNameError(name);if(issue){toast(issue,true);return;}
 const settings=buildGameProfile(template,[],state.profile,selectedDevice());
 if(gameName){settings.flydigiInputSource="process";settings.audioSourceExplicit=false;}
 await actions.savePresetList([...state.presets,{name,settings}]);
 renderFlydigiCatalog();
}
export function renderFlydigiCatalog(){
 if(!$("flydigiCatalogPanel"))return;
 const q=$("flydigiCatalogSearch").value.trim().toLowerCase(),filtered=rows.filter(r=>(r.name+" "+r.englishName).toLowerCase().includes(q));
 offset=Math.min(offset,Math.max(0,(Math.ceil(filtered.length/pageSize)-1)*pageSize));
 const list=$("flydigiCatalogCards");list.replaceChildren();
 for(const item of filtered.slice(offset,offset+pageSize)){
  const card=document.createElement("article");card.className="game-card";
  const h=document.createElement("h3");h.textContent=item.name;const sub=document.createElement("p");sub.textContent=item.englishName;
  const hints=[];
  if(item.vendorModHint)hints.push("厂商Mod标记");if(item.vendorPs5Hint)hints.push("厂商PS5标记");if(item.vendorVibrationHint)hints.push("厂商震动标记");if(item.hasSceneDescription)hints.push("有场景说明");if(item.vendorNeedsDownloadHint)hints.push("需外部适配包标记");
  const status=document.createElement("p");status.textContent=(hints.join(" / ")||"无标记")+" · 仅目录元数据，未验BT适配";
  const button=document.createElement("button");button.type="button";button.className="secondary-button";button.textContent="保存原创模板";button.disabled=!canSave();button.addEventListener("click",()=>saveTemplate(item.name));
  card.append(h,sub,status,button);list.append(card);
 }
 $("flydigiCatalogStatus").textContent=`本地目录 ${rows.length} 款 · 匹配 ${filtered.length} · 仅元数据`;
 $("flydigiCatalogTemplate").disabled=!canSave();$("flydigiTemplateSave").disabled=!canSave();
 $("flydigiCatalogPrev").disabled=offset===0;$("flydigiCatalogNext").disabled=offset+pageSize>=filtered.length;
 $("flydigiCatalogPage").textContent=filtered.length?`${offset+1}–${Math.min(offset+pageSize,filtered.length)} / ${filtered.length}`:"0";
 for(const id of ["flydigiCatalogLocal","flydigiCatalogImport","flydigiCatalogClear"]){$(id).disabled=busy;}
}
async function fetchRows(kind="",body){
 if(busy)return;busy=true;renderFlydigiCatalog();
 try{const r=await request(api+(kind?"/"+kind:""),kind?{method:"POST",body:JSON.stringify(body||{})}:{});rows=(r.games||[]).filter(x=>x.evidence==="catalog-metadata-only"&&typeof x.gameId==="string"&&typeof x.name==="string"&&typeof x.englishName==="string");offset=0;}
 catch(e){if(kind)toast(e.message,true);}
 finally{busy=false;renderFlydigiCatalog();}
}
export function bindFlydigiCatalog(callbacks){
 actions=callbacks;
 if(!$("flydigiCatalogPanel"))return;
 const select=$("flydigiCatalogTemplate");for(const t of flydigiTemplates)select.add(new Option(t.name,t.id));
 $("flydigiCatalogSearch").addEventListener("input",()=>{offset=0;renderFlydigiCatalog();});
 $("flydigiCatalogPrev").addEventListener("click",()=>{offset=Math.max(0,offset-pageSize);renderFlydigiCatalog();});
 $("flydigiCatalogNext").addEventListener("click",()=>{offset+=pageSize;renderFlydigiCatalog();});
 $("flydigiCatalogLocal").addEventListener("click",()=>fetchRows("installed"));
 $("flydigiCatalogImport").addEventListener("click",()=>$("flydigiCatalogFile").click());
 $("flydigiCatalogFile").addEventListener("change",async e=>{const file=e.target.files[0];e.target.value="";if(!file)return;if(file.size>1048576){toast("目录文件最多1MiB。",true);return;}try{const bytes=await file.arrayBuffer();const text=new TextDecoder("utf-8",{fatal:true}).decode(bytes);await fetchRows("import",{text});}catch{toast("目录需要有效UTF-8 JSON。",true);}});
 $("flydigiCatalogClear").addEventListener("click",()=>{if(confirm("仅清除本地目录元数据？已创建原创预设不受影响。"))fetchRows("clear");});
 $("flydigiTemplateSave").addEventListener("click",()=>saveTemplate());
 // A visit to the presets page reads only previously sanitized metadata;
 // loading the official installation is always an explicit button action.
 let loaded=false;
 const loadIfVisible=()=>{if(!loaded&&!$("presets").hidden){loaded=true;fetchRows();}};
 window.addEventListener("hashchange",loadIfVisible);setTimeout(loadIfVisible,0);renderFlydigiCatalog();
}
