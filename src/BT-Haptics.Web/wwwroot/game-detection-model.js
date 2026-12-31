// SPDX-License-Identifier: GPL-3.0-only
// A filename is a candidate, never proof of game content or trigger output.
export function safeGameName(value) {
  if (typeof value !== "string" || value.length>128 || !/^[a-z0-9_. -]+\.exe$/i.test(value) || value.includes("..")) return "";
  const n=value.toLowerCase();
  return /^(?:(?:game|launcher|client|start|steam|epicgameslauncher|javaw|rpcs3|pcsx2|retroarch|yuzu|ryujinx(?:\.ava)?|cemu)|(?:client|game|project)-win64-shipping)\.exe$/.test(n) ? "" : n;
}
export function runningResult(snapshot) {
  if (!snapshot || snapshot.complete!==true || !Array.isArray(snapshot.matches) || snapshot.matches.length>32)
    return {kind:"unavailable",rows:[]};
  const ids=new Set(),rows=[];
  for (const row of snapshot.matches) {
    if (!row || typeof row.id!=="string" || !/^[1-9]\d{0,9}:[1-9]\d{0,19}$/.test(row.id) ||
        Number(row.id.split(":")[0])!==row.pid || !safeGameName(row.name) || ids.has(row.id) ||
        !Array.isArray(row.titles) || !row.titles.length || row.titles.some(t=>typeof t!=="string" || !t.trim())) return {kind:"unavailable",rows:[]};
    ids.add(row.id);rows.push(row);
  }
  const kind=!rows.length?"none":rows.length===1&&rows[0].titles.length===1?"unique":"ambiguous";
  return {kind,rows};
}
export function runningSuggestion(snapshot,sources) {
  const result=runningResult(snapshot);
  if(result.kind!=="unique")return null;
  const r=result.rows[0];
  return (sources||[]).some(p=>p.id===r.id&&safeGameName(p.name)===safeGameName(r.name)) ? {id:r.id,game:r.titles[0]} : null;
}
export const scopeNames = Object.freeze({process:"指定进程音频",system:"全电脑音频",rear:"独立后置 PCM","apex-ring":"已授权分轨",adapter:"专用适配器",telemetry:"赛车遥测","ds-native":"原生 DS","ds-system":"DS＋全电脑音频"});
export function sessionEvidence(status,result,owner,selected){
  if(!status || ["stopped","error"].includes(status.state))return status?.state==="error"?"会话出错，未生效":"没有运行中的触觉会话";
  if(!owner || owner!==selected)return "当前所选设备没有绑定这个运行会话";
  const scope=scopeNames[status.audioSourceScope]||"未确认来源";
  if(status.state!=="running"||status.running!==true)return "会话未就绪（"+scope+"），不能确认已生效";
  if(result.kind==="unique" && result.rows[0].id===status.gameTargetIdentity)
    return "会话已运行 · "+scope+"已绑定该进程实例；不代表游戏已发送震动或扳机信号";
  return "会话已运行 · "+scope+"；没有证据表明它绑定当前唯一识别的游戏";
}
