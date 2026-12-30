// SPDX-License-Identifier: GPL-3.0-only
import { axis, key, displayName } from "./gamepad-model.js";
import { $, state } from "./state.js";
import { markDirty, setRange } from "./ui.js";

const defaults = {inner:0, outer:0, anti:0, limit:100, quarter:25, middle:50, upper:75, smoothing:0,
  scaleX:100, scaleY:100, cutoff:15, beta:6};
const handles = [null,"point1","quarter","point3","middle","point5","upper","point7",null];
const empty = {...defaults, axial:false, curve:"pchip", dynamic:false, point1:null,point3:null,point5:null,point7:null};
const presets = {
  original:{},
  aim:{inner:5, quarter:10, middle:32, upper:65, dynamic:true, scaleY:85},
  turn:{inner:4, outer:6, quarter:40, middle:67, upper:88, scaleX:125},
  action:{inner:6, outer:4, anti:4, smoothing:10, curve:"s"},
  fight:{axial:true, inner:12, outer:20, anti:15, curve:"linear"},
  jump:{axial:true, inner:8, outer:8, scaleX:115, quarter:32, middle:61, upper:82},
  drift:{inner:16, dynamic:true, cutoff:12, beta:4}
};
const triggers = ["lt","rt"];
let sides = [{...empty}, {...empty}], side = 0, split = false, revision = 0;

function pchip(cfg, t) {
  const y = handles.map((name,i) => name ? cfg[name] : i ? 100 : 0);
  const x = y.map((_,i) => i).filter(i => y[i] != null);
  const slope = k => {
    const edge = !k || k === x.length-1, step = k === x.length-1 ? -1 : 1;
    const a = edge ? x[k] : x[k-1], b = edge ? x[k+step] : x[k], c = x[k+(edge ? 2 : 1)*step];
    const l = b-a, r = c-b, d = (y[b]-y[a])/l, f = (y[c]-y[b])/r;
    if (edge) return Math.max(0, ((2*l+r)*d-l*f)/(l+r));
    return d*f === 0 ? 0 : 3*(l+r)/((l+2*r)/d+(2*l+r)/f);
  };
  let i = 0;
  while (i < x.length-2 && t*8 > x[i+1]) i++;
  const h = x[i+1]-x[i], u = (t*8-x[i])/h, v = 1-u;
  return ((1+2*u)*v*v*y[x[i]] + u*v*v*h*slope(i) + (1+2*v)*u*u*y[x[i+1]] - u*u*v*h*slope(i+1))/100;
}

export function stickResponse(cfg, raw) {
  if (!Number.isFinite(raw)) return 0;
  if (!cfg.enabled) return Math.min(1, Math.max(0,raw));
  if (raw <= cfg.inner/100) return 0;
  const t = Math.min(1, (100*raw-cfg.inner)/(100-cfg.inner-cfg.outer));
  const value = cfg.curve === "linear" ? t : cfg.curve === "exp" ? t*t :
    cfg.curve === "s" ? t*t*(3-2*t) : pchip(cfg,t);
  return (cfg.anti+(cfg.limit-cfg.anti)*Math.min(1,Math.max(0,value)))/100;
}

function current(i = side) {
  return {...sides[i],enabled:$("stickEnabled").checked};
}
export function readSticks() {
  const result = current(0);
  if (!$("stickLinked").checked) result.right = current(1);
  for (const name of triggers) {
    const inner = Number($(name+"-inner").value), limit = Number($(name+"-limit").value);
    const curve = $(name+"-curve").value;
    if (inner || limit !== 100 || curve !== "linear") result[name] = {inner,limit,curve};
  }
  return result;
}
function presetOf(cfg) {
  return Object.keys(presets).find(key => Object.entries({...empty,...presets[key]}).every(([k,v]) => cfg[k] === v)) || "custom";
}
export function loadSticks(tuning) {
  const extract = cfg => Object.fromEntries(Object.entries(empty).map(([k,v]) => [k,cfg?.[k] ?? v]));
  $("stickEnabled").checked = !!tuning?.enabled;
  $("stickLinked").checked = !tuning?.right;
  side = 0;
  split = !!tuning?.right;
  sides = [extract(tuning), extract(tuning?.right ?? tuning)];
  for (const name of triggers) {
    $(name+"-inner").value = tuning?.[name]?.inner ?? 0;
    $(name+"-limit").value = tuning?.[name]?.limit ?? 100;
    $(name+"-curve").value = tuning?.[name]?.curve ?? "linear";
  }
  revision++;
  renderSticks();
}

