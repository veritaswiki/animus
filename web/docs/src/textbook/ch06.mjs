/**
 * Textbook Chapter 6 (`/textbook/ch06/`):
 * Autonomous Self-Evolution Loop & Enforceable Engineering Architecture.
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
import { CH06_SVG } from "./diagrams-p2.mjs";

export function createCh06Page() {
  return {
    outPath: "textbook/ch06/index.html",
    title: "Chapter 6: Autonomous Self-Evolution & Enforceable Architecture — Animus Textbook",
    titleI18nKey: "page.title.tbCh06",
    description:
      "Self-critique scanner to isolated evolve/auto-* worktree patching, 4-layer automated verification gates (privacy-scan + 11 arch-check + tests + shadow replay), permanent top-tier visual audit gate (Carbon High / Neon XHigh, HY banned), Guarded Diff HITL, and revert-rate auto-rollback watchdog.",
    activeHref: "/textbook/ch06/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch06",
    i18nChunk: "tb-ch06",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch06.kicker",
        kickerEn: "CHAPTER 06 · PART II: SELF-EVOLUTION & GOVERNANCE",
        titleKey: "tb.ch06.title",
        titleEn: "Autonomous Self-Evolution Loop &amp; Enforceable Architecture",
        leadKey: "tb.ch06.lead",
        leadEn:
          "How Animus turns runtime failures into self-authored, machine-verified pull requests without ever degrading architectural discipline, leaking secrets, or regressing visual craft—closing the loop with a permanent top-tier visual gate and revert-rate auto-rollback watchdog.",
        meta: [
          { key: "tb.ch06.m1", html: "4-Layer Machine Gates" },
          { key: "tb.ch06.m2", html: "11 Architecture Gates" },
          { key: "tb.ch06.m3", html: "Permanent Visual Gate" },
        ],
      })}

      <h2 id="evolution-gravity" data-docs-i18n="tb.ch06.h2.gravity">6.1 Evolution Gravity Descent &amp; Self-Critique Scanner</h2>
      <p data-docs-i18n="tb.ch06.grav.p1">
        Naive "self-improving agents" dump every new failure note into their system prompt, rapidly ballooning token cost and inducing prompt contradictions. Animus governs self-modification via the <strong>Evolution Gravity Descent Law</strong> across its content-addressed <code>c1..c8</code> gene store: whenever a recurring failure can be prevented deterministically, fix it at the lowest, cheapest layer first—Rust code and synchronous hooks (<code>C7/C8</code>, 0 token tax) before lazy skills (<code>C6</code>), Control MCP (<code>C5</code>, &le; 2 tools), and always-on prompts (<code>C1..C4</code>, &le; 3072 B).
      </p>
      <p data-docs-i18n="tb.ch06.grav.p2">
        <code>SelfImproveOrchestrator</code> (<code>crates/animus-core/src/self_improve.rs</code>) continuously scans execution traces, revert telemetry, and architecture diagnostics. When a concrete defect crosses severity threshold, it opens an isolated git worktree branch (<code>evolve/auto-&lt;run-id&gt;</code>)—never mutating the live checkout—and synthesizes a minimal targeted patch.
      </p>
      ${tbDiagram("tb.ch06.fig1", "Figure 6.1 — Six-stage autonomous self-evolution pipeline from Self-Critique scanning through 4 machine gates, permanent top-tier visual audit, Guarded HITL attestation, and post-reload revert watchdog.", CH06_SVG)}

      <h2 id="four-layer-gates" data-docs-i18n="tb.ch06.h2.gates">6.2 Four-Layer Automated Verification Gates</h2>
      <p data-docs-i18n="tb.ch06.g4.p1">
        Every autonomous patch (<code>SelfPrRun</code>) must pass four orthogonal verification gates in sequence before human review is even requested:
      </p>
      <ol>
        <li data-docs-i18n="tb.ch06.g4.li1"><strong>Gate 1 — Privacy &amp; Secret Scan (<code>./scripts/privacy-scan.sh --all</code>)</strong>: Zero leaked API keys, private key headers, Tailscale CGNAT IPs, hardcoded home paths, or personal profile artifacts.</li>
        <li data-docs-i18n="tb.ch06.g4.li2"><strong>Gate 2 — 11 Enforceable Architecture Gates (<code>./scripts/arch-check.sh</code>)</strong>: Machine-verifies Rust crate DAG + <code>animus-hook</code> zero-async red line, workspace dependency centralization, 0 <code>.unwrap()</code>/<code>--agent</code>, Desktop zero-CGO + pure-view purity, Web zero-<code>allow-same-origin</code> + zero inline <code>style=</code>, Cross-Language Golden Contracts, Version SSOT, <code>&le; 750</code> LOC anti-God-file limit, <code>#![forbid(unsafe_code)]</code>, OpenAPI/JSON Schema contracts, and 40-hex SHA GitHub Actions pinning.</li>
        <li data-docs-i18n="tb.ch06.g4.li3"><strong>Gate 3 — Unit &amp; Cross-Language Contract Tests</strong>: Executes Rust, Go, Kotlin, and TypeScript test suites verifying identical wire behavior across all Golden Contract fixtures.</li>
        <li data-docs-i18n="tb.ch06.g4.li4"><strong>Gate 4 — Isolated Shadow Replay</strong>: Replays historical failure traces against the patched worktree and requires <code>AttributionVerdict == attributed</code> to prove causal improvement rather than random luck.</li>
      </ol>

      <h2 id="visual-gate" data-docs-i18n="tb.ch06.h2.visual">6.3 Permanent Top-Tier Aesthetic Visual Gate (Fail-Closed in Rust)</h2>
      <p data-docs-i18n="tb.ch06.vis.p1">
        Passing unit tests never catches dark-mode contrast regressions, mobile header overlap, clipped SVG labels, or FOUC. Whenever a diff touches <code>web/</code>, <code>desktop/</code>, <code>genui</code>, or <code>generative_ui</code>, <code>crates/animus-core/src/self_improve/ui_visual_gate.rs</code> activates a <strong>permanent fail-closed visual gate</strong>:
      </p>
      ${tbDef(
        "tb.ch06.def1.lbl",
        "DEFINITION 6.1",
        "tb.ch06.def1.title",
        "Fail-Closed Top-Tier Visual Reviewer Policy (v2)",
        `<p data-docs-i18n="tb.ch06.def1.p1">An independent, read-only visual audit passes <code>validate_ui_visual_audit_v2</code> if and only if:</p>
        <ul>
          <li data-docs-i18n="tb.ch06.def1.li1"><strong>Approved Top-Tier Reviewer Model</strong>: Strictly <code>Gemini 4 Carbon (high)</code> or <code>Gemini 4 Neon (xhigh)</code> (optionally cross-signed by <code>Claude Opus 5.5 (medium)</code> only—never <code>high</code>). Fast/low-tier models including <code>Gemini 4 Hydrogen (HY)</code>, <code>flash</code>, <code>lite</code>, <code>mini</code>, and <code>haiku</code> are <strong>permanently banned and rejected fail-closed</strong>.</li>
          <li data-docs-i18n="tb.ch06.def1.li2"><strong>Full Matrix &amp; Stress Coverage</strong>: Real rendered PNG screenshots inspected serially across <code>1440×900</code>, <code>1024×768</code>, and <code>390×844</code> × <code>dark</code>/<code>light</code> × <code>zh-CN</code>/<code>en</code>, plus <code>break_ui_checked == true</code> and <code>bundle_budget_passed == true</code>.</li>
          <li data-docs-i18n="tb.ch06.def1.li3"><strong>Zero-Defect Exit &amp; Circuit Breaker</strong>: Strictly <code>P0 == 0</code>, <code>P1 == 0</code>, <code>interactive_checks_passed == true</code>, within at most <code>3</code> bounded rounds (<code>MAX_UI_VISUAL_AUDIT_ROUNDS = 3</code>).</li>
        </ul>`,
      )}

      <h2 id="guarded-watchdog" data-docs-i18n="tb.ch06.h2.watchdog">6.4 Guarded Diff HITL Attestation &amp; Revert-Rate Auto-Rollback Watchdog</h2>
      <p data-docs-i18n="tb.ch06.wd.p1">
        Clearing all automated gates unlocks—rather than bypasses—human sovereignty. Every proposal enters the <code>guarded</code> approval lane carrying a concrete <code>diffSha256</code> and an explicit <code>Kill Date</code>. Only a fresh human session (never a Service Token) may sign the Hub EdDSA attestation. Once applied via zero-downtime hot reload, the <strong>Revert-Rate Watchdog</strong> monitors post-reload outcomes continuously:
      </p>
      ${tbFormula(
        "tb.ch06.f1.lbl",
        "EQUATION 6.1 — POST-RELOAD REVERT-RATE WATCHDOG & AUTO-REVERT PREDICATE",
        `AutoRevert(run)  <==>  revert_rate_after  >  (run.revert_rate_before + threshold)
PrunePolicy(p)   <==>  (now > p.kill_date)  OR  (p.revert_rate > 0.15)`,
      )}
      ${tbTheorem(
        "tb.ch06.thm1.lbl",
        "THEOREM 6.1 · BOUNDED BLAST RADIUS",
        "tb.ch06.thm1.title",
        "Self-Limiting Autonomous Regression Recovery",
        `<p data-docs-i18n="tb.ch06.thm1.p1"><strong>Invariant</strong>: No autonomous evolution patch can persist in production if it elevates post-reload revert rate beyond <code>baseline + threshold</code>, nor can any unverified experimental change live indefinitely past its <code>Kill Date</code>.</p>
        <p data-docs-i18n="tb.ch06.thm1.p2"><strong>Mechanism</strong>: Whenever <code>evaluate_watchdog()</code> observes <code>revert_rate_after &gt; revert_rate_before + threshold</code>, the orchestrator transitions the run atomically to <code>SelfPrStage::AutoReverted</code> (persisted at <code>0600</code>), restores the previous CAS gene bundle, and records a negative causal edge to prevent repeating the failed mutation. ∎</p>`,
      )}

      ${tbExample(
        "tb.ch06.ex1.lbl",
        "WORKED EXAMPLE 6.1",
        "tb.ch06.ex1.title",
        "End-to-End Watchdog Evaluation & Fail-Closed Visual Rejection",
        `<ol>
          <li data-docs-i18n="tb.ch06.ex1.li1"><strong>Visual Gate Rejection</strong>: An autonomous UI PR submits audit evidence signed by <code>gemini-4-hydrogen-medium</code>. <code>validate_ui_visual_audit_v2</code> detects substring <code>hydrogen</code> on the permanent ban list and transitions the run immediately to <code>SelfPrStage::Rejected</code> before any HITL challenge is minted.</li>
          <li data-docs-i18n="tb.ch06.ex1.li2"><strong>Watchdog Auto-Revert</strong>: Suppose baseline <code>revert_rate_before = 0.04</code> (4.0%) with <code>threshold = 0.05</code> (5.0%). After hot-reloading a new gene, post-reload telemetry hits <code>revert_rate_after = 0.11</code> (11.0% &gt; 9.0%). Watchdog automatically flips state to <code>AutoReverted</code> and restores the prior verified CAS digest in &lt; 10 ms.</li>
        </ol>`,
      )}

      ${codeBlock("bash (run all 11 machine-enforced architecture gates locally)", `./scripts/privacy-scan.sh --all
./scripts/arch-check.sh
# Expected: [arch-check] OK: all 11 architecture gates passed.`, "codebar.tbCh06Gates")}

      ${tbTakeaways([
        { key: "tb.ch06.tk1", html: "<strong>Evolution Gravity Descent</strong> pushes fixes down into zero-token Rust code and hooks (<code>C7/C8</code>) rather than bloating prompts." },
        { key: "tb.ch06.tk2", html: "Four machine gates + a Rust-compiled fail-closed visual gate (<code>Carbon High</code> / <code>Neon XHigh</code>; <code>HY</code> banned) prevent autonomous quality erosion." },
        { key: "tb.ch06.tk3", html: "Cryptographic Guarded Diff HITL signatures, <code>Kill Dates</code>, and the Revert-Rate Watchdog bound every patch's blast radius." },
      ])}
    `,
  };
}
