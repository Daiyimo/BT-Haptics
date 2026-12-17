// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { stickResponse } from "../../src/BT-Haptics.Web/wwwroot/stick-tuning.js";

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
