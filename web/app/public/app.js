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
import { copyTextWithFallback, hideAppBanner, showAppBanner } from "./views/feedback.js";
import { renderFleet, setConnStatus } from "./views/fleet.js";
import {
  applyInspectorTab,
  applyMobileView,
  renderAclList,
  renderAgentCardInspector,
  renderApprovals,
} from "./views/inspector.js";
import { createMeshActions } from "./views/mesh-actions.js";
import { getSelectedAgentDescriptor, renderMeshTargetBar } from "./views/mesh.js";
import { createNoemaActions } from "./views/noema-actions.js";
import { renderNoemaField } from "./views/noema.js";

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

const { handleSelfPrDecision, handleHotReload, executeMeshAction } = createMeshActions({
  appendMessage,
  decideApproval,
  refreshApprovalsView,
  onRetryLive: () => void loadLiveFleet(),
  onOpenDemo: () => void enableDemoMode(true),
});

let noemaActions = null;
function refreshNoemaView() {
  renderNoemaField(noemaActions || {});
}
noemaActions = createNoemaActions({
  appendMessage,
  refreshNoemaView,
  onRetryLive: () => void loadLiveFleet(),
  onOpenDemo: () => void enableDemoMode(true),
});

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
      "Stable channel requires a signed GitHub Release SemVer tag (e.g. v0.3.0):",
      "v0.3.0",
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
      } else if (
        frame.type === "noema.topology" ||
        frame.type === "noema.control_applied" ||
        frame.type === "noema.envelope_relayed"
      ) {
        void noemaActions.refreshNoemaTopology();
      }
    },
  });
}

function setComposerMode(mode) {
  const next = mode === "steer" ? "steer" : "prompt";
  state.composerMode = next;
  document.querySelectorAll("[data-mesh-mode]").forEach((btn) => {
    const isActive = btn.dataset.meshMode === next;
    btn.classList.toggle("active", isActive);
    btn.setAttribute("aria-pressed", String(isActive));
  });
  const input = $("chat-input");
  if (input) {
    input.placeholder =
      next === "steer"
        ? "Send mid-turn Steer guidance to active remote session..."
        : "Send prompt to selected remote ACP agent...";
  }
}

function resetLiveState() {
  if (state.sessionWsHandle) {
    state.sessionWsHandle.close();
    state.sessionWsHandle = null;
  }
  state.harnesses = [];
  state.hostAgents = {};
  state.selectedHarnessId = null;
  state.selectedAgentId = null;
  state.selectedProvider = "antigravity";
  state.approvals = [];
  state.selfPrRuns = [];
  state.aclRules = [];
  state.noemaTopology = null;
  state.noemaShowAllLoci = false;
  state.noemaBusy = false;
  setComposerMode("prompt");
  const titleEl = $("active-harness-title");
  if (titleEl) titleEl.textContent = "Select a Harness";
  const badge = $("active-channel-badge");
  if (badge) badge.classList.add("hidden");
  const sseLog = $("a2a-sse-log");
  if (sseLog) sseLog.textContent = "";
  clearChatStream(handleGenUiAction);
  refreshFleetView();
  refreshApprovalsView();
  refreshNoemaView();
  renderAgentCardInspector();
  renderAclList();
}

async function loadLiveFleet() {
  try {
    const result = await fetchFleetAndAcl();
    if (!result.ok) {
      state.demoMode = false;
      $("demo-toggle-btn").textContent = "Demo Preview";
      resetLiveState();
      const isAuth = result.status === 401 || result.status === 403;
      setConnStatus(isAuth ? "Sign In Required" : `HTTP ${result.status}`, false);
      showAppBanner({
        severity: isAuth ? "warn" : "error",
        title: isAuth
          ? `HTTP ${result.status} — Sign In Required`
          : `HTTP ${result.status} — Relay Hub Error`,
        detail: result.error || "Unable to reach /api/v1/harnesses.",
        onRetry: () => void loadLiveFleet(),
        onOpenDemo: () => void enableDemoMode(true),
      });
      return;
    }

    hideAppBanner();
    state.demoMode = false;
    $("demo-toggle-btn").textContent = "Demo Preview";
    state.harnesses = result.harnesses;
    state.hostAgents = {};
    for (const h of result.harnesses) {
      if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
    }
    state.aclRules = result.aclRules;
    setConnStatus("Live Hub", true);

    if (state.harnesses.length === 0) {
      state.selectedHarnessId = null;
      state.selectedAgentId = null;
      state.selectedProvider = "antigravity";
      state.approvals = [];
      state.selfPrRuns = [];
      const titleEl = $("active-harness-title");
      if (titleEl) titleEl.textContent = "Select a Harness";
      $("active-channel-badge")?.classList.add("hidden");
      refreshFleetView();
      refreshApprovalsView();
      void noemaActions.refreshNoemaTopology();
      renderAgentCardInspector();
      renderAclList();
      renderChatStream(handleGenUiAction);
      return;
    }

    refreshFleetView();
    renderAclList();
    void noemaActions.refreshNoemaTopology();
    if (
      !state.selectedHarnessId ||
      !state.harnesses.some((h) => h.harnessId === state.selectedHarnessId)
    ) {
      await selectHarness(state.harnesses[0].harnessId);
    } else {
      refreshApprovalsView();
      renderAgentCardInspector();
    }
    renderChatStream(handleGenUiAction);
  } catch (err) {
    state.demoMode = false;
    $("demo-toggle-btn").textContent = "Demo Preview";
    resetLiveState();
    setConnStatus("Network Error", false);
    showAppBanner({
      severity: "error",
      title: "Network Error — Relay Hub Unreachable",
      detail: err instanceof Error ? err.message : "Failed to fetch live fleet.",
      onRetry: () => void loadLiveFleet(),
      onOpenDemo: () => void enableDemoMode(true),
    });
  }
}

async function enableDemoMode(on) {
  state.demoMode = on;
  $("demo-toggle-btn").textContent = on ? "Exit Demo" : "Demo Preview";
  if (on) {
    hideAppBanner();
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
    state.noemaTopology = fixtures.noemaTopology || null;
    state.noemaShowAllLoci = false;
    state.noemaBusy = false;
    setConnStatus("Demo Preview", true);
    await selectHarness("cloud-dev");
    refreshApprovalsView();
    refreshNoemaView();
    renderAclList();
    renderChatStream(handleGenUiAction);
  } else {
    hideAppBanner();
    resetLiveState();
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
  await executeMeshAction(state.composerMode || "prompt", text);
});

document.querySelectorAll("[data-mesh-mode]").forEach((btn) => {
  btn.addEventListener("click", () => {
    const mode = btn.dataset.meshMode;
    if (!mode) return;
    setComposerMode(mode);
    $("chat-input")?.focus();
  });
});

document.querySelectorAll("[data-mesh-action]").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const action = btn.dataset.meshAction;
    if (!action) return;
    const input = $("chat-input");
    const text = input ? input.value.trim() : "";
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
$("pair-copy-btn")?.addEventListener("click", async () => {
  const cmdEl = $("pair-command");
  const cmd = cmdEl?.textContent || "";
  if (!cmd) return;
  const outcome = await copyTextWithFallback(cmd, cmdEl);
  const btn = $("pair-copy-btn");
  if (!btn || outcome === "empty") return;
  btn.textContent = outcome === "copied" ? "Copied" : "Selected — Press Ctrl/Cmd+C";
  setTimeout(() => {
    btn.textContent = "Copy";
  }, outcome === "copied" ? 1400 : 2200);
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
