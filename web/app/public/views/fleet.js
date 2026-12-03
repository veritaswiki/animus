/**
 * Fleet Overview, A2A source/target selectors, and topbar connection pill views.
 */

import { $, state } from "../store.js";
import { formatProviderLabel, getHostAgents } from "./mesh.js";

export function setConnStatus(label, online) {
  const pill = $("conn-pill");
  if (!pill) return;
  pill.textContent = "";
  const dot = document.createElement("span");
  dot.className = `dot ${online ? "online" : "offline"}`;
  const txt = document.createElement("span");
  txt.textContent = label;
  pill.append(dot, txt);
}

export function populateA2aSelectors() {
  const src = $("a2a-source");
  const tgt = $("a2a-target");
  if (!src || !tgt) return;
  const prevSrc = src.value;
  const prevTgt = tgt.value;
  src.textContent = "";
  tgt.textContent = "";
  for (const h of state.harnesses) {
    const o1 = document.createElement("option");
    o1.value = h.harnessId;
    o1.textContent = `${h.harnessId} (${h.channel})`;
    src.appendChild(o1);

    const o2 = document.createElement("option");
    o2.value = h.harnessId;
    o2.textContent = `${h.harnessId} (${h.channel})`;
    tgt.appendChild(o2);
  }
  if (prevSrc) src.value = prevSrc;
  if (prevTgt) tgt.value = prevTgt;
  else if (state.harnesses.length > 1) tgt.value = state.harnesses[1].harnessId;
}

export function renderFleet({
  onSelectHarness,
  onSelectAgent,
  onTriggerOps,
  onMobileOpenChat,
}) {
  const container = $("fleet-list");
  if (!container) return;
  container.textContent = "";
  const filtered = state.harnesses.filter(
    (h) => state.channelFilter === "all" || h.channel === state.channelFilter,
  );
  if (filtered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "card muted";
    empty.textContent = state.demoMode
      ? "No harnesses match this channel filter."
      : "No enrolled harnesses yet. Click '+ Pair' to generate a 5-min enrollment token, or click 'Demo Preview'.";
    container.appendChild(empty);
    populateA2aSelectors();
    return;
  }

  for (const h of filtered) {
    const card = document.createElement("article");
    card.className = `harness-card ${state.selectedHarnessId === h.harnessId ? "selected" : ""}`;
    card.addEventListener("click", (ev) => {
      if (ev.target.closest("button")) return;
      onSelectHarness(h.harnessId);
      if (window.innerWidth <= 768) onMobileOpenChat();
    });

    const top = document.createElement("div");
    top.className = "harness-top";
    const nameEl = document.createElement("div");
    nameEl.className = "harness-name";
    const dot = document.createElement("span");
    dot.className = `dot ${h.status === "online" ? "online" : "offline"}`;
    const label = document.createElement("span");
    label.textContent = h.displayName || h.harnessId;
    nameEl.append(dot, label);

    const chBadge = document.createElement("span");
    chBadge.className = `pill ${h.channel === "dev" ? "pill-dev" : "pill-stable"}`;
    chBadge.textContent = h.channel.toUpperCase();
    top.append(nameEl, chBadge);
    card.appendChild(top);

    const meta = document.createElement("div");
    meta.className = "harness-meta";
    const idCode = document.createElement("code");
    idCode.className = "mono";
    idCode.textContent = h.harnessId;
    const hb = document.createElement("span");
    hb.textContent = h.lastSeenAt
      ? `seen ${Math.max(1, Math.round((Date.now() - h.lastSeenAt) / 1000))}s ago`
      : "never connected";
    const rev = document.createElement("span");
    const rr = h.health?.revertRate;
    rev.textContent = rr !== undefined ? `revert ${(rr * 100).toFixed(1)}%` : "revert n/a";
    meta.append(idCode, hb, rev);
    card.appendChild(meta);

    const ctxPct = Math.round((h.health?.contextUtilization ?? 0) * 100);
    const cachePct = Math.round((h.health?.cacheHitRatio ?? 0) * 100);
    const meter = document.createElement("div");
    meter.className = "meter-row";
    const ml = document.createElement("div");
    ml.className = "meter-label";
    const l1 = document.createElement("span");
    l1.textContent = `Context ${ctxPct}% · Cache ${cachePct}%`;
    const l2 = document.createElement("span");
    l2.textContent = h.health?.acpPoolReady ? "ACP Ready" : "ACP Idle";
    ml.append(l1, l2);
    const track = document.createElement("div");
    track.className = "meter-track";
    const fill = document.createElement("div");
    fill.className = "meter-fill";
    fill.style.width = `${Math.min(100, Math.max(4, ctxPct))}%`;
    track.appendChild(fill);
    meter.append(ml, track);
    card.appendChild(meter);

    // Discovered ACP Agent pills on this host (single-tap jump to host + agent)
    const agents = getHostAgents(h.harnessId);
    if (agents.length > 0) {
      const agentsRow = document.createElement("div");
      agentsRow.className = "fleet-agent-pills";
      for (const ag of agents) {
        const pill = document.createElement("button");
        pill.type = "button";
        const isCurrent =
          state.selectedHarnessId === h.harnessId && state.selectedAgentId === ag.agentId;
        pill.className = `agent-pill agent-pill-xs ${isCurrent ? "active" : ""} status-${ag.status || "ready"}`;
        const aDot = document.createElement("span");
        aDot.className = `dot ${ag.available && ag.status !== "offline" ? "online" : "offline"}`;
        const aName = document.createElement("span");
        aName.textContent = formatProviderLabel(ag.provider);
        pill.append(aDot, aName);
        pill.addEventListener("click", (ev) => {
          ev.stopPropagation();
          onSelectAgent?.(h.harnessId, ag);
          if (window.innerWidth <= 768) onMobileOpenChat();
        });
        agentsRow.appendChild(pill);
      }
      card.appendChild(agentsRow);
    }

    const ops = document.createElement("div");
    ops.className = "ops-grid";
    for (const [op, txt, cls] of [
      ["ops.status", "Status", ""],
      ["ops.deploy", "Deploy", "btn-accent-outline"],
      ["ops.restart", "Restart", ""],
      ["ops.rollback", "Rollback", "btn-danger"],
    ]) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `btn btn-sm ${cls}`;
      btn.textContent = txt;
      btn.addEventListener("click", () => onTriggerOps(h, op));
      ops.appendChild(btn);
    }
    card.appendChild(ops);
    container.appendChild(card);
  }

  populateA2aSelectors();
}
