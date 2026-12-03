/**
 * Animus Web Console SPA entry point (native zero-bundler ES Modules).
 * Coordinates state store, API/SSE/WS client, incremental views, and actions.
 */

import {
  consumeSseResponse,
  fetchFleetAndAcl,
  fetchHarnessApprovals,
  fetchHostAgents,
  openHarnessWebSocket,
  postA2aFederate,
  postApprovalDecision,
  postCreateEnrollment,
  postMeshDispatch,
  postMeshHotReload,
  postMeshSessionAction,
  postOpsControl,
} from "./api.js";
import { $, state } from "./store.js";
import { initThemeToggle } from "./theme.js";
import {
  appendChatMessage,
  appendSseLog,
  clearChatStream,
  decodeStreamResponsePayload,
  renderChatStream,
} from "./views/chat.js";
import { renderFleet, setConnStatus } from "./views/fleet.js";
import {
  applyInspectorTab,
  applyMobileView,
  renderAclList,
  renderAgentCardInspector,
  renderApprovals,
} from "./views/inspector.js";
import {
  formatProviderLabel,
  getSelectedAgentDescriptor,
  renderMeshTargetBar,
} from "./views/mesh.js";

let cachedDemoTier2 = null;

function appendMessage(entry) {
  appendChatMessage(entry, handleGenUiAction);
}

function getSelfPrHandlers() {
  return {
    onApprove: (run) => void handleSelfPrDecision(run, "approve"),
    onReject: (run) => void handleSelfPrDecision(run, "reject"),
    onHotReload: (run) => void handleHotReload(run),
  };
}

function refreshApprovalsView() {
  renderApprovals(decideApproval, getSelfPrHandlers());
}

function refreshMeshBar() {
  renderMeshTargetBar({
    onSelectHost: (hostId) => void selectHarness(hostId),
    onSelectAgent: (agent) => {
      state.selectedAgentId = agent.agentId;
      state.selectedProvider = agent.provider;
      refreshFleetView();
    },
  });
}

function refreshFleetView() {
  renderFleet({
    onSelectHarness: (hostId) => void selectHarness(hostId),
    onSelectAgent: (hostId, agent) => {
      state.selectedAgentId = agent.agentId;
      state.selectedProvider = agent.provider;
      void selectHarness(hostId, agent);
    },
    onTriggerOps: triggerOpsControl,
    onMobileOpenChat: () => applyMobileView("chat"),
  });
  refreshMeshBar();
}

function handleStreamPayload(harnessId, payload) {
  decodeStreamResponsePayload(harnessId, payload, {
    onAppend: appendMessage,
    onApprovalNeeded: () => {
      if (state.selectedHarnessId) void refreshApprovals(state.selectedHarnessId);
    },
  });
}

