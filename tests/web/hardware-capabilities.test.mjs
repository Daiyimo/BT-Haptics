// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { hardwareCapabilities, mappedInput, audioRoute } from "../../src/BT-Haptics.Web/wwwroot/hardware-capabilities.js";
import { s6, g4, r4, apex, apexMapped, mappedDescriptor, audio, deviceFor, apexDirect } from "./hardware-capabilities-fixtures.mjs";

function unknown() {
  const d = apex();
  d.model = { brand: "unknown", code: null, name: null, vendorId: "20DD", productId: "5191", identity: "unknown", policy: null };
  d.evidence = {
    physicalDevice: "unknown", receiver: "unknown", controllerConnection: "unknown", transport: "unknown",
    inputObserved: false, physicalBinding: "unverified", directControl: false, sessionAttached: false, hardwareVerified: false
  };
  for (const position of d.physical.positions) position.presence = "unknown";
  d.audio = { ...audio(() => "unavailable", () => false, () => "unknown"), maxChannels: 0, relation: "unknown" };
  d.triggers = {
    vibration: "unknown", mechanicalResistance: "unknown", sharedTriggers: false,
    gamePulseCandidate: false, gamePulseEnabled: false, gamePulseDefaultEnabled: false
  };
  d.dsp = { nominalShape: "unknown", enabledOutput: "none" };
  d.output = { applicationEligible: false, hardwareVerified: false, reason: "unsupported_product" };
  d.native = { input: false, rawM: false, gyro: false, dualSense: false, driver: false };
  return d;
}

function nonDirect(input = true) {
  const d = s6();
  d.evidence = {
    ...d.evidence, receiver: "unknown", transport: "unknown",
    inputObserved: input, directControl: false,
    controllerConnection: input ? "confirmed" : "unknown"
  };
  if (input) {
    d.audio = {
      ...audio(kind => kind === "grip" ? "available" : "unavailable",
        kind => kind === "grip", kind => kind === "trigger" ? "force" : "vibration"),
      maxChannels: 2, relation: "independent"
    };
    d.dsp = { nominalShape: "six", enabledOutput: "gripOnly" };
    d.output = { applicationEligible: true, hardwareVerified: false, reason: null };
  } else {
    d.audio = {
      ...audio(() => "unavailable", () => false,
        kind => kind === "trigger" ? "force" : "vibration"),
      maxChannels: 0, relation: "independent"
    };
    d.dsp = { nominalShape: "six", enabledOutput: "none" };
    d.output = { applicationEligible: false, hardwareVerified: false, reason: "control_unavailable" };
  }
  return d;
}

test("trusted v1 separates physical positions, controllable audio and pending verification", () => {
  const view = hardwareCapabilities(deviceFor(s6()));
  assert.equal(view.trusted, true);
  assert.equal(view.source, "v1");
  assert.deepEqual(view.counts, { physical: 6, available: 6, maxChannels: 6 });
  assert.equal(view.outputEligible, true);
  assert.equal(view.hardwareVerified, false);
  assert.equal(view.pending, true);
  assert.equal(view.meta, "物理 6 / 可控 6");
  assert.match(view.summary, /物理 6 位置（左肩、右肩、左握把、右握把、左扳机、右扳机）/);
  assert.match(view.summary, /可控音频 6 位置（左肩、右肩、左握把、右握把、左扳机、右扳机；独立）/);
  assert.match(view.summary, /扳机力反馈/);
  assert.match(view.summary, /标称六通道 → 当前六位置/);
  assert.match(view.summary, /物理绑定未验证/);
  assert.match(view.summary, /待真机核验/);
});

test("G4 trusted reports two controllable grips instead of the legacy four channels", () => {
  const view = hardwareCapabilities(deviceFor(g4(), { channelCount: 4 }));
  assert.deepEqual(view.counts, { physical: 2, available: 2, maxChannels: 2 });
  assert.equal(view.evidence.receiver, "unknown");
  assert.equal(view.meta, "物理 2 / 可控 2 · 仅握把");
  assert.doesNotMatch(view.meta, /4 通道/);
  assert.match(view.summary, /可控音频 2 位置（左握把、右握把；独立）/);
  assert.match(view.summary, /无扳机音频/);
  assert.match(view.summary, /标称四通道 → 当前仅握把 2 位置/);
  assert.match(view.summary, /仅握把音频/);
  assert.equal(view.note, "标称四通道，实际仅握把 2 位置可控；旧版通道数不代表可控位置。");
});

