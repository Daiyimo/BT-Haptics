// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
// Pure presentation helper for the versioned hardwareCapabilities DTO.
// Fallback, unrecognized versions and forged/inconsistent DTOs never authorize
// output; they only keep the older device fields displayable.

const POSITION_IDS = [
  "leftShoulder", "rightShoulder", "leftGrip", "rightGrip", "leftTrigger", "rightTrigger"
];
const POSITION_KINDS = ["shoulder", "shoulder", "grip", "grip", "trigger", "trigger"];
const POSITION_LABELS = {
  leftShoulder: "左肩", rightShoulder: "右肩",
  leftGrip: "左握把", rightGrip: "右握把",
  leftTrigger: "左扳机", rightTrigger: "右扳机"
};
const PRESENCE = new Set(["present", "absent", "unknown"]);
const AVAILABILITY = new Set(["available", "unavailable", "unknown"]);
const EFFECT = new Set(["vibration", "force", "none", "unknown"]);
const POLICIES = ["S6", "F4", "R4", "G4"];
const REASONS = new Set([
  "unsupported_product", "session_attached", "ambiguous_device",
  "control_unavailable", "input_unavailable", "standby", "readonly_candidate"
]);
const REASON_LABELS = {
  unsupported_product: "当前型号无可用能力表",
  session_attached: "会话占用",
  ambiguous_device: "设备关联不唯一",
  control_unavailable: "控制接口不可用",
  input_unavailable: "输入未就绪",
  standby: "手柄待机",
  readonly_candidate: "只读候选，禁止应用输出"
};
const SHAPE_LABELS = {
  six: "标称六通道", four: "标称四通道",
  dualGripContinuous: "双握把连续", unknown: "标称未知"
};
const OUTPUT_LABELS = {
  none: "当前无软件输出", six: "当前六位置", four: "当前四位置",
  gripOnly: "当前仅握把 2 位置", unknown: "输出未知"
};

const object = value => value !== null && typeof value === "object" && !Array.isArray(value);
const bool = value => typeof value === "boolean";
const nullableString = value => value === null || typeof value === "string";
const oneOf = (value, values) => values.includes(value);
const has = (value, key) => Object.prototype.hasOwnProperty.call(value, key);
const exactKeys = (value, keys) =>
  object(value) && Object.keys(value).length === keys.length && keys.every(key => has(value, key));
const MAPPED_VALUE_CAPS = [
  ["0030", 16, 0, 65535, false], ["0031", 16, 0, 65535, false],
  ["0032", 16, 0, 65535, false], ["0033", 16, 0, 65535, false],
  ["0034", 16, 0, 65535, false], ["0039", 4, 1, 8, true]
];
const IG_GROUP = /^IG_0[0-9A-F]$/;

function validMappedDescriptor(descriptor) {
  if (!exactKeys(descriptor, [
    "version", "usagePage", "usage", "inputReportBytes", "outputReportBytes",
    "featureReportBytes", "reportId", "buttonPage", "buttonUsageMin",
    "buttonUsageMax", "values"
  ])) return false;
  if (descriptor.version !== 1 || descriptor.usagePage !== "0001" || descriptor.usage !== "0005" ||
      descriptor.inputReportBytes !== 15 || descriptor.outputReportBytes !== 0 ||
      descriptor.featureReportBytes !== 0 || descriptor.reportId !== 0 ||
      descriptor.buttonPage !== "0009" || descriptor.buttonUsageMin !== 1 ||
      descriptor.buttonUsageMax !== 10 || !Array.isArray(descriptor.values) ||
      descriptor.values.length !== MAPPED_VALUE_CAPS.length) return false;
  return descriptor.values.every((value, i) => {
    const [usage, bits, min, max, hasNull] = MAPPED_VALUE_CAPS[i];
    return exactKeys(value, ["page", "usage", "bits", "logicalMin", "logicalMax", "hasNull"]) &&
      value.page === "0001" && value.usage === usage && value.bits === bits &&
      value.logicalMin === min && value.logicalMax === max && value.hasNull === hasNull;
  });
}

