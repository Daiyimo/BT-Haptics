// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { hardwareCapabilities } from "../../src/BT-Haptics.Web/wwwroot/hardware-capabilities.js";
import { sourceModeStartBlocker } from "../../src/BT-Haptics.Web/wwwroot/source-modes.js";
import { prepareReceiverProcess } from "../../src/BT-Haptics.Web/wwwroot/receiver-process.js";
import { guideContent } from "../../src/BT-Haptics.Web/wwwroot/guide.js";
import { apexMapped,deviceFor } from "./hardware-capabilities-fixtures.mjs";

function candidate(){return deviceFor(apexMapped({group:"IG_01"}),{
  directGripCandidate:false,gripContinuous:true,transport:"receiver",receiverGrip:{version:1,route:"receiverGripValidationV1",identityCandidate:true,
  shortPulseEvidence:"type128-fw7.0.4.5-left-right-stopped",continuousVerified:false,labAvailable:false,maxLevel:26,maxSeconds:30},
  flydigiDiagnostics:{usbEnumerationComplete:true,usbParentCount:1,mi00Count:1,igCount:1,usbIgCount:1,ffa0Collections:1,
  wiredUsbPresent:false,wirelessReceiverPresent:true,transport:"receiver",interfaceGroup:"IG_01"},
  receiverProcessGrip:{version:1,route:"receiverProcessV1",candidate:true,transport:"receiver",source:"process",
    bindingRevision:"C".repeat(64),maxLevel:26,maxSeconds:900,requiresFreshGesture:true,
    sampleEvidence:"rc24-30s-process-left-right-stop",dailyVerified:false}
});}
test("receiver daily candidate enables only two startable grips, not wired or lab or verified force",()=>{
  const d=candidate(),v=hardwareCapabilities(d);
  assert.equal(v.receiverProcessEligible,true);assert.equal(v.directGripEligible,false);assert.equal(v.receiverValidationAvailable,false);
  assert.deepEqual(v.counts,{physical:4,available:2,maxChannels:2});assert.equal(v.outputEligible,true);assert.equal(v.hardwareVerified,false);
  assert.equal(v.native.dualSense,false);assert.equal(v.triggers.gamePulseEnabled,false);assert.match(v.meta,/15分钟/);
  assert.match(guideContent(d,{},1).text,/不会采集全电脑声音/);
  const attached=candidate();
  attached.sessionAttached=true;attached.receiverProcessAttached=true;
  attached.hardwareCapabilities.evidence.sessionAttached=true;
  const active=hardwareCapabilities(attached);
  assert.notEqual(active.receiverProcessEligible,true);assert.equal(active.outputEligible,false);
  assert.match(active.meta,/会话占用/);
  const profile={sourceMode:"custom",audioResponse:"continuous",flydigiInputSource:"system",grip:true,audioGrip:true,shoulder:false,trigger:false};
  assert.match(sourceModeStartBlocker(profile,d),/只支持明确指定进程/);
  for(const mutate of [d=>d.receiverGrip.labAvailable=true,d=>d.receiverProcessGrip.maxSeconds=30,
    d=>d.receiverProcessGrip.maxLevel=64,d=>d.receiverProcessGrip.dailyVerified=true,d=>d.receiverProcessGrip.source="system",
    d=>d.receiverProcessGrip.bindingRevision="bad",d=>d.flydigiDiagnostics.igCount=2,d=>delete d.receiverProcessGrip]) {
    const bad=candidate();mutate(bad);assert.notEqual(hardwareCapabilities(bad).receiverProcessEligible,true);
  }
});
test("receiver daily grant is requested only on current explicit start and revoked on changed selection",async()=>{
  const selection={deviceId:"A".repeat(64),audioProcessId:"7:8",bindingRevision:"C".repeat(64)};
  const grant={confirmation:"00000000-0000-4000-8000-1234567890ab",expiresInSeconds:30,maxLevel:26,maxSeconds:900};
  for(const [before,after,callsExpected] of [[false,false,[]],[true,false,["prepare","cancel"]],[true,true,["prepare"]]]){
    let current=before;const calls=[];
    const result=await prepareReceiverProcess(selection,()=>current,async(action,body)=>{
      calls.push(action);
      if(action==="prepare"){assert.deepEqual(body,selection);current=after;return grant;}
      else assert.deepEqual(body,{confirmation:grant.confirmation});
    });
    assert.deepEqual(calls,callsExpected);
    assert.equal(result, before&&after ? grant.confirmation : null);
  }
  assert.equal(await prepareReceiverProcess(selection,()=>true,async()=>({...grant,maxSeconds:30})),null);
});
