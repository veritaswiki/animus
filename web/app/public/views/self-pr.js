/**
 * Autonomous Self-Evolution (Self-PR) Evidence & Guarded Approval Card Renderer.
 *
 * Strictly textContent-only DOM construction, zero inline styles, and zero unsafe URLs.
 * Enforces the 4-layer verification gate (`privacy_scan`, `arch_check`,
 * `unit_and_contract_tests`, `shadow_replay`) + `attributed` causal verdict
 * before enabling one-tap Guarded Approve.
 */

const REQUIRED_LAYERS = [
  { key: "privacy_scan", label: "Privacy Scan" },
  { key: "arch_check", label: "Arch Check" },
  { key: "unit_and_contract_tests", label: "Unit & Golden" },
  { key: "shadow_replay", label: "Shadow Replay" },
];

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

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

export function renderSelfPrCard(run, handlers = {}) {
  const card = el("article", "self-pr-card");
  const readiness = evaluateSelfPrGateReadiness(run);

  // Header row
  const head = el("div", "self-pr-head");
  const titleWrap = el("div", "self-pr-title-wrap");
  const sev = String(run.defect?.severity || "p2").toUpperCase();
  const sevClass = sev === "P0" ? "pill-danger" : sev === "P1" ? "pill-warn" : "pill-info";
  titleWrap.appendChild(el("span", `pill ${sevClass}`, sev));
  titleWrap.appendChild(el("strong", "self-pr-title", run.defect?.title || run.runId));
  head.appendChild(titleWrap);

  const stage = String(run.stage || "awaiting_approval");
  const stageClass =
    stage === "hot_reloaded"
      ? "pill-ok"
      : stage === "rejected" || stage === "auto_reverted"
        ? "pill-danger"
        : "pill-warn";
  head.appendChild(el("span", `pill ${stageClass}`, stage));
  card.appendChild(head);

  // Subtitle / description
  if (run.defect?.description || run.summary) {
    card.appendChild(el("div", "muted", run.defect?.description || run.summary));
  }

  // Telemetry & causal attribution badges
  const metaRow = el("div", "badge-row");
  metaRow.appendChild(el("span", "pill pill-info", `ACP · ${run.provider || "antigravity"}`));
  const verdict = String(run.attributionVerdict || "no_entry");
  const verdictCls = verdict === "attributed" ? "pill-ok" : "pill-danger";
  metaRow.appendChild(el("span", `pill ${verdictCls}`, `verdict: ${verdict}`));
  if (typeof run.revertRateBefore === "number") {
    const beforePct = (run.revertRateBefore * 100).toFixed(1);
    const afterPct =
      typeof run.revertRateAfter === "number" ? (run.revertRateAfter * 100).toFixed(1) : "n/a";
    metaRow.appendChild(el("span", "pill tabular", `revert ${beforePct}% → ${afterPct}%`));
  }
  if (run.prNumber && isSafeHttpsUrl(run.prUrl)) {
    const link = document.createElement("a");
    link.className = "pill pill-link";
    link.href = run.prUrl;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.textContent = `PR #${run.prNumber}`;
    metaRow.appendChild(link);
  } else if (run.worktreeBranch) {
    metaRow.appendChild(el("span", "pill mono", run.worktreeBranch));
  }
  card.appendChild(metaRow);

  // 4-Layer Verification Gate Matrix
  const byLayer = new Map();
  for (const l of run.verificationLayers || []) {
    if (l && typeof l.layer === "string") byLayer.set(l.layer, l);
  }
  const gatesGrid = el("div", "self-pr-gates");
  for (const req of REQUIRED_LAYERS) {
    const item = byLayer.get(req.key);
    const passed = item?.passed === true;
    const tile = el("div", `self-pr-gate ${passed ? "pass" : "fail"}`);
    const gTop = el("div", "self-pr-gate-top");
    gTop.appendChild(el("span", "self-pr-gate-name", req.label));
    gTop.appendChild(
      el("span", `pill ${passed ? "pill-ok" : "pill-danger"}`, item ? (passed ? "PASS" : "FAIL") : "MISSING"),
    );
    tile.appendChild(gTop);
    const detail = item
      ? `${item.summary || req.key} (${item.durationMs ?? 0}ms)`
      : "Required verification layer missing";
    tile.appendChild(el("div", "muted tabular", detail));
    gatesGrid.appendChild(tile);
  }
  card.appendChild(gatesGrid);

  // Cryptographic Proof & Kill Date
  const proof = el("div", "self-pr-proof");
  const diffShort = run.diffSha256 ? `${String(run.diffSha256).slice(0, 28)}…` : "pending";
  proof.appendChild(el("div", "mono muted", `diffSha256: ${diffShort}`));
  const killDisplay = run.killDate ? String(run.killDate).replace("T", " ").replace("Z", " UTC") : "not set";
  proof.appendChild(el("div", "mono muted", `Kill Date: ${killDisplay}`));
  if (run.defect?.definitionOfDone) {
    proof.appendChild(el("div", "muted", `DoD: ${run.defect.definitionOfDone}`));
  }
  card.appendChild(proof);

  // One-Tap Guarded Approve / Reject / Hot Reload Bar
  const actions = el("div", "action-bar");
  const approveBtn = el("button", "btn btn-primary btn-sm", "Guarded Approve");
  approveBtn.type = "button";
  const canApprove =
    readiness.ready &&
    stage !== "hot_reloaded" &&
    stage !== "rejected" &&
    Boolean(run.approvalChallengeId || run.runId);
  approveBtn.disabled = !canApprove;
  approveBtn.title = canApprove ? readiness.reason : `Blocked: ${readiness.reason}`;
  approveBtn.addEventListener("click", () => handlers.onApprove?.(run));

  const rejectBtn = el("button", "btn btn-danger btn-sm", "Reject");
  rejectBtn.type = "button";
  rejectBtn.disabled = stage === "rejected" || stage === "hot_reloaded";
  rejectBtn.addEventListener("click", () => handlers.onReject?.(run));

  const reloadBtn = el("button", "btn btn-sm", "Hot Reload");
  reloadBtn.type = "button";
  reloadBtn.addEventListener("click", () => handlers.onHotReload?.(run));

  actions.append(approveBtn, rejectBtn, reloadBtn);
  card.appendChild(actions);

  return card;
}

