import {
  disposeTier2WidgetsIn,
  renderCardSchema,
  renderDiffPreview,
  renderTier2Widget,
} from "./genui.js";

const DEMO_HARNESSES = [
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
      daemonVersion: "0.1.1-dev",
      contextUtilization: 0.34,
      cacheHitRatio: 0.88,
    },
    agentCard: {
      name: "Animus Harness (cloud-dev)",
      description: "Self-evolving ACP + GenUI harness behind NAT (channel=dev).",
      version: "0.1.1",
      supportedInterfaces: [
        { url: `${location.origin}/a2a/cloud-dev`, protocolBinding: "JSONRPC", protocolVersion: "1.0", tenant: "cloud-dev" },
        { url: `${location.origin}/a2a/cloud-dev`, protocolBinding: "HTTP+JSON", protocolVersion: "1.0", tenant: "cloud-dev" },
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
      daemonVersion: "0.1.1",
      contextUtilization: 0.16,
      cacheHitRatio: 0.93,
    },
    agentCard: {
      name: "Animus Harness (macbook-stable)",
      description: "Daily-driver stable Animus harness behind NAT.",
      version: "0.1.1",
      supportedInterfaces: [
        { url: `${location.origin}/a2a/macbook-stable`, protocolBinding: "JSONRPC", protocolVersion: "1.0", tenant: "macbook-stable" },
        { url: `${location.origin}/a2a/macbook-stable`, protocolBinding: "HTTP+JSON", protocolVersion: "1.0", tenant: "macbook-stable" },
      ],
      capabilities: { streaming: true, pushNotifications: false, extendedAgentCard: true },
      defaultInputModes: ["text/plain"],
      defaultOutputModes: ["text/plain", "application/vnd.animus.card+json"],
      skills: [{ id: "coding-session", name: "ACP Coding Session", description: "Stable channel coding", tags: ["stable"] }],
      signatures: [{ protected: "eyJhbGciOiJFZERTQSIsInR5cCI6IkpPU0UifQ", signature: "demo-verified" }],
    },
  },
];

