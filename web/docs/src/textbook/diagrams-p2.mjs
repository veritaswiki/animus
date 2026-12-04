/**
 * Custom bilingual architectural SVGs for Textbook Chapters 05–08.
 */

function arrowDefs(prefix) {
  return `<defs>
    <marker id="${prefix}-accent" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--accent)"/>
    </marker>
    <marker id="${prefix}-ok" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--ok-fg)"/>
    </marker>
    <marker id="${prefix}-warn" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--warn-fg)"/>
    </marker>
    <marker id="${prefix}-muted" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--text-subtle)"/>
    </marker>
  </defs>`;
}

export const CH05_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 5: Living Mitosis 7-Stage Zero-Downtime Handover and Fail-Closed Auto-Rollback">
<svg viewBox="0 0 880 326" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch05")}

  <text x="16" y="26" fill="var(--text-subtle)" font-size="10.8" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch05.svg.topK">7-STAGE LIVING MITOSIS HANDOVER (MEASURED 27 ms SWITCH · 0 DROPPED REQUESTS)</text>

  <rect x="16" y="42" width="132" height="68" rx="9" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="82" y="65" fill="var(--accent)" font-size="10.5" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.k1">01 · EPOCH E</text>
  <text x="82" y="88" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.s1">Preparing</text>

  <rect x="166" y="42" width="144" height="68" rx="9" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="238" y="65" fill="var(--accent)" font-size="10.5" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.k2">02 · REAL PORT</text>
  <text x="238" y="88" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.s2">ShadowSpawn</text>

  <rect x="328" y="42" width="166" height="68" rx="9" fill="var(--surface-2)" stroke="var(--accent)"/>
  <text x="411" y="65" fill="var(--accent)" font-size="10.5" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.k3">03 · NSRP #1</text>
  <text x="411" y="88" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.s3">Checkpoint E2EE</text>

  <rect x="512" y="42" width="154" height="68" rx="9" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="589" y="65" fill="var(--accent)" font-size="10.5" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.k4">04 · PROBE</text>
  <text x="589" y="88" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.s4">ShadowVerify</text>

  <rect x="684" y="42" width="180" height="68" rx="9" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.7"/>
  <text x="774" y="65" fill="var(--ok-fg)" font-size="10.5" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.k5">05 · EPOCH E+1</text>
  <text x="774" y="88" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch05.svg.s5">ShadowActingPrime</text>

  <path d="M148 76H162" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch05-accent)"/>
  <path d="M310 76H324" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch05-accent)"/>
  <path d="M494 76H508" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch05-accent)"/>
  <path d="M666 76H680" stroke="var(--ok-fg)" stroke-width="1.6" marker-end="url(#ch05-ok)"/>

  <rect x="16" y="156" width="286" height="72" rx="10" fill="var(--surface)" stroke="var(--accent)" stroke-width="1.5"/>
  <text x="32" y="181" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch05.svg.k6">06 · PRIMARY UPGRADING</text>
  <text x="32" y="205" fill="var(--text)" font-size="12.5" font-weight="600" font-family="var(--sans)" data-docs-i18n="tb.ch05.svg.s6">Candidate Swap + Readiness Check</text>

  <rect x="358" y="142" width="506" height="68" rx="10" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.6"/>
  <text x="374" y="167" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch05.svg.okK">07 · READY → DELTA SYNC (NSRP #2 DH REKEY) → EPOCH E+2</text>
  <text x="374" y="191" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch05.svg.okT">PrimaryReclaimed · Shadow → Standby · dropped_requests = 0</text>

  <rect x="358" y="232" width="506" height="72" rx="10" fill="var(--surface-2)" stroke="var(--warn-fg)" stroke-width="1.6"/>
  <text x="374" y="257" fill="var(--warn-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch05.svg.rbK">FAIL-CLOSED AUTO-ROLLBACK → EPOCH E+1 RETAINED</text>
  <text x="374" y="281" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch05.svg.rbT">RolledBackToShadow · Shadow stays Sovereign · dropped_requests = 0</text>

  <path d="M774 110V128H159V150" stroke="var(--accent)" stroke-width="1.7" marker-end="url(#ch05-accent)"/>
  <path d="M302 180H352" stroke="var(--ok-fg)" stroke-width="1.8" marker-end="url(#ch05-ok)"/>
  <path d="M302 204H330V268H352" stroke="var(--warn-fg)" stroke-width="1.8" marker-end="url(#ch05-warn)"/>