test("R4 trusted marks shared impulse limits and keeps default pulse off", () => {
  const view = hardwareCapabilities(deviceFor(r4()));
  assert.deepEqual(view.counts, { physical: 4, available: 4, maxChannels: 4 });
  assert.equal(view.evidence.receiver, "unknown");
  assert.equal(view.meta, "物理 4 / 可控 4 · 同包");
  assert.match(view.summary, /可控音频 4 位置（左握把、右握把、左扳机、右扳机；同包\/脉冲）/);
  assert.match(view.summary, /扳机振动（同包，无真实阻力）/);
  assert.equal(view.triggers.gamePulseCandidate, true);
  assert.equal(view.triggers.gamePulseEnabled, false);
  assert.equal(view.triggers.gamePulseDefaultEnabled, false);
  assert.equal(view.triggers.sharedTriggers, true);
  assert.equal(view.note, "扳机与握把同包，扳机仅为振动/脉冲，无真实阻力；物理绑定与真机输出待核验。");
});

test("APEX 5 trusted is read-only with four documented feedback positions and zero software outputs", () => {
  const view = hardwareCapabilities(deviceFor(apex()));
  assert.deepEqual(view.counts, { physical: 4, available: 0, maxChannels: 0 });
  assert.equal(view.outputEligible, false);
  assert.equal(view.hardwareVerified, false);
  assert.equal(view.meta, "只读 · 物理 4 / 可控 0");
  assert.match(view.summary, /4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）/);
  assert.match(view.summary, /音频候选双握把 2，当前可控 0/);
  assert.match(view.summary, /双扳机力反馈（机械阻力，文档意图，未验证）/);
  assert.match(view.summary, /双握把连续 → 当前无软件输出/);
  assert.match(view.summary, /只读候选，禁止应用输出/);
  assert.match(view.summary, /物理绑定未验证/);
  assert.match(view.note, /4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）/);
  assert.match(view.note, /音频候选双握把 2，当前可控 0/);
  assert.match(view.note, /不是手柄只有2马达\/无力反馈/);
  assert.equal(view.evidence.receiver, "unknown");
  assert.equal(view.evidence.transport, "unknown");
});

test("absent or unrecognized DTO falls back to legacy display without authorization", () => {
  const legacyView = hardwareCapabilities({
    pid: "5174", channelCount: 4, input: true, access: "ready",
    dsBridge: { version: 1, policy: "S6", eligible: true, reason: null }
  });
  assert.equal(legacyView.trusted, false);
  assert.equal(legacyView.source, "legacy");
  assert.equal(legacyView.outputEligible, false);
  assert.equal(legacyView.meta, "4 通道（旧版声明）");
  assert.match(legacyView.note, /不授权任何输出/);
  assert.match(legacyView.summary, /能力待升级/);

  const unrecognized = hardwareCapabilities({ channelCount: 4, hardwareCapabilities: { ...s6(), version: 2 } });
  assert.equal(unrecognized.trusted, false);
  assert.equal(unrecognized.source, "unrecognized");
  assert.equal(unrecognized.outputEligible, false);
  assert.match(unrecognized.note, /无法识别/);
  assert.match(unrecognized.summary, /声明无效/);
});

test("legacy Flydigi fallback stays read-only and never authorizes output", () => {
  const view = hardwareCapabilities({
    brand: "flydigi", provider: "flydigi", pid: "2501", vendorId: "37D7", modelCode: "APEX5", channelCount: 2, gripContinuous: true,
    input: true, access: "readonly"
  });
  assert.equal(view.trusted, false);
  assert.equal(view.source, "legacy");
  assert.equal(view.outputEligible, false);
  assert.equal(view.meta, "只读 · 物理 4 / 可控 0（旧版）");
  assert.match(view.summary, /4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）/);
  assert.match(view.summary, /音频候选双握把 2，当前可控 0/);
  assert.match(view.note, /只读表示本项目暂未验证真实输出/);
  const unknownFlydigi = hardwareCapabilities({brand:"flydigi", provider:"flydigi", pid:"2502", vendorId:"37D7", modelCode:"APEX6", access:"readonly"});
  assert.equal(unknownFlydigi.trusted, false);
  assert.equal(unknownFlydigi.outputEligible, false);
  assert.doesNotMatch(unknownFlydigi.meta, /4/);
});

