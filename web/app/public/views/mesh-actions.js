// Live turn lifecycle: 0ms answering feedback, 200ms stopwatch, Stop cancel, retry & hot reload.
import {
  createRemoteSession,
  LONG_TASK_TIMEOUT_MS,
  postMeshDispatch,
  postMeshHotReload,
  postMeshSessionAction,
  postSessionCancel,
  postSessionPrompt,
} from "../api.js";
import { syncComposerSendState, updateTopbarContext } from "../controllers/layout.js";
import { t } from "../i18n/index.js";
import { deriveSessionTitle, getActiveSession, state, syncActiveSessionSnapshot } from "../store.js";
import { updateActiveRunTimers } from "./chat.js";
import { showAppBanner } from "./feedback.js";
import { formatProviderLabel, getSelectedAgentDescriptor } from "./mesh.js";

const STOPWATCH_TICK_MS = 200;

export function createMeshActions({
  appendMessage,
  decideApproval,
  refreshWorkbench,
  refreshSidebar,
  refreshWorkspaceChanges,
  refreshApprovals,
  getStickyScroll,
  onRetryLive,
  onOpenDemo,
}) {
  let stopwatchHandle = null;
  const stopStopwatch = () => {
    if (stopwatchHandle !== null) { clearInterval(stopwatchHandle); stopwatchHandle = null; }
  };
  const startStopwatch = () => {
    stopStopwatch();
    stopwatchHandle = setInterval(() => {
      if (!state.activeRun) { stopStopwatch(); return; }
      updateActiveRunTimers(Date.now());
    }, STOPWATCH_TICK_MS);
  };

  function finishActiveRun(run, session, nextStatus = "ok") {
    stopStopwatch();
    if (state.activeRun?.turnId === run.turnId) state.activeRun = null;
    if (session) {
      session.status = nextStatus;
      session.updatedAt = Date.now();
      delete session.runStartedAt;
    }
    getStickyScroll?.()?.setStreaming(false);
    syncComposerSendState();
    refreshSidebar?.();
    updateTopbarContext();
  }

  function maybeAutoTitleSession(session, promptText) {
    if (!session || !promptText) return;
    const isDefault = !session.title || session.title === t("sidebar.newSession") || session.title === session.hostId || session.autoTitlePending === true;
    if (!isDefault || (state.messages || []).some((m) => m.role === "ROLE_USER")) return;
    const derived = deriveSessionTitle(promptText);
    if (derived) { session.title = derived; session.autoTitlePending = false; updateTopbarContext(); }
  }

  async function stopActiveRun() {
    const run = state.activeRun;
    if (!run) return;
    run.canceled = true;
    try { run.abortController?.abort(); } catch { /* ignore */ }
    const sess = state.sessions.find((s) => s.id === run.sessionId) || getActiveSession();
    const existing = state.messages.find((m) => m.id === `turn:${run.turnId}`);
    appendMessage({
      turnId: run.turnId,
      role: "ROLE_AGENT",
      authorLabel: existing?.authorLabel || `${formatProviderLabel(run.provider)} · ${run.hostId}`,
      streaming: false,
      state: "TASK_STATE_CANCELED",
      runDurationMs: Math.max(0, Date.now() - run.startedAt),
      text: existing?.text || t("run.stoppedByUser"),
      ts: existing?.ts || run.startedAt,
    });
    finishActiveRun(run, sess, "ok");
    if (state.demoMode) return;
    if (state.apiMode === "daemon") {
      await postSessionCancel(run.sessionId);
    } else if (run.hostId) {
      await Promise.allSettled([
        postSessionCancel(run.sessionId),
        postMeshSessionAction(run.hostId, run.sessionId, "cancel", { targetProvider: run.provider }),
      ]);
    }
  }

  async function handleSelfPrDecision(run, decision) {
    const id = run?.approvalChallengeId || run?.runId;
    if (!id) return;
    if (state.demoMode) {
      run.stage = decision === "approve" ? "pr_opened" : "rejected";
      const match = state.approvals.find((a) => a.approvalId === id);
      if (match) match.status = decision === "approve" ? "approved" : "rejected";
      refreshWorkbench?.();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("chat.assistant"),
        state: decision === "approve" ? "TASK_STATE_COMPLETED" : "TASK_STATE_REJECTED",
        text: t("demo.approvalRecorded", { decision: decision === "approve" ? t("approvals.statusApproved") : t("approvals.statusRejected"), id: run.runId }),
        ts: Date.now(),
      });
      return;
    }
    await decideApproval(id, decision, `Self-PR ${run.runId}`);
  }

  async function handleHotReload(run) {
    const hostId = state.selectedHarnessId || "cloud-dev";
    if (state.demoMode) {
      if (run) run.stage = "hot_reloaded";
      refreshWorkbench?.();
      const { buildDemoHotReloadMessage } = await import("../demo-fixtures.js");
      appendMessage(buildDemoHotReloadMessage(hostId, t));
      return;
    }
    const { ok, status, data } = await postMeshHotReload(hostId, {
      reason: run ? `Apply approved improvement ${run.runId}` : "Zero-downtime configuration reload",
      reloadConfig: true,
      reloadHarness: true,
      reloadMemory: true,
    });
    if (!ok) {
      const errText = data.detail || data.error?.message || t("banner.hotReloadFailed", { status });
      if (status >= 500) showAppBanner({ severity: "error", title: t("banner.hotReloadFailed", { status }), detail: errText, onRetry: onRetryLive, onOpenDemo });
      appendMessage({ role: "ROLE_AGENT", authorLabel: hostId, state: "TASK_STATE_FAILED", errorDetail: errText, ts: Date.now() });
      return;
    }
    if (run) run.stage = "hot_reloaded";
    refreshWorkbench?.();
    appendMessage({
      role: "ROLE_AGENT",
      authorLabel: hostId,
      state: "TASK_STATE_COMPLETED",
      text: `${t("demo.hotReloadTitle")} (#${data.generation ?? "?"}) · ${(data.reloadedComponents || []).join(", ")}`,
      ts: Date.now(),
    });
  }

  async function executeMeshAction(action, promptText = "", opts = {}) {
    if (action === "interrupt" || action === "cancel") return stopActiveRun();
    const hostId = state.selectedHarnessId || (state.demoMode ? "cloud-dev" : "");
    if (!hostId) {
      showAppBanner({ severity: "warn", title: t("banner.noHostTitle"), detail: t("banner.noHostDetail"), onRetry: onRetryLive, onOpenDemo });
      return;
    }

    const agent = getSelectedAgentDescriptor();
    const provider = agent?.provider || state.selectedProvider || "antigravity";
    const agentId = agent?.agentId || `${hostId}:${provider}`;
    const activeSess = getActiveSession();
    let sessionId = state.activeSessionId || activeSess?.id || `sess-${Date.now().toString(36)}`;
    const trimmedPrompt = promptText.trim();
    if ((action === "prompt" || action === "steer") && !trimmedPrompt) return;

    maybeAutoTitleSession(activeSess, trimmedPrompt);
    const now = Date.now();
    const authorLabel = `${formatProviderLabel(provider)} · ${hostId}`;
    const suffix = typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
      ? crypto.randomUUID().slice(0, 8)
      : now.toString(36);
    const turnId = `live-${now.toString(36)}-${suffix}`;

    if (!opts.skipUserAppend) {
      appendMessage({ role: "ROLE_USER", authorLabel: t("chat.operator"), text: trimmedPrompt || `[${action}] ${formatProviderLabel(provider)}`, ts: now });
    }

    const abortController = typeof AbortController !== "undefined" ? new AbortController() : null;
    const run = { turnId, sessionId, hostId, provider, startedAt: now, phase: "connecting", abortController, canceled: false };
    state.activeRun = run;
    if (activeSess) { activeSess.status = "running"; activeSess.runStartedAt = now; activeSess.updatedAt = now; }
    getStickyScroll?.()?.setStreaming(true);
    syncComposerSendState();
    refreshSidebar?.();

    appendMessage({
      turnId,
      role: "ROLE_AGENT",
      authorLabel,
      streaming: true,
      phase: "connecting",
      state: "TASK_STATE_WORKING",
      runStartedAt: now,
      retryPrompt: trimmedPrompt,
      ts: now,
    });
    startStopwatch();

    if (state.demoMode) {
      if (action === "fork") {
        const nextSess = `${sessionId}-fork`;
        state.sessions.unshift({
          id: nextSess,
          title: t("demo.forkTitle", { title: activeSess?.title || sessionId }),
          hostId,
          channel: activeSess?.channel || "dev",
          branch: `${activeSess?.branch || "main"}-fork`,
          status: "ok",
          updatedAt: Date.now(),
          messages: [...state.messages],
          touchedFiles: [...state.touchedFiles],
          memoryItems: [...state.memoryItems],
          contextMeter: { ...state.contextMeter },
        });
        state.activeSessionId = nextSess;
      }
      const { buildDemoMeshReply } = await import("../demo-fixtures.js");
      const reply = buildDemoMeshReply({ action, hostId, agentLabel: formatProviderLabel(provider), trimmedPrompt, t });
      if (!run.canceled) {
        appendMessage({ ...reply, turnId, streaming: false, runDurationMs: Math.max(200, Date.now() - run.startedAt) });
        finishActiveRun(run, activeSess, "ok");
      }
      return;
    }

    try {
      let res;
      if (state.apiMode === "daemon" && action === "prompt") {
        if (activeSess && !activeSess.remotePersisted) {
          const created = await createRemoteSession({ sessionId, provider, title: activeSess.title });
          const realId = created.ok ? created.data?.sessionId || created.data?.session_id : null;
          if (realId) {
            activeSess.id = realId;
            activeSess.remotePersisted = true;
            state.activeSessionId = realId;
            sessionId = realId;
            run.sessionId = realId;
          }
        }
        run.phase = "thinking";
        updateActiveRunTimers();
        res = await postSessionPrompt(sessionId, { prompt: trimmedPrompt, provider }, { signal: abortController?.signal, timeoutMs: LONG_TASK_TIMEOUT_MS });
      } else {
        run.phase = "thinking";
        updateActiveRunTimers();
        res = action === "prompt"
          ? await postMeshDispatch({ targetHostId: hostId, targetAgentId: agentId, targetProvider: provider, sessionId, action: "prompt", prompt: trimmedPrompt }, { signal: abortController?.signal, timeoutMs: LONG_TASK_TIMEOUT_MS })
          : await postMeshSessionAction(hostId, sessionId, action, { targetAgentId: agentId, targetProvider: provider, ...(trimmedPrompt ? { prompt: trimmedPrompt } : {}) }, { signal: abortController?.signal, timeoutMs: LONG_TASK_TIMEOUT_MS });
      }

      if (run.canceled) return;
      const durationMs = Math.max(0, Date.now() - run.startedAt);
      if (!res.ok) {
        const errText = res.data?.detail || res.data?.error?.message || (typeof res.data?.error === "string" ? res.data.error : "") || t("banner.actionFailed", { status: res.status });
        appendMessage({ turnId, role: "ROLE_AGENT", authorLabel, streaming: false, state: "TASK_STATE_FAILED", runDurationMs: durationMs, errorDetail: errText, retryPrompt: trimmedPrompt, ts: now });
        finishActiveRun(run, activeSess, "error");
        return;
      }

      const out = res.data || {};
      if (out.sessionId && activeSess) { activeSess.id = out.sessionId; state.activeSessionId = out.sessionId; }
      const existing = state.messages.find((m) => m.id === `turn:${turnId}`);
      const finalText = out.reply || out.response || existing?.text || "";
      const finalAuthor = `${formatProviderLabel(out.provider || provider)} · ${out.hostId || hostId}`;
      const hasCards = Array.isArray(out.genuiCards) && out.genuiCards.length > 0;

      appendMessage({
        turnId,
        role: "ROLE_AGENT",
        authorLabel: finalAuthor,
        streaming: false,
        state: "TASK_STATE_COMPLETED",
        runDurationMs: durationMs,
        text: finalText || (hasCards ? "" : t("demo.actionAck", { action, target: out.agentId || agentId })),
        ts: now,
      });
      if (hasCards) {
        for (const card of out.genuiCards) appendMessage({ role: "ROLE_AGENT", authorLabel: finalAuthor, card, ts: Date.now() });
      }
      finishActiveRun(run, activeSess, "ok");
      syncActiveSessionSnapshot();
      void refreshWorkspaceChanges?.(state.activeSessionId);
      void refreshApprovals?.(hostId);
    } catch (err) {
      if (run.canceled || err?.name === "AbortError") {
        if (state.activeRun?.turnId === run.turnId) finishActiveRun(run, activeSess, "ok");
        return;
      }
      appendMessage({
        turnId,
        role: "ROLE_AGENT",
        authorLabel,
        streaming: false,
        state: "TASK_STATE_FAILED",
        runDurationMs: Math.max(0, Date.now() - run.startedAt),
        errorDetail: err instanceof Error && err.message ? err.message : t("banner.netErrorTitle"),
        retryPrompt: trimmedPrompt,
        ts: now,
      });
      finishActiveRun(run, activeSess, "error");
    }
  }

  return { handleSelfPrDecision, handleHotReload, executeMeshAction, stopActiveRun };
}
