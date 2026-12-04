/**
 * A2A Relay (`/docs/a2a/` + `/docs/a2a-relay/` alias), Security, and Releases (incl. Android APK)
 * documentation pages for `animus.wiki`.
 * Strictly zero inline `style=` attributes and zero external CDN references.
 */

function buildA2aContent(codeBlock) {
  return `
      <div class="callout">
        <strong data-docs-i18n="docs.tbBanner.title">Part of the Complete Animus Textbook</strong>
        <span data-docs-i18n="a2a.tbBanner.body">See formal edge &amp; protocol proofs in:</span>
        <a href="/textbook/ch04/" data-docs-i18n="a2a.tbBanner.l1">Ch 4 (Relay-Blind NSRP v1)</a> ·
        <a href="/textbook/ch07/" data-docs-i18n="a2a.tbBanner.l2">Ch 7 (Cloudflare Edge Control Plane)</a>
      </div>

      <h1 data-docs-i18n="a2a.h1">Google A2A <code>v1.0.1</code> &amp; Self-Hosting <code>app.animus.wiki</code></h1>
      <p data-docs-i18n="a2a.lead">Animus implements the stable <strong>Google A2A <code>v1.0.1</code></strong> specification (wire header <code>A2A-Version: 1.0</code>, ProtoJSON ADR-001) across both its Rust protocol crate and the Cloudflare Workers Relay Hub.</p>

      <h2 id="wire-endpoints" data-docs-i18n="a2a.h2.wire">1. A2A <code>v1.0.1</code> Wire Protocol Endpoints</h2>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="a2a.tbl1.op">Operation</th>
              <th data-docs-i18n="a2a.tbl1.jsonrpc">JSON-RPC 2.0 (<code>POST /a2a/:id</code>)</th>
              <th data-docs-i18n="a2a.tbl1.http">HTTP+JSON+SSE (<code>/a2a/:id/...</code>)</th>
            </tr>
          </thead>
          <tbody>
            <tr><td data-docs-i18n="a2a.op.discovery">Hub / Harness Discovery</td><td>—</td><td><code>GET /.well-known/agent-card.json</code><br/><code>GET /a2a/:id/.well-known/agent-card.json</code></td></tr>
            <tr><td data-docs-i18n="a2a.op.send">Send Message</td><td><code>SendMessage</code></td><td><code>POST /message:send</code></td></tr>
            <tr><td data-docs-i18n="a2a.op.stream">Streaming Message</td><td><code>SendStreamingMessage</code> (SSE)</td><td><code>POST /message:stream</code> (SSE)</td></tr>
            <tr><td data-docs-i18n="a2a.op.tasks">Get / List Tasks</td><td><code>GetTask</code> / <code>ListTasks</code></td><td><code>GET /tasks/:taskId</code> / <code>GET /tasks</code></td></tr>
            <tr><td data-docs-i18n="a2a.op.cancel">Cancel Task</td><td><code>CancelTask</code></td><td><code>POST /tasks/:taskId:cancel</code></td></tr>
            <tr><td data-docs-i18n="a2a.op.subscribe">Resubscribe Stream</td><td><code>SubscribeToTask</code> (SSE)</td><td><code>GET</code> / <code>POST</code> <code>/tasks/:taskId:subscribe</code></td></tr>
            <tr><td data-docs-i18n="a2a.op.card">Extended Agent Card</td><td><code>GetExtendedAgentCard</code></td><td><code>GET /extendedAgentCard</code></td></tr>
          </tbody>
        </table>
      </div>
      <div class="callout">
        <strong data-docs-i18n="a2a.callout.title">Strict v1.0.1 Compliance (No Legacy v0.3)</strong>
        <span data-docs-i18n="a2a.callout.body">All payloads use flat <code>Part</code> (<code>text</code> | <code>raw</code> | <code>url</code> | <code>data</code>, zero <code>kind</code> field), <code>SCREAMING_SNAKE_CASE</code> enums (<code>TASK_STATE_*</code>, <code>ROLE_*</code>), outer-key <code>StreamResponse</code> (<code>task</code> | <code>message</code> | <code>statusUpdate</code> | <code>artifactUpdate</code>, no <code>final</code> or <code>index</code>), and <code>application/a2a+json</code> with <code>google.rpc.ErrorInfo</code> details.</span>
      </div>

      <h2 id="mesh-endpoints" data-docs-i18n="a2a.h2.mesh">2. Cross-Host Multi-Agent Mesh Control Endpoints</h2>
      <p data-docs-i18n="a2a.mesh.p1">In addition to standard A2A v1.0.1 endpoints, <code>app.animus.wiki</code> exposes real-time multi-host ACP discovery and session control guarded by Cloudflare Access / Ed25519 Peer JWT + ACL, Epoch Fencing, RFC 9457 <code>application/problem+json</code> errors, and W3C <code>traceparent</code> tracing:</p>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="a2a.tbl2.ep">Endpoint</th>
              <th data-docs-i18n="a2a.tbl2.purpose">Purpose</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>GET /api/hosts</code> (<code>/api/v1/mesh/hosts</code>)</td><td data-docs-i18n="a2a.mesh.r1">List all enrolled Mesh hosts, online status, and discovered ACP agents</td></tr>
            <tr><td><code>GET /api/hosts/:hostId/agents</code></td><td data-docs-i18n="a2a.mesh.r2">Return all discovered ACP agents (<code>MeshAgentDescriptor[]</code>) on a specific host</td></tr>
            <tr><td><code>POST /api/mesh/dispatch</code></td><td data-docs-i18n="a2a.mesh.r3">Dispatch <code>prompt</code>, <code>steer</code>, <code>interrupt</code>, <code>fork</code>, <code>attach</code>, or <code>cancel</code> via <code>HarnessSessionDO</code></td></tr>
            <tr><td><code>POST /api/mesh/sessions/:hostId/:sessionId/:action</code></td><td data-docs-i18n="a2a.mesh.r4">Directly steer, interrupt, or fork an active remote ACP agent session</td></tr>
            <tr><td><code>POST /api/mesh/hosts/:hostId/hot-reload</code></td><td data-docs-i18n="a2a.mesh.r5">Human-only zero-downtime config/gene/memory hot reload on a remote host</td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="nat-traversal" data-docs-i18n="a2a.h2.nat">3. Zero-Port NAT Traversal via WebSocket Hibernation</h2>
      <p data-docs-i18n="a2a.nat.p1">NAT-private daemons initiate an outbound TLS 1.3 WebSocket to <code>wss://app.animus.wiki/relay/v1/connect</code> (binding URI <code>https://animus.wiki/bindings/relay-ws/v1</code>):</p>
      <ul>
        <li data-docs-i18n="a2a.nat.li1"><strong>Zero Idle Cost</strong>: <code>RegistryDO</code> and <code>HarnessSessionDO</code> register <code>setWebSocketAutoResponse("ping", "pong")</code>. Daemons send plain <code>"ping"</code> every 25s; Cloudflare's edge replies <code>"pong"</code> without waking the Durable Object.</li>
        <li data-docs-i18n="a2a.nat.li2"><strong>Epoch Fencing</strong>: reconnecting daemons authenticate via Ed25519 challenge-response and RFC 8785 JCS + RFC 7515 JWS signed <code>AgentCard</code>; superseded sockets are evicted with close code <code>4001</code>.</li>
        <li data-docs-i18n="a2a.nat.li3"><strong>&lt;1 KB Attachment Budget</strong>: hibernation state attachments stay strictly under 1 KB; task stream buffers (200 frames / 15 min) and pending approvals persist in SQLite DO storage.</li>
      </ul>

      <h2 id="self-hosting" data-docs-i18n="a2a.h2.selfhost">4. Self-Hosting &amp; Cloudflare Zero Trust Deployment</h2>
      <p data-docs-i18n="a2a.selfhost.p1">The repository ships clean, zero-personal-config <code>wrangler.jsonc</code> templates in <code>web/docs/</code> and <code>web/app/</code>. All account IDs, custom domains, and Access parameters are injected dynamically at deploy time via <code>scripts/deploy-cf.mjs</code> into a transient gitignored <code>.wrangler.deploy.jsonc</code>.</p>

      <h3 data-docs-i18n="a2a.h3.secrets">Required GitHub Actions Secrets &amp; Variables</h3>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="a2a.tbl3.name">Name</th>
              <th data-docs-i18n="a2a.tbl3.kind">Kind</th>
              <th data-docs-i18n="a2a.tbl3.purpose">Purpose</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>CLOUDFLARE_API_TOKEN</code></td><td data-docs-i18n="a2a.kind.secret">Secret</td><td data-docs-i18n="a2a.sec.r1">Scoped token: Workers Scripts:Edit, Workers Routes:Edit, Zone:Read</td></tr>
            <tr><td><code>CLOUDFLARE_ACCOUNT_ID</code></td><td data-docs-i18n="a2a.kind.secret">Secret</td><td data-docs-i18n="a2a.sec.r2">Target Cloudflare Account ID</td></tr>
            <tr><td><code>ANIMUS_HUB_SIGNING_KEY_PKCS8</code></td><td data-docs-i18n="a2a.kind.secret">Secret</td><td data-docs-i18n="a2a.sec.r3">Base64 PKCS#8 Ed25519 private key (<code>EdDSA</code>) for Guarded Approval Attestations</td></tr>
            <tr><td><code>CF_ACCESS_TEAM_DOMAIN</code></td><td data-docs-i18n="a2a.kind.secretVar">Secret / Var</td><td data-docs-i18n="a2a.sec.r4">Zero Trust team URL, e.g. <code>https://your-team.cloudflareaccess.com</code></td></tr>
            <tr><td><code>CF_ACCESS_AUD</code></td><td data-docs-i18n="a2a.kind.secretVar">Secret / Var</td><td data-docs-i18n="a2a.sec.r5">Cloudflare Access Application Audience (AUD) tag</td></tr>
            <tr><td><code>ANIMUS_DOCS_DOMAIN</code> / <code>ANIMUS_APP_DOMAIN</code></td><td data-docs-i18n="a2a.kind.var">Var</td><td data-docs-i18n="a2a.sec.r6">Custom domains (e.g. <code>animus.wiki</code> / <code>app.animus.wiki</code>); optional (defaults to <code>*.workers.dev</code>)</td></tr>
          </tbody>
        </table>
      </div>

      ${codeBlock("bash (generate Hub PKCS#8 key & dry-run deploy)", `# 1. Generate a Hub PKCS#8 Ed25519 signing key locally (never commit!)
openssl genpkey -algorithm ED25519 \\
  | openssl pkcs8 -topk8 -nocrypt -outform DER \\
  | base64 | tr -d '\\n'

# 2. Validate both Workers bundles offline (zero cloud changes)
node scripts/deploy-cf.mjs --target all --dry-run

# 3. Deploy with custom domains and Cloudflare Access bindings
export CLOUDFLARE_API_TOKEN="<your-token>"
export CLOUDFLARE_ACCOUNT_ID="<your-account-id>"
export CF_ACCESS_TEAM_DOMAIN="https://your-team.cloudflareaccess.com"
export CF_ACCESS_AUD="<your-access-aud>"
node scripts/deploy-cf.mjs --target all \\
  --docs-domain animus.wiki --app-domain app.animus.wiki`, "codebar.a2aDeploy")}

      <h3 data-docs-i18n="a2a.h3.accessModes">Cloudflare Zero Trust Access Modes</h3>
      <ul>
        <li data-docs-i18n="a2a.modes.li1"><strong>Mode A (Private Fleet — Recommended)</strong>: protect <code>app.animus.wiki/*</code> with Cloudflare Access. Allow humans via Passkey / GitHub / OTP, and allow enrolled daemons via per-host Service Tokens (<code>CF-Access-Client-Id</code> + <code>CF-Access-Client-Secret</code>). Unauthenticated traffic never invokes the Worker.</li>
        <li data-docs-i18n="a2a.modes.li2"><strong>Mode B (Federated A2A)</strong>: protect <code>/api/*</code> and the SPA with Cloudflare Access, bypass Access on <code>/a2a/*</code> and <code>/relay/v1/connect</code> with Cloudflare WAF rate limits, and rely on Layer 2 Ed25519 signatures + <code>b256</code> body digests + <code>jti</code> anti-replay.</li>
      </ul>

      <h3 data-docs-i18n="a2a.h3.pairing">Pairing a Daemon Behind NAT</h3>
      ${codeBlock("bash (one-time 5-minute enrollment)", `# In app.animus.wiki click "+ Pair", choose dev/stable, then run:
animus relay enroll --hub https://app.animus.wiki \\
  --channel dev --token <one-time-token>`, "codebar.a2aEnroll")}
    `;
}

