import test from "node:test";
import assert from "node:assert/strict";
import {
  SOURCE_MODES,
  adapterInputChange,
  adapterInputSwitchNotice,
  applyReplacementSourceMode,
  applySourceMode,
  flydigiReadOnlyOutput,
  hasAudioOutput,
  hasIndependentAccent,
  isSourceCriticalField,
  markManualSourceMode,
  preserveActiveSourceMode,
  restoreSourceModeUndo,
  sourceModeLabel,
  sourceModeMotorIssue,
  sourceModeOf,
  sourceModeStartBlocker,
  sourceModeSwitchNotice,
  sourceModeUndoSnapshot,
  validateSourceProfile
} from "../../src/BT-Haptics.Web/wwwroot/source-modes.js";
import { gameOnly, usesGameAudio } from "../../src/BT-Haptics.Web/wwwroot/session-view.js";
import { runMotorTest, toggleSession } from "../../src/BT-Haptics.Web/wwwroot/events.js";
import { gameMixes } from "../../src/BT-Haptics.Web/wwwroot/game-presets.js";
import { useGameMix } from "../../src/BT-Haptics.Web/wwwroot/game-library.js";
import { resetProfile } from "../../src/BT-Haptics.Web/wwwroot/profile.js";
import { state } from "../../src/BT-Haptics.Web/wwwroot/state.js";
import { setApiToken } from "../../src/BT-Haptics.Web/wwwroot/token.js";
import { s6 as s6Capabilities, f4 as f4Capabilities, r4 as r4Capabilities, g4 as g4Capabilities, deviceFor, apexDirect, apexMapped } from "./hardware-capabilities-fixtures.mjs";

const bridge = (policy, shoulders, triggerKind = "force") => ({
  version: 1, policy, eligible: true, reason: null, shoulders, triggerKind
});
const s6 = deviceFor(s6Capabilities());
const f4 = deviceFor(f4Capabilities());
const r4 = deviceFor(r4Capabilities());
const g4 = deviceFor(g4Capabilities());
const shared = { ...s6, linear: true };

const base = {
  audioResponse: "rhythm", grip: true, audioGrip: true, shoulder: false, trigger: true,
  adaptiveTriggers: false, gripGain: 52, shoulderGain: 42, triggerPress: true,
  shoulderPress: false, impactProtection: true, autoGain: false, adaptiveResistance: false
};

test("legacy profiles and unknown modes default to custom without changing fields", () => {
  assert.deepEqual(SOURCE_MODES, ["custom", "deep", "pure", "full"]);
  assert.equal(sourceModeOf({}), "custom");
  assert.equal(sourceModeOf({ sourceMode: "bogus" }), "custom");
  assert.equal(sourceModeOf({ sourceMode: "deep" }), "deep");
  assert.equal(sourceModeLabel("full"), "全感");
  assert.equal(sourceModeOf(base), "custom");
  assert.deepEqual(applySourceMode(base, "custom", s6).profile,
    { ...base, sourceMode: "custom" });
});

test("deep uses the existing audio pipeline and never enables closed channels", () => {
  const plan = applySourceMode({ ...base, audioResponse: "continuous", grip: false,
    audioGrip: false, shoulder: true, trigger: false }, "deep", s6);
  assert.equal(plan.ok, true);
  assert.equal(plan.profile.audioResponse, "rhythm");
  assert.equal(plan.profile.audioGrip, true);
  assert.equal(plan.profile.mixGrip, false);
  assert.equal(plan.profile.grip, false);
  assert.equal(plan.profile.shoulder, true);
  assert.equal(plan.profile.trigger, false);
  assert.equal(validateSourceProfile(plan.profile, s6), "");

  const silent = applySourceMode({ ...base, grip: false, audioGrip: false, shoulder: false,
    trigger: false, adaptiveTriggers: false }, "deep", s6);
  assert.equal(silent.ok, false);
  assert.match(silent.issue, /不会自动开启/);
  assert.equal(silent.profile, null);
  assert.equal(applySourceMode({ ...base, shoulder: true, trigger: true }, "deep",
    { ...s6, nativeRhythm: false }).ok, false);
  assert.equal(applySourceMode({ ...base, audioResponse: "forza" }, "deep", s6).profile.audioResponse,
    "rhythm");
  assert.equal(validateSourceProfile({ ...base, sourceMode: "deep", audioResponse: "continuous" },
    s6).includes("节奏脉冲或自适应"), true);
});

