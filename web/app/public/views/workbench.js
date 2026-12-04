/**
 * Right 4-Panel Context Workbench (`pulse` | `changes` | `field` | `approvals`).
 *
 * - High signal-to-noise hairline design with whitespace dividers and zero nested card cages.
 * - Changes panel integrates live Git branch & file diffs from `GET /api/v1/workspace/changes`.
 * - Field panel (`views/noema.js`) loads lazily on demand to keep initial boot lean.
 */

import { renderDiffPreview } from "../genui.js";
import { t } from "../i18n/index.js";
import { $, el, getActiveSession, state } from "../store.js";
import { createIcon } from "./icons.js";
import { appendDiffSummary } from "./streaming.js";

let noemaViewPromise = null;
let selfPrModPromise = null;
let lastFieldHandlers = {};

function loadNoemaView() {
  if (!noemaViewPromise) noemaViewPromise = import("./noema.js");
  return noemaViewPromise;
}

function loadSelfPrMod() {
  if (!selfPrModPromise) selfPrModPromise = import("./self-pr.js");
  return selfPrModPromise;
}

function formatCompactCount(n) {
  const num = Number(n) || 0;
  if (num >= 1_000_000) return `${(num / 1_000_000).toFixed(2)}M`;
  if (num >= 1000) return `${(num / 1000).toFixed(1)}k`;
  return num.toLocaleString();
}

function getStandaloneApprovals() {
  const linkedIds = new Set(
    (state.selfPrRuns || []).map((r) => r.approvalChallengeId).filter(Boolean),
  );
  return (state.approvals || []).filter((a) => !linkedIds.has(a.approvalId));
}

export function getPendingApprovalCount() {
  const pendingChallenges = getStandaloneApprovals().filter((a) => a.status === "pending").length;
  const pendingSelfPr = (state.selfPrRuns || []).filter((r) => r.stage === "awaiting_approval").length;
  return pendingChallenges + pendingSelfPr;
}

export function applyWorkbenchTab(tab) {
  const valid = ["pulse", "changes", "field", "approvals"].includes(tab) ? tab : "pulse";
  state.workbenchTab = valid;
  for (const name of ["pulse", "changes", "field", "approvals"]) {
    const tabBtn = $(`wb-tab-${name}`);
    const panel = $(`panel-${name}`);
    const active = name === valid;
    tabBtn?.setAttribute("aria-selected", String(active));
    panel?.classList.toggle("hidden", !active);
  }
  if (valid === "field") {
    void loadNoemaView().then((m) => m.renderNoemaField(lastFieldHandlers));
  }
}

