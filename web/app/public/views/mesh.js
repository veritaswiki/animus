/**
 * Multi-Host & Multi-ACP Agent Mesh Target Bar view (`web/app/public/views/mesh.js`).
 *
 * Single-thumb mobile (390px) & desktop host switcher + ACP agent pill selector
 * (`Antigravity` / `Claude Code` / `Codex` / `Pi` / `OpenCode`) + interactive capability sync.
 */

import { $, state } from "../store.js";

const PROVIDER_LABELS = Object.freeze({
  antigravity: "Antigravity",
  "claude-code": "Claude Code",
  codex: "Codex",
  pi: "Pi",
  opencode: "OpenCode",
  custom: "Custom ACP",
});

export function formatProviderLabel(provider) {
  return PROVIDER_LABELS[provider] || provider || "ACP";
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

export function renderMeshTargetBar({ onSelectHost, onSelectAgent }) {
  const hostSelect = $("mesh-host-select");
  const pillsBox = $("mesh-agent-pills");
  const forkBtn = $("mesh-action-fork");
  const steerBtn = $("mesh-action-steer");

  if (hostSelect) {
    hostSelect.textContent = "";
    if (state.harnesses.length === 0) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "No connected hosts";
      hostSelect.appendChild(opt);
    } else {
      for (const h of state.harnesses) {
        const opt = document.createElement("option");
        opt.value = h.harnessId;
        const count = getHostAgents(h.harnessId).length;
        opt.textContent = `${h.displayName || h.harnessId} · ${h.channel.toUpperCase()} (${count} ACP)`;
        hostSelect.appendChild(opt);
      }
      if (state.selectedHarnessId) {
        hostSelect.value = state.selectedHarnessId;
      }
    }
    hostSelect.onchange = () => {
      if (hostSelect.value) onSelectHost?.(hostSelect.value);
    };
  }

  if (!pillsBox) return;
  pillsBox.textContent = "";
  const agents = getHostAgents(state.selectedHarnessId);
  const selected = getSelectedAgentDescriptor();
  if (selected && state.selectedAgentId !== selected.agentId) {
    state.selectedAgentId = selected.agentId;
    state.selectedProvider = selected.provider;
  }

  if (agents.length === 0) {
    const empty = document.createElement("span");
    empty.className = "muted";
    empty.textContent = state.selectedHarnessId
      ? "No ACP agents reported on this host yet (defaults to Antigravity)."
      : "Pair or select a connected host to inspect its ACP agents.";
    pillsBox.appendChild(empty);
  } else {
    for (const agent of agents) {
      const btn = document.createElement("button");
      btn.type = "button";
      const isSelected = selected?.agentId === agent.agentId;
      btn.className = `agent-pill ${isSelected ? "active" : ""} status-${agent.status || "ready"}`;
      btn.dataset.agentId = agent.agentId;
      btn.dataset.provider = agent.provider;

      const dot = document.createElement("span");
      dot.className = `dot ${agent.available && agent.status !== "offline" ? "online" : "offline"}`;
      const name = document.createElement("span");
      name.textContent = formatProviderLabel(agent.provider);
      btn.append(dot, name);

      if (agent.activeSessions > 0) {
        const badge = document.createElement("span");
        badge.className = "agent-sess-badge tabular";
        badge.textContent = String(agent.activeSessions);
        btn.appendChild(badge);
      }

      btn.addEventListener("click", () => {
        state.selectedAgentId = agent.agentId;
        state.selectedProvider = agent.provider;
        onSelectAgent?.(agent);
        renderMeshTargetBar({ onSelectHost, onSelectAgent });
      });
      pillsBox.appendChild(btn);
    }
  }

  // Reflect selected agent capabilities on interactive control buttons
  if (forkBtn) {
    const canFork = selected ? selected.capabilities?.forkSession !== false : true;
    forkBtn.disabled = !canFork;
    forkBtn.title = canFork
      ? "Fork active remote agent session"
      : `${formatProviderLabel(selected?.provider)} does not support session fork`;
  }
  if (steerBtn) {
    const canSteer = selected ? selected.capabilities?.interactiveSteer !== false : true;
    steerBtn.disabled = !canSteer;
    steerBtn.title = canSteer
      ? "Switch composer to mid-turn Steer mode"
      : `${formatProviderLabel(selected?.provider)} does not support interactive steer`;
    if (!canSteer && state.composerMode === "steer") {
      state.composerMode = "prompt";
      const promptBtn = $("mesh-action-prompt");
      promptBtn?.classList.add("active");
      promptBtn?.setAttribute("aria-pressed", "true");
      steerBtn.classList.remove("active");
      steerBtn.setAttribute("aria-pressed", "false");
      const input = $("chat-input");
      if (input) input.placeholder = "Send prompt to selected remote ACP agent...";
    }
  }
}
