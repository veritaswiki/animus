/**
 * Lazy-loaded Demo Preview fixtures for the Animus Web Console SPA.
 * Never parsed on live authenticated initial page load.
 */

import { createDemoNoemaTopology } from "./demo-noema.js";

export function createDemoFixtures(origin = location.origin) {
  const harnesses = [
    {
      harnessId: "cloud-dev",
      displayName: "Cloud Linux Harness",
      channel: "dev",
      keyId: "cloud-dev-ed25519-1",
      status: "online",
      lastSeenAt: Date.now() - 8_000,
      activeEpoch: 4,
      health: {
        acpPoolReady: true,
        activeTasks: 2,
        revertRate: 0.04,
        daemonVersion: "0.2.0-dev",
        contextUtilization: 0.34,
        cacheHitRatio: 0.88,
      },
      agents: [
        {
          agentId: "cloud-dev:antigravity",
          hostId: "cloud-dev",
          provider: "antigravity",
          displayName: "Antigravity ACP",
          version: "0.2.0",
          available: true,
          status: "ready",
          activeSessions: 2,
          capabilities: {
            streaming: true,
            mcpHttp: true,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: true,
            forbidCustomAgentFlag: true,
          },
          tags: ["primary", "genui"],
        },
        {
          agentId: "cloud-dev:claude-code",
          hostId: "cloud-dev",
          provider: "claude-code",
          displayName: "Claude Code ACP",
          version: "1.0.0",
          available: true,
          status: "busy",
          activeSessions: 1,
          capabilities: {
            streaming: true,
            mcpHttp: true,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: true,
            forbidCustomAgentFlag: false,
          },
          tags: ["review"],
        },
        {
          agentId: "cloud-dev:codex",
          hostId: "cloud-dev",
          provider: "codex",
          displayName: "Codex ACP",
          version: "1.0.0",
          available: true,
          status: "ready",
          activeSessions: 0,
          capabilities: {
            streaming: true,
            mcpHttp: true,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: false,
            forbidCustomAgentFlag: false,
          },
          tags: ["fast-patch"],
        },
        {
          agentId: "cloud-dev:pi",
          hostId: "cloud-dev",
          provider: "pi",
          displayName: "Pi ACP",
          version: "0.9.0",
          available: true,
          status: "ready",
          activeSessions: 0,
          capabilities: {
            streaming: true,
            mcpHttp: false,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: true,
            forbidCustomAgentFlag: false,
          },
          tags: ["lightweight"],
        },
        {
          agentId: "cloud-dev:opencode",
          hostId: "cloud-dev",
          provider: "opencode",
          displayName: "OpenCode ACP",
          version: "0.8.0",
          available: true,
          status: "ready",
          activeSessions: 1,
          capabilities: {
            streaming: true,
            mcpHttp: true,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: true,
            forbidCustomAgentFlag: false,
          },
          tags: ["multi-model"],
        },
      ],
      agentCard: {
        name: "Animus Harness (cloud-dev)",
        description: "Self-evolving ACP + GenUI harness behind NAT (channel=dev).",
        version: "0.2.0",
        supportedInterfaces: [
          { url: `${origin}/a2a/cloud-dev`, protocolBinding: "JSONRPC", protocolVersion: "1.0", tenant: "cloud-dev" },
          { url: `${origin}/a2a/cloud-dev`, protocolBinding: "HTTP+JSON", protocolVersion: "1.0", tenant: "cloud-dev" },
        ],
        capabilities: {
          streaming: true,
          pushNotifications: false,
          extendedAgentCard: true,
          extensions: [
            { uri: "https://animus.wiki/extensions/genui/v1", required: false },
            { uri: "https://animus.wiki/extensions/guarded-approval/v1", required: false },
            { uri: "https://animus.wiki/extensions/ops-control/v1", required: false },
          ],
        },
        defaultInputModes: ["text/plain", "application/json"],
        defaultOutputModes: ["text/plain", "application/vnd.animus.card+json"],
        skills: [
          { id: "coding-session", name: "ACP Coding Session", description: "Isolated ACP + FreeHand context", tags: ["acp", "genui"] },
          { id: "ops-control", name: "Ops Control", description: "Channel-scoped deploy/restart/rollback", tags: ["ops"] },
        ],
        signatures: [{ protected: "eyJhbGciOiJFZERTQSIsInR5cCI6IkpPU0UifQ", signature: "demo-verified" }],
      },
    },
    {
      harnessId: "macbook-stable",
      displayName: "Apple Silicon Workstation",
      channel: "stable",
      keyId: "macbook-stable-ed25519-1",
      status: "online",
      lastSeenAt: Date.now() - 14_000,
      activeEpoch: 2,
      health: {
        acpPoolReady: true,
        activeTasks: 0,
        revertRate: 0.01,
        daemonVersion: "0.2.0",
        contextUtilization: 0.16,
        cacheHitRatio: 0.93,
      },
      agents: [
        {
          agentId: "macbook-stable:antigravity",
          hostId: "macbook-stable",
          provider: "antigravity",
          displayName: "Antigravity ACP",
          version: "0.2.0",
          available: true,
          status: "ready",
          activeSessions: 1,
          capabilities: {
            streaming: true,
            mcpHttp: true,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: true,
            forbidCustomAgentFlag: true,
          },
          tags: ["stable", "genui"],
        },
        {
          agentId: "macbook-stable:claude-code",
          hostId: "macbook-stable",
          provider: "claude-code",
          displayName: "Claude Code ACP",
          version: "1.0.0",
          available: true,
          status: "ready",
          activeSessions: 0,
          capabilities: {
            streaming: true,
            mcpHttp: true,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: true,
            forbidCustomAgentFlag: false,
          },
          tags: ["stable"],
        },
        {
          agentId: "macbook-stable:codex",
          hostId: "macbook-stable",
          provider: "codex",
          displayName: "Codex ACP",
          version: "1.0.0",
          available: true,
          status: "ready",
          activeSessions: 0,
          capabilities: {
            streaming: true,
            mcpHttp: true,
            jsonSchemaOutput: true,
            interactiveSteer: true,
            forkSession: false,
            forbidCustomAgentFlag: false,
          },
          tags: ["stable"],
        },
      ],
      agentCard: {
        name: "Animus Harness (macbook-stable)",
        description: "Daily-driver stable Animus harness behind NAT.",
        version: "0.2.0",
        supportedInterfaces: [
          { url: `${origin}/a2a/macbook-stable`, protocolBinding: "JSONRPC", protocolVersion: "1.0", tenant: "macbook-stable" },
          { url: `${origin}/a2a/macbook-stable`, protocolBinding: "HTTP+JSON", protocolVersion: "1.0", tenant: "macbook-stable" },
        ],
        capabilities: { streaming: true, pushNotifications: false, extendedAgentCard: true },
        defaultInputModes: ["text/plain"],
        defaultOutputModes: ["text/plain", "application/vnd.animus.card+json"],
        skills: [{ id: "coding-session", name: "ACP Coding Session", description: "Stable channel coding", tags: ["stable"] }],
        signatures: [{ protected: "eyJhbGciOiJFZERTQSIsInR5cCI6IkpPU0UifQ", signature: "demo-verified" }],
      },
    },
  ];

  const approvals = [
    {
      approvalId: "appr-demo-001",
      taskId: "task-evolve-42",
      channel: "dev",
      action: "evolution.apply_diff",
      diffSha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      status: "pending",
      expiresAt: Date.now() + 9 * 60 * 1000,
      challenge: {
        approvalId: "appr-demo-001",
        taskId: "task-evolve-42",
        lane: "guarded",
        channel: "dev",
        action: "evolution.apply_diff",
        summary: "Promote C8 Stop hook enforcing Tier 1 CardSchema emission (Revert Rate 0.04 <= 0.15)",
        diffSha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        diffPreview: [
          "--- a/genes/c8/stop-hook.toml",
          "+++ b/genes/c8/stop-hook.toml",
          "@@ -1,4 +1,5 @@",
          " mode = \"strict_genui\"",
          "-fallback_plain = true",
          "+fallback_plain = false",
          "+require_tier1_summary = true",
        ].join("\n"),
        expiresAt: new Date(Date.now() + 9 * 60 * 1000).toISOString(),
        nonce: "demo-nonce-32b",
      },
    },
  ];

  const demoCard = {
    schema_version: "1.0",
    title: "Harness² Fleet Diagnostics & GenUI Showcase",
    subtitle: "All 7 Tier 1 native CardSchema blocks rendered with zero arbitrary HTML",
    blocks: [
      {
        type: "summary",
        headline: "Relay Hibernation Active · Zero Public Inbound Ports",
        body: "All enrolled daemons maintain outbound TLS 1.3 WebSockets with 25s edge auto-pong and <1 KB hibernation attachments.",
        severity: "success",
        badges: ["A2A 1.0", "Ed25519", "Zero Trust"],
      },
      {
        type: "kpi_row",
        items: [
          { label: "KV Cache Hit", value: "88%", delta: "+6%", tone: "positive" },
          { label: "Context Meter", value: "34%", delta: "Rollover OK", tone: "neutral" },
          { label: "Revert Rate", value: "4.0%", delta: "< 15% gate", tone: "positive" },
        ],
      },
      {
        type: "compare_table",
        columns: ["Channel", "Profile Dir", "Port", "Deploy Policy"],
        rows: [
          ["dev", "~/.animus-dev", "17421", "Isolated branch / worktree"],
          ["stable", "~/.animus", "17420", "Signed vX.Y.Z Tag + SHA256SUMS"],
        ],
        highlight_column: 3,
        caption: "Dual-Channel physical isolation contract",
      },
      {
        type: "dag_status",
        dag_id: "dag-release-09",
        active_rework_rounds: 0,
        nodes: [
          { node_id: "n1", label: "privacy-scan", kind: "code", state: "succeeded" },
          { node_id: "n2", label: "a2a-contract-check", kind: "code", state: "succeeded" },
          { node_id: "n3", label: "shadow-replay", kind: "agent", state: "running" },
        ],
      },
      {
        type: "code_block",
        filename: "relay-ping.json",
        language: "json",
        max_lines: 8,
        code: JSON.stringify(
          { jsonrpc: "2.0", id: "1", method: "SendStreamingMessage", params: { tenant: "cloud-dev" } },
          null,
          2,
        ),
      },
      {
        type: "diff_approval",
        proposal_id: "appr-demo-001",
        title: "Enforce Tier 1 GenUI Stop Hook",
        summary: "Causally attributed improvement from slow-loop shadow replay.",
        lane: "guarded",
        files: [{ path: "genes/c8/stop-hook.toml", additions: 2, deletions: 1 }],
        approve_action_id: "approve:appr-demo-001",
        reject_action_id: "reject:appr-demo-001",
      },
      {
        type: "action_bar",
        actions: [
          { id: "ops.status", label: "Run ops.status", style: "primary" },
          { id: "demo.tier2", label: "Render Tier 2 Sandbox Widget", style: "secondary" },
        ],
      },
    ],
  };

  const tier2Widget = {
    kind: "html_widget",
    title: "Latency Sparkline (Sandboxed Tier 2 SVG)",
    summary: "Interactive zero-egress sparkline rendered inside null-origin iframe",
    max_height_px: 196,
    html: `<div style="display:flex;flex-direction:column;gap:8px;font-size:13px;">
      <div style="display:flex;justify-content:space-between;align-items:center;">
        <strong>Edge Relay RTT (ms)</strong>
        <button onclick="window.animusEmitAction('tier2.refresh_rtt',{sample:14})" style="padding:4px 10px;border-radius:6px;border:1px solid #38bdf8;background:transparent;color:inherit;cursor:pointer;">Emit Host Action</button>
      </div>
      <svg viewBox="0 0 300 70" style="width:100%;height:70px;">
        <polyline fill="none" stroke="#38bdf8" stroke-width="2.5" points="0,48 40,40 80,44 120,25 160,30 200,18 240,22 300,14"/>
      </svg>
      <div style="opacity:0.75;font-size:11px;">Origin is isolated (null) · connect-src 'none' · zero cookies accessible.</div>
    </div>`,
  };

  const aclRules = [
    {
      callerHarnessId: "macbook-stable",
      targetHarnessId: "cloud-dev",
      allowedSkills: ["coding-session"],
    },
  ];

  const selfPrRuns = [
    {
      runId: "selfpr-demo-001",
      createdAt: new Date(Date.now() - 240_000).toISOString(),
      updatedAt: new Date(Date.now() - 30_000).toISOString(),
      stage: "awaiting_approval",
      dryRun: false,
      provider: "antigravity",
      defect: {
        defectId: "defect-demo-001",
        source: "arch_gate_violation",
        severity: "p1",
        title: "Enforce KV-cache stable prefix ordering in AI Memory frame compiler",
        description:
          "Dynamic active_goal slot appeared before causal_rule invariant slot during high-churn session rollover.",
        fileHint: "crates/animus-core/src/ai_memory.rs",
        lineHint: 128,
        evidenceHash: "ffa58a6489f54ecb750ed593939e0d63ca2e4778d76e4030ae039f323d50325a",
        definitionOfDone: "AiMemoryFrame::validate_budget() passes across all compiled frames",
        recurrenceCount: 2,
        score: 0.92,
      },
      worktreeBranch: "self-improve/defect-demo-001",
      diffSha256: "9d8b0063a73eb71c04f4883dd7958abbefe0f521a5d8e9fcb385e0a659ad3ae5",
      attributionVerdict: "attributed",
      verificationLayers: [
        {
          layer: "privacy_scan",
          passed: true,
          durationMs: 95,
          summary: "0 violations across workspace",
        },
        {
          layer: "arch_check",
          passed: true,
          durationMs: 410,
          summary: "11/11 architecture gates passed",
        },
        {
          layer: "unit_and_contract_tests",
          passed: true,
          durationMs: 2850,
          summary: "Workspace & golden tests green",
        },
        {
          layer: "shadow_replay",
          passed: true,
          durationMs: 1740,
          summary: "Attribution verdict: attributed",
        },
      ],
      prUrl: "https://git.example.com/animus/animus/pull/42",
      prNumber: 42,
      killDate: "2026-06-22T12:00:00Z",
      revertRateBefore: 0.11,
      revertRateAfter: 0.02,
      approvalChallengeId: "appr-demo-001",
      summary: "All 4 verification layers passed; ready for Guarded HITL approval & Hot Reload",
    },
  ];

  const messages = [
    {
      id: "demo-card-1",
      role: "ROLE_AGENT",
      harnessId: "cloud-dev",
      state: "TASK_STATE_WORKING",
      card: demoCard,
      ts: Date.now() - 5000,
    },
    {
      id: "demo-selfpr-1",
      role: "ROLE_AGENT",
      harnessId: "cloud-dev",
      state: "TASK_STATE_INPUT_REQUIRED",
      selfPrRun: selfPrRuns[0],
      ts: Date.now() - 3500,
    },
    {
      id: "demo-tier2-1",
      role: "ROLE_AGENT",
      harnessId: "cloud-dev",
      tier2: tier2Widget,
      ts: Date.now() - 2000,
    },
  ];

  const noemaTopology = createDemoNoemaTopology();

  return { harnesses, approvals, selfPrRuns, aclRules, messages, tier2Widget, noemaTopology };
}
