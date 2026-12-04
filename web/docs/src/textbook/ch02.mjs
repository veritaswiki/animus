/**
 * Textbook Chapter 2 (`/textbook/ch02/`):
 * Universal Multi-ACP Engine & Dual-Plane Isolated Execution.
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
import { CH02_SVG } from "./diagrams-p1.mjs";

export function createCh02Page() {
  return {
    outPath: "textbook/ch02/index.html",
    title: "Chapter 2: Universal Multi-ACP Engine & Dual-Plane Execution — Animus Textbook",
    titleI18nKey: "page.title.tbCh02",
    description:
      "Decoupling 1.36ms zero-async hooks from the resident Rust daemon, 6-provider ACP registry, --process-per-session isolation, quota-trap compile+runtime invariants, real-time approval bridge, and autonomous goal loops.",
    activeHref: "/textbook/ch02/",
    isDocsPage: false,
    isTextbookPage: true,
    chapterSlug: "ch02",
    i18nChunk: "tb-ch02",
    content: `
      ${tbChapterHeader({
        kickerKey: "tb.ch02.kicker",
        kickerEn: "CHAPTER 02 · PART I: EXECUTION ARCHITECTURE",
        titleKey: "tb.ch02.title",
        titleEn: "Universal Multi-ACP Engine &amp; Dual-Plane Isolated Execution",
        leadKey: "tb.ch02.lead",
        leadEn:
          "How Animus achieves a measured <strong>1.36 ms</strong> hook cold start by physically severing the zero-async data plane from the resident Rust control plane—while orchestrating six heterogeneous ACP agent runtimes with compile-time and runtime quota-trap guards.",
        meta: [
          { key: "tb.ch02.m1", html: "1.36 ms Measured Hook" },
          { key: "tb.ch02.m2", html: "6 ACP Providers" },
          { key: "tb.ch02.m3", html: "Dual-Plane MCP (0 Token Tax)" },
        ],
      })}

      <h2 id="dual-plane" data-docs-i18n="tb.ch02.h2.dualplane">2.1 Why Hooks Must Never Boot an Async Runtime</h2>
      <p data-docs-i18n="tb.ch02.dp.p1">
        Every tool call, file write, and turn boundary inside an IDE or coding agent fires synchronous lifecycle hooks (<code>SessionStart</code>, <code>PreInvocation</code>, <code>PreToolUse</code>, <code>PostToolUse</code>, <code>Stop</code>, <code>SessionEnd</code>). If a hook binary links an async reactor (<code>tokio</code>), HTTP stack (<code>hyper</code>/<code>axum</code>), TLS certificates (<code>rustls</code>/<code>openssl</code>), or scripting runtime (Node.js/Python), each tool step pays 40–300 ms of cold-start overhead—destroying interactive latency across a 60-tool turn.
      </p>
      ${tbDef(
        "tb.ch02.def1.lbl",
        "DEFINITION 2.1",
        "tb.ch02.def1.title",
        "Dual-Plane Separation Invariant",
        `<p data-docs-i18n="tb.ch02.def1.p1">Animus partitions execution into two strictly disjoint crates enforced by CI Architecture Gate 1 (<code>scripts/arch-check.sh</code>): (1) the <strong>Data-Plane Hook</strong> (<code>animus-hook</code>), a pure synchronous Rust binary depending solely on <code>animus-protocol</code> and stdlib Unix sockets (<code>0</code> async runtime, <code>0</code> TLS, <code>0</code> crypto); and (2) the <strong>Resident Control Plane</strong> (<code>animus-daemon</code>), which owns long-lived Tokio tasks, ACP child pools, memory graphs, and Cloudflare relay connections.</p>`,
      )}
      ${tbDiagram("tb.ch02.fig1", "Figure 2.1 — Dual-plane isolation separating 1.36 ms zero-async hooks from the resident daemon and 6-provider ACP matrix.", CH02_SVG)}

      <h2 id="acp-registry" data-docs-i18n="tb.ch02.h2.acp">2.2 Universal Multi-ACP Provider Registry &amp; Session Isolation</h2>
      <p data-docs-i18n="tb.ch02.acp.p1">
        Rather than locking users to one vendor CLI, <code>crates/animus-acp</code> models every autonomous coding runtime through a normalized <code>AcpProviderDescriptor</code> and capability bitfield (<code>streaming</code>, <code>mcpHttp</code>, <code>jsonSchemaOutput</code>, <code>interactiveSteer</code>, <code>forkSession</code>):
      </p>
      <div class="table-scroll">
        <table class="table-nowrap-first">
          <thead>
            <tr>
              <th data-docs-i18n="tb.ch02.tbl.prov">Provider ID</th>
              <th data-docs-i18n="tb.ch02.tbl.iso">Isolation &amp; Transport</th>
              <th data-docs-i18n="tb.ch02.tbl.caps">Normalized Capabilities &amp; Guardrails</th>
            </tr>
          </thead>
          <tbody>
            <tr><td><code>antigravity</code></td><td><code>agy acp --stdio --process-per-session</code></td><td data-docs-i18n="tb.ch02.p.agy">Warm session pool, isolated <code>--gemini-dir</code> &amp; <code>--app-data-dir</code>, strict <code>forbid_custom_agent_flag = true</code>.</td></tr>
            <tr><td><code>claude-code</code></td><td>Stdio JSON-RPC / ACP bridge</td><td data-docs-i18n="tb.ch02.p.cc">Streaming deltas, interactive steer, Varlock <code>SCRUB_ENV</code> sanitized env.</td></tr>
            <tr><td><code>codex</code></td><td>Stdio ACP adapter</td><td data-docs-i18n="tb.ch02.p.codex">Structured JSON schema output, sandboxed command execution, worktree scope.</td></tr>
            <tr><td><code>pi</code> / <code>opencode</code></td><td>Stdio / local HTTP ACP</td><td data-docs-i18n="tb.ch02.p.pi">Lightweight multi-model session adapters with uniform turn telemetry.</td></tr>
            <tr><td><code>custom</code></td><td>User-declared ACP binary</td><td data-docs-i18n="tb.ch02.p.custom">Declarative capability manifest in out-of-repo <code>config.toml</code>; zero hardcoded paths.</td></tr>
          </tbody>
        </table>
      </div>

      <h2 id="quota-trap" data-docs-i18n="tb.ch02.h2.quota">2.3 Quota-Trap Dual Invariant (Compile-Time + Runtime)</h2>
      <p data-docs-i18n="tb.ch02.qt.p1">
        On Antigravity ACP, passing a custom <code>--agent</code> argument silently redirects sessions onto an incompatible quota/routing pool and breaks workspace tool permissions. Relying on developer memory or code comments to avoid <code>--agent</code> eventually fails during autonomous refactoring. Animus enforces a <strong>dual-layer invariant</strong>:
      </p>
      ${tbTheorem(
        "tb.ch02.thm1.lbl",
        "THEOREM 2.1 · DUAL INVARIANT",
        "tb.ch02.thm1.title",
        "Zero-Escape Antigravity Quota-Trap Elimination",
        `<p data-docs-i18n="tb.ch02.thm1.p1"><strong>Invariant</strong>: No production build or runtime configuration of Animus can spawn <code>agy</code> with a custom <code>--agent</code> flag.</p>
        <p data-docs-i18n="tb.ch02.thm1.p2"><strong>Enforcement Proof</strong>: (1) <em>Static / Compile-Time Gate</em>: Architecture Gate 3 scans every non-test line across <code>crates/*/src/**/*.rs</code> and fails CI if any CLI builder (<code>.arg</code>, <code>.args</code>, <code>.push</code>, <code>vec!</code>) constructs <code>--agent</code> outside the 7-file rejection allowlist. (2) <em>Runtime Fail-Closed Guard</em>: <code>AcpLaunchConfig::validate()</code> inspects every dynamic user override before <code>Command::spawn</code> and returns <code>Err(AcpError::ForbiddenCustomAgentFlag)</code> whenever <code>provider == Antigravity</code> and any arg starts with <code>--agent</code>. Both static and dynamic vectors are provably closed. ∎</p>`,
      )}

      <h2 id="dual-mcp" data-docs-i18n="tb.ch02.h2.mcp">2.4 Dual-Plane MCP: Zero Schema Token Tax</h2>
      <p data-docs-i18n="tb.ch02.mcp.p1">
        Registering 40 external MCP tools directly into an LLM's function-calling schema burns 12,000–25,000 input tokens on <em>every single turn</em> and degrades tool-selection accuracy. Animus splits MCP into a tiny Control Plane and an unbounded Data Plane:
      </p>
      ${tbFormula(
        "tb.ch02.f1.lbl",
        "EQUATION 2.1 — CONTROL PLANE SCHEMA TOKEN BUDGET",
        `ControlPlaneTools := { animus_render_ui, animus_control }
                     (|T_ctrl| <= 2)

