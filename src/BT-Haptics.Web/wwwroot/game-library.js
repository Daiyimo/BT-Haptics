// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { toast } from "./api.js";
import { bindFlydigiCatalog } from "./flydigi-catalog.js";
import { buildGameProfile, flydigiTemplates, gameChoices, gameBusy, gameLevels, gameMixes, readBetopLevels, updateGameAvailability } from "./game-presets.js";
import { presetNameError, savePresetList } from "./presets.js";
import { applyLiveMix, applyProfileToForm, setMode } from "./profile.js";
import { navigateTo } from "./routing.js";
import { flydigiSetupCopy, renderSession } from "./session-view.js";
import { adapterInputSwitchNotice, applyReplacementSourceMode, sourceModeOf, sourceModeSwitchNotice } from "./source-modes.js";
import { $, activeSession, state } from "./state.js";
import { confirmDiscardUnsaved, editableDevice, markDirty, selectedDevice } from "./ui.js";
import { capabilityControls } from "./hardware-capabilities.js";

export function useGameMix(game) {
  const controls = capabilityControls(selectedDevice());
  const supported = controls.trusted && (controls.grips || controls.shoulders || controls.triggers);
  if (!game || gameBusy() || !(state.demo || supported || sourceModeOf(state.profile) === "pure")) return;
  if (!confirmDiscardUnsaved("套用游戏方案会替换未保存的音频参数。继续吗？", "audio")) return;
  const settings = buildGameProfile(game, gameLevels(game), state.profile, editableDevice());
  if (state.profile.blendEnabled) {
    settings.blendEnabled = true;
    settings.adaptiveShare = state.profile.adaptiveShare;
  }
  if (activeSession()) {
    if (game.id && !flydigiTemplates.some(t=>t.id===game.id)) { $("quickMix").value=state.profile.gamePreset||""; return toast("请先停止触觉会话，再选择其他游戏及其音频进程。",true); }
    // Applying a game tuning must not take the grips away from the game.
    const current = state.profile;
    if (capabilityControls(selectedDevice()).force && current.grip && !current.audioGrip &&
        (current.mixGrip || current.shoulder || (current.audioResponse === "adaptive" ? current.adaptiveTriggers : current.trigger))) {
      Object.assign(settings, { grip:true, audioGrip:false, mixGrip:true });
    }
    return applyLiveMix(settings, game.name);
  }
  const plan = applyReplacementSourceMode(settings, state.profile, editableDevice());
  if (!plan.ok) return toast(plan.issue, true);
  if (plan.changedMode && !confirm(sourceModeSwitchNotice(sourceModeOf(state.profile), sourceModeOf(plan.profile))))
    return;
  if (!plan.changedMode && plan.clearedAdapter && !confirm(adapterInputSwitchNotice(true)))
    return;
  if (state.mode !== "audio") setMode("audio");
  const concrete = !!game.id && !flydigiTemplates.some(t=>t.id===game.id);
  const device = editableDevice();
  const flydigi = device?.brand === "flydigi";
  const processBefore = !flydigi && state.profile.audioSourceExplicit !== true && ["adaptive","rhythm"].includes(state.profile.audioResponse) && !state.profile.adapterInput && !["rear","apex-ring"].includes(state.profile.flydigiInputSource);
  const processAfter = !flydigi && plan.profile.audioSourceExplicit !== true && ["adaptive","rhythm"].includes(plan.profile.audioResponse) && !plan.profile.adapterInput && !["rear","apex-ring"].includes(plan.profile.flydigiInputSource);
  const sameFlydigiSource = flydigi && state.profile.flydigiInputSource === plan.profile.flydigiInputSource;
  state.profile = plan.profile;
  if (flydigi ? (concrete || !sameFlydigiSource) : (!processBefore || !processAfter)) state.audioProcessId = "";
  state.suggestGame = !state.demo && concrete && (flydigi || processAfter);
  applyProfileToForm();
  markDirty();
  renderSession(state.session);
  navigateTo(state.demo ? "tuning" : "workspace");
  const continuousFlydigi = device?.brand === "flydigi" && device?.gripContinuous === true;
  const explicitSystem = !flydigi && plan.profile.audioSourceExplicit === true && plan.profile.audioResponse !== "forza" && plan.profile.adapterInput !== true && !["rear","apex-ring"].includes(plan.profile.flydigiInputSource);
  toast(state.demo ? "已载入离线演示。" : "已套用「" + game.name + "」" +
    (sourceModeOf(state.profile)==="pure" ? "，纯净模式由游戏控制震动，无需启动。"
      : continuousFlydigi ? "（原创通用双握把模板）。"+flydigiSetupCopy(state.profile.flydigiInputSource).start
      : explicitSystem ? "，保留已选择的全电脑声音（播放设备不变）；不会改为进程。"
      : "，请选择游戏或音频播放器进程；无匹配时不会自动回退到系统声音。"));
}