const DEMO_APPROVALS = [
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

const DEMO_CARD = {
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

const DEMO_TIER2_WIDGET = {
  kind: "html_widget",
  title: "Latency Sparkline (Sandboxed Tier 2 SVG)",
  summary: "Interactive zero-egress sparkline rendered inside null-origin iframe",
  max_height_px: 170,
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

const state = {
  demoMode: false,
  channelFilter: "all",
  mobileView: "fleet",
  inspectorTab: "approvals",
  harnesses: [],
  selectedHarnessId: null,
  approvals: [],
  aclRules: [],
  messages: [],
  sessionWs: null,
};

let chatMessageSeq = 0;
const renderedChatNodes = new Map();

const $ = (id) => document.getElementById(id);

function setConnStatus(label, online) {
  const pill = $("conn-pill");
  pill.textContent = "";
  const dot = document.createElement("span");
  dot.className = `dot ${online ? "online" : "offline"}`;
  const txt = document.createElement("span");
  txt.textContent = label;
  pill.append(dot, txt);
}

function resolveMessageKey(entry) {
  if (entry.id) return String(entry.id);
  if (entry.messageId) return `msg:${entry.messageId}`;
  if (entry.artifactId) return `art:${entry.artifactId}`;
  return `chat-${++chatMessageSeq}`;
}

function appendMessage(entry) {
  const key = resolveMessageKey(entry);
  const normalized = { ...entry, id: key };
  const existingIdx = state.messages.findIndex((m) => m.id === key);
  if (existingIdx >= 0) {
    state.messages[existingIdx] = normalized;
  } else {
    state.messages.push(normalized);
  }
  renderChatStream();
}

function clearChatStream() {
  const box = $("chat-stream");
  disposeTier2WidgetsIn(box);
  renderedChatNodes.clear();
  state.messages = [];
  box.textContent = "";
  renderChatStream();
}

function appendSseLog(text) {
  const box = $("a2a-sse-log");
  const item = document.createElement("div");
  item.className = "sse-entry";
  item.textContent = text;
  box.appendChild(item);
  box.scrollTop = box.scrollHeight;
}

function applyMobileView(view) {
  state.mobileView = view;
  document.querySelectorAll(".mobile-nav-btn").forEach((b) => {
    b.classList.toggle("active", b.dataset.mobileView === view);
  });
  $("pane-fleet").classList.toggle("mobile-active", view === "fleet");
  $("pane-chat").classList.toggle("mobile-active", view === "chat");
  $("pane-inspector").classList.toggle("mobile-active", view === "approvals" || view === "a2a");
  if (view === "approvals" || view === "a2a") {
    applyInspectorTab(view);
  }
}

function applyInspectorTab(tab) {
  state.inspectorTab = tab;
  $("ins-tab-approvals").classList.toggle("active", tab === "approvals");
  $("ins-tab-a2a").classList.toggle("active", tab === "a2a");
  $("inspector-approvals").classList.toggle("hidden", tab !== "approvals");
  $("inspector-a2a").classList.toggle("hidden", tab !== "a2a");
}

function renderFleet() {
  const container = $("fleet-list");
  container.textContent = "";
  const filtered = state.harnesses.filter(
    (h) => state.channelFilter === "all" || h.channel === state.channelFilter,
  );
  if (filtered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "card muted";
    empty.textContent = state.demoMode
      ? "No harnesses match this channel filter."
      : "No enrolled harnesses yet. Click '+ Pair' to generate a 5-min enrollment token, or click 'Demo Preview'.";
    container.appendChild(empty);
    return;
  }

  for (const h of filtered) {
    const card = document.createElement("article");
    card.className = `harness-card ${state.selectedHarnessId === h.harnessId ? "selected" : ""}`;
    card.addEventListener("click", (ev) => {
      if (ev.target.closest("button")) return;
      selectHarness(h.harnessId);
      if (window.innerWidth <= 1080) applyMobileView("chat");
    });

    const top = document.createElement("div");
    top.className = "harness-top";
    const nameEl = document.createElement("div");
    nameEl.className = "harness-name";
    const dot = document.createElement("span");
    dot.className = `dot ${h.status === "online" ? "online" : "offline"}`;
    const label = document.createElement("span");
    label.textContent = h.displayName || h.harnessId;
    nameEl.append(dot, label);

    const chBadge = document.createElement("span");
    chBadge.className = `pill ${h.channel === "dev" ? "pill-dev" : "pill-stable"}`;
    chBadge.textContent = h.channel.toUpperCase();
    top.append(nameEl, chBadge);
    card.appendChild(top);

    const meta = document.createElement("div");
    meta.className = "harness-meta";
    const idCode = document.createElement("code");
    idCode.className = "mono";
    idCode.textContent = h.harnessId;
    const hb = document.createElement("span");
    hb.textContent = h.lastSeenAt
      ? `seen ${Math.max(1, Math.round((Date.now() - h.lastSeenAt) / 1000))}s ago`
      : "never connected";
    const rev = document.createElement("span");
    const rr = h.health?.revertRate;
    rev.textContent = rr !== undefined ? `revert ${(rr * 100).toFixed(1)}%` : "revert n/a";
    meta.append(idCode, hb, rev);
    card.appendChild(meta);

    // Context Meter bar
    const ctxPct = Math.round((h.health?.contextUtilization ?? 0) * 100);
    const cachePct = Math.round((h.health?.cacheHitRatio ?? 0) * 100);
    const meter = document.createElement("div");
    meter.className = "meter-row";
    const ml = document.createElement("div");
    ml.className = "meter-label";
    const l1 = document.createElement("span");
    l1.textContent = `Context ${ctxPct}% · Cache ${cachePct}%`;
    const l2 = document.createElement("span");
    l2.textContent = h.health?.acpPoolReady ? "ACP Ready" : "ACP Idle";
    ml.append(l1, l2);
    const track = document.createElement("div");
    track.className = "meter-track";
    const fill = document.createElement("div");
    fill.className = "meter-fill";
    fill.style.width = `${Math.min(100, Math.max(4, ctxPct))}%`;
    track.appendChild(fill);
    meter.append(ml, track);
    card.appendChild(meter);

    // One-tap Ops Control bar
    const ops = document.createElement("div");
    ops.className = "ops-grid";
    for (const [op, txt, cls] of [
      ["ops.status", "Status", ""],
      ["ops.deploy", "Deploy", "btn-primary"],
      ["ops.restart", "Restart", ""],
      ["ops.rollback", "Rollback", "btn-danger"],
    ]) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `btn btn-sm ${cls}`;
      btn.textContent = txt;
      btn.addEventListener("click", () => triggerOpsControl(h, op));
      ops.appendChild(btn);
    }
    card.appendChild(ops);
    container.appendChild(card);
  }

  populateA2aSelectors();
}

function populateA2aSelectors() {
  const src = $("a2a-source");
  const tgt = $("a2a-target");
  const prevSrc = src.value;
  const prevTgt = tgt.value;
  src.textContent = "";
  tgt.textContent = "";
  for (const h of state.harnesses) {
    const o1 = document.createElement("option");
    o1.value = h.harnessId;
    o1.textContent = `${h.harnessId} (${h.channel})`;
    src.appendChild(o1);

    const o2 = document.createElement("option");
    o2.value = h.harnessId;
    o2.textContent = `${h.harnessId} (${h.channel})`;
    tgt.appendChild(o2);
  }
  if (prevSrc) src.value = prevSrc;
  if (prevTgt) tgt.value = prevTgt;
  else if (state.harnesses.length > 1) tgt.value = state.harnesses[1].harnessId;
}

function buildChatBubble(msg) {
  const bubble = document.createElement("div");
  bubble.className = `msg-bubble ${msg.role === "ROLE_USER" ? "user" : "agent"}`;
  bubble.dataset.messageId = msg.id;

  const meta = document.createElement("div");
  meta.className = "msg-meta";
  const who = document.createElement("strong");
  who.textContent = msg.role === "ROLE_USER" ? "Operator" : msg.harnessId || "Animus Harness";
  const ts = document.createElement("span");
  ts.className = "msg-ts";
  ts.textContent = msg.state || new Date(msg.ts || Date.now()).toLocaleTimeString();
  meta.append(who, ts);
  bubble.appendChild(meta);

  if (msg.text) {
    const p = document.createElement("div");
    p.className = "msg-text";
    p.textContent = msg.text;
    bubble.appendChild(p);
  }
  if (msg.card) {
    bubble.appendChild(renderCardSchema(msg.card, handleGenUiAction));
  }
  if (msg.tier2) {
    bubble.appendChild(renderTier2Widget(msg.tier2, handleGenUiAction));
  }
  return bubble;
}

function updateChatBubbleInPlace(bubble, msg) {
  const ts = bubble.querySelector(".msg-ts");
  if (ts) {
    ts.textContent = msg.state || new Date(msg.ts || Date.now()).toLocaleTimeString();
  }
  if (msg.text !== undefined) {
    let textEl = bubble.querySelector(".msg-text");
    if (!textEl && msg.text) {
      textEl = document.createElement("div");
      textEl.className = "msg-text";
      bubble.appendChild(textEl);
    }
    if (textEl) textEl.textContent = msg.text;
  }
}

function renderChatStream() {
  const box = $("chat-stream");
  if (state.messages.length === 0) {
    disposeTier2WidgetsIn(box);
    renderedChatNodes.clear();
    box.textContent = "";
    const empty = document.createElement("div");
    empty.className = "card muted chat-empty-state";
    empty.textContent =
      "Select an online harness and send an A2A v1.0 message. Tier 1 CardSchema cards and Tier 2 null-origin sandboxed widgets render live here.";
    box.appendChild(empty);
    return;
  }

  const emptyEl = box.querySelector(".chat-empty-state");
  if (emptyEl) emptyEl.remove();

  const activeIds = new Set();
  for (const msg of state.messages) {
    if (!msg.id) msg.id = resolveMessageKey(msg);
    activeIds.add(msg.id);
    const existing = renderedChatNodes.get(msg.id);
    if (existing && existing.isConnected) {
      updateChatBubbleInPlace(existing, msg);
    } else {
      const bubble = buildChatBubble(msg);
      renderedChatNodes.set(msg.id, bubble);
      box.appendChild(bubble);
    }
  }

  // Prune only removed messages; existing sibling bubbles & Tier 2 iframes are NEVER rebuilt.
  for (const [id, node] of renderedChatNodes.entries()) {
    if (!activeIds.has(id)) {
      disposeTier2WidgetsIn(node);
      node.remove();
      renderedChatNodes.delete(id);
    }
  }
  box.scrollTop = box.scrollHeight;
}

function renderApprovals() {
  const list = $("inspector-approvals");
  list.textContent = "";
  const pending = state.approvals.filter((a) => a.status === "pending");
  $("approval-count").textContent = String(pending.length);

  if (state.approvals.length === 0) {
    const empty = document.createElement("div");
    empty.className = "card muted";
    empty.textContent =
      "No Guarded approval challenges. When a harness enters TASK_STATE_INPUT_REQUIRED (guarded-approval/v1), diffs appear here for one-tap approval.";
    list.appendChild(empty);
    return;
  }

  for (const item of state.approvals) {
    const card = document.createElement("article");
    card.className = "card";

    const head = document.createElement("div");
    head.className = "harness-top";
    const title = document.createElement("strong");
    title.textContent = item.action;
    const ch = document.createElement("span");
    ch.className = `pill ${item.channel === "dev" ? "pill-dev" : "pill-stable"}`;
    ch.textContent = `${item.channel.toUpperCase()} · ${item.status}`;
    head.append(title, ch);
    card.appendChild(head);

    const summary = document.createElement("div");
    summary.className = "muted";
    summary.textContent = item.challenge?.summary || item.action;
    card.appendChild(summary);

    const sha = document.createElement("div");
    sha.className = "mono muted";
    sha.textContent = `diffSha256: ${String(item.diffSha256 || "").slice(0, 24)}…`;
    card.appendChild(sha);

    if (item.challenge?.diffPreview) {
      card.appendChild(renderDiffPreview(item.challenge.diffPreview));
    }

    if (item.status === "pending") {
      const reasonInput = document.createElement("input");
      reasonInput.className = "input";
      reasonInput.placeholder = "Optional note / rejection reason...";
      card.appendChild(reasonInput);

      const bar = document.createElement("div");
      bar.className = "action-bar";
      const approveBtn = document.createElement("button");
      approveBtn.type = "button";
      approveBtn.className = "btn btn-primary btn-sm";
      approveBtn.textContent = "Approve & Sign Attestation";
      approveBtn.addEventListener("click", () =>
        decideApproval(item.approvalId, "approve", reasonInput.value),
      );

      const rejectBtn = document.createElement("button");
      rejectBtn.type = "button";
      rejectBtn.className = "btn btn-danger btn-sm";
      rejectBtn.textContent = "Reject";
      rejectBtn.addEventListener("click", () =>
        decideApproval(item.approvalId, "reject", reasonInput.value),
      );
      bar.append(approveBtn, rejectBtn);
      card.appendChild(bar);
    }

    list.appendChild(card);
  }
}

function renderAgentCardInspector() {
  const box = $("agent-card-view");
  box.textContent = "";
  const h = state.harnesses.find((x) => x.harnessId === state.selectedHarnessId);
  if (!h || !h.agentCard) {
    box.textContent = "No signed AgentCard cached for the selected harness yet.";
    return;
  }
  const badges = document.createElement("div");
  badges.className = "badge-row";
  const sigCount = h.agentCard.signatures?.length ?? 0;
  const sigPill = document.createElement("span");
  sigPill.className = `pill ${sigCount > 0 ? "pill-ok" : "pill-warn"}`;
  sigPill.textContent = sigCount > 0 ? `JWS Signed (${sigCount})` : "Unsigned";
  const protoPill = document.createElement("span");
  protoPill.className = "pill pill-info";
  protoPill.textContent = `A2A ${h.agentCard.supportedInterfaces?.[0]?.protocolVersion || "1.0"}`;
  badges.append(sigPill, protoPill);
  box.appendChild(badges);

  const pre = document.createElement("pre");
  pre.className = "code-pre";
  pre.style.maxHeight = "220px";
  pre.style.marginTop = "8px";
  pre.textContent = JSON.stringify(h.agentCard, null, 2);
  box.appendChild(pre);
}

function renderAclList() {
  const box = $("acl-list");
  box.textContent = "";
  if (state.aclRules.length === 0) {
    const m = document.createElement("div");
    m.className = "muted";
    m.textContent = "No cross-harness peer ACL rules configured (default deny).";
    box.appendChild(m);
    return;
  }
  for (const r of state.aclRules) {
    const row = document.createElement("div");
    row.className = "sse-entry";
    row.textContent = `${r.callerHarnessId} → ${r.targetHarnessId} · skills: [${(r.allowedSkills || []).join(", ")}]`;
    box.appendChild(row);
  }
}

async function handleGenUiAction(evt) {
  if (evt.actionId === "demo.tier2") {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: state.selectedHarnessId || "cloud-dev",
      tier2: DEMO_TIER2_WIDGET,
      ts: Date.now(),
    });
    return;
  }
  if (evt.actionId.startsWith("approve:") || evt.actionId.startsWith("reject:")) {
    const [decision, id] = evt.actionId.split(":");
    await decideApproval(id, decision === "approve" ? "approve" : "reject", "");
    return;
  }
  if (evt.actionId === "ops.status") {
    const h = state.harnesses.find((x) => x.harnessId === state.selectedHarnessId);
    if (h) await triggerOpsControl(h, "ops.status");
    return;
  }
  appendMessage({
    role: "ROLE_AGENT",
    harnessId: state.selectedHarnessId || "hub",
    text: `Host received ${evt.fromTier2 ? "Tier 2 sandboxed postMessage" : "Tier 1"} action '${evt.actionId}' with payload ${JSON.stringify(evt.payload)}.`,
    ts: Date.now(),
  });
}

