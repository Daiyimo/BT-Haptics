// SPDX-License-Identifier: GPL-3.0-only
// Offline DTO fixtures mirroring desktop/src/hardware/capabilities.rs v1 output.
const physical = presence => ({
  positions: [
    { id: "leftShoulder", kind: "shoulder", presence: presence("shoulder") },
    { id: "rightShoulder", kind: "shoulder", presence: presence("shoulder") },
    { id: "leftGrip", kind: "grip", presence: presence("grip") },
    { id: "rightGrip", kind: "grip", presence: presence("grip") },
    { id: "leftTrigger", kind: "trigger", presence: presence("trigger") },
    { id: "rightTrigger", kind: "trigger", presence: presence("trigger") }
  ]
});

export const audio = (available, independent, effect) => ({
  maxChannels: 0,
  relation: "unknown",
  positions: [
    { id: "leftShoulder", kind: "shoulder", availability: available("shoulder"), independent: independent("shoulder"), effect: effect("shoulder") },
    { id: "rightShoulder", kind: "shoulder", availability: available("shoulder"), independent: independent("shoulder"), effect: effect("shoulder") },
    { id: "leftGrip", kind: "grip", availability: available("grip"), independent: independent("grip"), effect: effect("grip") },
    { id: "rightGrip", kind: "grip", availability: available("grip"), independent: independent("grip"), effect: effect("grip") },
    { id: "leftTrigger", kind: "trigger", availability: available("trigger"), independent: independent("trigger"), effect: effect("trigger") },
    { id: "rightTrigger", kind: "trigger", availability: available("trigger"), independent: independent("trigger"), effect: effect("trigger") }
  ]
});

export function s6() {
  return {
    version: 1,
    model: { brand: "beitong", code: "KP70C", name: "北通鲲鹏70 6D升级款", vendorId: "20BC", productId: "5174", identity: "catalogPid", policy: "S6" },
    evidence: {
      physicalDevice: "present", receiver: "present", controllerConnection: "confirmed", transport: "receiver",
      inputObserved: true, physicalBinding: "unverified", directControl: true, sessionAttached: false, hardwareVerified: false
    },
    physical: physical(() => "present"),
    audio: { ...audio(() => "available", () => true, kind => kind === "trigger" ? "force" : "vibration"), maxChannels: 6, relation: "independent" },
    triggers: { vibration: "none", mechanicalResistance: "supported", sharedTriggers: false, gamePulseCandidate: false, gamePulseEnabled: false, gamePulseDefaultEnabled: false },
    dsp: { nominalShape: "six", enabledOutput: "six" },
    output: { applicationEligible: true, hardwareVerified: false, reason: null },
    native: { input: true, rawM: true, gyro: true, dualSense: true, driver: true }
  };
}

export function g4() {
  const d = s6();
  d.model = { ...d.model, code: "KP20A", name: "北通鲲鹏20 智控游戏手柄", productId: "5126", policy: "G4" };
  d.evidence = { ...d.evidence, receiver: "unknown", transport: "unknown" };
  d.physical = physical(kind => kind === "grip" ? "present" : "absent");
  d.audio = {
    ...audio(kind => kind === "grip" ? "available" : "unavailable", kind => kind === "grip", kind => kind === "trigger" ? "none" : "vibration"),
    maxChannels: 2, relation: "independent"
  };
  d.triggers = { ...d.triggers, vibration: "none", mechanicalResistance: "none" };
  d.dsp = { nominalShape: "four", enabledOutput: "gripOnly" };
  d.native = { input: false, rawM: false, gyro: false, dualSense: true, driver: false };
  return d;
}

export function f4() {
  const d = s6();
  d.model = { ...d.model, code: "KP70B", name: "北通鲲鹏70 精英版 · 4D", productId: "515F", policy: "F4" };
  d.physical = physical(kind => kind === "shoulder" ? "absent" : "present");
  d.audio = {
    ...audio(kind => kind === "shoulder" ? "unavailable" : "available", kind => kind !== "shoulder", kind => kind === "trigger" ? "force" : "vibration"),
    maxChannels: 4, relation: "independent"
  };
  d.triggers = { ...d.triggers, vibration: "none", mechanicalResistance: "supported" };
  d.dsp = { nominalShape: "four", enabledOutput: "four" };
  d.native = { input: false, rawM: false, gyro: false, dualSense: true, driver: false };
  return d;
}

export function r4() {
  const d = s6();
  d.model = { ...d.model, code: "KP20D", name: "北通鲲鹏20 绝尘白", productId: "5158", policy: "R4" };
  d.evidence = { ...d.evidence, receiver: "unknown", transport: "unknown" };
  d.physical = physical(kind => kind === "shoulder" ? "absent" : "present");
  d.audio = {
    ...audio(kind => kind === "shoulder" ? "unavailable" : "available", kind => kind === "grip", () => "vibration"),
    maxChannels: 4, relation: "shared"
  };
  d.triggers = { vibration: "shared", mechanicalResistance: "none", sharedTriggers: true, gamePulseCandidate: true, gamePulseEnabled: false, gamePulseDefaultEnabled: false };
  d.dsp = { nominalShape: "four", enabledOutput: "four" };
  d.native = { input: false, rawM: false, gyro: false, dualSense: true, driver: false };
  return d;
}

