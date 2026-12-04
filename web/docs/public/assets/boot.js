/**
 * Synchronous early theme & locale boot script for `animus.wiki` (zero inline script, zero FOUC).
 * Runs in <head> before first paint: applies saved theme/locale, masks English paint while
 * Chinese hydrates, and modulepreloads ONLY the current page's minimal zh-CN chunks.
 */
(function docsEarlyBoot() {
  var root = document.documentElement;
  try {
    var theme = localStorage.getItem("animus-docs-theme");
    if (theme === "dark" || theme === "light") {
      root.setAttribute("data-theme", theme);
    }

    var savedLang = localStorage.getItem("animus-docs-lang");
    var navLang =
      typeof navigator !== "undefined" &&
      (navigator.language || (Array.isArray(navigator.languages) && navigator.languages[0]))
        ? String(navigator.language || navigator.languages[0]).toLowerCase()
        : "";
    var lang =
      savedLang === "zh-CN" || savedLang === "en"
        ? savedLang
        : navLang.indexOf("zh") === 0
          ? "zh-CN"
          : "en";

    root.lang = lang;
    root.setAttribute("data-locale", lang);

    if (lang === "zh-CN") {
      root.setAttribute("data-docs-i18n-loading", "1");
      setTimeout(function () {
        root.removeAttribute("data-docs-i18n-loading");
      }, 500);

      var chunk = root.getAttribute("data-docs-chunk") || "";
      var preloadFiles = ["/assets/i18n/zh-common.js"];
      if (chunk === "home" || chunk.indexOf("tb-") === 0) {
        preloadFiles.push("/assets/i18n/zh-tb-index.js");
      }
      if (chunk && chunk !== "tb-index" && chunk !== "common") {
        preloadFiles.push("/assets/i18n/zh-" + chunk + ".js");
      }

      var head = document.head || root;
      for (var i = 0; i < preloadFiles.length; i++) {
        var link = document.createElement("link");
        link.rel = "modulepreload";
        link.href = preloadFiles[i];
        head.appendChild(link);
      }
    }
  } catch {
    // Ignore restricted storage contexts
  }
})();