// Mapped evidence is independent of v1.physicalBinding, which remains reserved
// for the unverified XInput slot binding. The source string is the historical
// wire token; interfaceGroup carries the actual typed IG_00..IG_0F interface.
// Old payloads that omit both mapped fields stay displayable; partial, forged or
// unknown DTOs do not. A verified legacy DTO without interfaceGroup is treated
// as IG_00 for browser display only; backend reads still require the field.
function validMappedInput(raw, device) {
  const dtoHas = has(raw, "mappedInput");
  const deviceHas = has(device, "mappedInput") || has(device, "mappedPhysicalBindingVerified");
  if (!dtoHas && !deviceHas) return true;
  if (!dtoHas || !has(device, "mappedInput") || !has(device, "mappedPhysicalBindingVerified") ||
      raw.model.brand !== "flydigi") return false;
  const validKeys = value => {
    if (!object(value)) return false;
    const keys = Object.keys(value);
    return ["source", "mappedPhysicalBindingVerified", "descriptor"].every(key => has(value, key)) &&
      keys.every(key => ["source", "mappedPhysicalBindingVerified", "descriptor", "interfaceGroup"].includes(key)) &&
      keys.length === (has(value, "interfaceGroup") ? 4 : 3);
  };
  if (!validKeys(raw.mappedInput) || !validKeys(device.mappedInput)) return false;
  const dto = raw.mappedInput, local = device.mappedInput;
  if (dto.source !== "ig00-hid-mapped" || local.source !== dto.source ||
      !bool(dto.mappedPhysicalBindingVerified) ||
      local.mappedPhysicalBindingVerified !== dto.mappedPhysicalBindingVerified ||
      device.mappedPhysicalBindingVerified !== dto.mappedPhysicalBindingVerified) return false;
  const dtoHasGroup = has(dto, "interfaceGroup"), localHasGroup = has(local, "interfaceGroup");
  if (dtoHasGroup !== localHasGroup) return false;
  const dtoGroup = dtoHasGroup ? dto.interfaceGroup : null;
  const localGroup = localHasGroup ? local.interfaceGroup : null;
  if (dtoGroup !== localGroup) return false;
  if (dto.mappedPhysicalBindingVerified) {
    if (dtoHasGroup && (typeof dtoGroup !== "string" || !IG_GROUP.test(dtoGroup))) return false;
    if (!validMappedDescriptor(dto.descriptor) || !validMappedDescriptor(local.descriptor) ||
        JSON.stringify(local.descriptor) !== JSON.stringify(dto.descriptor)) return false;
  } else if (dtoGroup !== null || dto.descriptor !== null || local.descriptor !== null) return false;
  return true;
}