function handleX(cfg, index) {
  return cfg.inner + (100 - cfg.inner - cfg.outer)*index/8;
}

function normalize(cfg) {
  cfg.quarter = Math.min(cfg.middle, cfg.quarter);
  cfg.upper = Math.max(cfg.middle, cfg.upper);
  cfg.anti = Math.min(cfg.anti, cfg.limit-1);
  for (const i of [1,3,5,7]) {
    const key = handles[i], lo = cfg[handles[i-1]] ?? 0, hi = cfg[handles[i+1]] ?? 100;
    if (cfg[key] != null) cfg[key] = Math.max(lo, Math.min(hi,cfg[key]));
  }
}
function renderSticks() {
  const cfg = current();
  $("stickSide").value = String(side);
  $("stickSide").disabled = $("stickLinked").checked;
  $("stickMode").value = cfg.axial ? "axial" : "radial";
  $("stickShape").value = cfg.curve;
  $("stickFilter").value = cfg.dynamic ? "euro" : cfg.smoothing ? "ema" : "off";
  $("stickPreset").value = presetOf(cfg);
  for (const key of Object.keys(defaults)) {
    setRange("stick-"+key,cfg[key],"stick-"+key+"-value",key === "smoothing" ? " ms" : key === "beta" ? "" : "%");
  }
  $("stick-cutoff-value").textContent = (cfg.cutoff / 10).toFixed(1)+" Hz";
  for (const k of ["quarter","middle","upper"]) $("stick-"+k).closest("label").hidden = cfg.curve !== "pchip";
  for (const k of ["cutoff","beta"]) $("stick-"+k).closest("label").hidden = !cfg.dynamic;
  $("stick-smoothing").closest("label").hidden = cfg.dynamic || !cfg.smoothing;
  $("stickKnots").hidden = cfg.curve !== "pchip";
  const point = cfg[handles[Number($("knotPosition").value)]];
  $("knotToggle").textContent = point == null ? "插入节点" : "删除节点";
  $("knotValue").closest("label").hidden = point == null;
  if (point != null) setRange("knotValue",point,"knotValueText");
  for (const name of triggers) for (const field of ["inner","limit"]) {
    const id = name+"-"+field;
    setRange(id,$(id).value,id+"-value");
  }
  $("stickFields").disabled = !cfg.enabled;
  const raw = Number($("stickProbe").value);
  $("stickReadout").textContent = raw + "% → " + Math.round(stickResponse(cfg, raw/100)*100) + "%";
  if (!$("stickTuning").open) return;
  const canvas = $("stickCurve"), ctx = canvas.getContext("2d");
  const css = getComputedStyle(canvas);
  ctx.clearRect(0,0,600,260);
  ctx.lineWidth = 2;
  ctx.strokeStyle = css.getPropertyValue("--line");
  ctx.beginPath();
  for (let i=0;i<=4;i++) {
    ctx.moveTo(16+142*i,14); ctx.lineTo(16+142*i,246);
    ctx.moveTo(16,14+58*i); ctx.lineTo(584,14+58*i);
  }
  ctx.moveTo(16,246); ctx.lineTo(584,14); ctx.stroke();
  const dot = (x,color) => {
    ctx.fillStyle = color;
    ctx.beginPath(); ctx.arc(16+x*5.68,246-232*stickResponse(cfg,x/100),8,0,Math.PI*2); ctx.fill();
  };
  ctx.strokeStyle = css.color;
  ctx.lineWidth = 4;
  ctx.beginPath();
  for (let i=0; i<=400; i++) ctx.lineTo(16+568*i/400,246-232*stickResponse(cfg,i/400));
  ctx.stroke();
  if (cfg.enabled && cfg.curve === "pchip") handles.forEach((name,i) => {
    if (name && cfg[name] != null) dot(handleX(cfg,i),css.color);
  });
  dot(raw,css.getPropertyValue("--body"));
}