async function handleGenUiAction(evt) {
  if (evt.actionId === "demo.tier2") {
    if (!cachedDemoTier2) {
      const mod = await import("./demo-fixtures.js");
      cachedDemoTier2 = mod.createDemoFixtures(location.origin).tier2Widget;
    }
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: state.selectedHarnessId || "cloud-dev",
      tier2: cachedDemoTier2,
      ts: Date.now(),
    });
    return;
  }
  if (evt.actionId.startsWith("selfpr.inspect:")) {
    document.querySelector(".workbench")?.classList.remove("tablet-show-fleet");
    if (window.innerWidth <= 768) {
      applyMobileView("approvals");
    } else {
      applyInspectorTab("approvals");
    }
    $("inspector-self-pr-list")?.scrollIntoView?.({ behavior: "smooth", block: "start" });
    return;
  }
  if (evt.actionId.startsWith("selfpr.approve:") || evt.actionId.startsWith("selfpr.reject:")) {
    const decision = evt.actionId.startsWith("selfpr.approve:") ? "approve" : "reject";
    const run = evt.payload?.run;
    if (run) await handleSelfPrDecision(run, decision);
    return;
  }
  if (evt.actionId.startsWith("selfpr.hot_reload:")) {
    await handleHotReload(evt.payload?.run || null);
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

async function refreshApprovals(harnessId) {
  try {
    const approvals = await fetchHarnessApprovals(harnessId);
    if (approvals) {
      state.approvals = approvals;
      refreshApprovalsView();
    }
  } catch {
    // Ignore transient network errors
  }
}

async function refreshHostAgents(harnessId) {
  if (!harnessId || state.demoMode) return;
  try {
    const agents = await fetchHostAgents(harnessId);
    if (agents) {
      state.hostAgents[harnessId] = agents;
      refreshFleetView();
    }
  } catch {
    // Ignore transient network errors
  }
}

async function selectHarness(harnessId, explicitAgent = null) {
  state.selectedHarnessId = harnessId;
  if (explicitAgent) {
    state.selectedAgentId = explicitAgent.agentId;
    state.selectedProvider = explicitAgent.provider;
  } else {
    const selected = getSelectedAgentDescriptor();
    state.selectedAgentId = selected?.agentId || null;
    state.selectedProvider = selected?.provider || "antigravity";
  }
  const h = state.harnesses.find((x) => x.harnessId === harnessId);
  $("active-harness-title").textContent = h ? `${h.displayName} (${h.harnessId})` : harnessId;
  const badge = $("active-channel-badge");
  if (h) {
    badge.classList.remove("hidden", "pill-dev", "pill-stable");
    badge.classList.add(h.channel === "dev" ? "pill-dev" : "pill-stable");
    badge.textContent = h.channel.toUpperCase();
  }
  refreshFleetView();
  renderAgentCardInspector();
  if (!state.demoMode && harnessId) {
    await Promise.all([refreshApprovals(harnessId), refreshHostAgents(harnessId)]);
  }
}

async function handleSelfPrDecision(run, decision) {
  const challengeId = run?.approvalChallengeId || run?.runId;
  if (!challengeId) return;
  if (state.demoMode) {
    run.stage = decision === "approve" ? "pr_opened" : "rejected";
    const matching = state.approvals.find((a) => a.approvalId === challengeId);
    if (matching) matching.status = decision === "approve" ? "approved" : "rejected";
    refreshApprovalsView();
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: state.selectedHarnessId || "cloud-dev",
      state: decision === "approve" ? "TASK_STATE_COMPLETED" : "TASK_STATE_REJECTED",
      text: `[Demo Self-PR] Guarded ${decision.toUpperCase()} recorded for ${run.runId} (diffSha256 ${String(run.diffSha256 || "").slice(0, 12)}…). Ready for zero-downtime Hot Reload.`,
      ts: Date.now(),
    });
    return;
  }
  await decideApproval(challengeId, decision, `Self-PR ${run.runId}`);
}

async function handleHotReload(run) {
  const hostId = state.selectedHarnessId || "cloud-dev";
  const reason = run
    ? `Apply approved Self-PR ${run.runId} without dropping active sessions`
    : "Operator zero-downtime hot reload";

  if (state.demoMode) {
    if (run) run.stage = "hot_reloaded";
    refreshApprovalsView();
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: hostId,
      state: "TASK_STATE_COMPLETED",
      card: {
        schema_version: "1.0",
        title: "Zero-Downtime Hot Reload Complete",
        subtitle: `${hostId} · generation 8`,
        blocks: [
          {
            type: "summary",
            headline: "Config, Harness² Genes & AI Memory Reloaded",
            body: `${reason}. All active ACP sessions remained connected with 0 dropped turns.`,
            severity: "success",
            badges: ["config", "harness", "memory", "0-downtime"],
          },
        ],
      },
      ts: Date.now(),
    });
    return;
  }

  const { ok, status, data } = await postMeshHotReload(hostId, {
    reason,
    reloadConfig: true,
    reloadHarness: true,
    reloadMemory: true,
  });
  if (!ok) {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: hostId,
      state: "TASK_STATE_FAILED",
      text: data.detail || data.error?.message || `Hot reload failed (${status})`,
      ts: Date.now(),
    });
    return;
  }
  if (run) run.stage = "hot_reloaded";
  refreshApprovalsView();
  appendMessage({
    role: "ROLE_AGENT",
    harnessId: hostId,
    state: "TASK_STATE_COMPLETED",
    text: `Hot reload #${data.generation ?? "?"} (${data.reloadId || "ok"}) reloaded [${(data.reloadedComponents || []).join(", ")}] with zero dropped sessions.`,
    ts: Date.now(),
  });
}

