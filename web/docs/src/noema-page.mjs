/**
 * Animus Field & Animus Sovereign Cipher (NSRP v1 / `noema-cipher/v1`) reference specification
 * preserved at `/docs/noema/` for zero-404 backward compatibility.
 * Strictly zero inline `style=` attributes and zero external CDN references.
 */

const FIELD_MITOSIS_SVG = `<div class="diagram-box" role="img" aria-label="Animus Polycentric Field, Living Mitosis &amp; Relay-Blind E2EE Diagram">
<svg viewBox="0 0 920 304" fill="none" xmlns="http://www.w3.org/2000/svg">
  <defs>
    <marker id="noema-arrow-accent" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--accent)"/>
    </marker>
    <marker id="noema-arrow-ok" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M1 1.5L9 5L1 8.5Z" fill="var(--ok-fg)"/>
    </marker>
  </defs>

  <rect x="12" y="18" width="268" height="268" rx="12" fill="var(--surface-2)" stroke="var(--accent)" stroke-width="1.6"/>
  <text x="28" y="46" fill="var(--accent)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="noema.svg.col1.kicker">ANIMUS FIELD · ROOT PRIME</text>
  <text x="28" y="70" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.title">Animus Prime Locus (Depth 0)</text>
  <text x="28" y="92" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.sub">SovereigntyLease · Fencing Epoch #N</text>
  <rect x="28" y="108" width="236" height="68" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="40" y="131" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.c1.title">Offline Ed25519 Lineage Certs</text>
  <text x="40" y="150" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.c1.l1">Monotonic Capability Attenuation</text>
  <text x="40" y="167" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.c1.l2">Unbounded Parallel Forks (1..N)</text>
  <rect x="28" y="190" width="236" height="78" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="40" y="213" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.c2.title">Animus Cipher (NSRP v1)</text>
  <text x="40" y="232" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.c2.l1">X25519 Ephemeral + Double Ratchet</text>
  <text x="40" y="250" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col1.c2.l2">ChaCha20-Poly1305 Cognitive AAD</text>

  <rect x="322" y="18" width="276" height="268" rx="12" fill="var(--surface-2)" stroke="var(--border-strong)" stroke-width="1.5"/>
  <text x="338" y="46" fill="var(--accent-2)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="noema.svg.col2.kicker">CLOUDFLARE WORKERS + DO RELAY</text>
  <text x="338" y="70" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.title">Strictly Relay-Blind Router</text>
  <text x="338" y="92" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.sub">Zero Decryption Keys · relayBlind: true</text>
  <rect x="338" y="108" width="244" height="72" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="350" y="131" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.c1.title">Opaque Sealed Envelope Routing</text>
  <text x="350" y="150" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.c1.l1">Validates Protocol + 64-Hex Prefix</text>
  <text x="350" y="168" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.c1.l2">Forwards Ciphertext Untouched</text>
  <rect x="338" y="194" width="244" height="74" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="350" y="217" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.c2.title">Zero Trust Human Sovereignty</text>
  <text x="350" y="236" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.c2.l1">CF Access Guarded Spawn / Promote</text>
  <text x="350" y="254" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col2.c2.l2">RFC 9457 Problem Details + Trace</text>

  <rect x="640" y="18" width="268" height="268" rx="12" fill="var(--surface-2)" stroke="var(--ok-fg)" stroke-width="1.6"/>
  <text x="656" y="46" fill="var(--ok-fg)" font-size="11" font-weight="700" font-family="var(--mono)" data-docs-i18n="noema.svg.col3.kicker">LIVING MITOSIS · 0 DROPPED</text>
  <text x="656" y="70" fill="var(--text)" font-size="14" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.title">Shadow &amp; Parallel Loci</text>
  <text x="656" y="92" fill="var(--text-muted)" font-size="11.5" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.sub">Instant Acting Prime Failover</text>
  <rect x="656" y="108" width="236" height="72" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="668" y="131" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.c1.title">1. Shadow Spawn &amp; Checkpoint</text>
  <text x="668" y="150" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.c1.l1">2. Acting Prime Lease (Epoch N+1)</text>
  <text x="668" y="168" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.c1.l2">3. Live Primary Binary Upgrade</text>
  <rect x="656" y="194" width="236" height="74" rx="9" fill="var(--surface)" stroke="var(--border)"/>
  <text x="668" y="217" fill="var(--text)" font-size="12.2" font-weight="700" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.c2.title">4. Delta Sync &amp; Reclaim (N+2)</text>
  <text x="668" y="236" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.c2.l1">Probe Failure → Auto-Rollback</text>
  <text x="668" y="254" fill="var(--text-muted)" font-size="11.2" font-family="var(--sans)" data-docs-i18n="noema.svg.col3.c2.l2">0 Dropped Requests Invariant</text>

  <path d="M283 148H319" stroke="var(--accent)" stroke-width="2" marker-start="url(#noema-arrow-accent)" marker-end="url(#noema-arrow-accent)"/>
  <path d="M601 148H637" stroke="var(--ok-fg)" stroke-width="2" marker-start="url(#noema-arrow-ok)" marker-end="url(#noema-arrow-ok)"/>
</svg>
</div>`;