export function bindSticks() {
  bindStickComparison();
  $("stickJump").addEventListener("click", () => {
    const panel = $("stickTuning");
    panel.open = true;
    panel.querySelector("summary").focus({preventScroll: true});
    panel.scrollIntoView({block:"start"});
  });
  const update = () => {
    normalize(sides[side]);
    revision++;
    renderSticks();
    markDirty("dualsense");
  };
  const knot = () => Number($("knotPosition").value);
  $("stickTuning").addEventListener("toggle", renderSticks);
  $("stickTuning").addEventListener("input", event => {
    const el = event.target, id = el.id, cfg = sides[side];
    if (id === "probePad") return;
    if (id === "stickSide") side = Number(el.value);
    if (["stickSide","stickProbe","knotPosition"].includes(id)) return renderSticks();
    if (id === "stickLinked") {
      if (el.checked) side = 0;
      else if (!split) { sides[1] = {...sides[0]}; split = true; }
    } else if (id === "stickPreset") {
      if (el.value === "custom") return;
      sides[side] = {...empty,...presets[el.value]};
    } else if (id === "stickFilter") {
      cfg.dynamic = el.value === "euro";
      cfg.smoothing = el.value === "ema" ? cfg.smoothing || 20 : 0;
    } else if (id === "stickMode") cfg.axial = el.value === "axial";
    else if (id === "stickShape") cfg.curve = el.value;
    else if (id === "knotValue") cfg[handles[knot()]] = Number(el.value);
    else if (id.startsWith("stick-")) cfg[id.slice(6)] = Number(el.value);
    update();
  });
  $("knotToggle").addEventListener("click", () => {
    const cfg = sides[side], key = handles[knot()];
    cfg[key] = cfg[key] == null ? Math.round(pchip(cfg,knot()/8)*100) : null;
    update();
  });
  $("stickReset").addEventListener("click", () => { sides[side] = {...empty}; update(); });
  const canvas = $("stickCurve");
  let handle = null;
  const drag = event => {
    if (!handle || !canvas.hasPointerCapture(event.pointerId)) return;
    const cfg = sides[side], rect = canvas.getBoundingClientRect();
    const value = (246-260*(event.clientY-rect.top)/rect.height)/232*100;
    cfg[handle] = Math.max(0,Math.min(100,Math.round((value-cfg.anti)*100/(cfg.limit-cfg.anti))));
    update();
  };
  canvas.addEventListener("pointerdown", event => {
    const cfg = current();
    if (!cfg.enabled || cfg.curve !== "pchip" || event.button !== 0) return;
    const rect = canvas.getBoundingClientRect();
    const x = (600*(event.clientX-rect.left)/rect.width-16)/5.68;
    let distance = 4;
    handles.forEach((key,i) => {
      const d = Math.abs(x-handleX(cfg,i));
      if (cfg[key] != null && d < distance) { handle = key; distance = d; }
    });
    if (handle) {
      if (handle.startsWith("point")) $("knotPosition").value = handle.slice(-1);
      canvas.setPointerCapture(event.pointerId);
      drag(event);
    }
  });
  canvas.addEventListener("pointermove", drag);
  canvas.addEventListener("lostpointercapture", () => { handle = null; });
}

// Mirror StickTuning.Transform and StickFilter. The browser samples at display
// cadence, so the second point is a prediction, never feedback from the bridge.
export function predictedStick(cfg, raw, previous, dt, history = []) {
  const axes = raw.map(axis);
  if (!cfg.enabled) return axes;
  const x = axes[0]*(cfg.scaleX ?? 100)/100, y = axes[1]*(cfg.scaleY ?? 100)/100;
  const length = Math.hypot(x, y);
  const gain = length ? stickResponse(cfg, length) / length : 0;
  return [x,y].map((value, i) => {
    const next = cfg.axial ? Math.sign(value) * stickResponse(cfg, Math.abs(value)) : value * gain;
    let alpha = 1, speed = 0;
    if (previous && next && dt > 0 && dt < 100) {
      if (cfg.dynamic) {
        const seconds = dt/1000;
        const weight = hz => 1/(1+1/(2*Math.PI*hz*seconds));
        const last = history[i] || {raw:previous[i], speed:0};
        speed = last.speed + weight(1)*((next-last.raw)/seconds-last.speed);
        alpha = weight(cfg.cutoff/10 + cfg.beta*Math.abs(speed));
      } else if (cfg.smoothing) alpha = 1-Math.exp(-dt/cfg.smoothing);
    }
    history[i] = {raw:next, speed};
    return alpha === 1 ? next : previous[i]+alpha*(next-previous[i]);
  });
}

