/**
 * Project NOEMA Polycentric Field & Living Mitosis Inspector View.
 *
 * Strictly textContent-only DOM construction: zero raw HTML injection, zero inline styles,
 * zero literal backticks in visible text, and WCAG AA >= 4.5:1 token palette.
 */

import { $, state } from "../store.js";

const ROLE_META = Object.freeze({
  prime: { label: "PRIME", cls: "pill-ok" },
  acting_prime: { label: "ACTING PRIME", cls: "pill-info" },
  shadow: { label: "SHADOW", cls: "pill-dev" },
  standby: { label: "STANDBY", cls: "pill-stable" },
  fork: { label: "FORK", cls: "" },
  draining: { label: "DRAINING", cls: "pill-warn" },
  retired: { label: "RETIRED", cls: "pill-danger" },
});

const MITOSIS_PIPELINE = Object.freeze([
  { key: "shadow_spawning", label: "Shadow Spawn" },
  { key: "checkpoint_streaming", label: "E2EE Checkpoint" },
  { key: "shadow_acting_prime", label: "Acting Prime" },
  { key: "primary_upgrading", label: "Primary Upgrade" },
  { key: "delta_sync_back", label: "Delta Sync" },
  { key: "terminal", label: "Reclaimed" },
]);

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function formatHostPort(locus) {
  const host = locus.hostId || "unknown-host";
  const bind = typeof locus.bindAddr === "string" ? locus.bindAddr.trim() : "";
  const portMatch = bind.match(/:(\d+)$/);
  return portMatch ? `${host} · :${portMatch[1]}` : host;
}

function shortPrefix(hash) {
  const clean = typeof hash === "string" ? hash.trim() : "";
  return clean.length > 8 ? `${clean.slice(0, 8)}…` : clean || "pending";
}

/**
 * Computes pure summary telemetry from a NOEMA topology payload (exported for unit tests).
 */
export function summarizeNoemaField(topology) {
  if (!topology || typeof topology !== "object") {
    return {
      connected: false,
      fencingEpoch: 0,
      parallelLoci: 0,
      maxDepth: 0,
      hostCount: 0,
      latestMitosis: null,
    };
  }
  const loci = Array.isArray(topology.loci) ? topology.loci : [];
  const activeLoci = loci.filter((l) => l && l.role !== "retired");
  const hosts = new Set(activeLoci.map((l) => l.hostId).filter(Boolean));
  const computedDepth = activeLoci.reduce(
    (acc, l) => Math.max(acc, typeof l.lineageDepth === "number" ? l.lineageDepth : 0),
    0,
  );
  const runs = Array.isArray(topology.mitosisRuns) ? topology.mitosisRuns : [];
  return {
    connected: true,
    fencingEpoch: Number(topology.currentFencingEpoch ?? 0),
    parallelLoci:
      typeof topology.totalParallelLoci === "number"
        ? topology.totalParallelLoci
        : activeLoci.length,
    maxDepth:
      typeof topology.maxLineageDepth === "number"
        ? Math.max(topology.maxLineageDepth, computedDepth)
        : computedDepth,
    hostCount: hosts.size,
    latestMitosis: runs[0] || null,
  };
}

function resolveStageChipState(stepKey, run) {
  if (!run) return { label: stepKey === "terminal" ? "Reclaimed" : "", stateCls: "idle" };
  const rolledBack = run.rolledBack === true || run.stage === "rolled_back_to_shadow";
  if (stepKey === "terminal") {
    if (rolledBack) return { label: "Rolled Back", stateCls: "rollback" };
    if (run.stage === "primary_reclaimed") return { label: "Reclaimed", stateCls: "done" };
    if (run.stage === "aborted") return { label: "Aborted", stateCls: "warn" };
    return { label: "Reclaimed", stateCls: "idle" };
  }
  if (rolledBack) {
    if (
      stepKey === "shadow_spawning" ||
      stepKey === "checkpoint_streaming" ||
      stepKey === "shadow_acting_prime"
    ) {
      return { label: "", stateCls: "done" };
    }
    if (stepKey === "primary_upgrading") {
      return { label: "", stateCls: "warn" };
    }
    return { label: "", stateCls: "idle" };
  }
  if (run.stage === "primary_reclaimed") {
    return { label: "", stateCls: "done" };
  }
  const seen = new Set((run.steps || []).map((s) => s.stage));
  if (seen.has(stepKey)) return { label: "", stateCls: "done" };
  return { label: "", stateCls: "idle" };
}

