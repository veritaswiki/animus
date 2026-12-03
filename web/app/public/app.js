/**
 * Animus Web Console SPA entry point (native zero-bundler ES Modules).
 * Coordinates state store, API/SSE/WS client, incremental views, and actions.
 */

import {
  consumeSseResponse,
  fetchFleetAndAcl,
  fetchHarnessApprovals,
  openHarnessWebSocket,
  postA2aFederate,
  postA2aStreamingMessage,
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
import { renderFleet, setConnStatus } from "./views/fleet.js";
import {
  applyInspectorTab,
  applyMobileView,
  renderAclList,
  renderAgentCardInspector,
  renderApprovals,
} from "./views/inspector.js";

let cachedDemoTier2 = null;

function appendMessage(entry) {
  appendChatMessage(entry, handleGenUiAction);
}

function refreshFleetView() {
  renderFleet({
    onSelectHarness: selectHarness,
    onTriggerOps: triggerOpsControl,
    onMobileOpenChat: () => applyMobileView("chat"),
  });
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
      renderApprovals(decideApproval);
    }
  } catch {
    // Ignore transient network errors
  }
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
  refreshFleetView();
  renderAgentCardInspector();
  if (!state.demoMode && harnessId) {
    await refreshApprovals(harnessId);
  }
}

async function decideApproval(approvalId, decision, reason) {
  if (state.demoMode) {
    const target = state.approvals.find((a) => a.approvalId === approvalId);
    if (target) target.status = decision === "approve" ? "approved" : "rejected";
    renderApprovals(decideApproval);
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
        state.approvals = frame.pendingApprovals || [];
        renderApprovals(decideApproval);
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
    state.approvals = fixtures.approvals;
    state.aclRules = fixtures.aclRules;
    state.messages = fixtures.messages;
    setConnStatus("Demo Preview", true);
    await selectHarness("cloud-dev");
    renderApprovals(decideApproval);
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

  const res = await postA2aStreamingMessage(harnessId, text);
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
  await consumeSseResponse(res, (frame) => handleStreamPayload(harnessId, frame));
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
