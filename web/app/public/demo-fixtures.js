/**
 * Lazy-loaded Demo Preview & `break-ui` Adversarial Stress Fixtures.
 * Never parsed on live authenticated initial page load.
 */

import { createDemoNoemaTopology } from "./demo-noema.js";

function makeAgentsForCloud() {
  return [
    {
      agentId: "cloud-dev:antigravity",
      hostId: "cloud-dev",
      provider: "antigravity",
      displayName: "Antigravity",
      version: "0.3.0",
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
      tags: ["primary"],
    },
    {
      agentId: "cloud-dev:claude-code",
      hostId: "cloud-dev",
      provider: "claude-code",
      displayName: "Claude Code",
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
      displayName: "Codex",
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
      tags: ["patch"],
    },
    {
      agentId: "cloud-dev:opencode",
      hostId: "cloud-dev",
      provider: "opencode",
      displayName: "OpenCode",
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
  ];
}

export function createDemoFixtures(origin = location.origin, locale = "en") {
  const isZh = locale === "zh-CN";

  const harnesses = [
    {
      harnessId: "cloud-dev",
      displayName: isZh ? "云端开发主机" : "Cloud Workstation",
      channel: "dev",
      keyId: "cloud-dev-ed25519-1",
      status: "online",
      lastSeenAt: Date.now() - 8_000,
      activeEpoch: 4,
      health: {
        acpPoolReady: true,
        activeTasks: 2,
        revertRate: 0.04,
        daemonVersion: "0.3.0",
        contextUtilization: 0.38,
        cacheHitRatio: 0.914,
      },
      agents: makeAgentsForCloud(),
      agentCard: {
        name: "Animus Workspace (cloud-dev)",
        description: "Private outbound-connected development workspace.",
        version: "0.3.0",
        supportedInterfaces: [
          { url: `${origin}/a2a/cloud-dev`, protocolBinding: "JSONRPC", protocolVersion: "1.0", tenant: "cloud-dev" },
        ],
        capabilities: { streaming: true, pushNotifications: false, extendedAgentCard: true },
        signatures: [{ protected: "eyJhbGciOiJFZERTQSIsInR5cCI6IkpPU0UifQ", signature: "demo-verified" }],
      },
    },
    {
      harnessId: "macbook-stable",
      displayName: isZh ? "本地 Mac 稳定主机" : "Apple Silicon Studio",
      channel: "stable",
      keyId: "macbook-stable-ed25519-1",
      status: "online",
      lastSeenAt: Date.now() - 14_000,
      activeEpoch: 2,
      health: {
        acpPoolReady: true,
        activeTasks: 0,
        revertRate: 0.01,
        daemonVersion: "0.3.0",
        contextUtilization: 0.16,
        cacheHitRatio: 0.942,
      },
      agents: [
        {
          agentId: "macbook-stable:antigravity",
          hostId: "macbook-stable",
          provider: "antigravity",
          displayName: "Antigravity",
          version: "0.3.0",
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
          tags: ["stable"],
        },
        {
          agentId: "macbook-stable:claude-code",
          hostId: "macbook-stable",
          provider: "claude-code",
          displayName: "Claude Code",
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
      ],
      agentCard: {
        name: "Animus Workspace (macbook-stable)",
        description: "Stable daily-driver workspace.",
        version: "0.3.0",
        supportedInterfaces: [
          { url: `${origin}/a2a/macbook-stable`, protocolBinding: "JSONRPC", protocolVersion: "1.0", tenant: "macbook-stable" },
        ],
        capabilities: { streaming: true, pushNotifications: false, extendedAgentCard: true },
        signatures: [{ protected: "eyJhbGciOiJFZERTQSIsInR5cCI6IkpPU0UifQ", signature: "demo-verified" }],
      },
    },
  ];

  const approvals = [
    {
      approvalId: "appr-demo-001",
      taskId: "task-evolve-42",
      channel: "dev",
      action: isZh ? "更新上下文前缀排序规则" : "Enforce stable KV-cache prefix order",
      diffSha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      status: "pending",
      expiresAt: Date.now() + 9 * 60 * 1000,
      challenge: {
        approvalId: "appr-demo-001",
        taskId: "task-evolve-42",
        lane: "guarded",
        channel: "dev",
        action: "evolution.apply_diff",
        summary: isZh
          ? "固定工作记忆前缀顺序以提升缓存命中率至 91.4%"
          : "Lock stable working-memory prefix ordering to maintain 91.4% cache hit rate",
        diffSha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        diffPreview: [
          "--- a/crates/animus-core/src/ai_memory.rs",
          "+++ b/crates/animus-core/src/ai_memory.rs",
          "@@ -122,4 +122,6 @@",
          " fn compile_prefix(slots: &[Slot]) -> Vec<Slot> {",
          "-  slots.to_vec()",
          "+  let (stable, dynamic): (Vec<_>, Vec<_>) = slots.iter().cloned().partition(|s| s.stable_prefix);",
          "+  [stable, dynamic].concat()",
          " }",
        ].join("\n"),
        expiresAt: new Date(Date.now() + 9 * 60 * 1000).toISOString(),
        nonce: "demo-nonce-32b",
      },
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
        title: isZh
          ? "固定工作记忆前缀排序，消除会话接力后的缓存失效"
          : "Preserve stable prefix order in memory frame compiler",
        description: isZh
          ? "在高频会话切换后，动态目标槽位出现在稳定规则槽位之前，导致缓存命中下降。"
          : "Dynamic goal slots appeared ahead of immutable rule slots during session rollover.",
        fileHint: "crates/animus-core/src/ai_memory.rs",
        lineHint: 128,
        definitionOfDone: "Memory frame budget and prefix invariants pass across all test vectors",
      },
      worktreeBranch: "feat/v0.3-flagship-web-ui",
      diffSha256: "9d8b0063a73eb71c04f4883dd7958abbefe0f521a5d8e9fcb385e0a659ad3ae5",
      attributionVerdict: "attributed",
      verificationLayers: [
        { layer: "privacy_scan", passed: true, durationMs: 95, summary: isZh ? "隐私扫描 · 0 违规" : "Privacy scan · 0 issues" },
        { layer: "arch_check", passed: true, durationMs: 410, summary: isZh ? "架构门禁 · 11/11 通过" : "Architecture · 11/11 passed" },
        { layer: "unit_and_contract_tests", passed: true, durationMs: 2850, summary: isZh ? "单测与契约全绿" : "Unit & contract tests green" },
        { layer: "shadow_replay", passed: true, durationMs: 1740, summary: isZh ? "影子回放 · 因果归因通过" : "Shadow replay · attributed" },
      ],
      prUrl: "https://git.example.com/animus/animus/pull/42",
      prNumber: 42,
      killDate: "2026-06-22T12:00:00Z",
      revertRateBefore: 0.11,
      revertRateAfter: 0.02,
      approvalChallengeId: "appr-demo-001",
      summary: isZh ? "4 项验证门禁已全部通过，等待人工审批。" : "All 4 verification checks passed; ready for review.",
    },
  ];

  const demoCard = {
    schema_version: "1.0",
    title: isZh ? "工作区运行概览" : "Workspace Health Summary",
    subtitle: isZh ? "跨主机实时状态与关键指标" : "Live runtime telemetry across connected hosts",
    blocks: [
      {
        type: "summary",
        headline: isZh ? "所有通道健康 · 缓存效率处于最佳区间" : "All workspaces healthy · optimal cache efficiency",
        body: isZh
          ? "开发主机与稳定主机均通过加密出站通道保持在线，无待处理错误。"
          : "Both development and stable hosts are online over encrypted outbound connections with zero active errors.",
        severity: "success",
        badges: isZh ? ["0.3.0", "2 台主机在线", "零公网端口"] : ["0.3.0", "2 hosts online", "Zero open ports"],
      },
      {
        type: "kpi_row",
        items: [
          { label: isZh ? "缓存命中" : "Cache Hit", value: "91.4%", delta: "+5.2%", tone: "positive" },
          { label: isZh ? "上下文占用" : "Context", value: "38%", delta: "76k / 200k", tone: "neutral" },
          { label: isZh ? "变更回退率" : "Revert Rate", value: "2.0%", delta: "-9.0%", tone: "positive" },
        ],
      },
      {
        type: "compare_table",
        columns: isZh ? ["通道", "配置目录", "本地端口", "发布策略"] : ["Channel", "Profile Dir", "Local Port", "Release Policy"],
        rows: [
          ["dev", "~/.animus-dev", "17421", isZh ? "隔离开发分支" : "Isolated dev branch"],
          ["stable", "~/.animus", "17420", isZh ? "签名版本与校验和" : "Signed release + checksums"],
        ],
        highlight_column: 3,
        caption: isZh ? "双通道物理隔离配置" : "Dual-channel physical isolation",
      },
      {
        type: "action_bar",
        actions: [
          { id: "demo.stream", label: isZh ? "播放流式输出演示" : "Play Streaming Demo", style: "primary" },
          { id: "demo.tier2", label: isZh ? "打开交互延迟图表" : "Open Interactive Chart", style: "secondary" },
        ],
      },
    ],
  };

  const tier2Widget = {
    kind: "html_widget",
    title: isZh ? "中继延迟曲线（毫秒）" : "Relay Latency Sparkline (ms)",
    summary: isZh ? "离线 SVG 交互图表" : "Self-contained interactive SVG chart",
    max_height_px: 152,
    html: `<div style="display:flex;flex-direction:column;gap:8px;font-size:13px;color:var(--t2-fg,inherit);">
      <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;">
        <strong>${isZh ? "往返延迟 (ms)" : "Round-Trip Latency (ms)"}</strong>
        <button onclick="window.animusEmitAction('tier2.refresh_rtt',{sample:14})" style="padding:4px 10px;border-radius:6px;border:1px solid var(--t2-accent,#0369a1);background:transparent;color:var(--t2-accent,#0369a1);font-weight:500;cursor:pointer;">${isZh ? "刷新采样" : "Refresh Sample"}</button>
      </div>
      <svg viewBox="0 0 300 68" style="width:100%;height:68px;display:block;">
        <polyline fill="none" stroke="var(--t2-accent,#0369a1)" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" points="0,46 42,38 84,42 126,24 168,28 210,16 252,20 300,13"/>
      </svg>
      <div style="color:var(--t2-muted,inherit);font-size:11.5px;font-variant-numeric:tabular-nums;">${isZh ? "p50 14ms · p95 22ms · 0 丢帧" : "p50 14ms · p95 22ms · 0 dropped frames"}</div>
    </div>`,
  };

  const touchedFiles = [
    {
      path: "web/app/public/i18n/index.js",
      additions: 118,
      deletions: 0,
      expanded: false,
      diff: [
        "@@ -1,4 +1,6 @@",
        "+const LOCALE_LOADERS = Object.freeze({",
        "+  \"zh-CN\": () => import(\"./zh-CN.js\"),",
        "+});",
        "+export async function loadLocaleCatalog(locale) { ... }",
      ].join("\n"),
    },
    {
      path: "web/app/public/views/streaming.js",
      additions: 242,
      deletions: 18,
      expanded: false,
      diff: [
        "@@ -42,5 +42,7 @@",
        "-container.scrollTop = container.scrollHeight;",
        "+if (pinned) {",
        "+  scrollToBottom({ smooth: false });",
        "+}",
      ].join("\n"),
    },
    {
      path: "crates/animus-core/src/ai_memory.rs",
      additions: 14,
      deletions: 4,
      expanded: false,
      diff: [
        "@@ -122,4 +122,6 @@",
        "-  slots.to_vec()",
        "+  let (stable, dynamic): (Vec<_>, Vec<_>) = slots.iter().cloned().partition(|s| s.stable_prefix);",
        "+  [stable, dynamic].concat()",
      ].join("\n"),
    },
  ];

  const memoryItems = [
    {
      title: isZh ? "双通道隔离规范" : "Dual-channel isolation invariant",
      source: "workspace-rule",
      content: isZh
        ? "开发通道（17421 / ~/.animus-dev）与稳定通道（17420 / ~/.animus）始终物理隔离，互不共享密钥或偏好设置。"
        : "Dev channel (17421 / ~/.animus-dev) and stable channel (17420 / ~/.animus) never share keys, sockets, or preferences.",
    },
    {
      title: isZh ? "前缀稳定缓存策略" : "Stable KV-cache prefix ordering",
      source: "memory-graph",
      content: isZh
        ? "不变规则槽位始终排在动态会话目标之前，确保长对话维持 90%+ 缓存命中率。"
        : "Immutable policy slots must always precede dynamic turn goals to preserve 90%+ KV-cache reuse.",
    },
  ];

  const messages = [
    {
      id: "demo-user-1",
      role: "ROLE_USER",
      authorLabel: isZh ? "你" : "You",
      text: isZh
        ? "梳理 v0.3.0 Web 控制台的动态国际化、流式输出节奏与双侧栏改造进度，并给出关键指标。"
        : "Summarize the v0.3.0 Web workspace upgrade across dynamic i18n, paced streaming output, and dual-sidebar ergonomics.",
      ts: Date.now() - 45_000,
    },
    {
      id: "demo-turn-1",
      role: "ROLE_AGENT",
      authorLabel: "Antigravity · cloud-dev",
      state: "TASK_STATE_COMPLETED",
      thinking: {
        status: "summarized",
        summary: isZh
          ? "已核对契约定义、按需词典拆分及双侧栏布局约束"
          : "Verified preferences contract, lazy locale splitting, and dual-sidebar budgets",
        durationMs: 2_380,
        text: isZh
          ? "1. 检查 GET/PATCH /api/v1/preferences 字段与 Rust 端 camelCase 契约完全一致。\n2. 确认 zh-CN 词典通过动态 import() 按需加载，不占用英文首屏体积。\n3. 核验 Smart Sticky Scroll 阈值 48px，确保用户上滑立即让权不抢滚动条。"
          : "1. Verified GET/PATCH /api/v1/preferences camelCase parity against Rust daemon contracts.\n2. Confirmed zh-CN catalog loads strictly via dynamic import(), keeping initial bundle lean.\n3. Validated Smart Sticky Scroll 48px threshold yields immediately on upward user scroll.",
      },
      toolGroups: [
        {
          group_id: "grp-demo-01",
          status: "completed",
          semantic_label: isZh
            ? "已完成 4 项操作（读取 2 · 修改 1 · 测试 1）"
            : "Completed 4 actions (2 reads · 1 edit · 1 test)",
          completed_count: 4,
          total_count: 4,
          duration_ms: 1_890,
          steps: [
            {
              step_id: "step-1",
              category: "read",
              title: isZh ? "读取偏好与流式协议契约" : "Inspect stream & preferences contracts",
              target: "contracts/golden/daemon-api.json",
              status: "completed",
              duration_ms: 110,
            },
            {
              step_id: "step-2",
              category: "read",
              title: isZh ? "检查共享视觉 Token 定义" : "Inspect shared color & motion tokens",
              target: "web/shared/tokens.css",
              status: "completed",
              duration_ms: 85,
            },
            {
              step_id: "step-3",
              category: "edit",
              title: isZh ? "实现增量防闪烁流式渲染器" : "Implement incremental Markdown & sticky scroll",
              target: "web/app/public/views/streaming.js",
              status: "completed",
              diff_summary: "+242 -18",
              duration_ms: 425,
            },
            {
              step_id: "step-4",
              category: "test",
              title: isZh ? "运行双语一致性与体积预算校验" : "Run i18n parity & bundle budget suite",
              target: "web/app/tests/",
              status: "completed",
              exit_code: 0,
              diff_summary: "100% parity",
              duration_ms: 1_270,
            },
          ],
        },
      ],
      text: isZh
        ? `### v0.3.0 旗舰工作台已就绪

核心体验升级已按模块化架构完成：

- **动态按需双语**：默认英文兜底，简体中文词典通过 \`await import("./zh-CN.js")\` 按需加载，切换即时生效且刷新零闪烁。
- **三层渐进信息披露**：思考过程默认自动折叠为单行摘要，连续工具调用自动归组并支持按需展开单步 Diff。
- **智能滚动防抢夺**：底部吸附时柔和跟随；一旦向上浏览历史消息，自动滚动立即让权并显示「回到底部」微按钮。

\`\`\`javascript
// On-demand locale loading keeps initial boot payload lean
export async function loadLocaleCatalog(locale) {
  const loader = LOCALE_LOADERS[locale];
  return loader ? (await loader()).messages : enMessages;
}
\`\`\``
        : `### v0.3.0 Flagship Workspace Ready

All core ergonomics upgrades are live across the web console:

- **On-Demand Bilingual i18n**: English ships synchronously while \`zh-CN\` loads lazily via \`await import("./zh-CN.js")\`, switching instantaneously with zero FOUC on reload.
- **3-Layer Progressive Disclosure**: Reasoning blocks collapse to quiet summaries by default, and consecutive tool actions group cleanly with expandable per-step diffs.
- **Smart Sticky Scroll**: Follows live tokens while anchored at the bottom, and immediately yields the moment you scroll upward to read earlier turns.

\`\`\`javascript
// On-demand locale loading keeps initial boot payload lean
export async function loadLocaleCatalog(locale) {
  const loader = LOCALE_LOADERS[locale];
  return loader ? (await loader()).messages : enMessages;
}
\`\`\``,
      ts: Date.now() - 25_000,
    },
    {
      id: "demo-card-1",
      role: "ROLE_AGENT",
      authorLabel: "Antigravity · cloud-dev",
      card: demoCard,
      ts: Date.now() - 12_000,
    },
    {
      id: "demo-selfpr-1",
      role: "ROLE_AGENT",
      authorLabel: "Antigravity · cloud-dev",
      state: "TASK_STATE_INPUT_REQUIRED",
      selfPrRun: selfPrRuns[0],
      ts: Date.now() - 8_000,
    },
    {
      id: "demo-tier2-1",
      role: "ROLE_AGENT",
      authorLabel: "Antigravity · cloud-dev",
      tier2: tier2Widget,
      ts: Date.now() - 4_000,
    },
  ];

  const contextMeter = {
    inputTokens: 76_400,
    outputTokens: 4_820,
    cacheReadTokens: 69_830,
    contextWindowTokens: 200_000,
    memoryFrameBytes: 1_840,
    memoryFrameLimit: 3_072,
    avgLatencyMs: 1_640,
    rolloverRecommended: false,
    turn: 4,
  };

  const sessions = [
    {
      id: "sess-flagship-01",
      title: isZh ? "v0.3.0 旗舰前端架构升级" : "v0.3.0 Flagship UI Overhaul",
      hostId: "cloud-dev",
      channel: "dev",
      branch: "feat/v0.3-flagship-web-ui",
      status: "approval",
      updatedAt: Date.now() - 4_000,
      messages,
      touchedFiles,
      memoryItems,
      contextMeter,
    },
    {
      id: "sess-memory-02",
      title: isZh ? "工作记忆前缀缓存优化" : "KV-Cache Prefix Ordering Audit",
      hostId: "cloud-dev",
      channel: "dev",
      branch: "fix/memory-prefix",
      status: "running",
      updatedAt: Date.now() - 190_000,
      messages: [
        {
          id: "mem-sess-1",
          role: "ROLE_USER",
          authorLabel: isZh ? "你" : "You",
          text: isZh ? "验证所有稳定规则槽位在记忆帧编译时保持置顶。" : "Verify immutable policy slots remain pinned first in compiled memory frames.",
          ts: Date.now() - 210_000,
        },
        {
          id: "mem-sess-2",
          role: "ROLE_AGENT",
          authorLabel: "Claude Code · cloud-dev",
          state: "TASK_STATE_WORKING",
          text: isZh
            ? "已完成 `ai_memory.rs` 静态分析，准备提交验证补丁供审批。"
            : "Completed static audit of `ai_memory.rs`; patch verified across all 4 gates and queued in Approvals.",
          ts: Date.now() - 190_000,
        },
      ],
      touchedFiles: [touchedFiles[2]],
      memoryItems,
      contextMeter: { ...contextMeter, inputTokens: 42_100, cacheReadTokens: 39_600 },
    },
    {
      id: "sess-release-03",
      title: isZh ? "稳定版发布前检查清单" : "Stable Release Verification",
      hostId: "macbook-stable",
      channel: "stable",
      branch: "main",
      status: "ok",
      updatedAt: Date.now() - 1_800_000,
      messages: [
        {
          id: "rel-sess-1",
          role: "ROLE_AGENT",
          authorLabel: "Antigravity · macbook-stable",
          state: "TASK_STATE_COMPLETED",
          text: isZh
            ? "稳定通道签名校验、SHA256SUMS 与原子回滚演练全部通过。"
            : "Signed archive checksums and atomic rollback checks passed on stable channel.",
          ts: Date.now() - 1_800_000,
        },
      ],
      touchedFiles: [],
      memoryItems: [memoryItems[0]],
      contextMeter: { ...contextMeter, inputTokens: 18_200, cacheReadTokens: 17_400 },
    },
  ];

  const aclRules = [
    {
      callerHarnessId: "macbook-stable",
      targetHarnessId: "cloud-dev",
      allowedSkills: ["coding-session"],
    },
  ];

  return {
    harnesses,
    approvals,
    selfPrRuns,
    aclRules,
    sessions,
    messages,
    touchedFiles,
    memoryItems,
    contextMeter,
    tier2Widget,
    noemaTopology: createDemoNoemaTopology(),
  };
}

export function buildDemoHotReloadMessage(hostId, t) {
  return {
    role: "ROLE_AGENT",
    authorLabel: hostId,
    state: "TASK_STATE_COMPLETED",
    card: {
      schema_version: "1.0",
      title: t("demo.hotReloadTitle"),
      subtitle: t("demo.hotReloadSubtitle", { host: hostId }),
      blocks: [
        {
          type: "summary",
          headline: t("demo.hotReloadTitle"),
          body: t("demo.hotReloadBody"),
          severity: "success",
          badges: t("demo.hotReloadBadges").split(" · "),
        },
      ],
    },
    ts: Date.now(),
  };
}

export function buildDemoMeshReply({ action, hostId, agentLabel, trimmedPrompt, t }) {
  return {
    role: "ROLE_AGENT",
    authorLabel: `${agentLabel} · ${hostId}`,
    state: "TASK_STATE_COMPLETED",
    thinking: {
      status: "summarized",
      summary: trimmedPrompt
        ? t("demo.replySummaryPrompt", { agent: agentLabel, host: hostId })
        : t("demo.replySummaryAction", { action, host: hostId }),
      durationMs: 620,
      text: t("demo.replyThinking", { host: hostId, agent: agentLabel }),
    },
    text: trimmedPrompt
      ? t("demo.replyBody", { agent: agentLabel, host: hostId, prompt: trimmedPrompt })
      : t("demo.actionAck", { action, target: `${hostId} · ${agentLabel}` }),
    ts: Date.now(),
  };
}
