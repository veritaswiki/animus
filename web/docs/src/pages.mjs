import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createA2aPage, createReleasesPage, createSecurityPage } from "./a2a-security-releases-pages.mjs";
import { createArchitecturePage } from "./architecture-page.mjs";
import { createNoemaPage } from "./noema-page.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));

function readWorkspaceVersion() {
  try {
    const cargoToml = readFileSync(resolve(__dirname, "../../../Cargo.toml"), "utf8");
    const match = cargoToml.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
    if (match?.[1]) return match[1];
  } catch {
    // Fallback if built outside workspace
  }
  return "0.3.0";
}

export const WORKSPACE_VERSION = readWorkspaceVersion();
const RELEASE_TAG = `v${WORKSPACE_VERSION}`;

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function codeBlock(label, code, labelI18nKey = "") {
  const i18nAttr = labelI18nKey ? ` data-docs-i18n="${escapeHtml(labelI18nKey)}"` : "";
  return `<div class="code-wrap">
  <div class="code-bar"><span${i18nAttr}>${escapeHtml(label)}</span><button type="button" class="copy-btn" data-copy-target>Copy</button></div>
  <pre><code>${escapeHtml(code.trim())}</code></pre>
</div>`;
}

function extractTocItems(content) {
  const items = [];
  const h2Re = /<h2\b([^>]*)>([\s\S]*?)<\/h2>/gi;
  let match;
  while ((match = h2Re.exec(content)) !== null) {
    const attrs = match[1] || "";
    const innerHtml = match[2] || "";
    const idMatch = attrs.match(/\bid="([^"]+)"/i);
    if (!idMatch?.[1]) continue;
    const i18nMatch = attrs.match(/\bdata-docs-i18n="([^"]+)"/i);
    const plain = innerHtml.replace(/<[^>]+>/g, "").replace(/\s+/g, " ").trim();
    items.push({
      id: idMatch[1],
      i18nKey: i18nMatch?.[1] || "",
      labelHtml: innerHtml.trim(),
      plainLabel: plain,
    });
  }
  return items;
}

export const NAV_ITEMS = [
  { href: "/", label: "Overview", i18nKey: "nav.overview" },
  { href: "/docs/noema/", label: "NOEMA", i18nKey: "nav.noema" },
  { href: "/docs/architecture/", label: "Architecture", i18nKey: "nav.architecture" },
  { href: "/docs/channels/", label: "Dual-Channel", i18nKey: "nav.channels" },
  { href: "/docs/a2a/", label: "A2A Relay", i18nKey: "nav.a2a" },
  { href: "/docs/security/", label: "Security", i18nKey: "nav.security" },
  { href: "/docs/releases/", label: "Releases", i18nKey: "nav.releases" },
];