export function createA2aPage(codeBlock) {
  return {
    outPath: "docs/a2a/index.html",
    title: "Google A2A v1.0.1 & Self-Hosting app.animus.wiki — Animus",
    titleI18nKey: "page.title.a2a",
    description:
      "Complete Google A2A v1.0.1 protocol compliance, Cloudflare Workers + SQLite Durable Objects Hibernation architecture, and Cloudflare Zero Trust deployment guide.",
    activeHref: "/docs/a2a/",
    isDocsPage: true,
    isTextbookPage: false,
    i18nChunk: "a2a-sec-rel",
    content: buildA2aContent(codeBlock),
  };
}

export function createA2aRelayAliasPage(codeBlock) {
  return {
    outPath: "docs/a2a-relay/index.html",
    title: "Google A2A v1.0.1 & Self-Hosting app.animus.wiki — Animus",
    titleI18nKey: "page.title.a2a",
    description:
      "Complete Google A2A v1.0.1 protocol compliance, Cloudflare Workers + SQLite Durable Objects Hibernation architecture, and Cloudflare Zero Trust deployment guide.",
    activeHref: "/docs/a2a/",
    isDocsPage: true,
    isTextbookPage: false,
    i18nChunk: "a2a-sec-rel",
    content: buildA2aContent(codeBlock),
  };
}

