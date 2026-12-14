// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
// Only the hardware vibration levels are imported. Mixes are community
// tunings for KP70C, independent of the source controller's firmware layout.
const gameMixes = [
  {id:"wukong", name:"黑神话：悟空", source:"KP20D/黑神话悟空", exe:["b1-Win64-Shipping.exe"],
    note:"重击有回弹，持续低频带出握把余震", shoulder:54, grip:58, kick:[16,22], frequency:24, curve:"strong", echo:true},
  {id:"horizon", name:"极限竞速：地平线 5", source:"PG01A/地平线5-XBOX蓝牙", exe:["ForzaHorizon5.exe"],
    note:"短击轻反冲，路面持续低频带出左右扳机阻力", shoulder:29, grip:61, kick:[15,12],
    resistance:[10,7], frequency:16, curve:"linear"},
  {id:"dual", name:"怪物猎人 · 双剑", source:"KP20D/怪物猎人-双剑", exe:["MonsterHunterWorld.exe","MonsterHunterRise.exe","MonsterHunterWilds.exe"],
    note:"短促连击，减少连续握把震动", shoulder:55, grip:34, kick:[14,14], frequency:30, curve:"soft"},
  {id:"long", name:"怪物猎人 · 太刀", source:"KP20D/怪物猎人-太刀", exe:["MonsterHunterWorld.exe","MonsterHunterRise.exe","MonsterHunterWilds.exe"],
    note:"三段肩键回弹，右扳机偏重", shoulder:48, grip:52, kick:[14,23], frequency:22, curve:"strong", echo:true},
  {id:"waves", name:"鸣潮", source:"KP40D/鸣潮通用键位", exe:["Client-Win64-Shipping.exe","Wuthering Waves.exe"],
    note:"突出瞬态，保留轻柔的低频尾音", shoulder:44, grip:40, kick:[12,16], frequency:25, curve:"soft"},
  {id:"sf6", name:"街头霸王 6 · 经典", source:"PG01A/街霸6经典", exe:["StreetFighter6.exe"],
    note:"左右短击，弱化音乐与环境低频", shoulder:58, grip:30, kick:[15,15], frequency:28, curve:"soft"},
  {id:"mecha", name:"解限机", source:"KP70/解限机通用键位", exe:["MechaBREAK.exe"],
    note:"保留原方案关闭扳机的设定", shoulder:48, grip:52, kick:[0,0], frequency:20, curve:"linear"},
  {id:"pbz", name:"影之刃零", source:"Fusion-XHaptics · 音频方案", exe:["PBZ.exe"],
    levels:[2,2,2,2,2,2], note:"均衡握把纹理，短促扳机回弹，不加持续阻力",
    shoulder:48, grip:54, kick:[16,16], frequency:27, curve:"linear"},
  {id:"sim-racing", name:"拟真赛车 · 通用", source:"PG01A/拟真类赛车沉浸体验", exe:[],
    note:"突出路面低频，减少肩键和扳机干扰；手动选游戏进程", shoulder:24, grip:63,
    kick:[8,8], frequency:16, curve:"linear"},
  {id:"flight-fps", name:"第一人称 · 飞行射击", source:"PG01A/适用第一人称飞行射击", exe:[],
    note:"突出开火短击和肩键回弹，削弱背景余震；手动选游戏进程", shoulder:56, grip:34,
    kick:[15,20], frequency:27, curve:"soft", echo:true}
];

function gameLevels(game) {
  return game.levels ?? betopLevels[game.id];
}

function readBetopLevels(text) {
  const cfg = JSON.parse(text.replace(/^\uFEFF/, "").replace(/\0+$/, ""));
  const base = cfg?.data?.base;
  if (cfg?.header?.type !== "cfg" || !base?.config_base_index1)
    throw new Error("仅支持包含震动档位的北通 JSON 格式 .cfg 文件。");
  const level = n => {
    if (!Number.isInteger(n) || n < 0 || n > 4) throw new Error("震动档位缺失或超出 0–4 范围。");
    return n;
  };
  const vibration = base.config_base_index1;
  const levels = ["Lhandler","Rhandler","Ltrigger","Rtrigger"].map(key => level(vibration["shake_"+key+"_intensity"]));
  if (base.config_lbrb_motor != null) {
    for (const i of [0,1]) levels.push(level(base.config_lbrb_motor[i]?.shake_intensity));
  }
  return levels;
}