function validV1(raw) {
  if (!object(raw) || raw.version !== 1) return false;
  const { model, evidence, physical, audio, triggers, dsp, output, native } = raw;
  if (![model, evidence, physical, audio, triggers, dsp, output, native].every(object)) return false;
  if (!oneOf(model.brand, ["beitong", "flydigi", "unknown"])) return false;
  if (!oneOf(model.identity, ["catalogPid", "catalogPidProductString", "flydigiVendorPid", "unknown"])) return false;
  if (![model.code, model.name, model.vendorId, model.productId].every(nullableString)) return false;
  if (!(model.policy === null || oneOf(model.policy, POLICIES))) return false;
  if (model.brand === "unknown") {
    if (model.code !== null || model.identity !== "unknown" || model.policy !== null) return false;
  } else {
    if (typeof model.code !== "string" || !model.code) return false;
    if (model.brand === "beitong" && !["catalogPid", "catalogPidProductString"].includes(model.identity)) return false;
    if (model.brand === "flydigi" && model.identity !== "flydigiVendorPid") return false;
    if (model.brand === "flydigi" && model.policy !== null) return false;
    if (typeof model.vendorId !== "string" || typeof model.productId !== "string") return false;
  }
  if (!oneOf(evidence.physicalDevice, [...PRESENCE]) || !oneOf(evidence.receiver, [...PRESENCE])) return false;
  if (!oneOf(evidence.controllerConnection, ["confirmed", "standby", "unknown"])) return false;
  if (!oneOf(evidence.transport, ["usb", "receiver", "unknown"])) return false;
  if (!bool(evidence.inputObserved) || !bool(evidence.directControl) ||
      !bool(evidence.sessionAttached) || !bool(evidence.hardwareVerified)) return false;
  // Version 1 of this phase never claims verified binding or hardware output.
  if (!oneOf(evidence.physicalBinding, ["unverified", "ambiguous"])) return false;
  if (evidence.hardwareVerified !== false) return false;

  if (!Array.isArray(physical.positions) || physical.positions.length !== 6) return false;
  for (let i = 0; i < 6; i += 1) {
    const position = physical.positions[i];
    if (!object(position) || position.id !== POSITION_IDS[i] || position.kind !== POSITION_KINDS[i] ||
        !PRESENCE.has(position.presence)) return false;
  }
  if (!Array.isArray(audio.positions) || audio.positions.length !== 6) return false;
  if (!Number.isInteger(audio.maxChannels) || audio.maxChannels < 0 || audio.maxChannels > 6) return false;
  if (!oneOf(audio.relation, ["independent", "shared", "unknown"])) return false;
  for (let i = 0; i < 6; i += 1) {
    const position = audio.positions[i];
    if (!object(position) || position.id !== POSITION_IDS[i] || position.kind !== POSITION_KINDS[i]) return false;
    if (!AVAILABILITY.has(position.availability) || !bool(position.independent) ||
        !EFFECT.has(position.effect)) return false;
    if (position.availability === "available" && physical.positions[i].presence !== "present") return false;
  }
  if (!oneOf(triggers.vibration, ["none", "shared", "unknown"]) ||
      !oneOf(triggers.mechanicalResistance, ["supported", "documentedIntent", "none", "unknown"])) return false;
  if (![triggers.sharedTriggers, triggers.gamePulseCandidate, triggers.gamePulseEnabled,
      triggers.gamePulseDefaultEnabled].every(bool)) return false;
  if (triggers.gamePulseDefaultEnabled !== false) return false;
  if (triggers.gamePulseEnabled && !triggers.gamePulseCandidate) return false;
  if (triggers.mechanicalResistance === "supported" && triggers.vibration !== "none") return false;
  if ((audio.relation === "shared") !== (triggers.vibration === "shared")) return false;
  if (triggers.vibration === "shared" && triggers.mechanicalResistance !== "none") return false;
  if (triggers.gamePulseCandidate && audio.relation !== "shared") return false;

  if (!oneOf(dsp.nominalShape, ["six", "four", "dualGripContinuous", "unknown"])) return false;
  if (!oneOf(dsp.enabledOutput, ["none", "six", "four", "gripOnly"])) return false;
  if (model.brand === "beitong") {
    if (model.policy === null) {
      if (dsp.nominalShape !== "unknown" || dsp.enabledOutput !== "none" ||
          output.applicationEligible || audio.maxChannels !== 0 || audio.relation !== "unknown" ||
          physical.positions.some(position => position.presence !== "unknown") ||
          audio.positions.some(position => position.availability !== "unavailable" ||
            position.independent || position.effect !== "unknown") ||
          triggers.vibration !== "unknown" || triggers.mechanicalResistance !== "unknown" ||
          triggers.sharedTriggers || triggers.gamePulseCandidate || triggers.gamePulseEnabled ||
          Object.values(native).some(Boolean)) return false;
    } else {
      // Validate the small shared S6/F4/R4/G4 policy contract, not a PID table.
      // A coherent forged body with matching outer G4 identity must never turn
      // a two-grip model into six controllable positions.
      const six = model.policy === "S6", force = six || model.policy === "F4";
      const shared = model.policy === "R4", gripOnly = model.policy === "G4";
      if (dsp.nominalShape !== (six ? "six" : "four") ||
          audio.relation !== (shared ? "shared" : "independent") ||
          triggers.vibration !== (shared ? "shared" : "none") ||
          triggers.mechanicalResistance !== (force ? "supported" : "none") ||
          triggers.gamePulseCandidate !== shared || (!shared && triggers.sharedTriggers)) return false;
      for (let i = 0; i < physical.positions.length; i += 1) {
        const kind = POSITION_KINDS[i];
        const present = kind === "grip" || (kind === "shoulder" ? six : !gripOnly);
        const available = output.applicationEligible && present &&
          (evidence.directControl || kind === "grip");
        const effect = kind !== "trigger" ? "vibration" : force ? "force" : shared ? "vibration" : "none";
        const independent = available && !(shared && kind === "trigger");
        if (physical.positions[i].presence !== (present ? "present" : "absent") ||
            audio.positions[i].availability !== (available ? "available" : "unavailable") ||
            audio.positions[i].effect !== effect || audio.positions[i].independent !== independent) return false;
      }
    }
  }
  if (!bool(output.applicationEligible) || !bool(output.hardwareVerified)) return false;
  if (output.hardwareVerified !== false) return false;
  if (output.reason !== null && !REASONS.has(output.reason)) return false;
  if (output.applicationEligible !== (output.reason === null)) return false;
  if (!["input", "rawM", "gyro", "dualSense", "driver"].every(key => bool(native[key]))) return false;
  if (native.rawM && !native.input) return false;
  if ((native.gyro || native.driver) && !native.dualSense) return false;

  const available = audio.positions.filter(position => position.availability === "available").length;
  if (audio.maxChannels !== available) return false;
  const expectedMax = { none: 0, six: 6, four: 4, gripOnly: 2 }[dsp.enabledOutput];
  if (expectedMax !== audio.maxChannels) return false;
  if (available > 0 && audio.relation === "unknown") return false;
  if (audio.positions.some(position =>
    position.availability === "available" && !evidence.directControl && position.kind !== "grip")) return false;
  if (audio.positions.some(position =>
    position.availability === "available" && position.kind === "trigger" &&
    position.independent !== (audio.relation === "independent"))) return false;

  if (!output.applicationEligible) {
    if (audio.maxChannels !== 0 || dsp.enabledOutput !== "none") return false;
    if (audio.positions.some(position => position.availability === "available")) return false;
  } else {
    if (!evidence.inputObserved || evidence.sessionAttached ||
        evidence.controllerConnection !== "confirmed") return false;
    if (evidence.physicalBinding === "ambiguous" || audio.maxChannels === 0) return false;
  }
  if (evidence.sessionAttached && (output.applicationEligible || audio.maxChannels > 0)) return false;
  if (evidence.controllerConnection === "standby" && (output.applicationEligible || audio.maxChannels > 0)) return false;
  if (evidence.physicalBinding === "ambiguous" && (output.applicationEligible || audio.maxChannels > 0)) return false;

  if (model.brand === "unknown") {
    if (output.applicationEligible || output.reason !== "unsupported_product" || audio.maxChannels > 0) return false;
    if (physical.positions.some(position => position.presence !== "unknown")) return false;
    if (evidence.physicalDevice !== "unknown" || evidence.receiver !== "unknown" ||
        evidence.controllerConnection !== "unknown" || evidence.transport !== "unknown" ||
        evidence.inputObserved || evidence.directControl || evidence.physicalBinding !== "unverified") return false;
    if (audio.relation !== "unknown" ||
        audio.positions.some(position => position.availability !== "unavailable" ||
          position.independent || position.effect !== "unknown")) return false;
    if (triggers.vibration !== "unknown" || triggers.mechanicalResistance !== "unknown" ||
        triggers.sharedTriggers || triggers.gamePulseCandidate || triggers.gamePulseEnabled) return false;
    if (dsp.nominalShape !== "unknown" || dsp.enabledOutput !== "none") return false;
    if (Object.values(native).some(Boolean)) return false;
  }
  if (model.brand === "flydigi") {
    if (model.code !== "APEX5" || model.vendorId !== "37D7" || model.productId !== "2501") return false;
    if (output.applicationEligible || audio.maxChannels > 0 || audio.relation !== "unknown" ||
        dsp.enabledOutput !== "none" || dsp.nominalShape !== "dualGripContinuous") return false;
    if (output.reason !== "readonly_candidate" || evidence.directControl ||
        evidence.physicalDevice !== "present" || evidence.controllerConnection !== "unknown" ||
        evidence.physicalBinding !== "unverified") return false;
    // Receiver presence is proved only by the exact USB bus description. It
    // never confirms controller wake-up or authorizes output.
    if (!((evidence.receiver === "present" && evidence.transport === "receiver") ||
      (evidence.receiver === "absent" && evidence.transport === "usb") ||
      (evidence.receiver === "unknown" && evidence.transport === "unknown"))) return false;
    const presence = physical.positions.map(position => position.presence).join(",");
    if (presence !== "absent,absent,present,present,present,present" &&
        presence !== "absent,absent,present,present,unknown,unknown") return false;
    if (audio.positions.some(position => position.availability !== "unavailable" ||
        position.independent || position.effect !== "none")) return false;
    if (triggers.vibration !== "unknown" || triggers.mechanicalResistance !== "documentedIntent" ||
        triggers.sharedTriggers || triggers.gamePulseCandidate || triggers.gamePulseEnabled) return false;
    if (Object.values(native).some(Boolean)) return false;
  }
  return true;
}