async function selectHarness(harnessId) {
  state.selectedHarnessId = harnessId;
  const h = state.harnesses.find((x) => x.harnessId === harnessId);
  $("active-harness-title").textContent = h ? `${h.displayName} (${h.harnessId})` : harnessId;
  const badge = $("active-channel-badge");
  if (h) {
    badge.classList.remove("hidden", "pill-dev", "pill-stable");
    badge.classList.add(h.channel === "dev" ? "pill-dev" : "pill-stable");
    badge.textContent = h.channel.toUpperCase();
  }
  renderFleet();
  renderAgentCardInspector();
  if (!state.demoMode && harnessId) {
    await fetchApprovals(harnessId);
  }
}

async function fetchApprovals(harnessId) {
  try {
    const res = await fetch(`/api/v1/harnesses/${encodeURIComponent(harnessId)}/approvals`);
    if (res.ok) {
      const data = await res.json();
      state.approvals = data.approvals || [];
      renderApprovals();
    }
  } catch {
    // Ignore transient network errors
  }
}

async function decideApproval(approvalId, decision, reason) {
  if (state.demoMode) {
    const target = state.approvals.find((a) => a.approvalId === approvalId);
    if (target) target.status = decision === "approve" ? "approved" : "rejected";
    renderApprovals();
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: state.selectedHarnessId || "cloud-dev",
      state: decision === "approve" ? "TASK_STATE_COMPLETED" : "TASK_STATE_REJECTED",
      text: `[Demo] Signed Hub Ed25519 Attestation for ${approvalId} (${decision.toUpperCase()}) and resumed task via A2A SendStreamingMessage.`,
      ts: Date.now(),
    });
    return;
  }
  if (!state.selectedHarnessId) return;
  const res = await fetch(
    `/api/v1/harnesses/${encodeURIComponent(state.selectedHarnessId)}/approvals/${encodeURIComponent(approvalId)}/decide`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ decision, reason: reason || undefined }),
    },
  );
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    alert(data.error?.message || data.error || `Approval failed (${res.status})`);
    return;
  }
  await fetchApprovals(state.selectedHarnessId);
}