function buildGameProfile(game, levels, current = {}) {
  // Built-ins are 6D mixes. For a local file, never invent output for
  // a shoulder channel that is absent from the source controller.
  const fallback = game.id ? 2 : 0;
  const [left, right, lt, rt, lb = fallback, rb = fallback] = levels;
  const scale = (intensity, target, cap) => Math.min(cap, Math.round(intensity * target / 2));
  const grips = [left, right].map(n => scale(n, game.grip, 85));
  const shoulders = [lb, rb].map(n => scale(n, game.shoulder, 80));
  const strengths = [lt, rt].map((n,i) => scale(n, game.kick[i], 36));
  const resistance = [lt, rt].map((n,i) => scale(n, game.resistance?.[i] ?? 0, 36));
  const side = i => ({strength:strengths[i], base:resistance[i], start:4,
    frequency:game.frequency, travel:9, followShared:false});
  // A new mix must not inherit stale per-channel overrides or voice suppression.
  const channels = [null,null,null,null,null,null];
  for (const [start, pair, threshold] of [[0,shoulders,5],[2,grips,8]]) {
    if (pair[0] !== pair[1]) pair.forEach((gain,i) => {
      channels[start+i] = {gain, sensitivity:100, threshold};
    });
  }
  return {
    closeAction:current.closeAction || "ask", audioResponse:"adaptive", gamePreset:game.id,
    adaptiveGripCurve:game.curve, adaptiveShoulderEcho:!!game.echo, adaptiveTriggers:strengths.some(Boolean) || resistance.some(Boolean),
    adaptiveResistance:resistance.some(Boolean),
    shoulder:shoulders.some(Boolean), shoulderGain:Math.max(...shoulders), shoulderThreshold:5,
    grip:grips.some(Boolean), audioGrip:true, gripGain:Math.max(...grips), gripThreshold:8,
    trigger:false, kick:Math.max(...strengths), base:Math.max(...resistance), start:4, frequency:game.frequency,
    sensitivity:100, triggerThreshold:10, triggerPress:false, shoulderPress:false,
    triggers:{left:side(0),right:side(1)},
    channels:channels.some(Boolean) ? channels : null, dialogueStrength:0, bgm:false
  };
}

function suggestedProcess(game, sources) {
  if (!game) return "";
  // A generic UE executable is not a unique game identity.
  const choices = sources.filter(item => game.exe.some(name =>
    name !== "Client-Win64-Shipping.exe" && name.toLowerCase() === item.name.toLowerCase()));
  return choices.length === 1 ? choices[0].id : "";
}

function gameBusy() {
  return !state.profile || state.loading || state.saving || state.presetsBusy || state.motorTesting ||
    state.busy || state.resetting || activeSession();
}

function updateGameAvailability() {
  const supported = !!selectedDevice()?.nativeRhythm;
  const busy = gameBusy();
  $("gameQuick").hidden = !supported || state.mode !== "audio";
  $("quickMix").disabled = !!busy;
  $("applyQuickMix").disabled = !!busy || !$("quickMix").value;
  $("gameHelp").textContent = !supported && !state.demo ? "连接支持直驱的鲲鹏 70 6D 后可套用。"
    : state.demo ? "离线试调只更改演示参数。"
    : activeSession() ? "停止当前会话后可更换游戏方案。"
    : "套用后在首页核对游戏进程，点击启动时自动保存。已有的同名设备预设会保留。";
  for (const button of $("gameCards").querySelectorAll("button")) {
    button.disabled = !!busy || (!state.demo && !supported);
  }
  $("copyGameMixes").disabled = !!busy || !supported || !state.presetTag;
  $("importBetop").disabled = !!busy || !supported || !state.presetTag;
}