export function createSecurityPage(codeBlock) {
  return {
    outPath: "docs/security/index.html",
    title: "Security & Varlock Credential Proxy Model — Animus",
    titleI18nKey: "page.title.security",
    description:
      "Animus defense-in-depth: Varlock placeholder credential proxying, SCRUB_ENV, five-layer Cloudflare relay security, Tier 2 null-origin sandboxing, and three-gate anti-leakage.",
    activeHref: "/docs/security/",
    isDocsPage: true,
    isTextbookPage: false,
    i18nChunk: "a2a-sec-rel",
    content: `
      <div class="callout">
        <strong data-docs-i18n="docs.tbBanner.title">Part of the Complete Animus Textbook</strong>
        <span data-docs-i18n="sec.tbBanner.body">See formal cryptographic &amp; security proofs in:</span>
        <a href="/textbook/ch04/" data-docs-i18n="sec.tbBanner.l1">Ch 4 (NSRP v1 Cipher)</a> ·
        <a href="/textbook/ch08/" data-docs-i18n="sec.tbBanner.l2">Ch 8 (Supply-Chain &amp; Zero-Unsafe Perimeter)</a>
      </div>

      <h1 data-docs-i18n="sec.h1">Security Architecture &amp; Varlock Credential Model</h1>
      <p data-docs-i18n="sec.lead">Animus is built under a strict <strong>defense-in-depth and mutual non-trust</strong> model: no single compromised component — LLM prompt, untrusted UI widget, or even relay edge token — can silently exfiltrate credentials or execute unapproved production mutations.</p>

      <h2 id="varlock-proxy" data-docs-i18n="sec.h2.varlock">1. Varlock Placeholder Credential Proxy (<code>@secret:&lt;name&gt;</code>)</h2>
      <p data-docs-i18n="sec.varlock.p1">Agent child processes and ACP sessions never receive raw API keys or service tokens in their environment:</p>
      <ul>
        <li data-docs-i18n="sec.varlock.li1"><strong><code>SCRUB_ENV</code></strong>: every spawned subprocess inherits a minimal allowlisted environment stripped of ambient cloud tokens, SSH agents, and secrets.</li>
        <li data-docs-i18n="sec.varlock.li2"><strong>Placeholder Substitution</strong>: outbound tool and relay configurations reference opaque placeholders such as <code>@secret:animus_relay_token</code>.</li>
        <li data-docs-i18n="sec.varlock.li3"><strong>Route-Scoped Injection</strong>: the Varlock proxy resolves placeholders only when an outbound request matches an explicit <code>(domain, path_prefix, methods)</code> policy entry configured out-of-repo in <code>~/.animus/config.toml</code>.</li>
        <li data-docs-i18n="sec.varlock.li4"><strong>Response Scrubbing</strong>: any echoed secret values are redacted before tool outputs return to the model trajectory.</li>
      </ul>
      ${codeBlock("toml (~/.animus/config.toml — out-of-repo)", `[security.varlock]
enabled = true
placeholder_prefix = "@secret:"
scrub_env = true

[[security.varlock.allowed_routes]]
secret_name = "animus_relay_token"
domain = "app.animus.wiki"
path_prefix = "/relay/"
methods = ["GET", "POST"]`, "codebar.varlockToml")}

      <h2 id="five-layer-relay" data-docs-i18n="sec.h2.relay">2. Five-Layer Cloudflare Relay Security</h2>
      <ol>
        <li data-docs-i18n="sec.relay.li1"><strong>Layer 1 — Edge Zero Trust Access JWKS</strong>: Worker verifies <code>Cf-Access-Jwt-Assertion</code> / <code>CF_Authorization</code> signatures (<code>RS256</code>/<code>ES256</code>/<code>EdDSA</code>), <code>iss</code>, <code>aud</code>, <code>exp</code>, and <code>nbf</code> via Access JWKS. Human identities (<code>sub</code>) and Service Tokens (<code>common_name</code>) are strictly separated — Service Tokens can never approve Guarded diffs. <code>ANIMUS_DEV_UNSAFE_NO_AUTH</code> is permanently ignored in production.</li>
        <li data-docs-i18n="sec.relay.li2"><strong>Layer 2 — Device Ed25519 &amp; 30s WS Tickets</strong>: Daemons authenticate with domain-separated Ed25519 challenge signatures and JWS-signed AgentCards. Peer Harness A2A calls require 60s Ed25519 JWTs binding body SHA-256 (<code>b256</code>) and single-use <code>jti</code> replay protection, plus default-deny ACL (<code>ops-control</code> permanently forbidden for peers). Browser WebSockets exchange human sessions for 30s single-use tickets passed solely in <code>Sec-WebSocket-Protocol</code> (never URL query params).</li>
        <li data-docs-i18n="sec.relay.li3"><strong>Layer 3 — Cryptographic Guarded Approval Closure</strong>: Approving a <code>TASK_STATE_INPUT_REQUIRED</code> diff requires a human session (fresh within 15 min on <code>stable</code>) and produces a Hub PKCS#8 signature binding <code>{approvalId, taskId, diffSha256, decision, approverSub, nonce}</code>, verified locally by the daemon against its pinned Hub public key.</li>
        <li data-docs-i18n="sec.relay.li4"><strong>Layer 4 — Tier 2 Null-Origin Iframe Sandbox</strong>: HTML widgets render exclusively inside <code>&lt;iframe sandbox="allow-scripts" referrerpolicy="no-referrer" srcdoc="..."&gt;</code> (strictly omitting <code>allow-same-origin</code>) with injected CSP <code>default-src 'none'; connect-src 'none'; form-action 'none'</code>. Static hygiene rejects <code>100vh</code>, <code>h-screen</code>, <code>allow-same-origin</code>, and <code>http(s)://</code> URLs.</li>
        <li data-docs-i18n="sec.relay.li5"><strong>Layer 5 — Transport, SSRF &amp; Redacted Logging</strong>: Enforces HSTS, <code>X-Frame-Options: DENY</code>, strict SPA CSP, outbound webhook SSRF blocking (rejecting HTTP, <code>127.0.0.0/8</code>, RFC1918, <code>100.64.0.0/10</code> CGNAT/Tailscale, <code>169.254.0.0/16</code>, <code>::1</code>, <code>fc00::/7</code>), and automatic secret redaction in structured logs.</li>
      </ol>

      <h2 id="anti-leakage-gates" data-docs-i18n="sec.h2.gates">3. Three-Gate Public Repository Anti-Leakage &amp; Supply-Chain Hardening</h2>
      <p data-docs-i18n="sec.gates.p1">Personal profiles, traces, and credentials stay strictly outside the git tree (<code>ANIMUS_PROFILE_DIR</code>) and are enforced by <code>.gitignore</code>, <code>.githooks/pre-commit</code>, CI running <code>./scripts/privacy-scan.sh --all</code>, and 11 enforceable architecture gates in <code>./scripts/arch-check.sh</code>:</p>
      <ul>
        <li data-docs-i18n="sec.gates.li1"><strong>Memory Safety (Gate 9)</strong>: every Rust crate library and binary entrypoint mandates <code>#![forbid(unsafe_code)]</code> with zero <code>unsafe</code> blocks or functions.</li>
        <li data-docs-i18n="sec.gates.li2"><strong>Contract Integrity (Gate 10)</strong>: validates <code>contracts/openapi/animus-daemon.openapi.yaml</code>, all <code>contracts/schemas/*.schema.json</code> files, and cross-language golden fixtures on every PR.</li>
        <li data-docs-i18n="sec.gates.li3"><strong>GitHub Actions SHA Pinning (Gate 11)</strong>: every external <code>uses:</code> in <code>.github/workflows/*.yml</code> is pinned to a verified 40-character hexadecimal commit SHA to prevent mutable tag hijacking, and every Release publishes a CycloneDX JSON SBOM covered by <code>SHA256SUMS</code>.</li>
      </ul>
    `,
  };
}

