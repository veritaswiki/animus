/**
 * Autonomous Self-Evolution (Self-PR) Evidence & Guarded Approval Renderer (Zero-Pill).
 *
 * Strictly textContent-only DOM construction, zero inline styles, zero unsafe URLs.
 * Preserves `evaluateSelfPrGateReadiness(run)` export verified by `mesh-control.test.ts`.
 */

import { t } from "../i18n/index.js";
import { el } from "../store.js";

const REQUIRED_LAYERS = [
  { key: "privacy_scan", labelKey: "approvals.gatePrivacy" },
  { key: "arch_check", labelKey: "approvals.gateArch" },
  { key: "unit_and_contract_tests", labelKey: "approvals.gateTests" },
  { key: "shadow_replay", labelKey: "approvals.gateShadow" },
];

export function evaluateSelfPrGateReadiness(run) {
  if (!run || typeof run !== "object") {
    return { ready: false, passedCount: 0, reason: "Missing Self-PR payload" };
  }
  const byLayer = new Map();
  for (const item of run.verificationLayers || []) {
    if (item && typeof item.layer === "string") {
      byLayer.set(item.layer, item);
    }
  }
  let passedCount = 0;
  for (const req of REQUIRED_LAYERS) {
    const found = byLayer.get(req.key);
    if (found && found.passed === true) passedCount += 1;
  }
  if (passedCount < REQUIRED_LAYERS.length) {
    return {
      ready: false,
      passedCount,
      reason: `Only ${passedCount}/${REQUIRED_LAYERS.length} verification layers passed`,
    };
  }
  if (run.attributionVerdict !== "attributed") {
    return {
      ready: false,
      passedCount,
      reason: `Causal verdict '${run.attributionVerdict || "unknown"}' is not 'attributed'`,
    };
  }
  return { ready: true, passedCount, reason: "All 4 verification layers & causal attribution passed" };
}

function isSafeHttpsUrl(raw) {
  if (typeof raw !== "string") return false;
  try {
    const u = new URL(raw);
    return u.protocol === "https:";
  } catch {
    return false;
  }
}

function formatStageLabel(stage) {
  switch (stage) {
    case "hot_reloaded":
      return { text: t("approvals.statusApplied"), cls: "applied" };
    case "pr_opened":
      return { text: t("approvals.statusApproved"), cls: "approved" };
    case "rejected":
    case "auto_reverted":
      return { text: t("approvals.statusRejected"), cls: "rejected" };
    default:
      return { text: t("approvals.statusPending"), cls: "pending" };
  }
}