/**
 * Compact Chat-stream summary banner for a Self-PR event.
 * Keeps full 4-layer gate evidence & Guarded Approve/Reject buttons exclusively in the
 * Approvals inspector column so operators never see duplicate approval controls.
 */
export function renderSelfPrCompactCard(run, handlers = {}) {
  const card = el("article", "self-pr-card self-pr-compact");
  const readiness = evaluateSelfPrGateReadiness(run);

  const head = el("div", "self-pr-head");
  const titleWrap = el("div", "self-pr-title-wrap");
  const sev = String(run.defect?.severity || "p2").toUpperCase();
  const sevClass = sev === "P0" ? "pill-danger" : sev === "P1" ? "pill-warn" : "pill-info";
  titleWrap.appendChild(el("span", `pill ${sevClass}`, sev));
  titleWrap.appendChild(el("strong", "self-pr-title", run.defect?.title || run.runId));
  head.appendChild(titleWrap);

  const stage = String(run.stage || "awaiting_approval");
  const stageClass =
    stage === "hot_reloaded"
      ? "pill-ok"
      : stage === "rejected" || stage === "auto_reverted"
        ? "pill-danger"
        : "pill-warn";
  head.appendChild(el("span", `pill ${stageClass}`, stage));
  card.appendChild(head);

  const meta = el("div", "badge-row");
  meta.appendChild(
    el(
      "span",
      `pill ${readiness.ready ? "pill-ok" : "pill-danger"}`,
      `${readiness.passedCount}/${REQUIRED_LAYERS.length} Gates`,
    ),
  );
  meta.appendChild(
    el(
      "span",
      `pill ${run.attributionVerdict === "attributed" ? "pill-ok" : "pill-danger"}`,
      `verdict: ${run.attributionVerdict || "no_entry"}`,
    ),
  );
  if (run.prNumber) {
    meta.appendChild(el("span", "pill pill-info", `PR #${run.prNumber}`));
  }
  card.appendChild(meta);

  const bar = el("div", "action-bar");
  const inspectBtn = el("button", "btn btn-accent-outline btn-sm", "Inspect in Approvals →");
  inspectBtn.type = "button";
  inspectBtn.addEventListener("click", () => handlers.onInspect?.(run));
  bar.appendChild(inspectBtn);
  card.appendChild(bar);

  return card;
}