async function triggerOpsControl(harness, op) {
  let releaseTag;
  if (op === "ops.deploy" && harness.channel === "stable") {
    releaseTag = window.prompt(
      "Stable channel requires a signed GitHub Release SemVer tag (e.g. v0.2.0):",
      "v0.1.1",
    );
    if (!releaseTag) return;
  } else if (op !== "ops.status") {
    if (!window.confirm(`Send ${op} to ${harness.harnessId} (${harness.channel})?`)) return;
  }

  if (state.demoMode) {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: harness.harnessId,
      state: "TASK_STATE_WORKING",
      text: `[Demo] Dispatched ${op}${releaseTag ? ` (${releaseTag})` : ""} to ${harness.harnessId} over A2A ops-control/v1.`,
      ts: Date.now(),
    });
    return;
  }

  const res = await fetch(`/api/v1/harnesses/${encodeURIComponent(harness.harnessId)}/ops`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ op, releaseTag }),
  });
  if (!res.ok) {
    const err = await res.json().catch(() => ({}));
    alert(err.error?.message || err.error || `Ops request failed (${res.status})`);
    return;
  }
  await consumeSseResponse(res, harness.harnessId);
}

async function consumeSseResponse(response, harnessId, logToA2aPanel = false) {
  const reader = response.body?.getReader();
  if (!reader) return;
  const decoder = new TextDecoder();
  let buf = "";

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });
    let idx;
    while ((idx = buf.indexOf("\n\n")) !== -1) {
      const rawBlock = buf.slice(0, idx);
      buf = buf.slice(idx + 2);
      const dataLines = rawBlock
        .split("\n")
        .filter((l) => l.startsWith("data:"))
        .map((l) => l.slice(5).trim());
      if (dataLines.length === 0) continue;
      const jsonStr = dataLines.join("\n");
      if (logToA2aPanel) {
        appendSseLog(jsonStr);
      }
      try {
        const frame = JSON.parse(jsonStr);
        handleStreamResponsePayload(harnessId, frame.result || frame);
      } catch {
        // Ignore malformed SSE comments
      }
    }
  }
}

