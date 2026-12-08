/**
 * Official Animus Portal (`animus.wiki`) page assembly:
 * Flagship Homepage, 8-Chapter Textbook Monograph (`/textbook/` + `ch01..ch08`),
 * and all preserved technical reference routes (`/docs/*` + `404.html`).
 * Strictly zero inline `style=` attributes and zero inline `<script>` tags.
 */
import { createA2aPage, createA2aRelayAliasPage, createReleasesPage, createSecurityPage } from "./a2a-security-releases-pages.mjs";
import { createArchitecturePage } from "./architecture-page.mjs";
import { codeBlock, escapeHtml, RELEASE_TAG, WORKSPACE_VERSION } from "./helpers.mjs";
import { TOPOLOGY_SVG } from "./home-diagrams.mjs";
import { NAV_ITEMS, renderLayout } from "./layout.mjs";
import { createNoemaPage } from "./noema-page.mjs";
import { createCh01Page } from "./textbook/ch01.mjs";
import { createCh02Page } from "./textbook/ch02.mjs";
import { createCh03Page } from "./textbook/ch03.mjs";
import { createCh04Page } from "./textbook/ch04.mjs";
import { createCh05Page } from "./textbook/ch05.mjs";
import { createCh06Page } from "./textbook/ch06.mjs";
import { createCh07Page } from "./textbook/ch07.mjs";
import { createCh08Page } from "./textbook/ch08.mjs";
import { createTextbookIndexPage } from "./textbook/index-page.mjs";
import { BOOK_CHAPTERS } from "./textbook/meta.mjs";

export { NAV_ITEMS, renderLayout, WORKSPACE_VERSION };

const softDotBreak = (token) => token.replace(".daemon.plist", ".<wbr/>daemon.plist");

const SYLLABUS_CARDS_HTML = BOOK_CHAPTERS.filter((ch) => ch.slug !== "index")
  .map(
    (ch) => `<a class="chapter-card" href="${ch.href}">
  <div class="chapter-card-top">
    <span class="chapter-num tabular">CH ${ch.num}</span>
    <h3 data-docs-i18n="${escapeHtml(ch.titleKey)}">${escapeHtml(ch.titleEn)}</h3>
  </div>
  <p data-docs-i18n="${escapeHtml(ch.summaryKey)}">${escapeHtml(ch.summaryEn)}</p>
  <div class="chapter-card-tags" data-docs-i18n="${escapeHtml(ch.tagsKey)}">${escapeHtml(ch.tagsEn)}</div>
</a>`,
  )
  .join("\n");