test("Flydigi APEX 5 deep is continuous two-grip audio, never native rhythm or full", () => {
  const apex = { brand: "flydigi", provider: "flydigi", input: true, verified: true,
    nativeRhythm: false, gripContinuous: true, shoulders: false, direct: false,
    channelCount: 2, access: "grip", candidate: false };
  const profile = { ...base, audioResponse: "rhythm", grip: true, audioGrip: true,
    shoulder: true, trigger: true, adaptiveTriggers: true, adapterInput: true };
  const plan = applySourceMode(profile, "deep", apex);
  assert.equal(plan.ok, true);
  assert.equal(plan.profile.sourceMode, "deep");
  assert.equal(plan.profile.audioResponse, "continuous");
  assert.equal(plan.profile.grip, true);
  assert.equal(plan.profile.audioGrip, true);
  assert.equal(plan.profile.mixGrip, false);
  assert.equal(plan.profile.shoulder, false);
  assert.equal(plan.profile.trigger, false);
  assert.equal(plan.profile.adaptiveTriggers, false);
  assert.equal(plan.profile.adapterInput, false);
  assert.equal(plan.profile.previousChannels, null);
  assert.equal(validateSourceProfile(plan.profile, apex), "");
  // A saved/valid simulated profile is not permission to start real output.
  for (const mode of ["deep", "custom"]) {
    assert.match(sourceModeStartBlocker({ ...plan.profile, sourceMode: mode },
      { ...apex, candidate: true, outputVerified: false, access: "readonly" }), /禁止应用马达输出/);
    assert.match(sourceModeStartBlocker({ ...plan.profile, sourceMode: mode },
      { ...apex, candidate: false, outputVerified: true }), /禁止应用马达输出/);
  }

  const closed = applySourceMode({ ...profile, grip: false, audioGrip: false }, "deep", apex);
  assert.equal(closed.ok, false);
  assert.equal(closed.profile, null);
  assert.match(closed.issue, /不会自动开启/);

  assert.match(validateSourceProfile({ ...plan.profile, audioResponse: "rhythm" }, apex), /连续双握把/);
  assert.match(validateSourceProfile({ ...plan.profile, shoulder: true }, apex), /不支持肩键/);
  assert.match(validateSourceProfile({ ...plan.profile, adapterInput: true }, apex), /外部适配器/);
  assert.match(validateSourceProfile({ ...base, sourceMode: "custom", grip: true, audioGrip: true,
    adapterInput: true }, apex), /外部适配器/);
  assert.match(validateSourceProfile({ ...base, sourceMode: "custom", grip: true, audioGrip: true },
    { ...apex, input: false, candidate: true }), /候选、待验证/);
  assert.equal(adapterInputChange({ ...base, sourceMode: "custom" }, true, false, apex).ok, false);
  const customAdapter = applySourceMode({ ...plan.profile, sourceMode: "custom", adapterInput: true },
    "custom", apex);
  assert.equal(customAdapter.profile.adapterInput, false);
  assert.equal(applySourceMode(profile, "full", apex).ok, false);
  assert.equal(applySourceMode({ ...profile, grip: true }, "pure", apex).ok, true);
  assert.equal(applySourceMode(profile, "pure", { ...apex, input: false }).ok, false);

  const live = preserveActiveSourceMode(
    { ...plan.profile, audioResponse: "continuous", grip: true, audioGrip: false, shoulder: false, trigger: false },
    plan.profile, apex);
  assert.equal(live.ok, true);
  assert.equal(live.profile.audioGrip, true);
  assert.equal(live.profile.mixGrip, false);
  assert.match(preserveActiveSourceMode({ ...plan.profile, grip: false }, plan.profile, apex).issue,
    /不会自动开启/);
  assert.match(preserveActiveSourceMode({ ...plan.profile, audioResponse: "rhythm" }, plan.profile, apex).issue,
    /连续双握把/);

  const replacement = applyReplacementSourceMode({ ...profile, sourceMode: "deep", adapterInput: true },
    { ...profile, sourceMode: "custom" }, apex);
  assert.equal(replacement.ok, true);
  assert.equal(replacement.profile.sourceMode, "deep");
  assert.equal(replacement.profile.adapterInput, false);
  assert.equal(replacement.clearedAdapter, true);
});