// The DTO is only trusted when the enclosing device agrees with its identity
// and guards. Full HTTP payloads intentionally omit paths, so no path check is
// performed here. Unknown-brand DTOs remain displayable but never authorize.
function validEnvelope(raw, device) {
  if (!object(device)) return false;
  const { model, evidence, output } = raw;
  const lower = value => typeof value === "string" ? value.toLowerCase() : null;
  const brand = lower(device.brand);
  const provider = lower(device.provider);
  if (brand !== null && brand !== "beitong" && brand !== "flydigi") return false;
  if (provider !== null && provider !== "beitong" && provider !== "flydigi") return false;
  if (typeof device.pid !== "string" || !device.pid) return false;
  const devicePid = device.pid.toUpperCase();
  if (model.productId !== null && devicePid !== model.productId.toUpperCase()) return false;
  if (device.vendorId !== undefined && device.vendorId !== null &&
      (typeof device.vendorId !== "string" ||
        (model.vendorId !== null && device.vendorId.toUpperCase() !== model.vendorId.toUpperCase()))) return false;
  const readonlyGuard = brand === "flydigi" || provider === "flydigi" ||
    device.access === "readonly" || device.candidate === true || device.outputVerified === false;

  if (model.brand === "flydigi") {
    if (brand !== "flydigi" || provider !== "flydigi" || device.access !== "readonly" ||
        device.candidate !== true || device.outputVerified !== false ||
        devicePid !== "2501" || typeof device.vendorId !== "string" ||
        device.vendorId.toUpperCase() !== "37D7" || device.modelCode !== "APEX5") return false;
    if (typeof device.direct === "boolean" && device.direct !== evidence.directControl) return false;
    if (typeof device.input === "boolean" && device.input !== evidence.inputObserved) return false;
    if (typeof device.transport === "string" && device.transport !== evidence.transport) return false;
    if (typeof device.sessionAttached === "boolean" &&
        device.sessionAttached !== evidence.sessionAttached) return false;
  } else if (model.brand === "beitong") {
    if (readonlyGuard || brand === "flydigi" || provider === "flydigi") return false;
    if (model.vendorId !== "20BC" || model.productId === null || devicePid !== model.productId.toUpperCase()) return false;
    if (typeof device.modelCode !== "string" || device.modelCode !== model.code) return false;
    if (device.access !== undefined && device.access !== null &&
        device.access !== "ready" && device.access !== "grip") return false;
    if (typeof device.direct === "boolean" && device.direct !== evidence.directControl) return false;
    if (typeof device.input === "boolean" && device.input !== evidence.inputObserved) return false;
    if (typeof device.sessionAttached === "boolean" &&
        device.sessionAttached !== evidence.sessionAttached) return false;
    if (device.access === "ready" && !evidence.directControl) return false;
    if (device.access === "grip" && evidence.directControl) return false;
  } else if (readonlyGuard) {
    return false;
  }

  if (device.dsBridge !== undefined && device.dsBridge !== null) {
    const bridge = device.dsBridge;
    if (!object(bridge) || bridge.version !== 1 || !(bridge.policy === null || oneOf(bridge.policy, POLICIES))) return false;
    if (bridge.policy !== model.policy) return false;
    if (bridge.eligible !== undefined && !bool(bridge.eligible)) return false;
    if (bridge.eligible === true && !output.applicationEligible) return false;
  } else if (output.applicationEligible) {
    return false;
  }

  if (output.applicationEligible) {
    if (model.brand !== "beitong" || model.productId === null || devicePid !== model.productId.toUpperCase()) return false;
    if (device.input !== true || device.sessionAttached !== false || device.direct !== evidence.directControl) return false;
    if (device.access !== (evidence.directControl ? "ready" : "grip")) return false;
    if (!object(device.dsBridge) || device.dsBridge.version !== 1 ||
        device.dsBridge.policy !== model.policy) return false;
    if (evidence.directControl && device.dsBridge.eligible !== true) return false;
  }
  return true;
}