const HOME_PAGE = {
  outPath: "index.html",
  title: "Animus — Self-Evolving Polycentric Autonomous Intelligence Runtime",
  titleI18nKey: "page.title.home",
  description:
    "Animus official portal & complete 8-chapter computer systems textbook: Rust memory-safe polycentric runtime, Multi-ACP, 4-layer cognitive memory, relay-blind NSRP v1 E2EE, Living Mitosis, macOS MyGo GPU, Android Compose APK, and Cloudflare Workers edge control plane.",
  activeHref: "/",
  isDocsPage: false,
  isTextbookPage: false,
  i18nChunk: "home",
  content: `
      <section class="hero">
        <span class="hero-kicker">
          <span class="status-dot" aria-hidden="true"></span>
          <span data-docs-i18n="hero.kicker">Animus · Open Source MIT OR Apache-2.0 · ${RELEASE_TAG} · Official Portal &amp; Textbook</span>
        </span>
        <h1 data-docs-i18n="hero.h1">Animus: Self-Evolving Polycentric Autonomous Intelligence Runtime</h1>
        <p class="hero-lead" data-docs-i18n="hero.lead">
          <strong>Animus</strong> unifies a memory-safe <code class="nowrap">#![forbid(unsafe_code)]</code> <strong>Rust</strong> control daemon,
          an <strong>Animus Field</strong> polycentric multi-locus architecture with zero-downtime <strong>Living Mitosis</strong>,
          <strong>Animus Sovereign Cipher</strong> (NSRP v1 / <code>noema-cipher/v1</code>) relay-blind E2EE,
          a <strong>4-layer cognitive memory fabric</strong>, native <strong>macOS</strong> &amp; <strong>Android</strong> clients,
          and a zero-port <strong>Cloudflare Workers</strong> edge control plane.
        </p>
        <div class="hero-cta">
          <a class="btn btn-primary" href="/textbook/" data-docs-i18n="hero.ctaTextbook">Read the Complete Textbook</a>
          <a class="btn" href="https://app.animus.wiki" data-docs-i18n="hero.ctaConsole">Open Online Console</a>
          <a class="btn" href="/docs/releases/" data-docs-i18n="hero.ctaInstall">Download Official Releases</a>
        </div>
        <div class="metrics-band" aria-label="Measured Engineering Metrics">
          <div class="metric-cell">
            <span class="metric-val tabular">1.36 ms</span>
            <span class="metric-lbl" data-docs-i18n="metric.hook">Hook cold start</span>
          </div>
          <div class="metric-cell">
            <span class="metric-val tabular">27 ms</span>
            <span class="metric-lbl" data-docs-i18n="metric.mitosis">Living Mitosis switch</span>
          </div>
          <div class="metric-cell">
            <span class="metric-val tabular">0</span>
            <span class="metric-lbl" data-docs-i18n="metric.drops">Dropped requests</span>
          </div>
          <div class="metric-cell">
            <span class="metric-val tabular">2.62 MiB</span>
            <span class="metric-lbl" data-docs-i18n="metric.zstd">Rust zstd -19 bundle</span>
          </div>
          <div class="metric-cell">
            <span class="metric-val tabular">74.94 KiB</span>
            <span class="metric-lbl" data-docs-i18n="metric.spa">Edge Web SPA payload</span>
          </div>
          <div class="metric-cell">
            <span class="metric-val tabular">0 unsafe</span>
            <span class="metric-lbl" data-docs-i18n="metric.unsafe">Memory-safe Rust</span>
          </div>
        </div>
      </section>

      <section class="section">
        <div class="section-head">
          <div>
            <h2 class="section-title" data-docs-i18n="sec.platforms">Four-Platform Official Distribution</h2>
            <p class="section-subtitle" data-docs-i18n="sec.platformsSub">One Animus identity across Apple Silicon desktop, native Android, Linux/macOS multicall kernel, and Cloudflare edge.</p>
          </div>
          <a class="section-link" href="/docs/releases/" data-docs-i18n="sec.platformsLink">All SHA-256 Verified Releases &rarr;</a>
        </div>
        <div class="grid-2">
          <article class="card platform-card">
            <div class="platform-eyebrow">
              <span data-docs-i18n="plat.macos.kicker">macOS Apple Silicon</span>
              <span class="platform-artifact" translate="no">animus-daemon</span>
            </div>
            <h3 data-docs-i18n="plat.macos.title">Route A Daemon &amp; Embedded Web Console</h3>
            <p data-docs-i18n="plat.macos.desc">Pure Rust <strong>Route A Multicall</strong> (<code>animus</code> + <code>animus-daemon -&gt; animus</code> + <code>animus-hook</code>) serving the strict-CSP unified Web Console over loopback HTTP with LaunchAgent auto-reload and <code>SHA256SUMS</code> verification.</p>
            <ul class="platform-specs">
              <li data-docs-i18n="plat.macos.s1">Dual channels: <code>wiki.veritas.animus</code> (stable) / <code>.dev</code></li>
              <li data-docs-i18n="plat.macos.s2">Atomic <code>$HOME/.animus/backups/bin-*</code> N-1 rollback &amp; local Web Console at <code>http://127.0.0.1:17420/</code></li>
            </ul>
            <div class="platform-foot"><a href="/docs/releases/#macos-install" data-docs-i18n="plat.macos.link">Install macOS Stable</a></div>
          </article>

          <article class="card platform-card">
            <div class="platform-eyebrow">
              <span data-docs-i18n="plat.android.kicker">Android Native</span>
              <span class="platform-artifact" translate="no">Animus.apk</span>
            </div>
            <h3 data-docs-i18n="plat.android.title">Kotlin &amp; Jetpack Compose Client</h3>
            <p data-docs-i18n="plat.android.desc">Lightweight native <strong>Kotlin + Jetpack Compose Material 3</strong> mobile client (API 26–35) sharing cross-language Golden Contracts, dual <code>stable</code>/<code>dev</code> flavors, and full Animus Field controls.</p>
            <ul class="platform-specs">
              <li data-docs-i18n="plat.android.s1">4 focused surfaces: Chat · Field · Context · Settings</li>
              <li data-docs-i18n="plat.android.s2">90/10 Obsidian/Porcelain theme + instant zh-CN / en switch</li>
            </ul>
            <div class="platform-foot"><a href="/docs/releases/#android-install" data-docs-i18n="plat.android.link">Get Android APK</a></div>
          </article>

          <article class="card platform-card">
            <div class="platform-eyebrow">
              <span data-docs-i18n="plat.kernel.kicker">Linux &amp; macOS Kernel</span>
              <span class="platform-artifact" translate="no">animus + animus-hook</span>
            </div>
            <h3 data-docs-i18n="plat.kernel.title">Route A Multicall Rust Runtime</h3>
            <p data-docs-i18n="plat.kernel.desc">Single-binary <strong>Route A Multicall</strong> (<code>animus</code> + <code>animus-daemon -&gt; animus</code>) paired with standalone zero-async <code>1.36 ms</code> <code>animus-hook</code>, packaged in <code>zstd -19</code> with CycloneDX 1.5 SBOM.</p>
            <ul class="platform-specs">
              <li data-docs-i18n="plat.kernel.s1"><code>#![forbid(unsafe_code)]</code> + kernel <code>peer_cred()</code> UDS auth</li>
              <li data-docs-i18n="plat.kernel.s2">Multi-ACP 6-provider isolation &amp; Living Mitosis supervisor</li>
            </ul>
            <div class="platform-foot"><a href="/docs/releases/#linux-install" data-docs-i18n="plat.kernel.link">Install Linux / CLI</a></div>
          </article>

          <article class="card platform-card">
            <div class="platform-eyebrow">
              <span data-docs-i18n="plat.edge.kicker">Global Edge Control Plane</span>
              <span class="platform-artifact" translate="no">app.animus.wiki</span>
            </div>
            <h3 data-docs-i18n="plat.edge.title">Cloudflare Workers &amp; Relay-Blind Hub</h3>
            <p data-docs-i18n="plat.edge.desc">Zero-port NAT traversal via WebSocket Hibernation and SQLite Durable Objects. Routes opaque <strong>Animus Sovereign Cipher</strong> (<code>noema-cipher/v1</code>) frames with <code>relayBlind: true</code>.</p>
            <ul class="platform-specs">
              <li data-docs-i18n="plat.edge.s1">74.94 KiB SPA + Google A2A v1.0.1 + Guarded HITL EdDSA</li>
              <li data-docs-i18n="plat.edge.s2">Zero personal IDs in repo; self-host via <code>deploy-cf.mjs</code></li>
            </ul>
            <div class="platform-foot"><a href="https://app.animus.wiki" data-docs-i18n="plat.edge.link">Launch Control Plane</a></div>
          </article>
        </div>
      </section>

      <section class="section">
        <div class="section-head">
          <div>
            <h2 class="section-title" data-docs-i18n="sec.textbook">Complete 8-Chapter Systems Textbook</h2>
            <p class="section-subtitle" data-docs-i18n="sec.textbookSub">Foundations of Animus: formal definitions, invariants, worked numerical examples, and custom bilingual diagrams.</p>
          </div>
          <a class="section-link" href="/textbook/" data-docs-i18n="sec.textbookLink">Open Cover &amp; Notation &rarr;</a>
        </div>
        <div class="syllabus-grid">
          ${SYLLABUS_CARDS_HTML}
        </div>
      </section>

      <section class="section">
        <div class="section-head">
          <div>
            <h2 class="section-title" data-docs-i18n="sec.topology">End-to-End Panoramic System Topology</h2>
            <p class="section-subtitle" data-docs-i18n="sec.topologySub">Zero-port outbound WSS control plane connecting macOS, Android, Web SPA, and dual-channel NAT-private daemons.</p>
          </div>
        </div>
        ${TOPOLOGY_SVG}
      </section>

      <section class="section">
        <div class="section-head">
          <div>
            <h2 class="section-title" data-docs-i18n="sec.highlights">Core Architectural Pillars</h2>
          </div>
          <a class="section-link" href="/docs/architecture/" data-docs-i18n="sec.highlightsLink">Reference Specification &rarr;</a>
        </div>
        <div class="grid-3">
          <article class="card">
            <h3 data-docs-i18n="card.acp.title">Multi-ACP Universal Engine</h3>
            <p data-docs-i18n="card.acp.desc">Unified ACP session adapter supporting <strong>Antigravity</strong> (strictly enforcing <code>forbid_custom_agent_flag = true</code>), <strong>Claude Code</strong>, <strong>Codex</strong>, <strong>Pi</strong>, <strong>OpenCode</strong>, and custom providers with normalized capability descriptors.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.mesh.title">Animus Field &amp; Cross-Host Mesh</h3>
            <p data-docs-i18n="card.mesh.desc">Project one cryptographic identity across arbitrary parallel <strong>Loci</strong> and enrolled hosts from macOS <strong>MyGo</strong>, <strong>Android APK</strong>, or <code>app.animus.wiki</code> with live <code>prompt</code>, <code>steer</code>, <code>interrupt</code>, and <code>fork</code> controls.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.memory.title">4-Layer Cognitive Memory Fabric</h3>
            <p data-docs-i18n="card.memory.desc">KV-cache-stable <code>AiMemoryFrame</code> (&le; 3072 B prefix invariant), <code>CausalMemoryEdge</code> symptom&rarr;root-cause&rarr;invariant graph, progressive <code>L0/L1/L2</code> skill index, and exponential half-life decay with immunity protection.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.selfpr.title">Autonomous Self-PR &amp; Living Mitosis</h3>
            <p data-docs-i18n="card.selfpr.desc">Diagnoses defects in isolated git worktrees, clears 4 verification gates + top-tier visual audit, collects Guarded HITL EdDSA signatures, and performs <code>27 ms</code> zero-downtime Living Mitosis with <code>0</code> dropped requests.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.genui.title">Tiered GenUI &amp; Paced Streaming</h3>
            <p data-docs-i18n="card.genui.desc">Tier 1 native <code>CardSchema</code> (7 typed primitives, zero XSS), Tier 2 null-origin sandboxed widgets via <code>UiArtifactRef</code>, Smart Sticky Scroll, and 3-layer progressive thinking/tool disclosure.</p>
          </article>
          <article class="card">
            <h3 data-docs-i18n="card.release.title">Supply Chain &amp; Dual-Channel Safety</h3>
            <p data-docs-i18n="card.release.desc">40-hex SHA pinned workflows, Route A Multicall + <code>zstd -19</code> + CycloneDX 1.5 SBOM, zero-unsafe UDS <code>peer_cred()</code>, and strict physical <code>dev</code>/<code>stable</code> isolation across desktop, mobile, and server.</p>
          </article>
        </div>
      </section>

      <section class="section">
        <div class="section-head">
          <div>
            <h2 class="section-title" data-docs-i18n="sec.quickstart">Quick Start</h2>
          </div>
        </div>
        <div class="grid-2">
          <div class="card">
            <h3 data-docs-i18n="qs.macos.title">macOS Stable &amp; Android APK Install</h3>
            <p data-docs-i18n="qs.macos.desc">Verify <code>SHA256SUMS</code> on macOS Apple Silicon (Route A CLI/Daemon with atomic <code>--rollback</code> and embedded Web Console) or sideload the official universal <code>Animus.apk</code> onto Android 8.0+.</p>
            ${codeBlock("bash (macOS stable & Android APK verify)", `REPO="https://raw.githubusercontent.com/veritaswiki/animus"
curl -fsSL "$REPO/main/scripts/install-stable-macos.sh" \\
  -o install-stable-macos.sh
chmod +x install-stable-macos.sh
./install-stable-macos.sh --version ${RELEASE_TAG}

# Android APK install via ADB:
adb install -r Animus-${RELEASE_TAG}-android-universal.apk`, "codebar.qsMacos")}
          </div>
          <div class="card">
            <h3 data-docs-i18n="qs.cf.title">Self-Host Portal &amp; Relay Hub on Cloudflare</h3>
            <p data-docs-i18n="qs.cf.desc">Zero personal IDs in the repository. Bind your own domains and Zero Trust Access variables dynamically via <code>scripts/deploy-cf.mjs</code>.</p>
            ${codeBlock("bash (Cloudflare offline dry-run & deploy)", `node scripts/deploy-cf.mjs --target all --dry-run
# Production deploy with custom domains:
ANIMUS_DOCS_DOMAIN=animus.wiki \\
ANIMUS_APP_DOMAIN=app.animus.wiki \\
node scripts/deploy-cf.mjs --target all`, "codebar.qsCf")}
          </div>
        </div>
      </section>
    `,
};

