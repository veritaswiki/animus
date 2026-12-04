/**
 * Textbook Chapter 3 (`/textbook/ch03/`):
 * AI-Native Four-Layer Cognitive Memory Fabric.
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
import { CH03_SVG } from "./diagrams-p1.mjs";

export function createCh03Page() {
  return {
    outPath: "textbook/ch03/index.html",
    title: "Chapter 3: AI-Native Four-Layer Cognitive Memory Fabric — Animus Textbook",
    titleI18nKey: "page.title.tbCh03",
    description:
      "Why naive vector RAG destroys LLM KV-cache hit rates; <=3072B Hot Working Attention Frame, prefix_hash algorithm, causal graph exponential half-life decay, prevented_failures immunity, L0/L1/L2 skills, and AttributionVerdict federation.",
    activeHref: "/textbook/ch03/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch03",
    i18nChunk: "tb-ch03",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch03.kicker",
        kickerEn: "CHAPTER 03 · PART I: COGNITIVE MEMORY",
        titleKey: "tb.ch03.title",
        titleEn: "AI-Native Four-Layer Cognitive Memory Fabric",
        leadKey: "tb.ch03.lead",
        leadEn:
          "Why prepending dynamic vector-RAG snippets silently demolishes Transformer KV-cache hit rates—and how Animus replaces flat retrieval with a deterministic 4-layer fabric anchored by a <strong>&le; 3072 B</strong> prefix-stable Attention Frame and causal half-life decay.",
        meta: [
          { key: "tb.ch03.m1", html: "KV-Cache Prefix Proof" },
          { key: "tb.ch03.m2", html: "Half-Life Decay Formula" },
          { key: "tb.ch03.m3", html: "Worked Byte & Utility Calc" },
        ],
      })}

      <h2 id="rag-cache-destruction" data-docs-i18n="tb.ch03.h2.rag">3.1 Why Naive Vector RAG Destroys LLM KV-Cache Hit Rates</h2>
      <p data-docs-i18n="tb.ch03.rag.p1">
        Autoregressive Transformer inference caches Key/Value tensors strictly as a <strong>longest common token prefix</strong> starting at token position 0. Every time a naive memory system injects top-<em>k</em> cosine-similarity snippets, live timestamps, or shifting turn counters near the top of the system prompt, token position <em>p</em> diverges from the previous turn—invalidating 100% of cached KV blocks from position <em>p</em> through the end of the context window.
      </p>
      ${tbTheorem(
        "tb.ch03.thm1.lbl",
        "THEOREM 3.1 · KV-CACHE INVARIANCE",
        "tb.ch03.thm1.title",
        "Prefix-Partitioned Attention Frame Cache Stability",
        `<p data-docs-i18n="tb.ch03.thm1.p1"><strong>Claim</strong>: Partition the rendered working memory frame into ordered slots <code>F = [S_stable || S_dynamic]</code> where every slot with <code>stable_prefix == true</code> strictly precedes every slot with <code>stable_prefix == false</code>, and total serialized byte length satisfies <code>len(F) &le; 3072</code>. If <code>prefix_hash(F_t) == prefix_hash(F_{t+1})</code>, then dynamic turn updates in <code>S_dynamic</code> cause <strong>zero</strong> KV-cache invalidation across the entire system prompt and stable memory prefix.</p>
        <p data-docs-i18n="tb.ch03.thm1.p2"><strong>Proof</strong>: Because <code>prefix_hash</code> hashes the exact canonical serialization of <code>S_stable</code> in deterministic slot order, equality <code>prefix_hash(F_t) == prefix_hash(F_{t+1})</code> implies byte-for-byte identity of tokens <code>[0 .. |S_stable|)</code>. Since Transformer attention is causal (lower-triangular mask), KV states for positions <code>&lt; |S_stable|</code> depend strictly on preceding tokens and are unaffected by any mutation in <code>S_dynamic</code>. ∎</p>`,
      )}
      ${tbDiagram("tb.ch03.fig1", "Figure 3.1 — Animus Four-Layer Cognitive Memory Fabric: prefix-stable Attention Frame, Causal Graph with half-life decay, L0/L1/L2 skills, and AttributionVerdict federation.", CH03_SVG)}

      <h2 id="attention-frame" data-docs-i18n="tb.ch03.h2.frame">3.2 Layer 1: Hot Working Attention Frame (&le; 3072 B) &amp; <code>prefix_hash</code></h2>
      <p data-docs-i18n="tb.ch03.l1.p1">
        Layer 1 (<code>AiMemoryFrame</code> in <code>crates/animus-core/src/ai_memory.rs</code>) enforces two hard budgets simultaneously: a byte ceiling of <code>max_bytes = 3072</code> (3 KiB) to prevent context rot, and canonical stable-first ordering so the SHA-256 <code>prefix_hash</code> remains constant across turns—and doubles as the cognitive binding digest inside NSRP v1 encryption (Chapter 4).
      </p>
      ${tbFormula(
        "tb.ch03.f1.lbl",
        "EQUATION 3.1 — STABLE PREFIX HASH & BUDGET INVARIANT",
        `Partition:   S_stable  = [ s in frame.slots | s.stable_prefix == true ]
             S_dynamic = [ s in frame.slots | s.stable_prefix == false ]
Order Rule:  frame.slots == S_stable ++ S_dynamic   (no dynamic slot before stable)
Budget:      sum(utf8_bytes(s)) <= 3072 B
PrefixHash:  prefix_hash = hex_64(SHA-256(join("\\n", [ s.slot_id || ":" || s.content for s in S_stable ])))`,
      )}

      <h2 id="causal-graph" data-docs-i18n="tb.ch03.h2.causal">3.3 Layer 2: Causal Graph, Exponential Decay &amp; Immunity Protection</h2>
      <p data-docs-i18n="tb.ch03.l2.p1">
        Flat logs accumulate contradictory advice over weeks. Layer 2 replaces prose notes with typed 5-field <strong>Causal Memory Edges</strong> (<code>CausalMemoryEdge</code>): <code>Symptom &rarr; RootCause &rarr; Invariant &rarr; Verification &rarr; BlastRadius</code>. Every edge carries a normalized utility score <code>u ∈ [0, 1]</code>, a failure-prevention counter <code>prevented_failures</code>, and a causal attribution verdict.
      </p>
      ${tbDef(
        "tb.ch03.def1.lbl",
        "DEFINITION 3.1",
        "tb.ch03.def1.title",
        "Exponential Half-Life Utility Decay &amp; Invariant Immunity",
        `<p data-docs-i18n="tb.ch03.def1.p1">During <code>POST /api/v1/memory/decay</code> (with default half-life <code>H = 14.0</code> days and prune threshold <code>θ</code>), each edge is evaluated deterministically at clock <code>now</code>:</p>
        <ul>
          <li data-docs-i18n="tb.ch03.def1.li1"><strong>Confounded Purge</strong>: Any edge with <code>attribution_verdict == Confounded</code> is pruned unconditionally.</li>
          <li data-docs-i18n="tb.ch03.def1.li2"><strong>Immunity Shield</strong>: Any edge with <code>prevented_failures &gt;= 2</code> or classified as an <code>IdentityInvariant</code> is permanently immune from decay pruning.</li>
          <li data-docs-i18n="tb.ch03.def1.li3"><strong>Exponential Decay</strong>: All remaining edges decay smoothly by elapsed days <code>t = max(0, (now - last_used_at) / 86400)</code> and are pruned iff <code>u'(t) &lt; θ</code>.</li>
        </ul>`,
      )}
      ${tbFormula(
        "tb.ch03.f2.lbl",
        "EQUATION 3.2 — EXPONENTIAL UTILITY DECAY & PREVENTION BOOST",
        `u'(t) = clamp( u_0 * 0.5^(t / H),  0.0,  1.0 )     where H = 14.0 days (default)
Protected(edge)  <==>  edge.prevented_failures >= 2  OR  edge.kind == IdentityInvariant
Prune(edge)      <==>  edge.verdict == Confounded  OR  ( !Protected(edge) AND u'(t) < theta )`,
      )}

      <h2 id="skills-federation" data-docs-i18n="tb.ch03.h2.l34">3.4 Layers 3 &amp; 4: Progressive L0/L1/L2 Skills &amp; Federated Gating</h2>
      <ul>
        <li data-docs-i18n="tb.ch03.l34.li1"><strong>Layer 3 — Progressive Skill Index (<code>SkillIndexEntry</code>)</strong>: Instead of injecting full operational playbooks into every prompt, the Attention Frame carries only compact <code>L0</code> one-line trigger summaries (~40 bytes each). Only when a task matches a trigger does the runtime expand <code>L1</code> (structural outline) and, if needed, fetch the full <code>L2</code> playbook URI lazily.</li>
        <li data-docs-i18n="tb.ch03.l34.li2"><strong>Layer 4 — Federated Memory Promotion Gate</strong>: Across multi-host Animus Mesh deployments, local causal edges NEVER auto-broadcast raw guesses. Promotion to shared fleet memory requires <code>AttributionVerdict == attributed</code> (verified via shadow replay or reproducible test delta), preventing hallucinated heuristics from poisoning sibling hosts.</li>
      </ul>

      ${tbExample(
        "tb.ch03.ex1.lbl",
        "WORKED EXAMPLE 3.1",
        "tb.ch03.ex1.title",
        "28-Day Utility Decay & Prefix Hash Stability Calculation",
        `<p data-docs-i18n="tb.ch03.ex1.p1">Consider three causal edges stored with initial utility <code>u_0 = 0.80</code>, half-life <code>H = 14</code> days, and prune threshold <code>θ = 0.25</code> after <code>t = 28</code> idle days:</p>
        <ol>
          <li data-docs-i18n="tb.ch03.ex1.li1"><strong>Edge A (Stale heuristic, <code>prevented_failures = 0</code>)</strong>: <code>u'(28) = 0.80 × 0.5^(28/14) = 0.80 × 0.25 = 0.20 &lt; 0.25</code> &rarr; <strong>Pruned</strong> cleanly.</li>
          <li data-docs-i18n="tb.ch03.ex1.li2"><strong>Edge B (Verified regression guard, <code>prevented_failures = 2</code>)</strong>: Triggers <code>is_protected_invariant == true</code> &rarr; <strong>Immune &amp; Preserved</strong> at <code>0.80</code>.</li>
          <li data-docs-i18n="tb.ch03.ex1.li3"><strong>Edge C (<code>AttributionVerdict::Confounded</code>)</strong>: Immediately purged even if <code>u_0 = 0.95</code>, protecting federated peers from spurious correlations.</li>
          <li data-docs-i18n="tb.ch03.ex1.li4"><strong>Attention Frame Byte Budget</strong>: <code>S_stable</code> uses <code>1,940 B</code> (identity + 6 pinned invariants + L0 triggers), leaving <code>1,132 B</code> for <code>S_dynamic</code> (&le; <code>3,072 B</code>). Across 20 consecutive turns updating only <code>S_dynamic</code>, <code>prefix_hash</code> stays identically <code>7d4a...c19e</code>, sustaining &gt;92% prompt KV-cache hits.</li>
        </ol>`,
      )}

      ${codeBlock("json (POST /api/v1/memory/decay dry-run response)", `{
  "evaluatedEdges": 42,
  "decayedEdges": 19,
  "prunedEdges": 7,
  "preservedInvariants": 11,
  "avgUtilityBefore": 0.642,
  "avgUtilityAfter": 0.781,
  "dryRun": true
}`, "codebar.tbCh03Decay")}

      <h2 id="tradeoffs" data-docs-i18n="tb.ch03.h2.tradeoffs">3.5 Design Trade-offs: Causal Fabric vs. Flat Vector RAG</h2>
      <div class="table-scroll">
        <table>
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch03.to.th1">Dimension</th>
              <th data-docs-i18n="tb.ch03.to.th2">Flat Vector RAG</th>
              <th data-docs-i18n="tb.ch03.to.th3">Animus 4-Layer Cognitive Fabric</th>
            </tr>
          </thead>
          <tbody>
            <tr><td data-docs-i18n="tb.ch03.to.r1d">Prompt KV-Cache Hit Rate</td><td data-docs-i18n="tb.ch03.to.r1a">Collapses when top-k changes prefix</td><td data-docs-i18n="tb.ch03.to.r1b">Preserved via immutable <code>prefix_hash</code> partition</td></tr>
            <tr><td data-docs-i18n="tb.ch03.to.r2d">Memory Bloat Over Months</td><td data-docs-i18n="tb.ch03.to.r2a">Monotonic growth, noisy recall</td><td data-docs-i18n="tb.ch03.to.r2b"><code>&le; 3072 B</code> hot frame + 14-day half-life pruning</td></tr>
            <tr><td data-docs-i18n="tb.ch03.to.r3d">Safety-Critical Rules</td><td data-docs-i18n="tb.ch03.to.r3a">May rank below semantic noise</td><td data-docs-i18n="tb.ch03.to.r3b">Immune when <code>prevented_failures &gt;= 2</code></td></tr>
            <tr><td data-docs-i18n="tb.ch03.to.r4d">Cross-Host Contagion Risk</td><td data-docs-i18n="tb.ch03.to.r4a">Unverified notes replicate globally</td><td data-docs-i18n="tb.ch03.to.r4b">Blocked unless <code>AttributionVerdict == attributed</code></td></tr>
          </tbody>
        </table>
      </div>

      ${tbTakeaways([
        { key: "tb.ch03.tk1", html: "Ordering all <code>stable_prefix</code> slots ahead of dynamic slots inside a <code>&le; 3072 B</code> frame preserves Transformer KV-cache locality." },
        { key: "tb.ch03.tk2", html: "Causal edges encode verifiable <code>Symptom &rarr; RootCause &rarr; Invariant</code> contracts rather than ambiguous transcript fragments." },
        { key: "tb.ch03.tk3", html: "Exponential half-life decay (<code>H = 14 d</code>) automatically forgets stale heuristics while <code>prevented_failures &gt;= 2</code> grants permanent immunity to battle-tested guards." },
      ])}
    `,
  };
}
