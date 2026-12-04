/**
 * Synchronous early boot script (loaded via `<script src="/boot.js"></script>` in <head>).
 * Prevents theme and locale FOUC before first paint with zero inline scripts (strict CSP).
 */
(function animusEarlyBoot() {
  var root = document.documentElement;
  var raw = null;
  var legacyTheme = null;
  try {
    raw = localStorage.getItem("animus-prefs");
    legacyTheme = localStorage.getItem("animus-theme");
  } catch {
    // Restricted storage environment; keep system defaults
  }

  var prefs = {};
  if (raw) {
    try {
      var parsed = JSON.parse(raw);
      if (parsed && typeof parsed === "object") prefs = parsed;
    } catch {
      // Ignore malformed stored preferences
    }
  }

  var theme = prefs.theme || legacyTheme || "system";
  if (theme === "dark" || theme === "light") {
    root.setAttribute("data-theme", theme);
  } else {
    root.removeAttribute("data-theme");
  }

  var langPref = prefs.language || "system";
  var resolvedLocale = "en";
  if (langPref === "zh-CN" || langPref === "en") {
    resolvedLocale = langPref;
  } else if (typeof navigator !== "undefined" && navigator.language) {
    resolvedLocale = String(navigator.language).toLowerCase().indexOf("zh") === 0 ? "zh-CN" : "en";
  }
  root.lang = resolvedLocale;
  root.setAttribute("data-locale", resolvedLocale);

  var thinking = prefs.thinkingDisplay || "auto_collapse";
  root.setAttribute("data-thinking-display", thinking);

  if (prefs.inspectorVisible === false) {
    root.setAttribute("data-inspector", "hidden");
  } else {
    root.setAttribute("data-inspector", "visible");
  }

  if (resolvedLocale !== "en") {
    root.setAttribute("data-i18n-loading", "1");
    setTimeout(function () {
      root.removeAttribute("data-i18n-loading");
    }, 350);
  }
})();