function renderSovereigntyCard(topo, summary) {
  const card = el("article", "card noema-hero-card");

  const head = el("div", "harness-top");
  head.appendChild(el("h3", "", `${topo.entityName || "NOEMA"} Polycentric Field`));
  head.appendChild(el("span", "pill pill-ok", "Relay-Blind E2EE"));
  card.appendChild(head);

  const cipherBar = el(
    "div",
    "noema-cipher-bar",
    "NOEMA-CIPHER v1 · Relay-Blind E2EE · ChaCha20-Poly1305 + X25519 Ratchet",
  );
  card.appendChild(cipherBar);

  const kpiGrid = el("div", "noema-kpi-grid");
  const kpis = [
    { label: "Fencing Epoch", value: `#${summary.fencingEpoch}` },
    { label: "Parallel Loci", value: String(summary.parallelLoci) },
    { label: "Max Depth", value: String(summary.maxDepth) },
  ];
  for (const item of kpis) {
    const tile = el("div", "noema-kpi-tile");
    tile.appendChild(el("div", "noema-kpi-label", item.label));
    tile.appendChild(el("div", "noema-kpi-val tabular", item.value));
    kpiGrid.appendChild(tile);
  }
  card.appendChild(kpiGrid);

  const meta = el("div", "noema-meta-line muted mono");
  meta.appendChild(el("span", "noema-meta-item", `Field: ${topo.fieldRootId || "unassigned"}`));
  meta.appendChild(el("span", "noema-meta-item", `Prime: ${topo.primeLocusId || "unassigned"}`));
  meta.appendChild(el("span", "noema-meta-item", `Nodes: ${summary.hostCount}`));
  card.appendChild(meta);

  return card;
}

function renderFissionCard(handlers, busy) {
  const card = el("article", "card noema-fission-card");
  const head = el("div", "harness-top");
  head.appendChild(el("h3", "", "Parallel Locus Fission"));
  head.appendChild(el("span", "pill pill-info", "Offline Lineage"));
  card.appendChild(head);

  card.appendChild(
    el(
      "div",
      "muted",
      "Spawn parallel loci with Ed25519 attenuated capabilities and zero static keys.",
    ),
  );

  const bar = el("div", "noema-fission-grid");
  const specs = [
    { label: "+1 Fork", cls: "btn btn-primary btn-sm", count: 1, role: "fork" },
    { label: "+5 Parallel", cls: "btn btn-sm", count: 5, role: "fork" },
    { label: "+10 Parallel", cls: "btn btn-sm", count: 10, role: "fork" },
    { label: "+ Shadow", cls: "btn btn-accent-outline btn-sm", count: 1, role: "shadow" },
  ];
  for (const s of specs) {
    const btn = el("button", s.cls, s.label);
    btn.type = "button";
    btn.disabled = busy;
    btn.addEventListener("click", () => handlers.onSpawn?.(s.count, s.role));
    bar.appendChild(btn);
  }
  card.appendChild(bar);
  return card;
}

function renderLocusCard(locus, handlers, busy) {
  const roleInfo = ROLE_META[locus.role] || { label: String(locus.role || "FORK").toUpperCase(), cls: "" };
  const isSovereign = locus.role === "prime" || locus.role === "acting_prime";
  const card = el(
    "div",
    `noema-locus-card${isSovereign ? " sovereign" : ""}${locus.role === "retired" ? " retired" : ""}`,
  );

  const top = el("div", "noema-locus-top");
  const idEl = el("span", "noema-locus-id mono", locus.locusId);
  idEl.title = locus.locusId;
  const badge = el("span", `pill ${roleInfo.cls}`.trim(), roleInfo.label);
  top.append(idEl, badge);
  card.appendChild(top);

  const meta = el("div", "noema-locus-meta muted tabular");
  meta.appendChild(el("span", "", formatHostPort(locus)));
  meta.appendChild(el("span", "", `Depth ${locus.lineageDepth ?? 0}`));
  meta.appendChild(el("span", "", `Ratchet #${locus.ratchetStep ?? 0}`));
  meta.appendChild(el("span", "mono", `Prefix ${shortPrefix(locus.cognitivePrefixHash)}`));
  card.appendChild(meta);

  if (!isSovereign && locus.role !== "retired") {
    const actions = el("div", "noema-locus-actions");
    const promoteBtn = el("button", "btn btn-accent-outline btn-sm", "Promote → Prime");
    promoteBtn.type = "button";
    const canPromote = locus.capabilities?.canPromotePrime !== false;
    promoteBtn.disabled = busy || !canPromote;
    promoteBtn.title = canPromote
      ? "Promote this locus to Prime sovereignty under a monotonic Fencing Epoch"
      : "Lineage certificate lacks canPromotePrime capability";
    promoteBtn.addEventListener("click", () => handlers.onPromote?.(locus));

    const retireBtn = el("button", "btn btn-danger btn-sm", "Retire");
    retireBtn.type = "button";
    retireBtn.disabled = busy;
    retireBtn.addEventListener("click", () => handlers.onRetire?.(locus));

    actions.append(promoteBtn, retireBtn);
    card.appendChild(actions);
  }

  return card;
}

