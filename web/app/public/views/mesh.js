/**
 * Unified Bottom Composer Dock Controls (`web/app/public/views/mesh.js`):
 * Host selector, honest ACP Agent readiness selector with auto-pick of first ready agent,
 * Prompt/Steer capability sync, and Reasoning Display toggle.
 */

import { t } from "../i18n/index.js";
import { $, state } from "../store.js";

const PROVIDER_LABELS = Object.freeze({
  antigravity: "Antigravity",
  "claude-code": "Claude Code",
  codex: "Codex",
  pi: "Pi",
  opencode: "OpenCode",
  custom: "Custom",
});

export function formatProviderLabel(provider) {
  return PROVIDER_LABELS[provider] || provider || "Antigravity";
}

/**
 * Classifies an agent descriptor's real readiness state honestly from `/api/v1/mesh/hosts`.
 */
export function classifyAgentReadiness(agent) {
  if (!agent || typeof agent !== "object") {
    return { state: "offline", isReady: false, label: t("agent.statusOffline") };
  }
  const rawStatus = String(agent.status || "").toLowerCase();
  const detail = `${agent.readinessReason || ""} ${agent.statusDetail || ""} ${agent.reason || ""} ${agent.version || ""}`.toLowerCase();
  const tags = Array.isArray(agent.tags) ? agent.tags.map((x) => String(x).toLowerCase()) : [];

  if (
    rawStatus === "needs_login" ||
    rawStatus === "auth_required" ||
    rawStatus === "unauthenticated" ||
    rawStatus === "degraded" ||
    agent.authenticated === false ||
    agent.loggedIn === false ||
    tags.includes("needs-login") ||
    tags.includes("needs_login") ||
    /login|sign.?in|auth.?required|unauthenticated/.test(detail)
  ) {
    return { state: "needs_login", isReady: false, label: t("agent.statusNeedsLogin") };
  }

  if (
    rawStatus === "not_installed" ||
    rawStatus === "missing" ||
    agent.installed === false ||
    tags.includes("not-installed") ||
    tags.includes("not_installed") ||
    (agent.available === false && /not.?installed|missing|unavailable|not found/.test(detail))
  ) {
    return { state: "not_installed", isReady: false, label: t("agent.statusNotInstalled") };
  }

  if (rawStatus === "busy") {
    return { state: "busy", isReady: true, label: t("cmd.statusBusy") };
  }

  if (agent.available === false || rawStatus === "offline") {
    return { state: "offline", isReady: false, label: t("agent.statusOffline") };
  }

  return { state: "ready", isReady: true, label: t("agent.statusReady") };
}

/**
 * Selects the best available agent: preserves explicit ready selection, otherwise
 * automatically picks the first genuinely Ready agent on the host.
 */
export function pickDefaultReadyAgent(agents, preferredAgentId = null, preferredProvider = null) {
  if (!Array.isArray(agents) || agents.length === 0) return null;
  const byId = preferredAgentId ? agents.find((a) => a.agentId === preferredAgentId) : null;
  if (byId && classifyAgentReadiness(byId).isReady) return byId;

  const byProvider = preferredProvider
    ? agents.find((a) => a.provider === preferredProvider && classifyAgentReadiness(a).isReady)
    : null;
  if (byProvider) return byProvider;

  const firstReady = agents.find((a) => classifyAgentReadiness(a).isReady);
  if (firstReady) return firstReady;

  return byId || (preferredProvider ? agents.find((a) => a.provider === preferredProvider) : null) || agents[0];
}

export function getHostAgents(hostId) {
  if (!hostId) return [];
  const cached = state.hostAgents[hostId];
  if (Array.isArray(cached) && cached.length > 0) return cached;
  const host = state.harnesses.find((h) => h.harnessId === hostId);
  return Array.isArray(host?.agents) ? host.agents : [];
}

export function getSelectedAgentDescriptor() {
  const agents = getHostAgents(state.selectedHarnessId);
  return pickDefaultReadyAgent(agents, state.selectedAgentId, state.selectedProvider);
}