export function createNoemaPage(codeBlock) {
  return {
    outPath: "docs/noema/index.html",
    title: "Animus Field & Sovereign Cipher (NSRP v1) — Polycentric Architecture",
    titleI18nKey: "page.title.noema",
    description:
      "First-principles specification of the Animus Field polycentric intelligence runtime, unbounded parallel loci with fluid sovereignty, Living Mitosis zero-downtime hot upgrades, and Animus Sovereign Cipher (NSRP v1 / noema-cipher/v1) relay-blind E2EE.",
    activeHref: "/docs/noema/",
    isDocsPage: true,
    isTextbookPage: false,
    i18nChunk: "noema",
    content: `
      <div class="callout">
        <strong data-docs-i18n="docs.tbBanner.title">Part of the Complete Animus Textbook</strong>
        <span data-docs-i18n="noema.tbBanner.body">Wire constants such as <code>noema-cipher/v1</code> and <code>/api/noema/*</code> remain preserved for backward compatibility. For formal proofs and worked examples:</span>
        <a href="/textbook/ch01/" data-docs-i18n="noema.tbBanner.l1">Ch 1 (Animus Field)</a> ·
        <a href="/textbook/ch04/" data-docs-i18n="noema.tbBanner.l2">Ch 4 (NSRP v1 Cipher)</a> ·
        <a href="/textbook/ch05/" data-docs-i18n="noema.tbBanner.l3">Ch 5 (Living Mitosis)</a>
      </div>

      <h1 data-docs-i18n="noema.h1">Animus Field &amp; Sovereign Cipher (<code>NSRP v1</code>)</h1>
      <p data-docs-i18n="noema.lead">
        Rather than treating an AI runtime as a single fragile daemon bound to one machine and static bearer secrets, the <strong>Animus Field</strong> models the runtime as a
        <strong>polycentric autonomous intelligence field</strong>: one continuous cryptographic identity projected across arbitrary parallel <strong>Loci</strong>,
        upgraded live via <strong>Living Mitosis</strong>, and protected end-to-end by <strong>Animus Sovereign Cipher</strong> (NSRP v1, wire protocol constant <code>noema-cipher/v1</code>).
      </p>

      ${FIELD_MITOSIS_SVG}

      <h2 id="polycentric-field" data-docs-i18n="noema.h2.field">1. Animus Field Philosophy &amp; Fluid Sovereignty</h2>
      <p data-docs-i18n="noema.field.p1">
        Traditional agent orchestrators hardcode a static master/worker hierarchy: if the master restarts or upgrades, active sessions drop; if a worker diverges, split-brain writes corrupt shared memory.
        Animus replaces rigid master/slave roles with <strong>Fluid Sovereignty</strong> anchored by strictly monotonic <strong>Fencing Epochs</strong>:
      </p>
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead>
            <tr>
              <th data-docs-i18n="noema.tbl.role">Locus Role</th>
              <th data-docs-i18n="noema.tbl.sovereign">Sovereign</th>
              <th data-docs-i18n="noema.tbl.purpose">Purpose in the Animus Field</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>prime</code></td><td data-docs-i18n="common.yes">Yes</td><td data-docs-i18n="noema.role.prime">Holds active <code>SovereigntyLease</code> at the highest Fencing Epoch; coordinates writes and lineage delegation.</td></tr>
            <tr><td><code>acting_prime</code></td><td data-docs-i18n="common.yes">Yes</td><td data-docs-i18n="noema.role.actingPrime">Temporary sovereign stand-in (typically a verified Shadow during Living Mitosis or automatic failover).</td></tr>
            <tr><td><code>shadow</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="noema.role.shadow">Hot-standby incarnation synced via encrypted cognitive checkpoints, eligible for instant zero-downtime promotion.</td></tr>
            <tr><td><code>fork</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="noema.role.fork">Parallel cognitive branch spawned for isolated coding, verification, or exploration with attenuated capabilities.</td></tr>
            <tr><td><code>standby</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="noema.role.standby">Warm verified locus parked after yielding Prime sovereignty back to an upgraded primary.</td></tr>
            <tr><td><code>draining</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="noema.role.draining">Gracefully finishing in-flight turns prior to retiring or handing off sovereignty.</td></tr>
            <tr><td><code>retired</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="noema.role.retired">Cleanly decommissioned locus excluded from active parallel field routing.</td></tr>
          </tbody>
        </table>
      </div>
      <div class="callout ok">
        <strong data-docs-i18n="noema.callout.epoch.title">Monotonic Fencing Epoch Invariant</strong>
        <span data-docs-i18n="noema.callout.epoch.body">Every sovereignty transfer issues an Ed25519-signed <code>SovereigntyLease</code> (wire domain <code>noema-sovereignty-lease-v1</code>) with a strictly increasing <code>fencingEpoch</code>. Any stale daemon or superseded locus presenting an older epoch is fenced automatically — eliminating split-brain mutations without requiring a central lock server.</span>
      </div>

      <h2 id="parallel-loci" data-docs-i18n="noema.h2.loci">2. Unbounded Parallel Loci &amp; Offline Lineage Delegation</h2>
      <p data-docs-i18n="noema.loci.p1">
        An Animus Field imposes <strong>no artificial small cap</strong> on parallel loci (<code>count &gt;= 1</code>, up to 65,535 per spawn directive).
        Any locus with <code>canSpawn = true</code> can spawn child forks or shadows locally or across enrolled Mesh hosts using <strong>offline Ed25519 lineage certificates</strong> (<code>LocusLineageCert</code>, wire domain <code>noema-lineage-cert-v1</code>):
      </p>
      <ul>
        <li data-docs-i18n="noema.loci.li1"><strong>Monotonic Capability Attenuation</strong>: every delegated certificate MUST satisfy <code>isCapabilitySubset(child, parent)</code> across <code>canSpawn</code>, <code>canPromotePrime</code>, <code>canReadMemory</code>, <code>canMutateCode</code>, and <code>canHotUpgrade</code>. Privilege escalation is mathematically rejected during verification.</li>
        <li data-docs-i18n="noema.loci.li2"><strong>Zero Online CA Bottleneck</strong>: peers verify arbitrary-depth lineage chains offline against the field root public key and <code>revocationEpoch</code>.</li>
        <li data-docs-i18n="noema.loci.li3"><strong>Fluid Promotion</strong>: any active locus holding <code>canPromotePrime = true</code> can be promoted to <code>Prime</code> in one tap via <code>POST /api/noema/loci/:locusId/promote</code>, draining the previous Prime cleanly.</li>
      </ul>

      <h2 id="living-mitosis" data-docs-i18n="noema.h2.mitosis">3. Living Mitosis — Zero-Downtime Shadow Handover Hot Upgrade</h2>
      <p data-docs-i18n="noema.mitosis.p1">
        Restarting a live daemon to install a new binary normally severs active agent turns. <strong>Living Mitosis</strong> treats binary upgrades like biological cell division: the runtime splits into a verified twin, transfers live sovereignty in <code>27 ms</code> while upgrading the original binary, syncs encrypted state deltas back, and reclaims sovereignty — guaranteeing <code>droppedRequests === 0</code>:
      </p>
      <ol>
        <li data-docs-i18n="noema.mitosis.li1"><strong><code>preparing</code> &rarr; <code>shadow_spawning</code></strong>: snapshot the current cognitive frame and spawn a hot-standby Shadow locus with an attenuated <code>LocusLineageCert</code>.</li>
        <li data-docs-i18n="noema.mitosis.li2"><strong><code>checkpoint_streaming</code> &rarr; <code>shadow_verifying</code></strong>: stream an E2EE <code>NoemaSealedEnvelope</code> checkpoint over the relay; Shadow verifies <code>cognitivePrefixHash</code> and session state parity.</li>
        <li data-docs-i18n="noema.mitosis.li3"><strong><code>shadow_acting_prime</code></strong>: issue <code>SovereigntyLease</code> at <code>Epoch N+1</code> to Shadow so it serves 100% of live traffic while Primary drains.</li>
        <li data-docs-i18n="noema.mitosis.li4"><strong><code>primary_upgrading</code></strong>: atomically replace and launch the upgraded Primary binary while Shadow handles all incoming requests uninterrupted.</li>
        <li data-docs-i18n="noema.mitosis.li5"><strong><code>delta_sync_back</code> &rarr; <code>primary_reclaimed</code></strong>: stream encrypted delta state back to the upgraded Primary, verify readiness probes, and reclaim sovereignty at <code>Epoch N+2</code> with <strong>0 dropped requests</strong>.</li>
        <li data-docs-i18n="noema.mitosis.li6"><strong>Automatic Failover (<code>rolled_back_to_shadow</code>)</strong>: if the upgraded candidate fails readiness checks, Primary aborts promotion and Shadow retains <code>ActingPrime</code> seamlessly — still achieving <strong>0 dropped requests</strong>.</li>
      </ol>

      <h2 id="noema-cipher" data-docs-i18n="noema.h2.cipher">4. Animus Sovereign Cipher (<code>NSRP v1</code> / <code>noema-cipher/v1</code>)</h2>
      <p data-docs-i18n="noema.cipher.p1">
        Static shared secrets and bearer tokens break down in a polycentric cloud-relayed system because any intermediate proxy or leaked long-term key exposes past and future agent thoughts.
        <strong>Animus Sovereign Cipher</strong> (NSRP v1 — <em>Noetic Sovereign Ratchet Protocol</em>, wire identifier <code>noema-cipher/v1</code>) eliminates static encryption keys from first principles:
      </p>
      <ul>
        <li data-docs-i18n="noema.cipher.li1"><strong>Offline Lineage + Ephemeral X25519 + Hybrid PQ Slot</strong>: peers mutually authenticate via Ed25519 <code>LocusLineageCert</code> chains (<code>noema-handshake-init-v1</code> / <code>noema-handshake-ack-v1</code>), derive session secrets via ephemeral X25519 Diffie-Hellman + HKDF-SHA256, and reserve an explicit post-quantum hybrid KEM slot (<code>ml-kem-768-slot-reserved</code>).</li>
        <li data-docs-i18n="noema.cipher.li2"><strong>Double Ratchet Forward Secrecy</strong>: every cognitive envelope advances a monotonic <code>ratchetStep</code> and optionally rotates <code>dhRatchetPkB64</code>, ensuring both forward secrecy and post-compromise healing.</li>
        <li data-docs-i18n="noema.cipher.li3"><strong>Cognitive AAD Binding (<code>noema-envelope-aad-v1</code>)</strong>: ChaCha20-Poly1305 AEAD (96-bit nonce) authenticates an RFC 8785 JCS canonical AAD binding <code>protocol</code>, <code>envelopeId</code>, <code>fieldRootId</code>, <code>sessionId</code>, <code>senderLocusId</code>, <code>receiverLocusId</code>, <code>fencingEpoch</code>, <code>ratchetStep</code>, <code>cognitivePrefixHash</code> (64-hex), <code>taskLineageHash</code>, and <code>sentAt</code>. Tampering with routing, epoch, or cognitive context immediately invalidates the Poly1305 tag.</li>
        <li data-docs-i18n="noema.cipher.li4"><strong>Strictly Relay-Blind Cloudflare Routing (<code>relayBlind: true</code>)</strong>: Cloudflare Workers and Durable Objects validate envelope headers and route opaque <code>ciphertextB64</code> to the owning host's <code>HarnessSessionDO</code>. The Relay <strong>never holds decryption keys</strong>, never calls decrypt, and automatically redacts <code>ciphertextB64</code> and <code>nonceB64</code> from all structured logs.</li>
      </ul>

      <h2 id="noema-api" data-docs-i18n="noema.h2.api">5. Animus Field Relay &amp; Control Plane Endpoints</h2>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="noema.api.th.endpoint">Endpoint (wire compatibility <code>/api/v1/noema/*</code>)</th>
              <th data-docs-i18n="noema.api.th.auth">Auth Policy</th>
              <th data-docs-i18n="noema.api.th.resp">Responsibility</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>GET /api/noema/topology</code></td><td data-docs-i18n="noema.api.auth.human">Human CF Access</td><td data-docs-i18n="noema.api.r1">Aggregate online polycentric field topology, Fencing Epoch, active loci, and Living Mitosis runs</td></tr>
            <tr><td><code>POST /api/noema/envelopes</code></td><td data-docs-i18n="noema.api.auth.humanOrPeer">Human CF Access or Peer Ed25519 JWT + ACL</td><td data-docs-i18n="noema.api.r2">Validate header and forward opaque <code>NoemaSealedEnvelope</code> relay-blind (<code>relayBlind: true</code>)</td></tr>
            <tr><td><code>POST /api/noema/loci/spawn</code></td><td data-docs-i18n="noema.api.auth.humanOnly">Human-only CF Access</td><td data-docs-i18n="noema.api.r3">Spawn <code>1..N</code> parallel forks or shadows with attenuated lineage certificates</td></tr>
            <tr><td><code>POST /api/noema/loci/:locusId/promote</code></td><td data-docs-i18n="noema.api.auth.humanOnly">Human-only CF Access</td><td data-docs-i18n="noema.api.r4">Promote an eligible locus to Prime under a strictly monotonic Fencing Epoch lease</td></tr>
            <tr><td><code>POST /api/noema/loci/:locusId/retire</code></td><td data-docs-i18n="noema.api.auth.humanOnly">Human-only CF Access</td><td data-docs-i18n="noema.api.r5">Gracefully drain and retire a non-sovereign locus from active field routing</td></tr>
            <tr><td><code>POST /api/noema/mitosis</code></td><td data-docs-i18n="noema.api.auth.humanOnly">Human-only CF Access</td><td data-docs-i18n="noema.api.r6">Trigger Living Mitosis zero-downtime hot upgrade or auto-rollback readiness drill</td></tr>
          </tbody>
        </table>
      </div>

      ${codeBlock("bash (inspect Animus Field topology & trigger Living Mitosis via Relay)", `# Inspect aggregated multi-host Animus Field topology
curl -fsS https://app.example.com/api/noema/topology \\
  -H "Cf-Access-Jwt-Assertion: <human-access-jwt>"

# Spawn 5 parallel attenuated forks on a connected host
curl -fsS -X POST https://app.example.com/api/noema/loci/spawn \\
  -H "content-type: application/json" \\
  -H "Cf-Access-Jwt-Assertion: <human-access-jwt>" \\
  -d '{"count":5,"role":"fork"}'

# Execute Living Mitosis zero-downtime upgrade (or set simulateCandidateFailure:true for rollback drill)
curl -fsS -X POST https://app.example.com/api/noema/mitosis \\
  -H "content-type: application/json" \\
  -H "Cf-Access-Jwt-Assertion: <human-access-jwt>" \\
  -d '{"keepShadowStandby":true,"simulateCandidateFailure":false}'`, "codebar.noemaApi")}
    `,
  };
}