function renderFluidLociCard(topo, handlers, busy) {
  const card = el("article", "card noema-loci-card");
  const allLoci = Array.isArray(topo.loci) ? topo.loci : [];
  const activeLoci = allLoci.filter((l) => l.role !== "retired");

  const head = el("div", "harness-top");
  head.appendChild(el("h3", "", "Fluid Loci"));
  head.appendChild(el("span", "pill tabular", `${activeLoci.length} Active`));
  card.appendChild(head);

  if (activeLoci.length === 0) {
    card.appendChild(el("div", "muted", "No active loci reported yet."));
    return card;
  }

  const compactLimit = 4;
  const shouldTruncate = activeLoci.length > compactLimit && !state.noemaShowAllLoci;
  const visible = shouldTruncate ? activeLoci.slice(0, compactLimit) : activeLoci;

  const list = el("div", "noema-loci-list");
  for (const locus of visible) {
    list.appendChild(renderLocusCard(locus, handlers, busy));
  }
  card.appendChild(list);

  if (activeLoci.length > compactLimit) {
    const remaining = activeLoci.length - compactLimit;
    const toggleBtn = el(
      "button",
      "btn btn-ghost btn-sm noema-expand-btn",
      shouldTruncate
        ? `Show all ${activeLoci.length} parallel loci (+${remaining} more)`
        : "Show compact summary",
    );
    toggleBtn.type = "button";
    toggleBtn.addEventListener("click", () => {
      state.noemaShowAllLoci = !state.noemaShowAllLoci;
      renderNoemaField(handlers);
    });
    card.appendChild(toggleBtn);
  }

  return card;
}

function renderMitosisCard(topo, handlers, busy) {
  const card = el("article", "card noema-mitosis-card");
  const runs = Array.isArray(topo.mitosisRuns) ? topo.mitosisRuns : [];
  const latest = runs[0] || null;

  const head = el("div", "harness-top");
  head.appendChild(el("h3", "", "Living Mitosis Hot Upgrade"));
  if (latest) {
    const zeroDrop = Number(latest.droppedRequests ?? 0) === 0;
    head.appendChild(
      el(
        "span",
        `pill ${zeroDrop ? "pill-ok" : "pill-danger"} tabular`,
        `${latest.droppedRequests ?? 0} Dropped Requests`,
      ),
    );
  } else {
    head.appendChild(el("span", "pill pill-info", "Zero-Downtime Ready"));
  }
  card.appendChild(head);

  const actions = el("div", "action-bar");
  const upgradeBtn = el("button", "btn btn-primary btn-sm", "Mitosis Upgrade");
  upgradeBtn.type = "button";
  upgradeBtn.disabled = busy;
  upgradeBtn.addEventListener("click", () => handlers.onMitosis?.(false));

  const rollbackBtn = el("button", "btn btn-sm", "Test Auto-Rollback");
  rollbackBtn.type = "button";
  rollbackBtn.disabled = busy;
  rollbackBtn.addEventListener("click", () => handlers.onMitosis?.(true));

  actions.append(upgradeBtn, rollbackBtn);
  card.appendChild(actions);

  // Stage flow timeline
  const timeline = el("div", "noema-timeline");
  for (const stage of MITOSIS_PIPELINE) {
    const status = resolveStageChipState(stage.key, latest);
    const label = status.label || stage.label;
    timeline.appendChild(el("span", `noema-stage-chip ${status.stateCls}`, label));
  }
  card.appendChild(timeline);

  if (latest) {
    const telemetry = el("div", "badge-row");
    telemetry.appendChild(
      el("span", "pill pill-info tabular", `Handover ${latest.handoverLatencyMs ?? 0}ms`),
    );
    telemetry.appendChild(
      el(
        "span",
        "pill tabular",
        `Epoch #${latest.startEpoch ?? "?"} → #${latest.currentEpoch ?? "?"}`,
      ),
    );
    telemetry.appendChild(
      el(
        "span",
        `pill ${latest.rolledBack ? "pill-warn" : "pill-ok"}`,
        latest.rolledBack ? "Failover Retained Shadow" : "Primary Reclaimed",
      ),
    );
    card.appendChild(telemetry);

    if (latest.summary) {
      card.appendChild(el("div", "muted", latest.summary));
    }
  } else {
    card.appendChild(
      el(
        "div",
        "muted",
        "Trigger Living Mitosis to spawn an encrypted standby shadow, transfer Acting Prime sovereignty, upgrade Primary, and sync delta back with zero dropped requests.",
      ),
    );
  }

  return card;
}

export function renderNoemaField(handlers = {}) {
  const container = $("inspector-noema");
  if (!container) return;
  container.textContent = "";

  const topo = state.noemaTopology;
  if (!topo) {
    const empty = el("article", "card noema-empty-card");
    empty.appendChild(el("h3", "", "NOEMA Polycentric Field"));
    empty.appendChild(
      el(
        "div",
        "muted",
        "No live NOEMA field topology connected yet. Connect an enrolled daemon or open Demo Preview to inspect parallel loci, Relay-Blind E2EE ratchets, and Living Mitosis.",
      ),
    );
    container.appendChild(empty);
    return;
  }

  const summary = summarizeNoemaField(topo);
  const busy = Boolean(state.noemaBusy);

  container.appendChild(renderSovereigntyCard(topo, summary));
  container.appendChild(renderFissionCard(handlers, busy));
  container.appendChild(renderFluidLociCard(topo, handlers, busy));
  container.appendChild(renderMitosisCard(topo, handlers, busy));
}
