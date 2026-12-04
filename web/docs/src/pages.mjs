import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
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

function codeBlock(label, code) {
  return `<div class="code-wrap">
  <div class="code-bar"><span>${escapeHtml(label)}</span><button type="button" class="copy-btn" data-copy-target>Copy</button></div>
  <pre><code>${escapeHtml(code.trim())}</code></pre>
</div>`;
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

export function renderLayout({ title, description, activeHref, content, isDocsPage = false }) {
  const navHtml = NAV_ITEMS.map(
    (item) =>
      `<a class="nav-link${item.href === activeHref ? " active" : ""}" href="${item.href}" data-docs-i18n="${item.i18nKey}">${escapeHtml(item.label)}</a>`,
  ).join("");

  const sidebarHtml = NAV_ITEMS.map(
    (item) =>
      `<li><a class="${item.href === activeHref ? "active" : ""}" href="${item.href}" data-docs-i18n="${item.i18nKey}">${escapeHtml(item.label)}</a></li>`,
  ).join("");

  const bodyMain = isDocsPage
    ? `<div class="docs-layout">
  <aside class="sidebar" aria-label="Documentation Navigation">
    <h4 data-docs-i18n="sidebar.docs">Documentation</h4>
    <ul>${sidebarHtml}</ul>
    <h4 class="sidebar-subhead" data-docs-i18n="sidebar.links">Links</h4>
    <ul>
      <li><a href="https://app.animus.wiki" data-docs-i18n="sidebar.consoleLink">Control Plane (app.animus.wiki)</a></li>
      <li><a href="https://github.com/veritaswiki/animus/releases" data-docs-i18n="sidebar.releasesLink">GitHub Releases</a></li>
      <li><a href="https://github.com/veritaswiki/animus" data-docs-i18n="sidebar.repoLink">Source Repository</a></li>
    </ul>
  </aside>
  <article class="article">${content}</article>
</div>`
    : content;

  return `<!doctype html>
<html lang="en">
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
          <button id="theme-toggle" type="button" class="btn btn-sm" aria-label="Toggle color theme" data-docs-i18n="nav.theme">Theme</button>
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
<svg viewBox="0 0 920 310" fill="none" xmlns="http://www.w3.org/2000/svg">
  <rect x="12" y="16" width="210" height="122" rx="14" fill="var(--surface-2)" stroke="var(--border)" stroke-width="1.5"/>
  <text x="28" y="44" fill="var(--accent)" font-size="12" font-weight="700" font-family="system-ui">PUBLIC PORTAL</text>
  <text x="28" y="68" fill="var(--text)" font-size="16" font-weight="700" font-family="system-ui">animus.wiki</text>
  <text x="28" y="92" fill="var(--text-muted)" font-size="12" font-family="system-ui">Cloudflare Static Assets</text>
  <text x="28" y="112" fill="var(--text-muted)" font-size="12" font-family="system-ui">Docs · Releases · Zero Auth</text>

  <rect x="264" y="16" width="320" height="278" rx="16" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.8"/>
  <text x="284" y="44" fill="var(--accent)" font-size="12" font-weight="700" font-family="system-ui">CLOUDFLARE ZERO TRUST + WORKERS</text>
  <text x="284" y="68" fill="var(--text)" font-size="17" font-weight="700" font-family="system-ui">app.animus.wiki (A2A v1.0.1 Hub)</text>
  <rect x="284" y="88" width="280" height="54" rx="10" fill="var(--surface)" stroke="var(--border)"/>
  <text x="298" y="111" fill="var(--text)" font-size="13" font-weight="700" font-family="system-ui">RegistryDO (SQLite Singleton)</text>
  <text x="298" y="130" fill="var(--text-muted)" font-size="11.5" font-family="system-ui">Ed25519 Keys · Cards · ACL · WS Tickets · Audit</text>

  <rect x="284" y="156" width="280" height="56" rx="10" fill="var(--surface)" stroke="var(--border)"/>
  <text x="298" y="179" fill="var(--text)" font-size="13" font-weight="700" font-family="system-ui">HarnessSessionDO (Per-Harness Shard)</text>
  <text x="298" y="198" fill="var(--text-muted)" font-size="11.5" font-family="system-ui">WS Hibernation · Epoch Fencing · SSE Bridge</text>

  <rect x="284" y="226" width="280" height="50" rx="10" fill="var(--surface)" stroke="var(--border)"/>
  <text x="298" y="248" fill="var(--text)" font-size="13" font-weight="700" font-family="system-ui">Mobile &amp; Desktop SPA + Guarded HITL</text>
  <text x="298" y="266" fill="var(--text-muted)" font-size="11.5" font-family="system-ui">Tier 1 Native Cards · Tier 2 Null-Origin Iframe</text>

  <rect x="12" y="160" width="210" height="134" rx="14" fill="var(--surface-2)" stroke="var(--border)" stroke-width="1.5"/>
  <text x="28" y="188" fill="var(--accent-2)" font-size="12" font-weight="700" font-family="system-ui">CLIENTS &amp; PEERS</text>
  <text x="28" y="212" fill="var(--text)" font-size="14" font-weight="700" font-family="system-ui">Phone / Desktop / MyGo</text>
  <text x="28" y="234" fill="var(--text-muted)" font-size="12" font-family="system-ui">CF Access SSO + 30s WS Ticket</text>
  <text x="28" y="256" fill="var(--text-muted)" font-size="12" font-family="system-ui">Standard A2A v1.0 Clients</text>
  <text x="28" y="276" fill="var(--text-muted)" font-size="12" font-family="system-ui">JSONRPC &amp; HTTP+JSON+SSE</text>

  <rect x="636" y="16" width="272" height="128" rx="14" fill="var(--surface-2)" stroke="var(--warn-fg)" stroke-width="1.5"/>
  <text x="654" y="42" fill="var(--warn-fg)" font-size="12" font-weight="700" font-family="system-ui">NAT-PRIVATE HOST · CHANNEL: DEV</text>
  <text x="654" y="66" fill="var(--text)" font-size="15" font-weight="700" font-family="system-ui">animus-daemon-dev (Linux)</text>
  <text x="654" y="88" fill="var(--text-muted)" font-size="12" font-family="system-ui">127.0.0.1:17421 · ~/.animus-dev</text>
  <text x="654" y="108" fill="var(--text-muted)" font-size="12" font-family="system-ui">ACP Process-Per-Session · Harness²</text>
  <text x="654" y="128" fill="var(--text-muted)" font-size="12" font-family="system-ui">0 Public Ports · Outbound WSS Only</text>

  <rect x="636" y="166" width="272" height="128" rx="14" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.5"/>
  <text x="654" y="192" fill="var(--ok-fg)" font-size="12" font-weight="700" font-family="system-ui">NAT-PRIVATE HOST · CHANNEL: STABLE</text>
  <text x="654" y="216" fill="var(--text)" font-size="15" font-weight="700" font-family="system-ui">animus-daemon + MyGo App (macOS)</text>
  <text x="654" y="238" fill="var(--text-muted)" font-size="12" font-family="system-ui">127.0.0.1:17420 · ~/.animus</text>
  <text x="654" y="258" fill="var(--text-muted)" font-size="12" font-family="system-ui">Signed vX.Y.Z Tags · Atomic Rollback</text>
  <text x="654" y="278" fill="var(--text-muted)" font-size="12" font-family="system-ui">0 Public Ports · Outbound WSS Only</text>

  <path d="M222 225H264" stroke="var(--accent)" stroke-width="2" stroke-dasharray="4 3"/>
  <path d="M636 80H584" stroke="var(--warn-fg)" stroke-width="2"/>
  <path d="M636 230H584" stroke="var(--ok-fg)" stroke-width="2"/>
</svg>
</div>`;

export const PAGES = [
  {
    outPath: "index.html",
    title: "Animus — Self-Evolving Generative UI & Multi-Harness Agent Runtime",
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
          <span class="spec-item">Multi-ACP · 6 Providers</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item">A2A Wire v1.0 (Spec v1.0.1)</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item ch-dev">dev · ~/.animus-dev · :17421</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item ch-stable">stable · ~/.animus · :17420</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item">Route A Multicall + zstd -19</span>
          <span class="spec-sep" aria-hidden="true">·</span>
          <span class="spec-item">40-Hex SHA Supply Chain</span>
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
./install-stable-macos.sh --rollback`)}
          </div>
          <div class="card">
            <h3 data-docs-i18n="qs.cf.title">Self-Host Docs &amp; A2A Hub on Cloudflare</h3>
            <p data-docs-i18n="qs.cf.desc">Zero personal IDs in the repository. Bind your own domains and Zero Trust Access variables dynamically via <code>scripts/deploy-cf.mjs</code>.</p>
            ${codeBlock("bash (Cloudflare dry-run)", `node scripts/deploy-cf.mjs --target all --dry-run
# Production deploy with custom domains:
ANIMUS_DOCS_DOMAIN=animus.wiki \\
ANIMUS_APP_DOMAIN=app.animus.wiki \\
node scripts/deploy-cf.mjs --target all`)}
          </div>
        </div>
      </section>
    `,
  },

  createNoemaPage(codeBlock),

  {
    outPath: "docs/architecture/index.html",
    title: "Animus Architecture — Harness², FreeHand, MyGo, ACP & A2A v1.0.1",
    description:
      "Deep technical architecture of Animus: Rust daemon, Harness² c1..c8 self-evolution, FreeHand context metering, Dual-Plane MCP, MyGo GPU desktop, and Google A2A v1.0.1.",
    activeHref: "/docs/architecture/",
    isDocsPage: true,
    content: `
      <h1 data-docs-i18n="arch.h1">Animus System Architecture</h1>
      <p data-docs-i18n="arch.lead">Animus separates durable execution, context engineering, native GPU rendering, and remote multi-harness federation into cleanly decoupled planes.</p>

      <h2 data-docs-i18n="arch.h2.harness">1. Harness² Dual-Speed Self-Evolution (<code>c1..c8</code>)</h2>
      <p>Every harness configuration is content-addressed in a CAS gene store partitioned into 8 atomic components following the <strong>Evolution Gravity Descent Law</strong> — deterministic code and hooks first, always-on prompts last:</p>
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead><tr><th>Gene</th><th>Scope</th><th>Priority</th><th>Budget / Invariant</th></tr></thead>
          <tbody>
            <tr><td><code>C7</code> / <code>C8</code></td><td>Deterministic Rust Code Nodes &amp; synchronous lifecycle hooks</td><td>Rank 1 (Highest)</td><td>Zero LLM token tax; hard validators</td></tr>
            <tr><td><code>C6</code></td><td>On-demand progressive skills &amp; playbooks</td><td>Rank 2</td><td>Loaded lazily only when triggered</td></tr>
            <tr><td><code>C5</code></td><td>Control Plane MCP tool surface</td><td>Rank 3</td><td>Hard cap: &le; 2 tools (&lt; 900 tokens)</td></tr>
            <tr><td><code>C1..C4</code></td><td>Role, project rules, output policy, autotrigger index</td><td>Rank 4 (Lowest)</td><td>Hard always-on ceiling &le; 3 KB (3072 bytes)</td></tr>
          </tbody>
        </table>
      </div>
      <ul>
        <li><strong>Fast Loop</strong>: zero-rollout trace capture and execution feedback inside <code>$ANIMUS_PROFILE_DIR/traces/</code>.</li>
        <li><strong>Slow Loop</strong>: opt-in asynchronous worktree shadow replay producing <code>EvolutionProposal</code> patches tagged with <code>AttributionVerdict</code> (<code>attributed</code> / <code>confounded</code> / <code>no_entry</code>). Only causally attributed improvements may write back to long-term memory.</li>
        <li><strong>Blast-Radius Lanes &amp; Pruning</strong>: proposals default to the <code>guarded</code> approval lane, carry an Addy Osmani <code>Kill Date</code>, and trigger automatic pruning when <code>revert_rate &gt; 0.15</code>. Single-unit rework tickets enforce a strict 3-round Hanako circuit breaker feeding structured <code>LearningEdge</code> rules back into DAG splitting.</li>
      </ul>

      <h2 data-docs-i18n="arch.h2.freehand">2. FreeHand Context Engineering</h2>
      <p>To prevent context rot across long sessions, <code>animus-core</code> externalizes working state outside the prompt window:</p>
      <ul>
        <li>Externalized <code>.animus/working_context.md</code> and append-only <code>journal.jsonl</code>.</li>
        <li><code>PreInvocation</code> injects a single-line <code>[animus-meter] turn=N in=... out=... cache_hit=...% ctx=...% rollover=...</code> trailer.</li>
        <li>When utilization approaches the threshold (fallback 500K tokens), the model initiates a clean <code>context_rollover</code> with a structured handoff summary.</li>
      </ul>

      <h2 data-docs-i18n="arch.h2.acp">3. Multi-ACP Universal Engine &amp; Dual-Plane MCP</h2>
      <ul>
        <li><strong>Multi-ACP Provider Matrix</strong>: <code>animus-acp</code> discovers and manages <code>antigravity</code>, <code>claude-code</code>, <code>codex</code>, <code>pi</code>, <code>opencode</code>, and <code>custom</code> providers with explicit <code>AcpProviderCapabilities</code> (<code>streaming</code>, <code>mcpHttp</code>, <code>jsonSchemaOutput</code>, <code>interactiveSteer</code>, <code>forkSession</code>).</li>
        <li><strong>Process-Per-Session Isolation</strong>: <code>animus-acp</code> launches <code>agy</code> with <code>--process-per-session</code>, isolated <code>--gemini-dir</code>, and isolated <code>--app-data-dir</code>, keeping a warm session pool to amortize cold-start latency. Custom <code>--agent</code> flags are strictly forbidden for Antigravity (<code>forbid_custom_agent_flag = true</code>).</li>
        <li><strong>Control Plane MCP (HTTP)</strong>: exposes at most 2 concise tools (<code>animus_render_ui</code>, <code>animus_control</code>) keeping API schema overhead under 900 tokens.</li>
        <li><strong>Data &amp; Long-Tail Plane (<code>animus mcp</code> CLI)</strong>: connects over a <code>0600</code> Unix Domain Socket (<code>animus-mcp.sock</code>) so dozens of external MCP servers incur <strong>0 API tool schema tokens</strong>.</li>
      </ul>

      <h2 data-docs-i18n="arch.h2.memory">4. AI-Native 4-Layer Cognitive Memory Fabric</h2>
      <p>Beyond flat transcripts, v0.2.0 introduces a deterministic 4-layer memory engine backed by <code>/api/v1/memory/{frame,graph,decay}</code>:</p>
      <ol>
        <li><strong>Attention Working Frame (<code>AiMemoryFrame</code>)</strong>: hard-capped at &le; 3072 bytes by default; enforces strict KV-cache prefix ordering (all <code>stablePrefix: true</code> identity &amp; causal invariant slots MUST precede dynamic slots).</li>
        <li><strong>Causal Memory Graph (<code>CausalMemoryEdge</code>)</strong>: stores structured <code>symptom &rarr; rootCause &rarr; invariant &rarr; verification &rarr; blastRadius</code> edges scored by surprise weight, prevented failures, and causal attribution.</li>
        <li><strong>Progressive Skill Index (<code>SkillIndexEntry</code>)</strong>: lazy L0 summary &rarr; L1 outline &rarr; L2 URI loading keeps prompt bloat near zero.</li>
        <li><strong>Utility Half-Life Decay &amp; Federation</strong>: exponential decay (14-day default half-life) prunes stale edges below threshold while preserving pinned invariants and promoting high-utility edges across the Mesh.</li>
      </ol>

      <h2 data-docs-i18n="arch.h2.selfpr">5. Autonomous Self-Critique, 4-Layer Self-PR &amp; Zero-Downtime Hot Reload</h2>
      <p>The v0.2.0 evolution pipeline (<code>/api/v1/evolve/self-improve</code> &amp; <code>/api/v1/hot-reload</code>) closes the self-improvement loop safely:</p>
      <ul>
        <li><strong>Isolated Worktree Patching</strong>: diagnoses recurring failures from transcripts, revert telemetry, and architecture gates, then patches strictly inside an isolated git worktree branch.</li>
        <li><strong>4 Mandatory Verification Layers</strong>: every <code>SelfPrRun</code> must pass <code>privacy_scan</code>, <code>arch_check</code> (11/11 gates), <code>unit_and_contract_tests</code>, and <code>shadow_replay</code> with <code>attributionVerdict = "attributed"</code> before Guarded HITL approval is unlocked.</li>
        <li><strong>Zero-Downtime Hot Reload</strong>: approved genes, rules, and memory indexes reload atomically via <code>POST /api/v1/hot-reload</code> (or <code>POST /api/mesh/hosts/:hostId/hot-reload</code>) without dropping live ACP sessions.</li>
      </ul>

      <h2 data-docs-i18n="arch.h2.genui">6. Always-On Tiered GenUI &amp; MyGo Zero-CGO GPU Desktop Shell</h2>
      <p>Enforced by the synchronous <code>Stop</code> hook in <code>strict_genui</code> mode (with <code>compact</code> and <code>plain</code> modes available):</p>
      <ul>
        <li><strong>Tier 1 (~80–85% of turns)</strong>: typed declarative <code>CardSchema</code> JSON with 7 native primitives — <code>summary</code>, <code>kpi_row</code>, <code>compare_table</code>, <code>diff_approval</code>, <code>dag_status</code>, <code>code_block</code>, and <code>action_bar</code>. Zero arbitrary HTML, zero XSS.</li>
        <li><strong>Tier 2 (~15–20% of turns)</strong>: pre-packaged <code>ui://</code> templates (<code>ui_template</code>) and self-contained offline <code>html_widget</code> micro-apps rendered inside untrusted sandboxes. Raw HTML is <strong>never</strong> persisted in trajectories — history records only <code>UiArtifactRef { ui_artifact_id, summary, content_sha256 }</code>.</li>
        <li><strong>MyGo Zero-CGO Desktop Shell</strong>: native Apple Silicon <code>Animus.app</code> (<code>CGO_ENABLED=0</code>) with embedded <code>Untrusted: true</code> WebView and multi-host Mesh control panel mirroring <code>app.animus.wiki</code>.</li>
      </ul>
    `,
  },

  {
    outPath: "docs/channels/index.html",
    title: "Dual-Channel dev / stable Isolation Specification — Animus",
    description:
      "Hard physical separation between Animus dev and stable channels across profile dirs, ACP dirs, sockets, ports, bundle IDs, and release promotion.",
    activeHref: "/docs/channels/",
    isDocsPage: true,
    content: `
      <h1 data-docs-i18n="channels.h1">Dual-Channel Isolation (<code>dev</code> vs <code>stable</code>)</h1>
      <p data-docs-i18n="channels.lead">Animus enforces hard physical boundaries between development verification (<code>dev</code>) and daily-driver production (<code>stable</code>) on the same host. Cross-channel contamination is rejected at startup by <code>ChannelSpec::ensure_isolated</code>.</p>

      <div class="table-scroll">
        <table>
          <thead><tr><th>Dimension</th><th><span class="ch-label ch-dev">dev</span> Channel</th><th><span class="ch-label ch-stable">stable</span> Channel (Default)</th></tr></thead>
          <tbody>
            <tr><td>Environment Variable</td><td><code>ANIMUS_CHANNEL=dev</code></td><td><code>ANIMUS_CHANNEL=stable</code></td></tr>
            <tr><td>Out-of-Repo Profile Root</td><td><code>~/.animus-dev/</code></td><td><code>~/.animus/</code></td></tr>
            <tr><td>Config File</td><td><code>~/.animus-dev/config.toml</code></td><td><code>~/.animus/config.toml</code></td></tr>
            <tr><td>Relay Ed25519 Private Key</td><td><code>~/.animus-dev/keys/relay-ed25519.key</code> (<code>0600</code>)</td><td><code>~/.animus/keys/relay-ed25519.key</code> (<code>0600</code>)</td></tr>
            <tr><td>ACP Isolated Directories</td><td><code>--gemini-dir ~/.animus-dev/gemini</code><br/><code>--app-data-dir antigravity-acp-dev</code></td><td><code>--gemini-dir ~/.animus/gemini</code><br/><code>--app-data-dir antigravity-acp-stable</code></td></tr>
            <tr><td>Daemon UDS (<code>0600</code>)</td><td><code>~/.animus-dev/run/animus-daemon.sock</code></td><td><code>~/.animus/run/animus-daemon.sock</code></td></tr>
            <tr><td>Local HTTP/2 + SSE Bind</td><td><code>127.0.0.1:17421</code></td><td><code>127.0.0.1:17420</code></td></tr>
            <tr><td>macOS Bundle ID / App</td><td><code>wiki.veritas.animus.dev</code> / <code>Animus Dev.app</code></td><td><code>wiki.veritas.animus</code> / <code>Animus.app</code></td></tr>
            <tr><td>Linux systemd User Unit</td><td><code>animus-daemon-dev.service</code></td><td><code>animus-daemon.service</code></td></tr>
            <tr><td>macOS LaunchAgent Plist</td><td><code>wiki.veritas.animus.dev.daemon.plist</code></td><td><code>wiki.veritas.animus.daemon.plist</code></td></tr>
            <tr><td>Installed Binaries</td><td><code>~/.local/bin/animus-daemon-dev</code>, <code>animus-dev</code></td><td><code>~/.local/bin/animus-daemon</code>, <code>animus</code></td></tr>
          </tbody>
        </table>
      </div>

      <h2 data-docs-i18n="channels.h2.dev">Remote Linux <code>dev</code> Channel Workflow</h2>
      <p>Use <code>scripts/dev-ctyun.sh</code> on Linux development hosts. The script refuses to run if <code>ANIMUS_CHANNEL</code> is not <code>dev</code> or if <code>ANIMUS_PROFILE_DIR</code> points inside <code>~/.animus</code>.</p>
      ${codeBlock("bash (dev channel)", `./scripts/dev-ctyun.sh env    # Inspect & initialize ~/.animus-dev
./scripts/dev-ctyun.sh check  # Privacy scan + fmt + clippy + cargo test
./scripts/dev-ctyun.sh build  # Install *-dev binaries into ~/.local/bin
./scripts/dev-ctyun.sh run    # Launch animus-daemon --channel dev`)}

      <h2 data-docs-i18n="channels.h2.promo">One-Way Release Promotion Policy</h2>
      <div class="callout ok">
        <strong>Strict Stable Redline</strong>
        <code>stable</code> hosts NEVER pull arbitrary branches, worktrees, or unverified builds. Promotion flows strictly one way:
        <code>feat/*</code> &rarr; Pull Request &rarr; CI &amp; Privacy Gate &rarr; <code>main</code> &rarr; SemVer Tag <code>vX.Y.Z</code> (verified ancestor of <code>origin/main</code>) &rarr; GitHub Release + <code>SHA256SUMS</code> &rarr; <code>stable</code> upgrade.
      </div>
      <p>Remote <code>ops.deploy</code> commands sent through <code>app.animus.wiki</code> enforce this same rule at both the Cloudflare Worker edge and the local daemon.</p>
    `,
  },

  {
    outPath: "docs/a2a/index.html",
    title: "Google A2A v1.0.1 & Self-Hosting app.animus.wiki — Animus",
    description:
      "Complete Google A2A v1.0.1 protocol compliance, Cloudflare Workers + SQLite Durable Objects Hibernation architecture, and Cloudflare Zero Trust deployment guide.",
    activeHref: "/docs/a2a/",
    isDocsPage: true,
    content: `
      <h1 data-docs-i18n="a2a.h1">Google A2A <code>v1.0.1</code> &amp; Self-Hosting <code>app.animus.wiki</code></h1>
      <p data-docs-i18n="a2a.lead">Animus implements the stable <strong>Google A2A <code>v1.0.1</code></strong> specification (wire header <code>A2A-Version: 1.0</code>, ProtoJSON ADR-001) across both its Rust protocol crate and the Cloudflare Workers Relay Hub.</p>

      <h2 data-docs-i18n="a2a.h2.wire">1. A2A <code>v1.0.1</code> Wire Protocol Endpoints</h2>
      <div class="table-scroll">
        <table>
          <thead><tr><th>Operation</th><th>JSON-RPC 2.0 (<code>POST /a2a/:id</code>)</th><th>HTTP+JSON+SSE (<code>/a2a/:id/...</code>)</th></tr></thead>
          <tbody>
            <tr><td>Hub / Harness Discovery</td><td>—</td><td><code>GET /.well-known/agent-card.json</code><br/><code>GET /a2a/:id/.well-known/agent-card.json</code></td></tr>
            <tr><td>Send Message</td><td><code>SendMessage</code></td><td><code>POST /message:send</code></td></tr>
            <tr><td>Streaming Message</td><td><code>SendStreamingMessage</code> (SSE)</td><td><code>POST /message:stream</code> (SSE)</td></tr>
            <tr><td>Get / List Tasks</td><td><code>GetTask</code> / <code>ListTasks</code></td><td><code>GET /tasks/:taskId</code> / <code>GET /tasks</code></td></tr>
            <tr><td>Cancel Task</td><td><code>CancelTask</code></td><td><code>POST /tasks/:taskId:cancel</code></td></tr>
            <tr><td>Resubscribe Stream</td><td><code>SubscribeToTask</code> (SSE)</td><td><code>GET</code> or <code>POST</code> <code>/tasks/:taskId:subscribe</code></td></tr>
            <tr><td>Extended Agent Card</td><td><code>GetExtendedAgentCard</code></td><td><code>GET /extendedAgentCard</code></td></tr>
          </tbody>
        </table>
      </div>
      <div class="callout">
        <strong>Strict v1.0.1 Compliance (No Legacy v0.3)</strong>
        All payloads use flat <code>Part</code> (<code>text</code> | <code>raw</code> | <code>url</code> | <code>data</code>, zero <code>kind</code> field), <code>SCREAMING_SNAKE_CASE</code> enums (<code>TASK_STATE_*</code>, <code>ROLE_*</code>), outer-key <code>StreamResponse</code> (<code>task</code> | <code>message</code> | <code>statusUpdate</code> | <code>artifactUpdate</code>, no <code>final</code> or <code>index</code>), and <code>application/a2a+json</code> with <code>google.rpc.ErrorInfo</code> details.
      </div>

      <h2 data-docs-i18n="a2a.h2.mesh">2. Cross-Host Multi-Agent Mesh Control Endpoints (v0.2.0)</h2>
      <p>In addition to standard A2A v1.0.1 endpoints, <code>app.animus.wiki</code> exposes real-time multi-host ACP discovery and session control guarded by Cloudflare Access / Ed25519 Peer JWT + ACL, Epoch Fencing, RFC 9457 <code>application/problem+json</code> errors, and W3C <code>traceparent</code> tracing:</p>
      <div class="table-scroll">
        <table>
          <thead><tr><th>Endpoint</th><th>Purpose</th></tr></thead>
          <tbody>
            <tr><td><code>GET /api/hosts</code> (<code>/api/v1/mesh/hosts</code>)</td><td>List all enrolled Mesh hosts, online status, and discovered ACP agents</td></tr>
            <tr><td><code>GET /api/hosts/:hostId/agents</code></td><td>Return all discovered ACP agents (<code>MeshAgentDescriptor[]</code>) on a specific host</td></tr>
            <tr><td><code>POST /api/mesh/dispatch</code></td><td>Dispatch <code>prompt</code>, <code>steer</code>, <code>interrupt</code>, <code>fork</code>, <code>attach</code>, or <code>cancel</code> via <code>HarnessSessionDO</code></td></tr>
            <tr><td><code>POST /api/mesh/sessions/:hostId/:sessionId/:action</code></td><td>Directly steer, interrupt, or fork an active remote ACP agent session</td></tr>
            <tr><td><code>POST /api/mesh/hosts/:hostId/hot-reload</code></td><td>Human-only zero-downtime config/gene/memory hot reload on a remote host</td></tr>
          </tbody>
        </table>
      </div>

      <h2 data-docs-i18n="a2a.h2.nat">3. Zero-Port NAT Traversal via WebSocket Hibernation</h2>
      <p>NAT-private daemons initiate an outbound TLS 1.3 WebSocket to <code>wss://app.animus.wiki/relay/v1/connect</code> (binding URI <code>https://animus.wiki/bindings/relay-ws/v1</code>):</p>
      <ul>
        <li><strong>Zero Idle Cost</strong>: <code>RegistryDO</code> and <code>HarnessSessionDO</code> register <code>setWebSocketAutoResponse("ping", "pong")</code>. Daemons send plain <code>"ping"</code> every 25s; Cloudflare's edge replies <code>"pong"</code> without waking the Durable Object.</li>
        <li><strong>Epoch Fencing</strong>: reconnecting daemons authenticate via Ed25519 challenge-response and RFC 8785 JCS + RFC 7515 JWS signed <code>AgentCard</code>; superseded sockets are evicted with close code <code>4001</code>.</li>
        <li><strong>&lt;1 KB Attachment Budget</strong>: hibernation state attachments stay strictly under 1 KB; task stream buffers (200 frames / 15 min) and pending approvals persist in SQLite DO storage.</li>
      </ul>

      <h2 data-docs-i18n="a2a.h2.selfhost">4. Self-Hosting &amp; Cloudflare Zero Trust Deployment</h2>
      <p>The repository ships clean, zero-personal-config <code>wrangler.jsonc</code> templates in <code>web/docs/</code> and <code>web/app/</code>. All account IDs, custom domains, and Access parameters are injected dynamically at deploy time via <code>scripts/deploy-cf.mjs</code> into a transient gitignored <code>.wrangler.deploy.jsonc</code>.</p>

      <h3>Required GitHub Actions Secrets &amp; Variables</h3>
      <div class="table-scroll">
        <table>
          <thead><tr><th>Name</th><th>Kind</th><th>Purpose</th></tr></thead>
          <tbody>
            <tr><td><code>CLOUDFLARE_API_TOKEN</code></td><td>Secret</td><td>Scoped token: Workers Scripts:Edit, Workers Routes:Edit, Zone:Read</td></tr>
            <tr><td><code>CLOUDFLARE_ACCOUNT_ID</code></td><td>Secret</td><td>Target Cloudflare Account ID</td></tr>
            <tr><td><code>ANIMUS_HUB_SIGNING_KEY_PKCS8</code></td><td>Secret</td><td>Base64 PKCS#8 Ed25519 private key (<code>EdDSA</code>) for Guarded Approval Attestations</td></tr>
            <tr><td><code>CF_ACCESS_TEAM_DOMAIN</code></td><td>Secret / Var</td><td>Zero Trust team URL, e.g. <code>https://your-team.cloudflareaccess.com</code></td></tr>
            <tr><td><code>CF_ACCESS_AUD</code></td><td>Secret / Var</td><td>Cloudflare Access Application Audience (AUD) tag</td></tr>
            <tr><td><code>ANIMUS_DOCS_DOMAIN</code> / <code>ANIMUS_APP_DOMAIN</code></td><td>Var</td><td>Custom domains (e.g. <code>animus.wiki</code> / <code>app.animus.wiki</code>); optional (defaults to <code>*.workers.dev</code>)</td></tr>
          </tbody>
        </table>
      </div>

      ${codeBlock("bash (generate Hub PKCS#8 key & dry-run deploy)", `# 1. Generate a Hub PKCS#8 Ed25519 signing key locally (never commit!)
openssl genpkey -algorithm ED25519 | openssl pkcs8 -topk8 -nocrypt -outform DER | base64 | tr -d '\\n'

# 2. Validate both Workers bundles offline (zero cloud changes)
node scripts/deploy-cf.mjs --target all --dry-run

# 3. Deploy with custom domains and Cloudflare Access bindings
export CLOUDFLARE_API_TOKEN="<your-token>"
export CLOUDFLARE_ACCOUNT_ID="<your-account-id>"
export CF_ACCESS_TEAM_DOMAIN="https://your-team.cloudflareaccess.com"
export CF_ACCESS_AUD="<your-access-aud>"
node scripts/deploy-cf.mjs --target all --docs-domain animus.wiki --app-domain app.animus.wiki`)}

      <h3>Cloudflare Zero Trust Access Modes</h3>
      <ul>
        <li><strong>Mode A (Private Fleet — Recommended)</strong>: protect <code>app.animus.wiki/*</code> with Cloudflare Access. Allow humans via Passkey / GitHub / OTP, and allow enrolled daemons via per-host Service Tokens (<code>CF-Access-Client-Id</code> + <code>CF-Access-Client-Secret</code>). Unauthenticated traffic never invokes the Worker.</li>
        <li><strong>Mode B (Federated A2A)</strong>: protect <code>/api/*</code> and the SPA with Cloudflare Access, bypass Access on <code>/a2a/*</code> and <code>/relay/v1/connect</code> with Cloudflare WAF rate limits, and rely on Layer 2 Ed25519 signatures + <code>b256</code> body digests + <code>jti</code> anti-replay.</li>
      </ul>

      <h3>Pairing a Daemon Behind NAT</h3>
      ${codeBlock("bash (one-time 5-minute enrollment)", `# In app.animus.wiki click "+ Pair", choose dev/stable, then run on the host:
animus relay enroll --hub https://app.animus.wiki --channel dev --token <one-time-token>`)}
    `,
  },

  {
    outPath: "docs/security/index.html",
    title: "Security & Varlock Credential Proxy Model — Animus",
    description:
      "Animus defense-in-depth: Varlock placeholder credential proxying, SCRUB_ENV, five-layer Cloudflare relay security, Tier 2 null-origin sandboxing, and three-gate anti-leakage.",
    activeHref: "/docs/security/",
    isDocsPage: true,
    content: `
      <h1 data-docs-i18n="sec.h1">Security Architecture &amp; Varlock Credential Model</h1>
      <p data-docs-i18n="sec.lead">Animus is built under a strict <strong>defense-in-depth and mutual non-trust</strong> model: no single compromised component — LLM prompt, untrusted UI widget, or even relay edge token — can silently exfiltrate credentials or execute unapproved production mutations.</p>

      <h2 data-docs-i18n="sec.h2.varlock">1. Varlock Placeholder Credential Proxy (<code>@secret:&lt;name&gt;</code>)</h2>
      <p>Agent child processes and ACP sessions never receive raw API keys or service tokens in their environment:</p>
      <ul>
        <li><strong><code>SCRUB_ENV</code></strong>: every spawned subprocess inherits a minimal allowlisted environment stripped of ambient cloud tokens, SSH agents, and secrets.</li>
        <li><strong>Placeholder Substitution</strong>: outbound tool and relay configurations reference opaque placeholders such as <code>@secret:animus_relay_token</code>.</li>
        <li><strong>Route-Scoped Injection</strong>: the Varlock proxy resolves placeholders only when an outbound request matches an explicit <code>(domain, path_prefix, methods)</code> policy entry configured out-of-repo in <code>~/.animus/config.toml</code>.</li>
        <li><strong>Response Scrubbing</strong>: any echoed secret values are redacted before tool outputs return to the model trajectory.</li>
      </ul>
      ${codeBlock("toml (~/.animus/config.toml — out-of-repo)", `[security.varlock]
enabled = true
placeholder_prefix = "@secret:"
scrub_env = true

[[security.varlock.allowed_routes]]
secret_name = "animus_relay_token"
domain = "app.animus.wiki"
path_prefix = "/relay/"
methods = ["GET", "POST"]`)}

      <h2 data-docs-i18n="sec.h2.relay">2. Five-Layer Cloudflare Relay Security</h2>
      <ol>
        <li><strong>Layer 1 — Edge Zero Trust Access JWKS</strong>: Worker verifies <code>Cf-Access-Jwt-Assertion</code> / <code>CF_Authorization</code> signatures (<code>RS256</code>/<code>ES256</code>/<code>EdDSA</code>), <code>iss</code>, <code>aud</code>, <code>exp</code>, and <code>nbf</code> via Access JWKS. Human identities (<code>sub</code>) and Service Tokens (<code>common_name</code>) are strictly separated — Service Tokens can never approve Guarded diffs. <code>ANIMUS_DEV_UNSAFE_NO_AUTH</code> is permanently ignored in production.</li>
        <li><strong>Layer 2 — Device Ed25519 &amp; 30s WS Tickets</strong>: Daemons authenticate with domain-separated Ed25519 challenge signatures and JWS-signed AgentCards. Peer Harness A2A calls require 60s Ed25519 JWTs binding body SHA-256 (<code>b256</code>) and single-use <code>jti</code> replay protection, plus default-deny ACL (<code>ops-control</code> permanently forbidden for peers). Browser WebSockets exchange human sessions for 30s single-use tickets passed solely in <code>Sec-WebSocket-Protocol</code> (never URL query params).</li>
        <li><strong>Layer 3 — Cryptographic Guarded Approval Closure</strong>: Approving a <code>TASK_STATE_INPUT_REQUIRED</code> diff requires a human session (fresh within 15 min on <code>stable</code>) and produces a Hub PKCS#8 signature binding <code>{approvalId, taskId, diffSha256, decision, approverSub, nonce}</code>, verified locally by the daemon against its pinned Hub public key.</li>
        <li><strong>Layer 4 — Tier 2 Null-Origin Iframe Sandbox</strong>: HTML widgets render exclusively inside <code>&lt;iframe sandbox="allow-scripts" referrerpolicy="no-referrer" srcdoc="..."&gt;</code> (strictly omitting <code>allow-same-origin</code>) with injected CSP <code>default-src 'none'; connect-src 'none'; form-action 'none'</code>. Static hygiene rejects <code>100vh</code>, <code>h-screen</code>, <code>allow-same-origin</code>, and <code>http(s)://</code> URLs.</li>
        <li><strong>Layer 5 — Transport, SSRF &amp; Redacted Logging</strong>: Enforces HSTS, <code>X-Frame-Options: DENY</code>, strict SPA CSP, outbound webhook SSRF blocking (rejecting HTTP, <code>127.0.0.0/8</code>, RFC1918, <code>100.64.0.0/10</code> CGNAT/Tailscale, <code>169.254.0.0/16</code>, <code>::1</code>, <code>fc00::/7</code>), and automatic secret redaction in structured logs.</li>
      </ol>

      <h2 data-docs-i18n="sec.h2.gates">3. Three-Gate Public Repository Anti-Leakage &amp; Supply-Chain Hardening</h2>
      <p>Personal profiles, traces, and credentials stay strictly outside the git tree (<code>ANIMUS_PROFILE_DIR</code>) and are enforced by <code>.gitignore</code>, <code>.githooks/pre-commit</code>, CI running <code>./scripts/privacy-scan.sh --all</code>, and 11 enforceable architecture gates in <code>./scripts/arch-check.sh</code>:</p>
      <ul>
        <li><strong>Memory Safety (Gate 9)</strong>: every Rust crate library and binary entrypoint mandates <code>#![forbid(unsafe_code)]</code> with zero <code>unsafe</code> blocks or functions.</li>
        <li><strong>Contract Integrity (Gate 10)</strong>: validates <code>contracts/openapi/animus-daemon.openapi.yaml</code>, all <code>contracts/schemas/*.schema.json</code> files, and cross-language v0.2.0 / v0.3.0 golden fixtures on every PR.</li>
        <li><strong>GitHub Actions SHA Pinning (Gate 11)</strong>: every external <code>uses:</code> in <code>.github/workflows/*.yml</code> is pinned to a verified 40-character hexadecimal commit SHA to prevent mutable tag hijacking, and every Release publishes a CycloneDX JSON SBOM covered by <code>SHA256SUMS</code>.</li>
      </ul>
    `,
  },

  {
    outPath: "docs/releases/index.html",
    title: "Releases, Install & Atomic Rollback — Animus",
    description:
      "Download verified GitHub Releases for macOS Apple Silicon and Linux (x86_64 / aarch64), verify SHA256SUMS, and perform instant atomic rollback.",
    activeHref: "/docs/releases/",
    isDocsPage: true,
    content: `
      <h1 data-docs-i18n="rel.h1">Releases, Installation &amp; Atomic Rollback</h1>
      <p data-docs-i18n="rel.lead">Official <code>stable</code> binaries and macOS app bundles are built exclusively from <code>main</code>-ancestor SemVer tags (<code>vX.Y.Z</code>) and published with <code>SHA256SUMS</code> on GitHub Releases.</p>

      <div class="hero-cta release-cta">
        <a class="btn btn-primary" href="https://github.com/veritaswiki/animus/releases" data-docs-i18n="rel.ctaBrowse">Browse GitHub Releases</a>
        <a class="btn" href="https://github.com/veritaswiki/animus/releases/latest" data-docs-i18n="rel.ctaLatest">Latest Stable Release</a>
      </div>

      <h2 data-docs-i18n="rel.h2.artifacts">Published Release Artifacts (Route A Multicall + <code>zstd -19</code> + CycloneDX SBOM)</h2>
      <p>Releases ship compact <strong>Route A Multicall</strong> archives (<code>animus</code> + relative symlink <code>animus-daemon -&gt; animus</code> + standalone <code>&lt;2ms</code> zero-async <code>animus-hook</code>) compressed in both ultra-compact <code>zstd -19</code> (<code>.tar.zst</code>) and ubiquitous <code>.tar.gz</code> formats, plus a CycloneDX 1.5 JSON SBOM — all verified by <code>SHA256SUMS</code>.</p>
      <div class="table-scroll">
        <table>
          <thead><tr><th>Platform</th><th>Archives (<code>.tar.zst</code> &amp; <code>.tar.gz</code>)</th><th>Contents</th></tr></thead>
          <tbody>
            <tr><td>macOS Apple Silicon (<code>darwin/arm64</code>)</td><td><code>Animus-vX.Y.Z-darwin-arm64.tar.zst</code> / <code>.tar.gz</code></td><td>MyGo native GPU <code>Animus.app</code> (<code>wiki.veritas.animus</code>, verified with <code>codesign --verify --deep --strict</code>)</td></tr>
            <tr><td>macOS Apple Silicon CLI/Daemon</td><td><code>animus-vX.Y.Z-aarch64-apple-darwin.tar.zst</code> / <code>.tar.gz</code></td><td>Route A <code>animus</code>, <code>animus-daemon -&gt; animus</code>, standalone <code>animus-hook</code></td></tr>
            <tr><td>Linux x86_64</td><td><code>animus-vX.Y.Z-x86_64-unknown-linux-gnu.tar.zst</code> / <code>.tar.gz</code></td><td>Route A <code>animus</code>, <code>animus-daemon -&gt; animus</code>, standalone <code>animus-hook</code></td></tr>
            <tr><td>Linux aarch64</td><td><code>animus-vX.Y.Z-aarch64-unknown-linux-gnu.tar.zst</code> / <code>.tar.gz</code></td><td>Route A <code>animus</code>, <code>animus-daemon -&gt; animus</code>, standalone <code>animus-hook</code></td></tr>
            <tr><td>SBOM &amp; Checksums</td><td><code>animus-vX.Y.Z-sbom.cdx.json</code> &amp; <code>SHA256SUMS</code></td><td>CycloneDX 1.5 component inventory + SHA-256 digests covering every asset</td></tr>
          </tbody>
        </table>
      </div>

      <h2 data-docs-i18n="rel.h2.macos">macOS Apple Silicon — One-Command Install &amp; Rollback</h2>
      <p><code>scripts/install-stable-macos.sh</code> targets strictly the <code>stable</code> channel (<code>/Applications/Animus.app</code> &amp; <code>$HOME/.animus/</code>), prefers <code>.tar.zst</code> when <code>zstd</code> is available (seamlessly falling back to <code>.tar.gz</code>), verifies <code>SHA256SUMS</code> and <code>codesign --verify --deep --strict</code>, supports Route A Multicall symlinks (<code>animus-daemon -&gt; animus</code>), backs up <code>config.toml</code> and previous binaries under <code>$HOME/.animus/backups/</code>, and preserves <code>/Applications/Animus.prev.app</code> for instant atomic recovery without touching <code>Animus Dev.app</code>.</p>
      ${codeBlock("bash (macOS stable install)", `# Download installer from veritaswiki/animus
curl -fsSL https://raw.githubusercontent.com/veritaswiki/animus/main/scripts/install-stable-macos.sh -o install-stable-macos.sh
chmod +x install-stable-macos.sh

# Preview operations without modifying disk
./install-stable-macos.sh --version ${RELEASE_TAG} --dry-run

# Install verified stable release
./install-stable-macos.sh --version ${RELEASE_TAG}`)}

      ${codeBlock("bash (macOS instant atomic rollback)", `# Atomically restore /Applications/Animus.prev.app, CLI/Daemon/Hook binaries & latest config backup
./install-stable-macos.sh --rollback`)}

      <h2 data-docs-i18n="rel.h2.linux">Linux (<code>x86_64</code> / <code>aarch64</code>) — Verified Install &amp; Rollback</h2>
      ${codeBlock("bash (Linux stable install with backup)", `VERSION="${RELEASE_TAG}"
ARCH="$(uname -m)"
TARGET="$( [ "$ARCH" = "aarch64" ] && echo "aarch64-unknown-linux-gnu" || echo "x86_64-unknown-linux-gnu" )"
BASE="https://github.com/veritaswiki/animus/releases/download/\${VERSION}"
ARCHIVE="animus-\${VERSION}-\${TARGET}.tar.gz"

TMP="$(mktemp -d)"
curl -fsSL "\${BASE}/SHA256SUMS" -o "\${TMP}/SHA256SUMS"
curl -fsSL "\${BASE}/\${ARCHIVE}" -o "\${TMP}/\${ARCHIVE}"
(cd "\${TMP}" && grep "\${ARCHIVE}$" SHA256SUMS | sha256sum -c -)

# Backup previous stable binaries before atomic swap
mkdir -p "$HOME/.animus/backups/bin-prev" "$HOME/.local/bin"
for b in animus-daemon animus-hook animus; do
  [ -f "$HOME/.local/bin/$b" ] && cp "$HOME/.local/bin/$b" "$HOME/.animus/backups/bin-prev/$b"
done

tar -xzf "\${TMP}/\${ARCHIVE}" -C "\${TMP}"
install -m 0755 "\${TMP}/animus-daemon" "$HOME/.local/bin/animus-daemon"
install -m 0755 "\${TMP}/animus-hook" "$HOME/.local/bin/animus-hook"
install -m 0755 "\${TMP}/animus" "$HOME/.local/bin/animus"
rm -rf "\${TMP}"
systemctl --user restart animus-daemon.service || true`)}

      ${codeBlock("bash (Linux instant rollback)", `# Restore previous verified binaries and restart stable user daemon
for b in animus-daemon animus-hook animus; do
  install -m 0755 "$HOME/.animus/backups/bin-prev/$b" "$HOME/.local/bin/$b"
done
systemctl --user restart animus-daemon.service`)}
    `,
  },

  {
    outPath: "404.html",
    title: "Page Not Found — Animus Docs",
    description: "The requested documentation page could not be found.",
    activeHref: "",
    isDocsPage: false,
    content: `
      <section class="hero hero-centered">
        <span class="hero-kicker">404 · Not Found</span>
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
