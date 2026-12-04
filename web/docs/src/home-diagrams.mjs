/**
 * Panoramic system topology SVG (`960x316`, fully bilingual, zero clipping) for the Animus homepage.
 */

export const TOPOLOGY_SVG = `<div class="diagram-box" role="img" aria-label="Animus Four-Platform &amp; Polycentric Field Topology Diagram">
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

  <rect x="14" y="16" width="224" height="126" rx="12" fill="var(--surface-2)" stroke="var(--border)" stroke-width="1.5"/>
  <text x="28" y="42" fill="var(--accent)" font-size="10.8" font-weight="700" font-family="var(--mono)" data-docs-i18n="topo.portal.kicker">PUBLIC PORTAL</text>
  <text x="28" y="66" fill="var(--text)" font-size="15" font-weight="700" font-family="var(--sans)">animus.wiki</text>
  <text x="28" y="90" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.portal.l1">Cloudflare Static Assets</text>
  <text x="28" y="111" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.portal.l2">Portal · 8-Ch Textbook · Releases</text>

  <rect x="14" y="160" width="224" height="140" rx="12" fill="var(--surface-2)" stroke="var(--border)" stroke-width="1.5"/>
  <text x="28" y="186" fill="var(--accent-2)" font-size="10.8" font-weight="700" font-family="var(--mono)" data-docs-i18n="topo.clients.kicker">FOUR-PLATFORM CLIENTS</text>
  <text x="28" y="210" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.clients.title">macOS · Android · Web · A2A</text>
  <text x="28" y="234" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="topo.clients.l1">MyGo Metal + Compose APK</text>
  <text x="28" y="255" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="topo.clients.l2">CF Access SSO + 30s Ticket</text>
  <text x="28" y="276" fill="var(--text-muted)" font-size="11" font-family="var(--sans)" data-docs-i18n="topo.clients.l3">NSRP v1 E2EE · A2A v1.0.1</text>

  <rect x="276" y="16" width="342" height="284" rx="14" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.6"/>
  <text x="294" y="42" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="topo.hub.kicker">CLOUDFLARE ZERO TRUST + WORKERS</text>
  <text x="294" y="66" fill="var(--text)" font-size="15" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.title">app.animus.wiki (Relay-Blind Hub)</text>

  <rect x="294" y="84" width="306" height="58" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="308" y="107" fill="var(--text)" font-size="12.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.c1.title">RegistryDO (SQLite Singleton)</text>
  <text x="308" y="127" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.hub.c1.sub">Ed25519 Keys · Cards · ACL · Tickets</text>

  <rect x="294" y="155" width="306" height="58" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="308" y="178" fill="var(--text)" font-size="12.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.c2.title">HarnessSessionDO (Per-Host Shard)</text>
  <text x="308" y="198" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.hub.c2.sub">WS Hibernation · Epoch Fencing · SSE</text>

  <rect x="294" y="226" width="306" height="58" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="308" y="249" fill="var(--text)" font-size="12.8" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.hub.c3.title">Relay-Blind Router + Guarded HITL</text>
  <text x="308" y="269" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.hub.c3.sub">0 Decryption Keys · Tier 1/2 GenUI</text>

  <rect x="658" y="16" width="288" height="132" rx="12" fill="var(--surface-2)" stroke="var(--warn-fg)" stroke-width="1.5"/>
  <text x="674" y="42" fill="var(--warn-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="topo.dev.kicker">NAT-PRIVATE HOST · CHANNEL: DEV</text>
  <text x="674" y="65" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.dev.title">animus-daemon-dev (Linux)</text>
  <text x="674" y="88" fill="var(--text-muted)" font-size="11.2" font-family="var(--mono)">127.0.0.1:17421 · ~/.animus-dev</text>
  <text x="674" y="109" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.dev.l2">Multi-ACP · Animus Field Loci</text>
  <text x="674" y="129" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.dev.l3">0 Public Ports · Outbound WSS Only</text>

  <rect x="658" y="168" width="288" height="132" rx="12" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.5"/>
  <text x="674" y="194" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="topo.stable.kicker">NAT-PRIVATE HOST · CHANNEL: STABLE</text>
  <text x="674" y="217" fill="var(--text)" font-size="13.5" font-weight="700" font-family="var(--sans)" data-docs-i18n="topo.stable.title">animus-daemon + MyGo (macOS)</text>
  <text x="674" y="240" fill="var(--text-muted)" font-size="11.2" font-family="var(--mono)">127.0.0.1:17420 · ~/.animus</text>
  <text x="674" y="261" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.stable.l2">Signed vX.Y.Z · Living Mitosis</text>
  <text x="674" y="281" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="topo.stable.l3">0 Public Ports · Outbound WSS Only</text>

  <path d="M238 79H270" stroke="var(--border-strong)" stroke-width="1.6" stroke-dasharray="4 3" marker-end="url(#topo-arrow-muted)"/>
  <path d="M242 230H270" stroke="var(--accent)" stroke-width="1.9" stroke-dasharray="4 3" marker-start="url(#topo-arrow-accent)" marker-end="url(#topo-arrow-accent)"/>
  <path d="M658 82H624" stroke="var(--warn-fg)" stroke-width="1.9" marker-end="url(#topo-arrow-warn)"/>
  <text x="639" y="72" fill="var(--warn-fg)" font-size="10" font-weight="700" font-family="var(--mono)" text-anchor="middle">WSS</text>
  <path d="M658 234H624" stroke="var(--ok-fg)" stroke-width="1.9" marker-end="url(#topo-arrow-ok)"/>
  <text x="639" y="224" fill="var(--ok-fg)" font-size="10" font-weight="700" font-family="var(--mono)" text-anchor="middle">WSS</text>
</svg>
</div>`;