</svg>
</div>`;

export const CH06_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 6: Autonomous Self-Evolution Loop, 4-Layer Gates and Permanent Visual Gate">
<svg viewBox="0 0 880 318" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch06")}

  <rect x="16" y="22" width="252" height="74" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="32" y="48" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch06.svg.k1">STAGE 1 · SCAN</text>
  <text x="32" y="72" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch06.svg.s1">Self-Critique Scanner</text>

  <rect x="314" y="22" width="252" height="74" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="330" y="48" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch06.svg.k2">STAGE 2 · PATCH</text>
  <text x="330" y="72" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch06.svg.s2">Isolated evolve/auto-* Tree</text>

  <rect x="612" y="22" width="252" height="74" rx="10" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.6"/>
  <text x="628" y="48" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch06.svg.k3">STAGE 3 · 4 GATES</text>
  <text x="628" y="72" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch06.svg.s3">Privacy + 11 Arch + Tests + Replay</text>

  <rect x="612" y="138" width="252" height="82" rx="10" fill="var(--surface-2)" stroke="var(--warn-fg)" stroke-width="1.7"/>
  <text x="628" y="162" fill="var(--warn-fg)" font-size="10.8" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch06.svg.s4k">STAGE 4 · VISUAL GATE</text>
  <text x="628" y="184" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch06.svg.s4t">Carbon High / Neon XHigh</text>
  <text x="628" y="205" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch06.svg.s4s">HY &amp; fast models fail-closed</text>

  <rect x="314" y="138" width="252" height="82" rx="10" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.6"/>
  <text x="330" y="162" fill="var(--ok-fg)" font-size="10.8" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch06.svg.s5k">STAGE 5 · GUARDED HITL</text>
  <text x="330" y="184" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch06.svg.s5t">Human EdDSA Attestation</text>
  <text x="330" y="205" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">diffSha256 + Kill Date</text>

  <rect x="16" y="138" width="252" height="82" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="32" y="162" fill="var(--accent)" font-size="10.8" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch06.svg.s6k">STAGE 6 · WATCHDOG</text>
  <text x="32" y="184" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch06.svg.s6t">Hot Reload + Auto-Revert</text>
  <text x="32" y="205" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">revert_rate &gt; base + thresh</text>

  <rect x="16" y="248" width="848" height="52" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="440" y="279" fill="var(--text-muted)" font-size="11.2" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch06.svg.law">Gravity Descent: C7/C8 Rust &amp; Hooks (0 tax) &gt; C6 Lazy Skills &gt; C5 MCP (&lt;=2) &gt; C1..C4 Prompts (&lt;=3KB)</text>

  <path d="M268 59H308" stroke="var(--accent)" stroke-width="1.8" marker-end="url(#ch06-accent)"/>
  <path d="M566 59H606" stroke="var(--accent)" stroke-width="1.8" marker-end="url(#ch06-accent)"/>
  <path d="M738 96V132" stroke="var(--warn-fg)" stroke-width="1.8" marker-end="url(#ch06-warn)"/>
  <path d="M612 179H572" stroke="var(--ok-fg)" stroke-width="1.8" marker-end="url(#ch06-ok)"/>
  <path d="M314 179H274" stroke="var(--accent)" stroke-width="1.8" marker-end="url(#ch06-accent)"/>
  <path d="M142 138V102" stroke="var(--text-subtle)" stroke-width="1.5" stroke-dasharray="4 3" marker-end="url(#ch06-muted)"/>
</svg>
</div>`;

