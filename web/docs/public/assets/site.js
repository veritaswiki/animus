import { initThemeToggle, resolveEffectiveTheme } from "./theme.js";

const THEME_STORAGE_KEY = "animus-docs-theme";
const LANG_KEY = "animus-docs-lang";
const SVG_NS = "http://www.w3.org/2000/svg";

initThemeToggle("theme-toggle", THEME_STORAGE_KEY);

const enOriginals = new Map();
const originalTitle = document.title;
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

/**
 * Pure-DOM rich-text inline renderer (strictly DOM APIs only, zero raw HTML parsing).
 * Safely turns backtick code tokens, **bold** spans (including nested code), and newlines
 * into real <code>, <strong>, and <br> elements while preserving SVG <text> compatibility.
 */
function appendInlineTokens(parent, text, allowBold) {
  let i = 0;
  let buf = "";

  const flush = () => {
    if (!buf) return;
    const lines = buf.split("\n");
    for (let k = 0; k < lines.length; k++) {
      if (k > 0) parent.appendChild(document.createElement("br"));
      if (lines[k]) parent.appendChild(document.createTextNode(lines[k]));
    }
    buf = "";
  };

  while (i < text.length) {
    if (text[i] === "`") {
      const end = text.indexOf("`", i + 1);
      if (end > i + 1) {
        flush();
        const codeEl = document.createElement("code");
        codeEl.textContent = text.slice(i + 1, end);
        parent.appendChild(codeEl);
        i = end + 1;
        continue;
      }
    }

    if (allowBold && text[i] === "*" && text[i + 1] === "*") {
      const end = text.indexOf("**", i + 2);
      if (end > i + 2) {
        flush();
        const strongEl = document.createElement("strong");
        appendInlineTokens(strongEl, text.slice(i + 2, end), false);
        parent.appendChild(strongEl);
        i = end + 2;
        continue;
      }
    }

    buf += text[i];
    i++;
  }

  flush();
}

function renderRichText(node, text) {
  if (node.namespaceURI === SVG_NS) {
    node.textContent = text;
    return;
  }
  const frag = document.createDocumentFragment();
  appendInlineTokens(frag, text, true);
  node.replaceChildren(frag);
}

