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