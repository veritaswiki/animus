/**
 * Inspector views: Guarded Approvals, signed AgentCard inspector, Cross-Harness ACL,
 * and mobile/tab navigation controls.
 */

import { renderDiffPreview } from "../genui.js";
import { $, state } from "../store.js";
import { renderSelfPrCard } from "./self-pr.js";

export function applyInspectorTab(tab) {
  state.inspectorTab = tab;
  $("ins-tab-approvals")?.classList.toggle("active", tab === "approvals");
  $("ins-tab-noema")?.classList.toggle("active", tab === "noema");
  $("ins-tab-a2a")?.classList.toggle("active", tab === "a2a");
  $("inspector-approvals")?.classList.toggle("hidden", tab !== "approvals");
  $("inspector-noema")?.classList.toggle("hidden", tab !== "noema");
  $("inspector-a2a")?.classList.toggle("hidden", tab !== "a2a");
}

export function applyMobileView(view) {
  state.mobileView = view;
  document.querySelectorAll(".mobile-nav-btn").forEach((b) => {
    b.classList.toggle("active", b.dataset.mobileView === view);
  });
  $("pane-fleet")?.classList.toggle("mobile-active", view === "fleet");
  $("pane-chat")?.classList.toggle("mobile-active", view === "chat");
  const isInspector = view === "approvals" || view === "noema" || view === "a2a";
  $("pane-inspector")?.classList.toggle("mobile-active", isInspector);
  if (isInspector) {
    applyInspectorTab(view);
  }
}

export function renderApprovals(onDecideApproval, selfPrHandlers = {}) {
  const list = $("inspector-challenge-list") || $("inspector-approvals");
  const selfPrBox = $("inspector-self-pr-list");
  if (!list) return;
  list.textContent = "";

  if (selfPrBox) {
    selfPrBox.textContent = "";
    for (const run of state.selfPrRuns || []) {
      selfPrBox.appendChild(renderSelfPrCard(run, selfPrHandlers));
    }
  }

  const pendingApprovals = state.approvals.filter((a) => a.status === "pending");
  const pendingSelfPr = (state.selfPrRuns || []).filter((r) => r.stage === "awaiting_approval");
  const countEl = $("approval-count");
  if (countEl) countEl.textContent = String(pendingApprovals.length + pendingSelfPr.length);

  if (state.approvals.length === 0 && (state.selfPrRuns || []).length === 0) {
    const empty = document.createElement("div");
    empty.className = "card muted";
    empty.textContent =
      "No pending approvals. Guarded Diff & Self-PR approval challenges appear here for one-tap Ed25519 attestation.";
    list.appendChild(empty);
    return;
  }

  for (const item of state.approvals) {
    const card = document.createElement("article");
    card.className = "card";

    const head = document.createElement("div");
    head.className = "harness-top";
    const title = document.createElement("strong");
    title.textContent = item.action;
    const ch = document.createElement("span");
    ch.className = `pill ${item.channel === "dev" ? "pill-dev" : "pill-stable"}`;
    ch.textContent = `${item.channel.toUpperCase()} · ${item.status}`;
    head.append(title, ch);
    card.appendChild(head);

    const summary = document.createElement("div");
    summary.className = "muted";
    summary.textContent = item.challenge?.summary || item.action;
    card.appendChild(summary);

    const sha = document.createElement("div");
    sha.className = "mono muted";
    sha.textContent = `diffSha256: ${String(item.diffSha256 || "").slice(0, 24)}…`;
    card.appendChild(sha);

    if (item.challenge?.diffPreview) {
      card.appendChild(renderDiffPreview(item.challenge.diffPreview));
    }

    if (item.status === "pending") {
      const reasonInput = document.createElement("input");
      reasonInput.className = "input";
      reasonInput.placeholder = "Optional note / rejection reason...";
      card.appendChild(reasonInput);

      const bar = document.createElement("div");
      bar.className = "action-bar";
      const approveBtn = document.createElement("button");
      approveBtn.type = "button";
      approveBtn.className = "btn btn-primary btn-sm";
      approveBtn.textContent = "Approve & Sign Attestation";
      approveBtn.addEventListener("click", () =>
        onDecideApproval(item.approvalId, "approve", reasonInput.value),
      );

      const rejectBtn = document.createElement("button");
      rejectBtn.type = "button";
      rejectBtn.className = "btn btn-danger btn-sm";
      rejectBtn.textContent = "Reject";
      rejectBtn.addEventListener("click", () =>
        onDecideApproval(item.approvalId, "reject", reasonInput.value),
      );
      bar.append(approveBtn, rejectBtn);
      card.appendChild(bar);
    }

    list.appendChild(card);
  }
}

export function renderAgentCardInspector() {
  const box = $("agent-card-view");
  if (!box) return;
  box.textContent = "";
  const h = state.harnesses.find((x) => x.harnessId === state.selectedHarnessId);
  if (!h || !h.agentCard) {
    box.textContent = "No signed AgentCard cached for the selected harness yet.";
    return;
  }
  const badges = document.createElement("div");
  badges.className = "badge-row";
  const sigCount = h.agentCard.signatures?.length ?? 0;
  const sigPill = document.createElement("span");
  sigPill.className = `pill ${sigCount > 0 ? "pill-ok" : "pill-warn"}`;
  sigPill.textContent = sigCount > 0 ? `JWS Signed (${sigCount})` : "Unsigned";
  const protoPill = document.createElement("span");
  protoPill.className = "pill pill-info";
  protoPill.textContent = `A2A ${h.agentCard.supportedInterfaces?.[0]?.protocolVersion || "1.0"}`;
  badges.append(sigPill, protoPill);
  box.appendChild(badges);

  const pre = document.createElement("pre");
  pre.className = "code-pre inspector-card-pre";
  pre.textContent = JSON.stringify(h.agentCard, null, 2);
  box.appendChild(pre);
}

export function renderAclList() {
  const box = $("acl-list");
  if (!box) return;
  box.textContent = "";
  if (state.aclRules.length === 0) {
    const m = document.createElement("div");
    m.className = "muted";
    m.textContent = "No cross-harness peer ACL rules configured (default deny).";
    box.appendChild(m);
    return;
  }
  for (const r of state.aclRules) {
    const row = document.createElement("div");
    row.className = "sse-entry";
    row.textContent = `${r.callerHarnessId} → ${r.targetHarnessId} · skills: [${(r.allowedSkills || []).join(", ")}]`;
    box.appendChild(row);
  }
}
