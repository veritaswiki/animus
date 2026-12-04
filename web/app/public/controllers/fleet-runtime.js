/**
 * Runtime controller for live/demo fleet loading, WebSocket streams, approvals,
 * ops actions, context rollover, cross-host delegation, and demo streaming showcase.
 */

import {
  consumeSseResponse,
  fetchFleetAndAcl,
  fetchHarnessApprovals,
  fetchHostAgents,
  openHarnessWebSocket,
  postA2aFederate,
  postApprovalDecision,
  postOpsControl,
} from "../api.js";
import { getLocale, t } from "../i18n/index.js";
import {
  $,
  createEmptyContextMeter,
  getActiveSession,
  state,
  syncActiveSessionSnapshot,
  upsertMessage,
} from "../store.js";
import {
  appendSseLog,
  clearChatStream,
  decodeStreamResponsePayload,
  rebuildChatForLocale,
  renderChatStream,
} from "../views/chat.js";
import { hideAppBanner, showAppBanner } from "../views/feedback.js";
import { getSelectedAgentDescriptor } from "../views/mesh.js";
import { setConnStatus } from "../views/sidebar.js";
import { applyWorkbenchTab } from "../views/workbench.js";
import { setComposerMode, updateDemoButtons, updateTopbarContext } from "./layout.js";

