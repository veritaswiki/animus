/**
 * Shared light/dark theme controller for `animus.wiki` & `app.animus.wiki`.
 * Correctly reads system `prefers-color-scheme` on first click and persists preference.
 */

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