function handleStreamResponsePayload(harnessId, payload) {
  if (!payload || typeof payload !== "object") return;
  if (payload.statusUpdate) {
    const st = payload.statusUpdate.status;
    const msgId = st?.message?.messageId;
    const txt = (st?.message?.parts || [])
      .filter((p) => typeof p.text === "string")
      .map((p) => p.text)
      .join("\n");
    appendMessage({
      messageId: msgId,
      role: "ROLE_AGENT",
      harnessId,
      state: st?.state,
      text: txt || `Task state → ${st?.state}`,
      ts: Date.now(),
    });
    if (st?.state === "TASK_STATE_INPUT_REQUIRED" && state.selectedHarnessId) {
      void fetchApprovals(state.selectedHarnessId);
    }
    return;
  }
  if (payload.artifactUpdate) {
    const artifact = payload.artifactUpdate.artifact;
    const artifactId = artifact?.artifactId;
    const parts = artifact?.parts || [];
    parts.forEach((part, idx) => {
      const partKey = artifactId ? `${artifactId}:${idx}` : undefined;
      if (part.mediaType === "application/vnd.animus.card+json" && part.data) {
        appendMessage({
          artifactId: partKey,
          role: "ROLE_AGENT",
          harnessId,
          card: part.data,
          ts: Date.now(),
        });
      } else if (part.mediaType === "application/vnd.animus.ui-template+json" && part.data) {
        appendMessage({
          artifactId: partKey,
          role: "ROLE_AGENT",
          harnessId,
          tier2: { kind: "ui_template", ...part.data },
          ts: Date.now(),
        });
      } else if (part.mediaType === "application/vnd.animus.html-widget-ref+json" && part.data?.html) {
        appendMessage({
          artifactId: partKey,
          role: "ROLE_AGENT",
          harnessId,
          tier2: { kind: "html_widget", ...part.data },
          ts: Date.now(),
        });
      }
    });
    return;
  }
  if (payload.message) {
    const txt = (payload.message.parts || [])
      .filter((p) => typeof p.text === "string")
      .map((p) => p.text)
      .join("\n");
    if (txt) {
      appendMessage({
        messageId: payload.message.messageId,
        role: "ROLE_AGENT",
        harnessId,
        text: txt,
        ts: Date.now(),
      });
    }
  }
}