async function executeMeshAction(action, promptText = "") {
  const hostId = state.selectedHarnessId || "cloud-dev";
  const agent = getSelectedAgentDescriptor();
  const provider = agent?.provider || state.selectedProvider || "antigravity";
  const agentId = agent?.agentId || `${hostId}:${provider}`;
  const sessionInput = $("mesh-session-id");
  const sessionId = (sessionInput?.value || state.activeSessionId || "sess-mesh-001").trim();
  state.activeSessionId = sessionId;

  const trimmedPrompt = promptText.trim();
  if ((action === "prompt" || action === "steer") && !trimmedPrompt) {
    return;
  }

  appendMessage({
    role: "ROLE_USER",
    harnessId: `${hostId} · ${formatProviderLabel(provider)}`,
    state: `MESH ${action.toUpperCase()}`,
    text: trimmedPrompt || `[${action.toUpperCase()}] session=${sessionId} target=${agentId}`,
    ts: Date.now(),
  });

  if (state.demoMode) {
    const nextSess = action === "fork" ? `${sessionId}-fork` : sessionId;
    if (action === "fork" && sessionInput) {
      sessionInput.value = nextSess;
      state.activeSessionId = nextSess;
    }
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: `${hostId} · ${formatProviderLabel(provider)}`,
      state: "TASK_STATE_COMPLETED",
      card: {
        schema_version: "1.0",
        title: `Mesh ${action.toUpperCase()} Executed`,
        subtitle: `${hostId} / ${provider} · ${nextSess}`,
        blocks: [
          {
            type: "summary",
            headline: `${formatProviderLabel(provider)} acknowledged '${action}'`,
            body:
              trimmedPrompt ||
              `Remote control directive '${action}' delivered over outbound Hibernation relay to ${agentId}.`,
            severity: action === "interrupt" ? "warning" : "success",
            badges: [hostId, provider, action, nextSess],
          },
        ],
      },
      ts: Date.now(),
    });
    return;
  }

  const res =
    action === "prompt"
      ? await postMeshDispatch({
          targetHostId: hostId,
          targetAgentId: agentId,
          targetProvider: provider,
          sessionId,
          action: "prompt",
          prompt: trimmedPrompt,
        })
      : await postMeshSessionAction(hostId, sessionId, action, {
          targetAgentId: agentId,
          targetProvider: provider,
          ...(trimmedPrompt ? { prompt: trimmedPrompt } : {}),
        });

  if (!res.ok) {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: `${hostId} · ${formatProviderLabel(provider)}`,
      state: "TASK_STATE_FAILED",
      text: res.data.detail || res.data.error?.message || `Mesh ${action} failed (HTTP ${res.status})`,
      ts: Date.now(),
    });
    return;
  }

  const out = res.data;
  if (out.sessionId && sessionInput) {
    sessionInput.value = out.sessionId;
    state.activeSessionId = out.sessionId;
  }
  if (out.reply) {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: `${out.hostId || hostId} · ${formatProviderLabel(out.provider || provider)}`,
      state: `MESH ${(out.status || "completed").toUpperCase()} (${out.latencyMs ?? 0}ms)`,
      text: out.reply,
      ts: Date.now(),
    });
  }
  if (Array.isArray(out.genuiCards)) {
    for (const card of out.genuiCards) {
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: `${out.hostId || hostId} · ${formatProviderLabel(out.provider || provider)}`,
        card,
        ts: Date.now(),
      });
    }
  }
  if (!out.reply && (!Array.isArray(out.genuiCards) || out.genuiCards.length === 0)) {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: `${out.hostId || hostId} · ${formatProviderLabel(out.provider || provider)}`,
      state: `MESH ${(out.status || "accepted").toUpperCase()}`,
      text: `Dispatch ${out.dispatchId || ""} (${action}) -> ${out.status || "accepted"} on ${out.agentId || agentId}.`,
      ts: Date.now(),
    });
  }
}