export function renderLayout({ title, titleI18nKey = "", description, activeHref, content, isDocsPage = false }) {
  const navHtml = NAV_ITEMS.map(
    (item) =>
      `<a class="nav-link${item.href === activeHref ? " active" : ""}" href="${item.href}" data-docs-i18n="${item.i18nKey}">${escapeHtml(item.label)}</a>`,
  ).join("");

  const tocItems = isDocsPage ? extractTocItems(content) : [];
  const desktopTocHtml = tocItems
    .map((item, idx) => {
      const i18nAttr = item.i18nKey ? ` data-docs-i18n="${escapeHtml(item.i18nKey)}"` : "";
      return `<li><a class="toc-link${idx === 0 ? " active" : ""}" href="#${escapeHtml(item.id)}" data-toc-id="${escapeHtml(item.id)}"${i18nAttr}>${item.labelHtml}</a></li>`;
    })
    .join("");

  const mobileTocHtml = tocItems.length
    ? `<nav class="mobile-toc" aria-label="On This Page">
    <span class="mobile-toc-label" data-docs-i18n="sidebar.onThisPage">On This Page</span>
    <div class="mobile-toc-list">
      ${tocItems
        .map((item, idx) => {
          const i18nAttr = item.i18nKey ? ` data-docs-i18n="${escapeHtml(item.i18nKey)}"` : "";
          return `<a class="mobile-toc-link${idx === 0 ? " active" : ""}" href="#${escapeHtml(item.id)}" data-toc-id="${escapeHtml(item.id)}"${i18nAttr}>${item.labelHtml}</a>`;
        })
        .join("")}
    </div>
  </nav>`
    : "";

  const bodyMain = isDocsPage
    ? `<div class="docs-layout">
  <aside class="sidebar" aria-label="On This Page">
    <h4 data-docs-i18n="sidebar.onThisPage">On This Page</h4>
    <ul class="toc-list">${desktopTocHtml}</ul>
    <h4 class="sidebar-subhead" data-docs-i18n="sidebar.links">Links</h4>
    <ul>
      <li><a href="https://app.animus.wiki" data-docs-i18n="sidebar.consoleLink">Control Plane (app.animus.wiki)</a></li>
      <li><a href="https://github.com/veritaswiki/animus/releases" data-docs-i18n="sidebar.releasesLink">GitHub Releases</a></li>
      <li><a href="https://github.com/veritaswiki/animus" data-docs-i18n="sidebar.repoLink">Source Repository</a></li>
    </ul>
  </aside>
  <div class="docs-main-col">
    ${mobileTocHtml}
    <article class="article">${content}</article>
  </div>
</div>`
    : content;

  const titleI18nAttr = titleI18nKey ? ` data-docs-title-key="${escapeHtml(titleI18nKey)}"` : "";

  return `<!doctype html>
<html lang="en"${titleI18nAttr}>
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>${escapeHtml(title)}</title>
    <meta name="description" content="${escapeHtml(description)}" />
    <link rel="icon" type="image/svg+xml" href="/assets/favicon.svg" />
    <script src="/assets/boot.js"></script>
    <link rel="stylesheet" href="/assets/tokens.css" />
    <link rel="stylesheet" href="/assets/style.css" />
  </head>
  <body>
    <header class="nav-wrap">
      <div class="nav-inner">
        <a class="brand" href="/">
          <img src="/assets/favicon.svg" alt="Animus" />
          <span>Animus</span>
        </a>
        <nav id="nav-links" class="nav-links" aria-label="Primary">${navHtml}<a class="nav-link nav-console-mobile" href="https://app.animus.wiki" data-docs-i18n="nav.console">Relay Console</a></nav>
        <div class="nav-actions">
          <a class="btn btn-sm nav-console-btn" href="https://app.animus.wiki" data-docs-i18n="nav.console">Relay Console</a>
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

    <main class="container">
      ${bodyMain}
    </main>

    <footer>
      <div class="footer-inner">
        <div data-docs-i18n="footer.tagline"><strong>Animus</strong> — Self-Evolving Generative UI &amp; Multi-Harness Agent Runtime (MIT OR Apache-2.0)</div>
        <div>
          <a href="https://github.com/veritaswiki/animus">GitHub</a> ·
          <a href="https://github.com/veritaswiki/animus/releases" data-docs-i18n="footer.releases">Releases</a> ·
          <a href="https://app.animus.wiki">app.animus.wiki</a>
        </div>
      </div>
    </footer>
    <script type="module" src="/assets/site.js"></script>
  </body>
</html>
`;
}

