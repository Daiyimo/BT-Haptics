import assert from "node:assert/strict";

const {state}=await import("../../src/BT-Haptics.Web/wwwroot/state.js");
const {setApiToken}=await import("../../src/BT-Haptics.Web/wwwroot/api.js");
const {bindApexProvider,renderApexProvider,managedApexTargetAllowed}=await import("../../src/BT-Haptics.Web/wwwroot/apex-provider.js");
const nodes=new Map();function node(id){if(nodes.has(id))return nodes.get(id);const n={id,hidden:false,disabled:false,textContent:"",value:"",title:"",listeners:{},classList:{toggle(){},add(){},remove(){}},addEventListener(t,f){this.listeners[t]=f},dispatchEvent(){},querySelectorAll(){return []}};nodes.set(id,n);return n;}
globalThis.document={hidden:false,getElementById:node};state.selectedId="D";state.session={state:"stopped",running:false};setApiToken("synthetic-token");
let tick;globalThis.setInterval=(f)=>{tick=f;return 0;};globalThis.confirm=()=>true;
const reply=o=>({ok:true,status:200,headers:{get:()=>"application/json"},json:async()=>o});
const ready={stage:"ready",deviceId:"D",sessionId:"S",mapping:"Local\\BTHaptics-Apex-Old",identity:"123:456",pcmPhase:"active",currentGroups:1};
const stopped={stage:"stopping",deviceId:"D",sessionId:"S",mapping:null,identity:null};
let gets=0, resolveOld;
globalThis.fetch=(url,opt)=>{
 if(opt.method==="POST"){assert.match(url,/\/stop$/);return Promise.resolve(reply(stopped));}
 gets++;if(gets===1)return Promise.resolve(reply(ready));
 if(gets===2)return new Promise(resolve=>resolveOld=resolve);
 return Promise.resolve(reply(stopped));
};
bindApexProvider();renderApexProvider(true);await tick();
assert.equal(node("apexProviderUse").hidden,false);
node("apexProviderUse").listeners.click();assert.equal(node("setupApexMapping").value,ready.mapping);
const oldPoll=tick();
node("apexProviderStop").listeners.click();
await new Promise(resolve=>setImmediate(resolve));await new Promise(resolve=>setImmediate(resolve));
assert.equal(node("apexProviderUse").hidden,true);assert.equal(node("setupApexMapping").value,"");
resolveOld(reply(ready));await oldPoll;
assert.equal(node("apexProviderUse").hidden,true,"old GET must not rearm stopped provider");
node("apexProviderUse").listeners.click();assert.equal(node("setupApexMapping").value,"");
assert.equal(managedApexTargetAllowed(ready.mapping,ready.identity),false);
renderApexProvider(false);assert.equal(node("apexProviderPanel").hidden,false,"stopping provider remains controllable outside original source");
assert.equal(node("apexProviderStop").hidden,false);
console.log("UI_STALE_GET_AFTER_STOP re-enabled=false old_mapping_restored=false GETs="+gets);

