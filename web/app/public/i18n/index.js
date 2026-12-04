/**
 * Dynamic on-demand i18n runtime for Animus Web Console.
 *
 * - English (`en.js`) is bundled synchronously as the zero-latency fallback.
 * - Non-English locales (`zh-CN.js`, plus extensible slots for `ja`/`ko`/`es`)
 *   are loaded lazily via native `await import("./<locale>.js")` strictly on demand.
 */

import { messages as enMessages } from "./en.js";

export const SUPPORTED_LOCALES = Object.freeze(["en", "zh-CN"]);
export const LANGUAGE_PREFERENCES = Object.freeze(["system", "zh-CN", "en"]);

// Extensible dynamic locale chunk registry (`ja`, `ko`, `es` can be plugged in here).
const LOCALE_LOADERS = Object.freeze({
  "zh-CN": () => import("./zh-CN.js"),
});

const loadedCatalogs = new Map([["en", enMessages]]);
const listeners = new Set();

let currentPreference = "system";
let currentLocale = "en";
let activeCatalog = enMessages;

export function resolveEffectiveLocale(preference = currentPreference) {
  if (preference === "zh-CN" || preference === "en") return preference;
  if (typeof navigator !== "undefined" && navigator.language) {
    return String(navigator.language).toLowerCase().startsWith("zh") ? "zh-CN" : "en";
  }
  return "en";
}

export function getLocale() {
  return currentLocale;
}

export function getLanguagePreference() {
  return currentPreference;
}

export function onLocaleChange(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export async function loadLocaleCatalog(locale) {
  if (loadedCatalogs.has(locale)) {
    return loadedCatalogs.get(locale);
  }
  const loader = LOCALE_LOADERS[locale];
  if (!loader) {
    return enMessages;
  }
  try {
    const mod = await loader();
    const dict = mod?.messages || enMessages;
    loadedCatalogs.set(locale, dict);
    return dict;
  } catch {
    return enMessages;
  }
}

export function t(key, params) {
  const raw = activeCatalog[key] ?? enMessages[key] ?? "";
  if (!params || !raw) return raw;
  return raw.replace(/\{([a-zA-Z0-9_]+)\}/g, (_, name) =>
    params[name] !== undefined && params[name] !== null ? String(params[name]) : "",
  );
}

export function formatTaskState(rawState) {
  const s = String(rawState || "").trim();
  switch (s) {
    case "TASK_STATE_WORKING":
      return t("state.working");
    case "TASK_STATE_COMPLETED":
      return t("state.completed");
    case "TASK_STATE_INPUT_REQUIRED":
      return t("state.inputRequired");
    case "TASK_STATE_FAILED":
      return t("state.failed");
    case "TASK_STATE_REJECTED":
      return t("state.rejected");
    case "TASK_STATE_CANCELED":
      return t("state.canceled");
    case "TASK_STATE_SUBMITTED":
      return t("state.submitted");
    default:
      return s.startsWith("TASK_STATE_") ? t("state.working") : s;
  }
}

export function applyI18nToDom(root = typeof document !== "undefined" ? document : null) {
  if (!root || typeof root.querySelectorAll !== "function") return;

  if (typeof document !== "undefined") {
    document.title = t("app.title");
    document.documentElement?.setAttribute("lang", currentLocale);
    document.documentElement?.setAttribute("data-locale", currentLocale);
  }

  for (const node of root.querySelectorAll("[data-i18n]")) {
    const key = node.dataset?.i18n;
    if (key) node.textContent = t(key);
  }
  for (const node of root.querySelectorAll("[data-i18n-placeholder]")) {
    const key = node.dataset?.i18nPlaceholder;
    if (key) node.setAttribute("placeholder", t(key));
  }
  for (const node of root.querySelectorAll("[data-i18n-aria]")) {
    const key = node.dataset?.i18nAria;
    if (key) node.setAttribute("aria-label", t(key));
  }
  for (const node of root.querySelectorAll("[data-i18n-title]")) {
    const key = node.dataset?.i18nTitle;
    if (key) node.setAttribute("title", t(key));
  }
}

export async function setLanguagePreference(preference) {
  const normalized = LANGUAGE_PREFERENCES.includes(preference) ? preference : "system";
  currentPreference = normalized;
  const resolved = resolveEffectiveLocale(normalized);
  const catalog = await loadLocaleCatalog(resolved);
  currentLocale = resolved;
  activeCatalog = catalog;

  applyI18nToDom();
  if (typeof document !== "undefined") {
    document.documentElement?.removeAttribute("data-i18n-loading");
  }

  for (const fn of listeners) {
    try {
      fn(currentLocale, currentPreference);
    } catch {
      // Keep remaining subscribers updated
    }
  }
  return currentLocale;
}