export function renderComposerThinkingToggle() {
  const btn = $("composer-thinking-btn");
  if (!btn) return;
  const mode = state.preferences.thinkingDisplay || "auto_collapse";
  if (mode === "always_hide") btn.textContent = t("composer.thinkingHide");
  else if (mode === "always_expand") btn.textContent = t("composer.thinkingExpand");
  else btn.textContent = t("composer.thinkingAuto");
  btn.dataset.thinkingMode = mode;
}

export function renderComposerDock({ onSelectHost, onSelectAgent }) {
  const hostSelect = $("mesh-host-select");
  const agentSelect = $("mesh-agent-select");
  const steerBtn = $("mesh-action-steer");

  if (hostSelect) {
    hostSelect.textContent = "";
    if (state.harnesses.length === 0) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = t("composer.noHost");
      hostSelect.appendChild(opt);
      hostSelect.disabled = true;
    } else {
      hostSelect.disabled = false;
      for (const h of state.harnesses) {
        const opt = document.createElement("option");
        opt.value = h.harnessId;
        const hostLabel = h.displayName || h.harnessId;
        opt.textContent = h.channel ? `${h.channel} · ${hostLabel}` : hostLabel;
        hostSelect.appendChild(opt);
      }
      if (state.selectedHarnessId) {
        hostSelect.value = state.selectedHarnessId;
      }
    }
    const syncHostTitle = () => {
      const opt = hostSelect.options?.[hostSelect.selectedIndex];
      hostSelect.title = opt ? opt.textContent : "";
    };
    syncHostTitle();
    hostSelect.onchange = () => {
      syncHostTitle();
      if (hostSelect.value) onSelectHost?.(hostSelect.value);
    };
  }

  const agents = getHostAgents(state.selectedHarnessId);
  const selected = getSelectedAgentDescriptor();
  if (selected && state.selectedAgentId !== selected.agentId) {
    state.selectedAgentId = selected.agentId;
    state.selectedProvider = selected.provider;
  }

  if (agentSelect) {
    agentSelect.textContent = "";
    if (agents.length === 0) {
      const opt = document.createElement("option");
      opt.value = "antigravity";
      opt.textContent = formatProviderLabel("antigravity");
      agentSelect.appendChild(opt);
      agentSelect.disabled = state.harnesses.length === 0;
    } else {
      agentSelect.disabled = false;
      for (const ag of agents) {
        const opt = document.createElement("option");
        opt.value = ag.agentId;
        const readiness = classifyAgentReadiness(ag);
        opt.textContent = `${formatProviderLabel(ag.provider)} · ${readiness.label}`;
        agentSelect.appendChild(opt);
      }
      if (selected) agentSelect.value = selected.agentId;
    }
    const syncAgentTitle = () => {
      const opt = agentSelect.options?.[agentSelect.selectedIndex];
      agentSelect.title = opt ? opt.textContent : "";
    };
    syncAgentTitle();
    agentSelect.onchange = () => {
      syncAgentTitle();
      const chosen = agents.find((a) => a.agentId === agentSelect.value);
      if (chosen) {
        state.selectedAgentId = chosen.agentId;
        state.selectedProvider = chosen.provider;
        onSelectAgent?.(chosen);
        renderComposerDock({ onSelectHost, onSelectAgent });
      }
    };
  }

  if (steerBtn) {
    const canSteer = selected ? selected.capabilities?.interactiveSteer !== false : true;
    steerBtn.disabled = !canSteer;
    steerBtn.title = canSteer
      ? t("composer.modeSteer")
      : t("composer.steerUnsupported", { agent: formatProviderLabel(selected?.provider) });
    if (!canSteer && state.composerMode === "steer") {
      state.composerMode = "prompt";
      const promptBtn = $("mesh-action-prompt");
      promptBtn?.classList.add("active");
      promptBtn?.setAttribute("aria-pressed", "true");
      steerBtn.classList.remove("active");
      steerBtn.setAttribute("aria-pressed", "false");
      const input = $("chat-input");
      if (input) {
        const mobile = typeof window !== "undefined" && window.innerWidth <= 768;
        input.placeholder = mobile
          ? t("composer.placeholderPromptMobile")
          : t("composer.placeholderPrompt");
      }
    }
  }

  renderComposerThinkingToggle();
}