function syncThemeToggleAria() {
  const themeBtn = document.getElementById("theme-toggle");
  if (!themeBtn) return;
  const effectiveTheme = resolveEffectiveTheme(document.documentElement.getAttribute("data-theme"));
  const isZh = document.documentElement.getAttribute("data-locale") === "zh-CN";
  if (isZh) {
    themeBtn.setAttribute(
      "aria-label",
      effectiveTheme === "dark" ? "当前深色主题，点击切换为浅色" : "当前浅色主题，点击切换为深色",
    );
  } else {
    themeBtn.setAttribute(
      "aria-label",
      effectiveTheme === "dark" ? "Dark theme active, switch to light" : "Light theme active, switch to dark",
    );
  }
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

  const titleKey = document.documentElement.getAttribute("data-docs-title-key");
  if (effective === "zh-CN" && titleKey && zhCatalog?.[titleKey]) {
    document.title = zhCatalog[titleKey];
  } else {
    document.title = originalTitle;
  }

  document.querySelectorAll("[data-docs-i18n]").forEach((node) => {
    const key = node.getAttribute("data-docs-i18n");
    if (effective === "zh-CN" && key && zhCatalog?.[key]) {
      renderRichText(node, zhCatalog[key]);
    } else if (enOriginals.has(node)) {
      const frag = document.createDocumentFragment();
      for (const child of enOriginals.get(node)) {
        frag.appendChild(child.cloneNode(true));
      }
      node.replaceChildren(frag);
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

  const menuBtn = document.getElementById("mobile-menu-btn");
  if (menuBtn) {
    menuBtn.setAttribute("aria-label", effective === "zh-CN" ? "打开导航菜单" : "Navigation menu");
  }

  document.querySelectorAll("[data-copy-target]").forEach((btn) => {
    if (btn.textContent === "Copy" || btn.textContent === "复制") {
      btn.textContent = effective === "zh-CN" ? "复制" : "Copy";
    }
  });

  syncThemeToggleAria();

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

const themeBtn = document.getElementById("theme-toggle");
if (themeBtn) {
  themeBtn.addEventListener("click", () => {
    queueMicrotask(syncThemeToggleAria);
  });
}

const initialLocale =
  document.documentElement.getAttribute("data-locale") === "zh-CN" ? "zh-CN" : "en";
void applyDocsLocale(initialLocale, false).finally(() => {
  document.documentElement.removeAttribute("data-docs-i18n-loading");
});

/* Mobile Navigation Menu: toggle, outside-click dismiss, Escape key dismiss, link-click close */
const menuBtn = document.getElementById("mobile-menu-btn");
const navLinks = document.getElementById("nav-links");
if (menuBtn && navLinks) {
  const closeMenu = (restoreFocus = false) => {
    if (!navLinks.classList.contains("open")) return;
    navLinks.classList.remove("open");
    menuBtn.setAttribute("aria-expanded", "false");
    if (restoreFocus) menuBtn.focus();
  };

  menuBtn.addEventListener("click", (ev) => {
    ev.stopPropagation();
    const isOpen = navLinks.classList.toggle("open");
    menuBtn.setAttribute("aria-expanded", String(isOpen));
  });

  navLinks.addEventListener("click", (ev) => {
    if (ev.target instanceof Element && ev.target.closest("a")) {
      closeMenu(false);
    }
  });

  document.addEventListener("click", (ev) => {
    if (!navLinks.classList.contains("open")) return;
    const target = ev.target;
    if (target instanceof Node && !navLinks.contains(target) && !menuBtn.contains(target)) {
      closeMenu(false);
    }
  });

  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") {
      closeMenu(true);
    }
  });
}

/* On-This-Page TOC Scrollspy (Desktop Sidebar + Mobile Jump Bar) */
const tocHeadings = Array.from(document.querySelectorAll(".article h2[id]"));
const tocLinks = Array.from(document.querySelectorAll("[data-toc-id]"));
if (tocHeadings.length > 0 && tocLinks.length > 0) {
  const setActiveToc = (activeId) => {
    for (const link of tocLinks) {
      const isMatch = link.getAttribute("data-toc-id") === activeId;
      link.classList.toggle("active", isMatch);
      if (isMatch) {
        link.setAttribute("aria-current", "location");
      } else {
        link.removeAttribute("aria-current");
      }
    }
  };

  for (const link of tocLinks) {
    link.addEventListener("click", () => {
      const targetId = link.getAttribute("data-toc-id");
      if (targetId) setActiveToc(targetId);
    });
  }

  if (typeof IntersectionObserver === "function") {
    const visible = new Set();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const id = entry.target.getAttribute("id");
          if (!id) continue;
          if (entry.isIntersecting) {
            visible.add(id);
          } else {
            visible.delete(id);
          }
        }
        if (visible.size > 0) {
          const first = tocHeadings.find((h) => visible.has(h.id));
          if (first) setActiveToc(first.id);
        }
      },
      { rootMargin: "-84px 0px -62% 0px", threshold: 0 },
    );
    for (const h of tocHeadings) observer.observe(h);
  }

  const hashId = window.location.hash ? window.location.hash.slice(1) : "";
  if (hashId && tocHeadings.some((h) => h.id === hashId)) {
    setActiveToc(hashId);
  }
}

/* Code Block Copy Buttons */
document.querySelectorAll("[data-copy-target]").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const pre = btn.closest(".code-wrap")?.querySelector("pre");
    if (!pre) return;
    const isZh = document.documentElement.getAttribute("data-locale") === "zh-CN";
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(pre.textContent || "");
      }
      btn.textContent = isZh ? "已复制" : "Copied";
      setTimeout(() => {
        const nowZh = document.documentElement.getAttribute("data-locale") === "zh-CN";
        btn.textContent = nowZh ? "复制" : "Copy";
      }, 1400);
    } catch {
      // Non-fatal in headless contexts
    }
  });
});