const TOPOLOGY_SVG = `<div class="diagram-box" role="img" aria-label="Animus Multi-Harness Architecture Diagram">
<svg viewBox="0 0 960 316" fill="none" xmlns="http://www.w3.org/2000/svg">
  <defs>
    <marker id="topo-arrow-accent" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--accent)"/>
    </marker>
    <marker id="topo-arrow-muted" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--border-strong)"/>
    </marker>
    <marker id="topo-arrow-warn" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--warn-fg)"/>
    </marker>
    <marker id="topo-arrow-ok" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--ok-fg)"/>
    </marker>
  </defs>

  <rect x="14" y="16" width="216" height="126" rx="14" fill="var(--surface-2)" stroke="var(--border)" stroke-width="1.5"/>
  <text x="30" y="43" fill="var(--accent)" font-size="11.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.portal.kicker">PUBLIC PORTAL</text>
  <text x="30" y="67" fill="var(--text)" font-size="15.5" font-weight="700" font-family="var(--sans)">animus.wiki</text>
  <text x="30" y="92" fill="var(--text-muted)" font-size="12" font-family="var(--sans)" data-docs-i18n="topo.portal.l1">Cloudflare Static Assets</text>
  <text x="30" y="113" fill="var(--text-muted)" font-size="12" font-family="var(--sans)" data-docs-i18n="topo.portal.l2">Docs · Releases · Zero Auth</text>

  <rect x="14" y="162" width="216" height="138" rx="14" fill="var(--surface-2)" stroke="var(--border)" stroke-width="1.5"/>
  <text x="30" y="189" fill="var(--accent-2)" font-size="11.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.clients.kicker">CLIENTS &amp; PEERS</text>
  <text x="30" y="213" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.clients.title">Phone / Desktop / MyGo</text>
  <text x="30" y="236" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.clients.l1">CF Access SSO + 30s WS Ticket</text>
  <text x="30" y="257" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.clients.l2">Standard A2A v1.0 Clients</text>
  <text x="30" y="278" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.clients.l3">JSON-RPC &amp; HTTP+JSON+SSE</text>

  <rect x="276" y="16" width="344" height="284" rx="16" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.8"/>
  <text x="294" y="43" fill="var(--accent)" font-size="11.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.kicker">CLOUDFLARE ZERO TRUST + WORKERS</text>
  <text x="294" y="67" fill="var(--text)" font-size="15.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.title">app.animus.wiki (A2A v1.0.1 Hub)</text>

  <rect x="294" y="86" width="308" height="56" rx="10" fill="var(--surface)" stroke="var(--border)"/>
  <text x="308" y="109" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.c1.title">RegistryDO (SQLite Singleton)</text>
  <text x="308" y="129" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.hub.c1.sub">Ed25519 Keys · Cards · ACL · WS Tickets · Audit</text>

  <rect x="294" y="156" width="308" height="56" rx="10" fill="var(--surface)" stroke="var(--border)"/>
  <text x="308" y="179" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.c2.title">HarnessSessionDO (Per-Harness Shard)</text>
  <text x="308" y="199" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.hub.c2.sub">WS Hibernation · Epoch Fencing · SSE Bridge</text>

  <rect x="294" y="226" width="308" height="56" rx="10" fill="var(--surface)" stroke="var(--border)"/>
  <text x="308" y="249" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.c3.title">Mobile &amp; Desktop SPA + Guarded HITL</text>
  <text x="308" y="269" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.hub.c3.sub">Tier 1 Native Cards · Tier 2 Null-Origin Iframe</text>

  <rect x="658" y="16" width="288" height="132" rx="14" fill="var(--surface-2)" stroke="var(--warn-fg)" stroke-width="1.5"/>
  <text x="674" y="42" fill="var(--warn-fg)" font-size="11.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.dev.kicker">NAT-PRIVATE HOST · CHANNEL: DEV</text>
  <text x="674" y="65" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.dev.title">animus-daemon-dev (Linux)</text>
  <text x="674" y="88" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)">127.0.0.1:17421 · ~/.animus-dev</text>
  <text x="674" y="108" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.dev.l2">ACP Process-Per-Session · Harness²</text>
  <text x="674" y="128" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.dev.l3">0 Public Ports · Outbound WSS Only</text>

  <rect x="658" y="168" width="288" height="132" rx="14" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.5"/>
  <text x="674" y="194" fill="var(--ok-fg)" font-size="11.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.stable.kicker">NAT-PRIVATE HOST · CHANNEL: STABLE</text>
  <text x="674" y="217" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.stable.title">animus-daemon + MyGo App (macOS)</text>
  <text x="674" y="240" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)">127.0.0.1:17420 · ~/.animus</text>
  <text x="674" y="260" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.stable.l2">Signed vX.Y.Z Tags · Atomic Rollback</text>
  <text x="674" y="280" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="topo.stable.l3">0 Public Ports · Outbound WSS Only</text>

  <path d="M230 79H273" stroke="var(--border-strong)" stroke-width="1.75" stroke-dasharray="4 3" marker-end="url(#topo-arrow-muted)"/>
  <path d="M233 231H273" stroke="var(--accent)" stroke-width="2" stroke-dasharray="4 3" marker-start="url(#topo-arrow-accent)" marker-end="url(#topo-arrow-accent)"/>
  <path d="M658 82H623" stroke="var(--warn-fg)" stroke-width="2" marker-end="url(#topo-arrow-warn)"/>
  <text x="640" y="73" fill="var(--warn-fg)" font-size="10" font-weight="700" font-family="var(--mono)" text-anchor="middle">WSS</text>
  <path d="M658 234H623" stroke="var(--ok-fg)" stroke-width="2" marker-end="url(#topo-arrow-ok)"/>
  <text x="640" y="225" fill="var(--ok-fg)" font-size="10" font-weight="700" font-family="var(--mono)" text-anchor="middle">WSS</text>
</svg>
</div>`;