test("full is only available on verified S6/F4 split devices", () => {
  for (const device of [s6, f4]) {
    const plan = applySourceMode({ ...base, shoulder: false, trigger: true }, "full", device);
    assert.equal(plan.ok, true);
    assert.equal(plan.profile.grip, true);
    assert.equal(plan.profile.audioGrip, false);
    assert.equal(plan.profile.mixGrip, true);
    assert.equal(plan.profile.shoulder, false);
    assert.equal(plan.profile.trigger, true);
    assert.equal(validateSourceProfile(plan.profile, device), "");
  }
  for (const device of [r4, g4, shared]) {
    const plan = applySourceMode({ ...base, shoulder: false, trigger: true }, "full", device);
    assert.equal(plan.ok, false);
    assert.equal(plan.profile, null);
  }
  assert.match(applySourceMode({ ...base, trigger: true }, "full", r4).issue, /0x16/);
  assert.match(applySourceMode({ ...base, trigger: true }, "full", g4).issue, /G4/);
  assert.match(applySourceMode({ ...base, trigger: true }, "full", shared).issue, /shared linear/);
  const noAccent = applySourceMode({ ...base, shoulder: false, trigger: false }, "full", s6);
  assert.equal(noAccent.ok, false);
  assert.equal(noAccent.profile, null);
  assert.match(noAccent.issue, /不会自动开启/);
  assert.equal(applySourceMode({ ...base, trigger: true }, "full", { ...s6, input: false }).ok, false);
  assert.equal(applySourceMode({ ...base, trigger: true }, "full", { ...s6, nativeRhythm: false }).ok,
    false);
  for (const [name, device, expected] of [
    ["unknown policy", { ...s6, dsBridge: { ...s6.dsBridge, policy: null } }, /policy/],
    ["missing policy", { ...s6, dsBridge: { ...s6.dsBridge, policy: undefined } }, /policy/],
    ["missing bridge", { ...s6, dsBridge: null }, /policy/],
    ["missing version", { ...s6, dsBridge: { ...s6.dsBridge, version: 2 } }, /版本/],
    ["missing eligible", { ...s6, dsBridge: { ...s6.dsBridge, eligible: false } }, /唯一在线/],
    ["missing reason", { ...s6, dsBridge: { ...s6.dsBridge, reason: undefined } }, /唯一在线/],
    ["nonempty reason", { ...s6, dsBridge: { ...s6.dsBridge, reason: "busy" } }, /唯一在线/],
    ["shared triggers", { ...s6, sharedTriggers: true }, /共用扳机/],
    ["linear under S6", { ...s6, linear: true }, /shared linear/],
    ["shoulder conflict", { ...s6, shoulders: false }, /冲突/],
    ["bridge shoulder conflict", { ...s6, dsBridge: { ...s6.dsBridge, shoulders: false } }, /冲突/],
    ["bridge trigger kind conflict", { ...s6, dsBridge: { ...s6.dsBridge, triggerKind: "shared" } }, /冲突/],
    ["unknown policy text", { ...s6, dsBridge: { ...s6.dsBridge, policy: "X6" } }, /policy/],
    ["missing force", { ...s6, forceTriggers: false }, /forceTriggers/],
    ["missing direct", { ...s6, direct: false }, /独立直通/],
    ["missing native", { ...s6, nativeRhythm: false }, /原生音频/],
    ["missing input", { ...s6, input: false }, /XInput/]
  ]) {
    const plan = applySourceMode({ ...base, trigger: true }, "full", device);
    assert.equal(plan.ok, false, name);
    assert.match(plan.issue, expected, name);
  }
});

test("deep and full clear continuous-only fields without restoring previousChannels", () => {
  const old = {
    ...base, sourceMode: "custom", audioResponse: "continuous", grip: true, audioGrip: true,
    shoulder: false, trigger: false, dialogueStrength: 60, dialogue: true, bgm: true,
    gripBgm: true, shoulderBgm: true,
    previousChannels: { shoulder: true, grip: true, audioGrip: true, trigger: true, triggerPress: true },
    gripGain: 37, shoulderGain: 23, gripThreshold: 7, shoulderThreshold: 11, triggerThreshold: 41
  };
  const deep = applySourceMode(old, "deep", s6);
  assert.equal(deep.ok, true);
  assert.equal(deep.profile.audioResponse, "rhythm");
  assert.equal(deep.profile.dialogueStrength, 0);
  assert.equal(deep.profile.dialogue, false);
  assert.equal(deep.profile.bgm, false);
  assert.equal(deep.profile.gripBgm, false);
  assert.equal(deep.profile.shoulderBgm, false);
  assert.equal(deep.profile.previousChannels, null);
  assert.equal(deep.profile.shoulder, false);
  assert.equal(deep.profile.trigger, false);
  assert.equal(deep.profile.gripGain, 37);
  assert.equal(deep.profile.shoulderGain, 23);
  assert.equal(deep.profile.triggerThreshold, 41);
  assert.match(deep.changes.join("\n"), /对白\/背景抑制/);
  assert.match(deep.changes.join("\n"), /旧通道开关不会自动启用/);

  const full = applySourceMode({ ...old, trigger: true }, "full", s6);
  assert.equal(full.ok, true);
  assert.equal(full.profile.audioResponse, "rhythm");
  assert.equal(full.profile.dialogueStrength, 0);
  assert.equal(full.profile.bgm, false);
  assert.equal(full.profile.previousChannels, null);
  assert.equal(full.profile.grip, true);
  assert.equal(full.profile.audioGrip, false);
  assert.equal(full.profile.trigger, true);
  assert.equal(full.profile.gripGain, 37);
  assert.equal(full.profile.shoulderThreshold, 11);
  assert.match(full.changes.join("\n"), /握把输出：切到游戏直通/);
});

