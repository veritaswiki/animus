/**
 * Custom bilingual architectural SVGs for Textbook Cover + Chapters 01–04.
 * Every SVG uses generous box widths, centered or padded text, semantic CSS tokens,
 * and clean directional arrowheads with zero clipping in both English and zh-CN.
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
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--border-strong)"/>
    </marker>
  </defs>`;
}

export const BOOK_DEPS_SVG = `<div class="diagram-box" role="img" aria-label="Animus 8-Chapter Textbook Dependency Graph">
<svg viewBox="0 0 880 306" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("dep")}

  <text x="16" y="24" fill="var(--text-subtle)" font-size="10.5" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.svg.dep.l1">PART I · RUNTIME &amp; COGNITION FOUNDATIONS</text>
  <rect x="16" y="34" width="256" height="64" rx="10" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.5"/>
  <text x="32" y="59" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)">CH 01</text>
  <text x="32" y="81" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c1">Polycentric Field &amp; Epochs</text>

  <rect x="312" y="34" width="256" height="64" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="328" y="59" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)">CH 02</text>
  <text x="328" y="81" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c2">Multi-ACP &amp; Dual-Plane</text>

  <rect x="608" y="34" width="256" height="64" rx="10" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="624" y="59" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)">CH 03</text>
  <text x="624" y="81" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c3">4-Layer Cognitive Memory</text>

  <text x="16" y="128" fill="var(--text-subtle)" font-size="10.5" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.svg.dep.l2">PART II · SOVEREIGNTY, MITOSIS &amp; SELF-EVOLUTION</text>
  <rect x="16" y="138" width="256" height="64" rx="10" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.5"/>
  <text x="32" y="163" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)">CH 04</text>
  <text x="32" y="185" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c4">Sovereign Cipher (NSRP v1)</text>

  <rect x="312" y="138" width="256" height="64" rx="10" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.5"/>
  <text x="328" y="163" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)">CH 05</text>
  <text x="328" y="185" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c5">Parallel Loci &amp; Mitosis</text>

  <rect x="608" y="138" width="256" height="64" rx="10" fill="var(--surface-2)" stroke="var(--warn-fg)" stroke-width="1.5"/>
  <text x="624" y="163" fill="var(--warn-fg)" font-size="11" font-weight="700" font-family="var(--mono)">CH 06</text>
  <text x="624" y="185" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c6">Self-Evolution &amp; Visual Gate</text>

  <text x="16" y="232" fill="var(--text-subtle)" font-size="10.5" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.svg.dep.l3">PART III · MULTI-PLATFORM DELIVERY &amp; PRODUCTION OPS</text>
  <rect x="16" y="242" width="404" height="54" rx="10" fill="var(--surface)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="32" y="264" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)">CH 07</text>
  <text x="32" y="284" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c7">Four-Platform Native, Mobile &amp; Edge UI</text>

  <rect x="460" y="242" width="404" height="54" rx="10" fill="var(--surface)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="476" y="264" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)">CH 08</text>
  <text x="476" y="284" fill="var(--text)" font-size="13" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.svg.dep.c8">Supply Chain, Dual-Channel &amp; Prod Ops</text>

  <path d="M272 66H306" stroke="var(--accent)" stroke-width="1.7" marker-end="url(#dep-accent)"/>
  <path d="M568 66H602" stroke="var(--accent)" stroke-width="1.7" marker-end="url(#dep-accent)"/>
  <path d="M144 98V132" stroke="var(--ok-fg)" stroke-width="1.7" marker-end="url(#dep-ok)"/>
  <path d="M272 170H306" stroke="var(--ok-fg)" stroke-width="1.7" marker-end="url(#dep-ok)"/>
  <path d="M568 170H602" stroke="var(--warn-fg)" stroke-width="1.7" marker-end="url(#dep-warn)"/>
  <path d="M736 98V132" stroke="var(--border-strong)" stroke-width="1.5" stroke-dasharray="4 3" marker-end="url(#dep-muted)"/>
  <path d="M440 202V236" stroke="var(--border-strong)" stroke-width="1.5" stroke-dasharray="4 3" marker-end="url(#dep-muted)"/>
  <path d="M736 202V236" stroke="var(--border-strong)" stroke-width="1.5" stroke-dasharray="4 3" marker-end="url(#dep-muted)"/>
  <path d="M424 269H454" stroke="var(--accent)" stroke-width="1.7" marker-start="url(#dep-accent)" marker-end="url(#dep-accent)"/>
</svg>
</div>`;

export const CH01_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 1: Animus Field Fluid Sovereignty State Machine and Fencing Epochs">
<svg viewBox="0 0 880 318" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch01")}

  <rect x="20" y="20" width="210" height="72" rx="10" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.8"/>
  <text x="125" y="47" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.primeK">SOVEREIGN · EPOCH E</text>
  <text x="125" y="71" fill="var(--text)" font-size="14.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.prime">Prime Locus</text>

  <rect x="334" y="20" width="212" height="72" rx="10" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.8"/>
  <text x="440" y="47" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.actingK">SOVEREIGN · EPOCH E+1</text>
  <text x="440" y="71" fill="var(--text)" font-size="14.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.acting">ActingPrime</text>

  <rect x="648" y="20" width="212" height="72" rx="10" fill="var(--surface)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="754" y="47" fill="var(--text-muted)" font-size="11" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.shadowK">HOT STANDBY · SYNCED</text>
  <text x="754" y="71" fill="var(--text)" font-size="14.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.shadow">Shadow Locus</text>

  <rect x="20" y="136" width="210" height="66" rx="10" fill="var(--surface)" stroke="var(--warn-fg)" stroke-width="1.5"/>
  <text x="125" y="162" fill="var(--warn-fg)" font-size="11" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.drainK">GRACEFUL HANDOFF</text>
  <text x="125" y="185" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.drain">Draining</text>

  <rect x="334" y="136" width="212" height="66" rx="10" fill="var(--surface)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="440" y="162" fill="var(--text-muted)" font-size="11" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.standbyK">WARM POOL</text>
  <text x="440" y="185" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.standby">Standby</text>

  <rect x="648" y="136" width="212" height="66" rx="10" fill="var(--surface)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="754" y="162" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.forkK">ATTENUATED 1..N</text>
  <text x="754" y="185" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.fork">Fork Loci</text>

  <path d="M234 56H328" stroke="var(--accent)" stroke-width="1.8" marker-start="url(#ch01-accent)" marker-end="url(#ch01-accent)"/>
  <text x="281" y="45" fill="var(--text-muted)" font-size="10.5" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.edge1">lease++</text>

  <path d="M648 56H552" stroke="var(--ok-fg)" stroke-width="1.8" marker-end="url(#ch01-ok)"/>
  <text x="600" y="45" fill="var(--ok-fg)" font-size="10.5" font-family="var(--mono)" text-anchor="middle" data-docs-i18n="tb.ch01.svg.edge2">failover</text>

  <path d="M125 92V130" stroke="var(--warn-fg)" stroke-width="1.7" marker-end="url(#ch01-warn)"/>
  <path d="M230 169H328" stroke="var(--border-strong)" stroke-width="1.6" marker-end="url(#ch01-muted)"/>
  <path d="M440 92V130" stroke="var(--border-strong)" stroke-width="1.6" stroke-dasharray="4 3" marker-end="url(#ch01-muted)"/>
  <path d="M754 92V130" stroke="var(--border-strong)" stroke-width="1.6" stroke-dasharray="4 3" marker-end="url(#ch01-muted)"/>
  <path d="M648 169H552" stroke="var(--border-strong)" stroke-width="1.6" stroke-dasharray="4 3" marker-end="url(#ch01-muted)"/>

  <rect x="20" y="232" width="840" height="68" rx="10" fill="var(--surface-2)" stroke="var(--border)" stroke-width="1.5"/>
  <text x="40" y="258" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch01.svg.fenceTitle">MONOTONIC FENCING EPOCH INVARIANT (Ed25519 SovereigntyLease)</text>
  <text x="40" y="282" fill="var(--text-muted)" font-size="12" font-family="var(--mono)" data-docs-i18n="tb.ch01.svg.fenceBody">Epoch E-1 [REJECTED]  &lt;  Epoch E [DRAINING]  &lt;  Epoch E+1 [ACTIVE SOVEREIGN]  =&gt;  Split-Brain = 0</text>
</svg>
</div>`;

export const CH02_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 2: Dual-Plane Execution and Universal Multi-ACP Provider Registry">
<svg viewBox="0 0 880 318" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch02")}

  <rect x="16" y="20" width="232" height="278" rx="12" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.6"/>
  <text x="32" y="46" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch02.svg.c1k">DATA PLANE · 1.36 ms</text>
  <text x="32" y="70" fill="var(--text)" font-size="14.5" font-weight="700" font-family="var(--sans)">animus-hook</text>
  <text x="32" y="92" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c1sub">Zero-Async Rust Binary</text>
  <rect x="32" y="110" width="200" height="72" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="44" y="133" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c1b1t">6 Lifecycle Hooks</text>
  <text x="44" y="153" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">Pre/PostTool · Stop</text>
  <text x="44" y="170" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">Session · PreInvoke</text>
  <rect x="32" y="196" width="200" height="84" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="44" y="219" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c1b2t">Hard Red Line</text>
  <text x="44" y="239" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c1b2a">0 tokio / 0 axum / 0 TLS</text>
  <text x="44" y="259" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c1b2b">Fail-Safe 0600 UDS IPC</text>

  <rect x="292" y="20" width="276" height="278" rx="12" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.6"/>
  <text x="308" y="46" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch02.svg.c2k">CONTROL PLANE · RESIDENT</text>
  <text x="308" y="70" fill="var(--text)" font-size="14.5" font-weight="700" font-family="var(--sans)">animus-daemon</text>
  <rect x="308" y="90" width="244" height="58" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="320" y="113" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c2b1t">Control MCP (HTTP)</text>
  <text x="320" y="133" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c2b1s">&lt;= 2 tools · &lt; 900 schema tokens</text>
  <rect x="308" y="160" width="244" height="58" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="320" y="183" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c2b2t">Data MCP (animus-mcp.sock)</text>
  <text x="320" y="203" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c2b2s">0 API token tax · N external servers</text>
  <rect x="308" y="230" width="244" height="52" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="320" y="251" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c2b3t">Approval Bridge &amp; Goal Loop</text>
  <text x="320" y="270" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c2b3s">Live permission + multi-turn driver</text>

  <rect x="612" y="20" width="252" height="278" rx="12" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="628" y="46" fill="var(--accent-2)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch02.svg.c3k">UNIVERSAL MULTI-ACP</text>
  <text x="628" y="70" fill="var(--text)" font-size="14.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.c3t">6 Isolated Providers</text>
  <rect x="628" y="90" width="220" height="44" rx="7" fill="var(--surface)" stroke="var(--accent)"/>
  <text x="640" y="109" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)">Antigravity (agy acp)</text>
  <text x="640" y="125" fill="var(--warn-fg)" font-size="10.2" font-family="var(--mono)">--process-per-session | 0 --agent</text>
  <rect x="628" y="144" width="220" height="32" rx="7" fill="var(--surface)" stroke="var(--border)"/>
  <text x="640" y="164" fill="var(--text)" font-size="11.8" font-family="var(--sans)">Claude Code · Codex</text>
  <rect x="628" y="186" width="220" height="32" rx="7" fill="var(--surface)" stroke="var(--border)"/>
  <text x="640" y="206" fill="var(--text)" font-size="11.8" font-family="var(--sans)">Pi · OpenCode · Custom ACP</text>
  <rect x="628" y="230" width="220" height="52" rx="7" fill="var(--surface)" stroke="var(--warn-fg)"/>
  <text x="640" y="250" fill="var(--warn-fg)" font-size="11.2" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch02.svg.guardT">QUOTA-TRAP DUAL GUARD</text>
  <text x="640" y="269" fill="var(--text-muted)" font-size="10.8" font-family="var(--sans)" data-docs-i18n="tb.ch02.svg.guardS">Compile Gate 3 + Runtime Reject</text>

  <path d="M248 158H286" stroke="var(--ok-fg)" stroke-width="1.9" marker-end="url(#ch02-ok)"/>
  <text x="269" y="146" fill="var(--ok-fg)" font-size="10" font-weight="700" font-family="var(--mono)" text-anchor="middle">UDS</text>
  <path d="M572 158H606" stroke="var(--accent)" stroke-width="1.9" marker-start="url(#ch02-accent)" marker-end="url(#ch02-accent)"/>
  <text x="590" y="146" fill="var(--accent)" font-size="10" font-weight="700" font-family="var(--mono)" text-anchor="middle">ACP</text>
</svg>
</div>`;

export const CH03_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 3: Four-Layer Cognitive Memory Fabric and KV-Cache Prefix Stability">
<svg viewBox="0 0 880 318" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch03")}

  <rect x="16" y="18" width="848" height="82" rx="11" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.6"/>
  <text x="32" y="42" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch03.svg.l1k">LAYER 1 · HOT WORKING ATTENTION FRAME (&lt;= 3072 B)</text>
  <rect x="32" y="52" width="510" height="36" rx="7" fill="var(--surface)" stroke="var(--ok-fg)" stroke-width="1.4"/>
  <text x="46" y="75" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch03.svg.l1s">Stable Prefix (Identity + Invariants) → SHA-256 prefix_hash [KV-Cache HIT]</text>
  <rect x="556" y="52" width="292" height="36" rx="7" fill="var(--surface)" stroke="var(--warn-fg)" stroke-width="1.4"/>
  <text x="570" y="75" fill="var(--text-muted)" font-size="12" font-family="var(--sans)" data-docs-i18n="tb.ch03.svg.l1d">Dynamic Tail (Active Turn / Recall)</text>

  <rect x="16" y="122" width="554" height="92" rx="11" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="32" y="146" fill="var(--text)" font-size="11.5" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch03.svg.l2k">LAYER 2 · CAUSAL MEMORY GRAPH (CausalMemoryEdge)</text>
  <rect x="32" y="158" width="96" height="40" rx="7" fill="var(--surface)" stroke="var(--border)"/>
  <text x="80" y="183" fill="var(--text)" font-size="11.5" font-weight="600" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch03.svg.n1">Symptom</text>
  <rect x="148" y="158" width="104" height="40" rx="7" fill="var(--surface)" stroke="var(--border)"/>
  <text x="200" y="183" fill="var(--text)" font-size="11.5" font-weight="600" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch03.svg.n2">RootCause</text>
  <rect x="272" y="158" width="104" height="40" rx="7" fill="var(--surface)" stroke="var(--accent)"/>
  <text x="324" y="183" fill="var(--accent-strong)" font-size="11.5" font-weight="700" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch03.svg.n3">Invariant</text>
  <rect x="396" y="158" width="158" height="40" rx="7" fill="var(--surface)" stroke="var(--border)"/>
  <text x="475" y="183" fill="var(--text)" font-size="11.5" font-weight="600" font-family="var(--sans)" text-anchor="middle" data-docs-i18n="tb.ch03.svg.n4">Verify + BlastRadius</text>
  <path d="M128 178H144" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch03-accent)"/>
  <path d="M252 178H268" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch03-accent)"/>
  <path d="M376 178H392" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch03-accent)"/>

  <rect x="592" y="122" width="272" height="92" rx="11" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.5"/>
  <text x="608" y="146" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch03.svg.decK">DECAY &amp; IMMUNITY</text>
  <text x="608" y="172" fill="var(--text)" font-size="12.5" font-weight="700" font-family="var(--mono)">u' = u * 0.5^(t / 14d)</text>
  <text x="608" y="196" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="tb.ch03.svg.decS">Immune if prevented_failures &gt;= 2</text>

  <rect x="16" y="234" width="414" height="68" rx="11" fill="var(--surface)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="32" y="258" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch03.svg.l3k">LAYER 3 · PROGRESSIVE SKILL INDEX</text>
  <text x="32" y="283" fill="var(--text)" font-size="12.5" font-family="var(--sans)" data-docs-i18n="tb.ch03.svg.l3s">L0 Summary (Index) → L1 Outline → L2 Full URI (Lazy)</text>

  <rect x="450" y="234" width="414" height="68" rx="11" fill="var(--surface)" stroke="var(--warn-fg)" stroke-width="1.5"/>
  <text x="466" y="258" fill="var(--warn-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch03.svg.l4k">LAYER 4 · FEDERATED PROMOTION GATE</text>
  <text x="466" y="283" fill="var(--text)" font-size="12.5" font-family="var(--sans)" data-docs-i18n="tb.ch03.svg.l4s">Only AttributionVerdict == attributed may promote</text>

  <path d="M293 122V105" stroke="var(--accent)" stroke-width="1.6" marker-end="url(#ch03-accent)"/>
  <path d="M223 234V219" stroke="var(--border-strong)" stroke-width="1.5" stroke-dasharray="4 3" marker-end="url(#ch03-muted)"/>
  <path d="M656 234V219" stroke="var(--warn-fg)" stroke-width="1.5" marker-end="url(#ch03-warn)"/>
</svg>
</div>`;

export const CH04_SVG = `<div class="diagram-box" role="img" aria-label="Chapter 4: Animus Sovereign Cipher (NSRP v1) Relay-Blind E2EE Protocol">
<svg viewBox="0 0 880 326" fill="none" xmlns="http://www.w3.org/2000/svg">
  ${arrowDefs("ch04")}

  <rect x="16" y="18" width="256" height="290" rx="12" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.6"/>
  <text x="32" y="44" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch04.svg.c1k">SENDER LOCUS (DEPTH D)</text>
  <text x="32" y="67" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.c1t">Zeroized Keystore (0600)</text>
  <rect x="32" y="84" width="224" height="54" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="44" y="106" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.s1t">1. Lineage Cert Chain</text>
  <text x="44" y="125" fill="var(--text-muted)" font-size="11" font-family="var(--mono)">caps(child) &lt;= caps(parent)</text>
  <rect x="32" y="150" width="224" height="62" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="44" y="172" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.s2t">2. X25519 + PQ KEM Slot</text>
  <text x="44" y="191" fill="var(--text-muted)" font-size="10.8" font-family="var(--mono)">HKDF + ml-kem-768-reserved</text>
  <rect x="32" y="224" width="224" height="68" rx="8" fill="var(--surface)" stroke="var(--ok-fg)"/>
  <text x="44" y="246" fill="var(--ok-fg)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.s3t">3. Double Ratchet AEAD</text>
  <text x="44" y="266" fill="var(--text-muted)" font-size="10.8" font-family="var(--mono)">ChaCha20-Poly1305 + AAD</text>
  <text x="44" y="283" fill="var(--text-muted)" font-size="10.8" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.s3s">DH rotate /16 · Zeroize keys</text>

  <rect x="316" y="18" width="248" height="290" rx="12" fill="var(--surface-2)" stroke="var(--warn-fg)" stroke-width="1.5"/>
  <text x="332" y="44" fill="var(--warn-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch04.svg.c2k">EDGE RELAY · ZERO KEYS</text>
  <text x="332" y="67" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.c2t">relayBlind: true</text>
  <rect x="332" y="92" width="216" height="84" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="344" y="115" fill="var(--text)" font-size="12" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.r1t">Metadata Validation Only</text>
  <text x="344" y="135" fill="var(--text-muted)" font-size="10.8" font-family="var(--mono)">protocol: noema-cipher/v1</text>
  <text x="344" y="153" fill="var(--text-muted)" font-size="10.8" font-family="var(--mono)">64-hex prefix &amp; aadDigest</text>
  <text x="344" y="169" fill="var(--text-muted)" font-size="10.8" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.r1s">Redacts ciphertext in logs</text>
  <rect x="332" y="194" width="216" height="98" rx="8" fill="var(--surface)" stroke="var(--warn-fg)"/>
  <text x="344" y="218" fill="var(--warn-fg)" font-size="11.5" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch04.svg.r2t">OPAQUE CIPHERTEXT</text>
  <text x="344" y="241" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.r2l1">Cannot read thoughts</text>
  <text x="344" y="261" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.r2l2">Cannot forge epoch/AAD</text>
  <text x="344" y="281" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.r2l3">Routes to HarnessSessionDO</text>

  <rect x="608" y="18" width="256" height="290" rx="12" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.6"/>
  <text x="624" y="44" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="tb.ch04.svg.c3k">RECEIVER LOCUS (DEPTH D')</text>
  <text x="624" y="67" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.c3t">5-Class Adversarial Reject</text>
  <rect x="624" y="88" width="224" height="204" rx="8" fill="var(--surface)" stroke="var(--border)"/>
  <text x="636" y="114" fill="var(--text)" font-size="11.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.v1">1. Replay Step Rejected</text>
  <text x="636" y="148" fill="var(--text)" font-size="11.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.v2">2. Stale Epoch Fenced</text>
  <text x="636" y="182" fill="var(--text)" font-size="11.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.v3">3. Prefix Drift Rejected</text>
  <text x="636" y="216" fill="var(--text)" font-size="11.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.v4">4. Locus Crosstalk Blocked</text>
  <text x="636" y="250" fill="var(--text)" font-size="11.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="tb.ch04.svg.v5">5. Bit-Flip AEAD Fails</text>
  <text x="636" y="278" fill="var(--ok-fg)" font-size="10.8" font-family="var(--mono)">cipher-selftest: 5/5 PASS</text>

  <path d="M276 164H310" stroke="var(--accent)" stroke-width="1.9" marker-start="url(#ch04-accent)" marker-end="url(#ch04-accent)"/>
  <path d="M568 164H602" stroke="var(--ok-fg)" stroke-width="1.9" marker-start="url(#ch04-ok)" marker-end="url(#ch04-ok)"/>
</svg>
</div>`;
