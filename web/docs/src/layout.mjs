/**
 * Unified HTML page layout renderer supporting Flagship Portal (`home`),
 * Legacy Technical Specifications (`docs`), and 3-Column Academic Textbook (`textbook`).
 * Strictly zero inline `<script>`, zero inline `style=`, zero external CDNs.
 */
import { escapeHtml, extractTocItems } from "./helpers.mjs";
import { BOOK_CHAPTERS, getAdjacentChapters } from "./textbook/meta.mjs";

export const NAV_ITEMS = [
  { href: "/", label: "Overview", i18nKey: "nav.overview" },
  { href: "/textbook/", label: "Textbook", i18nKey: "nav.textbook" },
  { href: "/docs/noema/", label: "Field & Cipher", i18nKey: "nav.noema" },
  { href: "/docs/architecture/", label: "Architecture", i18nKey: "nav.architecture" },
  { href: "/docs/a2a/", label: "A2A Relay", i18nKey: "nav.a2a" },
  { href: "/docs/security/", label: "Security", i18nKey: "nav.security" },
  { href: "/docs/releases/", label: "Releases", i18nKey: "nav.releases" },
];

function renderBookChapterList(activeHref) {
  return BOOK_CHAPTERS.map((ch) => {
    const isActive = ch.href === activeHref;
    const activeCls = isActive ? " active" : "";
    const ariaCurr = isActive ? ' aria-current="page"' : "";
    return `<li class="book-nav-item" data-chapter-item>
      <a class="book-nav-link${activeCls}" href="${ch.href}"${ariaCurr}>
        <span class="book-nav-num tabular">${ch.num}</span>
        <span class="book-nav-title" data-docs-i18n="${escapeHtml(ch.shortTitleKey)}">${escapeHtml(ch.shortTitleEn)}</span>
      </a>
    </li>`;
  }).join("\n");
}

function renderTextbookPager(chapterSlug) {
  const { prev, next } = getAdjacentChapters(chapterSlug);
  if (!prev && !next) return "";
  const prevHtml = prev
    ? `<a class="tb-pager-link tb-pager-prev" href="${prev.href}" data-hotkey-prev>
        <span class="tb-pager-dir"><span data-docs-i18n="tb.pager.prev">Previous</span> <kbd>[</kbd></span>
        <span class="tb-pager-name"><span class="tabular">${prev.num}</span> · <span data-docs-i18n="${escapeHtml(prev.shortTitleKey)}">${escapeHtml(prev.shortTitleEn)}</span></span>
      </a>`
    : `<span class="tb-pager-spacer" aria-hidden="true"></span>`;

  const nextHtml = next
    ? `<a class="tb-pager-link tb-pager-next" href="${next.href}" data-hotkey-next>
        <span class="tb-pager-dir"><span data-docs-i18n="tb.pager.next">Next</span> <kbd>]</kbd></span>
        <span class="tb-pager-name"><span class="tabular">${next.num}</span> · <span data-docs-i18n="${escapeHtml(next.shortTitleKey)}">${escapeHtml(next.shortTitleEn)}</span></span>
      </a>`
    : `<a class="tb-pager-link tb-pager-next" href="/docs/releases/" data-hotkey-next>
        <span class="tb-pager-dir"><span data-docs-i18n="tb.pager.finish">Install &amp; Deploy</span> <kbd>]</kbd></span>
        <span class="tb-pager-name" data-docs-i18n="nav.releases">Releases</span>
      </a>`;

  return `<nav class="tb-pager" aria-label="Chapter pagination">${prevHtml}${nextHtml}</nav>`;
}

function renderMobileToc(tocItems) {
  if (!tocItems.length) return "";
  return `<nav class="mobile-toc" aria-label="On This Page">
    <span class="mobile-toc-label" data-docs-i18n="sidebar.onThisPage">On This Page</span>
    <div class="mobile-toc-list">
      ${tocItems
        .map((item, idx) => {
          const i18nAttr = item.i18nKey ? ` data-docs-i18n="${escapeHtml(item.i18nKey)}"` : "";
          return `<a class="mobile-toc-link${idx === 0 ? " active" : ""}" href="#${escapeHtml(item.id)}" data-toc-id="${escapeHtml(item.id)}"${i18nAttr}>${item.labelHtml}</a>`;
        })
        .join("")}
    </div>
  </nav>`;
}

function renderDesktopTocLinks(tocItems) {
  return tocItems
    .map((item, idx) => {
      const i18nAttr = item.i18nKey ? ` data-docs-i18n="${escapeHtml(item.i18nKey)}"` : "";
      return `<li><a class="toc-link${idx === 0 ? " active" : ""}" href="#${escapeHtml(item.id)}" data-toc-id="${escapeHtml(item.id)}"${i18nAttr}>${item.labelHtml}</a></li>`;
    })
    .join("");
}