test("pure keeps the legacy profile intact and requires physical XInput input", () => {
  const before = { ...base, sourceMode: "custom", shoulder: true, adaptiveResistance: true };
  const plan = applySourceMode(before, "pure", s6);
  assert.equal(plan.ok, true);
  assert.deepEqual(plan.profile, { ...before, sourceMode: "pure" });
  assert.match(sourceModeStartBlocker(plan.profile, s6), /不会启动音频或输出工作线程/);
  const rejected = applySourceMode(before, "pure", { ...s6, input: false });
  assert.equal(rejected.ok, false);
  assert.equal(rejected.profile, null);
  assert.match(rejected.issue, /物理 XInput/);
});

test("manual source edits become custom while gains and protections stay compatible", () => {
  for (const field of ["audioResponse", "grip", "audioGrip", "mixGrip", "shoulder", "trigger",
    "adaptiveTriggers"]) {
    assert.equal(isSourceCriticalField(field), true, field);
  }
  for (const field of ["gripGain", "shoulderGain", "triggerPress", "shoulderPress",
    "adaptiveResistance", "impactProtection", "autoGain", "voiceFilter"]) {
    assert.equal(isSourceCriticalField(field), false, field);
  }
  assert.equal(isSourceCriticalField("adapterInput"), true);
  assert.deepEqual(markManualSourceMode({ ...base, sourceMode: "full" }),
    { ...base, sourceMode: "custom" });
  const custom = { ...base, sourceMode: "custom" };
  assert.equal(markManualSourceMode(custom), custom);
});

test("explicit source modes close the external adapter and only custom keeps it", () => {
  const adapter = { ...base, sourceMode: "custom", adapterInput: true, shoulder: true };
  for (const [mode, device, response] of [["deep", s6, "rhythm"], ["full", s6, "rhythm"],
    ["pure", s6, "rhythm"]]) {
    const before = { ...adapter, audioResponse: response };
    const plan = applySourceMode(before, mode, device);
    assert.equal(plan.ok, true, mode);
    assert.equal(plan.profile.sourceMode, mode, mode);
    assert.equal(plan.profile.adapterInput, false, mode);
    assert.match(plan.changes.join("\n"), /外部适配器输入：开启 → 关闭/, mode);
  }
  const custom = applySourceMode(adapter, "custom", s6);
  assert.equal(custom.profile.adapterInput, true);
  assert.equal(validateSourceProfile({ ...adapter, sourceMode: "deep" }, s6).includes("外部适配器"), true);
  assert.equal(validateSourceProfile({ ...adapter, sourceMode: "full" }, s6).includes("外部适配器"), true);
  assert.equal(validateSourceProfile({ ...adapter, sourceMode: "pure" }, s6).includes("外部适配器"), true);
  assert.equal(validateSourceProfile(adapter, s6), "");
  assert.match(adapterInputSwitchNotice(true), /自定义来源/);

  const deep = { ...base, sourceMode: "deep", grip: true, audioGrip: true, mixGrip: false };
  const enabled = preserveActiveSourceMode({ ...base, adapterInput: true }, deep, s6);
  assert.equal(enabled.ok, false);
  assert.match(enabled.issue, /外部适配器输入/);
  const legacy = preserveActiveSourceMode({ ...base }, deep, s6);
  assert.equal(legacy.ok, true);
  assert.equal(legacy.profile.adapterInput, false);
  const legacyCustom = preserveActiveSourceMode({ ...base, adapterInput: true },
    { ...base, sourceMode: "custom" }, s6);
  assert.equal(legacyCustom.ok, true);
  assert.equal(legacyCustom.profile.adapterInput, true);
  const invalidRunning = preserveActiveSourceMode({ ...base },
    { ...deep, adapterInput: true }, s6);
  assert.equal(invalidRunning.ok, false);
  assert.match(invalidRunning.issue, /不应启用外部适配器/);

  const stopped = adapterInputChange(deep, true, false);
  assert.equal(stopped.ok, true);
  assert.equal(stopped.changedMode, true);
  assert.equal(stopped.profile.sourceMode, "custom");
  assert.equal(stopped.profile.adapterInput, true);
  const running = adapterInputChange(deep, true, true);
  assert.equal(running.ok, false);
  assert.match(running.issue, /运行中不能切换/);
  assert.equal(adapterInputChange(deep, false, true).changedMode, false);
  const customRunning = adapterInputChange({ ...base, sourceMode: "custom" }, true, true);
  assert.equal(customRunning.ok, false);
  assert.match(customRunning.issue,/运行中不能切换/);
});

test("preset replacement reports when it must close adapter input", () => {
  const deep = { ...base, sourceMode: "deep", grip: true, audioGrip: true, mixGrip: false };
  const legacy = { ...base, adapterInput: true, audioResponse: "rhythm" };
  const plan = applyReplacementSourceMode(legacy, deep, s6);
  assert.equal(plan.ok, true);
  assert.equal(plan.changedMode, false);
  assert.equal(plan.clearedAdapter, true);
  assert.equal(plan.profile.adapterInput, false);
  const custom = applyReplacementSourceMode(legacy, { ...base, sourceMode: "custom" }, s6);
  assert.equal(custom.clearedAdapter, false);
  assert.equal(custom.profile.adapterInput, true);
  const alreadyOff = applyReplacementSourceMode({ ...legacy, adapterInput: false }, deep, s6);
  assert.equal(alreadyOff.clearedAdapter, false);
});

