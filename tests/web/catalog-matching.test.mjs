import test from "node:test";
import assert from "node:assert/strict";
import {uniqueCatalogProcess} from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
const row={gameId:"1",name:"Synthetic",evidence:"catalog-metadata-only",matchingExecutables:["unique.exe"]};
test("local metadata suggestions only accept one exact process and one title",()=>{
  assert.deepEqual(uniqueCatalogProcess([row],[{id:"1:2",name:"UNIQUE.EXE"}]),{id:"1:2",game:"Synthetic"});
  assert.equal(uniqueCatalogProcess([row,{...row,gameId:"2"}],[{id:"1:2",name:"unique.exe"}]),null);
  assert.equal(uniqueCatalogProcess([row],[{id:"1:2",name:"unique.exe"},{id:"3:4",name:"unique.exe"}]),null);
  assert.equal(uniqueCatalogProcess([row],[{id:"3:4",name:"other.exe"}]),null);
});
import {audioSourceScope, sourceTargetBlocked, dsGameTarget, dsGameBlocked} from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import {state} from "../../src/BT-Haptics.Web/wwwroot/state.js";
test("native explicit rear and group sources never authorize a default system mix",()=>{
  const before={...state};const doc=globalThis.document;
  const values={audioResponse:{value:"rhythm"},flydigiInputSource:{value:"rear"},gripEnabled:{checked:true},gripSource:{value:"audio"}};
  const device={id:"north",brand:"beitong",nativeRhythm:true,direct:true};
  try {
    globalThis.document={getElementById:id=>values[id]??null};
    Object.assign(state,{mode:"audio",devices:[device],selectedId:"north",profile:{sourceMode:"custom",audioSourceExplicit:false,flydigiInputSource:"rear"},audioProcessId:""});
    assert.equal(audioSourceScope(),"rear");assert.equal(sourceTargetBlocked(),true);
    values.flydigiInputSource.value="apex-ring";
    state.profile.flydigiInputSource="apex-ring";assert.equal(audioSourceScope(),"apex-ring");assert.equal(sourceTargetBlocked(),true);
    state.mode="dualsense";
    state.dsGameSelection={deviceId:"north",revision:state.loadRevision,id:"7:8",user:true};
    assert.equal(dsGameTarget(),"7:8");
    state.dsGameSelection.id="";assert.equal(dsGameBlocked(),true);
  } finally {Object.assign(state,before);globalThis.document=doc;}
});

import {refreshDsGameProcesses, telemetryStatus} from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import {setApiToken} from "../../src/BT-Haptics.Web/wwwroot/api.js";
test("two actual DS selector refreshes keep an expired user or suggested target blocked until explicit manual choice",async()=>{
  const before={...state},doc=globalThis.document,fetch=globalThis.fetch,option=globalThis.Option;
  const select={value:"",replaceChildren(){},add(){}};let list=[];
  try{
    globalThis.document={getElementById:id=>id==="setupDsGame"?select:null};
    globalThis.Option=class{};
    globalThis.fetch=async(path)=>{assert.equal(path,"/api/audio/processes");return new Response(JSON.stringify(list),{status:200,headers:{"content-type":"application/json"}});};
    setApiToken("synthetic-test");
    Object.assign(state,{mode:"dualsense",selectedId:"test",loadRevision:99,session:null,busy:false,profile:{}});
    for(const user of [true,false]){
      state.dsGameSelection={deviceId:"test",revision:99,id:"1:2",user};list=[];
      await refreshDsGameProcesses();assert.equal(dsGameBlocked(),true);
      list=[{id:"2:3",name:"ambiguous.exe"},{id:"3:4",name:"ambiguous.exe"}];
      await refreshDsGameProcesses();assert.equal(dsGameTarget(),"");assert.equal(dsGameBlocked(),true);
      state.dsGameSelection={deviceId:"test",revision:99,id:"manual",user:true};
      await refreshDsGameProcesses();assert.equal(dsGameTarget(),"manual");assert.equal(dsGameBlocked(),false);
    }
  }finally{Object.assign(state,before);globalThis.document=doc;globalThis.fetch=fetch;globalThis.Option=option;setApiToken("");}
});
test("native FM telemetry shows only genuine reported counts and port; missing data is not zero",()=>{
  const base={engine:"Rust · Forza 遥测",nativeTelemetryFormat:"fm-sled",nativeTelemetryPort:5310};
  assert.match(telemetryStatus(base).counts,/尚无/);
  const status=telemetryStatus({...base,nativeTelemetry:{phase:"active",accepted:3,rejected:1}});
  assert.equal(status.port,5310);assert.equal(status.format,"FM-SLED");assert.match(status.phase,/收到/);assert.match(status.counts,/3.*1/);
  assert.match(telemetryStatus({...base,nativeTelemetry:{phase:"stale",accepted:3,rejected:2}}).phase,/过期/);
});