function legacy(device, source) {
  const flydigi = device?.brand === "flydigi" || device?.provider === "flydigi";
  const apex5 = flydigi && device?.pid === "2501" &&
    (device.vendorId == null || String(device.vendorId).toUpperCase() === "37D7") &&
    (device.modelCode == null || device.modelCode === "APEX5");
  const readOnly = flydigi || device?.access === "readonly" || device?.candidate === true || device?.outputVerified === false;
  const channelCount = Number.isInteger(device?.channelCount) ? device.channelCount : null;
  const legacyText = channelCount === null ? "能力未声明" : `${channelCount} 通道（旧版声明）`;
  const invalid = source === "unrecognized";
  const note = apex5
    ? "飞智 APEX 5：只读候选，禁止应用输出；4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）；音频候选双握把 2，当前可控 0；只读表示本项目暂未验证真实输出，不是手柄只有2马达/无力反馈。"
    : readOnly ? "只读设备候选，型号或反馈位置待确认，禁止应用输出。"
    : invalid
      ? "设备能力声明无法识别，已按旧版信息展示；不授权任何输出。"
      : "旧版设备信息：未提供版本化能力声明，不授权任何输出。";
  const summary = apex5
    ? "4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）· 音频候选双握把 2，当前可控 0 · 只读"
    : readOnly ? "只读候选 · 物理位置待确认 · 可控 0" : `${legacyText} · 能力待升级`;
  return {
    trusted: false, source, version: null,
    model: null, evidence: null, physical: null, audio: null, triggers: null, dsp: null, output: null, native: null,
    counts: { physical: null, available: null, maxChannels: channelCount },
    outputEligible: false, hardwareVerified: false, pending: true,
    meta: apex5 ? "只读 · 物理 4 / 可控 0（旧版）" : readOnly ? "只读 · 型号待确认 / 可控 0" : legacyText,
    physicalText: apex5 ? "4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）" : "物理位置：未声明（旧版）",
    audioText: apex5 ? "音频候选双握把 2，当前可控 0" : readOnly ? "可控音频：0（只读候选）" : channelCount === null ? "音频能力未声明" : `旧版声明 ${channelCount} 通道`,
    pendingText: "待确认：能力声明未升级",
    triggerText: apex5 ? "双扳机力反馈（机械阻力，文档意图，未验证）" : "扳机能力未声明",
    dspText: "标称与当前输出未声明",
    summary: invalid && !apex5 ? `${summary} · 声明无效` : summary,
    note
  };
}

// The legacy v1 evidence reserves physicalBinding/outputVerified for XInput
// and full hardware verification. The independent direct-HID route may be a
// valid *start candidate* without either. Require the complete typed scanner
// envelope, never a loose top-level boolean; the server re-enumerates hardware
// and the exclusive worker still verifies exact firmware before output.
function validDirectGrip(raw, device) {
  const grip = device?.directGrip;
  const diag = device?.flydigiDiagnostics;
  return raw.model.brand === "flydigi" && raw.evidence.transport === "usb" &&
    raw.evidence.receiver === "absent" && raw.evidence.sessionAttached === false &&
    raw.evidence.physicalDevice === "present" &&
    device.brand === "flydigi" && device.provider === "flydigi" &&
    device.pid === "2501" && device.vendorId === "37D7" &&
    device.modelCode === "APEX5" && device.transport === "usb" &&
    device.gripContinuous === true && device.directGripCandidate === true &&
    device.sessionAttached === false && typeof device.containerId === "string" &&
    /^[0-9A-Fa-f]{32}$/.test(device.containerId) && /[1-9A-Fa-f]/.test(device.containerId) &&
    exactKeys(grip, ["version","route","candidate","transport","collection","reportInputId",
      "reportOutputId","reportBytes","maxLevel","requiresRuntimeInfo","continuousVerified"]) &&
    grip.version === 1 && grip.route === "wiredHidGripV1" && grip.candidate === true &&
    grip.transport === "wired" && grip.collection === "FFA0:0001" &&
    grip.reportInputId === 4 && grip.reportOutputId === 3 && grip.reportBytes === 32 &&
    grip.maxLevel === 64 && grip.requiresRuntimeInfo === true && grip.continuousVerified === false &&
    diag?.usbEnumerationComplete === true && diag.usbParentCount === 1 &&
    diag.wiredUsbPresent === true && diag.wirelessReceiverPresent === false &&
    diag.transport === "usb";
}