export function renderPulsePanel({ onRollover } = {}) {
  const container = $("panel-pulse");
  if (!container) return;
  container.textContent = "";

  const disconnected = !state.demoMode && state.harnesses.length === 0;
  const m = state.contextMeter || {};
  const usedTokens = Number(m.inputTokens || 0) + Number(m.outputTokens || 0);
  const maxTokens = Math.max(1, Number(m.contextWindowTokens || 200_000));
  const ctxPct = Math.min(100, Math.round((usedTokens / maxTokens) * 100));
  const hasInput = Number(m.inputTokens || 0) > 0;
  const cachePct = hasInput
    ? Math.min(100, (Number(m.cacheReadTokens || 0) / Number(m.inputTokens)) * 100)
    : 0;
  const avgLatencyMs = Number(m.avgLatencyMs || 0);
  const memBytes = Number(m.memoryFrameBytes || 0);
  const memLimit = Math.max(1, Number(m.memoryFrameLimit || 3072));
  const memPct = Math.min(100, Math.round((memBytes / memLimit) * 100));
  const rolloverRecommended = !disconnected && Boolean(m.rolloverRecommended);

  const sec = el("section", "wb-section");
  sec.appendChild(el("h3", "wb-section-title", t("pulse.heading")));

  if (disconnected) {
    sec.appendChild(el("div", "muted", t("pulse.empty")));
    container.appendChild(sec);
  } else {
    const ctxBlock = el("div", "meter-block");
    const ctxTop = el("div", "meter-row-top");
    ctxTop.appendChild(el("span", "muted", t("pulse.contextUsage")));
    ctxTop.appendChild(
      el(
        "span",
        "tabular",
        `${ctxPct}% · ${t("pulse.tokensDetail", {
          used: formatCompactCount(usedTokens),
          total: formatCompactCount(maxTokens),
        })}`,
      ),
    );
    const track = el("div", "meter-track");
    const fill = el("div", `meter-fill${ctxPct >= 88 ? " danger" : ctxPct >= 72 ? " warn" : ""}`);
    fill.style.width = `${ctxPct > 0 ? Math.max(2, ctxPct) : 0}%`;
    track.appendChild(fill);
    ctxBlock.append(ctxTop, track);
    sec.appendChild(ctxBlock);

    const kv = el("div", "kv-list");
    for (const [key, val] of [
      [t("pulse.cacheHit"), hasInput ? `${cachePct.toFixed(1)}%` : "—"],
      [
        t("pulse.turnTokens"),
        t("pulse.inOut", {
          input: formatCompactCount(m.inputTokens || 0),
          output: formatCompactCount(m.outputTokens || 0),
        }),
      ],
      [t("pulse.latency"), avgLatencyMs > 0 ? `${(avgLatencyMs / 1000).toFixed(2)}s` : "—"],
      [
        t("pulse.memoryFrame"),
        `${(memBytes / 1024).toFixed(1)} KB / ${(memLimit / 1024).toFixed(1)} KB (${memPct}%)`,
      ],
    ]) {
      const row = el("div", "kv-row");
      row.appendChild(el("span", "kv-key", key));
      const vEl = el("span", "kv-val tabular", val);
      vEl.title = val;
      row.appendChild(vEl);
      kv.appendChild(row);
    }
    sec.appendChild(kv);
    container.appendChild(sec);
  }

  const rollSec = el("section", `wb-section${rolloverRecommended ? " pulse-rollover-alert" : ""}`);
  const rollHead = el("div", "wb-section-head");
  rollHead.appendChild(el("h3", "wb-section-title", t("pulse.rolloverTitle")));
  if (rolloverRecommended) {
    rollHead.appendChild(el("span", "approval-status pending", t("pulse.rolloverRecommended")));
  }
  rollSec.appendChild(rollHead);
  rollSec.appendChild(el("div", "muted", t("pulse.rolloverDesc")));
  const rollBtn = el(
    "button",
    `btn ${rolloverRecommended ? "btn-primary " : ""}btn-sm`,
    t("pulse.rolloverBtn"),
  );
  rollBtn.type = "button";
  rollBtn.disabled = disconnected || (usedTokens === 0 && !m.turn && !rolloverRecommended);
  rollBtn.addEventListener("click", () => onRollover?.());
  const bar = el("div", "action-bar");
  bar.appendChild(rollBtn);
  rollSec.appendChild(bar);
  container.appendChild(rollSec);
}

function resolveGitStatusClass(code) {
  const c = String(code || "").toUpperCase();
  if (c.startsWith("A") || c.startsWith("?")) return "st-a";
  if (c.startsWith("D")) return "st-d";
  if (c.startsWith("M") || c.startsWith("R")) return "st-m";
  return "";
}

