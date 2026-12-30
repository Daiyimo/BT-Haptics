// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { predictedStick, stickResponse, stickProbeIdentity } from "../../src/BT-Haptics.Web/wwwroot/stick-tuning.js";

test("PCHIP matches bridge nodes, deadzones and monotone limits", () => {
  const tuning = {enabled:true, inner:10, outer:10, anti:5, limit:85, quarter:10, middle:40, upper:75};
  for (const [x,y] of [[.1,0],[.3,.13],[.5,.37],[.7,.65],[.9,.85],[1,.85]]) {
    assert.ok(Math.abs(stickResponse(tuning,x)-y)<1e-9);
  }
  for (let i=0;i<1000;i++) {
    assert.ok(stickResponse(tuning,i/1000)<=stickResponse(tuning,(i+1)/1000)+1e-12);
  }
  assert.equal(stickResponse({enabled:false}, .17), .17);
});

test("live stick prediction preserves direction, neutral and independent axes", () => {
  const cfg = {enabled:true, inner:10, outer:0, anti:0, limit:90, quarter:25, middle:50, upper:75};
  assert.deepEqual(predictedStick(cfg,[0,0],[.2,.3],10), [0,0]);
  const [x,y] = predictedStick(cfg,[.3,-.4]);
  assert.ok(Math.abs(x-.24)<1e-9 && Math.abs(y+.32)<1e-9);
  const [a,b] = predictedStick({...cfg,axial:true},[.3,-.4]);
  assert.ok(Math.abs(a-.2)<1e-9 && Math.abs(b+.3)<1e-9);
  const smooth = {...cfg,smoothing:20};
  const [sx,sy] = predictedStick(smooth,[1,0],[0,.4],20);
  assert.ok(Math.abs(sx-.9*(1-Math.exp(-1)))<1e-9);
  assert.equal(sy,0);
  assert.deepEqual(predictedStick(smooth,[1,0],[0,0],150), [.9,0]);
  assert.deepEqual(predictedStick({enabled:false},[NaN,-2]), [0,-1]);
});

test("uneven knots and One Euro match the bridge's 10 ms input vector", () => {
  const cfg = {enabled:true, axial:true, inner:0, outer:0, anti:0, limit:100, curve:"pchip",
    quarter:10, middle:32, upper:65, point3:23, point7:86, dynamic:true, cutoff:15, beta:6};
  const history = [];
  let prior;
  const values = [0,3200,5000,9000,20000,25500,0,1000].map(x => {
    prior = predictedStick(cfg,[x/32767,0],prior,10,history);
    return Math.round(prior[0]*32767);
  });
  assert.deepEqual(values,[0,78,298,1240,8148,17090,0,6]);
  for (const curve of ["linear","exp","s","pchip"]) {
    let last = 0;
    for (let i=0;i<=1000;i++) {
      const y = stickResponse({...cfg,curve},i/1000);
      assert.ok(y >= last-1e-12 && y <= 1);
      last = y;
    }
  }
});

test("stick comparison target identity ignores repeated diagnostics, not real target changes", () => {
  const target = {id:"a", pid:"5174", vendorId:"20BC", transport:"receiver", input:true, access:"ready"};
  assert.equal(stickProbeIdentity(target), stickProbeIdentity({...target, status:"new diagnostic"}));
  for (const change of [{id:"b"}, {pid:"5173"}, {vendorId:"37D7"}, {transport:"usb"},
    {input:false}, {access:"readonly"}])
    assert.notEqual(stickProbeIdentity(target), stickProbeIdentity({...target, ...change}));
  assert.notEqual(stickProbeIdentity(target), stickProbeIdentity(null));
});
