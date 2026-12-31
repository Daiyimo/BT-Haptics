import test from "node:test";
import assert from "node:assert/strict";
import {safeGameName,runningResult,runningSuggestion,sessionEvidence} from "../../src/BT-Haptics.Web/wwwroot/game-detection-model.js";
import {resolvedDsGameId} from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import {suggestedProcess} from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
const row={id:"10:20",pid:10,name:"fixture.exe",titles:["标题"]},one={complete:true,matches:[row]};
test("shared emulators and launchers never identify an individual title",()=>{
  for(const n of ["Ryujinx.exe","Cemu.exe","Ryujinx.Ava.exe","yuzu.exe","Client-Win64-Shipping.exe","game.exe"]){
    assert.equal(safeGameName(n),"");assert.equal(suggestedProcess({exe:[n]},[{id:"1:2",name:n}]),"");
  }
});
test("one catalog hit is not one process without exact birth, name and PID",()=>{
  assert.equal(runningResult(one).kind,"unique");
  for(const o of [{pid:11},{id:"10:0"},{name:"Cemu.exe"},{titles:[]}]){
    assert.equal(runningResult({...one,matches:[{...row,...o}]}).kind,"unavailable");
  }
  assert.equal(runningResult({...one,complete:false}).kind,"unavailable");
  assert.equal(runningResult({...one,matches:[]}).kind,"none");
  assert.equal(runningResult({...one,matches:[{...row,titles:["一","二"]}]}).kind,"ambiguous");
  assert.equal(runningResult({...one,matches:[row,{...row,id:"11:22",pid:11}]}).kind,"ambiguous");
  for(const sources of [[],[{...row,id:"10:21"}],[{...row,name:"other.exe"}]])assert.equal(runningSuggestion(one,sources),null);
  assert.equal(runningSuggestion(one,[row]).id,row.id);
});
test("automatic selection fails closed on ambiguity; explicit DS manual is separate",()=>{
  assert.equal(resolvedDsGameId(null,"d",1,[row],null,false),"");
  assert.equal(resolvedDsGameId({id:"manual",user:true,deviceId:"d",revision:1},"d",1,[row],null,false),"manual");
  assert.equal(resolvedDsGameId({id:row.id,user:false,deviceId:"d",revision:1},"d",1,[row],null,false),"");
  assert.equal(resolvedDsGameId({id:row.id,user:true,deviceId:"d",revision:1},"d",1,[row],null,false),row.id);
});
test("only backend running state plus exact target and owner are reported as bound",()=>{
  const s={state:"running",running:true,gameTargetIdentity:row.id,audioSourceScope:"process"},r=runningResult(one);
  assert.match(sessionEvidence(s,r,"d","d"),/已绑定该进程/);
  assert.doesNotMatch(sessionEvidence({...s,state:"reconnecting"},r,"d","d"),/已绑定该进程/);
  assert.doesNotMatch(sessionEvidence({...s,gameTargetIdentity:"10:21"},r,"d","d"),/已绑定该进程/);
  assert.doesNotMatch(sessionEvidence(s,r,"other","d"),/已绑定该进程/);
});

import {refreshAudioProcesses, refreshDsGameProcesses} from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import {state} from "../../src/BT-Haptics.Web/wwwroot/state.js";
import {setApiToken} from "../../src/BT-Haptics.Web/wwwroot/api.js";
test("manual choice wins while an automatic running-process request is pending",async()=>{
  const original={...state},fetch=globalThis.fetch,doc=globalThis.document,opt=globalThis.Option;
  const select={value:"",replaceChildren(){},add(){}};
  globalThis.document={hidden:false,getElementById:id=>({"workspace":{hidden:false},"audioResponse":{value:"adaptive"},"setupAudioProcess":select,"setupDsGame":select}[id]||{})};
  globalThis.Option=class{};
  const response=x=>new Response(JSON.stringify(x),{headers:{"content-type":"application/json"}});
  try{
    setApiToken("fixture");
    for(const mode of ["audio","dualsense"]){
      let go,hook;
      const waiting=new Promise(resolve=>{hook=resolve;});
      globalThis.fetch=(path)=>path==="/api/audio/processes"?Promise.resolve(response([row])):new Promise(resolve=>{go=()=>resolve(response(one));hook();});
      Object.assign(state,{mode,session:null,selectedId:"d",profile:{audioResponse:"adaptive"},loadRevision:12,audioProcessId:"",catalogMatchAllowed:true,audioSelectionEpoch:1,dsGameSelection:null});
      const updating=mode==="audio"?refreshAudioProcesses():refreshDsGameProcesses();
      await waiting;
      if(mode==="audio"){state.audioSelectionEpoch++;state.audioProcessId="19:38";}
      else state.dsGameSelection={deviceId:"d",revision:12,id:"manual",user:true};
      go();await updating;
      if(mode==="audio")assert.equal(state.audioProcessId,"19:38");
      else assert.equal(state.dsGameSelection.id,"manual");
    }
  } finally {Object.assign(state,original);globalThis.document=doc;globalThis.fetch=fetch;globalThis.Option=opt;setApiToken("");}
});
