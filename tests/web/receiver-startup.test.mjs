// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import {receiverStartupText} from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
test("receiver gesture prompt is active solely in the real post-flush three-second window",()=>{
  const s={receiverProcess:true,state:"starting",receiverStartupPhase:"source-prepare",receiverStartupRemainingMs:3000};
  assert.equal(receiverStartupText(s),null);
  assert.equal(receiverStartupText({...s,receiverStartupPhase:"motion-prepare"}),null);
  assert.match(receiverStartupText({...s,receiverStartupPhase:"motion-window",receiverStartupRemainingMs:2510}),/现在反复转动左摇杆.*不要固定.*2.5 秒/);
  assert.match(receiverStartupText({...s,receiverStartupPhase:"motion-window",receiverStartupRemainingMs:0}),/窗口已结束/);
  assert.match(receiverStartupText({...s,receiverStartupPhase:"motion-window",receiverStartupRemainingMs:3001}),/等待.*不会提前开启输出/);
  for(const state of ["running","stopping","error","stopped"]) assert.equal(receiverStartupText({...s,state,receiverStartupPhase:"motion-window"}),null);
  assert.equal(receiverStartupText({...s,receiverProcess:false,receiverStartupPhase:"motion-window"}),null);
});
