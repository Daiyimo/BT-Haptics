const {test}=require('node:test');
const assert=require('node:assert/strict');
const http=require('node:http');
const fs=require('node:fs');
const path=require('node:path');
const {chromium}=require('playwright');

test('defaults, compact controls and physical-only M buttons',async()=>{
 const root=path.resolve(__dirname,'../../src/BT-Haptics.Web/wwwroot');
 const server=http.createServer((req,res)=>{
  const file=path.resolve(root,req.url==='/'?'index.html':req.url.split('?')[0].slice(1));
  if(!file.startsWith(root+path.sep)||!fs.existsSync(file)){res.writeHead(404);res.end();return;}
  res.setHeader('Content-Type',({'.html':'text/html; charset=utf-8','.js':'text/javascript; charset=utf-8','.css':'text/css; charset=utf-8','.png':'image/png','.svg':'image/svg+xml'})[path.extname(file)]||'application/octet-stream');fs.createReadStream(file).pipe(res);
 });
 await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
 const browser=await chromium.launch({executablePath:process.env.EDGE_PATH||'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',headless:true});
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}), errors=[],writes=[];
  page.on('pageerror',error=>errors.push(error.message));
  const device={id:'A'.repeat(64),pid:'5173',name:'北通鲲鹏70 6D升级款',details:'KP70C · 20BC:5173 · USB',status:'肩键震动 · 握把震动 · 扳机力反馈',art:'kp70c.jpg',access:'ready',direct:true,input:true,shoulders:true,forceTriggers:true,nativeRhythm:true,nativeButtons:true};
  const defaults={shoulder:true,shoulderGain:65,grip:false,audioGrip:false,gripGain:50,trigger:false,kick:30,base:9,start:12,frequency:20,sensitivity:100,shoulderThreshold:2,gripThreshold:5,triggerThreshold:20,channels:null,triggers:null,audioResponse:'continuous'};
  let profile={...defaults,audioResponse:'rhythm',shoulderGain:7,channels:Array.from({length:6},()=>({gain:90,sensitivity:200,threshold:1}))};
  const dsDefaults={gains:[65,65,65,65],enabled:[true,true,true,true]};
  let dualSense={gains:[0,20,30,40],enabled:[false,true,true,true]},mask=0,buttons=0,available=true,inputDeviceId=device.id;
  const session={state:'stopped',running:false,engine:'音频引擎 · 自动选择',message:'',history:[],playbackGain:0,inputLevel:0,shoulderLeft:0,shoulderRight:0,gripLeft:0,gripRight:0,triggerLeft:0,triggerRight:0};
  await page.route('**/api/**',async route=>{
   const req=route.request(),url=new URL(req.url()),p=url.pathname;
   if(req.method()==='PUT'){writes.push({path:p,body:req.postDataJSON()});if(p.endsWith('/profile'))profile=req.postDataJSON();if(p.endsWith('/dualsense'))dualSense=req.postDataJSON();}
   let json;
   if(p==='/api/status')json={version:'1.0.0.0',port:18821,profileDirectory:'test',logDirectory:'test',session,drivers:{hidHideInstalled:true,usbInstalled:true,usbReady:true},inputRates:[]};
   else if(p==='/api/devices')json=[device];
   else if(p.endsWith('/defaults'))json={profile:defaults,dualSense:dsDefaults};
   else if(p.endsWith('/profile'))json=profile;
   else if(p.endsWith('/dualsense'))json=dualSense;
   else if(p.endsWith('/presets'))json=[];
   else if(p==='/api/options')json={startAtLogin:false};
   else if(p.startsWith('/api/test/buttons/'))json={deviceId:inputDeviceId,available,mask,buttons,message:available?'物理输入已连接':'未收到物理输入报告'};
   else throw new Error('Unexpected API: '+p);
   await route.fulfill({json,headers:{etag:'"test-revision"'}});
  });
  await page.addInitScript(()=>{window.buttons=Array.from({length:17},()=>({value:0,pressed:false}));Object.defineProperty(navigator,'getGamepads',{value:()=>[{id:'Beitong 20bc',index:0,connected:true,mapping:'standard',axes:[0,0,0,0],buttons}]});});
  await page.goto(`http://127.0.0.1:${server.address().port}/#workspace`);
  await page.waitForFunction(()=>state.profile&&!state.loading);
  assert.equal(await page.locator('#resetProfile').isEnabled(),true);
  await page.locator('#resetProfile').click();
  await page.waitForFunction(()=>document.querySelector('#audioResponse').value==='continuous');
  assert.equal(writes.length,0,'Reset must leave persistent settings unchanged until Save');
  assert.equal(await page.evaluate(()=>state.profile.channels),null);
  assert.equal(await page.locator('#shoulderGain').inputValue(),'65');
  await page.locator('#saveProfile').click();
  await page.waitForFunction(()=>document.querySelector('#saveState').textContent==='配置已保存');
  assert.equal(writes.length,1);assert.equal(writes[0].body.audioResponse,'continuous');assert.equal(writes[0].body.channels,null);
  await page.locator('[data-mode="dualsense"]').click();await page.locator('#resetProfile').click();
  await page.waitForFunction(()=>state.dualSense.gains[0]===65);
  assert.deepEqual(await page.evaluate(()=>state.dualSense),dsDefaults);assert.equal(writes.length,1);
  await page.locator('[data-mode="audio"]').click();
  assert.ok(await page.locator('#applyMusicRhythm').evaluate(el=>{const style=getComputedStyle(el);return el.getBoundingClientRect().height===38&&parseFloat(style.borderRadius)<12;}));
  const artifacts=process.env.ARTIFACT_DIR;if(artifacts){fs.mkdirSync(artifacts,{recursive:true});await page.screenshot({path:path.join(artifacts,'defaults-and-controls.png'),fullPage:true});}
  await page.locator('.side-nav a[href="#gamepad-test"]').click();
  await page.waitForFunction(()=>document.querySelector('#testConnectionState').textContent==='手柄已连接');
  assert.equal(await page.locator('[data-mkey-overlay]').count(),6);
  assert.equal(await page.locator('#testRecordMKeys').count(),0);
  await page.evaluate(()=>{buttons[0]={value:1,pressed:true}});
  buttons=1;
  await page.waitForSelector('[data-test-button="0"].pressed');
  await page.waitForFunction(()=>!document.querySelector('#testMultiKeys').classList.contains('unavailable'));
  assert.equal(await page.locator('[data-mkey-overlay="0"]').evaluate(el=>el.classList.contains('pressed')),false);
  buttons=0;
  for(let i=0;i<6;i++){
   const mappedIndex=[0,1,2,3,11,10][i];
   await page.evaluate(index=>{buttons.forEach((_,j)=>{buttons[j]={value:Number(j===index),pressed:j===index};});},mappedIndex);
   mask=1<<i;
   await page.waitForFunction(i=>document.querySelector(`[data-mkey-overlay="${i}"]`).classList.contains('pressed'),i);
   await page.waitForFunction(index=>document.querySelector('#testButtons').children[index]?.classList.contains('pressed'),mappedIndex);
   assert.equal(await page.locator('[data-mkey-overlay].pressed').count(),1);
   assert.equal(await page.locator(`[data-test-button="${mappedIndex}"].pressed`).count(),0,'A game output must not light up the physical diagram');
  }
  buttons=1;
  await page.waitForSelector('[data-test-button="0"].pressed');
  assert.equal(await page.locator('[data-mkey-overlay="5"].pressed').count(),1,'A physically pressed A must still light while an M key is held');
  mask=0;await page.waitForFunction(()=>!document.querySelector('[data-mkey-overlay].pressed'));
  available=false;await page.waitForFunction(()=>document.querySelector('#testMultiKeys').classList.contains('unavailable'));
  assert.equal(await page.locator('#testController .pressed').count(),0,'A missing physical sample cannot fall back to mapped keys');
  inputDeviceId='B'.repeat(64);available=true;mask=1;
  await page.waitForFunction(()=>document.querySelector('#testMultiKeyHint').textContent.includes('未收到当前手柄'));
  assert.equal(await page.locator('#testController .pressed').count(),0,'Ignore samples from another device');
  if(artifacts)await page.locator('.test-controller-panel').screenshot({path:path.join(artifacts,'physical-mkeys.png')});
  await page.setViewportSize({width:390,height:844});await page.locator('.topnav a[href="#workspace"]').click();
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
  assert.deepEqual(errors,[]);
 }finally{await browser.close();await new Promise(resolve=>server.close(resolve));}
});
