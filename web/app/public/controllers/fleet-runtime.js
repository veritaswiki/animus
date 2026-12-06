// Dual-mode (Hub + Local Daemon) fleet loading, live SSE/WS streams, approvals & workspace changes.
import {
  consumeSseResponse,
  fetchDaemonApprovals,
  fetchFleetAndAcl,
  fetchHarnessApprovals,
  fetchHostAgents,
  fetchMeshHosts,
  fetchSessions,
  fetchWorkspaceChanges,
  openDaemonEventsSse,
  openHarnessWebSocket,
  postA2aFederate,
  postApprovalDecision,
  postDaemonApprovalDecision,
  postOpsControl,
} from "../api.js";
import { getLocale, t } from "../i18n/index.js";
import {
  $,
  cleanLabel,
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
import { setComposerMode, updateDemoButtons, updateTopbarContext } from "./layout.js";

function normalizeApprovalRecord(raw) {
  if (!raw || typeof raw !== "object") return null;
  const approvalId = raw.approvalId || raw.approval_id || raw.id || "";
  if (!approvalId) return null;
  return {
    approvalId,
    action: raw.action || "guarded_action",
    status: String(raw.status || "pending").toLowerCase(),
    channel: raw.channel || "dev",
    diffSha256: raw.diffSha256 || raw.diff_sha256 || "",
    challenge: raw.challenge || {
      summary: raw.summary || raw.action || "",
      diffPreview: raw.diffPreview || raw.diff_preview || raw.diff || raw.command || "",
    },
  };
}

export function normalizeAgentDescriptor(raw, hostId = "") {
  if (!raw || typeof raw !== "object") return null;
  const provider = cleanLabel(raw.provider) || cleanLabel(raw.id) || cleanLabel(raw.name) || "antigravity";
  const agentId = cleanLabel(raw.agentId) || cleanLabel(raw.agent_id) || cleanLabel(raw.id) || (hostId ? `${hostId}:${provider}` : provider);
  return { ...raw, agentId, provider };
}

export function normalizeHarnessRecord(raw) {
  if (!raw || typeof raw !== "object") return null;
  const rawId = cleanLabel(raw.harnessId) || cleanLabel(raw.harness_id) || cleanLabel(raw.hostId) || cleanLabel(raw.host_id) || cleanLabel(raw.id);
  const rawDisplay = cleanLabel(raw.displayName) || cleanLabel(raw.display_name) || cleanLabel(raw.hostname) || cleanLabel(raw.name);
  const harnessId = rawId || rawDisplay;
  if (!harnessId) return null;
  const status = cleanLabel(raw.status) || (raw.online === true ? "online" : "offline");
  const agents = Array.isArray(raw.agents) ? raw.agents.map((a) => normalizeAgentDescriptor(a, harnessId)).filter(Boolean) : [];
  return { ...raw, harnessId, displayName: rawDisplay || harnessId, channel: cleanLabel(raw.channel) || "dev", status, agents, lastSeenAt: raw.lastSeenAt || raw.last_seen_at || Date.now() };
}

export function buildHubSessionForHarness(h) {
  const hostId = cleanLabel(h?.harnessId) || "local";
  const channel = cleanLabel(h?.channel) || "dev";
  return {
    id: `sess-${hostId}`,
    title: cleanLabel(h?.displayName) || cleanLabel(h?.harnessId) || t("sidebar.newSession"),
    autoTitlePending: true,
    hostId,
    channel,
    branch: channel,
    status: h?.status === "online" ? "ok" : "offline",
    updatedAt: h?.lastSeenAt || Date.now(),
    messages: [],
    touchedFiles: [],
    memoryItems: [],
    contextMeter: createEmptyContextMeter(),
  };
}

function normalizeDaemonSession(raw, hostId, channel) {
  const id = cleanLabel(raw.sessionId) || cleanLabel(raw.session_id) || cleanLabel(raw.id) || `sess-${Date.now().toString(36)}`;
  const safeHostId = cleanLabel(hostId) || "local";
  const safeChannel = cleanLabel(raw.channel) || cleanLabel(channel) || "dev";
  const messages = (Array.isArray(raw.messages) ? raw.messages : []).map((m, idx) => ({
    id: m.id || `${id}:msg-${idx}`,
    role: m.role === "user" || m.role === "ROLE_USER" ? "ROLE_USER" : "ROLE_AGENT",
    authorLabel: m.role === "user" ? t("chat.operator") : cleanLabel(raw.provider) || safeHostId,
    text: m.text || "",
    ts: m.timestamp ? Date.parse(m.timestamp) || Date.now() : Date.now(),
  }));
  const tsRaw = raw.updatedAt || raw.updated_at;
  return {
    id,
    title: cleanLabel(raw.title) || (messages[0]?.text ? messages[0].text.slice(0, 44) : t("sidebar.newSession")),
    hostId: safeHostId,
    channel: safeChannel,
    branch: cleanLabel(raw.branch) || "main",
    status: "ok",
    remotePersisted: true,
    updatedAt: tsRaw ? Date.parse(tsRaw) || Date.now() : Date.now(),
    messages,
    touchedFiles: [],
    memoryItems: [],
    contextMeter: createEmptyContextMeter(),
  };
}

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
  const getCachedDemoTier2 = () => cachedDemoTier2;

  function syncInlineApprovalsWithState() {
    const byId = new Map((state.approvals || []).map((a) => [a.approvalId, a]));
    let touched = false;
    for (const msg of state.messages) {
      if (!Array.isArray(msg.inlineApprovals)) continue;
      for (let i = 0; i < msg.inlineApprovals.length; i += 1) {
        const latest = byId.get(msg.inlineApprovals[i].approvalId);
        if (latest && latest.status !== msg.inlineApprovals[i].status) {
          msg.inlineApprovals[i] = { ...msg.inlineApprovals[i], ...latest };
          touched = true;
        }
      }
    }
    const pendingList = (state.approvals || []).filter((a) => a.status === "pending");
    if (pendingList.length > 0 && state.activeRun) {
      const activeTurn = state.messages.find((m) => m.id === `turn:${state.activeRun.turnId}`);
      if (activeTurn) {
        const list = Array.isArray(activeTurn.inlineApprovals) ? [...activeTurn.inlineApprovals] : [];
        for (const p of pendingList) {
          if (!list.some((x) => x.approvalId === p.approvalId)) { list.push(p); touched = true; }
        }
        if (touched) { activeTurn.inlineApprovals = list; activeTurn.phase = "approval"; state.activeRun.phase = "approval"; }
      }
    }
    if (touched) pacedStreamFlush.schedule();
  }

  function handleStreamPayload(harnessId, payload) {
    decodeStreamResponsePayload(harnessId, payload, {
      onAppend: (entry) => { upsertMessage(entry); pacedStreamFlush.schedule(); },
      onApprovalNeeded: (approvalObj) => {
        const norm = approvalObj?.approvalId ? normalizeApprovalRecord(approvalObj) : null;
        if (norm) {
          const idx = state.approvals.findIndex((a) => a.approvalId === norm.approvalId);
          if (idx >= 0) state.approvals[idx] = { ...state.approvals[idx], ...norm };
          else state.approvals.unshift(norm);
          refreshWorkbench();
        }
        if (state.selectedHarnessId && !state.demoMode) void refreshApprovals(state.selectedHarnessId);
      },
      onMeterUpdated: (m) => {
        state.contextMeter = {
          ...state.contextMeter,
          inputTokens: m.input_tokens ?? m.inputTokens ?? state.contextMeter.inputTokens,
          outputTokens: m.output_tokens ?? m.outputTokens ?? state.contextMeter.outputTokens,
          cacheReadTokens: m.cache_read_tokens ?? m.cacheReadTokens ?? state.contextMeter.cacheReadTokens,
          contextWindowTokens: m.context_window_tokens ?? m.contextWindowTokens ?? state.contextMeter.contextWindowTokens,
          rolloverRecommended: Boolean(m.rollover_recommended ?? m.rolloverRecommended),
          turn: m.turn ?? state.contextMeter.turn,
        };
        refreshWorkbench();
      },
    });
  }

  async function refreshWorkspaceChanges(sessionId = state.activeSessionId) {
    if (state.demoMode) return;
    const changes = await fetchWorkspaceChanges(sessionId);
    if (!changes) return;
    state.workspaceChanges = changes;
    const active = getActiveSession();
    if (active && changes.branch) active.branch = changes.branch;
    state.touchedFiles = changes.files;
    if (active) active.touchedFiles = changes.files;
    refreshWorkbench();
    refreshSidebar();
  }

  async function refreshApprovals(harnessId = state.selectedHarnessId) {
    try {
      const approvals = state.apiMode === "daemon"
        ? await fetchDaemonApprovals()
        : harnessId ? await fetchHarnessApprovals(harnessId) : null;
      if (Array.isArray(approvals)) {
        state.approvals = approvals.map(normalizeApprovalRecord).filter(Boolean);
        syncInlineApprovalsWithState();
        refreshWorkbench();
      }
    } catch { /* ignore */ }
  }

  async function refreshHostAgents(harnessId) {
    if (!harnessId || state.demoMode) return;
    try {
      if (state.apiMode === "daemon") {
        const res = await fetchMeshHosts();
        if (res.ok) {
          for (const h of res.hosts) if (Array.isArray(h.agents)) state.hostAgents[h.hostId] = h.agents;
          refreshComposer();
          refreshWorkbench();
        }
        return;
      }
      const agents = await fetchHostAgents(harnessId);
      if (agents) { state.hostAgents[harnessId] = agents; refreshComposer(); refreshWorkbench(); }
    } catch { /* ignore */ }
  }

  async function selectHarness(harnessId, explicitAgent = null) {
    state.selectedHarnessId = harnessId;
    const selected = explicitAgent || getSelectedAgentDescriptor();
    state.selectedAgentId = selected?.agentId || null;
    state.selectedProvider = selected?.provider || "antigravity";
    updateTopbarContext();
    refreshComposer();
    refreshWorkbench();
    if (!state.demoMode && harnessId) {
      await Promise.all([refreshApprovals(harnessId), refreshHostAgents(harnessId), refreshWorkspaceChanges(state.activeSessionId)]);
    }
  }

  function applyLocalApprovalStatus(approvalId, decision) {
    const next = decision === "approve" ? "approved" : "rejected";
    const target = state.approvals.find((a) => a.approvalId === approvalId);
    if (target) target.status = next;
    for (const msg of state.messages) {
      for (const a of msg.inlineApprovals || []) if (a.approvalId === approvalId) a.status = next;
    }
    if (state.activeRun?.phase === "approval") state.activeRun.phase = decision === "approve" ? "tool" : "generating";
    pacedStreamFlush.schedule();
    refreshWorkbench();
  }

  async function decideApproval(approvalId, decision, reason = "") {
    if (state.demoMode) {
      applyLocalApprovalStatus(approvalId, decision);
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("chat.assistant"),
        state: decision === "approve" ? "TASK_STATE_COMPLETED" : "TASK_STATE_REJECTED",
        text: t("demo.approvalRecorded", { decision: decision === "approve" ? t("approvals.statusApproved") : t("approvals.statusRejected"), id: approvalId }),
        ts: Date.now(),
      });
      return;
    }
    const existing = state.approvals.find((a) => a.approvalId === approvalId);
    const { ok, status, data } = state.apiMode === "daemon"
      ? await postDaemonApprovalDecision(approvalId, decision, reason, existing?.diffSha256 || "")
      : state.selectedHarnessId
        ? await postApprovalDecision(state.selectedHarnessId, approvalId, decision, reason)
        : { ok: false, status: 400, data: { error: "No host selected" } };
    if (!ok) {
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("chat.assistant"),
        state: "TASK_STATE_FAILED",
        errorDetail: data.detail || data.error?.message || data.error || t("banner.actionFailed", { status }),
        ts: Date.now(),
      });
      return;
    }
    applyLocalApprovalStatus(approvalId, decision);
    await refreshApprovals(state.selectedHarnessId);
  }

  async function triggerOpsControl(harness, op) {
    let releaseTag;
    if (op === "ops.deploy" && harness.channel === "stable") {
      releaseTag = window.prompt("Signed SemVer release tag (e.g. v0.3.0):", "v0.3.0");
      if (!releaseTag) return;
    }
    if (state.demoMode) {
      appendMessage({ role: "ROLE_AGENT", authorLabel: harness.harnessId, state: "TASK_STATE_COMPLETED", text: t("demo.opsDispatched", { op, host: harness.harnessId }), ts: Date.now() });
      return;
    }
    const res = await postOpsControl(harness.harnessId, { op, releaseTag });
    if (!res.ok) {
      const err = await res.json().catch(() => ({}));
      appendMessage({ role: "ROLE_AGENT", authorLabel: harness.harnessId, state: "TASK_STATE_FAILED", errorDetail: err.error?.message || err.error || t("banner.actionFailed", { status: res.status }), ts: Date.now() });
      return;
    }
    await consumeSseResponse(res, (frame) => handleStreamPayload(harness.harnessId, frame));
  }

  function connectDaemonSse() {
    state.daemonEventsHandle?.close();
    state.daemonEventsHandle = null;
    if (state.demoMode || state.apiMode !== "daemon") return;
    state.daemonEventsHandle = openDaemonEventsSse({
      onOpen: () => setConnStatus("conn.live", true),
      onEvent: (frame) => handleStreamPayload(state.selectedHarnessId || "local", frame),
    });
  }

  async function connectHarnessWebSocket() {
    if (state.demoMode || !state.selectedHarnessId) return;
    if (state.apiMode === "daemon") { connectDaemonSse(); return; }
    state.sessionWsHandle?.close();
    state.sessionWsHandle = null;
    const harnessId = state.selectedHarnessId;
    state.sessionWsHandle = await openHarnessWebSocket(harnessId, {
      onAuthError: () => setConnStatus("conn.authRequired", false),
      onOpen: (id) => setConnStatus("conn.wsLive", true, { host: id }),
      onClose: () => setConnStatus("conn.wsClosed", false),
      onFrame: (id, frame) => {
        if (state.selectedHarnessId !== id) return;
        if (frame.type === "session.snapshot") {
          if (Array.isArray(frame.agents)) state.hostAgents[id] = frame.agents;
          state.approvals = (frame.pendingApprovals || []).map(normalizeApprovalRecord).filter(Boolean);
          syncInlineApprovalsWithState();
          refreshComposer();
          refreshWorkbench();
        } else if (frame.type === "presence.update" || frame.type === "card.update") {
          if (Array.isArray(frame.agents)) { state.hostAgents[id] = frame.agents; refreshComposer(); refreshWorkbench(); }
        } else if (frame.type === "a2a.stream_event") {
          handleStreamPayload(id, frame.payload);
        } else if (frame.type === "approval.requested") {
          void refreshApprovals(id);
        } else if (frame.type === "noema.topology" || frame.type === "noema.control_applied" || frame.type === "noema.envelope_relayed") {
          void getNoemaActions()?.then?.((m) => m.refreshNoemaTopology());
        }
      },
    });
  }

  function resetLiveState() {
    state.sessionWsHandle?.close();
    state.sessionWsHandle = null;
    state.daemonEventsHandle?.close();
    state.daemonEventsHandle = null;
    Object.assign(state, {
      harnesses: [],
      hostAgents: {},
      sessions: [],
      selectedHarnessId: null,
      selectedAgentId: null,
      selectedProvider: "antigravity",
      approvals: [],
      selfPrRuns: [],
      aclRules: [],
      touchedFiles: [],
      workspaceChanges: null,
      memoryItems: [],
      selectedToolStep: null,
      noemaTopology: null,
      noemaShowAllLoci: false,
      noemaBusy: false,
      stressMode: false,
    });
    state.contextMeter = createEmptyContextMeter();
    setComposerMode("prompt");
    clearChatStream(handleGenUiAction);
    refreshSidebar();
    refreshComposer();
    refreshWorkbench();
  }

  async function bootLocalDaemonMode() {
    const meshRes = await fetchMeshHosts();
    if (!meshRes.ok) return meshRes;
    state.apiMode = "daemon";
    hideAppBanner();
    state.demoMode = false;
    updateDemoButtons();
    state.hostAgents = {};
    state.contextMeter = createEmptyContextMeter();
    state.harnesses = meshRes.hosts
      .map((h) => normalizeHarnessRecord(h))
      .filter(Boolean);
    for (const h of state.harnesses) {
      if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
    }
    const primary = state.harnesses[0];
    const sessRes = await fetchSessions();
    if (sessRes.ok && sessRes.sessions.length > 0) {
      state.sessions = sessRes.sessions.map((s) => normalizeDaemonSession(s, primary?.harnessId || "local", primary?.channel || "dev"));
    } else if (primary) {
      state.sessions = [{ id: `sess-${Date.now().toString(36)}`, title: t("sidebar.newSession"), autoTitlePending: true, hostId: primary.harnessId, channel: primary.channel, branch: "main", status: "ok", remotePersisted: false, updatedAt: Date.now(), messages: [], touchedFiles: [], memoryItems: [], contextMeter: createEmptyContextMeter() }];
    }
    setConnStatus("conn.live", true);
    if (state.sessions.length > 0) { state.activeSessionId = state.sessions[0].id; state.messages = state.sessions[0].messages; }
    if (primary) { await selectHarness(primary.harnessId); connectDaemonSse(); }
    refreshSidebar();
    refreshComposer();
    refreshWorkbench();
    renderChatStream(handleGenUiAction);
    return { ok: true };
  }

  async function loadLiveFleet() {
    try {
      const result = await fetchFleetAndAcl();
      if (!result.ok) {
        if (result.status === 404) {
          const daemonRes = await bootLocalDaemonMode();
          if (daemonRes.ok) return;
        }
        state.demoMode = false;
        updateDemoButtons();
        resetLiveState();
        const isAuth = result.status === 401 || result.status === 403;
        setConnStatus(isAuth ? "conn.authRequired" : "conn.httpError", false, { status: result.status });
        showAppBanner({
          severity: isAuth ? "warn" : "error",
          title: isAuth ? t("banner.authTitle", { status: result.status }) : t("banner.hubErrorTitle", { status: result.status }),
          detail: result.error || "",
          onRetry: () => void loadLiveFleet(),
          onOpenDemo: () => void enableDemoMode(true),
        });
        return;
      }
      state.apiMode = "hub";
      hideAppBanner();
      state.demoMode = false;
      updateDemoButtons();
      state.harnesses = (Array.isArray(result.harnesses) ? result.harnesses : [])
        .map((h) => normalizeHarnessRecord(h))
        .filter(Boolean);
      state.hostAgents = {};
      state.contextMeter = createEmptyContextMeter();
      state.sessions = state.harnesses.map((h) => {
        if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
        return buildHubSessionForHarness(h);
      });
      state.aclRules = result.aclRules;
      setConnStatus("conn.live", true);
      if (state.harnesses.length > 0) { state.activeSessionId = state.sessions[0].id; await selectHarness(state.harnesses[0].harnessId); }
      refreshSidebar();
      refreshComposer();
      refreshWorkbench();
      renderChatStream(handleGenUiAction);
    } catch (err) {
      state.demoMode = false;
      updateDemoButtons();
      resetLiveState();
      setConnStatus("conn.networkError", false);
      showAppBanner({ severity: "error", title: t("banner.netErrorTitle"), detail: err instanceof Error ? err.message : "", onRetry: () => void loadLiveFleet(), onOpenDemo: () => void enableDemoMode(true) });
    }
  }

  function syncDemoUrlParam(on, stress) {
    if (typeof history === "undefined" || typeof history.replaceState !== "function" || typeof location === "undefined") return;
    try {
      const url = new URL(location.href);
      if (on) { url.searchParams.set("demo", "1"); if (stress) url.searchParams.set("break_ui", "1"); else url.searchParams.delete("break_ui"); }
      else { url.searchParams.delete("demo"); url.searchParams.delete("break_ui"); }
      history.replaceState(null, "", `${url.pathname}${url.search}${url.hash}`);
    } catch { /* ignore */ }
  }

  async function enableDemoMode(on, { stress = state.stressMode } = {}) {
    state.demoMode = on;
    state.stressMode = on ? Boolean(stress) : false;
    syncDemoUrlParam(state.demoMode, state.stressMode);
    updateDemoButtons();
    if (on) {
      hideAppBanner();
      const { createDemoFixtures } = await import("../demo-fixtures.js");
      let fixtures = createDemoFixtures(location.origin, getLocale());
      if (state.stressMode) {
        const { createBreakUiStressFixtures } = await import("../demo-stress.js");
        fixtures = createBreakUiStressFixtures(fixtures);
      }
      cachedDemoTier2 = fixtures.tier2Widget;
      state.harnesses = fixtures.harnesses;
      state.hostAgents = {};
      for (const h of fixtures.harnesses) if (Array.isArray(h.agents)) state.hostAgents[h.harnessId] = h.agents;
      Object.assign(state, {
        approvals: fixtures.approvals,
        selfPrRuns: fixtures.selfPrRuns || [],
        aclRules: fixtures.aclRules,
        sessions: fixtures.sessions,
        activeSessionId: fixtures.sessions[0]?.id || "sess-flagship-01",
        messages: fixtures.messages,
        touchedFiles: fixtures.touchedFiles || [],
        workspaceChanges: null,
        memoryItems: fixtures.memoryItems || [],
        contextMeter: { ...fixtures.contextMeter },
        noemaTopology: fixtures.noemaTopology || null,
        noemaShowAllLoci: false,
        noemaBusy: false,
      });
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
    if (!state.demoMode) await enableDemoMode(true);
    const { runDemoStreamShowcase } = await import("../demo-stream.js");
    await runDemoStreamShowcase({
      onStart: () => { getStickyScroll()?.pinAndScroll({ smooth: false }); getStickyScroll()?.setStreaming(true); },
      onEvent: (frame) => handleStreamPayload(state.selectedHarnessId || "cloud-dev", frame),
      onComplete: (turnId) => {
        getStickyScroll()?.setStreaming(false);
        const msg = state.messages.find((m) => m.id === `turn:${turnId}`);
        if (msg) { msg.streaming = false; msg.state = "TASK_STATE_COMPLETED"; }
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
    state.contextMeter = { ...state.contextMeter, inputTokens: 12_400, outputTokens: 640, cacheReadTokens: 11_800, rolloverRecommended: false, turn: 1 };
    if (cur) cur.contextMeter = { ...state.contextMeter };
    refreshWorkbench();
    appendMessage({ role: "ROLE_AGENT", authorLabel: state.selectedHarnessId || t("chat.assistant"), state: "TASK_STATE_COMPLETED", text: t("pulse.rolloverDone", { session: nextId }), ts: Date.now() });
  }

  async function handleRunFederation(sourceHarnessId, targetHarnessId, prompt) {
    if (!targetHarnessId || !prompt) return;
    const log = $("a2a-sse-log");
    if (log) log.textContent = "";
    if (state.demoMode) { appendSseLog(`${sourceHarnessId} → ${targetHarnessId}: ${prompt}`); appendSseLog(`${targetHarnessId}: completed`); return; }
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
    refreshApprovals,
    refreshWorkspaceChanges,
    triggerOpsControl,
    connectHarnessWebSocket,
    loadLiveFleet,
    enableDemoMode,
    triggerDemoStream,
    handleContextRollover,
    handleRunFederation,
  };
}
