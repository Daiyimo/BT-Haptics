// SPDX-License-Identifier: GPL-3.0-only
import { request, toast } from "./api.js";
import { hardwareCapabilities } from "./hardware-capabilities.js";
import { $, activeSession, state } from "./state.js";
import { selectedDevice } from "./ui.js";

let generation = "", busy = false, pageEpoch = 0;
function generationOf() { return [state.selectedId, state.loadRevision, state.mode, pageEpoch].join(":"); }
function eligible() { return state.mode === "audio" && !state.demo && !state.saving && !state.motorTesting && !state.resetting && !state.loading && !state.serviceDisconnected &&
  hardwareCapabilities(selectedDevice()).receiverValidationAvailable === true; }
export function renderReceiverValidation() {
  const box=$("receiverValidation");
  if (!box || !$("receiverValidationSource")?.options) return;
  const key=generationOf(), source=$("receiverValidationSource");
  if (generation !== key) {
    generation=key;
    while (source.options.length>2) source.remove(2);
    source.value="";
  }
  box.hidden=!eligible();
  const locked=busy || state.busy || activeSession();
  source.disabled=locked;
  $("receiverValidationRefresh").disabled=locked;
  $("receiverValidationStart").disabled=locked || !source.value;
}

export async function validateOnce(selection,current,send,confirm) {
  if (!current()) return false;
  const grant=await send("prepare",selection);
  if (!/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i.test(grant?.confirmation) ||
      grant.maxLevel!==26 || grant.maxSeconds!==30 || grant.expiresInSeconds!==30) return false;
  if (!current() || !await confirm() || !current()) {
    // Revoke exactly this challenge; a later prepare in another tab survives.
    await send("cancel",{confirmation:grant.confirmation}).catch(()=>{});
    return false;
  }
  await send("start",{selection,confirmation:grant.confirmation});
  return true;
}
export function bindReceiverValidation(refreshStatus) {
  const source=$("receiverValidationSource");
  if (!source) return;
  document.addEventListener("bth:route",()=>{pageEpoch++;renderReceiverValidation();});
  document.addEventListener("visibilitychange",()=>{if(document.hidden) pageEpoch++;});
  source.addEventListener("change",renderReceiverValidation);
  $("receiverValidationRefresh").addEventListener("click",async () => {
    if (!eligible() || busy || state.busy || activeSession()) return;
    const key=generationOf();
    busy=true; renderReceiverValidation();
    try {
      const rows=await request("/api/audio/processes",{cache:"no-store"});
      if (!eligible() || key!==generationOf() || activeSession()) return;
      while (source.options.length>2) source.remove(2);
      source.value="";
      for (const p of rows) if (/^[1-9][0-9]*:[1-9][0-9]*$/.test(p.id)) source.add(new Option(p.name+" · PID "+p.pid,p.id));
    } catch(e) { toast(e.message,true); }
    finally { busy=false;renderReceiverValidation(); }
  });
  $("receiverValidationStart").addEventListener("click",async () => {
    if (!eligible() || busy || state.busy || activeSession()) return;
    const key=generationOf(), target=source.value, device=selectedDevice(), label=source.selectedOptions[0]?.textContent;
    if (!(target==="system" || /^[1-9][0-9]*:[1-9][0-9]*$/.test(target))) return;
    const selection={deviceId:device.id,audioSourceScope:target==="system"?"system":"process",
      ...(target!=="system" && {audioProcessId:target})};
    busy=true; renderReceiverValidation();
    try {
      await validateOnce(selection,()=>eligible() && !$("workspace")?.hidden && !document.hidden && key===generationOf() &&
        selectedDevice()?.id===device.id && source.value===target && !state.busy && !activeSession(),
        (action,body)=>request("/api/session/receiver-validation/"+action,{method:"POST",body:JSON.stringify(body)}),
        ()=>window.confirm("仅本次允许飞智 APEX 5 无线双握把振动？\\n音源："+label+
          "。最多 30 秒；强度 ≤26/255。请等出现活动确认提示，再反复转动左摇杆（3秒确认窗口，不要固定方向）。不会启用扳机或 DS。"));
    } catch(e) { toast(e.message,true); }
    finally { source.value=""; busy=false; renderReceiverValidation(); await refreshStatus(); }
  });
}