async function importBetopFile(file) {
  const controls = capabilityControls(selectedDevice());
  if (!file || gameBusy() || selectedDevice()?.brand==="flydigi" || !controls.trusted || !state.presetTag) return;
  const revision = state.loadRevision;
  try {
    if (file.size > 524288) throw new Error("北通 .cfg 文件不能超过 512 KiB。");
    const levels = readBetopLevels(await file.text());
    if (revision !== state.loadRevision || gameBusy()) return;
    const name = ("6D · " + file.name.replace(/\.cfg$/i, "")).slice(0,40).trim();
    const error = presetNameError(name);
    if (error) throw new Error(error);
    const neutral = {id:null, shoulder:45, grip:50, kick:[16,16], frequency:20, curve:"linear"};
    const settings = buildGameProfile(neutral, levels, state.profile, editableDevice());
    if (!settings.grip && !settings.shoulder && !settings.adaptiveTriggers)
      throw new Error("这份配置已关闭全部震动通道。");
    await savePresetList([...state.presets, {name, settings}]);
  } catch (error) { toast(error.message, true); }
}

export function bindGameLibrary() {
  bindFlydigiCatalog({presetNameError,savePresetList});
  const quick = $("quickMix");
  quick.dataset.family="betop";
  quick.replaceChildren(new Option("选择游戏方案",""));
  for(const game of gameMixes)quick.add(new Option(game.name,game.id));
  for (const game of gameMixes) {
    const mix = buildGameProfile(game, gameLevels(game), {}, editableDevice());
    const card = document.createElement("article");
    card.className = "game-card";
    const add = (tag, text) => {
      const element = document.createElement(tag);
      element.textContent = text;
      card.append(element);
      return element;
    };
    add("h3", game.name);
    add("p", game.note).dataset.gameNote=game.id;
    const values = add("p", "");
    values.className = "game-mix"; values.dataset.gameMixSummary="";
    for (const label of ["肩键 " + mix.shoulderGain + "%", "握把 " + mix.gripGain + "%",
      mix.adaptiveTriggers && mix.triggers ? "LT " + mix.triggers.left.strength + " / RT " + mix.triggers.right.strength : "扳机关闭"]) {
      const value = document.createElement("span");
      value.textContent = label;
      values.append(value);
    }
    if (mix.adaptiveResistance && mix.triggers) {
      const value = document.createElement("span");
      value.textContent = "阻力 " + mix.triggers.left.base + " / " + mix.triggers.right.base;
      values.append(value);
    }
    const footer = add("footer", "");
    const source = document.createElement("small");
    source.dataset.gameSource=""; source.textContent = game.response === "rhythm" ? "节奏脉冲 · 建议起点" : game.source === "BT-Haptics" ? "自适应 · 建议起点" : game.levels ? "自适应 · Fusion-XHaptics" : "自适应 · 统一基线";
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
  $("applyQuickMix").addEventListener("click", () => useGameMix(gameChoices(selectedDevice()?.brand==="flydigi").find(g => g.id === quick.value)));
  $("copyGameMixes").addEventListener("click", async () => {
    if (gameBusy() || !capabilityControls(selectedDevice()).trusted || !state.presetTag) return;
    const device=editableDevice();
    const flydigi=device?.brand==="flydigi"&&device?.gripContinuous===true;
    const additions = (flydigi?flydigiTemplates:gameMixes).map(game => ({
      name:flydigi?game.name:"鲲鹏 · " + game.name,
      settings:buildGameProfile(game, flydigi?[]:gameLevels(game), state.profile, device)
    })).filter(item => !presetNameError(item.name));
    if (!additions.length) return toast("所有方案均已加入设备预设。");
    await savePresetList([...state.presets, ...additions]);
  });
  updateGameAvailability();
  $("importBetop").addEventListener("click", () => $("betopFile").click());
  $("betopFile").addEventListener("change", event => {
    const file = event.target.files[0];
    event.target.value = "";
    importBetopFile(file);
  });
}