const CHANNELS_PAGE = {
  outPath: "docs/channels/index.html",
  title: "Dual-Channel dev / stable Isolation Specification — Animus",
  titleI18nKey: "page.title.channels",
  description:
    "Hard physical separation between Animus dev and stable channels across profile dirs, ACP dirs, sockets, ports, bundle IDs, Android flavors, and release promotion.",
  activeHref: "/docs/channels/",
  isDocsPage: true,
  isTextbookPage: false,
  i18nChunk: "arch-channels",
  content: `
      <div class="callout">
        <strong data-docs-i18n="docs.tbBanner.title">Part of the Complete Animus Textbook</strong>
        <span data-docs-i18n="channels.tbBanner.body">For full operational proofs, zero-unsafe UDS <code>peer_cred()</code> authentication, and N-1 atomic rollback mechanics:</span>
        <a href="/textbook/ch08/" data-docs-i18n="channels.tbBanner.link">Read Chapter 8 &rarr;</a>
      </div>

      <h1 data-docs-i18n="channels.h1">Dual-Channel Isolation (<code>dev</code> vs <code>stable</code>)</h1>
      <p data-docs-i18n="channels.lead">Animus enforces hard physical boundaries between development verification (<code>dev</code>) and daily-driver production (<code>stable</code>) on the same host and mobile device. Cross-channel contamination is rejected at startup by <code>ChannelSpec::ensure_isolated</code>.</p>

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
            <tr><td data-docs-i18n="channels.r4">Relay Ed25519 Private Key</td><td><code>~/.animus-dev/keys/<wbr/>relay-ed25519.key</code> (<code>0600</code>)</td><td><code>~/.animus/keys/<wbr/>relay-ed25519.key</code> (<code>0600</code>)</td></tr>
            <tr><td data-docs-i18n="channels.r5">ACP Isolated Directories</td><td><code>--gemini-dir ~/.animus-dev/gemini</code><br/><code>--app-data-dir antigravity-acp-dev</code></td><td><code>--gemini-dir ~/.animus/gemini</code><br/><code>--app-data-dir antigravity-acp-stable</code></td></tr>
            <tr><td data-docs-i18n="channels.r6">Daemon UDS (<code>0600</code>)</td><td><code>~/.animus-dev/run/<wbr/>animus-daemon.sock</code></td><td><code>~/.animus/run/<wbr/>animus-daemon.sock</code></td></tr>
            <tr><td data-docs-i18n="channels.r7">Local HTTP/2 + SSE Bind</td><td><code>127.0.0.1:17421</code></td><td><code>127.0.0.1:17420</code></td></tr>
            <tr><td data-docs-i18n="channels.r8">macOS &amp; Android App ID</td><td><code>wiki.veritas.animus.dev</code><br/><code>Animus Dev</code></td><td><code>wiki.veritas.animus</code><br/><code>Animus</code></td></tr>
            <tr><td data-docs-i18n="channels.r9">Linux systemd User Unit</td><td><code>animus-daemon-dev.service</code></td><td><code>animus-daemon.service</code></td></tr>
            <tr><td data-docs-i18n="channels.r10">macOS LaunchAgent Plist</td><td><code>${softDotBreak("wiki.veritas.animus.dev.daemon.plist")}</code></td><td><code>${softDotBreak("wiki.veritas.animus.daemon.plist")}</code></td></tr>
            <tr><td data-docs-i18n="channels.r11">Installed Binaries</td><td><code>~/.local/bin/animus-daemon-dev</code><br/><code>animus-dev</code></td><td><code>~/.local/bin/animus-daemon</code><br/><code>animus</code></td></tr>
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
};

const NOT_FOUND_PAGE = {
  outPath: "404.html",
  title: "Page Not Found — Animus",
  titleI18nKey: "page.title.notfound",
  description: "The requested Animus portal or textbook page could not be found.",
  activeHref: "",
  isDocsPage: false,
  isTextbookPage: false,
  i18nChunk: "common",
  content: `
      <section class="hero hero-centered">
        <span class="hero-kicker" data-docs-i18n="notfound.kicker">404 · Not Found</span>
        <h1 data-docs-i18n="notfound.h1">Page Not Found</h1>
        <p class="hero-lead hero-lead-centered" data-docs-i18n="notfound.lead">
          The path you requested does not exist on <code>animus.wiki</code>. Return to the official homepage or jump straight into the 8-chapter textbook and technical specifications below.
        </p>
        <div class="hero-cta hero-cta-centered">
          <a class="btn btn-primary" href="/" data-docs-i18n="notfound.home">Return Home</a>
          <a class="btn" href="/textbook/" data-docs-i18n="notfound.ctaTextbook">Complete Textbook</a>
          <a class="btn" href="/docs/noema/" data-docs-i18n="notfound.ctaNoema">Animus Field &amp; Cipher</a>
          <a class="btn" href="/docs/architecture/" data-docs-i18n="notfound.ctaArch">System Architecture</a>
          <a class="btn" href="/docs/releases/" data-docs-i18n="notfound.ctaReleases">Releases &amp; Install</a>
        </div>
      </section>
    `,
};

export const PAGES = [
  HOME_PAGE,
  createTextbookIndexPage(),
  createCh01Page(),
  createCh02Page(),
  createCh03Page(),
  createCh04Page(),
  createCh05Page(),
  createCh06Page(),
  createCh07Page(),
  createCh08Page(),
  createNoemaPage(codeBlock),
  createArchitecturePage(),
  CHANNELS_PAGE,
  createA2aPage(codeBlock),
  createA2aRelayAliasPage(codeBlock),
  createSecurityPage(codeBlock),
  createReleasesPage(codeBlock, RELEASE_TAG),
  NOT_FOUND_PAGE,
];
