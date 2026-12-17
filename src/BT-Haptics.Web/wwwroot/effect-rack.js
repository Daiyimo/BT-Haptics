// SPDX-License-Identifier: GPL-3.0-only
import { $ } from "./state.js";
import { markDirty } from "./ui.js";

// Slot order is shared with EffectRack.Defaults and the Rust worker.
const sources = [
  ["瞬态冲击",0,90,true,"impact","跟随宽频突起，保留已选的肩键回弹。"],
  ["低频冲击",1,80,false,"bass","强调低频占比较大的起振瞬间。"],
  ["持续余震",1,50,true,"bass","低频确认后逐渐衰减。"],
  ["短促反冲",2,100,true,"impact","突出每次急促起振的前段。"],
  ["连续反冲",2,75,false,"burst","仅响应间隔不超过 200 ms 的后续短击。"],
  ["持续阻力",3,60,true,"bass","需开启低频阻力并设置基础力度，反冲优先。"],
  ["高频细节",0,55,false,"burst","提取偏高频的细碎变化。"],
  ["方向冲击",0,85,false,"background","保留较强一侧的突起差值，削弱两侧相同的声音。"],
  ["节奏脉冲",1,40,false,"burst","随重复起振发出短脉冲，适合有节拍的声音。"],
  ["环境低频",1,20,false,"ramp","跟随持续低频，建议从低强度开始。"]
];
const fields = [
  ["gain","强度",0,100,"%"],["sensitivity","灵敏度",10,250,"%"],["threshold","触发门限",0,100,"%"],
  ["attack","起振",0,100," ms"],["hold","保持",0,200," ms"],["release","释放",0,500," ms"],
  ["cooldown","冷却",0,500," ms"],["priority","优先级",0,100,""]
];
function initial(i) {
  const [,target,priority,enabled] = sources[i];
  return {enabled,target,priority,gain:100,sensitivity:100,threshold:0,attack:0,hold:0,release:0,cooldown:0};
}

let nodes = sources.map((_,i) => initial(i)), selected = 0, configured = false;
export function loadRack(rack) {
  if (!$("rackEnabled")) return;
  configured = !!rack;
  $("rackEnabled").checked = !!rack?.enabled;
  nodes = sources.map((_,i) => ({...initial(i), ...rack?.nodes?.[i]}));
  render();
}
export function readRack() {
  if (!configured && !$("rackEnabled")?.checked) return undefined;
  return {enabled:$("rackEnabled").checked,nodes:nodes.map(n => ({...n}))};
}
export function soloRack() {
  return {name:sources[selected][0], signal:sources[selected][4], rack:{
    ...readRack(),enabled:true,nodes:nodes.map((n,i) => ({...n,enabled:i === selected}))}};
}

function render() {
  const node = nodes[selected], active = $("rackEnabled").checked;
  $("rackBody").hidden = !active;
  $("rackSummary").textContent = active ? nodes.filter(n => n.enabled).length + " / 10 已启用" : "沿用原算法";
  for (const [i,button] of Array.from($("rackList").children).entries()) {
    button.setAttribute("aria-pressed",String(selected === i));
    button.classList.toggle("on", nodes[i].enabled);
    button.title = nodes[i].enabled ? "已启用" : "已关闭";
  }
  $("nodeName").textContent = sources[selected][0];
  $("nodeHint").textContent = sources[selected][5];
  $("nodeEnabled").checked = node.enabled;
  $("nodeTarget").disabled = selected === 5;
  $("nodeTarget").value = String(node.target);
  for (const [field,,,,unit] of fields) {
    $("fx-"+field).value = node[field];
    $("fx-"+field+"-value").textContent = node[field]+unit;
  }
}
export function bindRack() {
  const edit = () => { configured = true; render(); markDirty("audio"); };
  sources.forEach(([name],i) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = name;
    button.addEventListener("click",() => { selected=i; render(); });
    $("rackList").append(button);
  });
  for (const [field,name,min,max] of fields) {
    const label = document.createElement("label");
    label.className = "range-field";
    label.innerHTML = `<span>${name}<output id="fx-${field}-value"></output></span>
      <input type="range" min="${min}" max="${max}" id="fx-${field}">`;
    $("rackParams").append(label);
    $("fx-"+field).addEventListener("input", event => {
      nodes[selected][field] = Number(event.target.value);
      edit();
    });
  }
  $("rackEnabled").addEventListener("change", edit);
  $("nodeEnabled").addEventListener("change", event => { nodes[selected].enabled=event.target.checked; edit(); });
  $("nodeTarget").addEventListener("change", event => { nodes[selected].target=Number(event.target.value); edit(); });
  $("nodeReset").addEventListener("click", () => { nodes[selected]=initial(selected); edit(); });
  render();
}
