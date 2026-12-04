import { initThemeToggle } from "./theme.js";

initThemeToggle("theme-toggle", "animus-docs-theme");

const LANG_KEY = "animus-docs-lang";
const enOriginals = new Map();
let zhCatalog = null;

function captureOriginals() {
  document.querySelectorAll("[data-docs-i18n]").forEach((node) => {
    if (!enOriginals.has(node)) {
      enOriginals.set(
        node,
        Array.from(node.childNodes).map((child) => child.cloneNode(true)),
      );
    }
  });
}

async function applyDocsLocale(locale, persist = false) {
  captureOriginals();
  const effective = locale === "zh-CN" ? "zh-CN" : "en";
  if (effective === "zh-CN" && !zhCatalog) {
    try {
      const mod = await import("./i18n-zh.js");
      zhCatalog = mod.docsZh || {};
    } catch {
      zhCatalog = {};
    }
  }

  document.documentElement.lang = effective;
  document.documentElement.setAttribute("data-locale", effective);

  document.querySelectorAll("[data-docs-i18n]").forEach((node) => {
    const key = node.dataset.docsI18n;
    if (effective === "zh-CN" && key && zhCatalog?.[key]) {
      node.textContent = zhCatalog[key];
    } else if (enOriginals.has(node)) {
      node.textContent = "";
      for (const child of enOriginals.get(node)) {
        node.appendChild(child.cloneNode(true));
      }
    }
  });

  const langBtn = document.getElementById("lang-toggle");
  if (langBtn) {
    langBtn.textContent = effective === "zh-CN" ? "EN" : "中文";
    langBtn.setAttribute(
      "aria-label",
      effective === "zh-CN" ? "Switch language to English" : "切换界面语言为简体中文",
    );
  }

  document.querySelectorAll("[data-copy-target]").forEach((btn) => {
    if (btn.textContent === "Copy" || btn.textContent === "复制") {
      btn.textContent = effective === "zh-CN" ? "复制" : "Copy";
    }
  });

  if (persist) {
    try {
      localStorage.setItem(LANG_KEY, effective);
    } catch {
      // Ignore storage errors
    }
  }
}

const langBtn = document.getElementById("lang-toggle");
if (langBtn) {
  langBtn.addEventListener("click", () => {
    const cur = document.documentElement.getAttribute("data-locale") === "zh-CN" ? "zh-CN" : "en";
    void applyDocsLocale(cur === "zh-CN" ? "en" : "zh-CN", true);
  });
}

const initialLocale =
  document.documentElement.getAttribute("data-locale") === "zh-CN" ? "zh-CN" : "en";
void applyDocsLocale(initialLocale, false);

const menuBtn = document.getElementById("mobile-menu-btn");
const navLinks = document.getElementById("nav-links");
if (menuBtn && navLinks) {
  menuBtn.addEventListener("click", () => {
    const isOpen = navLinks.classList.toggle("open");
    menuBtn.setAttribute("aria-expanded", String(isOpen));
  });
}

document.querySelectorAll("[data-copy-target]").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const pre = btn.closest(".code-wrap")?.querySelector("pre");
    if (!pre) return;
    const isZh = document.documentElement.getAttribute("data-locale") === "zh-CN";
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(pre.textContent || "");
      }
      const prev = isZh ? "复制" : "Copy";
      btn.textContent = isZh ? "已复制" : "Copied";
      setTimeout(() => {
        btn.textContent = prev;
      }, 1400);
    } catch {
      // Non-fatal in headless contexts
    }
  });
});