function receiverGripEvidence(raw, device) {
  const g=device?.receiverGrip, d=device?.flydigiDiagnostics;
  return raw.model.brand === "flydigi" && raw.evidence.transport === "receiver" && raw.evidence.receiver === "present" &&
    raw.evidence.physicalDevice === "present" && raw.evidence.sessionAttached === false && device.sessionAttached === false &&
    device.brand === "flydigi" && device.provider === "flydigi" && device.pid === "2501" && device.vendorId === "37D7" &&
    device.modelCode === "APEX5" && device.modelIdentityUncertain!==true && device.transport === "receiver" && device.directGripCandidate === false &&
    device.access === "readonly" && device.outputVerified === false && device.mappedPhysicalBindingVerified === true &&
    typeof device.containerId === "string" && /^[0-9a-f]{32}$/i.test(device.containerId) && /[1-9a-f]/i.test(device.containerId) &&
    d?.usbEnumerationComplete === true && d.usbParentCount === 1 && d.mi00Count === 1 && d.igCount === 1 && d.usbIgCount === 1 &&
    d.ffa0Collections === 1 && d.wiredUsbPresent === false && d.wirelessReceiverPresent === true && d.transport === "receiver" &&
    /^IG_0[0-9A-F]$/.test(d.interfaceGroup) && d.interfaceGroup === raw.mappedInput?.interfaceGroup &&
    exactKeys(g,["version","route","identityCandidate","shortPulseEvidence","labAvailable","maxLevel","maxSeconds","continuousVerified"]) &&
    g.version === 1 && g.route === "receiverGripValidationV1" && g.identityCandidate === true &&
    g.shortPulseEvidence === "type128-fw7.0.4.5-left-right-stopped" && typeof g.labAvailable === "boolean" &&
    g.maxLevel === 26 && g.maxSeconds === 30 && g.continuousVerified === false;
}
export function hardwareCapabilities(device) {
  const raw = device?.hardwareCapabilities;
  if (raw === undefined || raw === null) return legacy(device, "legacy");
  if (!validV1(raw) || !validEnvelope(raw, device) || !validMappedInput(raw, device))
    return legacy(device, "unrecognized");

  const physical = raw.physical.positions;
  const directGrip = validDirectGrip(raw, device);
  const receiverPulseSample = receiverGripEvidence(raw, device);
  const daily = device?.receiverProcessGrip;
  const receiverProcessEligible = receiverPulseSample && device.receiverGrip.labAvailable === false &&
    exactKeys(daily,["version","route","candidate","transport","source","bindingRevision","maxLevel","maxSeconds","requiresFreshGesture","sampleEvidence","dailyVerified"]) &&
    daily.version===1 && daily.route==="receiverProcessV1" && daily.candidate===true && daily.transport==="receiver" &&
    daily.source==="process" && typeof daily.bindingRevision==="string" && /^[0-9a-f]{64}$/i.test(daily.bindingRevision) && daily.maxLevel===26 && daily.maxSeconds===900 &&
    daily.requiresFreshGesture===true && daily.sampleEvidence==="rc24-30s-process-left-right-stop" && daily.dailyVerified===false;
  const gripEligible=directGrip || receiverProcessEligible;
  // Effective UI-only start eligibility for the narrowly typed separate route.
  // The raw v1 DTO and DS/physical binding evidence are intentionally unchanged.
  const audio = gripEligible ? raw.audio.positions.map(position => position.kind === "grip"
    ? { ...position, availability: "available", independent: true, effect: "vibration" }
    : position) : raw.audio.positions;
  const effectiveAudio = gripEligible ? { ...raw.audio, positions: audio, maxChannels: 2, relation: "independent" } : raw.audio;
  const effectiveDsp = gripEligible ? { ...raw.dsp, enabledOutput: "gripOnly" } : raw.dsp;
  const effectiveOutput = gripEligible ? { ...raw.output, applicationEligible: true, reason: null } : raw.output;
  const present = physical.filter(position => position.presence === "present");
  const available = audio.filter(position => position.availability === "available");
  const unknown = physical.filter(position => position.presence === "unknown").length;
  const counts = { physical: raw.model.brand === "flydigi" ? 4 : present.length, available: available.length, maxChannels: effectiveAudio.maxChannels };
  const presentLabels = present.map(position => POSITION_LABELS[position.id]);
  const availableLabels = available.map(position => POSITION_LABELS[position.id]);
  const triggerText = raw.model.brand === "flydigi"
    ? "双扳机力反馈（机械阻力，文档意图，未验证）"
    : raw.triggers.mechanicalResistance === "supported"
    ? "扳机力反馈"
    : raw.triggers.mechanicalResistance === "documentedIntent"
      ? "扳机阻力意图（未验证）"
      : raw.triggers.vibration === "shared"
        ? "扳机振动（同包，无真实阻力）"
        : raw.triggers.vibration === "none"
          ? "无扳机音频"
          : "扳机能力未知";
  const pending = [];
  const sessionAttached = raw.evidence.sessionAttached;
  const receiverProcessAttached=sessionAttached && device.receiverProcessAttached===true && raw.model.brand==="flydigi"
    && device.receiverProcessGrip?.route==="receiverProcessV1";
  const relationLabel = { independent: "独立", shared: "同包/脉冲", unknown: "关系未知" }[raw.audio.relation];
  if (effectiveOutput.reason) pending.push(REASON_LABELS[effectiveOutput.reason]);
  if (raw.evidence.controllerConnection === "standby") {
    if (raw.output.reason !== "standby") pending.push("手柄待机");
  } else if (raw.evidence.controllerConnection !== "confirmed") {
    pending.push("连接未确认");
  }
  if (raw.evidence.sessionAttached && raw.output.reason !== "session_attached") pending.push("会话占用");
  if (raw.evidence.physicalBinding === "ambiguous") pending.push("物理绑定不唯一");
  else pending.push("物理绑定未验证");
  if (!raw.output.hardwareVerified) pending.push("待真机核验");
  if (raw.model.brand === "beitong" && !raw.evidence.directControl) {
    pending.push(counts.available > 0 ? "非直连回退：仅握把" : "非直连且无可用握把音频");
  }
  if (effectiveDsp.enabledOutput === "gripOnly") pending.push("仅握把音频");
  if (raw.model.brand === "flydigi" && directGrip) pending.push("持续音频待验收");
  if (receiverProcessEligible) pending.push("长时实机验收待完成");
  const pendingText = `待确认：${pending.join("、")}`;
  const physicalText = raw.model.brand === "flydigi"
    ? "4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）"
    : `物理 ${counts.physical} 位置（${presentLabels.join("、") || "未确认"}${unknown ? `；${unknown} 位置未确认` : ""}）`;
  const audioText = raw.model.brand === "flydigi"
    ? directGrip
      ? "可控握把音频 2（已验证短脉冲候选；持续音频待验收；25% 兼容硬上限）"
      : receiverProcessAttached ? "无线握把会话已占用；当前输出见会话状态，新会话可控0"
      : receiverProcessEligible ? "可启动握把 2 · 仅指定进程 · 15分钟候选（26/255）"
      : receiverPulseSample ? "无线历史样本：左右握把短脉冲与停止已确认；常规音频可控 0"
      : "音频候选双握把 2，当前可控 0"
    : sessionAttached
    ? `新会话可用音频 ${counts.available} 位置（当前会话占用，不代表型号无音频；${relationLabel}）`
    : `可控音频 ${counts.available} 位置（${availableLabels.join("、") || "无"}；${relationLabel}）`;
  const dspText = `${SHAPE_LABELS[effectiveDsp.nominalShape]} → ${OUTPUT_LABELS[effectiveDsp.enabledOutput]}`;
  const note = raw.model.brand === "flydigi"
    ? directGrip
      ? "飞智 APEX 5 有线直接 HID 握把：4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）；可控握把音频 2（已验证短脉冲候选，持续音频待验收，25% 兼容硬上限）；机械扳机、DS 兼容、全感和 4 路马达仍未验证/锁定。"
      : receiverProcessAttached ? "当前无线双握把会话独占设备；停止后重新检测，不接受其他输出或新会话。"
      : receiverProcessEligible ? "无线双握把日用候选：RC24 同型固件历史30秒指定进程与停止已实测；当前设备需启动验证、长时验收待完成。最多15分钟/26，机械扳机、DS和其它音源未开放。"
      : receiverPulseSample ? "已识别 2.4G 接收器；历史实测样本（type 128 / 固件 7.0.4.5）的左右握把短脉冲、RC24 30秒指定进程及停止已确认。未验证当前手柄持续音频；普通版不开放，扳机及 DS 未解锁。"
      : "飞智 APEX 5：只读候选，禁止应用输出；4 个物理反馈位置：双握把震动、双扳机力反馈（机械阻力）；音频候选双握把 2，当前可控 0；只读表示本项目暂未验证真实输出，不是手柄只有2马达/无力反馈。"
    : raw.output.reason
      ? `${REASON_LABELS[raw.output.reason]}；${pendingText}。`
      : !raw.evidence.directControl
        ? `非直连回退：仅握把 ${counts.available} 位置可控；物理绑定与真机输出待核验。`
        : raw.audio.relation === "shared"
          ? "扳机与握把同包，扳机仅为振动/脉冲，无真实阻力；物理绑定与真机输出待核验。"
          : raw.dsp.nominalShape === "four" && raw.dsp.enabledOutput === "gripOnly"
            ? `标称四通道，实际仅握把 ${counts.available} 位置可控；旧版通道数不代表可控位置。`
            : `物理 ${counts.physical} 位置，当前可控 ${counts.available} 位置；物理绑定与真机输出待核验。`;
  return {
    trusted: true, source: "v1", version: 1,
    model: raw.model, evidence: raw.evidence, physical: raw.physical, audio: effectiveAudio,
    triggers: raw.triggers, dsp: effectiveDsp, output: effectiveOutput, native: raw.native,
    counts,
    outputEligible: effectiveOutput.applicationEligible === true, directGripEligible: directGrip,
    receiverPulseSample, receiverProcessEligible, receiverValidationAvailable: receiverPulseSample && device.receiverGrip.labAvailable === true,
    hardwareVerified: raw.output.hardwareVerified === true,
    pending: pending.length > 0,
    meta: raw.model.brand === "flydigi"
      ? directGrip
        ? `有线握把候选 · 物理4 / 可启动2（持续待验）`
        : receiverProcessAttached ? "无线会话占用 · 新会话可控0" : receiverProcessEligible ? "无线候选 · 物理4 / 可启动2（15分钟）" : `只读 · 物理 ${counts.physical} / 可控 0`
      : `物理 ${counts.physical} / ${sessionAttached ? "新会话可控" : "可控"} ${counts.available}${raw.audio.relation === "shared" ? " · 同包" : ""}${raw.dsp.enabledOutput === "gripOnly" ? " · 仅握把" : ""}`,
    physicalText, audioText, pendingText, triggerText, dspText,
    summary: `${physicalText}；${audioText}；${triggerText}；${dspText}；${pendingText}`,
    note
  };
}

