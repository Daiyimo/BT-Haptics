import test from "node:test";
import assert from "node:assert/strict";
import {flydigiSetupCopy} from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import {flydigiTemplates,flydigiGameStyle,buildGameProfile} from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
test("source instructions do not confuse telemetry or provider with system audio",()=>{
  assert.match(flydigiSetupCopy("telemetry").start,/无需播放声音/);
  assert.match(flydigiSetupCopy("apex-ring").start,/授权.*提供端/);
  assert.match(flydigiSetupCopy("rear").title,/后置 PCM/);
  assert.match(flydigiSetupCopy("process").start,/进程/);
  assert.match(flydigiSetupCopy("system").title,/全电脑声音/);
  assert.match(flydigiSetupCopy("system").start,/明确勾选.*系统提示音/);
  assert.match(flydigiSetupCopy("process").start,/音乐播放器.*其他电脑声音不会触发/);
});
test("three nonduplicated original templates remain; none is native game or telemetry",()=>{
  assert.equal(flydigiTemplates.length,3);
  const device={brand:"flydigi",provider:"flydigi",gripContinuous:true};
  const configs=flydigiTemplates.map(t=>buildGameProfile(t,[],{},device));
  assert.equal(new Set(configs.map(c=>JSON.stringify({...c,gamePreset:null}))).size,3);
  assert.ok(configs.every(c=>c.flydigiInputSource==="process"&&!c.audioSourceExplicit&&!c.trigger&&!c.shoulder&&c.gamePreset===null));
  assert.equal(flydigiGameStyle({id:"horizon"}),"rich");
  assert.equal(flydigiGameStyle({id:"pbz"}),"clear");
});

import {providerModeAvailability,providerPcmLabel} from "../../src/BT-Haptics.Web/wwwroot/apex-provider.js";
import {gameChoices} from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
test("source choices and provider status expose actual capability only",()=>{
 const cap={groups:true,independentPcm:true,wholeMix:true};
 assert.deepEqual(providerModeAvailability(cap,[{hasPcm:true},{hasPcm:true}]),{independent:true,whole:false});
 assert.deepEqual(providerModeAvailability(cap,[{hasPcm:true},{hasPcm:false}]),{independent:true,whole:true});
 assert.match(providerPcmLabel({pcmPhase:"expired"}),/断流/);
 assert.match(providerPcmLabel({pcmPhase:"active",cleanupUnknown:true}),/未确认/);
 assert.deepEqual(gameChoices(true).map(g=>g.id),["flydigi-clear","flydigi-rich","flydigi-voice"]);
 assert.ok(gameChoices(false).length>3);
});
