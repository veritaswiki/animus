/**
 * Remote session dispatch (`prompt`/`steer`/`interrupt`/`fork`),
 * Self-PR approval decision, and zero-downtime hot reload action controllers.
 */

import {
  postMeshDispatch,
  postMeshHotReload,
  postMeshSessionAction,
} from "../api.js";
import { t } from "../i18n/index.js";
import { getActiveSession, state } from "../store.js";
import { showAppBanner } from "./feedback.js";
import { formatProviderLabel, getSelectedAgentDescriptor } from "./mesh.js";

export function createMeshActions({
  appendMessage,
  decideApproval,
  refreshWorkbench,
  refreshSidebar,
  onRetryLive,
  onOpenDemo,
}) {
  async function handleSelfPrDecision(run, decision) {
    const challengeId = run?.approvalChallengeId || run?.runId;
    if (!challengeId) return;
    if (state.demoMode) {
      run.stage = decision === "approve" ? "pr_opened" : "rejected";
      const matching = state.approvals.find((a) => a.approvalId === challengeId);
      if (matching) matching.status = decision === "approve" ? "approved" : "rejected";
      refreshWorkbench?.();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("chat.assistant"),
        state: decision === "approve" ? "TASK_STATE_COMPLETED" : "TASK_STATE_REJECTED",
        text: t("demo.approvalRecorded", {
          decision: decision === "approve" ? t("approvals.statusApproved") : t("approvals.statusRejected"),
          id: run.runId,
        }),
        ts: Date.now(),
      });
      return;
    }
    await decideApproval(challengeId, decision, `Self-PR ${run.runId}`);
  }

  async function handleHotReload(run) {
    const hostId = state.selectedHarnessId || "cloud-dev";
    const reason = run
      ? `Apply approved improvement ${run.runId}`
      : "Zero-downtime configuration reload";

    if (state.demoMode) {
      if (run) run.stage = "hot_reloaded";
      refreshWorkbench?.();
      appendMessage({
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
              badges: ["config", "rules", "memory", "0-downtime"],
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
      const errText = data.detail || data.error?.message || t("banner.hotReloadFailed", { status });
      if (status >= 500) {
        showAppBanner({
          severity: "error",
          title: t("banner.hotReloadFailed", { status }),
          detail: errText,
          onRetry: onRetryLive,
          onOpenDemo,
        });
      }
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: hostId,
        state: "TASK_STATE_FAILED",
        text: errText,
        ts: Date.now(),
      });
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

  async function executeMeshAction(action, promptText = "") {
    const hostId = state.selectedHarnessId || (state.demoMode ? "cloud-dev" : "");
    if (!hostId) {
      showAppBanner({
        severity: "warn",
        title: t("banner.noHostTitle"),
        detail: t("banner.noHostDetail"),
        onRetry: onRetryLive,
        onOpenDemo,
      });
      return;
    }

    const agent = getSelectedAgentDescriptor();
    const provider = agent?.provider || state.selectedProvider || "antigravity";
    const agentId = agent?.agentId || `${hostId}:${provider}`;
    const sessionId = state.activeSessionId || "sess-mesh-001";
    const trimmedPrompt = promptText.trim();
    if ((action === "prompt" || action === "steer") && !trimmedPrompt) {
      return;
    }

    appendMessage({
      role: "ROLE_USER",
      authorLabel: t("chat.operator"),
      text: trimmedPrompt || `[${action}] ${formatProviderLabel(provider)}`,
      ts: Date.now(),
    });

    if (state.demoMode) {
      const nextSess = action === "fork" ? `${sessionId}-fork` : sessionId;
      if (action === "fork") {
        const cur = getActiveSession();
        const forked = {
          id: nextSess,
          title: `${cur?.title || sessionId} (fork)`,
          hostId,
          channel: cur?.channel || "dev",
          branch: `${cur?.branch || "main"}-fork`,
          status: "ok",
          updatedAt: Date.now(),
          messages: [...state.messages],
          touchedFiles: [...state.touchedFiles],
          memoryItems: [...state.memoryItems],
          contextMeter: { ...state.contextMeter },
        };
        state.sessions.unshift(forked);
        state.activeSessionId = nextSess;
        refreshSidebar?.();
      }
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: `${formatProviderLabel(provider)} · ${hostId}`,
        state: "TASK_STATE_COMPLETED",
        thinking: {
          status: "summarized",
          summary: trimmedPrompt
            ? `Analyzed request for ${formatProviderLabel(provider)} on ${hostId}.`
            : `Verified ${action} directive on ${hostId}.`,
          durationMs: 620,
          text: `Inspecting workspace state on ${hostId} (${provider}) and preparing structured response.`,
        },
        text: trimmedPrompt
          ? `**${formatProviderLabel(provider)}** (${hostId}) received your ${action}:\n\n> ${trimmedPrompt}\n\nReady to continue or run targeted checks.`
          : t("demo.actionAck", { action, target: `${hostId} · ${formatProviderLabel(provider)}` }),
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
      const errText =
        res.data.detail || res.data.error?.message || t("banner.actionFailed", { status: res.status });
      if (res.status >= 500) {
        showAppBanner({
          severity: "error",
          title: t("banner.actionFailed", { status: res.status }),
          detail: errText,
          onRetry: onRetryLive,
          onOpenDemo,
        });
      }
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: `${formatProviderLabel(provider)} · ${hostId}`,
        state: "TASK_STATE_FAILED",
        text: errText,
        ts: Date.now(),
      });
      return;
    }

    const out = res.data;
    if (out.sessionId) {
      state.activeSessionId = out.sessionId;
    }
    if (out.reply) {
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: `${formatProviderLabel(out.provider || provider)} · ${out.hostId || hostId}`,
        state: "TASK_STATE_COMPLETED",
        text: out.reply,
        ts: Date.now(),
      });
    }
    if (Array.isArray(out.genuiCards)) {
      for (const card of out.genuiCards) {
        appendMessage({
          role: "ROLE_AGENT",
          authorLabel: `${formatProviderLabel(out.provider || provider)} · ${out.hostId || hostId}`,
          card,
          ts: Date.now(),
        });
      }
    }
    if (!out.reply && (!Array.isArray(out.genuiCards) || out.genuiCards.length === 0)) {
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: `${formatProviderLabel(out.provider || provider)} · ${out.hostId || hostId}`,
        state: "TASK_STATE_COMPLETED",
        text: t("demo.actionAck", { action, target: out.agentId || agentId }),
        ts: Date.now(),
      });
    }
  }

  return { handleSelfPrDecision, handleHotReload, executeMeshAction };
}
