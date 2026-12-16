// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { $ } from "./state.js";
import { getApiToken } from "./token.js";
export { getApiToken, setApiToken } from "./token.js";
let toastTimer;
const defaultTimeoutMs = 15000;
const missingTokenMessage = "缺少本地访问令牌，请从托盘菜单重新打开配置页面。";

async function send(path, options, consume) {
  const { signal: callerSignal, timeoutMs = defaultTimeoutMs, ...init } = options || {};
  const token = getApiToken();
  if (!token) throw new Error(missingTokenMessage);
  const method = init.method || "GET";
  const headers = new Headers(init.headers || {});
  headers.set("X-BT-Haptics-Token", token);
  if (method !== "GET") headers.set("X-BT-Haptics-Request", "1");
  if (init.body !== undefined && !headers.has("Content-Type")) headers.set("Content-Type", "application/json");
  const controller = new AbortController();
  let timedOut = false;
  const abortFromCaller = () => controller.abort(callerSignal.reason);
  if (callerSignal) {
    if (callerSignal.aborted) abortFromCaller();
    else callerSignal.addEventListener("abort", abortFromCaller, { once: true });
  }
  const timer = timeoutMs > 0 ? setTimeout(() => { timedOut = true; controller.abort(); }, timeoutMs) : null;
  try {
    const response = await fetch(path, { ...init, headers, signal: controller.signal });
    return await consume(response);
  } catch (error) {
    if (callerSignal?.aborted) throw error;
    if (timedOut) {
      const seconds = timeoutMs >= 1000 ? `${Math.round(timeoutMs / 1000)} 秒` : `${timeoutMs} 毫秒`;
      throw new Error(`本地服务请求超时（${seconds}），请检查服务后重试。`);
    }
    throw error;
  } finally {
    if (timer) clearTimeout(timer);
    if (callerSignal) callerSignal.removeEventListener("abort", abortFromCaller);
  }
}

async function request(path, options = {}, includeETag = false) {
  return send(path, options, async (response) => {
    let data = null;
    const contentType = response.headers.get("content-type") || "";
    if (contentType.includes("application/json")) data = await response.json();
    if (!response.ok) throw Object.assign(new Error(data?.error || `请求失败（${response.status}）`), { status: response.status });
    return includeETag ? { data, tag: response.headers.get("etag") } : data;
  });
}

function downloadName(header) {
  if (!header) return "";
  const encoded = /filename\*=UTF-8''([^;]+)/i.exec(header);
  if (encoded) {
    try { return decodeURIComponent(encoded[1].trim()); } catch { /* Fall back to the plain filename. */ }
  }
  const plain = /filename="?([^";]+)"?/i.exec(header);
  return plain ? plain[1].trim() : "";
}

async function download(path, fallbackName = "download.json") {
  const file = await send(path, { cache: "no-store" }, async (response) => {
    if (!response.ok) {
      let data = null;
      const contentType = response.headers.get("content-type") || "";
      if (contentType.includes("application/json")) data = await response.json().catch(() => null);
      throw Object.assign(new Error(data?.error || `请求失败（${response.status}）`), { status: response.status });
    }
    return { blob: await response.blob(), name: downloadName(response.headers.get("content-disposition")) || fallbackName };
  });
  if (typeof document === "undefined" || typeof globalThis.URL?.createObjectURL !== "function") return file;
  const href = globalThis.URL.createObjectURL(file.blob);
  try {
    const link = document.createElement("a");
    link.href = href;
    link.download = file.name;
    link.hidden = true;
    document.body.append(link);
    link.click();
    link.remove();
  } finally {
    setTimeout(() => globalThis.URL.revokeObjectURL(href), 0);
  }
  return file;
}

function toast(message, error = false) {
  const element = $("toast");
  element.textContent = message;
  element.classList.toggle("error", error);
  element.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => element.classList.remove("show"), 3200);
}

export { request, download }; export { toast };
