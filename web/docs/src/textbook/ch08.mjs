/**
 * Textbook Chapter 8 (`/textbook/ch08/`):
 * Supply-Chain Security, Dual-Channel Isolation & Production Operations.
 */
import {
  codeBlock,
  tbChapterHeader,
  tbDef,
  tbDiagram,
  tbExample,
  tbFormula,
  tbTakeaways,
  tbTheorem,
} from "../helpers.mjs";
import { CH08_SVG } from "./diagrams-p2.mjs";

export function createCh08Page() {
  return {
    outPath: "textbook/ch08/index.html",
    title: "Chapter 8: Supply-Chain Security, Dual-Channel & Prod Ops — Animus Textbook",
    titleI18nKey: "page.title.tbCh08",
    description:
      "Physical dev/stable isolation matrix, Route A Multicall + zstd -19 compression (2.62 MiB), CycloneDX 1.5 SBOM, 40-hex SHA pinned GitHub Actions, zero-unsafe Rust UDS peer_cred(), per-boot 0600 Bearer token, DNS rebinding/CSRF guards, and N-1 atomic rollback with launchctl kickstart -k.",
    activeHref: "/textbook/ch08/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch08",
    i18nChunk: "tb-ch08",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch08.kicker",
        kickerEn: "CHAPTER 08 · PART III: SECURITY & PRODUCTION OPS",
        titleKey: "tb.ch08.title",
        titleEn: "Supply-Chain Security, Dual-Channel Isolation &amp; Production Ops",
        leadKey: "tb.ch08.lead",
        leadEn:
          "How Animus hardens every byte from commit SHA to user machine: physical <code>dev</code>/<code>stable</code> separation, <strong>2.62 MiB</strong> Route A <code>zstd -19</code> packaging, <strong>zero-unsafe</strong> Rust kernel <code>peer_cred()</code> authentication, localhost DNS-rebinding defense, and one-command N-1 atomic rollback.",
        meta: [
          { key: "tb.ch08.m1", html: "2.62 MiB Rust zstd -19" },
          { key: "tb.ch08.m2", html: "0 unsafe Rust" },
          { key: "tb.ch08.m3", html: "40-Hex SHA + CycloneDX 1.5" },
        ],
      })}

      <h2 id="dual-channel" data-docs-i18n="tb.ch08.h2.channels">8.1 Physical Dual-Channel Isolation Matrix (<code>dev</code> vs. <code>stable</code>)</h2>
      <p data-docs-i18n="tb.ch08.ch.p1">
        Running development experiments against the same socket, config file, or app bundle as daily-driver production inevitably corrupts working keys or kills live sessions. Animus enforces hard <strong>physical channel isolation</strong> verified at process boot by <code>ChannelSpec::ensure_isolated</code>:
      </p>
      ${tbDiagram("tb.ch08.fig1", "Figure 8.1 — Dual-channel physical isolation, zero-unsafe localhost security perimeter, and verified supply-chain release pipeline.", CH08_SVG)}
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch08.tbl.dim">Boundary Dimension</th>
              <th><code>dev</code></th>
              <th><code>stable</code></th>
            </tr>
          </thead>
          <tbody>
            <tr><td data-docs-i18n="tb.ch08.r1">Profile Directory (<code>0700</code>)</td><td><code>~/.animus-dev/</code></td><td><code>~/.animus/</code></td></tr>
            <tr><td data-docs-i18n="tb.ch08.r2">Local HTTP/2 + SSE Port</td><td><code>127.0.0.1:17421</code></td><td><code>127.0.0.1:17420</code></td></tr>
            <tr><td data-docs-i18n="tb.ch08.r3">Unix Domain Socket (<code>0600</code>)</td><td><code>~/.animus-dev/run/animus-daemon.sock</code></td><td><code>~/.animus/run/animus-daemon.sock</code></td></tr>
            <tr><td data-docs-i18n="tb.ch08.r4">macOS &amp; Android Bundle ID</td><td><code>wiki.veritas.animus.dev</code></td><td><code>wiki.veritas.animus</code></td></tr>
            <tr><td data-docs-i18n="tb.ch08.r5">Service Unit / LaunchAgent</td><td><code>animus-daemon-dev.service</code> / <code>.dev.daemon.plist</code></td><td><code>animus-daemon.service</code> / <code>.daemon.plist</code></td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="supply-chain" data-docs-i18n="tb.ch08.h2.supply">8.2 Route A Multicall, <code>zstd -19</code>, CycloneDX 1.5 SBOM &amp; 40-Hex SHA</h2>
      <p data-docs-i18n="tb.ch08.sup.p1">
        Shipping separate unshared Rust binaries for CLI and daemon duplicates Tokio, Axum, TLS, and protocol tables twice. <strong>Route A Multicall</strong> dispatches on <code>argv[0]</code> inside a single stripped LTO binary (<code>animus</code> + relative symlink <code>animus-daemon -&gt; animus</code>) while keeping <code>animus-hook</code> as an independent <code>1.36 ms</code> zero-async executable—shrinking the full Rust release archive under <code>zstd -19</code> to just <strong>2.62 MiB</strong>.
      </p>
      <ul>
        <li data-docs-i18n="tb.ch08.sup.li1"><strong>40-Hex Commit SHA Pinning (Gate 11)</strong>: Every external <code>uses:</code> in <code>.github/workflows/*.yml</code> is pinned to an immutable 40-character hexadecimal git commit SHA (never mutable tags like <code>@v4</code>), defeating upstream tag-hijacking attacks.</li>
        <li data-docs-i18n="tb.ch08.sup.li2"><strong>CycloneDX 1.5 SBOM &amp; <code>SHA256SUMS</code></strong>: Every release workflow generates <code>animus-vX.Y.Z-sbom.cdx.json</code> covering Rust, Go, Android, and Web components and binds every tarball, <code>Animus.app</code>, <code>Animus.apk</code>, and SBOM into one signed <code>SHA256SUMS</code> manifest.</li>
      </ul>

      <h2 id="zero-unsafe-perimeter" data-docs-i18n="tb.ch08.h2.perimeter">8.3 Zero-Unsafe Localhost Security Perimeter</h2>
      <p data-docs-i18n="tb.ch08.per.p1">
        Even a localhost-only daemon faces three local threat vectors: sibling OS users on shared servers, malicious browser tabs attempting DNS rebinding against <code>127.0.0.1:17420</code>, and cross-site POST CSRF requests. Every Rust crate enforces <code>#![forbid(unsafe_code)]</code> (Gate 9) and defends localhost via three layered controls in <code>crates/animus-daemon/src/{server,security_mw}.rs</code>:
      </p>
      ${tbDef(
        "tb.ch08.def1.lbl",
        "DEFINITION 8.1",
        "tb.ch08.def1.title",
        "Zero-Unsafe UDS peer_cred() + Per-Boot Bearer + DNS/CSRF Guard",
        `<ul>
          <li data-docs-i18n="tb.ch08.def1.li1"><strong>Kernel <code>peer_cred()</code> UID Verification</strong>: Every incoming Unix Domain Socket stream calls safe Rust <code>stream.peer_cred()</code> (zero <code>unsafe</code>) and drops the socket unless kernel-verified <code>cred.uid() == expected_uid</code>, attaching extension <code>UdsTransportVerified</code> only on exact UID match.</li>
          <li data-docs-i18n="tb.ch08.def1.li2"><strong>Per-Boot <code>0600</code> Bearer Token</strong>: At startup, <code>animus-daemon</code> mints a fresh cryptographic bearer token written atomically to <code>&lt;profile&gt;/run/daemon.token</code> (<code>0600</code>) and verified on TCP requests using zero-unsafe constant-time XOR comparison (<code>constant_time_eq</code>).</li>
          <li data-docs-i18n="tb.ch08.def1.li3"><strong>DNS Rebinding &amp; CSRF Middleware</strong>: Rejects any HTTP <code>Host</code> outside <code>{127.0.0.1, localhost, [::1], animus.local}</code>, rejects non-loopback browser <code>Origin</code> headers and <code>Sec-Fetch-Site: cross-site</code>, caps bodies at <code>2 MiB</code>, and injects <code>X-Frame-Options: DENY</code> plus W3C <code>traceparent</code>.</li>
        </ul>`,
      )}
      ${tbFormula(
        "tb.ch08.f1.lbl",
        "EQUATION 8.1 — LOCALHOST ACCEPTANCE PREDICATE (ZERO UNSAFE)",
        `AcceptLocal(req)  <==>  LoopbackHost(req.Host)
                        AND SafeOriginAndFetchSite(req)
                        AND ( UdsPeerCredUidMatches(req)
                              OR ConstantTimeEq(req.Bearer, boot_token_0600)
                              OR req.path in { "/healthz", "/.well-known/agent-card.json" } )`,
      )}

      <h2 id="atomic-rollback" data-docs-i18n="tb.ch08.h2.rollback">8.4 N-1 Atomic Rollback &amp; LaunchAgent Recovery</h2>
      ${tbTheorem(
        "tb.ch08.thm1.lbl",
        "INVARIANT 8.1 · ONE-COMMAND RECOVERY",
        "tb.ch08.thm1.title",
        "Non-Destructive N-1 Atomic Upgrade &amp; Rollback Guarantee",
        `<p data-docs-i18n="tb.ch08.thm1.p1">Before swapping any stable binary or macOS bundle, <code>scripts/install-stable-macos.sh</code> verifies <code>SHA256SUMS</code> and <code>codesign --verify --deep --strict</code>, snapshots <code>config.toml</code> and previous binaries under <code>$HOME/.animus/backups/</code>, and moves the prior app bundle to <code>/Applications/Animus.prev.app</code>. Running <code>--rollback</code> atomically restores the prior verified binaries, config, and app bundle, then executes <code>launchctl kickstart -k gui/$(id -u)/wiki.veritas.animus.daemon</code> to resume clean service immediately—without ever touching <code>Animus Dev.app</code> or <code>~/.animus-dev/</code>. ∎</p>`,
      )}

      ${tbExample(
        "tb.ch08.ex1.lbl",
        "WORKED EXAMPLE 8.1",
        "tb.ch08.ex1.title",
        "Blocking a Malicious Browser Tab DNS Rebinding Attack",
        `<p data-docs-i18n="tb.ch08.ex1.p1">Suppose an attacker's domain <code>evil.example.com</code> rebinds its DNS A-record to <code>127.0.0.1</code> and submits a browser <code>fetch("http://evil.example.com:17420/api/v1/hot-reload", { method: "POST" })</code>:</p>
        <ol>
          <li data-docs-i18n="tb.ch08.ex1.li1"><code>security_mw.rs</code> inspects <code>Host: evil.example.com:17420</code>, fails <code>is_loopback_host()</code>, and immediately aborts with <code>403 Forbidden</code> before routing reaches any handler.</li>
          <li data-docs-i18n="tb.ch08.ex1.li2">Even if a cross-site page targets <code>http://127.0.0.1:17420</code> directly, <code>Origin: https://evil.example.com</code> and <code>Sec-Fetch-Site: cross-site</code> fail CSRF verification—and the request lacks the per-boot <code>0600</code> Bearer token in <code>~/.animus/run/daemon.token</code>. Three independent barriers fail closed.</li>
        </ol>`,
      )}

      ${codeBlock("bash (verify release checksums, rollback macOS stable, and restart LaunchAgent)", `# 1. Verify downloaded artifacts against published SHA256SUMS:
shasum -a 256 -c SHA256SUMS --ignore-missing

# 2. One-command N-1 atomic rollback on macOS stable channel:
./install-stable-macos.sh --rollback

# 3. Deterministic LaunchAgent restart on macOS stable (never touches .dev plist):
launchctl kickstart -k "gui/$(id -u)/wiki.veritas.animus.daemon"`, "codebar.tbCh08Ops")}

      ${tbTakeaways([
        { key: "tb.ch08.tk1", html: "Physical <code>dev</code>/<code>stable</code> separation eliminates accidental cross-channel contamination across macOS, Android, and Linux." },
        { key: "tb.ch08.tk2", html: "Route A Multicall + <code>zstd -19</code> (<code>2.62 MiB</code>), 40-hex SHA pinned workflows, and CycloneDX 1.5 SBOM provide auditable, compact supply-chain integrity." },
        { key: "tb.ch08.tk3", html: "Zero-unsafe UDS <code>peer_cred()</code>, per-boot <code>0600</code> Bearer auth, DNS-rebinding/CSRF guards, and N-1 atomic rollback make Animus production-ready out of the box." },
      ])}
    `,
  };
}