// Status/diagnostic rescans of the same target are not a physical switch.
export function stickProbeIdentity(device) {
  return device?.id ? JSON.stringify([device.id, device.pid, device.vendorId, device.transport,
    device.input, device.access]) : "";
}
function bindStickComparison() {
  const panel = $("stickTuning"), select = $("probePad");
  const views = ["左摇杆", "右摇杆"].map(label => {
    const view = document.createElement("div");
    view.innerHTML = `<svg viewBox="-62 -62 124 124" aria-hidden="true">
      <circle r="56"/><circle r="28" stroke-dasharray="3 3"/><path d="M-56 0H56M0 -56V56"/>
      <circle class="probe-input" r="5"/><circle class="probe-result" r="3"/>
    </svg><div><strong>${label}</strong><span>输入 <b>—</b></span><span>预测 <b>—</b></span></div>`;
    $("probePair").append(view);
    const dots = view.querySelectorAll("circle[class]"), numbers = view.querySelectorAll("b");
    return (raw, result) => [raw,result].forEach((pair, i) => {
      const [x, y] = pair || [0,0];
      dots[i].setAttribute("cx", x * 56);
      dots[i].setAttribute("cy", y * 56);
      const text = pair ? Math.round(x*100) + "% / " + Math.round(y*100) + "%" : "—";
      if (numbers[i].textContent !== text) numbers[i].textContent = text;
    });
  });
  let frame = 0, last = 0, prior = [], history = [[],[]], seen = -1;
  const visible = () => panel.open && !document.hidden && !panel.closest("[hidden]");
  function pads() {
    try {
      return Array.from(navigator.getGamepads?.() || []).filter(
        pad => pad?.connected && pad.mapping === "standard" && pad.axes.length >= 4);
    } catch { return []; }
  }
  function clear() {
    cancelAnimationFrame(frame);
    frame = last = 0;
    prior = []; history = [[],[]];
    views.forEach(draw => draw());
  }
  function tick(now) {
    if (!visible() || !select.value) return clear();
    const pad = pads().find(item => key(item) === select.value);
    if (!pad) return refresh();
    if (now-last >= 16) {
      if (seen !== revision) { prior = []; history = [[],[]]; seen = revision; }
      const cfg = current(0), right = $("stickLinked").checked ? cfg : current(1);
      for (const i of [0,1]) {
        const raw = [axis(pad.axes[i*2]), axis(pad.axes[i*2+1])];
        prior[i] = predictedStick(i ? right : cfg, raw, prior[i], now-last, history[i]);
        views[i](raw, prior[i]);
      }
      last = now;
    }
    frame = requestAnimationFrame(tick);
  }
  function refresh() {
    clear();
    const selected = select.value;
    if (!visible()) { select.value = ""; return; }
    const list = pads();
    select.replaceChildren(new Option(list.length ? "请选择实体手柄" : "按下手柄按键后选择设备", ""));
    for (const pad of list) select.add(new Option(`${pad.index + 1} · ${displayName(pad, state.devices, list.length)}`, key(pad)));
    select.disabled = !list.length;
    if (list.some(pad => key(pad) === selected)) select.value = selected;
    if (select.value) frame = requestAnimationFrame(tick);
  }
  let targetIdentity = stickProbeIdentity(state.devices.find(device => device.id === state.selectedId));
  document.addEventListener("bth:device", event => {
    const next = stickProbeIdentity(event.detail);
    if (next === targetIdentity) return;
    targetIdentity = next;
    select.value = "";
    refresh();
  });
  select.addEventListener("change", refresh);
  for (const event of ["gamepadconnected","gamepaddisconnected"]) window.addEventListener(event, refresh);
  document.addEventListener("visibilitychange", refresh);
  window.addEventListener("pagehide", clear);
  panel.addEventListener("toggle", refresh);
  const observer = new MutationObserver(refresh);
  for (const section of [$("workspace"), $("dualsensePanel")])
    observer.observe(section, { attributes:true, attributeFilter:["hidden"] });
}