export const CH07_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 7: Four-Platform Native, Mobile and Edge Client Architecture">
<svg viewBox="0 0 880 318" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch07")}

  <rect x="16" y="18" width="198" height="96" rx="10" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.5"/>
  <text x="30" y="42" fill="var(--accent)" font-size="10.5" font-weight="700" font-family="var(--mono)">macOS · APPLE SILICON</text>
  <text x="30" y="65" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)">MyGo Metal GPU</text>
  <text x="30" y="87" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.p1">Zero-CGO · Animus.app</text>
  <text x="30" y="103" fill="var(--text-muted)" font-size="10.5" font-family="var(--mono)">Untrusted WebView</text>

  <rect x="232" y="18" width="198" height="96" rx="10" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.5"/>
  <text x="246" y="42" fill="var(--ok-fg)" font-size="10.5" font-weight="700" font-family="var(--mono)">ANDROID · API 26–35</text>
  <text x="246" y="65" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)">Kotlin + Compose M3</text>
  <text x="246" y="87" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.p2">Native Animus.apk</text>
  <text x="246" y="103" fill="var(--text-muted)" font-size="10.5" font-family="var(--mono)">stable / dev flavors</text>

  <rect x="448" y="18" width="198" height="96" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="462" y="42" fill="var(--accent)" font-size="10.5" font-weight="700" font-family="var(--mono)">CLOUDFLARE EDGE</text>
  <text x="462" y="65" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)">Web SPA (74.94 KiB)</text>
  <text x="462" y="87" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.p3">Workers + SQLite DO</text>
  <text x="462" y="103" fill="var(--text-muted)" font-size="10.5" font-family="var(--mono)">Null-Origin Tier 2</text>

  <rect x="664" y="18" width="200" height="96" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="678" y="42" fill="var(--warn-fg)" font-size="10.5" font-weight="700" font-family="var(--mono)">LINUX / macOS CLI</text>
  <text x="678" y="65" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)">Route A Multicall</text>
  <text x="678" y="87" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.p4">animus + animus-hook</text>
  <text x="678" y="103" fill="var(--text-muted)" font-size="10.5" font-family="var(--mono)">2.62 MiB zstd -19</text>

  <rect x="16" y="146" width="848" height="46" rx="9" fill="var(--surface)" stroke="var(--accent)" stroke-width="1.5"/>
  <text x="440" y="174" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch07.svg.bus">GOLDEN CONTRACTS SSOT (Rust · Go · Kotlin · TS) &amp; DaemonStreamEvent BUS</text>

  <rect x="16" y="220" width="268" height="80" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="32" y="246" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch07.svg.u1k">STREAMING ERGONOMICS</text>
  <text x="32" y="268" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.u1t">Paced rAF + Smart Sticky Scroll</text>
  <text x="32" y="288" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.u1s">Instant yield on user scroll-up</text>

  <rect x="306" y="220" width="268" height="80" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="322" y="246" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch07.svg.u2k">3-LAYER DISCLOSURE</text>
  <text x="322" y="268" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.u2t">Summary → Tool Group → Diff</text>
  <text x="322" y="288" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.u2s">Zero raw JSON transcript flood</text>

  <rect x="596" y="220" width="268" height="80" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)"/>
  <text x="612" y="246" fill="var(--warn-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch07.svg.u3k">VISUAL RESTRAINT</text>
  <text x="612" y="268" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.u3t">90/10 Neutral · Zero-Pill</text>
  <text x="612" y="288" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch07.svg.u3s">De-cluttered rail + 4-panel right</text>

  <path d="M115 114V140" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch07-accent)"/>
  <path d="M331 114V140" stroke="var(--ok-fg)" stroke-width="1.6" marker-end="url(#ch07-ok)"/>
  <path d="M547 114V140" stroke="var(--text-subtle)" stroke-width="1.6" marker-end="url(#ch07-muted)"/>
  <path d="M764 114V140" stroke="var(--text-subtle)" stroke-width="1.6" marker-end="url(#ch07-muted)"/>
  <path d="M150 192V214" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch07-accent)"/>
  <path d="M440 192V214" stroke="var(--ok-fg)" stroke-width="1.6" marker-end="url(#ch07-ok)"/>
  <path d="M730 192V214" stroke="var(--warn-fg)" stroke-width="1.6" marker-end="url(#ch07-warn)"/>