test("source mode undo restores an isolated pre-application profile and dirty state", () => {
  const before = { ...base, channels: [{ gain: 31, threshold: 5 }, null, null, null, null, null] };
  const snapshot = sourceModeUndoSnapshot(before, false, "dev-a");
  const plan = applySourceMode(before, "deep", s6);
  plan.profile.gripGain = 99;
  const restored = restoreSourceModeUndo(snapshot, "dev-a");
  assert.deepEqual(restored.profile, before);
  assert.equal(restored.dirty, false);
  assert.equal(restoreSourceModeUndo(snapshot, "dev-b"), null);
  restored.profile.channels[0].gain = 77;
  assert.equal(snapshot.profile.channels[0].gain, 31);
  assert.equal(sourceModeUndoSnapshot(before, true, "dev-a").dirty, true);
});

test("motor guard rejects both unsaved and previously saved pure mode", () => {
  assert.match(sourceModeMotorIssue({ sourceMode: "pure" }, "custom"), /纯净模式不发送测试震动/);
  assert.match(sourceModeMotorIssue({ sourceMode: "custom" }, "pure"), /纯净模式不发送测试震动/);
  assert.equal(sourceModeMotorIssue({ sourceMode: "custom" }, "custom"), "");
});

test("live presets inherit the active mode or refuse an explicit mode change", () => {
  const deep = { ...base, sourceMode: "deep", grip: true, audioGrip: true, mixGrip: false };
  const inherited = preserveActiveSourceMode({ ...base, shoulder: true, trigger: false }, deep, s6);
  assert.equal(inherited.ok, true);
  assert.equal(inherited.profile.sourceMode, "deep");
  assert.equal(inherited.profile.audioGrip, true);
  assert.equal(inherited.profile.shoulder, true);
  assert.equal(inherited.profile.trigger, false);
  assert.equal(preserveActiveSourceMode({ ...base, sourceMode: "pure" }, deep, s6).ok, false);
  assert.match(preserveActiveSourceMode({ ...base, audioResponse: "continuous" }, deep, s6).issue,
    /请先停止会话/);
  const full = { ...base, sourceMode: "full", grip: true, audioGrip: false, mixGrip: true,
    shoulder: false, trigger: true };
  const fullPlan = preserveActiveSourceMode({ ...base, shoulder: false, trigger: true }, full, s6);
  assert.equal(fullPlan.ok, true);
  assert.equal(fullPlan.profile.sourceMode, "full");
  assert.equal(fullPlan.profile.grip, true);
  assert.equal(fullPlan.profile.audioGrip, false);
  assert.equal(preserveActiveSourceMode({ ...base, shoulder: false, trigger: false }, full, s6).ok,
    false);
  assert.match(preserveActiveSourceMode({ ...base }, { ...base, sourceMode: "pure" }, s6).issue,
    /没有运行中的音频会话/);
  const custom = preserveActiveSourceMode({ ...base }, { ...base, sourceMode: "custom" }, s6);
  assert.equal(custom.profile.sourceMode, "custom");
});

test("preset replacements inherit the current mode and never leave pure silently", () => {
  const pure = { ...base, sourceMode: "pure" };
  const legacy = { ...base, trigger: true, audioResponse: "rhythm" };
  const refused = applyReplacementSourceMode(legacy, pure, s6);
  assert.equal(refused.ok, false);
  assert.equal(refused.profile, null);
  assert.match(refused.issue, /纯净模式/);

  const deep = { ...base, sourceMode: "deep", grip: true, audioGrip: true, mixGrip: false };
  const inherited = applyReplacementSourceMode(legacy, deep, s6);
  assert.equal(inherited.ok, true);
  assert.equal(inherited.profile.sourceMode, "deep");
  assert.equal(inherited.changedMode, false);

  const explicit = applyReplacementSourceMode({ ...legacy, sourceMode: "deep" }, pure, s6);
  assert.equal(explicit.ok, true);
  assert.equal(explicit.changedMode, true);
  assert.equal(explicit.profile.sourceMode, "deep");
  assert.match(sourceModeSwitchNotice("pure", "deep"), /不会自动恢复/);
  const toPure = applyReplacementSourceMode({ ...legacy, sourceMode: "pure" }, deep, s6);
  assert.equal(toPure.ok, true);
  assert.equal(toPure.changedMode, true);
  assert.match(sourceModeSwitchNotice("deep", "pure"), /不会启动音频或输出工作线程/);

  const full = { ...base, sourceMode: "full", grip: true, audioGrip: false, mixGrip: true,
    shoulder: false, trigger: true };
  const fullPlan = applyReplacementSourceMode(legacy, full, s6);
  assert.equal(fullPlan.ok, true);
  assert.equal(fullPlan.profile.sourceMode, "full");
  assert.equal(fullPlan.profile.grip, true);
  assert.equal(fullPlan.profile.audioGrip, false);
  assert.equal(fullPlan.profile.mixGrip, true);
  assert.equal(fullPlan.changedMode, false);
});

