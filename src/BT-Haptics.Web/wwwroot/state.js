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
  suggestGame: false,
  audioProcessesLoading: false,
  audioProcessHint: "播放游戏声音后刷新并选择进程。",
  mode: "audio",
  dirty: new Set(),
  sourceModeUndo: null,
  keepSourceModeUndo: false,
  channelIndex: 0,
  busy: false,
  motorTesting: false
};

export const demoDevice = {
  pid: "5173", input: true, access: "ready", channelCount: 6,
  nativeRhythm: true, nativeButtons: true, linear: false, linearEffects: false, direct: true,
  shoulders: true, forceTriggers: true, details: "演示",
  dsBridge: {
    version: 1, policy: "S6", eligible: true, reason: null,
    shoulders: true, triggerKind: "force", pulseEmulation: false,
    motion: true, isolation: true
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
