// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { hardwareCapabilities } from "../../src/BT-Haptics.Web/wwwroot/hardware-capabilities.js";
import { flydigiReadOnlyOutput } from "../../src/BT-Haptics.Web/wwwroot/source-modes.js";
import { validateOnce } from "../../src/BT-Haptics.Web/wwwroot/receiver-validation.js";
import { apexMapped,deviceFor } from "./hardware-capabilities-fixtures.mjs";
const receiver=lab=>deviceFor(apexMapped({group:"IG_01"}),{
  directGripCandidate:false,transport:"receiver",receiverGrip:{version:1,route:"receiverGripValidationV1",identityCandidate:true,
  shortPulseEvidence:"type128-fw7.0.4.5-left-right-stopped",continuousVerified:false,labAvailable:lab,maxLevel:26,maxSeconds:30},
  flydigiDiagnostics:{usbEnumerationComplete:true,usbParentCount:1,mi00Count:1,igCount:1,usbIgCount:1,ffa0Collections:1,
  wiredUsbPresent:false,wirelessReceiverPresent:true,transport:"receiver",interfaceGroup:"IG_01"}});
test("receiver historical pulses never unlock ordinary output or wired or force controls",()=>{
  for(const lab of [true,false]){
    const d=receiver(lab), view=hardwareCapabilities(d);
    assert.equal(view.trusted,true);assert.equal(view.receiverPulseSample,true);
    assert.equal(view.receiverValidationAvailable,lab);
    assert.equal(view.directGripEligible,false);assert.equal(view.outputEligible,false);
    assert.equal(view.counts.available,0);assert.equal(view.hardwareVerified,false);
    assert.equal(view.triggers.gamePulseEnabled,false);assert.equal(view.native.dualSense,false);
    assert.match(flydigiReadOnlyOutput(d).reason,/历史实测样本/);
  }
  for (const mutate of [d=>d.directGripCandidate=true,d=>d.flydigiDiagnostics.igCount=2,
    d=>d.flydigiDiagnostics.usbParentCount=2,d=>d.flydigiDiagnostics.ffa0Collections=2,d=>d.flydigiDiagnostics.interfaceGroup="IG_0F",
    d=>d.receiverGrip.continuousVerified=true,d=>d.receiverGrip.maxLevel=64,d=>d.receiverGrip.maxSeconds=31,
    d=>d.outputVerified=true,d=>d.transport="usb",d=>d.receiverGrip.extra=true]) {
    const d=receiver(true);mutate(d);assert.notEqual(hardwareCapabilities(d).receiverValidationAvailable,true);
  }
});
test("receiver validation requires fresh confirmation and never starts after navigation cancellation or target change",async()=>{
  const selection={deviceId:"A".repeat(64),audioSourceScope:"process",audioProcessId:"7:8"};
  const grant={confirmation:"00000000-0000-4000-8000-1234567890ab",maxLevel:26,maxSeconds:30,expiresInSeconds:30};
  for(const [before,after,consent,expected] of [
    [false,false,true,[]],[true,false,true,["prepare","cancel"]],[true,true,false,["prepare","cancel"]],[true,true,true,["prepare","start"]]]){
    let current=before;const calls=[];
    const result=await validateOnce(selection,()=>current,async(action,body)=>{
      calls.push(action);
      if(action==="prepare"){current=after;return grant;}
      if(action==="start") assert.deepEqual(body,{selection,confirmation:grant.confirmation});
    },async()=>consent);
    assert.deepEqual(calls,expected);assert.equal(result,expected.includes("start"));
  }
  let current=true;const calls=[];
  await validateOnce(selection,()=>current,async action=>{calls.push(action);return grant;},async()=>{current=false;return true;});
  assert.deepEqual(calls,["prepare","cancel"]);
});
