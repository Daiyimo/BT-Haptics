// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { safeGameName } from "./game-detection-model.js";
import { betopLevels } from "./public-game-levels.js";
import { $, activeSession, state } from "./state.js";
import { liveMixIssue, selectedDevice } from "./ui.js";
import { capabilityControls } from "./hardware-capabilities.js";

// Community tunings for KP70C. Import only the vibration levels.
export const gameMixes = [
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
  {id:"hollow-knight", name:"空洞骑士", source:"BT-Haptics", response:"rhythm", press:true, exe:[],
    levels:[2,2,2,2,2,2], note:"冲刺用短反冲，松开即停。扳机需要唯一匹配的 XInput 手柄", shoulder:36, grip:38, kick:[10,12], frequency:22, curve:"linear"},
  {id:"star-rail", name:"崩坏：星穹铁道", source:"BT-Haptics", response:"rhythm", voice:"strict", exe:[],
    levels:[2,2,2,2,2,2], note:"减弱演唱和对白，保留鼓点与战斗冲击", shoulder:34, grip:38, kick:[10,10], frequency:21, curve:"linear"},
  {id:"rhythm-action", name:"动作游戏 · 通用短击", source:"BT-Haptics", response:"rhythm", exe:[],
    levels:[2,2,2,2,2,2], note:"适合没有专属方案的游戏，轻握把、短反冲，减少持续配乐干扰", shoulder:40, grip:36, kick:[12,12], frequency:22, curve:"linear"},
  {id:"dead-cells", name:"死亡细胞", source:"BT-Haptics", exe:["deadcells.exe","deadcells_gl.exe"],
    levels:[2,2,2,2,2,2], note:"压低持续配乐，保留斩击和落地短震", shoulder:48, grip:34, kick:[12,14], frequency:24, curve:"soft"},
  {id:"effects", name:"音游与魂类 · 音效优先", source:"BT-Haptics", exe:[],
    levels:[2,2,2,2,2,2], note:"减弱重复鼓点和环境低频，手动选择游戏进程", shoulder:44, grip:36, kick:[12,12], frequency:25, curve:"soft"},
  {id:"zelda-totk", name:"塞尔达 · 旷野之息 / 王国之泪 · 音效优先", source:"BT-Haptics", response:"rhythm", voice:"balanced",
    exe:["Cemu.exe","Ryujinx.exe","Ryujinx.Ava.exe","yuzu.exe"],
    levels:[2,2,2,2,2,2], note:"节奏脉冲可采集明确选择的模拟器或游戏进程，未选进程时不自动使用全电脑声音。开启音效聚焦与谐波抑制，保留脚步、挥砍、命中和爆炸，减少格鲁德小镇等持续配乐误振；四通道握把与扳机",
    shoulder:0, grip:38, kick:[12,14], frequency:24, curve:"soft"},
  {id:"flight-fps", name:"第一人称 · 飞行射击", source:"PG01A/适用第一人称飞行射击", exe:[],
    note:"突出开火短击和肩键回弹，削弱背景余震；手动选游戏进程", shoulder:56, grip:34,
    kick:[15,20], frequency:27, curve:"soft", echo:true}
];

// Original Flydigi grip-only templates. These are not vendor game data and do
// not claim independent stems, native haptics, force triggers or DS support.
export const flydigiTemplates = [
  {id:"flydigi-clear", name:"飞智 · 动作清晰（原创）", flydigiStyle:"clear", response:"continuous"},
  {id:"flydigi-rich", name:"飞智 · 环境丰富（原创）", flydigiStyle:"rich", response:"continuous"},
  {id:"flydigi-voice", name:"飞智 · 低语音混合（原创）", flydigiStyle:"rich", response:"continuous",
    voice:"balanced", harmonic:true}
]; // 赛车请显式选择公开 UDP 遥测；重复清晰模板不是赛车适配。

export function flydigiGameStyle(game) {
  return game.flydigiStyle === "rich" || ["horizon","sim-racing","mecha"].includes(game.id) ? "rich" : "clear";
}

export function gameLevels(game) {
  return game.levels ?? betopLevels[game.id];
}