test("output helpers count only enabled positions supported by the device", () => {
  assert.equal(hasAudioOutput({ ...base, shoulder: false, trigger: false, audioGrip: false }, s6),
    false);
  assert.equal(hasAudioOutput({ ...base, shoulder: true, trigger: false, audioGrip: false }, f4),
    false);
  assert.equal(hasIndependentAccent({ ...base, shoulder: true, trigger: false }, s6), true);
  assert.equal(hasIndependentAccent({ ...base, shoulder: false, trigger: true }, s6), true);
  assert.equal(hasIndependentAccent({ ...base, shoulder: true, trigger: false }, f4), false);
  assert.equal(validateSourceProfile({ ...base, sourceMode: "full", grip: true, audioGrip: false,
    shoulder: true, trigger: false }, r4).includes("R4"), true);
  assert.match(validateSourceProfile({ ...base, sourceMode: "full", grip: true, audioGrip: false,
    shoulder: true, trigger: false }, f4), /不会自动开启/);
});

test("pure mode stays in the game-only UI state and never becomes an audio source", () => {
  const saved = { mode: state.mode, profile: state.profile };
  try {
    state.mode = "audio";
    state.profile = { ...base, sourceMode: "pure" };
    assert.equal(gameOnly(), true);
    assert.equal(usesGameAudio(), false);
  } finally {
    Object.assign(state, saved);
  }
});

test("pure mode never sends a start request from the page", async () => {
  const saved = { mode: state.mode, profile: state.profile };
  const originalFetch = globalThis.fetch;
  const originalDocument = globalThis.document;
  const originalSetTimeout = globalThis.setTimeout;
  const toast = { textContent: "", classList: { toggle() {}, add() {}, remove() {} } };
  let calls = 0;
  globalThis.document = { getElementById: id => id === "toast" ? toast : {} };
  globalThis.fetch = async () => { calls++; throw new Error("pure mode must not fetch"); };
  globalThis.setTimeout = () => 0;
  try {
    state.mode = "audio";
    state.profile = { ...base, sourceMode: "pure" };
    await toggleSession();
    assert.equal(calls, 0);
    assert.match(toast.textContent, /不会发送启动请求/);
  } finally {
    globalThis.fetch = originalFetch;
    globalThis.document = originalDocument;
    globalThis.setTimeout = originalSetTimeout;
    Object.assign(state, saved);
  }
});

function uiStub() {
  const values = {};
  return new Proxy(function () {}, {
    get(target, property) {
      if (property in values) return values[property];
      if (property === "classList" || property === "dataset" || property === "style")
        return uiStub();
      if (property === "children" || property === "options" || property === "selectedOptions")
        return [];
      if (property === "querySelectorAll") return () => [];
      if (property === "querySelector" || property === "closest") return () => uiStub();
      if (property === "contains") return () => false;
      if (property === "getContext") return () => uiStub();
      if (property === "firstChild" || property === "firstElementChild"
          || property === "lastElementChild" || property === "parentElement") return uiStub();
      if (property === "hidden" || property === "disabled" || property === "checked"
          || property === "inert") return false;
      if (property === "textContent" || property === "value" || property === "title"
          || property === "className" || property === "id") return "";
      if (property === Symbol.toPrimitive) return () => "";
      if (property === "length") return 0;
      return () => {};
    },
    set(target, property, value) {
      values[property] = value;
      return true;
    },
    apply() { return uiStub(); }
  });
}