async function connectHarnessWebSocket() {
  if (state.demoMode || !state.selectedHarnessId) return;
  if (state.sessionWs) {
    state.sessionWs.close();
    state.sessionWs = null;
  }
  const targetScope = `harness:${state.selectedHarnessId}`;
  const res = await fetch("/api/v1/ws-ticket", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ targetScope }),
  });
  if (!res.ok) {
    setConnStatus("Auth Required", false);
    return;
  }
  const { ticket } = await res.json();
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const wsUrl = `${proto}//${location.host}/api/v1/harnesses/${encodeURIComponent(state.selectedHarnessId)}/ws`;
  // Pass short-lived 30s single-use ticket ONLY via Sec-WebSocket-Protocol (NEVER URL query string!)
  const ws = new WebSocket(wsUrl, ["animus-v1", `animus-ticket.${ticket}`]);
  ws.addEventListener("open", () => setConnStatus(`WS · ${state.selectedHarnessId}`, true));
  ws.addEventListener("close", () => setConnStatus("WS Closed", false));
  ws.addEventListener("message", (ev) => {
    try {
      const frame = JSON.parse(ev.data);
      if (frame.type === "session.snapshot") {
        state.approvals = frame.pendingApprovals || [];
        renderApprovals();
      } else if (frame.type === "a2a.stream_event") {
        handleStreamResponsePayload(state.selectedHarnessId, frame.payload);
      } else if (frame.type === "approval.requested") {
        void fetchApprovals(state.selectedHarnessId);
      }
    } catch {
      // Ignore pong or non-JSON frames
    }
  });
  state.sessionWs = ws;
}

