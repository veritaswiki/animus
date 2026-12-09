import { t } from "../i18n/index.js";
import { $, cleanLabel, state } from "../store.js";

const PROVIDER_LABELS = Object.freeze({
  antigravity: "Antigravity",
  "claude-code": "Claude Code",
  codex: "Codex",
  pi: "Pi",
  opencode: "OpenCode",
  "openai-compat": "OpenAI Compat",
  custom: "Custom",
});

export function formatProviderLabel(provider) {
  return PROVIDER_LABELS[provider] || provider || "Antigravity";
}

export function classifyAgentReadiness(agent) {
  if (!agent || typeof agent !== "object") {
    return { state: "offline", isReady: false, label: t("agent.statusOffline") };
  }
  const rawStatus = String(agent.status || "").toLowerCase();
  const detail = `${agent.readinessReason || ""} ${agent.statusDetail || ""} ${agent.reason || ""} ${agent.version || ""}`.toLowerCase();
  const tags = Array.isArray(agent.tags) ? agent.tags.map((x) => String(x).toLowerCase()) : [];

  if (
    ["needs_login", "auth_required", "unauthenticated", "degraded"].includes(rawStatus) ||
    agent.authenticated === false ||
    agent.loggedIn === false ||
    tags.includes("needs-login") ||
    tags.includes("needs_login") ||
    /login|sign.?in|auth.?required|unauthenticated/.test(detail)
  ) {
    return { state: "needs_login", isReady: false, label: t("agent.statusNeedsLogin") };
  }

  if (
    ["not_installed", "missing"].includes(rawStatus) ||
    agent.installed === false ||
    tags.includes("not-installed") ||
    tags.includes("not_installed") ||
    (agent.available === false && /not.?installed|missing|unavailable|not found/.test(detail))
  ) {
    return { state: "not_installed", isReady: false, label: t("agent.statusNotInstalled") };
  }

  if (rawStatus === "busy") return { state: "busy", isReady: true, label: t("cmd.statusBusy") };
  if (agent.available === false || rawStatus === "offline") {
    return { state: "offline", isReady: false, label: t("agent.statusOffline") };
  }
  return { state: "ready", isReady: true, label: t("agent.statusReady") };
}

export function pickDefaultReadyAgent(agents, preferredAgentId = null, preferredProvider = null) {
  if (!Array.isArray(agents) || agents.length === 0) return null;
  const byId = preferredAgentId ? agents.find((a) => a.agentId === preferredAgentId) : null;
  if (byId && classifyAgentReadiness(byId).isReady) return byId;
  const byProvider = preferredProvider
    ? agents.find((a) => a.provider === preferredProvider && classifyAgentReadiness(a).isReady)
    : null;
  return (
    byProvider ||
    agents.find((a) => classifyAgentReadiness(a).isReady) ||
    byId ||
    (preferredProvider ? agents.find((a) => a.provider === preferredProvider) : null) ||
    agents[0]
  );
}

export function getHostAgents(hostId) {
  if (!hostId) return [];
  const cached = state.hostAgents[hostId];
  if (Array.isArray(cached) && cached.length > 0) return cached;
  const host = state.harnesses.find((h) => h.harnessId === hostId);
  return Array.isArray(host?.agents) ? host.agents : [];
}

export function getSelectedAgentDescriptor() {
  return pickDefaultReadyAgent(getHostAgents(state.selectedHarnessId), state.selectedAgentId, state.selectedProvider);
}

export function renderComposerThinkingToggle() {
  const btn = $("composer-thinking-btn");
  if (!btn) return;
  const mode = state.preferences.thinkingDisplay || "auto_collapse";
  btn.textContent =
    mode === "always_hide"
      ? t("composer.thinkingHide")
      : mode === "always_expand"
        ? t("composer.thinkingExpand")
        : t("composer.thinkingAuto");
  btn.dataset.thinkingMode = mode;
}

export function formatHostOptionLabel(h) {
  const hostLabel = cleanLabel(h?.displayName) || cleanLabel(h?.harnessId) || cleanLabel(h?.hostId);
  if (!hostLabel) return t("composer.noHost");
  return cleanLabel(h?.channel) ? `${h.channel} · ${hostLabel}` : hostLabel;
}

function populateSelect(sel, options, selectedValue, disabled, onChange) {
  if (!sel) return;
  sel.textContent = "";
  sel.disabled = disabled;
  for (const item of options) {
    const opt = document.createElement("option");
    opt.value = item.value;
    opt.textContent = item.label;
    sel.appendChild(opt);
  }
  if (selectedValue) sel.value = selectedValue;
  const syncTitle = () => {
    const opt = sel.options?.[sel.selectedIndex];
    sel.title = opt ? opt.textContent : "";
  };
  syncTitle();
  sel.onchange = () => {
    syncTitle();
    onChange(sel.value);
  };
}

export function renderComposerDock({ onSelectHost, onSelectAgent }) {
  const hostOptions =
    state.harnesses.length === 0
      ? [{ value: "", label: t("composer.noHost") }]
      : state.harnesses.map((h) => ({ value: h.harnessId || h.hostId || "", label: formatHostOptionLabel(h) }));
  populateSelect($("mesh-host-select"), hostOptions, state.selectedHarnessId, state.harnesses.length === 0, (val) => {
    if (val) onSelectHost?.(val);
  });

  const agents = getHostAgents(state.selectedHarnessId);
  const selected = getSelectedAgentDescriptor();
  if (selected && state.selectedAgentId !== selected.agentId) {
    state.selectedAgentId = selected.agentId;
    state.selectedProvider = selected.provider;
  }

  const agentOptions =
    agents.length === 0
      ? [{ value: "antigravity", label: formatProviderLabel("antigravity") }]
      : agents.map((ag) => ({
          value: ag.agentId,
          label: `${formatProviderLabel(ag.provider)} · ${classifyAgentReadiness(ag).label}`,
        }));
  populateSelect($("mesh-agent-select"), agentOptions, selected?.agentId || "", agents.length === 0 && state.harnesses.length === 0, (val) => {
    const chosen = agents.find((a) => a.agentId === val);
    if (chosen) {
      state.selectedAgentId = chosen.agentId;
      state.selectedProvider = chosen.provider;
      onSelectAgent?.(chosen);
      renderComposerDock({ onSelectHost, onSelectAgent });
    }
  });

  const steerBtn = $("mesh-action-steer");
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
        input.placeholder = mobile ? t("composer.placeholderPromptMobile") : t("composer.placeholderPrompt");
      }
    }
  }

  renderComposerThinkingToggle();
}
