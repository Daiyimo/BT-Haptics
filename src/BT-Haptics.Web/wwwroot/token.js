// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo

// The launcher passes a per-process token in the URL fragment. Keep it out of
// history and logs: store it in sessionStorage, then clean the fragment.
const storageKey = "bth-api-token";
const hashName = "bth-token";
let memoryToken;

function sessionStore() {
  try { return typeof globalThis.sessionStorage === "object" ? globalThis.sessionStorage : null; }
  catch { return null; }
}

export function getApiToken() {
  // A blocked storage write can leave the previous process's token readable.
  if (memoryToken !== undefined) return memoryToken;
  try {
    return sessionStore()?.getItem(storageKey) || "";
  } catch { return ""; }
}

export function setApiToken(token) {
  memoryToken = typeof token === "string" ? token : "";
  const store = sessionStore();
  if (!store) return;
  try {
    if (memoryToken) store.setItem(storageKey, memoryToken);
    else store.removeItem(storageKey);
  } catch { /* Keep the in-memory copy when storage is unavailable. */ }
}

export function captureApiToken() {
  const location = globalThis.location;
  if (typeof location?.hash !== "string" || location.hash.length <= 1) return getApiToken();
  const kept = [];
  let fromHash = "";
  let found = false;
  for (const part of location.hash.slice(1).split("&")) {
    if (part.startsWith(hashName + "=")) {
      found = true;
      if (!fromHash) {
        const raw = part.slice(hashName.length + 1);
        try { fromHash = decodeURIComponent(raw); } catch { fromHash = raw; }
      }
    } else if (part) kept.push(part);
  }
  if (!found) return getApiToken();
  if (fromHash) setApiToken(fromHash);
  try {
    const cleaned = location.pathname + location.search + (kept.length ? "#" + kept.join("&") : "");
    globalThis.history?.replaceState(null, "", cleaned);
  } catch { /* The token is already in hand; a blocked history update is harmless. */ }
  return getApiToken();
}

// Capture at module load, before routing reads the fragment. Node tests import
// this module without a browser; the guards above keep that path inert.
if (typeof globalThis.window !== "undefined") captureApiToken();