test("an active session can still be stopped after switching to a pure device", async () => {
  const saved = {
    mode: state.mode, profile: state.profile, session: state.session, busy: state.busy,
    activeDevice: state.activeDevice, serviceDisconnected: state.serviceDisconnected,
    motorTesting: state.motorTesting, resetting: state.resetting, loading: state.loading,
    saving: state.saving, devices: state.devices
  };
  const originalFetch = globalThis.fetch;
  const originalDocument = globalThis.document;
  const originalCustomEvent = globalThis.CustomEvent;
  const originalSetTimeout = globalThis.setTimeout;
  const requests = [];
  const response = data => ({
    ok: true, status: 200,
    headers: { get: name => name.toLowerCase() === "content-type" ? "application/json" : "" },
    json: async () => data
  });
  globalThis.document = {
    hidden: false,
    documentElement: uiStub(),
    getElementById: id => id === "triggerSides" ? { children: [uiStub(), uiStub()] } : uiStub(),
    querySelectorAll: () => [],
    querySelector: () => uiStub(),
    createElement: () => uiStub(),
    dispatchEvent() {}
  };
  globalThis.CustomEvent = class CustomEvent { constructor(type, init) { this.type = type; this.detail = init?.detail; } };
  globalThis.setTimeout = () => 0;
  setApiToken("test-token");
  globalThis.fetch = async (path, options) => {
    requests.push({ path, method: options?.method || "GET" });
    if (path === "/api/session/stop") return response({});
    if (path === "/api/status") return response({
      session: { state: "stopped", sessionId: null, workerActive: false, engine: "" },
      activeDevice: null, inputRates: [], drivers: null, keepAwake: { message: "", responding: false },
      version: "test", build: "test", port: 1, profileDirectory: "", logDirectory: "",
      configurationWarning: ""
    });
    throw new Error(`unexpected request ${path}`);
  };
  try {
    state.mode = "audio";
    state.profile = { ...base, sourceMode: "pure" };
    state.session = {
      state: "running", sessionId: "550e8400-e29b-41d4-a716-446655440000",
      workerActive: true, engine: "Rust · 原生节奏"
    };
    state.busy = state.activeDevice = state.serviceDisconnected = state.motorTesting =
      state.resetting = state.loading = state.saving = false;
    state.devices = [];
    await toggleSession();
    assert.deepEqual(requests[0], { path: "/api/session/stop", method: "POST" });
    assert.equal(requests.some(item => item.path === "/api/session/start"), false);
  } finally {
    globalThis.fetch = originalFetch;
    globalThis.document = originalDocument;
    globalThis.CustomEvent = originalCustomEvent;
    globalThis.setTimeout = originalSetTimeout;
    setApiToken("");
    Object.assign(state, saved);
  }
});

test("a game mix cannot silently leave pure mode", () => {
  const saved = {
    mode: state.mode, profile: state.profile, session: state.session, busy: state.busy,
    activeDevice: state.activeDevice, serviceDisconnected: state.serviceDisconnected,
    motorTesting: state.motorTesting, resetting: state.resetting, loading: state.loading,
    saving: state.saving, presetsBusy: state.presetsBusy, dirty: state.dirty,
    devices: state.devices, selectedId: state.selectedId
  };
  const originalDocument = globalThis.document;
  const originalConfirm = globalThis.confirm;
  const toast = { textContent: "", classList: { toggle() {}, add() {}, remove() {} } };
  let confirms = 0;
  globalThis.document = { getElementById: id => id === "toast" ? toast : uiStub() };
  globalThis.confirm = () => { confirms++; return true; };
  try {
    state.mode = "audio";
    state.profile = { ...base, sourceMode: "pure" };
    state.devices = [{ id: "pad", pid: "5173", name: "Pad", nativeRhythm: true }];
    state.selectedId = "pad";
    state.session = state.activeDevice = null;
    state.busy = state.serviceDisconnected = state.motorTesting = state.resetting =
      state.loading = state.saving = state.presetsBusy = false;
    state.dirty = new Set();
    useGameMix(gameMixes[0]);
    assert.equal(state.profile.sourceMode, "pure");
    assert.equal(state.dirty.size, 0);
    assert.equal(confirms, 0);
    assert.match(toast.textContent, /当前是纯净模式/);
  } finally {
    globalThis.document = originalDocument;
    globalThis.confirm = originalConfirm;
    Object.assign(state, saved);
  }
});

test("a motor test fails closed when the target's saved source mode is unknown", async () => {
  const saved = {
    mode: state.mode, profile: state.profile, session: state.session, busy: state.busy,
    activeDevice: state.activeDevice, serviceDisconnected: state.serviceDisconnected,
    motorTesting: state.motorTesting, resetting: state.resetting, loading: state.loading,
    saving: state.saving, dirty: state.dirty, devices: state.devices, selectedId: state.selectedId,
    savedSourceModes: state.savedSourceModes
  };
  const device = { id: "pad", pid: "5173", name: "Pad", nativeRhythm: true, input: true };
  try {
    state.mode = "audio";
    state.profile = { ...base, sourceMode: "custom" };
    state.devices = [device];
    state.selectedId = device.id;
    state.savedSourceModes = {};
    state.session = state.activeDevice = null;
    state.busy = state.serviceDisconnected = state.motorTesting = state.resetting =
      state.loading = state.saving = false;
    await assert.rejects(() => runMotorTest(device, 2), /来源模式尚未确认/);
    assert.equal(state.motorTesting, false);
  } finally {
    Object.assign(state, saved);
  }
});

