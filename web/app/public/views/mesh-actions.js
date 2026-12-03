/**
 * Remote Mesh dispatch, session control (`prompt`/`steer`/`interrupt`/`fork`),
 * Self-PR Guarded decision, and zero-downtime Hot Reload action controllers.
 */

import {
  postMeshDispatch,
  postMeshHotReload,
  postMeshSessionAction,
} from "../api.js";
import { $, state } from "../store.js";
import { showAppBanner } from "./feedback.js";
import { formatProviderLabel, getSelectedAgentDescriptor } from "./mesh.js";

export function createMeshActions({
  appendMessage,
  decideApproval,
  refreshApprovalsView,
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
      const errText = data.detail || data.error?.message || `Hot reload failed (${status})`;
      if (status >= 500) {
        showAppBanner({
          severity: "error",
          title: `HTTP ${status} — Hot Reload failed`,
          detail: errText,
          onRetry: onRetryLive,
          onOpenDemo,
        });
      }
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: hostId,
        state: "TASK_STATE_FAILED",
        text: errText,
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
    const hostId = state.selectedHarnessId || (state.demoMode ? "cloud-dev" : "");
    if (!hostId) {
      showAppBanner({
        severity: "warn",
        title: "No Host Selected",
        detail: "Pair or select an online host before sending remote Mesh commands.",
        onRetry: onRetryLive,
        onOpenDemo,
      });
      return;
    }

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
      const errText =
        res.data.detail || res.data.error?.message || `Mesh ${action} failed (HTTP ${res.status})`;
      if (res.status >= 500) {
        showAppBanner({
          severity: "error",
          title: `HTTP ${res.status} — Mesh ${action} failed`,
          detail: errText,
          onRetry: onRetryLive,
          onOpenDemo,
        });
      }
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: `${hostId} · ${formatProviderLabel(provider)}`,
        state: "TASK_STATE_FAILED",
        text: errText,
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

  return { handleSelfPrDecision, handleHotReload, executeMeshAction };
}
