/**
 * System Architecture reference documentation page for `animus.wiki`.
 * Strictly zero inline `style=` attributes and zero external CDN references.
 */

export function createArchitecturePage() {
  return {
    outPath: "docs/architecture/index.html",
    title: "Animus Architecture — Harness², FreeHand, MyGo, Android, ACP & A2A v1.0.1",
    titleI18nKey: "page.title.architecture",
    description:
      "Deep technical architecture of Animus: Rust daemon, Harness² c1..c8 self-evolution, FreeHand context metering, Dual-Plane MCP, MyGo GPU desktop, Android Compose client, and Google A2A v1.0.1.",
    activeHref: "/docs/architecture/",
    isDocsPage: true,
    isTextbookPage: false,
    i18nChunk: "arch-channels",
    content: `
      <div class="callout">
        <strong data-docs-i18n="docs.tbBanner.title">Part of the Complete Animus Textbook</strong>
        <span data-docs-i18n="arch.tbBanner.body">Read the full textbook derivations across:</span>
        <a href="/textbook/ch02/" data-docs-i18n="arch.tbBanner.l1">Ch 2 (Multi-ACP)</a> ·
        <a href="/textbook/ch03/" data-docs-i18n="arch.tbBanner.l2">Ch 3 (Cognitive Memory)</a> ·
        <a href="/textbook/ch06/" data-docs-i18n="arch.tbBanner.l3">Ch 6 (Self-Evolution)</a> ·
        <a href="/textbook/ch07/" data-docs-i18n="arch.tbBanner.l4">Ch 7 (Four-Platform UI)</a>
      </div>

      <h1 data-docs-i18n="arch.h1">Animus System Architecture</h1>
      <p data-docs-i18n="arch.lead">Animus separates durable execution, context engineering, native desktop/mobile GPU rendering, and remote multi-harness federation into cleanly decoupled planes.</p>

      <h2 id="harness-evolution" data-docs-i18n="arch.h2.harness">1. Harness² Dual-Speed Self-Evolution (<code>c1..c8</code>)</h2>
      <p data-docs-i18n="arch.harness.p1">Every harness configuration is content-addressed in a CAS gene store partitioned into 8 atomic components following the <strong>Evolution Gravity Descent Law</strong> — deterministic code and hooks first, always-on prompts last:</p>
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead>
            <tr>
              <th data-docs-i18n="arch.tbl.gene">Gene</th>
              <th data-docs-i18n="arch.tbl.scope">Scope</th>
              <th data-docs-i18n="arch.tbl.priority">Priority</th>
              <th data-docs-i18n="arch.tbl.budget">Budget / Invariant</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>C7</code> / <code>C8</code></td><td data-docs-i18n="arch.tbl.r1.scope">Deterministic Rust Code Nodes &amp; synchronous lifecycle hooks</td><td class="nowrap" data-docs-i18n="arch.tbl.r1.prio">Rank 1 (Highest)</td><td data-docs-i18n="arch.tbl.r1.budget">Zero LLM token tax; hard validators</td></tr>
            <tr><td><code>C6</code></td><td data-docs-i18n="arch.tbl.r2.scope">On-demand progressive skills &amp; playbooks</td><td class="nowrap" data-docs-i18n="arch.tbl.r2.prio">Rank 2</td><td data-docs-i18n="arch.tbl.r2.budget">Loaded lazily only when triggered</td></tr>
            <tr><td><code>C5</code></td><td data-docs-i18n="arch.tbl.r3.scope">Control Plane MCP tool surface</td><td class="nowrap" data-docs-i18n="arch.tbl.r3.prio">Rank 3</td><td data-docs-i18n="arch.tbl.r3.budget">Hard cap: &le; 2 tools (&lt; 900 tokens)</td></tr>
            <tr><td><code>C1..C4</code></td><td data-docs-i18n="arch.tbl.r4.scope">Role, project rules, output policy, autotrigger index</td><td class="nowrap" data-docs-i18n="arch.tbl.r4.prio">Rank 4 (Lowest)</td><td data-docs-i18n="arch.tbl.r4.budget">Hard always-on ceiling &le; 3 KB (3072 bytes)</td></tr>
          </tbody>
        </table>
      </div>
      <ul>
        <li data-docs-i18n="arch.harness.li1"><strong>Fast Loop</strong>: zero-rollout trace capture and execution feedback inside <code>$ANIMUS_PROFILE_DIR/traces/</code>.</li>
        <li data-docs-i18n="arch.harness.li2"><strong>Slow Loop</strong>: opt-in asynchronous worktree shadow replay producing <code>EvolutionProposal</code> patches tagged with <code>AttributionVerdict</code> (<code>attributed</code> / <code>confounded</code> / <code>no_entry</code>). Only causally attributed improvements may write back to long-term memory.</li>
        <li data-docs-i18n="arch.harness.li3"><strong>Blast-Radius Lanes &amp; Pruning</strong>: proposals default to the <code>guarded</code> approval lane, carry a <code>Kill Date</code>, and trigger automatic pruning when <code>revert_rate &gt; 0.15</code>. Single-unit rework tickets enforce a strict 3-round circuit breaker feeding structured <code>LearningEdge</code> rules back into DAG splitting.</li>
      </ul>

      <h2 id="freehand-context" data-docs-i18n="arch.h2.freehand">2. FreeHand Context Engineering</h2>
      <p data-docs-i18n="arch.freehand.p1">To prevent context rot across long sessions, <code>animus-core</code> externalizes working state outside the prompt window:</p>
      <ul>
        <li data-docs-i18n="arch.freehand.li1">Externalized <code>.animus/working_context.md</code> and append-only <code>journal.jsonl</code>.</li>
        <li data-docs-i18n="arch.freehand.li2"><code>PreInvocation</code> injects a single-line <code>[animus-meter] turn=N in=... out=... cache_hit=...% ctx=...% rollover=...</code> trailer.</li>
        <li data-docs-i18n="arch.freehand.li3">When utilization approaches the threshold (fallback 500K tokens), the model initiates a clean <code>context_rollover</code> with a structured handoff summary.</li>
      </ul>

      <h2 id="multi-acp-mcp" data-docs-i18n="arch.h2.acp">3. Multi-ACP Universal Engine &amp; Dual-Plane MCP</h2>
      <ul>
        <li data-docs-i18n="arch.acp.li1"><strong>Multi-ACP Provider Matrix</strong>: <code>animus-acp</code> discovers and manages <code>antigravity</code>, <code>claude-code</code>, <code>codex</code>, <code>pi</code>, <code>opencode</code>, and <code>custom</code> providers with explicit <code>AcpProviderCapabilities</code> (<code>streaming</code>, <code>mcpHttp</code>, <code>jsonSchemaOutput</code>, <code>interactiveSteer</code>, <code>forkSession</code>).</li>
        <li data-docs-i18n="arch.acp.li2"><strong>Process-Per-Session Isolation</strong>: <code>animus-acp</code> launches <code>agy</code> with <code>--process-per-session</code>, isolated <code>--gemini-dir</code>, and isolated <code>--app-data-dir</code>, keeping a warm session pool to amortize cold-start latency. Custom <code>--agent</code> flags are strictly forbidden for Antigravity (<code>forbid_custom_agent_flag = true</code>).</li>
        <li data-docs-i18n="arch.acp.li3"><strong>Control Plane MCP (HTTP)</strong>: exposes at most 2 concise tools (<code>animus_render_ui</code>, <code>animus_control</code>) keeping API schema overhead under 900 tokens.</li>
        <li data-docs-i18n="arch.acp.li4"><strong>Data &amp; Long-Tail Plane (<code>animus mcp</code> CLI)</strong>: connects over a <code>0600</code> Unix Domain Socket (<code>animus-mcp.sock</code>) so dozens of external MCP servers incur <strong>0 API tool schema tokens</strong>.</li>
      </ul>

      <h2 id="cognitive-memory" data-docs-i18n="arch.h2.memory">4. AI-Native 4-Layer Cognitive Memory Fabric</h2>
      <p data-docs-i18n="arch.memory.p1">Beyond flat transcripts, Animus runs a deterministic 4-layer memory engine backed by <code>/api/v1/memory/{frame,graph,decay}</code>:</p>
      <ol>
        <li data-docs-i18n="arch.memory.li1"><strong>Attention Working Frame (<code>AiMemoryFrame</code>)</strong>: hard-capped at &le; 3072 bytes by default; enforces strict KV-cache prefix ordering (all <code>stablePrefix: true</code> identity &amp; causal invariant slots MUST precede dynamic slots).</li>
        <li data-docs-i18n="arch.memory.li2"><strong>Causal Memory Graph (<code>CausalMemoryEdge</code>)</strong>: stores structured <code>symptom &rarr; rootCause &rarr; invariant &rarr; verification &rarr; blastRadius</code> edges scored by surprise weight, prevented failures, and causal attribution.</li>
        <li data-docs-i18n="arch.memory.li3"><strong>Progressive Skill Index (<code>SkillIndexEntry</code>)</strong>: lazy L0 summary &rarr; L1 outline &rarr; L2 URI loading keeps prompt bloat near zero.</li>
        <li data-docs-i18n="arch.memory.li4"><strong>Utility Half-Life Decay &amp; Federation</strong>: exponential decay (14-day default half-life) prunes stale edges below threshold while preserving pinned invariants (<code>prevented_failures &gt;= 2</code>) and promoting high-utility edges across the Mesh.</li>
      </ol>

      <h2 id="self-pr-hot-reload" data-docs-i18n="arch.h2.selfpr">5. Autonomous Self-Critique, 4-Layer Self-PR &amp; Zero-Downtime Hot Reload</h2>
      <p data-docs-i18n="arch.selfpr.p1">The evolution pipeline (<code>/api/v1/evolve/self-improve</code> &amp; <code>/api/v1/hot-reload</code>) closes the self-improvement loop safely:</p>
      <ul>
        <li data-docs-i18n="arch.selfpr.li1"><strong>Isolated Worktree Patching</strong>: diagnoses recurring failures from transcripts, revert telemetry, and architecture gates, then patches strictly inside an isolated git worktree branch (<code>evolve/auto-*</code>).</li>
        <li data-docs-i18n="arch.selfpr.li2"><strong>4 Mandatory Verification Layers + Top-Tier Visual Gate</strong>: every <code>SelfPrRun</code> must pass <code>privacy_scan</code>, <code>arch_check</code> (11/11 gates), <code>unit_and_contract_tests</code>, and <code>shadow_replay</code> with <code>attributionVerdict = "attributed"</code> (plus <code>Gemini 4 Carbon High</code> / <code>Neon XHigh</code> visual sign-off for UI changes) before Guarded HITL approval is unlocked.</li>
        <li data-docs-i18n="arch.selfpr.li3"><strong>Zero-Downtime Hot Reload</strong>: approved genes, rules, and memory indexes reload atomically via <code>POST /api/v1/hot-reload</code> (or <code>POST /api/mesh/hosts/:hostId/hot-reload</code>) without dropping live ACP sessions.</li>
      </ul>

      <h2 id="tiered-genui-mygo" data-docs-i18n="arch.h2.genui">6. Tiered GenUI, MyGo GPU Desktop &amp; Native Android Compose</h2>
      <p data-docs-i18n="arch.genui.p1">Enforced by the synchronous <code>Stop</code> hook in <code>strict_genui</code> mode (with <code>compact</code> and <code>plain</code> modes available):</p>
      <ul>
        <li data-docs-i18n="arch.genui.li1"><strong>Tier 1 (~80–85% of turns)</strong>: typed declarative <code>CardSchema</code> JSON with 7 native primitives — <code>summary</code>, <code>kpi_row</code>, <code>compare_table</code>, <code>diff_approval</code>, <code>dag_status</code>, <code>code_block</code>, and <code>action_bar</code>. Zero arbitrary HTML, zero XSS.</li>
        <li data-docs-i18n="arch.genui.li2"><strong>Tier 2 (~15–20% of turns)</strong>: pre-packaged <code>ui://</code> templates (<code>ui_template</code>) and self-contained offline <code>html_widget</code> micro-apps rendered inside untrusted sandboxes. Raw HTML is <strong>never</strong> persisted in trajectories — history records only <code>UiArtifactRef { ui_artifact_id, summary, content_sha256 }</code>.</li>
        <li data-docs-i18n="arch.genui.li3"><strong>Four-Platform Native Reach</strong>: Apple Silicon <strong>MyGo</strong> zero-CGO Metal GPU <code>Animus.app</code>, native <strong>Kotlin + Jetpack Compose Material 3</strong> Android <code>Animus.apk</code>, and the <code>74.94 KiB</code> Cloudflare edge SPA share one Golden Contract SSOT.</li>
      </ul>
    `,
  };
}
