/**
 * Animus Polycentric Field & Collaboration Panel (`panel-field`):
 * Merges multi-host runtimes + Animus parallel work units + zero-downtime live upgrades
 * in crisp, Zero-Pill, jargon-free product language (technical details collapsed).
 *
 * Preserves `summarizeNoemaField(topology)` export verified by `noema-relay.test.ts`.
 */

import { t } from "../i18n/index.js";
import { $, el, state } from "../store.js";
import { createIcon } from "./icons.js";
import { formatProviderLabel, getHostAgents } from "./mesh.js";

const UPGRADE_STAGES = Object.freeze([
  { key: "shadow_spawning", labelKey: "field.stageStandby" },
  { key: "checkpoint_streaming", labelKey: "field.stageSync" },
  { key: "shadow_acting_prime", labelKey: "field.stageHandover" },
  { key: "primary_upgrading", labelKey: "field.stageUpgrade" },
  { key: "delta_sync_back", labelKey: "field.stageMerge" },
  { key: "terminal", labelKey: "field.stageRestored" },
]);

function resolveRoleLabel(role) {
  switch (role) {
    case "prime":
      return t("field.rolePrime");
    case "acting_prime":
      return t("field.roleActing");
    case "shadow":
      return t("field.roleShadow");
    case "standby":
      return t("field.roleStandby");
    case "draining":
      return t("field.roleDraining");
    case "retired":
      return t("field.roleRetired");
    default:
      return t("field.roleFork");
  }
}

function formatHostPort(locus) {
  const host = locus.hostId || "local";
  const bind = typeof locus.bindAddr === "string" ? locus.bindAddr.trim() : "";
  const portMatch = bind.match(/:(\d+)$/);
  return portMatch ? `${host} · :${portMatch[1]}` : host;
}