async function loadLiveFleet() {
  try {
    const [hRes, aclRes] = await Promise.all([fetch("/api/v1/harnesses"), fetch("/api/v1/acl")]);
    if (!hRes.ok) {
      setConnStatus("Demo Ready (Sign In)", false);
      enableDemoMode(true);
      return;
    }
    const hData = await hRes.json();
    const aclData = aclRes.ok ? await aclRes.json() : { rules: [] };
    state.demoMode = false;
    state.harnesses = hData.harnesses || [];
    state.aclRules = aclData.rules || [];
    setConnStatus("Live Hub", true);
    renderFleet();
    renderAclList();
    if (state.harnesses.length > 0 && !state.selectedHarnessId) {
      await selectHarness(state.harnesses[0].harnessId);
    }
  } catch {
    enableDemoMode(true);
  }
}

function enableDemoMode(on) {
  state.demoMode = on;
  $("demo-toggle-btn").textContent = on ? "Exit Demo" : "Demo Preview";
  if (on) {
    state.harnesses = structuredClone(DEMO_HARNESSES);
    state.approvals = structuredClone(DEMO_APPROVALS);
    state.aclRules = [
      {
        callerHarnessId: "macbook-stable",
        targetHarnessId: "cloud-dev",
        allowedSkills: ["coding-session"],
      },
    ];
    state.messages = [
      {
        id: "demo-card-1",
        role: "ROLE_AGENT",
        harnessId: "cloud-dev",
        state: "TASK_STATE_WORKING",
        card: DEMO_CARD,
        ts: Date.now() - 5000,
      },
      {
        id: "demo-tier2-1",
        role: "ROLE_AGENT",
        harnessId: "cloud-dev",
        tier2: DEMO_TIER2_WIDGET,
        ts: Date.now() - 2000,
      },
    ];
    setConnStatus("Demo Preview", true);
    selectHarness("cloud-dev");
    renderApprovals();
    renderAclList();
    renderChatStream();
  } else {
    clearChatStream();
    void loadLiveFleet();
  }
}

// Wire events
document.querySelectorAll("[data-channel-filter]").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.channelFilter = btn.dataset.channelFilter;
    document.querySelectorAll("[data-channel-filter]").forEach((b) =>
      b.classList.toggle("active", b === btn),
    );
    renderFleet();
  });
});

document.querySelectorAll("[data-mobile-view]").forEach((btn) => {
  btn.addEventListener("click", () => applyMobileView(btn.dataset.mobileView));
});

document.querySelectorAll("[data-inspector-tab]").forEach((btn) => {
  btn.addEventListener("click", () => applyInspectorTab(btn.dataset.inspectorTab));
});

const savedTheme = (() => {
  try {
    return localStorage.getItem("animus-theme");
  } catch {
    return null;
  }
})();
if (savedTheme === "dark" || savedTheme === "light") {
  document.documentElement.setAttribute("data-theme", savedTheme);
}