async function decideApproval(approvalId, decision, reason) {
  if (state.demoMode) {
    const target = state.approvals.find((a) => a.approvalId === approvalId);
    if (target) target.status = decision === "approve" ? "approved" : "rejected";
    refreshApprovalsView();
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
  const { ok, status, data } = await postApprovalDecision(
    state.selectedHarnessId,
    approvalId,
    decision,
    reason,
  );
  if (!ok) {
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: state.selectedHarnessId,
      state: "TASK_STATE_FAILED",
      text: data.error?.message || data.error || `Approval failed (${status})`,
      ts: Date.now(),
    });
    return;
  }
  await refreshApprovals(state.selectedHarnessId);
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

  const res = await postOpsControl(harness.harnessId, { op, releaseTag });
  if (!res.ok) {
    const err = await res.json().catch(() => ({}));
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: harness.harnessId,
      state: "TASK_STATE_FAILED",
      text: err.error?.message || err.error || `Ops request failed (${res.status})`,
      ts: Date.now(),
    });
    return;
  }
  await consumeSseResponse(res, (frame) => handleStreamPayload(harness.harnessId, frame));
}

async function connectHarnessWebSocket() {
  if (state.demoMode || !state.selectedHarnessId) return;
  if (state.sessionWsHandle) {
    state.sessionWsHandle.close();
    state.sessionWsHandle = null;
  }
  const harnessId = state.selectedHarnessId;
  state.sessionWsHandle = await openHarnessWebSocket(harnessId, {
    onAuthError: () => setConnStatus("Auth Required", false),
    onOpen: (id) => setConnStatus(`WS · ${id}`, true),
    onClose: () => setConnStatus("WS Closed", false),
    onFrame: (id, frame) => {
      if (state.selectedHarnessId !== id) return;
      if (frame.type === "session.snapshot") {
        if (Array.isArray(frame.agents)) {
          state.hostAgents[id] = frame.agents;
          refreshFleetView();
        }
        state.approvals = frame.pendingApprovals || [];
        refreshApprovalsView();
      } else if (frame.type === "presence.update" || frame.type === "card.update") {
        if (Array.isArray(frame.agents)) {
          state.hostAgents[id] = frame.agents;
          refreshFleetView();
        }
      } else if (frame.type === "a2a.stream_event") {
        handleStreamPayload(id, frame.payload);
      } else if (frame.type === "approval.requested") {
        void refreshApprovals(id);
      }
    },
  });
}

async function loadLiveFleet() {
  try {
    const result = await fetchFleetAndAcl();
    if (!result.ok) {
      setConnStatus("Demo Ready (Sign In)", false);
      await enableDemoMode(true);
      return;
    }
    state.demoMode = false;
    state.harnesses = result.harnesses;
    state.hostAgents = {};
    for (const h of result.harnesses) {
      if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
    }
    state.aclRules = result.aclRules;
    setConnStatus("Live Hub", true);
    refreshFleetView();
    renderAclList();
    if (state.harnesses.length > 0 && !state.selectedHarnessId) {
      await selectHarness(state.harnesses[0].harnessId);
    }
  } catch {
    await enableDemoMode(true);
  }
}

async function enableDemoMode(on) {
  state.demoMode = on;
  $("demo-toggle-btn").textContent = on ? "Exit Demo" : "Demo Preview";
  if (on) {
    const { createDemoFixtures } = await import("./demo-fixtures.js");
    const fixtures = createDemoFixtures(location.origin);
    cachedDemoTier2 = fixtures.tier2Widget;
    state.harnesses = fixtures.harnesses;
    state.hostAgents = {};
    for (const h of fixtures.harnesses) {
      if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
    }
    state.approvals = fixtures.approvals;
    state.selfPrRuns = fixtures.selfPrRuns || [];
    state.aclRules = fixtures.aclRules;
    state.messages = fixtures.messages;
    setConnStatus("Demo Preview", true);
    await selectHarness("cloud-dev");
    refreshApprovalsView();
    renderAclList();
    renderChatStream(handleGenUiAction);
  } else {
    clearChatStream(handleGenUiAction);
    await loadLiveFleet();
  }
}

// Wire theme & UI event listeners
initThemeToggle("theme-toggle-btn", "animus-theme");

document.querySelectorAll("[data-channel-filter]").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.channelFilter = btn.dataset.channelFilter;
    document.querySelectorAll("[data-channel-filter]").forEach((b) =>
      b.classList.toggle("active", b === btn),
    );
    refreshFleetView();
  });
});

