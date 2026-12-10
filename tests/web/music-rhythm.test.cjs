const {test}=require('node:test');
const assert=require('node:assert/strict');
const {buildMusicRhythmProfile}=require('../../src/BT-Haptics.Web/wwwroot/trigger-tuning.js');
test('music plan replaces hidden overrides, separates bands and removes sustained trigger force',()=>{
 const original={channels:Array.from({length:6},()=>({gain:99,sensitivity:250,threshold:0})),triggers:{left:{base:30,followShared:true}},dialogueStrength:90,bgm:true};
 const next=buildMusicRhythmProfile(original,{direct:true,shoulders:true,linear:false});
 assert.equal(original.channels[0].gain,99);
 assert.equal(next.audioResponse,'rhythm');assert.equal(next.dialogueStrength,0);assert.equal(next.bgm,false);
 assert.deepEqual(next.channels.map(x=>x.gain),[35,35,40,40,100,100]);
 assert.notDeepEqual(next.channels[0].curve,next.channels[2].curve);
 assert.notDeepEqual(next.channels[2].curve,next.channels[4].curve);
 assert.equal(next.triggers.left.base,0);assert.equal(next.triggers.right.base,0);
 assert.equal(next.triggers.left.strength,18);
});