$("theme-toggle-btn").addEventListener("click", () => {
  const root = document.documentElement;
  const current =
    root.getAttribute("data-theme") ||
    (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
  const next = current === "dark" ? "light" : "dark";
  root.setAttribute("data-theme", next);
  try {
    localStorage.setItem("animus-theme", next);
  } catch {
    // Ignore storage quota / private mode restrictions
  }
});

$("demo-toggle-btn").addEventListener("click", () => enableDemoMode(!state.demoMode));
$("refresh-btn").addEventListener("click", () => {
  if (!state.demoMode) void loadLiveFleet();
});
$("connect-ws-btn").addEventListener("click", () => void connectHarnessWebSocket());

$("chat-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const input = $("chat-input");
  const text = input.value.trim();
  if (!text) return;
  input.value = "";
  const harnessId = state.selectedHarnessId || "cloud-dev";
  appendMessage({ role: "ROLE_USER", harnessId, text, ts: Date.now() });

  if (state.demoMode) {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId,
      state: "TASK_STATE_COMPLETED",
      text: `[Demo A2A v1.0] Executed '${text}' on ${harnessId} via outbound Hibernation relay.`,
      ts: Date.now(),
    });
    return;
  }

  const res = await fetch(`/a2a/${encodeURIComponent(harnessId)}/message:stream`, {
    method: "POST",
    headers: {
      "content-type": "application/a2a+json",
      "A2A-Version": "1.0",
      "A2A-Extensions":
        "https://animus.wiki/extensions/genui/v1,https://animus.wiki/extensions/guarded-approval/v1",
    },
    body: JSON.stringify({
      tenant: harnessId,
      message: {
        messageId: crypto.randomUUID(),
        role: "ROLE_USER",
        parts: [{ text, mediaType: "text/plain" }],
      },
    }),
  });
  if (!res.ok) {
    const err = await res.json().catch(() => ({}));
    appendMessage({
      role: "ROLE_AGENT",
      harnessId,
      state: "TASK_STATE_FAILED",
      text: err.error?.message || `HTTP ${res.status}`,
      ts: Date.now(),
    });
    return;
  }
  await consumeSseResponse(res, harnessId);
});

$("a2a-dispatch-btn").addEventListener("click", async () => {
  const sourceHarnessId = $("a2a-source").value;
  const targetHarnessId = $("a2a-target").value;
  const prompt = $("a2a-prompt").value.trim();
  if (!targetHarnessId || !prompt) return;
  $("a2a-sse-log").textContent = "";

  if (state.demoMode) {
    appendSseLog(
      JSON.stringify({
        task: { id: "fed-task-1", status: { state: "TASK_STATE_WORKING" } },
      }),
    );
    appendSseLog(
      JSON.stringify({
        statusUpdate: {
          taskId: "fed-task-1",
          contextId: "fed-ctx-1",
          status: {
            state: "TASK_STATE_COMPLETED",
            message: {
              messageId: "m-1",
              role: "ROLE_AGENT",
              parts: [{ text: `${sourceHarnessId} → ${targetHarnessId}: ${prompt}` }],
            },
          },
        },
      }),
    );
    return;
  }

  const res = await fetch("/api/v1/a2a/federate", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ sourceHarnessId, targetHarnessId, prompt }),
  });
  if (!res.ok) {
    const err = await res.json().catch(() => ({}));
    appendSseLog(`ERROR ${res.status}: ${err.error?.message || err.error || "failed"}`);
    return;
  }
  await consumeSseResponse(res, targetHarnessId, true);
});

// Pairing modal
$("pair-open-btn").addEventListener("click", () => {
  $("pair-modal").classList.remove("hidden");
  $("pair-result").classList.add("hidden");
});
$("pair-close-btn").addEventListener("click", () => $("pair-modal").classList.add("hidden"));
$("pair-generate-btn").addEventListener("click", async () => {
  const channel = $("pair-channel").value;
  const suggestedId = $("pair-suggested-id").value.trim() || undefined;
  if (state.demoMode) {
    $("pair-command").textContent =
      `animus relay enroll --hub ${location.origin} --channel ${channel}${suggestedId ? ` --id ${suggestedId}` : ""} --token <one-time-demo-token>`;
    $("pair-result").classList.remove("hidden");
    return;
  }
  const res = await fetch("/api/v1/harnesses/enrollments", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ channel, suggestedId }),
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    alert(data.error || `Failed to create enrollment token (${res.status})`);
    return;
  }
  $("pair-command").textContent =
    `animus relay enroll --hub ${location.origin} --channel ${data.channel}${data.suggestedId ? ` --id ${data.suggestedId}` : ""} --token ${data.token}`;
  $("pair-result").classList.remove("hidden");
});

void loadLiveFleet();