export function createReleasesPage(codeBlock, releaseTag) {
  return {
    outPath: "docs/releases/index.html",
    title: "Releases, Install (macOS, Android, Linux) & Atomic Rollback — Animus",
    titleI18nKey: "page.title.releases",
    description:
      "Download verified GitHub Releases for macOS Apple Silicon (Animus.app), Android (Animus.apk), and Linux (x86_64 / aarch64), verify SHA256SUMS, and perform instant atomic rollback.",
    activeHref: "/docs/releases/",
    isDocsPage: true,
    isTextbookPage: false,
    i18nChunk: "a2a-sec-rel",
    content: `
      <h1 data-docs-i18n="rel.h1">Releases, Installation &amp; Atomic Rollback</h1>
      <p data-docs-i18n="rel.lead">Official <code>stable</code> binaries, macOS Apple Silicon app bundles, and universal Android APKs are built exclusively from <code>main</code>-ancestor SemVer tags (<code>vX.Y.Z</code>) and published with <code>SHA256SUMS</code> and a CycloneDX 1.5 SBOM on GitHub Releases.</p>

      <div class="hero-cta release-cta">
        <a class="btn btn-primary" href="https://github.com/veritaswiki/animus/releases" data-docs-i18n="rel.ctaBrowse">Browse GitHub Releases</a>
        <a class="btn" href="https://github.com/veritaswiki/animus/releases/latest" data-docs-i18n="rel.ctaLatest">Latest Stable Release</a>
      </div>

      <h2 id="release-artifacts" data-docs-i18n="rel.h2.artifacts">Published Release Artifacts (macOS · Android · Linux · SBOM)</h2>
      <p data-docs-i18n="rel.artifacts.p1">Releases ship compact <strong>Route A Multicall</strong> archives (<code>animus</code> + relative symlink <code>animus-daemon -&gt; animus</code> + standalone <code>1.36 ms</code> zero-async <code>animus-hook</code>) in both <code>zstd -19</code> (<code>.tar.zst</code>) and <code>.tar.gz</code>, signed <code>Animus.app</code> for macOS, universal <code>Animus.apk</code> for Android, and CycloneDX 1.5 SBOM — all verified by <code>SHA256SUMS</code>.</p>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="rel.tbl.platform">Platform</th>
              <th data-docs-i18n="rel.tbl.archives">Release Asset</th>
              <th data-docs-i18n="rel.tbl.contents">Contents</th>
            </tr>
          </thead>
          <tbody>
            <tr><td data-docs-i18n="rel.plat.macosApp">macOS Apple Silicon (<code>darwin/arm64</code>)</td><td><code>Animus-vX.Y.Z-darwin-arm64.tar.zst</code> / <code>.tar.gz</code></td><td data-docs-i18n="rel.cnt.macosApp">MyGo native Metal GPU <code>Animus.app</code> (<code>wiki.veritas.animus</code>, verified with <code>codesign --verify --deep --strict</code>)</td></tr>
            <tr><td data-docs-i18n="rel.plat.android">Android 8.0+ (<code>API 26–35</code>)</td><td><code>Animus-vX.Y.Z-android-universal.apk</code></td><td data-docs-i18n="rel.cnt.android">Native Kotlin + Jetpack Compose Material 3 client (<code>wiki.veritas.animus</code>; dual <code>stable</code>/<code>dev</code> flavors)</td></tr>
            <tr><td data-docs-i18n="rel.plat.macosCli">macOS Apple Silicon CLI/Daemon</td><td><code>animus-vX.Y.Z-aarch64-apple-darwin.tar.zst</code> / <code>.tar.gz</code></td><td data-docs-i18n="rel.cnt.cli">Route A <code>animus</code>, <code>animus-daemon -&gt; animus</code>, standalone <code>animus-hook</code></td></tr>
            <tr><td data-docs-i18n="rel.plat.linux64">Linux x86_64</td><td><code>animus-vX.Y.Z-x86_64-unknown-linux-gnu.tar.zst</code> / <code>.tar.gz</code></td><td data-docs-i18n="rel.cnt.cli">Route A <code>animus</code>, <code>animus-daemon -&gt; animus</code>, standalone <code>animus-hook</code></td></tr>
            <tr><td data-docs-i18n="rel.plat.linuxArm">Linux aarch64</td><td><code>animus-vX.Y.Z-aarch64-unknown-linux-gnu.tar.zst</code> / <code>.tar.gz</code></td><td data-docs-i18n="rel.cnt.cli">Route A <code>animus</code>, <code>animus-daemon -&gt; animus</code>, standalone <code>animus-hook</code></td></tr>
            <tr><td data-docs-i18n="rel.plat.sbom">SBOM &amp; Checksums</td><td><code>animus-vX.Y.Z-sbom.cdx.json</code> &amp; <code>SHA256SUMS</code></td><td data-docs-i18n="rel.cnt.sbom">CycloneDX 1.5 component inventory + SHA-256 digests covering every asset</td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="macos-install" data-docs-i18n="rel.h2.macos">macOS Apple Silicon — One-Command Install &amp; Rollback</h2>
      <p data-docs-i18n="rel.macos.p1"><code>scripts/install-stable-macos.sh</code> targets strictly the <code>stable</code> channel (<code>/Applications/Animus.app</code> &amp; <code>$HOME/.animus/</code>), prefers <code>.tar.zst</code> when <code>zstd</code> is available (seamlessly falling back to <code>.tar.gz</code>), verifies <code>SHA256SUMS</code> and <code>codesign --verify --deep --strict</code>, supports Route A Multicall symlinks (<code>animus-daemon -&gt; animus</code>), backs up <code>config.toml</code> and previous binaries under <code>$HOME/.animus/backups/</code>, and preserves <code>/Applications/Animus.prev.app</code> for instant atomic recovery without touching <code>Animus Dev.app</code>.</p>
      ${codeBlock("bash (macOS stable install)", `# Download installer from veritaswiki/animus
REPO="https://raw.githubusercontent.com/veritaswiki/animus"
curl -fsSL "$REPO/main/scripts/install-stable-macos.sh" \\
  -o install-stable-macos.sh
chmod +x install-stable-macos.sh

# Preview operations without modifying disk
./install-stable-macos.sh --version ${releaseTag} --dry-run

# Install verified stable release
./install-stable-macos.sh --version ${releaseTag}`, "codebar.macosInstall")}

      ${codeBlock("bash (macOS instant atomic rollback)", `# Atomically restore /Applications/Animus.prev.app,
# CLI/Daemon/Hook binaries & latest config backup
./install-stable-macos.sh --rollback`, "codebar.macosRollback")}

      <h2 id="android-install" data-docs-i18n="rel.h2.android">Android (<code>API 26–35</code>) — Verified APK Install</h2>
      <p data-docs-i18n="rel.android.p1">The official native Android client (<code>Animus.apk</code>, package ID <code>wiki.veritas.animus</code>) runs natively on Android 8.0 through Android 15 with minimal permissions (<code>INTERNET</code> and <code>ACCESS_NETWORK_STATE</code> only). Side-by-side <code>dev</code> builds use <code>wiki.veritas.animus.dev</code> (<code>Animus Dev</code>) so development and production data never collide.</p>
      ${codeBlock("bash (verify SHA256SUMS & install Android APK via ADB)", `VERSION="${releaseTag}"
BASE="https://github.com/veritaswiki/animus/releases/download/\${VERSION}"
APK="Animus-\${VERSION}-android-universal.apk"

curl -fsSL "\${BASE}/SHA256SUMS" -o SHA256SUMS
curl -fsSL "\${BASE}/\${APK}" -o "\${APK}"
grep "\${APK}$" SHA256SUMS | sha256sum -c -

# Install onto USB/wireless ADB device (or open APK directly on phone):
adb install -r "\${APK}"`, "codebar.androidInstall")}

      <h2 id="linux-install" data-docs-i18n="rel.h2.linux">Linux (<code>x86_64</code> / <code>aarch64</code>) — Verified Install &amp; Rollback</h2>
      ${codeBlock("bash (Linux stable install with backup)", `VERSION="${releaseTag}"
ARCH="$(uname -m)"
if [ "$ARCH" = "aarch64" ]; then
  TARGET="aarch64-unknown-linux-gnu"
else
  TARGET="x86_64-unknown-linux-gnu"
fi
BASE="https://github.com/veritaswiki/animus/releases/download/\${VERSION}"
ARCHIVE="animus-\${VERSION}-\${TARGET}.tar.gz"

TMP="$(mktemp -d)"
curl -fsSL "\${BASE}/SHA256SUMS" -o "\${TMP}/SHA256SUMS"
curl -fsSL "\${BASE}/\${ARCHIVE}" -o "\${TMP}/\${ARCHIVE}"
(cd "\${TMP}" && grep "\${ARCHIVE}$" SHA256SUMS | sha256sum -c -)

# Backup previous stable binaries before atomic swap
PREV="$HOME/.animus/backups/bin-prev"
mkdir -p "$PREV" "$HOME/.local/bin"
for b in animus-daemon animus-hook animus; do
  [ -f "$HOME/.local/bin/$b" ] && cp "$HOME/.local/bin/$b" "$PREV/$b"
done

tar -xzf "\${TMP}/\${ARCHIVE}" -C "\${TMP}"
install -m 0755 "\${TMP}/animus-daemon" "$HOME/.local/bin/animus-daemon"
install -m 0755 "\${TMP}/animus-hook" "$HOME/.local/bin/animus-hook"
install -m 0755 "\${TMP}/animus" "$HOME/.local/bin/animus"
rm -rf "\${TMP}"
systemctl --user restart animus-daemon.service || true`, "codebar.linuxInstall")}

      ${codeBlock("bash (Linux instant rollback)", `# Restore previous verified binaries and restart stable user daemon
for b in animus-daemon animus-hook animus; do
  install -m 0755 "$HOME/.animus/backups/bin-prev/$b" "$HOME/.local/bin/$b"
done
systemctl --user restart animus-daemon.service`, "codebar.linuxRollback")}
    `,
  };
}
