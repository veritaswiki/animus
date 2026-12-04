import { initThemeToggle, resolveEffectiveTheme } from "./theme.js";

const THEME_STORAGE_KEY = "animus-docs-theme";
const LANG_KEY = "animus-docs-lang";
const SVG_NS = "http://www.w3.org/2000/svg";

initThemeToggle("theme-toggle", THEME_STORAGE_KEY);

const enOriginals = new Map();
const enPlaceholders = new Map();
const originalTitle = document.title;
let zhCatalog = null;

const CHUNK_LOADERS = {
  home: () => import("./i18n/zh-home.js").then((m) => m.zhHome),
  noema: () => import("./i18n/zh-noema.js").then((m) => m.zhNoema),
  "arch-channels": () => import("./i18n/zh-arch-channels.js").then((m) => m.zhArchChannels),
  "a2a-sec-rel": () => import("./i18n/zh-a2a-sec-rel.js").then((m) => m.zhA2aSecRel),
  "tb-index": () => import("./i18n/zh-tb-index.js").then((m) => m.zhTbIndex),
  "tb-ch01": () => import("./i18n/zh-tb-ch01.js").then((m) => m.zhTbCh01),
  "tb-ch02": () => import("./i18n/zh-tb-ch02.js").then((m) => m.zhTbCh02),
  "tb-ch03": () => import("./i18n/zh-tb-ch03.js").then((m) => m.zhTbCh03),
  "tb-ch04": () => import("./i18n/zh-tb-ch04.js").then((m) => m.zhTbCh04),
  "tb-ch05": () => import("./i18n/zh-tb-ch05.js").then((m) => m.zhTbCh05),
  "tb-ch06": () => import("./i18n/zh-tb-ch06.js").then((m) => m.zhTbCh06),
  "tb-ch07": () => import("./i18n/zh-tb-ch07.js").then((m) => m.zhTbCh07),
  "tb-ch08": () => import("./i18n/zh-tb-ch08.js").then((m) => m.zhTbCh08),
};

async function loadPageZhCatalog() {
  if (zhCatalog) return zhCatalog;
  const chunk = document.documentElement.getAttribute("data-docs-chunk") || "";
  const tasks = [import("./i18n/zh-common.js").then((m) => m.zhCommon)];
  if (chunk === "home" || chunk.startsWith("tb-")) {
    tasks.push(CHUNK_LOADERS["tb-index"]());
  }
  if (chunk && chunk !== "tb-index" && CHUNK_LOADERS[chunk]) {
    tasks.push(CHUNK_LOADERS[chunk]());
  }
  try {
    const dicts = await Promise.all(tasks);
    zhCatalog = Object.assign({}, ...dicts);
  } catch {
    try {
      const mod = await import("./i18n-zh.js");
      zhCatalog = mod.docsZh || {};
    } catch {
      zhCatalog = {};
    }
  }
  return zhCatalog;
}

