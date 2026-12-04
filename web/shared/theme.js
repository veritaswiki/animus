/**
 * Shared light/dark/system theme controller for `animus.wiki` & `app.animus.wiki`.
 */

export function applyThemeMode(mode) {
  if (typeof document === "undefined") return "system";
  const root = document.documentElement;
  if (mode === "dark" || mode === "light") {
    root.setAttribute("data-theme", mode);
    return mode;
  }
  root.removeAttribute("data-theme");
  return "system";
}

export function resolveEffectiveTheme(mode) {
  if (mode === "dark" || mode === "light") return mode;
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  return "dark";
}

export function initThemeToggle(buttonId, storageKey = "animus-theme") {
  const root = document.documentElement;
  try {
    const saved = localStorage.getItem(storageKey);
    if (saved === "dark" || saved === "light") {
      root.setAttribute("data-theme", saved);
    }
  } catch {
    // Ignore storage access errors in restricted privacy contexts
  }

  const button = document.getElementById(buttonId);
  if (!button) return;

  button.addEventListener("click", () => {
    const current =
      root.getAttribute("data-theme") ||
      (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
    const next = current === "dark" ? "light" : "dark";
    root.setAttribute("data-theme", next);
    try {
      localStorage.setItem(storageKey, next);
    } catch {
      // Ignore storage quota errors
    }
  });
}