export const PAGES = [
  {
    outPath: "index.html",
    title: "Animus — Self-Evolving Generative UI & Multi-Harness Agent Runtime",
    titleI18nKey: "page.title.home",
    description:
      "Open-source Rust daemon, MyGo GPU desktop shell, Harness² self-evolution, FreeHand context engineering, Antigravity ACP, and Google A2A v1.0.1 relay.",
    activeHref: "/",
    isDocsPage: false,
    content: `
      <section class="hero">
        <span class="hero-kicker" data-docs-i18n="hero.kicker">Open Source · MIT OR Apache-2.0 · ${RELEASE_TAG} · Project NOEMA &amp; A2A v1.0.1</span>
        <h1 data-docs-i18n="hero.h1">Self-Evolving Generative UI &amp; Cross-Host Multi-Agent Mesh Runtime</h1>
        <p class="hero-lead" data-docs-i18n="hero.lead">
          Animus combines a memory-safe <code class="nowrap">#![forbid(unsafe_code)]</code> <strong>Rust</strong> control daemon,
          <strong>Multi-ACP</strong> universal provider routing (Antigravity, Claude Code, Codex, Pi, OpenCode),
          an <strong>AI-Native 4-Layer Cognitive Memory Fabric</strong>, autonomous <strong>4-Layer Gate Self-PR</strong>
          with zero-downtime hot reload, a <strong>MyGo</strong> Zero-CGO native GPU desktop shell, and a zero-port
          <strong>Cloudflare Workers + Durable Objects</strong> mobile &amp; desktop Mesh control plane.
        </p>
        <div class="hero-cta">
          <a class="btn btn-primary" href="/docs/releases/" data-docs-i18n="hero.ctaInstall">Install Latest Release</a>
          <a class="btn" href="/docs/noema/" data-docs-i18n="hero.ctaNoema">Project NOEMA</a>
          <a class="btn" href="/docs/architecture/" data-docs-i18n="hero.ctaArch">Explore Architecture</a>
          <a class="btn" href="https://app.animus.wiki" data-docs-i18n="hero.ctaConsole">Open Mesh Console</a>
        </div>
        <div class="hero-specs">
          <span class="spec-item" data-docs-i18n="hero.spec.acp">Multi-ACP · 6 Providers</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item" data-docs-i18n="hero.spec.a2a">A2A Wire v1.0 (Spec v1.0.1)</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item ch-dev" data-docs-i18n="hero.spec.dev">dev · ~/.animus-dev · :17421</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item ch-stable" data-docs-i18n="hero.spec.stable">stable · ~/.animus · :17420</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item" data-docs-i18n="hero.spec.routeA">Route A Multicall + zstd -19</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item" data-docs-i18n="hero.spec.sha">40-Hex SHA Supply Chain</span>
        </div>
      </section>

      <section class="section">
        <h2 class="section-title" data-docs-i18n="sec.topology">End-to-End Multi-Host Agent Mesh Topology</h2>
        ${TOPOLOGY_SVG}
      </section>

      <section class="section">
        <h2 class="section-title" data-docs-i18n="sec.highlights">Core Architectural Breakthroughs</h2>
        <div class="grid-3">
          <article class="card">
            <h3 data-docs-i18n="card.acp.title">Multi-ACP Universal Engine</h3>
            <p data-docs-i18n="card.acp.desc">Unified ACP session adapter supporting <strong>Antigravity</strong> (strictly enforcing <code>forbid_custom_agent_flag = true</code>), <strong>Claude Code</strong>, <strong>Codex</strong>, <strong>Pi</strong>, <strong>OpenCode</strong>, and custom providers with normalized capability descriptors.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.mesh.title">Cross-Host Multi-Agent Mesh</h3>
            <p data-docs-i18n="card.mesh.desc">Control every connected host and ACP agent from Desktop <strong>MyGo</strong> or mobile (390px) <code>app.animus.wiki</code> via <code>/api/hosts/:hostId/agents</code>, <code>/api/mesh/dispatch</code>, and live <code>prompt</code>/<code>steer</code>/<code>interrupt</code>/<code>fork</code> controls over outbound Hibernation WebSockets.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.memory.title">4-Layer Cognitive Memory Fabric</h3>
            <p data-docs-i18n="card.memory.desc">KV-cache-stable <code>AiMemoryFrame</code> (&le; 3072B prefix invariant), <code>CausalMemoryEdge</code> symptom&rarr;root-cause&rarr;invariant graph, progressive <code>L0/L1/L2</code> skill index, and utility half-life decay with federated promotion.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.selfpr.title">Autonomous Self-PR &amp; Hot Reload</h3>
            <p data-docs-i18n="card.selfpr.desc">Self-critique diagnoses defects, patches in isolated git worktrees, passes all 4 verification gates (<code>privacy_scan</code>, <code>arch_check</code>, <code>unit_and_contract_tests</code>, <code>shadow_replay</code>), requests Guarded HITL approval with <code>diffSha256</code> &amp; <code>Kill Date</code>, and applies zero-downtime <code>/api/v1/hot-reload</code>.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.genui.title">Always-On Tiered GenUI &amp; FreeHand</h3>
            <p data-docs-i18n="card.genui.desc">Tier 1 native <code>CardSchema</code> (7 typed blocks, zero XSS), Tier 2 null-origin sandboxed widgets via <code>UiArtifactRef</code>, and FreeHand <code>working_context.md</code> + <code>context_rollover</code> for long-horizon reliability.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.release.title">Route A Multicall, zstd &amp; Dual-Channel</h3>
            <p data-docs-i18n="card.release.desc">Compact Route A multicall <code>animus</code> (<code>animus-daemon -&gt; animus</code> symlink) + standalone <code>&lt;2ms</code> <code>animus-hook</code>, <code>zstd -19</code> &amp; <code>tar.gz</code> releases with CycloneDX SBOM, and strict physical <code>dev</code>/<code>stable</code> isolation.</p>
          </article>
        </div>
      </section>

      <section class="section">
        <h2 class="section-title" data-docs-i18n="sec.quickstart">Quick Start</h2>
        <div class="grid-2">
          <div class="card">
            <h3 data-docs-i18n="qs.macos.title">macOS Stable Install (Apple Silicon)</h3>
            <p data-docs-i18n="qs.macos.desc">Downloads verified GitHub Release archives, checks <code>SHA256SUMS</code>, preserves <code>Animus.prev.app</code>, and supports one-command atomic rollback.</p>
            ${codeBlock("bash (macOS stable)", `curl -fsSL https://raw.githubusercontent.com/veritaswiki/animus/main/scripts/install-stable-macos.sh -o install-stable-macos.sh
chmod +x install-stable-macos.sh
./install-stable-macos.sh --version ${RELEASE_TAG}
# Instant rollback if needed:
./install-stable-macos.sh --rollback`, "codebar.qsMacos")}
          </div>
          <div class="card">
            <h3 data-docs-i18n="qs.cf.title">Self-Host Docs &amp; A2A Hub on Cloudflare</h3>
            <p data-docs-i18n="qs.cf.desc">Zero personal IDs in the repository. Bind your own domains and Zero Trust Access variables dynamically via <code>scripts/deploy-cf.mjs</code>.</p>
            ${codeBlock("bash (Cloudflare dry-run)", `node scripts/deploy-cf.mjs --target all --dry-run
# Production deploy with custom domains:
ANIMUS_DOCS_DOMAIN=animus.wiki \\
ANIMUS_APP_DOMAIN=app.animus.wiki \\
node scripts/deploy-cf.mjs --target all`, "codebar.qsCf")}
          </div>
        </div>
      </section>
    `,
  },

  createNoemaPage(codeBlock),
  createArchitecturePage(),
  {
    outPath: "docs/channels/index.html",
    title: "Dual-Channel dev / stable Isolation Specification — Animus",
    titleI18nKey: "page.title.channels",
    description:
      "Hard physical separation between Animus dev and stable channels across profile dirs, ACP dirs, sockets, ports, bundle IDs, and release promotion.",
    activeHref: "/docs/channels/",
    isDocsPage: true,
    content: `
      <h1 data-docs-i18n="channels.h1">Dual-Channel Isolation (<code>dev</code> vs <code>stable</code>)</h1>
      <p data-docs-i18n="channels.lead">Animus enforces hard physical boundaries between development verification (<code>dev</code>) and daily-driver production (<code>stable</code>) on the same host. Cross-channel contamination is rejected at startup by <code>ChannelSpec::ensure_isolated</code>.</p>

      <h2 id="isolation-matrix" data-docs-i18n="channels.h2.matrix">Physical Boundary Matrix</h2>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="channels.tbl.dim">Dimension</th>
              <th><span class="ch-label ch-dev">dev</span> <span data-docs-i18n="channels.tbl.devCh">Channel</span></th>
              <th><span class="ch-label ch-stable">stable</span> <span data-docs-i18n="channels.tbl.stableCh">Channel (Default)</span></th>
            </tr>
          </thead>
          <tbody>
            <tr><td data-docs-i18n="channels.r1">Environment Variable</td><td><code>ANIMUS_CHANNEL=dev</code></td><td><code>ANIMUS_CHANNEL=stable</code></td></tr>
            <tr><td data-docs-i18n="channels.r2">Out-of-Repo Profile Root</td><td><code>~/.animus-dev/</code></td><td><code>~/.animus/</code></td></tr>
            <tr><td data-docs-i18n="channels.r3">Config File</td><td><code>~/.animus-dev/config.toml</code></td><td><code>~/.animus/config.toml</code></td></tr>
            <tr><td data-docs-i18n="channels.r4">Relay Ed25519 Private Key</td><td><code>~/.animus-dev/keys/relay-ed25519.key</code> (<code>0600</code>)</td><td><code>~/.animus/keys/relay-ed25519.key</code> (<code>0600</code>)</td></tr>
            <tr><td data-docs-i18n="channels.r5">ACP Isolated Directories</td><td><code>--gemini-dir ~/.animus-dev/gemini</code><br/><code>--app-data-dir antigravity-acp-dev</code></td><td><code>--gemini-dir ~/.animus/gemini</code><br/><code>--app-data-dir antigravity-acp-stable</code></td></tr>
            <tr><td data-docs-i18n="channels.r6">Daemon UDS (<code>0600</code>)</td><td><code>~/.animus-dev/run/animus-daemon.sock</code></td><td><code>~/.animus/run/animus-daemon.sock</code></td></tr>
            <tr><td data-docs-i18n="channels.r7">Local HTTP/2 + SSE Bind</td><td><code>127.0.0.1:17421</code></td><td><code>127.0.0.1:17420</code></td></tr>
            <tr><td data-docs-i18n="channels.r8">macOS Bundle ID / App</td><td><code>wiki.veritas.animus.dev</code> / <code>Animus Dev.app</code></td><td><code>wiki.veritas.animus</code> / <code>Animus.app</code></td></tr>
            <tr><td data-docs-i18n="channels.r9">Linux systemd User Unit</td><td><code>animus-daemon-dev.service</code></td><td><code>animus-daemon.service</code></td></tr>
            <tr><td data-docs-i18n="channels.r10">macOS LaunchAgent Plist</td><td><code>wiki.veritas.animus.dev.daemon.plist</code></td><td><code>wiki.veritas.animus.daemon.plist</code></td></tr>
            <tr><td data-docs-i18n="channels.r11">Installed Binaries</td><td><code>~/.local/bin/animus-daemon-dev</code>, <code>animus-dev</code></td><td><code>~/.local/bin/animus-daemon</code>, <code>animus</code></td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="dev-workflow" data-docs-i18n="channels.h2.dev">Remote Linux <code>dev</code> Channel Workflow</h2>
      <p data-docs-i18n="channels.dev.p1">Use <code>scripts/dev-ctyun.sh</code> on Linux development hosts. The script refuses to run if <code>ANIMUS_CHANNEL</code> is not <code>dev</code> or if <code>ANIMUS_PROFILE_DIR</code> points inside <code>~/.animus</code>.</p>
      ${codeBlock("bash (dev channel)", `./scripts/dev-ctyun.sh env    # Inspect & initialize ~/.animus-dev
./scripts/dev-ctyun.sh check  # Privacy scan + fmt + clippy + cargo test
./scripts/dev-ctyun.sh build  # Install *-dev binaries into ~/.local/bin
./scripts/dev-ctyun.sh run    # Launch animus-daemon --channel dev`, "codebar.devChannel")}

      <h2 id="promotion-policy" data-docs-i18n="channels.h2.promo">One-Way Release Promotion Policy</h2>
      <div class="callout ok">
        <strong data-docs-i18n="channels.callout.title">Strict Stable Redline</strong>
        <span data-docs-i18n="channels.callout.body"><code>stable</code> hosts NEVER pull arbitrary branches, worktrees, or unverified builds. Promotion flows strictly one way: <code>feat/*</code> &rarr; Pull Request &rarr; CI &amp; Privacy Gate &rarr; <code>main</code> &rarr; SemVer Tag <code>vX.Y.Z</code> (verified ancestor of <code>origin/main</code>) &rarr; GitHub Release + <code>SHA256SUMS</code> &rarr; <code>stable</code> upgrade.</span>
      </div>
      <p data-docs-i18n="channels.promo.p1">Remote <code>ops.deploy</code> commands sent through <code>app.animus.wiki</code> enforce this same rule at both the Cloudflare Worker edge and the local daemon.</p>
    `,
  },
  createA2aPage(codeBlock),
  createSecurityPage(codeBlock),
  createReleasesPage(codeBlock, RELEASE_TAG),

  {
    outPath: "404.html",
    title: "Page Not Found — Animus Docs",
    titleI18nKey: "page.title.notfound",
    description: "The requested documentation page could not be found.",
    activeHref: "",
    isDocsPage: false,
    content: `
      <section class="hero hero-centered">
        <span class="hero-kicker" data-docs-i18n="notfound.kicker">404 · Not Found</span>
        <h1 data-docs-i18n="notfound.h1">Documentation Page Not Found</h1>
        <p class="hero-lead hero-lead-centered" data-docs-i18n="notfound.lead">
          The path you requested does not exist on <code>animus.wiki</code>. Jump back to the homepage or browse the technical specifications below.
        </p>
        <div class="hero-cta hero-cta-centered">
          <a class="btn btn-primary" href="/" data-docs-i18n="notfound.home">Return Home</a>
          <a class="btn" href="/docs/noema/" data-docs-i18n="notfound.ctaNoema">NOEMA Architecture</a>
          <a class="btn" href="/docs/architecture/" data-docs-i18n="notfound.ctaArch">System Architecture</a>
          <a class="btn" href="/docs/a2a/" data-docs-i18n="notfound.ctaA2a">A2A v1.0.1 Guide</a>
          <a class="btn" href="/docs/releases/" data-docs-i18n="notfound.ctaReleases">Releases &amp; Install</a>
        </div>
      </section>
    `,
  },
];