test("unknown identity v1 stays conservative and never authorizes output", () => {
  const view = hardwareCapabilities(deviceFor(unknown()));
  assert.equal(view.trusted, true);
  assert.equal(view.source, "v1");
  assert.deepEqual(view.counts, { physical: 0, available: 0, maxChannels: 0 });
  assert.equal(view.outputEligible, false);
  assert.equal(view.hardwareVerified, false);
  assert.match(view.summary, /当前型号无可用能力表/);
});

test("known Beitong model without a policy table stays conservative with null policy", () => {
  const d = unknown();
  d.model = {
    brand: "beitong", code: "PG01A", name: "北通 PG01A",
    vendorId: "20BC", productId: "5196", identity: "catalogPid", policy: null
  };
  d.evidence = {
    ...s6().evidence, receiver: "unknown", transport: "unknown"
  };
  const view = hardwareCapabilities(deviceFor(d, { modelCode: "PG01A" }));
  assert.equal(view.trusted, true);
  assert.equal(view.outputEligible, false);
  assert.equal(view.model.policy, null);
  assert.match(view.summary, /当前型号无可用能力表/);
});

test("enclosing device identity and guards must agree with the v1 DTO", () => {
  const p1 = hardwareCapabilities({
    brand: "flydigi", provider: "flydigi", vendorId: "37D7", pid: "2501",
    access: "readonly", candidate: true, outputVerified: false,
    hardwareCapabilities: s6()
  });
  assert.equal(p1.trusted, false);
  assert.equal(p1.source, "unrecognized");
  assert.equal(p1.outputEligible, false);
  assert.equal(p1.counts.physical, null);
  assert.equal(p1.counts.available, null);
  assert.match(p1.note, /只读候选/);
  assert.doesNotMatch(p1.summary, /物理 6 位置|可控音频 6 位置/);

  const base = deviceFor(s6());
  const policyMismatch = (() => {
    const d = s6();
    d.model.policy = "F4";
    d.dsp.nominalShape = "four";
    return deviceFor(d, {
      dsBridge: { version: 1, policy: "S6", eligible: true, reason: null }
    });
  })();
  const missingPid = (() => {
    const d = deviceFor(s6());
    delete d.pid;
    return d;
  })();
  const forged = [
    missingPid,
    deviceFor(s6(), { pid: "512F" }),
    deviceFor(s6(), { modelCode: "KP20A" }),
    deviceFor(s6(), { brand: "flydigi", provider: "flydigi" }),
    deviceFor(s6(), { provider: "flydigi" }),
    deviceFor(s6(), { access: "readonly" }),
    deviceFor(s6(), { candidate: true }),
    deviceFor(s6(), { outputVerified: false }),
    deviceFor(s6(), { direct: false }),
    deviceFor(s6(), { input: false }),
    deviceFor(s6(), { sessionAttached: true }),
    deviceFor(s6(), { dsBridge: { ...base.dsBridge, version: 2 } }),
    deviceFor(s6(), { dsBridge: { ...base.dsBridge, policy: "F4" } }),
    deviceFor(s6(), { dsBridge: { ...base.dsBridge, eligible: false } }),
    policyMismatch,
    deviceFor(apex(), { candidate: false }),
    deviceFor(apex(), { outputVerified: true }),
    deviceFor(apex(), { access: "ready" }),
    deviceFor(apex(), { pid: "5174" })
  ];
  for (const device of forged) {
    const view = hardwareCapabilities(device);
    assert.equal(view.trusted, false, JSON.stringify(device));
    assert.equal(view.source, "unrecognized");
    assert.equal(view.outputEligible, false);
    assert.equal(view.hardwareVerified, false);
  }

  const actualUnknown = hardwareCapabilities(deviceFor(unknown(), {
    modelCode: "KP20EB", access: "ready", direct: true, input: true
  }));
  assert.equal(actualUnknown.trusted, true);
  assert.equal(actualUnknown.outputEligible, false);
  assert.deepEqual(actualUnknown.counts, { physical: 0, available: 0, maxChannels: 0 });
});