test("restoring defaults asks before leaving pure mode", async () => {
  const saved = {
    mode: state.mode, profile: state.profile, session: state.session, busy: state.busy,
    activeDevice: state.activeDevice, serviceDisconnected: state.serviceDisconnected,
    motorTesting: state.motorTesting, resetting: state.resetting, loading: state.loading,
    saving: state.saving, dirty: state.dirty, devices: state.devices, selectedId: state.selectedId,
    profileTags: state.profileTags, savedSourceModes: state.savedSourceModes,
    sourceModeUndo: state.sourceModeUndo, keepSourceModeUndo: state.keepSourceModeUndo,
    editRevision: state.editRevision, loadRevision: state.loadRevision, audioProcessId: state.audioProcessId
  };
  const originalDocument = globalThis.document;
  const originalConfirm = globalThis.confirm;
  const originalFetch = globalThis.fetch;
  const originalSetTimeout = globalThis.setTimeout;
  const confirms = [];
  const toast = { textContent: "", classList: { toggle() {}, add() {}, remove() {} } };
  globalThis.document = {
    hidden: false, documentElement: uiStub(),
    getElementById: id => id === "toast" ? toast
      : id === "triggerSides" ? { children: [uiStub(), uiStub()] } : uiStub(),
    querySelector: () => uiStub(), querySelectorAll: () => [], createElement: () => uiStub(),
    dispatchEvent() {}
  };
  globalThis.confirm = message => { confirms.push(message); return false; };
  globalThis.setTimeout = () => 0;
  setApiToken("test-token");
  globalThis.fetch = async () => ({
    ok: true, status: 200,
    headers: { get: name => name.toLowerCase() === "content-type" ? "application/json" : "" },
    json: async () => ({ profile: { audioResponse: "continuous", grip: true, audioGrip: true } })
  });
  try {
    state.mode = "audio";
    state.profile = { ...base, sourceMode: "pure" };
    state.profileTags = { audio: '"audio"' };
    state.savedSourceModes = { pad: "pure" };
    state.devices = [{ id: "pad", pid: "5173", name: "Pad", nativeRhythm: true, input: true }];
    state.selectedId = "pad";
    state.session = state.activeDevice = null;
    state.busy = state.serviceDisconnected = state.motorTesting = state.resetting =
      state.loading = state.saving = false;
    state.dirty = new Set();
    state.sourceModeUndo = null;
    state.keepSourceModeUndo = false;
    state.editRevision = 0;
    state.loadRevision = 0;
    await resetProfile();
    assert.equal(state.profile.sourceMode, "pure");
    assert.equal(state.dirty.size, 0);
    assert.equal(state.resetting, false);
    assert.equal(confirms.length, 1);
    assert.match(confirms[0], /来源模式将从「纯净」切换为「自定义来源」/);
  } finally {
    globalThis.document = originalDocument;
    globalThis.confirm = originalConfirm;
    globalThis.fetch = originalFetch;
    globalThis.setTimeout = originalSetTimeout;
    setApiToken("");
    Object.assign(state, saved);
  }
});

test("receiver input activity explains the transport gate, never arms motors", () => {
  const profile = { sourceMode: "custom" };
  for (const input of [false, true]) {
    const wireless = deviceFor(apexMapped({ input }));
    const usb = deviceFor(apexMapped({ receiver: false, input }));
    assert.equal(flydigiReadOnlyOutput(wireless).label, "无线仅支持输入观察");
    assert.match(sourceModeStartBlocker(profile, wireless), /无线接收器.*尚未验证无线触觉输出/);
    assert.equal(flydigiReadOnlyOutput(usb).label, "有线输出未就绪");
    assert.match(sourceModeStartBlocker(profile, usb), /直接 HID 候选/);
    assert.match(sourceModeStartBlocker({sourceMode:"pure"}, wireless), /物理 XInput 直通/);
    assert.equal(flydigiReadOnlyOutput({...wireless, hardwareCapabilities:null}).label, "设备输出未确认");
  }
  assert.equal(flydigiReadOnlyOutput(apexDirect()), null);
  assert.equal(flydigiReadOnlyOutput(s6), null);
});

test("Flydigi direct grip candidate is custom/deep grip-only while legacy, pure and full stay blocked", () => {
  const direct = apexDirect();
  const profile = {
    sourceMode: "custom", audioResponse: "continuous", grip: true, audioGrip: true,
    shoulder: false, trigger: false, adaptiveTriggers: false, adapterInput: false
  };
  assert.equal(sourceModeStartBlocker(profile, direct), "");
  assert.equal(sourceModeStartBlocker({ ...profile, sourceMode: "deep" }, direct), "");
  assert.equal(applySourceMode(profile, "deep", direct).ok, true);
  assert.match(sourceModeStartBlocker(profile, { ...direct, directGrip: undefined }), /直接 HID 候选/);
  assert.match(sourceModeStartBlocker({ ...profile, sourceMode: "pure" }, direct), /纯净模式/);
  assert.match(sourceModeStartBlocker({ ...profile, sourceMode: "full" }, direct), /仅支持自定义\/深感|全感/);
  assert.match(sourceModeStartBlocker(profile, { ...direct, directGripCandidate: false }), /直接 HID 候选/);
  assert.match(sourceModeStartBlocker({ ...profile, shoulder: true }, direct), /双握把|肩键/);
  assert.match(sourceModeStartBlocker({ ...profile, adapterInput: true }, direct), /适配器/);
});
