/**
 * Textbook Cover & Complete Syllabus (`/textbook/`):
 * Foundations of Animus: Polycentric Living Intelligence Systems.
 */
import { escapeHtml, tbChapterHeader, tbDiagram } from "../helpers.mjs";
import { BOOK_DEPS_SVG } from "./diagrams-p1.mjs";
import { BOOK_CHAPTERS } from "./meta.mjs";

const TOC_CARDS = BOOK_CHAPTERS.filter((ch) => ch.slug !== "index")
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

export function createTextbookIndexPage() {
  return {
    outPath: "textbook/index.html",
    title: "Foundations of Animus: Polycentric Living Intelligence Systems — Complete Textbook",
    titleI18nKey: "page.title.tbIndex",
    description:
      "Complete 8-chapter computer systems monograph covering Animus Field polycentric runtimes, Multi-ACP dual-plane execution, 4-layer cognitive memory, NSRP v1 E2EE, Living Mitosis, autonomous self-evolution, four-platform clients, and supply-chain operations.",
    activeHref: "/textbook/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "index",
    i18nChunk: "tb-index",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.idx.kicker",
        kickerEn: "COMPLETE SYSTEMS MONOGRAPH · 8 CHAPTERS · EDITION 2026",
        titleKey: "tb.ch00.title",
        titleEn: "Foundations of Animus: Polycentric Living Intelligence Systems",
        leadKey: "tb.idx.lead",
        leadEn:
          "A rigorous engineering textbook on designing, proving, and operating self-evolving autonomous intelligence systems—from <strong>1.36 ms</strong> zero-async hooks and <strong>KV-cache-stable cognitive memory</strong> to <strong>relay-blind double-ratchet cryptography</strong>, <strong>27 ms Living Mitosis</strong> hot upgrades, and four-platform native delivery.",
        meta: [
          { key: "tb.idx.m1", html: "8 Full Chapters" },
          { key: "tb.idx.m2", html: "9 Custom Architecture Diagrams" },
          { key: "tb.idx.m3", html: "Formal Definitions, Proofs &amp; Worked Examples" },
          { key: "tb.idx.m4", html: "Bilingual EN / zh-CN" },
        ],
      })}

      <h2 id="preface" data-docs-i18n="tb.idx.h2.preface">1. Preface &amp; First-Principles Thesis</h2>
      <p data-docs-i18n="tb.idx.preface.p1">
        Modern software engineering treats AI agents as stateless chat wrappers sitting behind fragile single-process scripts. That architecture breaks down the moment an autonomous system must stay alive across hours of work, span laptops, phones, and cloud servers, upgrade its own binary without dropping active turns, protect private cognitive traces across untrusted relays, and verify its own patches without regressing user experience.
      </p>
      <p data-docs-i18n="tb.idx.preface.p2">
        This textbook presents the complete theoretical and engineering architecture of <strong>Animus</strong>. Every chapter pairs formal definitions and mathematical invariants with concrete Rust, Go, Kotlin, and TypeScript mechanisms, worked numerical calculations (bytes, SHA-256 digests, millisecond switch timings), and explicit engineering trade-offs.
      </p>

      <h2 id="dependency-graph" data-docs-i18n="tb.idx.h2.deps">2. Eight-Chapter Architecture Dependency Graph</h2>
      <p data-docs-i18n="tb.idx.deps.p1">
        The monograph is organized into three progressive strata: <strong>Part I (Ch 1–3)</strong> establishes runtime identity, isolated execution, and cognitive memory; <strong>Part II (Ch 4–6)</strong> builds end-to-end cryptography, zero-downtime live upgrades, and gated self-evolution; <strong>Part III (Ch 7–8)</strong> delivers four-platform clients and hardened production operations.
      </p>
      ${tbDiagram("tb.idx.fig1", "Figure 0.1 — Reading dependency DAG across all 8 chapters of Foundations of Animus.", BOOK_DEPS_SVG)}

      <h2 id="notation" data-docs-i18n="tb.idx.h2.notation">3. Formal Notation &amp; Symbol Glossary</h2>
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead>
            <tr>
              <th data-docs-i18n="tb.idx.tbl.sym">Symbol / Type</th>
              <th data-docs-i18n="tb.idx.tbl.ch">Origin</th>
              <th data-docs-i18n="tb.idx.tbl.def">Formal Meaning in Animus</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>F = (id, pk_root, L, E)</code></td><td class="tabular nowrap">Ch 01</td><td data-docs-i18n="tb.idx.n1">Animus Field rooted at Ed25519 key <code>pk_root</code> with active Locus set <code>L</code> and monotonic Fencing Epoch <code>E</code>.</td></tr>
            <tr><td><code>SovereigntyLease(E)</code></td><td class="tabular nowrap">Ch 01, 05</td><td data-docs-i18n="tb.idx.n2">Ed25519-signed leadership lease; valid strictly when <code>E_new &gt; E_prev</code> (eliminating split-brain).</td></tr>
            <tr><td><code>AiMemoryFrame (&le;3072B)</code></td><td class="tabular nowrap">Ch 03</td><td data-docs-i18n="tb.idx.n3">Hot Working Attention Frame partitioned into immutable <code>stablePrefix</code> (hashed as <code>prefix_hash</code>) + dynamic tail.</td></tr>
            <tr><td><code>u(t) = u_0 · 0.5^(t/H)</code></td><td class="tabular nowrap">Ch 03</td><td data-docs-i18n="tb.idx.n4">Exponential utility half-life decay (default <code>H = 14</code> days); immune when <code>prevented_failures &gt;= 2</code>.</td></tr>
            <tr><td><code>LocusLineageCert</code></td><td class="tabular nowrap">Ch 04</td><td data-docs-i18n="tb.idx.n5">Offline recursive delegation cert enforcing capability attenuation <code>caps(child) &sube; caps(parent)</code> and <code>revocation_epoch</code>.</td></tr>
            <tr><td><code>NSRP v1 (noema-cipher/v1)</code></td><td class="tabular nowrap">Ch 04</td><td data-docs-i18n="tb.idx.n6">Animus Sovereign Cipher: ephemeral X25519 + PQ KEM slot + ChaCha20-Poly1305 Double Ratchet + cognitive AAD.</td></tr>
            <tr><td><code>MitosisUpgradeRun</code></td><td class="tabular nowrap">Ch 05</td><td data-docs-i18n="tb.idx.n7">7-stage biological live-upgrade state machine guaranteeing <code>dropped_requests == 0</code> on reclaim or rollback.</td></tr>
            <tr><td><code>AttributionVerdict</code></td><td class="tabular nowrap">Ch 03, 06</td><td data-docs-i18n="tb.idx.n8">Causal evaluation tag (<code>attributed</code> | <code>confounded</code> | <code>no_entry</code>) gating memory federation and Self-PR merge.</td></tr>
            <tr><td><code>UiVisualAuditEvidence</code></td><td class="tabular nowrap">Ch 06, 07</td><td data-docs-i18n="tb.idx.n9">Fail-closed visual sign-off record mandating <code>Gemini 4 Carbon High</code> / <code>Neon XHigh</code> and <code>P0:0, P1:0</code>.</td></tr>
            <tr><td><code>ChannelSpec</code></td><td class="tabular nowrap">Ch 08</td><td data-docs-i18n="tb.idx.n10">Physical isolation invariant separating <code>dev</code> (<code>:17421</code>, <code>~/.animus-dev</code>) from <code>stable</code> (<code>:17420</code>, <code>~/.animus</code>).</td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="reading-tracks" data-docs-i18n="tb.idx.h2.tracks">4. Recommended Study Tracks</h2>
      <div class="track-grid">
        <div class="track-item">
          <h3 data-docs-i18n="tb.idx.t1.title">Runtime &amp; Distributed Systems</h3>
          <p data-docs-i18n="tb.idx.t1.desc">Master polycentric identity, sub-2ms hooks, KV-cache memory, and 27ms zero-downtime Living Mitosis.</p>
          <div class="track-route tabular">Ch 01 → Ch 02 → Ch 03 → Ch 05</div>
        </div>
        <div class="track-item">
          <h3 data-docs-i18n="tb.idx.t2.title">Cryptography &amp; Security Auditors</h3>
          <p data-docs-i18n="tb.idx.t2.desc">Audit offline lineage attenuation, Double Ratchet cognitive AAD, relay-blind routing, and zero-unsafe perimeter defense.</p>
          <div class="track-route tabular">Ch 01 → Ch 04 → Ch 06 → Ch 08</div>
        </div>
        <div class="track-item">
          <h3 data-docs-i18n="tb.idx.t3.title">Full-Stack &amp; Platform Architects</h3>
          <p data-docs-i18n="tb.idx.t3.desc">Follow the end-to-end delivery path from self-evolution gates to macOS Metal, Android Compose, Edge SPA, and SBOM ops.</p>
          <div class="track-route tabular">Ch 02 → Ch 06 → Ch 07 → Ch 08</div>
        </div>
      </div>

      <h2 id="chapters" data-docs-i18n="tb.idx.h2.chapters">5. Complete Table of Contents</h2>
      <div class="syllabus-grid">
        ${TOC_CARDS}
      </div>
    `,
  };
}
