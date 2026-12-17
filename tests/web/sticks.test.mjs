// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { predictedStick, stickResponse } from "../../src/BT-Haptics.Web/wwwroot/stick-tuning.js";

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
