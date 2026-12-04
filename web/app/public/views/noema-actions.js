/**
 * Interactive action controllers for Parallel Work Units & Zero-Downtime Upgrades
 * (Spawn, Promote, Retire, Live Upgrade & Auto-Rollback Drill).
 */

import {
  fetchNoemaTopology,
  postNoemaMitosis,
  postNoemaPromote,
  postNoemaRetire,
  postNoemaSpawn,
} from "../api.js";
import { t } from "../i18n/index.js";
import { state } from "../store.js";
import { showAppBanner } from "./feedback.js";

const DEMO_PREFIX_HASH = "5dee2b16fd597f367895b6cf1c61ba4273907ef5b911eaa744a08af465c42555";
let demoLocusCounter = 11;
let demoMitosisCounter = 2;

function recomputeDemoSummary(topo) {
  const active = topo.loci.filter((l) => l.role !== "retired");
  topo.totalParallelLoci = active.length;
  topo.maxLineageDepth = active.reduce((acc, l) => Math.max(acc, l.lineageDepth ?? 0), 0);
}

export function createNoemaActions({
  appendMessage,
  refreshFieldView,
  onRetryLive,
  onOpenDemo,
}) {
  async function refreshNoemaTopology() {
    if (state.demoMode) {
      refreshFieldView();
      return;
    }
    try {
      const res = await fetchNoemaTopology();
      if (res.ok && res.data) {
        state.noemaTopology = res.data;
      }
      refreshFieldView();
    } catch {
      // Non-fatal; connection banner handles reachability
    }
  }

  function handleError(status, data) {
    const detail = data?.detail || data?.error?.message || t("banner.actionFailed", { status });
    if (status >= 500) {
      showAppBanner({
        severity: "error",
        title: t("banner.actionFailed", { status }),
        detail,
        onRetry: onRetryLive,
        onOpenDemo,
      });
    }
    appendMessage({
      role: "ROLE_AGENT",
      authorLabel: state.selectedHarnessId || t("chat.assistant"),
      state: "TASK_STATE_FAILED",
      text: detail,
      ts: Date.now(),
    });
  }

  async function onSpawn(count = 1, role = "fork") {
    if (state.demoMode && state.noemaTopology) {
      const topo = state.noemaTopology;
      const hosts = ["cloud-dev", "macbook-stable", "edge-runner"];
      const nowIso = new Date().toISOString();
      const created = [];
      for (let i = 0; i < count; i++) {
        const seq = String(demoLocusCounter++).padStart(2, "0");
        created.push({
          locusId: `unit-${role}-${seq}`,
          fieldRootId: topo.fieldRootId,
          entityName: "NOEMA",
          hostId: hosts[i % hosts.length],
          role,
          fencingEpoch: topo.currentFencingEpoch,
          lineageDepth: role === "shadow" ? 1 : 2,
          parentLocusId: topo.primeLocusId || "locus-prime-01",
          ed25519PublicKeyB64: "F8t5-ytBIPKx7GXkGY1uCLKOgT_rAeSkAIObheGAgM4",
          x25519PublicKeyB64: "IZ5NgA2paNKl_LAJx4T0dGxxOO257khEtznoMLBc9CQ",
          bindAddr: `127.0.0.1:${17450 + (demoLocusCounter % 400)}`,
          version: "0.3.0",
          cognitivePrefixHash: DEMO_PREFIX_HASH,
          ratchetStep: topo.currentFencingEpoch + 1,
          activeSessions: 0,
          healthy: true,
          capabilities: {
            canSpawn: false,
            canPromotePrime: true,
            canReadMemory: true,
            canMutateCode: role === "fork",
            canHotUpgrade: false,
          },
          spawnedAt: nowIso,
          lastHeartbeatAt: nowIso,
        });
      }
      const insertIdx = topo.loci.findIndex(
        (l) => l.role !== "prime" && l.role !== "acting_prime",
      );
      if (insertIdx >= 0) topo.loci.splice(insertIdx, 0, ...created);
      else topo.loci.push(...created);
      recomputeDemoSummary(topo);
      refreshFieldView();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.spawnedUnits", { count, total: topo.totalParallelLoci }),
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshFieldView();
    try {
      const res = await postNoemaSpawn({
        count,
        role,
        ...(state.selectedHarnessId ? { targetHostId: state.selectedHarnessId } : {}),
      });
      if (!res.ok) {
        handleError(res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.spawnedUnits", {
          count: res.data.spawned?.length ?? count,
          total: res.data.totalActiveLoci ?? "?",
        }),
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshFieldView();
    }
  }

  async function onPromote(locus) {
    if (!locus?.locusId) return;
    if (state.demoMode && state.noemaTopology) {
      const topo = state.noemaTopology;
      const nextEpoch = Number(topo.currentFencingEpoch ?? 1) + 1;
      for (const item of topo.loci) {
        if (item.role === "prime" || item.role === "acting_prime") {
          item.role = "standby";
          item.fencingEpoch = nextEpoch;
        }
        if (item.locusId === locus.locusId) {
          item.role = "prime";
          item.fencingEpoch = nextEpoch;
        }
      }
      topo.currentFencingEpoch = nextEpoch;
      topo.primeLocusId = locus.locusId;
      topo.loci.sort((a, b) => (a.role === "prime" ? -1 : b.role === "prime" ? 1 : 0));
      recomputeDemoSummary(topo);
      refreshFieldView();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.promotedUnit", { unit: locus.locusId, epoch: nextEpoch }),
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshFieldView();
    try {
      const res = await postNoemaPromote(locus.locusId, {
        drainPreviousPrime: true,
        reason: `Promote ${locus.locusId} to primary`,
        ...(locus.hostId ? { targetHostId: locus.hostId } : {}),
      });
      if (!res.ok) {
        handleError(res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: locus.hostId || t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.promotedUnit", {
          unit: locus.locusId,
          epoch: res.data.lease?.fencingEpoch ?? "?",
        }),
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshFieldView();
    }
  }

  async function onRetire(locus) {
    if (!locus?.locusId) return;
    if (state.demoMode && state.noemaTopology) {
      const topo = state.noemaTopology;
      const target = topo.loci.find((l) => l.locusId === locus.locusId);
      if (target) {
        target.role = "retired";
        target.activeSessions = 0;
      }
      recomputeDemoSummary(topo);
      refreshFieldView();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.retiredUnit", { unit: locus.locusId, remaining: topo.totalParallelLoci }),
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshFieldView();
    try {
      const res = await postNoemaRetire(locus.locusId, {
        drainActiveSessions: true,
        reason: "Retire work unit",
        ...(locus.hostId ? { targetHostId: locus.hostId } : {}),
      });
      if (!res.ok) {
        handleError(res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: locus.hostId || t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.retiredUnit", {
          unit: locus.locusId,
          remaining: res.data.remainingActiveLoci ?? "?",
        }),
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshFieldView();
    }
  }

  async function onMitosis(simulateCandidateFailure = false) {
    if (state.demoMode && state.noemaTopology) {
      const topo = state.noemaTopology;
      const startEpoch = Number(topo.currentFencingEpoch ?? 9);
      const endEpoch = simulateCandidateFailure ? startEpoch + 1 : startEpoch + 2;
      const nowIso = new Date().toISOString();
      const shadow = topo.loci.find((l) => l.role === "shadow" || l.role === "standby");
      const shadowId = shadow?.locusId || "locus-shadow-01";
      const primaryId = topo.primeLocusId || "locus-prime-01";
      const runId = `upgrade-demo-${String(demoMitosisCounter++).padStart(3, "0")}`;

      const run = simulateCandidateFailure
        ? {
            runId,
            fieldRootId: topo.fieldRootId,
            stage: "rolled_back_to_shadow",
            primaryLocusId: primaryId,
            shadowLocusId: shadowId,
            activeSovereignLocusId: shadowId,
            startEpoch,
            currentEpoch: endEpoch,
            droppedRequests: 0,
            handoverLatencyMs: 11,
            rolledBack: true,
            steps: [
              { stage: "shadow_spawning", timestamp: nowIso, detail: "Standby ready", fencingEpoch: startEpoch, durationMs: 4 },
              { stage: "checkpoint_streaming", timestamp: nowIso, detail: "State synced", fencingEpoch: startEpoch, durationMs: 6 },
              { stage: "shadow_acting_prime", timestamp: nowIso, detail: "Standby took over", fencingEpoch: endEpoch, durationMs: 5 },
              { stage: "rolled_back_to_shadow", timestamp: nowIso, detail: "Auto-rollback preserved zero downtime", fencingEpoch: endEpoch, durationMs: 11 },
            ],
            startedAt: nowIso,
            updatedAt: nowIso,
            summary: `Auto-rollback kept ${shadowId} active at Generation #${endEpoch} with 0 dropped requests.`,
          }
        : {
            runId,
            fieldRootId: topo.fieldRootId,
            stage: "primary_reclaimed",
            primaryLocusId: primaryId,
            shadowLocusId: shadowId,
            activeSovereignLocusId: primaryId,
            startEpoch,
            currentEpoch: endEpoch,
            droppedRequests: 0,
            handoverLatencyMs: 15,
            rolledBack: false,
            steps: [
              { stage: "shadow_spawning", timestamp: nowIso, detail: "Standby ready", fencingEpoch: startEpoch, durationMs: 5 },
              { stage: "checkpoint_streaming", timestamp: nowIso, detail: "State synced", fencingEpoch: startEpoch, durationMs: 7 },
              { stage: "shadow_acting_prime", timestamp: nowIso, detail: "Standby active", fencingEpoch: startEpoch + 1, durationMs: 6 },
              { stage: "primary_upgrading", timestamp: nowIso, detail: "Primary upgraded", fencingEpoch: startEpoch + 1, durationMs: 310 },
              { stage: "delta_sync_back", timestamp: nowIso, detail: "Delta merged", fencingEpoch: startEpoch + 1, durationMs: 6 },
              { stage: "primary_reclaimed", timestamp: nowIso, detail: "Primary restored", fencingEpoch: endEpoch, durationMs: 5 },
            ],
            startedAt: nowIso,
            updatedAt: nowIso,
            summary: `Live upgrade completed for ${primaryId} (Gen #${startEpoch} → #${endEpoch}) with 0 dropped requests.`,
          };

      topo.currentFencingEpoch = endEpoch;
      if (simulateCandidateFailure && shadow) {
        for (const l of topo.loci) {
          if (l.locusId === primaryId) l.role = "standby";
          if (l.locusId === shadowId) l.role = "acting_prime";
          l.fencingEpoch = endEpoch;
        }
        topo.primeLocusId = shadowId;
      } else {
        for (const l of topo.loci) {
          if (l.locusId === primaryId) l.role = "prime";
          else if (l.role === "acting_prime") l.role = "shadow";
          l.fencingEpoch = endEpoch;
        }
        topo.primeLocusId = primaryId;
      }
      topo.mitosisRuns = [run, ...(topo.mitosisRuns || [])].slice(0, 6);
      recomputeDemoSummary(topo);
      refreshFieldView();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: t("field.upgradeHeading"),
        state: "TASK_STATE_COMPLETED",
        text: run.summary,
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshFieldView();
    try {
      const res = await postNoemaMitosis({
        simulateCandidateFailure,
        keepShadowStandby: true,
        ...(state.selectedHarnessId ? { targetHostId: state.selectedHarnessId } : {}),
        reason: simulateCandidateFailure ? "Auto-rollback drill" : "Live zero-downtime upgrade",
      });
      if (!res.ok) {
        handleError(res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("field.upgradeHeading"),
        state: "TASK_STATE_COMPLETED",
        text: res.data.summary || `${t("field.upgradeHeading")}: ${t("field.upgradeZeroDrop")}`,
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshFieldView();
    }
  }

  return { refreshNoemaTopology, onSpawn, onPromote, onRetire, onMitosis };
}