// Return only the strictly validated, read-only IG_0x evidence. It is never an
// output eligibility signal and does not alter physicalBinding's slot boundary.
// Legacy browser fixtures without interfaceGroup normalize to IG_00; backend
// reads require the explicit typed group.
export function mappedInput(device) {
  const raw = device?.hardwareCapabilities;
  if (!raw || !validV1(raw) || !validEnvelope(raw, device) || !validMappedInput(raw, device)) return null;
  const evidence = raw.mappedInput;
  return evidence?.mappedPhysicalBindingVerified === true && validMappedDescriptor(evidence.descriptor)
    ? { ...evidence, interfaceGroup: evidence.interfaceGroup || "IG_00" } : null;
}

// Presentation-only projection of the verified DTO. A missing/forged DTO is
// downgraded to the two-grip fallback; it can never turn shoulders or triggers
// back on. `available` is model/connection availability, while `audioRoute`
// below applies the current profile's report ownership.
export function capabilityControls(device) {
  const caps = hardwareCapabilities(device);
  const trusted = caps.trusted && caps.outputEligible;
  const audio = caps.trusted ? caps.audio?.positions : null;
  const available = index => trusted && audio?.[index]?.availability === "available";
  const readonly = device?.brand === "flydigi" || device?.provider === "flydigi" ||
    device?.access === "readonly" || device?.candidate === true ||
    device?.outputVerified === false;
  // Only a real legacy device whose DTO is entirely absent may fall back to
  // the two grips. null, an explicit invalid/unknown DTO, and readonly or
  // candidate devices are fail-closed.
  const fallbackGrip = device?.hardwareCapabilities === undefined &&
    caps.source === "legacy" && !readonly &&
    (device?.access === "ready" || device?.access === "grip");
  const shoulder = available(0) || available(1);
  const grip = available(2) || available(3) || fallbackGrip;
  const trigger = available(4) || available(5);
  const triggerEffect = trigger ? audio[4].effect || audio[5].effect : "none";
  const force = trigger && triggerEffect === "force";
  const vibration = trigger && triggerEffect === "vibration";
  const shared = trusted && caps.audio?.relation === "shared";
  return {
    caps,
    trusted,
    fallbackGrip,
    policy: caps.model?.policy ?? null,
    shoulders: shoulder,
    grips: grip,
    triggers: trigger,
    force,
    vibration,
    mechanicalResistance: trusted && caps.triggers?.mechanicalResistance === "supported" && force,
    shared,
    triggerIndependent: trigger && trusted && audio[4].independent === true,
    travel: trusted && vibration && device?.linearEffects === true,
    available
  };
}