/**
 * Computes pure summary telemetry from an Animus Field topology payload (exported for unit tests).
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

function resolveStageCls(stepKey, run) {
  if (!run) return "";
  const rolledBack = run.rolledBack === true || run.stage === "rolled_back_to_shadow";
  if (stepKey === "terminal") {
    if (rolledBack) return "warn";
    if (run.stage === "primary_reclaimed") return "done";
    return "";
  }
  if (rolledBack) {
    if (
      stepKey === "shadow_spawning" ||
      stepKey === "checkpoint_streaming" ||
      stepKey === "shadow_acting_prime"
    ) {
      return "done";
    }
    return stepKey === "primary_upgrading" ? "warn" : "";
  }
  if (run.stage === "primary_reclaimed") return "done";
  const seen = new Set((run.steps || []).map((s) => s.stage));
  return seen.has(stepKey) ? "done" : "";
}

function renderConnectedHostsSection(handlers) {
  const sec = el("section", "wb-section");
  const head = el("div", "wb-section-head");
  head.appendChild(el("h3", "wb-section-title", t("field.hostsHeading")));
  sec.appendChild(head);

  if (state.harnesses.length === 0) {
    sec.appendChild(el("div", "muted", t("field.empty")));
    return sec;
  }

  for (const h of state.harnesses) {
    const row = el("div", "unit-row");
    const top = el("div", "unit-row-top");
    const idWrap = el("div", "unit-id");
    idWrap.appendChild(el("span", `status-dot ${h.status === "online" ? "online" : ""}`.trim()));
    idWrap.appendChild(el("span", "truncate", h.displayName || h.harnessId));
    const role = el("span", `unit-role${state.selectedHarnessId === h.harnessId ? " sovereign" : ""}`, h.channel);
    top.append(idWrap, role);
    row.appendChild(top);

    const agents = getHostAgents(h.harnessId);
    const agentNames = agents.map((a) => formatProviderLabel(a.provider)).join(" · ");
    row.appendChild(el("div", "unit-meta", `${h.harnessId}${agentNames ? ` · ${agentNames}` : ""}`));

    const acts = el("div", "action-bar");
    for (const ag of agents) {
      const active =
        state.selectedHarnessId === h.harnessId && state.selectedAgentId === ag.agentId;
      const btn = el("button", `btn btn-sm${active ? " btn-active" : ""}`, formatProviderLabel(ag.provider));
      btn.type = "button";
      btn.addEventListener("click", () => handlers.onSelectHostAgent?.(h.harnessId, ag));
      acts.appendChild(btn);
    }
    row.appendChild(acts);
    sec.appendChild(row);
  }
  return sec;
}

export function renderNoemaField(handlers = {}) {
  const container = $("panel-field");
  if (!container) return;
  container.textContent = "";

  container.appendChild(renderConnectedHostsSection(handlers));

  const topo = state.noemaTopology;
  if (!topo) return;

  const summary = summarizeNoemaField(topo);
  const busy = Boolean(state.noemaBusy);

  // Overview metrics strip
  const overview = el("section", "wb-section");
  const ovHead = el("div", "wb-section-head");
  ovHead.appendChild(el("h3", "wb-section-title", t("field.heading")));
  ovHead.appendChild(
    el("span", "mono muted tabular", t("field.hostCount", { count: summary.hostCount })),
  );
  overview.appendChild(ovHead);

  const strip = el("div", "metric-strip");
  for (const [label, val, isId] of [
    [t("field.parallelUnits"), String(summary.parallelLoci), false],
    [t("field.generation"), `#${summary.fencingEpoch}`, false],
    [t("field.primaryNode"), topo.primeLocusId || "—", true],
  ]) {
    const cell = el("div", "metric-cell");
    cell.appendChild(el("div", "metric-label", label));
    const vEl = el("div", `metric-val tabular${isId ? " metric-val-id" : ""}`, val);
    vEl.title = val;
    cell.appendChild(vEl);
    strip.appendChild(cell);
  }
  overview.appendChild(strip);

  const tech = el("details", "tech-details");
  const techSum = el("summary", "");
  techSum.append(
    createIcon("chevronRight", 13, "ui-icon tech-details-chev"),
    el("span", "", t("field.techDetails")),
  );
  tech.appendChild(techSum);
  const techBody = el("div", "tech-details-body");
  techBody.appendChild(el("div", "muted", t("field.techCipher")));
  techBody.appendChild(
    el(
      "div",
      "mono subtle",
      t("field.techMeta", { field: topo.fieldRootId || "hub", depth: summary.maxDepth }),
    ),
  );
  tech.appendChild(techBody);
  overview.appendChild(tech);
  container.appendChild(overview);

  // Parallel Expansion
  const spawnSec = el("section", "wb-section");
  spawnSec.appendChild(el("h3", "wb-section-title", t("field.spawnHeading")));
  spawnSec.appendChild(el("div", "muted", t("field.spawnDesc")));
  const grid = el("div", "fission-grid");
  for (const spec of [
    { label: t("field.spawn1"), cls: "btn btn-sm", count: 1, role: "fork" },
    { label: t("field.spawn5"), cls: "btn btn-sm", count: 5, role: "fork" },
    { label: t("field.spawn10"), cls: "btn btn-sm", count: 10, role: "fork" },
    { label: t("field.spawnStandby"), cls: "btn btn-sm", count: 1, role: "shadow" },
  ]) {
    const btn = el("button", spec.cls, spec.label);
    btn.type = "button";
    btn.disabled = busy;
    btn.addEventListener("click", () => handlers.onSpawn?.(spec.count, spec.role));
    grid.appendChild(btn);
  }
  spawnSec.appendChild(grid);
  container.appendChild(spawnSec);

  // Active Units List
  const allLoci = Array.isArray(topo.loci) ? topo.loci : [];
  const activeLoci = allLoci.filter((l) => l.role !== "retired");
  const unitsSec = el("section", "wb-section");
  unitsSec.appendChild(
    el("h3", "wb-section-title tabular", t("field.unitsHeading", { count: activeLoci.length })),
  );

  const compactLimit = 4;
  const truncated = activeLoci.length > compactLimit && !state.noemaShowAllLoci;
  const visible = truncated ? activeLoci.slice(0, compactLimit) : activeLoci;

  for (const locus of visible) {
    const isSovereign = locus.role === "prime" || locus.role === "acting_prime";
    const row = el("div", "unit-row");
    const top = el("div", "unit-row-top");
    const idEl = el("div", "unit-id");
    idEl.appendChild(el("span", `status-dot ${isSovereign ? "running" : locus.healthy ? "ok" : ""}`.trim()));
    const nameSpan = el("span", "truncate", locus.locusId);
    nameSpan.title = locus.locusId;
    idEl.appendChild(nameSpan);
    top.append(idEl, el("span", `unit-role${isSovereign ? " sovereign" : ""}`, resolveRoleLabel(locus.role)));
    row.appendChild(top);

    row.appendChild(
      el(
        "div",
        "unit-meta tabular",
        t("field.unitMeta", {
          host: formatHostPort(locus),
          epoch: locus.fencingEpoch ?? 0,
          sessions: locus.activeSessions ?? 0,
        }),
      ),
    );

    if (!isSovereign) {
      const acts = el("div", "action-bar");
      const promoteBtn = el("button", "btn btn-sm", t("field.promote"));
      promoteBtn.type = "button";
      promoteBtn.disabled = busy || locus.capabilities?.canPromotePrime === false;
      promoteBtn.addEventListener("click", () => handlers.onPromote?.(locus));

      const retireBtn = el("button", "btn btn-ghost btn-sm", t("field.retire"));
      retireBtn.type = "button";
      retireBtn.disabled = busy;
      retireBtn.addEventListener("click", () => handlers.onRetire?.(locus));

      acts.append(promoteBtn, retireBtn);
      row.appendChild(acts);
    }
    unitsSec.appendChild(row);
  }

  if (activeLoci.length > compactLimit) {
    const toggleBtn = el(
      "button",
      "btn btn-ghost btn-sm",
      truncated
        ? t("field.showAllUnits", { total: activeLoci.length, more: activeLoci.length - compactLimit })
        : t("field.showCompactUnits"),
    );
    toggleBtn.type = "button";
    toggleBtn.addEventListener("click", () => {
      state.noemaShowAllLoci = !state.noemaShowAllLoci;
      renderNoemaField(handlers);
    });
    unitsSec.appendChild(toggleBtn);
  }
  container.appendChild(unitsSec);

  // Zero-Downtime Live Upgrade
  const mitSec = el("section", "wb-section");
  const latest = summary.latestMitosis;
  const mitHead = el("div", "wb-section-head");
  mitHead.appendChild(el("h3", "wb-section-title", t("field.upgradeHeading")));
  mitHead.appendChild(
    el(
      "span",
      "mono muted tabular",
      latest ? t("field.upgradeZeroDrop") : t("field.upgradeReady"),
    ),
  );
  mitSec.appendChild(mitHead);

  const mitActs = el("div", "action-bar");
  const runBtn = el("button", "btn btn-primary btn-sm", t("field.upgradeRun"));
  runBtn.type = "button";
  runBtn.disabled = busy;
  runBtn.addEventListener("click", () => handlers.onMitosis?.(false));

  const drillBtn = el("button", "btn btn-sm", t("field.upgradeDrill"));
  drillBtn.type = "button";
  drillBtn.disabled = busy;
  drillBtn.addEventListener("click", () => handlers.onMitosis?.(true));
  mitActs.append(runBtn, drillBtn);
  mitSec.appendChild(mitActs);

  const timeline = el("div", "upgrade-steps");
  for (const st of UPGRADE_STAGES) {
    const cls = resolveStageCls(st.key, latest);
    const label =
      st.key === "terminal" && latest?.rolledBack
        ? t("field.upgradeFailover")
        : t(st.labelKey);
    timeline.appendChild(el("span", `upgrade-step ${cls}`.trim(), label));
  }
  mitSec.appendChild(timeline);

  if (latest) {
    mitSec.appendChild(
      el(
        "div",
        "mono subtle tabular",
        t("field.upgradeHandover", {
          ms: latest.handoverLatencyMs ?? 0,
          from: latest.startEpoch ?? "?",
          to: latest.currentEpoch ?? "?",
        }),
      ),
    );
  }
  container.appendChild(mitSec);
}
