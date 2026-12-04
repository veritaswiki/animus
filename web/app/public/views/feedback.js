/**
 * Resilient clipboard helper (zero unhandled rejections) and top-level
 * dismissible localized error/status banner renderer.
 */

import { t } from "../i18n/index.js";
import { $ } from "../store.js";

export async function copyTextWithFallback(text, sourceEl = null) {
  const value = String(text || "");
  if (!value) return "empty";

  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(value);
      return "copied";
    }
  } catch {
    // Expected in unfocused/headless contexts; fall back gracefully.
  }

  try {
    if (sourceEl && typeof window !== "undefined" && window.getSelection && document.createRange) {
      const range = document.createRange();
      range.selectNodeContents(sourceEl);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
    }
    if (typeof document.execCommand === "function" && document.execCommand("copy")) {
      return "copied";
    }
  } catch {
    // Keep text selected for manual Ctrl/Cmd+C.
  }

  return "selected";
}

export function hideAppBanner() {
  const banner = $("app-banner");
  if (!banner) return;
  banner.textContent = "";
  banner.classList?.add("hidden");
  banner.classList?.remove("banner-error", "banner-warn");
}

export function showAppBanner({ severity = "error", title, detail, onRetry, onOpenDemo }) {
  const banner = $("app-banner");
  if (!banner) return;
  banner.textContent = "";
  banner.classList?.remove("hidden", "banner-error", "banner-warn");
  banner.classList?.add(severity === "warn" ? "banner-warn" : "banner-error");

  const copy = document.createElement("div");
  copy.className = "app-banner-copy";
  const strong = document.createElement("strong");
  strong.textContent = title || t("banner.netErrorTitle");
  const msg = document.createElement("span");
  msg.textContent = detail || "";
  copy.append(strong, msg);

  const actions = document.createElement("div");
  actions.className = "app-banner-actions";

  if (onRetry) {
    const retryBtn = document.createElement("button");
    retryBtn.type = "button";
    retryBtn.className = "btn btn-sm";
    retryBtn.textContent = t("banner.retry");
    retryBtn.addEventListener("click", () => onRetry());
    actions.appendChild(retryBtn);
  }
  if (onOpenDemo) {
    const demoBtn = document.createElement("button");
    demoBtn.type = "button";
    demoBtn.className = "btn btn-primary btn-sm";
    demoBtn.textContent = t("banner.openDemo");
    demoBtn.addEventListener("click", () => onOpenDemo());
    actions.appendChild(demoBtn);
  }
  const dismissBtn = document.createElement("button");
  dismissBtn.type = "button";
  dismissBtn.className = "btn btn-ghost btn-sm";
  dismissBtn.setAttribute("aria-label", t("banner.dismissAria"));
  dismissBtn.textContent = t("banner.dismiss");
  dismissBtn.addEventListener("click", () => hideAppBanner());
  actions.appendChild(dismissBtn);

  banner.append(copy, actions);
}