export function renderChangesPanel({ onRefreshChanges } = {}) {
  const container = $("panel-changes");
  if (!container) return;
  container.textContent = "";

  const activeSess = getActiveSession();
  const latestSelfPr = (state.selfPrRuns || [])[0] || null;
  const gitBranch =
    state.workspaceChanges?.branch || activeSess?.branch || latestSelfPr?.worktreeBranch || "main";

  const metaSec = el("section", "wb-section");
  const metaHead = el("div", "wb-section-head");
  metaHead.appendChild(el("h3", "wb-section-title", t("changes.heading")));
  if (!state.demoMode && onRefreshChanges) {
    const refreshBtn = el("button", "btn btn-ghost btn-sm", t("changes.refresh"));
    refreshBtn.type = "button";
    refreshBtn.addEventListener("click", () => onRefreshChanges());
    metaHead.appendChild(refreshBtn);
  }
  metaSec.appendChild(metaHead);

  const kv = el("div", "kv-list");
  const branchRow = el("div", "kv-row");
  branchRow.appendChild(el("span", "kv-key", t("changes.branch")));
  const branchVal = el("span", "kv-val mono", gitBranch);
  branchVal.title = gitBranch;
  branchRow.appendChild(branchVal);
  kv.appendChild(branchRow);

  if (latestSelfPr?.prNumber) {
    const prRow = el("div", "kv-row");
    prRow.appendChild(el("span", "kv-key", t("changes.pullRequest")));
    const link = document.createElement("a");
    link.className = "kv-val";
    link.href = latestSelfPr.prUrl || "#";
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.textContent = `PR #${latestSelfPr.prNumber}`;
    prRow.appendChild(link);
    kv.appendChild(prRow);
  }
  metaSec.appendChild(kv);
  container.appendChild(metaSec);

  if (state.selectedToolStep) {
    const step = state.selectedToolStep;
    const stepSec = el("section", "wb-section");
    stepSec.appendChild(el("h3", "wb-section-title", t("changes.selectedStep")));
    stepSec.appendChild(el("div", "", step.title || step.step_id));
    if (step.target) stepSec.appendChild(el("div", "mono muted", step.target));
    if (step.diff_summary || step.diffSummary) {
      const diffEl = el("div", "mono tabular");
      appendDiffSummary(diffEl, step.diff_summary || step.diffSummary);
      stepSec.appendChild(diffEl);
    }
    container.appendChild(stepSec);
  }

  const filesSec = el("section", "wb-section");
  const files = state.touchedFiles || [];
  filesSec.appendChild(
    el("h3", "wb-section-title tabular", t("changes.touchedFiles", { count: files.length })),
  );

  if (files.length === 0) {
    filesSec.appendChild(el("div", "muted", t("changes.emptyFiles")));
  } else {
    for (const file of files) {
      const row = el("div", "file-row");
      const btn = el("button", "file-row-btn");
      btn.type = "button";
      btn.setAttribute("aria-expanded", String(Boolean(file.expanded)));

      const left = el("span", "file-row-left");
      left.appendChild(createIcon(file.expanded ? "chevronDown" : "chevronRight", 13));
      if (file.status) {
        left.appendChild(
          el("span", `file-git-code ${resolveGitStatusClass(file.status)}`.trim(), file.status),
        );
      }
      const pathEl = el("span", "file-path", file.path);
      pathEl.title = file.path;
      left.appendChild(pathEl);
      const counts = el("span", "diff-counts tabular");
      counts.appendChild(el("span", "diff-add-num", `+${file.additions ?? 0}`));
      counts.appendChild(el("span", "diff-del-num", `-${file.deletions ?? 0}`));
      btn.append(left, counts);

      btn.addEventListener("click", () => {
        file.expanded = !file.expanded;
        renderChangesPanel({ onRefreshChanges });
      });
      row.appendChild(btn);

      if (file.expanded && file.diff) {
        row.appendChild(renderDiffPreview(file.diff));
      }
      filesSec.appendChild(row);
    }
  }
  container.appendChild(filesSec);

  if (latestSelfPr?.verificationLayers?.length) {
    const gateSec = el("section", "wb-section");
    gateSec.appendChild(el("h3", "wb-section-title", t("changes.gatesHeading")));
    const list = el("div", "gate-list");
    for (const g of latestSelfPr.verificationLayers) {
      const row = el("div", "gate-row");
      const left = el("div", "gate-row-left");
      left.appendChild(el("span", `status-dot ${g.passed ? "ok" : "danger"}`));
      left.appendChild(el("span", "truncate", g.summary || g.layer));
      const right = el("span", "muted tabular", `${g.durationMs ?? 0}ms`);
      row.append(left, right);
      list.appendChild(row);
    }
    gateSec.appendChild(list);
    container.appendChild(gateSec);
  }
}