export function renderSelfPrCard(run, handlers = {}) {
  const stage = String(run.stage || "awaiting_approval");
  const stageMeta = formatStageLabel(stage);
  const readiness = evaluateSelfPrGateReadiness(run);
  const isPending = stage === "awaiting_approval";

  const card = el("article", `approval-item${isPending ? " is-pending" : ""}`);

  const head = el("div", "approval-head");
  head.appendChild(el("strong", "approval-title", run.defect?.title || run.runId));
  head.appendChild(el("span", `approval-status ${stageMeta.cls}`, stageMeta.text));
  card.appendChild(head);

  if (run.defect?.description || run.summary) {
    card.appendChild(el("div", "muted", run.defect?.description || run.summary));
  }

  // Zero-pill monospace metadata line separated by `·`
  const metaParts = [
    String(run.defect?.severity || "p2").toUpperCase(),
    run.provider || "antigravity",
    t("approvals.gatesPassed", { passed: readiness.passedCount, total: REQUIRED_LAYERS.length }),
  ];
  if (typeof run.revertRateBefore === "number" && typeof run.revertRateAfter === "number") {
    metaParts.push(
      t("approvals.revertDelta", {
        before: (run.revertRateBefore * 100).toFixed(1),
        after: (run.revertRateAfter * 100).toFixed(1),
      }),
    );
  }
  const metaRow = el("div", "meta-inline tabular");
  metaRow.appendChild(el("span", "", metaParts.join(" · ")));
  if (run.prNumber && isSafeHttpsUrl(run.prUrl)) {
    const sep = el("span", "", "·");
    const link = document.createElement("a");
    link.href = run.prUrl;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.textContent = `PR #${run.prNumber}`;
    metaRow.append(sep, link);
  }
  card.appendChild(metaRow);

  // Clean hairline 4-layer gate list
  const byLayer = new Map();
  for (const l of run.verificationLayers || []) {
    if (l && typeof l.layer === "string") byLayer.set(l.layer, l);
  }
  const gateList = el("div", "gate-list");
  for (const req of REQUIRED_LAYERS) {
    const item = byLayer.get(req.key);
    const passed = item?.passed === true;
    const row = el("div", "gate-row");
    const left = el("div", "gate-row-left");
    left.appendChild(el("span", `status-dot ${passed ? "ok" : "danger"}`));
    left.appendChild(el("span", "", t(req.labelKey)));
    const right = el(
      "span",
      "mono muted tabular",
      item ? `${passed ? t("changes.gatePass") : t("changes.gateFail")} · ${item.durationMs ?? 0}ms` : t("changes.gateMissing"),
    );
    row.append(left, right);
    gateList.appendChild(row);
  }
  card.appendChild(gateList);

  const proof = el("div", "subtle mono truncate");
  const diffShort = run.diffSha256 ? `${String(run.diffSha256).slice(0, 16)}…` : "—";
  proof.textContent = t("approvals.proofHash", { hash: diffShort });
  card.appendChild(proof);

  const linkedDiff = handlers.linkedApproval?.challenge?.diffPreview;
  if (linkedDiff && typeof handlers.renderDiff === "function") {
    card.appendChild(handlers.renderDiff(linkedDiff));
  }

  const actions = el("div", "action-bar");
  const approveBtn = el("button", "btn btn-primary btn-sm", t("approvals.approve"));
  approveBtn.type = "button";
  const canApprove =
    readiness.ready &&
    stage === "awaiting_approval" &&
    Boolean(run.approvalChallengeId || run.runId);
  approveBtn.disabled = !canApprove;
  approveBtn.title = canApprove ? readiness.reason : t("approvals.blockedReason", { reason: readiness.reason });
  approveBtn.addEventListener("click", () => handlers.onApprove?.(run));

  const rejectBtn = el("button", "btn btn-danger btn-sm", t("approvals.reject"));
  rejectBtn.type = "button";
  rejectBtn.disabled = stage === "rejected" || stage === "hot_reloaded";
  rejectBtn.addEventListener("click", () => handlers.onReject?.(run));

  const canHotReload = stage === "pr_opened";
  const reloadBtn = el(
    "button",
    `btn ${canHotReload ? "btn-primary " : ""}btn-sm`,
    t("approvals.hotReload"),
  );
  reloadBtn.type = "button";
  reloadBtn.disabled = !canHotReload;
  if (!canHotReload && stage === "awaiting_approval") {
    reloadBtn.title = t("approvals.hotReloadNeedsApproval");
  }
  reloadBtn.addEventListener("click", () => handlers.onHotReload?.(run));

  actions.append(approveBtn, rejectBtn, reloadBtn);
  card.appendChild(actions);

  return card;
}

export function renderSelfPrCompactCard(run, handlers = {}) {
  const stage = String(run.stage || "awaiting_approval");
  const stageMeta = formatStageLabel(stage);
  const readiness = evaluateSelfPrGateReadiness(run);

  const card = el("article", `approval-item${stage === "awaiting_approval" ? " is-pending" : ""}`);
  const head = el("div", "approval-head");
  head.appendChild(el("strong", "approval-title", run.defect?.title || run.runId));
  head.appendChild(el("span", `approval-status ${stageMeta.cls}`, stageMeta.text));
  card.appendChild(head);

  const metaParts = [
    t("approvals.gatesPassed", { passed: readiness.passedCount, total: REQUIRED_LAYERS.length }),
    run.prNumber ? `PR #${run.prNumber}` : run.worktreeBranch || "",
  ].filter(Boolean);
  card.appendChild(el("div", "meta-inline tabular", metaParts.join(" · ")));

  const bar = el("div", "action-bar");
  const inspectBtn = el("button", "btn btn-sm", t("approvals.inspect"));
  inspectBtn.type = "button";
  inspectBtn.addEventListener("click", () => handlers.onInspect?.(run));
  bar.appendChild(inspectBtn);
  card.appendChild(bar);
  return card;
}
