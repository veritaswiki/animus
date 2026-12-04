/**
 * Early synchronous theme & locale boot script for `animus.wiki` (zero inline script, zero FOUC).
 */
(function docsEarlyBoot() {
  var root = document.documentElement;
  try {
    var theme = localStorage.getItem("animus-docs-theme");
    if (theme === "dark" || theme === "light") {
      root.setAttribute("data-theme", theme);
    }
    var savedLang = localStorage.getItem("animus-docs-lang");
    var lang =
      savedLang === "zh-CN" || savedLang === "en"
        ? savedLang
        : typeof navigator !== "undefined" &&
            navigator.language &&
            String(navigator.language).toLowerCase().indexOf("zh") === 0
          ? "zh-CN"
          : "en";
    root.lang = lang;
    root.setAttribute("data-locale", lang);
  } catch {
    // Ignore restricted storage contexts
  }
})();
