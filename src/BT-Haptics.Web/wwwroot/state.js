// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
export const $ = (id) => document.getElementById(id);
export const defaultBands = [65, 90, 55, 10, 0, 0, 0];
export const state = {
  devices: [],
  scanIssue: null,
  selectedId: "",
  // Display-only copy of a temporarily absent selected device. It is never
  // inserted into state.devices and never authorizes a physical action.
  selectedSnapshot: null,
  selectedByUser: false,
  demo: false,
  loading: false,
  saving: false,
  resetting: false,
  loadRevision: 0,
  editRevision: 0,
  profile: null,
  profileTags: {},
  savedSourceModes: {},
  presets: [],
  presetTag: null,
  presetsBusy: false,
  gainSaving: false,
  gainEditRevision: null,
  dualSense: null,
  options: null,
  optionsTag: null,
  session: null,
  serviceDisconnected: false,
  activeDevice: null,
  inputRates: [],
  reportRate: null,
  reportRateCache: {},
  reportRateUnknown: false,
  reportRateLoading: false,
  reportRateError: "",
  reportRateWriteError: "",
  drivers: null,
  defaultPlayback: undefined,
  audioProcessId: "",
  audioProcessAutoId: "",
  suggestGame: false,
  audioProcessesLoading: false,
  audioProcessHint: "播放游戏声音后刷新并选择进程。",
  // Session-only playback endpoint choice. It is deliberately not persisted
  // into the device profile; the start request carries it explicitly.
  playbackEndpointSelection: null,
  playbackEndpoints: [],
  playbackEndpointsLoading: false,
  playbackEndpointsLoaded: false,
  playbackEndpointHint: "请选择播放设备（不是进程）。",
  mode: "audio",
  dirty: new Set(),
  sourceModeUndo: null,
  keepSourceModeUndo: false,
  channelIndex: 0,
  busy: false,
  motorTesting: false
};

export const demoDevice = {
  pid: "5173", modelCode: "KP70C", vendorId: "20BC", input: true, access: "ready", sessionAttached: false, channelCount: 6,
  nativeRhythm: true, nativeButtons: true, linear: false, linearEffects: false, direct: true,
  shoulders: true, forceTriggers: true, details: "演示",
  dsBridge: {
    version: 1, policy: "S6", eligible: true, reason: null,
    shoulders: true, triggerKind: "force", pulseEmulation: false,
    motion: true, isolation: true
  },
  hardwareCapabilities: {
    version: 1,
    model: { brand: "beitong", code: "KP70C", name: "北通鲲鹏70 6D升级款", vendorId: "20BC", productId: "5173", identity: "catalogPid", policy: "S6" },
    evidence: {
      physicalDevice: "present", receiver: "present", controllerConnection: "confirmed", transport: "receiver",
      inputObserved: true, physicalBinding: "unverified", directControl: true, sessionAttached: false, hardwareVerified: false
    },
    physical: { positions: [
      { id: "leftShoulder", kind: "shoulder", presence: "present" },
      { id: "rightShoulder", kind: "shoulder", presence: "present" },
      { id: "leftGrip", kind: "grip", presence: "present" },
      { id: "rightGrip", kind: "grip", presence: "present" },
      { id: "leftTrigger", kind: "trigger", presence: "present" },
      { id: "rightTrigger", kind: "trigger", presence: "present" }
    ] },
    audio: { maxChannels: 6, relation: "independent", positions: [
      { id: "leftShoulder", kind: "shoulder", availability: "available", independent: true, effect: "vibration" },
      { id: "rightShoulder", kind: "shoulder", availability: "available", independent: true, effect: "vibration" },
      { id: "leftGrip", kind: "grip", availability: "available", independent: true, effect: "vibration" },
      { id: "rightGrip", kind: "grip", availability: "available", independent: true, effect: "vibration" },
      { id: "leftTrigger", kind: "trigger", availability: "available", independent: true, effect: "force" },
      { id: "rightTrigger", kind: "trigger", availability: "available", independent: true, effect: "force" }
    ] },
    triggers: { vibration: "none", mechanicalResistance: "supported", sharedTriggers: false, gamePulseCandidate: false, gamePulseEnabled: false, gamePulseDefaultEnabled: false },
    dsp: { nominalShape: "six", enabledOutput: "six" },
    output: { applicationEligible: true, hardwareVerified: false, reason: null },
    native: { input: true, rawM: true, gyro: true, dualSense: true, driver: true }
  }
};
export const demoProfile = {
  audioResponse: "rhythm",
  sourceMode: "custom",
  voiceFilter: "balanced", impactProtection: true,
  shoulder: true, shoulderGain: 42, grip: true, audioGrip: true, gripGain: 52, trigger: true, adaptiveTriggers: true,
  base: 0, kick: 16, start: 3, frequency: 20, sensitivity: 100, shoulderThreshold: 2,
  gripThreshold: 5, triggerThreshold: 14
};

export function hasModeProfile(mode = state.mode) {
  return !!(mode === "dualsense" ? state.dualSense : state.profile);
}

export function activeSession(session = state.session) {
  return !!session && (!["stopped", "error"].includes(session.state) || !!session.workerActive);
}