function captureOriginals() {
  document.querySelectorAll("[data-docs-i18n]").forEach((node) => {
    if (!enOriginals.has(node)) {
      enOriginals.set(
        node,
        Array.from(node.childNodes).map((child) => child.cloneNode(true)),
      );
    }
  });
  document.querySelectorAll("[data-docs-placeholder]").forEach((node) => {
    if (!enPlaceholders.has(node)) {
      enPlaceholders.set(node, node.getAttribute("placeholder") || "");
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
  themeBtn.setAttribute(
    "aria-label",
    isZh
      ? effectiveTheme === "dark"
        ? "当前深色主题，点击切换为浅色"
        : "当前浅色主题，点击切换为深色"
      : effectiveTheme === "dark"
        ? "Dark theme active, switch to light"
        : "Light theme active, switch to dark",
  );
}

async function applyDocsLocale(locale, persist = false) {
  captureOriginals();
  const effective = locale === "zh-CN" ? "zh-CN" : "en";
  if (effective === "zh-CN") {
    await loadPageZhCatalog();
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

  document.querySelectorAll("[data-docs-placeholder]").forEach((node) => {
    const key = node.getAttribute("data-docs-placeholder");
    if (effective === "zh-CN" && key && zhCatalog?.[key]) {
      node.setAttribute("placeholder", zhCatalog[key]);
    } else if (enPlaceholders.has(node)) {
      node.setAttribute("placeholder", enPlaceholders.get(node));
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

/* 2px Real-Time Reading Progress Bar (zero inline styles; updates native <progress>.value) */
const progressBar = document.getElementById("reading-progress");
if (progressBar) {
  let rafPending = false;
  const updateProgress = () => {
    rafPending = false;
    const doc = document.documentElement;
    const scrollable = doc.scrollHeight - doc.clientHeight;
    const pct = scrollable > 0 ? Math.min(100, Math.max(0, (window.scrollY / scrollable) * 100)) : 0;
    progressBar.value = Math.round(pct * 10) / 10;
  };
  const onScroll = () => {
    if (!rafPending) {
      rafPending = true;
      requestAnimationFrame(updateProgress);
    }
  };
  window.addEventListener("scroll", onScroll, { passive: true });
  window.addEventListener("resize", onScroll, { passive: true });
  updateProgress();
}

/* Textbook Chapter Directory Live Search Filter & Keyboard Shortcuts ([ , ] , /) */
const filterInput = document.getElementById("book-filter");
const chapterItems = Array.from(document.querySelectorAll("#book-chapter-list [data-chapter-item]"));
if (filterInput && chapterItems.length > 0) {
  filterInput.addEventListener("input", () => {
    const q = filterInput.value.trim().toLowerCase();
    for (const li of chapterItems) {
      const txt = (li.textContent || "").toLowerCase();
      li.classList.toggle("is-hidden", q.length > 0 && !txt.includes(q));
    }
  });
}

document.addEventListener("keydown", (ev) => {
  if (ev.metaKey || ev.ctrlKey || ev.altKey) return;
  const target = ev.target;
  const isTyping =
    target instanceof HTMLElement &&
    (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);

  if (ev.key === "Escape" && isTyping && target === filterInput) {
    filterInput.value = "";
    filterInput.dispatchEvent(new Event("input"));
    filterInput.blur();
    return;
  }
  if (isTyping) return;

  if (ev.key === "/" && filterInput) {
    ev.preventDefault();
    filterInput.focus();
    filterInput.select();
  } else if (ev.key === "[") {
    const prevLink = document.querySelector("[data-hotkey-prev]");
    if (prevLink instanceof HTMLAnchorElement && prevLink.href) {
      window.location.href = prevLink.href;
    }
  } else if (ev.key === "]") {
    const nextLink = document.querySelector("[data-hotkey-next]");
    if (nextLink instanceof HTMLAnchorElement && nextLink.href) {
      window.location.href = nextLink.href;
    }
  }
});

/* Mobile Navigation Menu */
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
    if (ev.target instanceof Element && ev.target.closest("a")) closeMenu(false);
  });

  document.addEventListener("click", (ev) => {
    if (!navLinks.classList.contains("open")) return;
    const target = ev.target;
    if (target instanceof Node && !navLinks.contains(target) && !menuBtn.contains(target)) {
      closeMenu(false);
    }
  });

  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") closeMenu(true);
  });
}

/* Deterministic On-This-Page TOC Scrollspy + Mobile Horizontal Reveal */
const tocHeadings = Array.from(document.querySelectorAll(".article h2[id]"));
const tocLinks = Array.from(document.querySelectorAll("[data-toc-id]"));
if (tocHeadings.length > 0 && tocLinks.length > 0) {
  let currentTocId = "";
  const mobileTocList = document.querySelector(".mobile-toc-list");

  const setActiveToc = (activeId) => {
    if (!activeId || activeId === currentTocId) return;
    currentTocId = activeId;
    for (const link of tocLinks) {
      const isMatch = link.getAttribute("data-toc-id") === activeId;
      link.classList.toggle("active", isMatch);
      if (isMatch) {
        link.setAttribute("aria-current", "location");
        if (mobileTocList && link.classList.contains("mobile-toc-link")) {
          const relLeft = link.offsetLeft - mobileTocList.offsetLeft;
          const targetLeft = link === mobileTocList.firstElementChild ? 0 : Math.max(0, relLeft - 8);
          mobileTocList.scrollTo({ left: targetLeft, behavior: "smooth" });
        }
      } else {
        link.removeAttribute("aria-current");
      }
    }
  };

  const computeActiveToc = () => {
    if (window.scrollY < 40) return tocHeadings[0].id;
    const doc = document.documentElement;
    if (window.scrollY + window.innerHeight >= doc.scrollHeight - 4) {
      return tocHeadings[tocHeadings.length - 1].id;
    }
    let active = tocHeadings[0].id;
    for (const h of tocHeadings) {
      if (h.getBoundingClientRect().top <= 116) {
        active = h.id;
      } else {
        break;
      }
    }
    return active;
  };

  let tocRafPending = false;
  const syncTocOnScroll = () => {
    if (tocRafPending) return;
    tocRafPending = true;
    requestAnimationFrame(() => {
      tocRafPending = false;
      setActiveToc(computeActiveToc());
    });
  };

  for (const link of tocLinks) {
    link.addEventListener("click", () => {
      const targetId = link.getAttribute("data-toc-id");
      if (targetId) setActiveToc(targetId);
    });
  }

  window.addEventListener("scroll", syncTocOnScroll, { passive: true });
  window.addEventListener("resize", syncTocOnScroll, { passive: true });
  window.addEventListener("hashchange", () => {
    const hashId = window.location.hash ? window.location.hash.slice(1) : "";
    if (hashId && tocHeadings.some((h) => h.id === hashId)) {
      setActiveToc(hashId);
    } else {
      syncTocOnScroll();
    }
  });

  const hashId = window.location.hash ? window.location.hash.slice(1) : "";
  if (hashId && tocHeadings.some((h) => h.id === hashId)) {
    setActiveToc(hashId);
  } else {
    setActiveToc(computeActiveToc());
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