export function apex() {
  const d = s6();
  d.model = { brand: "flydigi", code: "APEX5", name: "飞智八爪鱼5（APEX 5）", vendorId: "37D7", productId: "2501", identity: "flydigiVendorPid", policy: null };
  d.evidence = {
    physicalDevice: "present", receiver: "unknown", controllerConnection: "unknown", transport: "unknown",
    inputObserved: true, physicalBinding: "unverified", directControl: false, sessionAttached: false, hardwareVerified: false
  };
  d.physical = physical(kind => kind === "shoulder" ? "absent" : "present");
  d.audio = { ...audio(() => "unavailable", () => false, () => "none"), maxChannels: 0, relation: "unknown" };
  d.triggers = { vibration: "unknown", mechanicalResistance: "documentedIntent", sharedTriggers: false, gamePulseCandidate: false, gamePulseEnabled: false, gamePulseDefaultEnabled: false };
  d.dsp = { nominalShape: "dualGripContinuous", enabledOutput: "none" };
  d.output = { applicationEligible: false, hardwareVerified: false, reason: "readonly_candidate" };
  d.native = { input: false, rawM: false, gyro: false, dualSense: false, driver: false };
  return d;
}

export function mappedDescriptor() {
  return {
    version: 1, usagePage: "0001", usage: "0005",
    inputReportBytes: 15, outputReportBytes: 0, featureReportBytes: 0, reportId: 0,
    buttonPage: "0009", buttonUsageMin: 1, buttonUsageMax: 10,
    values: [
      { page: "0001", usage: "0030", bits: 16, logicalMin: 0, logicalMax: 65535, hasNull: false },
      { page: "0001", usage: "0031", bits: 16, logicalMin: 0, logicalMax: 65535, hasNull: false },
      { page: "0001", usage: "0032", bits: 16, logicalMin: 0, logicalMax: 65535, hasNull: false },
      { page: "0001", usage: "0033", bits: 16, logicalMin: 0, logicalMax: 65535, hasNull: false },
      { page: "0001", usage: "0034", bits: 16, logicalMin: 0, logicalMax: 65535, hasNull: false },
      { page: "0001", usage: "0039", bits: 4, logicalMin: 1, logicalMax: 8, hasNull: true }
    ]
  };
}

export function apexMapped({ receiver = true, input = false, group = "IG_00" } = {}) {
  const d = apex();
  d.evidence = { ...d.evidence, inputObserved: input };
  d.mappedInput = {
    source: "ig00-hid-mapped",
    mappedPhysicalBindingVerified: true,
    interfaceGroup: group,
    descriptor: mappedDescriptor()
  };
  d.evidence = receiver
    ? { ...d.evidence, receiver: "present", transport: "receiver" }
    : { ...d.evidence, receiver: "absent", transport: "usb" };
  return d;
}

// Enclosing device fixture for the Web helper. The HTTP device payload has no
// paths, so only the fields available to the browser are modeled here.
export function deviceFor(dto, overrides = {}) {
  const flydigi = dto.model.brand === "flydigi";
  const base = {
    pid: dto.model.productId,
    modelCode: dto.model.code,
    input: dto.evidence.inputObserved,
    direct: dto.evidence.directControl,
    sessionAttached: dto.evidence.sessionAttached,
    nativeRhythm: dto.output.applicationEligible,
    shoulders: dto.model.policy === "S6",
    forceTriggers: dto.triggers.mechanicalResistance === "supported",
    linear: dto.audio.relation === "shared",
    access: flydigi ? "readonly" : dto.evidence.directControl ? "ready" : "grip",
    dsBridge: {
      version: 1, policy: dto.model.policy,
      eligible: dto.output.applicationEligible && dto.evidence.directControl,
      reason: dto.output.reason,
      shoulders: dto.model.policy === "S6",
      triggerKind: dto.model.policy === "S6" || dto.model.policy === "F4" ? "force"
        : dto.model.policy === "R4" ? "rumble" : "none"
    },
    hardwareCapabilities: dto
  };
  if (flydigi) {
    base.brand = "flydigi";
    base.provider = "flydigi";
    base.vendorId = "37D7";
    base.containerId = "01".repeat(16);
    base.candidate = true;
    base.outputVerified = false;
    if (dto.mappedInput) {
      base.mappedInput = structuredClone(dto.mappedInput);
      base.mappedPhysicalBindingVerified = dto.mappedInput.mappedPhysicalBindingVerified;
    }
  }
  return { ...base, ...overrides };
}

// The exact public scanner envelope for the independent wired-HID start path.
export function apexDirect() {
  const dto = apex();
  dto.evidence = { ...dto.evidence, inputObserved: false, receiver: "absent", transport: "usb" };
  return deviceFor(dto, { transport: "usb", gripContinuous: true, directGripCandidate: true,
    directGrip: { version: 1, route: "wiredHidGripV1", candidate: true, transport: "wired",
      collection: "FFA0:0001", reportInputId: 4, reportOutputId: 3, reportBytes: 32,
      maxLevel: 64, requiresRuntimeInfo: true, continuousVerified: false },
    flydigiDiagnostics: { usbEnumerationComplete: true, usbParentCount: 1,
      wiredUsbPresent: true, wirelessReceiverPresent: false, transport: "usb" } });
}