test("non-direct blocked and session-attached wording stays conservative", () => {
  const blocked = hardwareCapabilities(deviceFor(nonDirect(false)));
  assert.equal(blocked.trusted, true);
  assert.equal(blocked.counts.available, 0);
  assert.match(blocked.pendingText, /非直连且无可用握把音频/);
  assert.doesNotMatch(blocked.pendingText, /仅握把/);
  assert.doesNotMatch(blocked.note, /仅握把 \d+ 位置可控/);

  const fallback = hardwareCapabilities(deviceFor(nonDirect(true)));
  assert.equal(fallback.trusted, true);
  assert.equal(fallback.counts.available, 2);
  assert.match(fallback.pendingText, /非直连回退：仅握把/);
  assert.match(fallback.note, /非直连回退：仅握把 2 位置可控/);

  const attachedDto = s6();
  attachedDto.evidence = {
    ...attachedDto.evidence, sessionAttached: true, controllerConnection: "unknown"
  };
  attachedDto.audio = {
    ...audio(() => "unavailable", () => false,
      kind => kind === "trigger" ? "force" : "vibration"),
    maxChannels: 0, relation: "independent"
  };
  attachedDto.dsp = { nominalShape: "six", enabledOutput: "none" };
  attachedDto.output = { applicationEligible: false, hardwareVerified: false, reason: "session_attached" };
  const attached = hardwareCapabilities(deviceFor(attachedDto));
  assert.equal(attached.trusted, true);
  assert.match(attached.meta, /新会话可控 0/);
  assert.match(attached.audioText, /新会话可用音频 0 位置（当前会话占用，不代表型号无音频/);
  assert.doesNotMatch(attached.summary, /可控音频 0 位置/);
  assert.match(attached.summary, /会话占用/);
});

test("forged or internally inconsistent v1 DTOs are rejected as untrusted", () => {
  const forged = [
    (() => { const d = s6(); d.output.applicationEligible = true; d.evidence.inputObserved = false; return d; })(),
    (() => { const d = s6(); d.evidence.sessionAttached = true; return d; })(),
    (() => { const d = s6(); d.evidence.physicalBinding = "verified"; return d; })(),
    (() => { const d = s6(); d.output.hardwareVerified = true; return d; })(),
    (() => { const d = s6(); d.physical.positions[0].presence = "absent"; return d; })(),
    (() => { const d = s6(); d.audio.maxChannels = 5; return d; })(),
    (() => { const d = s6(); d.triggers.gamePulseDefaultEnabled = true; return d; })(),
    (() => { const d = s6(); d.native.input = false; return d; })(),
    (() => { const d = g4(); d.audio.maxChannels = 4; return d; })(),
    (() => {
      const d = apex();
      d.output = { applicationEligible: true, hardwareVerified: false, reason: null };
      d.evidence.controllerConnection = "confirmed";
      d.audio = { ...audio(() => "unavailable", () => false, () => "none"), maxChannels: 0, relation: "unknown" };
      return d;
    })(),
    (() => {
      const d = apex();
      d.output = { applicationEligible: true, hardwareVerified: false, reason: null };
      d.evidence.controllerConnection = "confirmed";
      d.audio = { ...audio(kind => kind === "grip" ? "available" : "unavailable", kind => kind === "grip", () => "vibration"), maxChannels: 2, relation: "independent" };
      d.dsp = { nominalShape: "dualGripContinuous", enabledOutput: "gripOnly" };
      return d;
    })(),
    (() => { const d = unknown(); d.evidence.inputObserved = true; return d; })(),
    (() => { const d = unknown(); d.native.input = true; return d; })(),
    (() => { const d = apex(); d.physical.positions[0].presence = "present"; return d; })(),
    (() => { const d = apex(); d.triggers.mechanicalResistance = "supported"; return d; })(),
    (() => { const d = apex(); d.dsp.nominalShape = "six"; return d; })(),
    (() => { const d = apex(); d.model.vendorId = "20DD"; return d; })(),
    (() => { const d = apex(); d.native.input = true; return d; })(),
    (() => { const d = r4(); d.triggers.vibration = "none"; return d; })(),
    (() => { const d = r4(); d.audio.positions[4].independent = true; return d; })(),
    (() => { const d = s6(); d.triggers.vibration = "shared"; return d; })()
  ];
  for (const dto of forged) {
    const view = hardwareCapabilities(deviceFor(dto, { channelCount: 4 }));
    assert.equal(view.trusted, false, JSON.stringify(dto.output));
    assert.equal(view.source, "unrecognized");
    assert.equal(view.outputEligible, false);
    assert.match(view.note, /无法识别|只读候选/);
  }
});