export function createFleetRuntime({
  appendMessage,
  handleGenUiAction,
  pacedStreamFlush,
  getStickyScroll,
  refreshSidebar,
  refreshComposer,
  refreshWorkbench,
  getNoemaActions,
}) {
  let cachedDemoTier2 = null;

  function getCachedDemoTier2() {
    return cachedDemoTier2;
  }

  function handleStreamPayload(harnessId, payload) {
    decodeStreamResponsePayload(harnessId, payload, {
      onAppend: (entry) => {
        upsertMessage(entry);
        pacedStreamFlush.schedule();
      },
      onApprovalNeeded: () => {
        if (state.selectedHarnessId && !state.demoMode) {
          void refreshApprovals(state.selectedHarnessId);
        }
        applyWorkbenchTab("approvals");
      },
      onMeterUpdated: (meter) => {
        state.contextMeter = {
          ...state.contextMeter,
          inputTokens: meter.input_tokens ?? state.contextMeter.inputTokens,
          outputTokens: meter.output_tokens ?? state.contextMeter.outputTokens,
          cacheReadTokens: meter.cache_read_tokens ?? state.contextMeter.cacheReadTokens,
          contextWindowTokens: meter.context_window_tokens ?? state.contextMeter.contextWindowTokens,
          rolloverRecommended: Boolean(meter.rollover_recommended),
          turn: meter.turn ?? state.contextMeter.turn,
        };
        refreshWorkbench();
      },
    });
  }

  async function refreshApprovals(harnessId) {
    try {
      const approvals = await fetchHarnessApprovals(harnessId);
      if (approvals) {
        state.approvals = approvals;
        refreshWorkbench();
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
        refreshComposer();
        refreshWorkbench();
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
    updateTopbarContext();
    refreshComposer();
    refreshWorkbench();
    if (!state.demoMode && harnessId) {
      await Promise.all([refreshApprovals(harnessId), refreshHostAgents(harnessId)]);
    }
  }

  async function decideApproval(approvalId, decision, reason) {
    if (state.demoMode) {
      const target = state.approvals.find((a) => a.approvalId === approvalId);
      if (target) target.status = decision === "approve" ? "approved" : "rejected";
      refreshWorkbench();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("chat.assistant"),
        state: decision === "approve" ? "TASK_STATE_COMPLETED" : "TASK_STATE_REJECTED",
        text: t("demo.approvalRecorded", {
          decision:
            decision === "approve" ? t("approvals.statusApproved") : t("approvals.statusRejected"),
          id: approvalId,
        }),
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
        authorLabel: state.selectedHarnessId,
        state: "TASK_STATE_FAILED",
        text: data.error?.message || data.error || t("banner.actionFailed", { status }),
        ts: Date.now(),
      });
      return;
    }
    await refreshApprovals(state.selectedHarnessId);
  }

  async function triggerOpsControl(harness, op) {
    let releaseTag;
    if (op === "ops.deploy" && harness.channel === "stable") {
      releaseTag = window.prompt("Signed SemVer release tag (e.g. v0.3.0):", "v0.3.0");
      if (!releaseTag) return;
    }
    if (state.demoMode) {
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: harness.harnessId,
        state: "TASK_STATE_COMPLETED",
        text: t("demo.opsDispatched", { op, host: harness.harnessId }),
        ts: Date.now(),
      });
      return;
    }
    const res = await postOpsControl(harness.harnessId, { op, releaseTag });
    if (!res.ok) {
      const err = await res.json().catch(() => ({}));
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: harness.harnessId,
        state: "TASK_STATE_FAILED",
        text: err.error?.message || err.error || t("banner.actionFailed", { status: res.status }),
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
      onAuthError: () => setConnStatus("conn.authRequired", false),
      onOpen: (id) => setConnStatus("conn.wsLive", true, { host: id }),
      onClose: () => setConnStatus("conn.wsClosed", false),
      onFrame: (id, frame) => {
        if (state.selectedHarnessId !== id) return;
        if (frame.type === "session.snapshot") {
          if (Array.isArray(frame.agents)) state.hostAgents[id] = frame.agents;
          state.approvals = frame.pendingApprovals || [];
          refreshComposer();
          refreshWorkbench();
        } else if (frame.type === "presence.update" || frame.type === "card.update") {
          if (Array.isArray(frame.agents)) {
            state.hostAgents[id] = frame.agents;
            refreshComposer();
            refreshWorkbench();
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
          void getNoemaActions()?.refreshNoemaTopology();
        }
      },
    });
  }

  function resetLiveState() {
    if (state.sessionWsHandle) {
      state.sessionWsHandle.close();
      state.sessionWsHandle = null;
    }
    state.harnesses = [];
    state.hostAgents = {};
    state.sessions = [];
    state.selectedHarnessId = null;
    state.selectedAgentId = null;
    state.selectedProvider = "antigravity";
    state.approvals = [];
    state.selfPrRuns = [];
    state.aclRules = [];
    state.touchedFiles = [];
    state.memoryItems = [];
    state.contextMeter = createEmptyContextMeter();
    state.selectedToolStep = null;
    state.noemaTopology = null;
    state.noemaShowAllLoci = false;
    state.noemaBusy = false;
    state.stressMode = false;
    setComposerMode("prompt");
    clearChatStream(handleGenUiAction);
    refreshSidebar();
    refreshComposer();
    refreshWorkbench();
  }

  async function loadLiveFleet() {
    try {
      const result = await fetchFleetAndAcl();
      if (!result.ok) {
        state.demoMode = false;
        updateDemoButtons();
        resetLiveState();
        const isAuth = result.status === 401 || result.status === 403;
        setConnStatus(isAuth ? "conn.authRequired" : "conn.httpError", false, { status: result.status });
        showAppBanner({
          severity: isAuth ? "warn" : "error",
          title: isAuth
            ? t("banner.authTitle", { status: result.status })
            : t("banner.hubErrorTitle", { status: result.status }),
          detail: result.error || "",
          onRetry: () => void loadLiveFleet(),
          onOpenDemo: () => void enableDemoMode(true),
        });
        return;
      }

      hideAppBanner();
      state.demoMode = false;
      updateDemoButtons();
      state.harnesses = result.harnesses;
      state.hostAgents = {};
      state.contextMeter = createEmptyContextMeter();
      state.sessions = result.harnesses.map((h) => {
        if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
        return {
          id: `sess-${h.harnessId}`,
          title: h.displayName || h.harnessId,
          hostId: h.harnessId,
          channel: h.channel,
          branch: h.channel,
          status: h.status === "online" ? "ok" : "offline",
          updatedAt: h.lastSeenAt || Date.now(),
          messages: [],
          touchedFiles: [],
          memoryItems: [],
          contextMeter: createEmptyContextMeter(),
        };
      });
      state.aclRules = result.aclRules;
      setConnStatus("conn.live", true);

      if (state.harnesses.length > 0) {
        state.activeSessionId = state.sessions[0].id;
        await selectHarness(state.harnesses[0].harnessId);
        void getNoemaActions()?.refreshNoemaTopology();
      }
      refreshSidebar();
      refreshComposer();
      refreshWorkbench();
      renderChatStream(handleGenUiAction);
    } catch (err) {
      state.demoMode = false;
      updateDemoButtons();
      resetLiveState();
      setConnStatus("conn.networkError", false);
      showAppBanner({
        severity: "error",
        title: t("banner.netErrorTitle"),
        detail: err instanceof Error ? err.message : "",
        onRetry: () => void loadLiveFleet(),
        onOpenDemo: () => void enableDemoMode(true),
      });
    }
  }

  function syncDemoUrlParam(on, stress) {
    if (
      typeof history === "undefined" ||
      typeof history.replaceState !== "function" ||
      typeof location === "undefined"
    ) {
      return;
    }
    try {
      const url = new URL(location.href);
      if (on) {
        url.searchParams.set("demo", "1");
        if (stress) url.searchParams.set("break_ui", "1");
        else url.searchParams.delete("break_ui");
      } else {
        url.searchParams.delete("demo");
        url.searchParams.delete("break_ui");
      }
      history.replaceState(null, "", `${url.pathname}${url.search}${url.hash}`);
    } catch {
      // Ignore non-standard location environments
    }
  }

  async function enableDemoMode(on, { stress = state.stressMode } = {}) {
    state.demoMode = on;
    state.stressMode = on ? Boolean(stress) : false;
    syncDemoUrlParam(state.demoMode, state.stressMode);
    updateDemoButtons();
    if (on) {
      hideAppBanner();
      const { createDemoFixtures } = await import("../demo-fixtures.js");
      const base = createDemoFixtures(location.origin, getLocale());
      let fixtures = base;
      if (state.stressMode) {
        const { createBreakUiStressFixtures } = await import("../demo-stress.js");
        fixtures = createBreakUiStressFixtures(base);
      }
      cachedDemoTier2 = fixtures.tier2Widget;
      state.harnesses = fixtures.harnesses;
      state.hostAgents = {};
      for (const h of fixtures.harnesses) {
        if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
      }
      state.approvals = fixtures.approvals;
      state.selfPrRuns = fixtures.selfPrRuns || [];
      state.aclRules = fixtures.aclRules;
      state.sessions = fixtures.sessions;
      state.activeSessionId = fixtures.sessions[0]?.id || "sess-flagship-01";
      state.messages = fixtures.messages;
      state.touchedFiles = fixtures.touchedFiles || [];
      state.memoryItems = fixtures.memoryItems || [];
      state.contextMeter = { ...fixtures.contextMeter };
      state.noemaTopology = fixtures.noemaTopology || null;
      state.noemaShowAllLoci = false;
      state.noemaBusy = false;
      setConnStatus("conn.demo", true);
      await selectHarness("cloud-dev");
      refreshSidebar();
      refreshWorkbench();
      rebuildChatForLocale(handleGenUiAction);
    } else {
      hideAppBanner();
      resetLiveState();
      await loadLiveFleet();
    }
  }

  async function triggerDemoStream() {
    if (!state.demoMode) {
      await enableDemoMode(true);
    }
    const { runDemoStreamShowcase } = await import("../demo-stream.js");
    await runDemoStreamShowcase({
      onStart: () => {
        getStickyScroll()?.pinAndScroll({ smooth: false });
        getStickyScroll()?.setStreaming(true);
      },
      onEvent: (frame) => handleStreamPayload(state.selectedHarnessId || "cloud-dev", frame),
      onComplete: (turnId) => {
        getStickyScroll()?.setStreaming(false);
        const msg = state.messages.find((m) => m.id === `turn:${turnId}`);
        if (msg) {
          msg.streaming = false;
          msg.state = "TASK_STATE_COMPLETED";
        }
        pacedStreamFlush.flushNow();
        syncActiveSessionSnapshot();
        refreshWorkbench();
      },
    });
  }

  function handleContextRollover() {
    if (!state.demoMode && state.harnesses.length === 0) return;
    const cur = getActiveSession();
    const nextId = `sess-rollover-${Date.now().toString(36)}`;
    state.contextMeter = {
      ...state.contextMeter,
      inputTokens: 12_400,
      outputTokens: 640,
      cacheReadTokens: 11_800,
      rolloverRecommended: false,
      turn: 1,
    };
    if (cur) cur.contextMeter = { ...state.contextMeter };
    refreshWorkbench();
    appendMessage({
      role: "ROLE_AGENT",
      authorLabel: state.selectedHarnessId || t("chat.assistant"),
      state: "TASK_STATE_COMPLETED",
      text: t("pulse.rolloverDone", { session: nextId }),
      ts: Date.now(),
    });
  }

  async function handleRunFederation(sourceHarnessId, targetHarnessId, prompt) {
    if (!targetHarnessId || !prompt) return;
    const log = $("a2a-sse-log");
    if (log) log.textContent = "";
    if (state.demoMode) {
      appendSseLog(`${sourceHarnessId} → ${targetHarnessId}: ${prompt}`);
      appendSseLog(`${targetHarnessId}: completed`);
      return;
    }
    const res = await postA2aFederate(sourceHarnessId, targetHarnessId, prompt);
    if (!res.ok) {
      const err = await res.json().catch(() => ({}));
      appendSseLog(`ERROR ${res.status}: ${err.error?.message || err.error || "failed"}`);
      return;
    }
    await consumeSseResponse(res, (frame) => handleStreamPayload(targetHarnessId, frame), appendSseLog);
  }

  return {
    getCachedDemoTier2,
    selectHarness,
    decideApproval,
    triggerOpsControl,
    connectHarnessWebSocket,
    loadLiveFleet,
    enableDemoMode,
    triggerDemoStream,
    handleContextRollover,
    handleRunFederation,
  };
}
