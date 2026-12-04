/**
 * Unified Bottom Composer Dock Controls (`web/app/public/views/mesh.js`):
 * Host selector, ACP Agent selector, Prompt/Steer/Fork/Stop capability sync,
 * and quick Reasoning Display toggle.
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

export function getHostAgents(hostId) {
  if (!hostId) return [];
  const cached = state.hostAgents[hostId];
  if (Array.isArray(cached) && cached.length > 0) return cached;
  const host = state.harnesses.find((h) => h.harnessId === hostId);
  return Array.isArray(host?.agents) ? host.agents : [];
}

export function getSelectedAgentDescriptor() {
  const agents = getHostAgents(state.selectedHarnessId);
  if (agents.length === 0) return null;
  return (
    agents.find((a) => a.agentId === state.selectedAgentId) ||
    agents.find((a) => a.provider === state.selectedProvider) ||
    agents[0]
  );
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
  const forkBtn = $("mesh-action-fork");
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
        const suffix =
          ag.status === "busy"
            ? ` · ${t("cmd.statusBusy")}`
            : ag.status === "offline"
              ? ` · ${t("cmd.statusOffline")}`
              : "";
        opt.textContent = `${formatProviderLabel(ag.provider)}${suffix}`;
        agentSelect.appendChild(opt);
      }
      if (selected) agentSelect.value = selected.agentId;
    }
    agentSelect.onchange = () => {
      const chosen = agents.find((a) => a.agentId === agentSelect.value);
      if (chosen) {
        state.selectedAgentId = chosen.agentId;
        state.selectedProvider = chosen.provider;
        onSelectAgent?.(chosen);
        renderComposerDock({ onSelectHost, onSelectAgent });
      }
    };
  }

  if (forkBtn) {
    const canFork = selected ? selected.capabilities?.forkSession !== false : true;
    forkBtn.disabled = !canFork;
    forkBtn.title = canFork
      ? t("composer.actionFork")
      : t("composer.forkUnsupported", { agent: formatProviderLabel(selected?.provider) });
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
