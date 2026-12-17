// SPDX-License-Identifier: GPL-3.0-only
import { axis, key } from "./gamepad-model.js";
import { $ } from "./state.js";
import { markDirty, setRange } from "./ui.js";

const defaults = {inner:0, outer:0, anti:0, limit:100, quarter:25, middle:50, upper:75, smoothing:0};
const handles = ["quarter", "middle", "upper"];

// Same uniform PCHIP nodes as StickTuning.Response. Static preview excludes time filtering.
export function stickResponse(tuning, raw) {
  if (!Number.isFinite(raw)) return 0;
  if (!tuning.enabled) return Math.min(1, Math.max(0,raw));
  if (raw <= tuning.inner / 100) return 0;
  const t = Math.min(1, (100 * raw - tuning.inner) / (100 - tuning.inner - tuning.outer));
  const y = [0, tuning.quarter, tuning.middle, tuning.upper, 100];
  const [a,b,c,d] = y.slice(1).map((n,i) => n-y[i]);
  const slope = (l,r) => l*r === 0 ? 0 : 2*l*r/(l+r);
  const m = [Math.max(0,(3*a-b)/2), slope(a,b), slope(b,c), slope(c,d), Math.max(0,(3*d-c)/2)];
  const i = Math.min(3, Math.floor(t*4)), u = 4*t-i, v = 1-u;
  const curve = (1+2*u)*v*v*y[i] + u*v*v*m[i] + (1+2*v)*u*u*y[i+1] - u*u*v*m[i+1];
  return (tuning.anti + (tuning.limit-tuning.anti)*Math.min(100, Math.max(0,curve))/100)/100;
}

export function readSticks() {
  const result = {enabled: $("stickEnabled").checked, axial: $("stickMode").value === "axial"};
  for (const key of Object.keys(defaults)) result[key] = Number($("stick-" + key).value);
  return result;
}

export function loadSticks(tuning) {
  $("stickEnabled").checked = !!tuning?.enabled;
  $("stickMode").value = tuning?.axial ? "axial" : "radial";
  for (const [key,value] of Object.entries(defaults)) $("stick-" + key).value = tuning?.[key] ?? value;
  renderSticks();
}

function handleX(cfg, index) {
  return cfg.inner + (100 - cfg.inner - cfg.outer)*(index+1)/4;
}

function renderSticks() {
  const cfg = readSticks();
  cfg.quarter = Math.min(cfg.middle, cfg.quarter);
  cfg.upper = Math.max(cfg.middle, cfg.upper);
  cfg.anti = Math.min(cfg.anti, cfg.limit-1);
  for (const key of Object.keys(defaults)) {
    setRange("stick-"+key, cfg[key], "stick-"+key+"-value", key === "smoothing" ? " ms" : "%");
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
  if (cfg.enabled) handles.forEach((_,i) => dot(handleX(cfg,i),css.color));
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
  const update = () => { renderSticks(); markDirty("dualsense"); };
  $("stickTuning").addEventListener("toggle", renderSticks);
  $("stickTuning").addEventListener("input", event => {
    if (event.target.id === "probePad") return;
    if (event.target.id === "stickProbe") renderSticks();
    else update();
  });
  $("stickReset").addEventListener("click", () => { loadSticks({enabled:true}); markDirty("dualsense"); });
  const canvas = $("stickCurve");
  let handle = null;
  const drag = event => {
    if (!handle || !canvas.hasPointerCapture(event.pointerId)) return;
    const cfg = readSticks(), rect = canvas.getBoundingClientRect();
    const value = (246-260*(event.clientY-rect.top)/rect.height)/232*100;
    $("stick-"+handle).value = Math.round((value-cfg.anti)*100/(cfg.limit-cfg.anti));
    update();
  };
  canvas.addEventListener("pointerdown", event => {
    const cfg = readSticks();
    if (!cfg.enabled || event.button !== 0) return;
    const rect = canvas.getBoundingClientRect();
    const x = (600*(event.clientX-rect.left)/rect.width-16)/5.68;
    handle = handles.find((_,i) => Math.abs(x-handleX(cfg,i)) < 4);
    if (handle) { canvas.setPointerCapture(event.pointerId); drag(event); }
  });
  canvas.addEventListener("pointermove", drag);
  canvas.addEventListener("lostpointercapture", () => { handle = null; });
}

// Mirror StickTuning.Transform and StickFilter. The browser samples at display
// cadence, so the second point is a prediction, never feedback from the bridge.
export function predictedStick(cfg, raw, previous, dt) {
  const [x, y] = raw.map(axis);
  if (!cfg.enabled) return [x, y];
  const length = Math.hypot(x, y);
  const gain = length ? stickResponse(cfg, length) / length : 0;
  const alpha = previous && cfg.smoothing > 0 && dt > 0 && dt < 100
    ? 1 - Math.exp(-dt / cfg.smoothing) : 1;
  return [x,y].map((value, i) => {
    const next = cfg.axial ? Math.sign(value) * stickResponse(cfg, Math.abs(value)) : value * gain;
    return !next || alpha === 1 ? next : previous[i] + alpha * (next - previous[i]);
  });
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
  let frame = 0, last = 0, prior = [];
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
    prior = [];
    views.forEach(draw => draw());
  }
  function tick(now) {
    if (!visible() || !select.value) return clear();
    const pad = pads().find(item => key(item) === select.value);
    if (!pad) return refresh();
    if (now-last >= 16) {
      const cfg = readSticks();
      for (const i of [0,1]) {
        const raw = [axis(pad.axes[i*2]), axis(pad.axes[i*2+1])];
        prior[i] = predictedStick(cfg, raw, prior[i], now-last);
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
    for (const pad of list) select.add(new Option(`${pad.index + 1} · ${pad.id}`, key(pad)));
    select.disabled = !list.length;
    if (list.some(pad => key(pad) === selected)) select.value = selected;
    if (select.value) frame = requestAnimationFrame(tick);
  }
  select.addEventListener("change", refresh);
  for (const event of ["gamepadconnected","gamepaddisconnected"]) window.addEventListener(event, refresh);
  document.addEventListener("visibilitychange", refresh);
  window.addEventListener("pagehide", clear);
  panel.addEventListener("toggle", refresh);
  const observer = new MutationObserver(refresh);
  for (const section of [$("workspace"), $("dualsensePanel")])
    observer.observe(section, { attributes:true, attributeFilter:["hidden"] });
}