// Effective audio positions for the profile switches, mirroring the Rust
// Device::route ownership rules. R4's shared 0x16 report cannot drive triggers
// while the game owns the grip, and G4 has no trigger positions at all.
export function audioRoute(device, profile) {
  const controls = capabilityControls(device);
  const audioGrip = !!profile?.grip && profile?.audioGrip === true;
  const gameOwnsGrip = !!profile?.grip && profile?.audioGrip === false;
  const channels = [0, 1, 2, 3, 4, 5].map(index => {
    const available = controls.available(index) ||
      (controls.fallbackGrip && (index === 2 || index === 3));
    if (!available) return false;
    if (index < 2) return controls.shoulders;
    if (index < 4) return audioGrip;
    // R4's shared 0x16 is only available while the profile explicitly owns
    // the audio grip. grip=false or game passthrough cannot claim it.
    return controls.triggers && (!controls.shared || audioGrip);
  });
  const trigger = channels[4] || channels[5];
  const force = trigger && controls.force;
  const vibration = trigger && controls.vibration;
  return {
    ...controls,
    channels,
    audioGrip,
    gameOwnsGrip,
    trigger,
    force,
    vibration,
    mechanicalResistance: trigger && controls.mechanicalResistance && !controls.shared,
    travel: trigger && controls.travel,
    shared: controls.shared,
    triggerIndependent: trigger && controls.triggerIndependent && !controls.shared
  };
}