Tokens(T_ctrl)    := ceil(chars(JSON(T_ctrl)) / 3.5)
                     < 900 tokens

Tokens(T_data)    := 0 API tokens
                     (CLI 'animus mcp' over 0600 UDS)`,
      )}

      <h2 id="approval-goal" data-docs-i18n="tb.ch02.h2.goal">2.5 Real-Time Permission Approval Bridge &amp; Autonomous Goal Loop</h2>
      <p data-docs-i18n="tb.ch02.goal.p1">
        When an ACP provider requests elevated permission (shell mutation, destructive git command, or production hot reload), <code>animus-daemon</code> suspends the exact JSON-RPC turn in state <code>TASK_STATE_INPUT_REQUIRED</code> and bridges a typed <code>GuardedApprovalChallenge</code> simultaneously to macOS MyGo, Android Compose, and <code>app.animus.wiki</code>. Execution resumes only after cryptographic verification of a human EdDSA approval attestation bound to <code>diffSha256</code> and a single-use <code>nonce</code>.
      </p>
      <p data-docs-i18n="tb.ch02.goal.p2">
        For long-horizon multi-turn tasks, the <strong>Autonomous Goal Execution Loop</strong> pairs heterogeneous DAG scheduling (<code>CodeNode</code> deterministic checks + <code>AgentNode</code> reasoning steps) with a 3-round rework circuit breaker: if a single task unit fails verification three consecutive times, the loop halts escalation, extracts a structured <code>LearningEdge</code> into cognitive memory (Chapter 3), and surfaces an exact diagnostic report rather than burning unbounded tokens.
      </p>

      ${tbExample(
        "tb.ch02.ex1.lbl",
        "WORKED EXAMPLE 2.1",
        "tb.ch02.ex1.title",
        "Latency & Token Accounting Over a 50-Tool Autonomous Turn",
        `<p data-docs-i18n="tb.ch02.ex1.p1">Compare a conventional Node/Tokio hook + flat 35-tool MCP setup against Animus Dual-Plane execution over a 50-step refactor:</p>
        <ul>
          <li data-docs-i18n="tb.ch02.ex1.li1"><strong>Hook Overhead</strong>: Conventional 85 ms/call × 100 pre/post hooks = <strong>8,500 ms</strong> wasted. Animus <code>animus-hook</code> at <code>1.36 ms</code> × 100 = <strong>136 ms</strong> total (62.5× faster), while forwarding <code>X-Animus-Noema-Locus</code> over <code>0600</code> UDS.</li>
          <li data-docs-i18n="tb.ch02.ex1.li2"><strong>Tool Schema Tokens</strong>: Flat 35 MCP tools (~14,000 tokens/turn) × 15 LLM turns = <strong>210,000</strong> schema tokens. Animus Control Plane (2 tools, ~620 tokens) + <code>animus mcp</code> CLI Data Plane (0 schema tokens) = <strong>9,300</strong> tokens total (95.6% reduction).</li>
        </ul>`,
      )}

      ${codeBlock("bash (inspect zero-async hook dependency tree & invoke data-plane MCP)", `# Verify animus-hook links 0 async/HTTP/TLS/crypto crates:
cargo tree -p animus-hook --edges normal --locked

# Query an external MCP server over 0600 UDS (0 schema tax):
animus mcp list
animus mcp call github search_issues \\
  '{"repo":"veritaswiki/animus","state":"open"}'`, "codebar.tbCh02Cli")}

      ${tbTakeaways([
        { key: "tb.ch02.tk1", html: "Severing synchronous <code>animus-hook</code> (<code>1.36 ms</code>) from resident <code>animus-daemon</code> eliminates hook latency accumulation across dense tool loops." },
        { key: "tb.ch02.tk2", html: "Multi-ACP normalization with <code>--process-per-session</code> and compile+runtime quota-trap guards makes six agent engines safely interchangeable." },
        { key: "tb.ch02.tk3", html: "Dual-Plane MCP caps LLM schema footprint under <code>900 tokens</code> (&le; 2 tools) while scaling data-plane tools arbitrarily over <code>0600</code> UDS." },
      ])}
    `,
  };
}