test("malformed capability payloads never throw or authorize", () => {
  for (const raw of [null, {}, [], { version: 1 }, { version: 1, model: null }, "bad", 1]) {
    const view = hardwareCapabilities({ channelCount: 2, hardwareCapabilities: raw });
    assert.equal(view.trusted, false);
    assert.equal(view.outputEligible, false);
    assert.equal(view.hardwareVerified, false);
  }
  const empty = hardwareCapabilities(null);
  assert.equal(empty.trusted, false);
  assert.equal(empty.source, "legacy");
  assert.equal(empty.outputEligible, false);
});


test("matching G4 identity cannot promote a coherent six-position body", () => {
  const forged = s6();
  forged.model = g4().model;
  forged.dsp.nominalShape = "four";
  const view = hardwareCapabilities(deviceFor(forged));
  assert.equal(view.trusted, false);
  assert.equal(view.outputEligible, false);
  assert.equal(hardwareCapabilities(deviceFor(g4())).counts.available, 2);
  const wrongForce = r4();
  wrongForce.model.policy = "F4";
  assert.equal(hardwareCapabilities(deviceFor(wrongForce)).trusted, false);
});


test("unknown read-only candidate is not falsely named Flydigi APEX5", () => {
  const view = hardwareCapabilities({pid: "ABCD", access: "readonly", candidate: true, outputVerified: false});
  assert.equal(view.outputEligible, false);
  assert.match(view.note, /只读设备候选/);
  assert.match(view.summary, /物理位置待确认/);
  assert.doesNotMatch(view.note + view.meta, /APEX|飞智/);
});