</svg>
</div>`;

export const CH08_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 8: Dual-Channel Isolation, Zero-Unsafe Perimeter and Supply-Chain Verification">
<svg viewBox="0 0 880 318" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch08")}

  <rect x="16" y="18" width="260" height="282" rx="12" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="32" y="44" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch08.svg.c1k">DUAL-CHANNEL ISOLATION</text>
  <rect x="32" y="60" width="228" height="96" rx="8" fill="var(--surface)" stroke="var(--warn-fg)"/>
  <text x="44" y="83" fill="var(--warn-fg)" font-size="12" font-weight="700" font-family="var(--mono)">CHANNEL: dev</text>
  <text x="44" y="104" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">~/.animus-dev/ · :17421</text>
  <text x="44" y="123" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">wiki.veritas.animus.dev</text>
  <text x="44" y="142" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.devS">Animus Dev.app / APK</text>
  <rect x="32" y="176" width="228" height="108" rx="8" fill="var(--surface)" stroke="var(--ok-fg)"/>
  <text x="44" y="199" fill="var(--ok-fg)" font-size="12" font-weight="700" font-family="var(--mono)">CHANNEL: stable</text>
  <text x="44" y="220" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">~/.animus/ · :17420</text>
  <text x="44" y="239" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">wiki.veritas.animus</text>
  <text x="44" y="258" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.stbS">Signed Tags + N-1 Rollback</text>

  <rect x="312" y="18" width="256" height="282" rx="12" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.6"/>
  <text x="328" y="44" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch08.svg.c2k">0-UNSAFE LOCAL DEFENSE</text>
  <rect x="328" y="64" width="224" height="62" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="340" y="87" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.d1t">0600 UDS peer_cred()</text>
  <text x="340" y="107" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.d1s">Kernel UID match · 0 unsafe</text>
  <rect x="328" y="140" width="224" height="62" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="340" y="163" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.d2t">Per-Boot 0600 Bearer</text>
  <text x="340" y="183" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.d2s">Constant-time token verify</text>
  <rect x="328" y="216" width="224" height="68" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="340" y="239" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.d3t">DNS Rebinding &amp; CSRF</text>
  <text x="340" y="259" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.d3s">Loopback Host + Origin guard</text>

  <rect x="604" y="18" width="260" height="282" rx="12" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.6"/>
  <text x="620" y="44" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch08.svg.c3k">SUPPLY-CHAIN PIPELINE</text>
  <rect x="620" y="64" width="228" height="46" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="632" y="92" fill="var(--text)" font-size="11.8" font-weight="600" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.p1">1. 40-Hex SHA Pinned Actions</text>
  <rect x="620" y="122" width="228" height="46" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="632" y="150" fill="var(--text)" font-size="11.8" font-weight="600" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.p2">2. Route A Multicall + zstd -19</text>
  <rect x="620" y="180" width="228" height="46" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="632" y="208" fill="var(--text)" font-size="11.8" font-weight="600" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.p3">3. CycloneDX 1.5 + SHA256SUMS</text>
  <rect x="620" y="238" width="228" height="46" rx="8" fill="var(--surface)" stroke="var(--ok-fg)"/>
  <text x="632" y="266" fill="var(--ok-fg)" font-size="11.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch08.svg.p4">4. Atomic N-1 + launchctl</text>

  <path d="M276 160H306" stroke="var(--ok-fg)" stroke-width="1.8" marker-end="url(#ch08-ok)"/>
  <path d="M568 160H598" stroke="var(--accent)" stroke-width="1.8" marker-end="url(#ch08-accent)"/>
</svg>
</div>`;