export function renderApprovalsPanel({ onDecideApproval, selfPrHandlers } = {}) {
  const container = $("panel-approvals");
  if (!container) return;
  container.textContent = "";

  const pendingTotal = getPendingApprovalCount();
  const countEl = $("approval-count");
  if (countEl) {
    countEl.textContent = String(pendingTotal);
    countEl.classList.toggle("hidden", pendingTotal === 0);
  }
  $("workbench-alert-dot")?.classList.toggle("hidden", pendingTotal === 0);

  const apprSec = el("section", "wb-section");
  const apprHead = el("div", "wb-section-head");
  apprHead.appendChild(el("h3", "wb-section-title", t("approvals.heading")));
  apprSec.appendChild(apprHead);

  const standaloneApprovals = getStandaloneApprovals();
  const selfPrRuns = state.selfPrRuns || [];
  if (standaloneApprovals.length === 0 && selfPrRuns.length === 0) {
    apprSec.appendChild(el("div", "muted", t("approvals.empty")));
  } else {
    if (selfPrRuns.length > 0) {
      const selfPrHost = el("div", "");
      apprSec.appendChild(selfPrHost);
      void loadSelfPrMod().then(({ renderSelfPrCard }) => {
        selfPrHost.textContent = "";
        for (const run of selfPrRuns) {
          const linkedApproval = run.approvalChallengeId
            ? state.approvals.find((a) => a.approvalId === run.approvalChallengeId) || null
            : null;
          selfPrHost.appendChild(
            renderSelfPrCard(run, {
              ...(selfPrHandlers || {}),
              linkedApproval,
              renderDiff: renderDiffPreview,
            }),
          );
        }
      });
    }

    for (const item of standaloneApprovals) {
      const isPending = item.status === "pending";
      const card = el("article", `approval-item${isPending ? " is-pending" : ""}`);
      const head = el("div", "approval-head");
      head.appendChild(el("strong", "approval-title", item.challenge?.summary || item.action));
      const stCls =
        item.status === "approved"
          ? "approved"
          : item.status === "rejected"
            ? "rejected"
            : "pending";
      const stTxt =
        item.status === "approved"
          ? t("approvals.statusApproved")
          : item.status === "rejected"
            ? t("approvals.statusRejected")
            : t("approvals.statusPending");
      head.appendChild(el("span", `approval-status ${stCls}`, stTxt));
      card.appendChild(head);

      const sha = el(
        "div",
        "subtle mono truncate",
        `${item.channel || "dev"} · ${t("approvals.proofHash", { hash: String(item.diffSha256 || "").slice(0, 16) })}`,
      );
      card.appendChild(sha);

      if (item.challenge?.diffPreview) {
        card.appendChild(renderDiffPreview(item.challenge.diffPreview));
      }

      if (isPending) {
        const noteInput = document.createElement("input");
        noteInput.className = "input";
        noteInput.placeholder = t("approvals.notePlaceholder");
        card.appendChild(noteInput);

        const bar = el("div", "action-bar");
        const approveBtn = el("button", "btn btn-primary btn-sm", t("approvals.approve"));
        approveBtn.type = "button";
        approveBtn.addEventListener("click", () =>
          onDecideApproval?.(item.approvalId, "approve", noteInput.value),
        );
        const rejectBtn = el("button", "btn btn-danger btn-sm", t("approvals.reject"));
        rejectBtn.type = "button";
        rejectBtn.addEventListener("click", () =>
          onDecideApproval?.(item.approvalId, "reject", noteInput.value),
        );
        bar.append(approveBtn, rejectBtn);
        card.appendChild(bar);
      }
      apprSec.appendChild(card);
    }
  }
  container.appendChild(apprSec);

  const memSec = el("section", "wb-section");
  memSec.appendChild(el("h3", "wb-section-title", t("approvals.memoryHeading")));
  const mems = state.memoryItems || [];
  if (mems.length === 0) {
    memSec.appendChild(el("div", "muted", t("approvals.memoryEmpty")));
  } else {
    for (const mem of mems) {
      const det = el("details", "memory-item");
      const sum = el("summary", "");
      sum.appendChild(el("span", "truncate", mem.title));
      sum.appendChild(el("span", "subtle", mem.source || "memory"));
      det.appendChild(sum);
      det.appendChild(el("div", "memory-body", mem.content));
      memSec.appendChild(det);
    }
  }
  container.appendChild(memSec);

  const permSec = el("section", "wb-section");
  permSec.appendChild(el("h3", "wb-section-title", t("approvals.permissionsHeading")));
  const permList = el("div", "gate-list");
  for (const key of ["approvals.permWorkspace", "approvals.permPreview", "approvals.permChannel"]) {
    const row = el("div", "gate-row");
    const left = el("div", "gate-row-left");
    left.appendChild(el("span", "status-dot ok"));
    left.appendChild(el("span", "muted", t(key)));
    row.appendChild(left);
    permList.appendChild(row);
  }
  permSec.appendChild(permList);
  container.appendChild(permSec);
}

export function renderAllWorkbenchPanels(handlers = {}) {
  lastFieldHandlers = handlers.noemaHandlers || {};
  renderPulsePanel({ onRollover: handlers.onRollover });
  renderChangesPanel({ onRefreshChanges: handlers.onRefreshChanges });
  if (state.workbenchTab === "field") {
    void loadNoemaView().then((m) => m.renderNoemaField(lastFieldHandlers));
  }
  renderApprovalsPanel({
    onDecideApproval: handlers.onDecideApproval,
    selfPrHandlers: handlers.selfPrHandlers,
  });
}