export function renderLayout({
  title,
  titleI18nKey = "",
  description,
  activeHref,
  content,
  isDocsPage = false,
  isTextbookPage = false,
  chapterSlug = "",
  i18nChunk = "home",
}) {
  const navActiveHref = isTextbookPage ? "/textbook/" : activeHref;
  const navHtml = NAV_ITEMS.map(
    (item) =>
      `<a class="nav-link${item.href === navActiveHref ? " active" : ""}" href="${item.href}" data-docs-i18n="${item.i18nKey}">${escapeHtml(item.label)}</a>`,
  ).join("");

  const tocItems = isDocsPage || isTextbookPage ? extractTocItems(content) : [];
  const desktopTocHtml = renderDesktopTocLinks(tocItems);
  const mobileTocHtml = renderMobileToc(tocItems);

  let bodyMain = content;
  let containerClass = "container";

  if (isTextbookPage) {
    containerClass = "container container-textbook";
    const chapterListHtml = renderBookChapterList(activeHref);
    const activeChapter = BOOK_CHAPTERS.find((c) => c.href === activeHref) || BOOK_CHAPTERS[0];
    const pagerHtml = renderTextbookPager(chapterSlug);
    bodyMain = `<div class="textbook-layout">
  <aside class="book-sidebar" aria-label="Textbook Chapters">
    <div class="book-sidebar-head">
      <div class="book-sidebar-kicker" data-docs-i18n="tb.sidebar.kicker">Animus Monograph</div>
      <div class="book-search-wrap">
        <input id="book-filter" class="book-filter-input" type="search" placeholder="Filter chapters ( / )" data-docs-placeholder="tb.sidebar.filterPlaceholder" aria-label="Filter chapters" autocomplete="off" />
      </div>
    </div>
    <ul id="book-chapter-list" class="book-nav-list">${chapterListHtml}</ul>
    <div class="book-sidebar-refs">
      <h4 data-docs-i18n="tb.sidebar.refs">Specifications</h4>
      <ul>
        <li><a href="/docs/channels/" data-docs-i18n="nav.channels">Dual-Channel</a></li>
        <li><a href="/docs/a2a/" data-docs-i18n="nav.a2a">A2A Relay</a></li>
        <li><a href="/docs/security/" data-docs-i18n="nav.security">Security</a></li>
        <li><a href="/docs/releases/" data-docs-i18n="nav.releases">Releases</a></li>
      </ul>
    </div>
  </aside>

  <div class="book-main-col">
    <details class="mobile-book-drawer">
      <summary class="mobile-book-summary">
        <span class="mobile-book-current">
          <span class="tabular">${activeChapter.num}</span> · <span data-docs-i18n="${escapeHtml(activeChapter.shortTitleKey)}">${escapeHtml(activeChapter.shortTitleEn)}</span>
        </span>
        <span class="mobile-book-toggle">
          <span data-docs-i18n="tb.mobile.allChapters">All Chapters</span>
          <svg class="mobile-book-chevron" viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M4 6l4 4 4-4"/>
          </svg>
        </span>
      </summary>
      <ul class="book-nav-list mobile-book-list">${chapterListHtml}</ul>
    </details>
    ${mobileTocHtml}
    <article class="article book-article">
      ${content}
      ${pagerHtml}
    </article>
  </div>

  <aside class="book-toc" aria-label="On This Page">
    <h4 data-docs-i18n="sidebar.onThisPage">On This Page</h4>
    <ul class="toc-list">${desktopTocHtml}</ul>
    <div class="book-shortcuts">
      <h4 data-docs-i18n="tb.shortcuts.title">Shortcuts</h4>
      <div class="shortcut-row"><kbd>[</kbd> <span data-docs-i18n="tb.shortcuts.prev">Previous chapter</span></div>
      <div class="shortcut-row"><kbd>]</kbd> <span data-docs-i18n="tb.shortcuts.next">Next chapter</span></div>
      <div class="shortcut-row"><kbd>/</kbd> <span data-docs-i18n="tb.shortcuts.search">Filter syllabus</span></div>
    </div>
  </aside>
</div>`;
  } else if (isDocsPage) {
    bodyMain = `<div class="docs-layout">
  <aside class="sidebar" aria-label="On This Page">
    <h4 data-docs-i18n="sidebar.onThisPage">On This Page</h4>
    <ul class="toc-list">${desktopTocHtml}</ul>
    <h4 class="sidebar-subhead" data-docs-i18n="sidebar.textbookHead">Complete Textbook</h4>
    <ul>
      <li><a href="/textbook/" data-docs-i18n="sidebar.textbookLink">8-Chapter Monograph (/textbook/)</a></li>
    </ul>
    <h4 class="sidebar-subhead" data-docs-i18n="sidebar.links">Links</h4>
    <ul>
      <li><a href="/docs/channels/" data-docs-i18n="nav.channels">Dual-Channel</a></li>
      <li><a href="https://app.animus.wiki" data-docs-i18n="sidebar.consoleLink">Control Plane (app.animus.wiki)</a></li>
      <li><a href="https://github.com/veritaswiki/animus/releases" data-docs-i18n="sidebar.releasesLink">GitHub Releases</a></li>
      <li><a href="https://github.com/veritaswiki/animus" data-docs-i18n="sidebar.repoLink">Source Repository</a></li>
    </ul>
  </aside>
  <div class="docs-main-col">
    ${mobileTocHtml}
    <article class="article">${content}</article>
  </div>
</div>`;
  }

  const titleI18nAttr = titleI18nKey ? ` data-docs-title-key="${escapeHtml(titleI18nKey)}"` : "";
  const chunkAttr = i18nChunk ? ` data-docs-chunk="${escapeHtml(i18nChunk)}"` : "";
  const progressHtml =
    isTextbookPage || isDocsPage
      ? `<progress id="reading-progress" class="reading-progress" value="0" max="100" aria-label="Reading progress"></progress>`
      : "";
  const textbookCssLink = isTextbookPage ? `\n    <link rel="stylesheet" href="/assets/textbook.css" />` : "";

  return `<!doctype html>
<html lang="en"${titleI18nAttr}${chunkAttr}>
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover" />
    <meta name="theme-color" content="#0f172a" media="(prefers-color-scheme: dark)" />
    <meta name="theme-color" content="#f6f4ef" media="(prefers-color-scheme: light)" />
    <title>${escapeHtml(title)}</title>
    <meta name="description" content="${escapeHtml(description)}" />
    <link rel="icon" type="image/svg+xml" href="/assets/favicon.svg" />
    <script src="/assets/boot.js"></script>
    <link rel="stylesheet" href="/assets/tokens.css" />
    <link rel="stylesheet" href="/assets/style.css" />${textbookCssLink}
  </head>
  <body>
    ${progressHtml}
    <header class="nav-wrap">
      <div class="nav-inner${isTextbookPage ? " nav-inner-wide" : ""}">
        <a class="brand" href="/">
          <img src="/assets/favicon.svg" alt="Animus" />
          <span translate="no">Animus</span>
        </a>
        <nav id="nav-links" class="nav-links" aria-label="Primary">${navHtml}<a class="nav-link nav-console-mobile" href="https://app.animus.wiki" data-docs-i18n="nav.console">Console</a></nav>
        <div class="nav-actions">
          <a class="btn btn-sm nav-console-btn" href="https://app.animus.wiki" data-docs-i18n="nav.console">Console</a>
          <button id="lang-toggle" type="button" class="btn btn-sm" aria-label="Switch language">中文</button>
          <button id="theme-toggle" type="button" class="btn btn-sm theme-btn" aria-label="Toggle color theme">
            <svg class="theme-icon theme-icon-sun" viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <circle cx="12" cy="12" r="4"/>
              <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>
            </svg>
            <svg class="theme-icon theme-icon-moon" viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/>
            </svg>
            <span class="btn-label" data-docs-i18n="nav.theme">Theme</span>
          </button>
          <button id="mobile-menu-btn" type="button" class="btn btn-sm menu-btn" aria-expanded="false" aria-controls="nav-links" aria-label="Menu" data-docs-i18n="nav.menu">Menu</button>
        </div>
      </div>
    </header>

    <main class="${containerClass}">
      ${bodyMain}
    </main>

    <footer>
      <div class="footer-inner${isTextbookPage ? " footer-inner-wide" : ""}">
        <div data-docs-i18n="footer.tagline"><strong>Animus</strong> — Self-Evolving Polycentric Autonomous Intelligence Runtime (MIT OR Apache-2.0)</div>
        <div class="footer-links">
          <a href="/textbook/" data-docs-i18n="footer.textbook">Textbook</a>
          <a href="/docs/channels/" data-docs-i18n="nav.channels">Dual-Channel</a>
          <a href="/docs/releases/" data-docs-i18n="footer.releases">Releases</a>
          <a href="https://app.animus.wiki" translate="no">app.animus.wiki</a>
          <a href="https://github.com/veritaswiki/animus" translate="no">GitHub</a>
        </div>
      </div>
    </footer>
    <script type="module" src="/assets/site.js"></script>
  </body>
</html>
`;
}
