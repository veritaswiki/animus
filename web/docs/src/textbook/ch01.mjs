/**
 * Textbook Chapter 1 (`/textbook/ch01/`):
 * First Principles of Polycentric Living Runtimes.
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
import { CH01_SVG } from "./diagrams-p1.mjs";

export function createCh01Page() {
  return {
    outPath: "textbook/ch01/index.html",
    title: "Chapter 1: First Principles of Polycentric Living Runtimes — Animus Textbook",
    titleI18nKey: "page.title.tbCh01",
    description:
      "Critique of single-process and master-worker agents; formal definition of Animus Field, Sovereign Locus, fluid role automaton, monotonic Fencing Epochs, and split-brain impossibility.",
    activeHref: "/textbook/ch01/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch01",
    i18nChunk: "tb-ch01",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch01.kicker",
        kickerEn: "CHAPTER 01 · PART I: RUNTIME FOUNDATIONS",
        titleKey: "tb.ch01.title",
        titleEn: "First Principles of Polycentric Living Runtimes",
        leadKey: "tb.ch01.lead",
        leadEn:
          "Why single-process chatbot loops and static master–worker orchestrators fail under continuous operation—and how the <strong>Animus Field</strong> replaces fragile process identity with cryptographic identity, fluid sovereignty, and strictly monotonic Fencing Epochs.",
        meta: [
          { key: "tb.ch01.m1", html: "Formal Model" },
          { key: "tb.ch01.m2", html: "Theorem 1.1 Proof" },
          { key: "tb.ch01.m3", html: "Worked Epoch Fencing Case" },
        ],
      })}

      <h2 id="critique" data-docs-i18n="tb.ch01.h2.critique">1.1 Critique of Single-Process &amp; Master–Worker Stereotypes</h2>
      <p data-docs-i18n="tb.ch01.crit.p1">
        Most agent frameworks borrow two legacy abstractions from request/response web servers: the <strong>ephemeral single-process assistant</strong> and the <strong>rigid master–worker cluster</strong>. Both assumptions break catastrophically once an autonomous intelligence operates across days, hosts, and live self-upgrades:
      </p>
      <ul>
        <li data-docs-i18n="tb.ch01.crit.li1"><strong>Fatal Process-Identity Coupling</strong>: When cognitive identity equals one OS PID on one machine, upgrading the binary, rebooting a laptop, or migrating across hosts kills in-flight reasoning turns and fractures working memory.</li>
        <li data-docs-i18n="tb.ch01.crit.li2"><strong>Master–Worker Fragility</strong>: Hardcoding one asymmetric leader makes every restart a global outage. Worse, if a network partition separates a stale leader from its replacement, both processes continue writing conflicting memory mutations—causing silent split-brain corruption.</li>
        <li data-docs-i18n="tb.ch01.crit.li3"><strong>Static Secret Exposure</strong>: Distributing ambient API keys or static bearer strings across workers turns any single compromised branch into a total takeover of the entire fleet.</li>
      </ul>

      <h2 id="formal-field" data-docs-i18n="tb.ch01.h2.field">1.2 Formal Definition: Animus Field &amp; Sovereign Locus</h2>
      <p data-docs-i18n="tb.ch01.field.p1">
        Animus resolves these structural failures by separating <em>who the intelligence is</em> from <em>where it currently executes</em>. A running Animus system is never a single process; it is a cryptographically anchored field manifested simultaneously across one or more execution points called <strong>Loci</strong>.
      </p>
      ${tbDef(
        "tb.ch01.def1.lbl",
        "DEFINITION 1.1",
        "tb.ch01.def1.title",
        "Animus Field (Polycentric Autonomous Intelligence Field)",
        `<p data-docs-i18n="tb.ch01.def1.p1">An <strong>Animus Field</strong> is a 4-tuple <code>F = (field_root_id, pk_root, L, E)</code> anchored in an out-of-repo Ed25519 root keypair <code>(sk_root, pk_root)</code>, where <code>field_root_id = "noema-field-" || hex_16(SHA-256(pk_root))</code> (wire compatibility prefix), <code>L = {L_0, L_1, ..., L_n}</code> is a dynamically unbounded set of active <strong>Loci</strong>, and <code>E ∈ ℕ</code> is the strictly monotonic global <strong>Fencing Epoch</strong>.</p>`,
      )}
      ${tbDef(
        "tb.ch01.def2.lbl",
        "DEFINITION 1.2",
        "tb.ch01.def2.title",
        "Sovereign Locus Descriptor",
        `<p data-docs-i18n="tb.ch01.def2.p1">Each <strong>Locus</strong> <code>L_i</code> is an isolated execution incarnation (either a lightweight real-port loopback node or a dedicated OS child daemon process) parameterized by its own <code>(ed25519_pk, x25519_pk)</code> keypair, offline delegation chain <code>C_i</code> back to <code>pk_root</code>, capability bitmask <code>caps_i</code>, active cognitive prefix hash <code>H_prefix</code>, and fluid role <code>r_i ∈ R</code>.</p>`,
      )}

      <h2 id="fluid-automaton" data-docs-i18n="tb.ch01.h2.automaton">1.3 Fluid Role State Machine</h2>
      <p data-docs-i18n="tb.ch01.auto.p1">
        Leadership inside an Animus Field is fluid rather than statically deployed. Every Locus transitions cleanly across a seven-state finite automaton <code>R = {Prime, ActingPrime, Shadow, Fork, Draining, Standby, Retired}</code>. Only <code>Prime</code> and <code>ActingPrime</code> hold write sovereignty—and never at the same epoch.
      </p>
      ${tbDiagram("tb.ch01.fig1", "Figure 1.1 — Animus Field 7-state fluid sovereignty automaton and monotonic Fencing Epoch barrier.", CH01_SVG)}
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch01.tbl.state">Role State</th>
              <th data-docs-i18n="tb.ch01.tbl.write">Authoritative Writes</th>
              <th data-docs-i18n="tb.ch01.tbl.trans">Legal Transitions &amp; Operational Semantics</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>Prime</code></td><td data-docs-i18n="common.yes">Yes</td><td data-docs-i18n="tb.ch01.r1">Holds highest-epoch <code>SovereigntyLease(E)</code>. Transitions to <code>Draining</code> when yielding sovereignty during promotion or Living Mitosis.</td></tr>
            <tr><td><code>ActingPrime</code></td><td data-docs-i18n="common.yes">Yes</td><td data-docs-i18n="tb.ch01.r2">Verified <code>Shadow</code> promoted to <code>Epoch E+1</code> serving 100% of live traffic while Primary upgrades; transitions to <code>Standby</code> upon reclaim or stays sovereign on rollback.</td></tr>
            <tr><td><code>Shadow</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="tb.ch01.r3">Continuously checkpoint-synced standby with <code>can_promote_prime = true</code>; ready for sub-30ms failover to <code>ActingPrime</code> or <code>Prime</code>.</td></tr>
            <tr><td><code>Fork</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="tb.ch01.r4">Unbounded parallel worker branch (<code>1..N</code>) with attenuated capabilities for isolated coding, search, or verification; exits cleanly to <code>Retired</code>.</td></tr>
            <tr><td><code>Draining</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="tb.ch01.r5">Rejects new authoritative mutations while completing in-flight tool turns with zero drops; transitions to <code>Standby</code> or <code>Retired</code>.</td></tr>
            <tr><td><code>Standby</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="tb.ch01.r6">Warm verified locus retained post-handover for instant reuse without cold startup penalty.</td></tr>
            <tr><td><code>Retired</code></td><td data-docs-i18n="common.no">No</td><td data-docs-i18n="tb.ch01.r7">Terminal absorbing state: removed from routing tables, OS child reaped via bounded <code>SIGTERM</code> (zero zombies).</td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="fencing-theorem" data-docs-i18n="tb.ch01.h2.theorem">1.4 Monotonic Fencing Epoch &amp; Split-Brain Impossibility</h2>
      <p data-docs-i18n="tb.ch01.thm.p1">
        Distributed consensus clusters like Raft solve split-brain using quorum heartbeats, but personal multi-host AI runtimes frequently operate with only two hosts (e.g. a laptop and a cloud server) or behind asymmetric NATs where odd-numbered quorums are unavailable. Animus enforces safety without an external lock cluster by binding every write and envelope to a cryptographically signed <strong>Fencing Epoch</strong>.
      </p>
      ${tbFormula(
        "tb.ch01.f1.lbl",
        "EQUATION 1.1 — SOVEREIGNTY LEASE & MONOTONIC FENCING PREDICATE",
        `Lease(E) := Sign_Ed25519(sk_issuer,
  "noema-sovereignty-lease-v1\\n" || JCS({
    fieldRootId, holderLocusId, previousPrimeId,
    fencingEpoch: E, issuedAt, expiresAt
  }))

AcceptWrite(L_x, E_x, state) <==>
  VerifySig(Lease(E_x)) AND E_x >= state.min_accepted_epoch

Supersede(E_new, E_cur) <==>
  E_new > E_cur  ==>  state.min_accepted_epoch := E_new`,
      )}
      ${tbTheorem(
        "tb.ch01.thm1.lbl",
        "THEOREM 1.1 · INVARIANT",
        "tb.ch01.thm1.title",
        "Split-Brain Write Impossibility Under Asymmetric Partition",
        `<p data-docs-i18n="tb.ch01.thm1.p1"><strong>Claim</strong>: Suppose Locus <code>L_old</code> holds <code>Lease(E)</code> and becomes network-partitioned while <code>L_new</code> is promoted with <code>Lease(E+1)</code>. Once any storage engine, memory merger, or relay peer observes <code>Lease(E+1)</code>, no subsequent mutation or NSRP envelope emitted by <code>L_old</code> can be committed.</p>
        <p data-docs-i18n="tb.ch01.thm1.p2"><strong>Proof Sketch</strong>: Observing <code>Lease(E+1)</code> atomically advances <code>min_accepted_epoch</code> from <code>E</code> to <code>E+1</code>. Because <code>L_old</code> possesses only <code>Lease(E)</code> and cannot forge an Ed25519 signature for <code>E+1</code> or <code>E+2</code> without sovereign authorization, every delayed write from <code>L_old</code> carries <code>E &lt; min_accepted_epoch</code>. Both local storage and ChaCha20-Poly1305 cognitive AAD verification (Chapter 4) reject <code>E &lt; E+1</code> fail-closed. Furthermore, Cloudflare's <code>HarnessSessionDO</code> evicts the stale WebSocket immediately with close code <code>4001</code>. Hence at most one sovereign timeline can ever advance. ∎</p>`,
      )}

      ${tbExample(
        "tb.ch01.ex1.lbl",
        "WORKED EXAMPLE 1.1",
        "tb.ch01.ex1.title",
        "Partitioned Laptop Prime Reconnecting After Cloud Failover",
        `<p data-docs-i18n="tb.ch01.ex1.p1">Assume <code>field_root_id = noema-field-9a4e7c10f2b83d01</code> starts with macOS <code>locus-mac-0</code> as <code>Prime</code> at <code>fencingEpoch = 14</code>. The laptop sleeps mid-session. From Android, the operator promotes Linux standby <code>locus-lin-1</code> via <code>POST /api/noema/loci/locus-lin-1/promote</code>:</p>
        <ol>
          <li data-docs-i18n="tb.ch01.ex1.li1">Control plane mints <code>SovereigntyLease(fencingEpoch = 15, holder = locus-lin-1)</code> and advances <code>min_accepted_epoch = 15</code>.</li>
          <li data-docs-i18n="tb.ch01.ex1.li2">Six minutes later the laptop wakes and attempts to commit a buffered memory edge tagged <code>fencingEpoch = 14</code> over its stale WebSocket.</li>
          <li data-docs-i18n="tb.ch01.ex1.li3"><code>HarnessSessionDO</code> detects <code>14 &lt; 15</code>, rejects the frame, closes the stale socket with code <code>4001</code>, and forces <code>locus-mac-0</code> to reconnect as <code>Standby</code> and pull the Epoch 15 encrypted delta checkpoint. Zero conflicting writes occur.</li>
        </ol>`,
      )}

      ${codeBlock("json (canonical SovereigntyLease wire object — Golden Contract v03)", `{
  "fieldRootId": "noema-field-9a4e7c10f2b83d01",
  "holderLocusId": "locus-shadow-01",
  "previousPrimeId": "locus-prime-00",
  "fencingEpoch": 15,
  "issuedAt": "2026-12-04T06:00:00Z",
  "expiresAt": "2026-12-04T06:15:00Z",
  "signatureB64": "<Ed25519 signature over RFC 8785 JCS canonical body>"
}`, "codebar.tbCh01Lease")}

      <h2 id="tradeoffs" data-docs-i18n="tb.ch01.h2.tradeoffs">1.5 Design Trade-offs: Monotonic Fencing vs. Quorum Consensus</h2>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch01.to.th1">Property</th>
              <th data-docs-i18n="tb.ch01.to.th2">Static Master–Worker</th>
              <th data-docs-i18n="tb.ch01.to.th3">Raft / Paxos Quorum</th>
              <th data-docs-i18n="tb.ch01.to.th4">Animus Field Fencing Epochs</th>
            </tr>
          </thead>
          <tbody>
            <tr><td data-docs-i18n="tb.ch01.to.r1d">Minimum hosts for failover</td><td data-docs-i18n="tb.ch01.to.r1a">1 (outage on restart)</td><td data-docs-i18n="tb.ch01.to.r1b">3 always-online peers</td><td data-docs-i18n="tb.ch01.to.r1c">1 host (twin local Loci) or 2+ hosts</td></tr>
            <tr><td data-docs-i18n="tb.ch01.to.r2d">Split-brain protection</td><td data-docs-i18n="tb.ch01.to.r2a">None</td><td data-docs-i18n="tb.ch01.to.r2b">Majority quorum term</td><td data-docs-i18n="tb.ch01.to.r2c">Cryptographic Ed25519 epoch + AAD</td></tr>
            <tr><td data-docs-i18n="tb.ch01.to.r3d">NAT / laptop sleep tolerance</td><td data-docs-i18n="tb.ch01.to.r3a">Drops active turns</td><td data-docs-i18n="tb.ch01.to.r3b">Stalls below quorum</td><td data-docs-i18n="tb.ch01.to.r3c">Outbound WSS + instant Shadow promotion</td></tr>
            <tr><td data-docs-i18n="tb.ch01.to.r4d">Operational complexity</td><td data-docs-i18n="tb.ch01.to.r4a">Low</td><td data-docs-i18n="tb.ch01.to.r4b">High (odd clusters, logs)</td><td data-docs-i18n="tb.ch01.to.r4c">Low (single binary, zero external DB)</td></tr>
          </tbody>
        </table>
      </div>

      ${tbTakeaways([
        { key: "tb.ch01.tk1", html: "An <strong>Animus Field</strong> decouples cryptographic cognitive identity (<code>field_root_id</code>) from transient OS processes." },
        { key: "tb.ch01.tk2", html: "The 7-state fluid role automaton allows any eligible <code>Shadow</code> or <code>Fork</code> to assume sovereignty without redeploying infrastructure." },
        { key: "tb.ch01.tk3", html: "Strictly monotonic Ed25519 <strong>Fencing Epochs</strong> eliminate split-brain mutations even on single-host or 2-host NAT deployments." },
      ])}
    `,
  };
}