function useGameMix(game) {
  if (!game || gameBusy() || !(state.demo || selectedDevice()?.nativeRhythm)) return;
  if (state.dirty.has("audio") && !confirm("套用游戏方案会替换未保存的音频参数。继续吗？")) return;
  if (state.mode !== "audio") setMode("audio");
  state.profile = buildGameProfile(game, gameLevels(game), state.profile);
  state.audioProcessId = "";
  state.suggestGame = !state.demo;
  applyProfileToForm();
  markDirty();
  renderSession(state.session);
  navigateTo(state.demo ? "tuning" : "workspace");
  toast(state.demo ? "已载入离线演示。" : "已套用「" + game.name + "」，请选择游戏进程后启动。");
}

async function importBetopFile(file) {
  if (!file || gameBusy() || !selectedDevice()?.nativeRhythm || !state.presetTag) return;
  const revision = state.loadRevision;
  try {
    if (file.size > 524288) throw new Error("北通 .cfg 文件不能超过 512 KiB。");
    const levels = readBetopLevels(await file.text());
    if (revision !== state.loadRevision || gameBusy()) return;
    const name = ("6D · " + file.name.replace(/\.cfg$/i, "")).slice(0,40).trim();
    const error = presetNameError(name);
    if (error) throw new Error(error);
    const neutral = {id:null, shoulder:45, grip:50, kick:[16,16], frequency:20, curve:"linear"};
    const settings = buildGameProfile(neutral, levels, state.profile);
    if (!settings.grip && !settings.shoulder && !settings.adaptiveTriggers)
      throw new Error("这份配置已关闭全部震动通道。");
    await savePresetList([...state.presets, {name, settings}]);
  } catch (error) { toast(error.message, true); }
}

function bindGameLibrary() {
  const quick = $("quickMix");
  quick.add(new Option("选择 6D 游戏方案", ""));
  for (const game of gameMixes) {
    quick.add(new Option(game.name, game.id));
    const mix = buildGameProfile(game, gameLevels(game));
    const card = document.createElement("article");
    card.className = "game-card";
    const add = (tag, text) => {
      const element = document.createElement(tag);
      element.textContent = text;
      card.append(element);
      return element;
    };
    add("h3", game.name);
    add("p", game.note);
    const values = add("p", "");
    values.className = "game-mix";
    for (const label of ["肩键 " + mix.shoulderGain + "%", "握把 " + mix.gripGain + "%",
      mix.adaptiveTriggers ? "LT " + mix.triggers.left.strength + " / RT " + mix.triggers.right.strength : "扳机关闭"]) {
      const value = document.createElement("span");
      value.textContent = label;
      values.append(value);
    }
    if (mix.adaptiveResistance) {
      const value = document.createElement("span");
      value.textContent = "阻力 " + mix.triggers.left.base + " / " + mix.triggers.right.base;
      values.append(value);
    }
    const footer = add("footer", "");
    const source = document.createElement("small");
    source.textContent = document.documentElement.classList.contains("public-release")
      ? "社区调校 · 统一基线" : (game.levels ? "Fusion-XHaptics" : game.source.split("/")[0]) + " · 6D 适配";
    source.title = game.levels ? game.source : game.source + ".cfg";
    const apply = document.createElement("button");
    apply.className = "secondary-button";
    apply.type = "button";
    apply.textContent = "套用";
    apply.dataset.game = game.id;
    apply.setAttribute("aria-label", "套用" + game.name);
    apply.addEventListener("click", () => useGameMix(game));
    footer.append(source, apply);
    $("gameCards").append(card);
  }
  quick.addEventListener("change", updateGameAvailability);
  $("applyQuickMix").addEventListener("click", () => useGameMix(gameMixes.find(g => g.id === quick.value)));
  $("copyGameMixes").addEventListener("click", async () => {
    if (gameBusy() || !selectedDevice()?.nativeRhythm || !state.presetTag) return;
    const additions = gameMixes.map(game => ({
      name:"6D · " + game.name, settings:buildGameProfile(game, gameLevels(game), state.profile)
    })).filter(item => !presetNameError(item.name));
    if (!additions.length) return toast("所有方案均已加入设备预设。");
    await savePresetList([...state.presets, ...additions]);
  });
  $("importBetop").addEventListener("click", () => $("betopFile").click());
  $("betopFile").addEventListener("change", event => {
    const file = event.target.files[0];
    event.target.value = "";
    importBetopFile(file);
  });
}

if (typeof module !== "undefined") module.exports = { gameMixes, readBetopLevels, buildGameProfile, suggestedProcess };
