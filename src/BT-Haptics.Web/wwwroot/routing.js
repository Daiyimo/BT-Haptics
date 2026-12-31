// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
import { refreshSetupAudio } from "./session-view.js";
import { $ } from "./state.js";

const routes = {
  workspace: { page: "workspace", focus: "deviceTitle" },
  tuning: { page: "workspace", focus: "tuning" },
  "game-detection": { page: "game-detection", focus: "gameDetectionTitle" },
  presets: { page: "presets", focus: "presetsTitle" },
  "gamepad-test": { page: "gamepad-test", focus: "gamepadTestTitle" },
  drivers: { page: "drivers", focus: "driversTitle" }
};

export function setView(basic) {
  $("workspace").classList.toggle("basic", basic);
  $("basicView").setAttribute("aria-pressed", String(basic));
  $("proView").setAttribute("aria-pressed", String(!basic));
}

export function renderRoute(moveFocus = false) {
  const hash = window.location.hash.slice(1);
  const route = Object.hasOwn(routes, hash) ? routes[hash] : routes.workspace;
  for (const page of document.querySelectorAll("[data-page]")) page.hidden = page.id !== route.page;
  for (const link of document.querySelectorAll("[data-nav]")) {
    if (link.dataset.route === route.page) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  document.dispatchEvent(new CustomEvent("bth:route", { detail: route.page }));
  if (route.page === "workspace") refreshSetupAudio();
  if (!moveFocus && !hash) return;
  if (route.focus === "tuning") setView(false);
  const target = $(route.focus);
  if (moveFocus) target.focus({ preventScroll: true });
  requestAnimationFrame(() => {
    if (window.location.hash.slice(1) !== hash) return;
    if (route.focus === "tuning") target.scrollIntoView({ block: "start", behavior: "instant" });
    else window.scrollTo({ top: 0, behavior: "instant" });
  });
}

export function navigateTo(route) {
  const hash = `#${route}`;
  if (window.location.hash !== hash) window.history.pushState(null, "", hash);
  renderRoute(true);
}