export function readBetopLevels(text) {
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

export function buildGameProfile(game, levels, current = {}, device = null) {
  if (device?.brand === "flydigi" && device?.provider === "flydigi" && device?.gripContinuous === true) {
    const style = flydigiGameStyle(game);
    const originalGain=style==="rich"?45:50;
    const concrete = !!game.id && !flydigiTemplates.some(t=>t.id===game.id);
    const source = concrete ? "process" : (current.flydigiInputSource === "system" && current.audioSourceExplicit !== true ? "process" : current.flydigiInputSource ?? "process");
    const requestedMode = ["custom","deep","pure"].includes(current.sourceMode)?current.sourceMode:"custom";
    const sourceMode = requestedMode === "deep" && ["rear","apex-ring","telemetry"].includes(source) ? "custom" : requestedMode;
    return {
      closeAction: current.closeAction || "ask",
      audioResponse: "continuous",
      sourceMode,
      flydigiInputSource: source,
      audioSourceExplicit: !concrete && source === "system" && current.audioSourceExplicit === true,
      gamePreset: null, // Flydigi templates are tuning only; keep the selected process across save.
      grip: true,
      audioGrip: true,
      gripGain: originalGain,
      gripThreshold: 5,
      shoulder: false,
      shoulderGain: 0,
      trigger: false,
      kick: 0,
      base: 0,
      start: 0,
      frequency: 0,
      sensitivity: 100,
      triggerThreshold: 0,
      triggerPress: false,
      shoulderPress: false,
      adaptiveTriggers: false,
      adaptiveResistance: false,
      adaptiveShoulderEcho: false,
      adaptiveGripCurve: "linear",
      blendEnabled: false,
      adaptiveShare: 0,
      mixGrip: false,
      adapterInput: false,
      channels: null,
      dialogueStrength: 0,
      bgm: false,
      voiceFilter: game.voice ?? "off",
      impactProtection: true,
      focusEffects: true,
      harmonicSuppression: game.harmonic === true,
      autoGain: false,
      flydigiGripStyle: style
    };
  }
  const controls = device ? capabilityControls(device) : null;
  const canShoulder = !controls || controls.shoulders;
  const canGrip = !controls || controls.grips;
  const canTrigger = !controls || controls.triggers;
  const canForce = !controls || controls.force;
  // Built-ins are 6D mixes. For a local file, never invent output for
  // a shoulder channel that is absent from the source controller.
  const fallback = game.id ? 2 : 0;
  const [left, right, lt, rt, lb = fallback, rb = fallback] = levels;
  const scale = (intensity, target, cap) => Math.min(cap, Math.round(intensity * target / 2));
  const grips = [left, right].map(n => scale(n, game.grip, 85));
  const shoulders = canShoulder ? [lb, rb].map(n => scale(n, game.shoulder, 80)) : [0, 0];
  const strengths = canTrigger ? [lt, rt].map((n,i) => scale(n, game.kick[i], 36)) : [0, 0];
  const resistance = canForce ? [lt, rt].map((n,i) => scale(n, game.resistance?.[i] ?? 0, 36)) : [0, 0];
  const side = i => ({strength:strengths[i], base:resistance[i], start:canForce ? 4 : 0,
    frequency:canForce ? game.frequency : 0, travel:9, followShared:false});
  // A new mix must not inherit stale per-channel overrides or voice suppression.
  const channels = [null,null,null,null,null,null];
  if (!canShoulder) channels.splice(0, 2, current.channels?.[0] ?? null, current.channels?.[1] ?? null);
  if (!canGrip) channels.splice(2, 2, current.channels?.[2] ?? null, current.channels?.[3] ?? null);
  if (!canTrigger) channels.splice(4, 2, current.channels?.[4] ?? null, current.channels?.[5] ?? null);
  for (const [start, pair, threshold] of [[0,shoulders,5],[2,grips,8]]) {
    if ((start === 0 ? canShoulder : canGrip) && pair[0] !== pair[1]) pair.forEach((gain,i) => {
      channels[start+i] = {gain, sensitivity:100, threshold};
    });
  }
  return {
    closeAction:current.closeAction || "ask", audioResponse:game.response ?? "adaptive", gamePreset:game.id,
    audioSourceExplicit: game.id ? false : current.audioSourceExplicit === true,
    adaptiveGripCurve:game.curve, adaptiveShoulderEcho:canShoulder && !!game.echo,
    adaptiveTriggers:canTrigger && (strengths.some(Boolean) || resistance.some(Boolean)),
    adaptiveResistance:canForce && resistance.some(Boolean),
    shoulder:canShoulder && shoulders.some(Boolean), shoulderGain:Math.max(...shoulders), shoulderThreshold:5,
    grip:canGrip && grips.some(Boolean), audioGrip:canGrip, gripGain:Math.max(...grips), gripThreshold:8,
    trigger:canTrigger && game.response === "rhythm" && strengths.some(Boolean),
    kick:canTrigger ? Math.max(...strengths) : 0,
    base:canForce ? Math.max(...resistance) : 0,
    start:canForce ? 4 : 0,
    frequency:canForce ? game.frequency : 0,
    sensitivity:100, triggerThreshold:game.response === "rhythm" ? 16 : 10, triggerPress:!!game.press, shoulderPress:false,
    triggers:canTrigger ? {left:side(0),right:side(1)} : current.triggers,
    channels:channels.some(Boolean) ? channels : null, dialogueStrength:0, bgm:false,
    voiceFilter:game.voice ?? "balanced", impactProtection:true, focusEffects:game.resistance == null, harmonicSuppression:game.source === "BT-Haptics"
  };
}

export function suggestedProcess(game, sources) {
  if (!game) return "";
  // A generic UE executable is not a unique game identity.
  const choices = sources.filter(item => game.exe.some(name =>
    safeGameName(name) && safeGameName(name) === safeGameName(item.name)));
  return choices.length === 1 ? choices[0].id : "";
}

export function gameBusy() {
  return (activeSession()&&selectedDevice()?.gripContinuous===true) || !state.profile || state.loading || state.saving || state.presetsBusy || state.motorTesting ||
    state.busy || state.resetting || state.serviceDisconnected || !!liveMixIssue();
}

export function gameChoices(flydigi){return flydigi?flydigiTemplates:gameMixes;}
export function updateGameAvailability() {
  const controls = capabilityControls(selectedDevice());
  const supported = controls.trusted && (controls.grips || controls.shoulders || controls.triggers);
  const flydigiBrand=selectedDevice()?.brand==="flydigi";
  const quick=$("quickMix"),family=flydigiBrand?"flydigi":"betop";
  if((selectedDevice()||state.demo)&&quick.dataset.family!==family){
    quick.dataset.family=family;
    quick.replaceChildren(new Option(flydigiBrand?"选择握把风格":"选择游戏方案",""));
    for(const game of gameChoices(flydigiBrand))quick.add(new Option(game.name,game.id));
  }
  $("gameCards").hidden=flydigiBrand;
  $("betopLibraryHint").hidden=flydigiBrand;
  $("betopPublicHint").hidden=flydigiBrand;
  $("gameLibraryTitle").textContent=flydigiBrand?"原创握把风格":"游戏方案";
  $("gameLibrarySubtitle").textContent=flydigiBrand?"飞智 · 通用原创模板，不是专属原生适配":"鲲鹏系 · 游戏参考与自适应音频";
  $("gameQuickLabel").textContent=flydigiBrand?"握把风格":"游戏方案";
  const busy = gameBusy();
  $("gameQuick").hidden = !supported || state.mode !== "audio";
  $("quickMix").disabled = !!busy;
  $("quickMix").title = $("applyQuickMix").title = liveMixIssue();
  $("applyQuickMix").disabled = !!busy || !$("quickMix").value;
  $("gameHelp").textContent = !supported && !state.demo ? "连接支持直驱的鲲鹏手柄后可套用。"
    : state.demo ? "离线试调只更改演示参数。"
    : liveMixIssue() || (activeSession() ? "同音源的通用力度设置可实时调整。切换具体游戏或音源前请停止，再选择相应进程。"
    : "选择游戏或音乐播放器进程后启动。需要听所有电脑声音时，手动勾选全电脑音频；独立适配器无数据时等待。");
  for (const button of $("gameCards").querySelectorAll("button")) {
    button.disabled = !!busy || (!state.demo && !supported);
  }
  const flydigi=flydigiBrand;
  if(flydigi) $("gameHelp").textContent=!supported?"当前飞智只支持观察输入；握把输出未就绪。可浏览独立游戏目录。"
    :busy?"请先结束当前会话，再应用原创握把模板。":"清晰、丰富、对白抑制为三个双握把通用风格。真正赛车反馈请选择自定义来源中的公开 UDP 遥测；本机游戏目录只是索引。";
  $("copyGameMixes").disabled = !!busy || !supported || !state.presetTag;
  $("copyGameMixes").textContent = flydigi ? "保存 3 个原创握把模板" : "全部加入设备预设";
  $("importBetop").disabled = flydigi || !!busy || !supported || !state.presetTag;
  $("importBetop").hidden=flydigi;
}