document.querySelectorAll("[data-mobile-view]").forEach((btn) => {
  btn.addEventListener("click", () => applyMobileView(btn.dataset.mobileView));
});

document.querySelectorAll("[data-inspector-tab]").forEach((btn) => {
  btn.addEventListener("click", () => applyInspectorTab(btn.dataset.inspectorTab));
});

$("demo-toggle-btn").addEventListener("click", () => void enableDemoMode(!state.demoMode));
$("refresh-btn").addEventListener("click", () => {
  if (!state.demoMode) void loadLiveFleet();
});
$("connect-ws-btn").addEventListener("click", () => void connectHarnessWebSocket());
$("tablet-fleet-btn")?.addEventListener("click", () => {
  const wb = document.querySelector(".workbench");
  if (!wb) return;
  const showingFleet = wb.classList.toggle("tablet-show-fleet");
  const btn = $("tablet-fleet-btn");
  if (btn) btn.textContent = showingFleet ? "Inspector" : "Fleet";
});

$("chat-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const input = $("chat-input");
  const text = input.value.trim();
  if (!text) return;
  input.value = "";
  await executeMeshAction("prompt", text);
});

document.querySelectorAll("[data-mesh-action]").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const action = btn.dataset.meshAction;
    if (!action) return;
    const input = $("chat-input");
    const text = input ? input.value.trim() : "";
    if (action === "steer" && !text) {
      input?.focus();
      return;
    }
    if (action === "steer" && input) input.value = "";
    await executeMeshAction(action, text);
  });
});

$("a2a-dispatch-btn").addEventListener("click", async () => {
  const sourceHarnessId = $("a2a-source").value;
  const targetHarnessId = $("a2a-target").value;
  const prompt = $("a2a-prompt").value.trim();
  if (!targetHarnessId || !prompt) return;
  $("a2a-sse-log").textContent = "";

  if (state.demoMode) {
    appendSseLog(JSON.stringify({ task: { id: "fed-task-1", status: { state: "TASK_STATE_WORKING" } } }));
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

  const res = await postA2aFederate(sourceHarnessId, targetHarnessId, prompt);
  if (!res.ok) {
    const err = await res.json().catch(() => ({}));
    appendSseLog(`ERROR ${res.status}: ${err.error?.message || err.error || "failed"}`);
    return;
  }
  await consumeSseResponse(res, (frame) => handleStreamPayload(targetHarnessId, frame), appendSseLog);
});

$("pair-open-btn").addEventListener("click", () => {
  $("pair-modal").classList.remove("hidden");
  $("pair-result").classList.add("hidden");
});
$("pair-close-btn").addEventListener("click", () => $("pair-modal").classList.add("hidden"));
$("pair-copy-btn")?.addEventListener("click", () => {
  const cmd = $("pair-command")?.textContent || "";
  if (!cmd) return;
  navigator.clipboard?.writeText(cmd).then(() => {
    const btn = $("pair-copy-btn");
    if (!btn) return;
    btn.textContent = "Copied";
    setTimeout(() => {
      btn.textContent = "Copy";
    }, 1200);
  });
});
$("pair-generate-btn").addEventListener("click", async () => {
  const channel = $("pair-channel").value;
  const suggestedId = $("pair-suggested-id").value.trim() || undefined;
  if (state.demoMode) {
    $("pair-command").textContent =
      `animus relay enroll --hub ${location.origin} --channel ${channel}${suggestedId ? ` --id ${suggestedId}` : ""} --token <one-time-demo-token>`;
    $("pair-result").classList.remove("hidden");
    return;
  }
  const { ok, status, data } = await postCreateEnrollment(channel, suggestedId);
  if (!ok) {
    $("pair-command").textContent = `ERROR: ${data.error || `Failed to create enrollment token (${status})`}`;
    $("pair-result").classList.remove("hidden");
    return;
  }
  $("pair-command").textContent =
    `animus relay enroll --hub ${location.origin} --channel ${data.channel}${data.suggestedId ? ` --id ${data.suggestedId}` : ""} --token ${data.token}`;
  $("pair-result").classList.remove("hidden");
});

void loadLiveFleet();
