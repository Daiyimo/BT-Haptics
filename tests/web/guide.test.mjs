import test from "node:test";
import assert from "node:assert/strict";
import { GUIDE_STEPS, guideContent } from "../../src/BT-Haptics.Web/wwwroot/guide.js";
test("three useful steps, no automatic output, no unknown or flydigi-only test affordance",()=>{
  assert.equal(GUIDE_STEPS,3);
  assert.match(guideContent(null,{},0).text,/只能预览/);
  const k={name:"鲲鹏70",brand:"beitong",access:"ready"};
  assert.equal(guideContent(k,{motorAvailable:true},0).test,true);
  assert.equal(guideContent(k,{motorAvailable:true},1).test,false);
  assert.match(guideContent(k,{motorAvailable:true},1).text,/音乐播放器.*全电脑声音.*不会改采系统混音/);
  assert.match(guideContent(k,{motorAvailable:true,dsAvailable:true},2).text,/DualSense/);
  const fly={name:"八爪鱼5",brand:"flydigi",access:"readonly"};
  assert.match(guideContent(fly,{},0).text,/不会启动马达/);
  assert.equal(guideContent(fly,{},0).test,false);
  assert.doesNotMatch(guideContent(fly,{},2).text,/选择 DualSense/);
});