test("mapped IG_0x evidence is strict, independent of slot binding and never authorizes output", () => {
  const dto = apexMapped();
  const device = deviceFor(dto);
  device.transport = "receiver";
  const evidence = mappedInput(device);
  assert.equal(evidence.source, "ig00-hid-mapped");
  assert.equal(evidence.mappedPhysicalBindingVerified, true);
  assert.equal(evidence.interfaceGroup, "IG_00");
  assert.deepEqual(evidence.descriptor, mappedDescriptor());
  const caps = hardwareCapabilities(device);
  assert.equal(caps.trusted, true);
  assert.equal(caps.outputEligible, false);
  assert.equal(device.input, false);
  assert.equal(caps.evidence.inputObserved, false);
  assert.equal(caps.evidence.physicalBinding, "unverified");
  assert.equal(caps.evidence.receiver, "present");
  assert.equal(caps.evidence.transport, "receiver");
  assert.equal(caps.evidence.controllerConnection, "unknown");
  assert.equal(caps.native.input, false);
  const wired = deviceFor(apexMapped({ receiver: false, group: "IG_02" }));
  wired.transport = "usb";
  assert.equal(mappedInput(wired).interfaceGroup, "IG_02");
  const wiredCaps = hardwareCapabilities(wired);
  assert.equal(wiredCaps.trusted, true);
  assert.equal(wiredCaps.outputEligible, false);
  assert.equal(wiredCaps.evidence.receiver, "absent");
  assert.equal(wiredCaps.evidence.transport, "usb");
  assert.equal(wiredCaps.physical.positions.filter(p => p.presence === "present").length, 4);

  const legacy = structuredClone(device);
  delete legacy.hardwareCapabilities.mappedInput.interfaceGroup;
  delete legacy.mappedInput.interfaceGroup;
  assert.equal(mappedInput(legacy).interfaceGroup, "IG_00",
    "legacy browser DTO fixtures without a group normalize to IG_00");
  assert.equal(hardwareCapabilities(legacy).trusted, true);
  assert.equal(hardwareCapabilities(legacy).outputEligible, false);
  const legacyPosition = structuredClone(legacy);
  legacyPosition.hardwareCapabilities.physical.positions[4].presence = "unknown";
  legacyPosition.hardwareCapabilities.physical.positions[5].presence = "unknown";
  const legacyPositionView = hardwareCapabilities(legacyPosition);
  assert.equal(legacyPositionView.trusted, true);
  assert.equal(legacyPositionView.counts.physical, 4, "old DTO uses documented model count only");
  assert.equal(legacyPositionView.outputEligible, false);

  const old = deviceFor(apex());
  assert.equal(mappedInput(old), null);
  assert.equal(hardwareCapabilities(old).trusted, true, "old payloads without mapped fields stay displayable");

  for (const mutate of [
    d => { delete d.mappedInput; },
    d => { delete d.mappedPhysicalBindingVerified; },
    d => { d.mappedPhysicalBindingVerified = false; },
    d => { d.mappedInput.source = "xinput"; },
    d => { d.mappedInput.interfaceGroup = "IG_02"; },
    d => { d.mappedInput.interfaceGroup = null; d.hardwareCapabilities.mappedInput.interfaceGroup = null; },
    d => { delete d.mappedInput.interfaceGroup; },
    d => { d.hardwareCapabilities.mappedInput.interfaceGroup = "IG_02"; },
    d => { d.hardwareCapabilities.mappedInput.interfaceGroup = "IG_10"; },
    d => { d.mappedInput.mappedPhysicalBindingVerified = false; },
    d => { d.mappedInput.descriptor.inputReportBytes = 16; },
    d => { d.mappedInput.descriptor.values[0].logicalMax = 32767; },
    d => { d.hardwareCapabilities.mappedInput.descriptor.inputReportBytes = 16; },
    d => { d.hardwareCapabilities.evidence.receiver = "unknown"; },
    d => { d.hardwareCapabilities.evidence.transport = "unknown"; },
    d => { d.hardwareCapabilities.evidence.receiver = "absent"; d.hardwareCapabilities.evidence.transport = "usb"; },
    d => { d.hardwareCapabilities.physical.positions[4].presence = "unknown"; },
    d => { d.hardwareCapabilities.physical.positions[5].presence = "unknown"; },
    d => { d.hardwareCapabilities.output.applicationEligible = true; },
    d => { d.hardwareCapabilities.output.reason = null; },
    d => { d.hardwareCapabilities.evidence.physicalBinding = "verified"; }
  ]) {
    const forged = structuredClone(device);
    mutate(forged);
    assert.equal(mappedInput(forged), null);
    assert.equal(hardwareCapabilities(forged).trusted, false);
    assert.equal(hardwareCapabilities(forged).outputEligible, false);
  }
});

test("direct wired APEX5 typed candidate has exactly two eligible grip positions, not verified DS", () => {
  const device = apexDirect();
  const view = hardwareCapabilities(device);
  assert.equal(view.trusted, true);
  assert.equal(view.directGripEligible, true);
  assert.equal(view.outputEligible, true, "typed start candidate: server and worker must revalidate");
  assert.equal(view.hardwareVerified, false);
  assert.deepEqual(view.counts, { physical: 4, available: 2, maxChannels: 2 });
  assert.match(view.meta, /物理4 \/ 可启动2（持续待验）/);
  assert.match(view.summary, /短脉冲候选；持续音频待验收；25% 兼容硬上限/);
  assert.equal(view.native.dualSense, false);
  assert.equal(view.triggers.mechanicalResistance, "documentedIntent");
  assert.deepEqual(audioRoute(device, {grip:true,audioGrip:true,shoulder:true,trigger:true}).channels,
    [false,false,true,true,false,false]);
  assert.deepEqual(audioRoute(device, {grip:true,audioGrip:false}).channels, Array(6).fill(false));
  for (const mutate of [
    d => delete d.directGrip,
    d => { d.directGrip.reportInputId = 3; },
    d => { d.directGrip.maxLevel = 255; },
    d => { d.directGrip.continuousVerified = true; },
    d => { d.containerId = "0".repeat(32); },
    d => { d.flydigiDiagnostics.usbParentCount = 2; },
    d => { d.flydigiDiagnostics.wirelessReceiverPresent = true; },
    d => { d.sessionAttached = true; d.hardwareCapabilities.evidence.sessionAttached = true; },
    d => { d.transport = "receiver"; },
    d => { d.provider = "beitong"; }
  ]) {
    const forged=structuredClone(device); mutate(forged);
    assert.equal(hardwareCapabilities(forged).outputEligible, false);
  }
});
