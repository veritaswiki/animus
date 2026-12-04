/**
 * Interactive action controllers for Project NOEMA Field (Spawn, Promote, Retire,
 * Living Mitosis Upgrade & Auto-Rollback) supporting both Live Relay API and Demo Mode.
 */

import {
  fetchNoemaTopology,
  postNoemaMitosis,
  postNoemaPromote,
  postNoemaRetire,
  postNoemaSpawn,
} from "../api.js";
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
  refreshNoemaView,
  onRetryLive,
  onOpenDemo,
}) {
  async function refreshNoemaTopology() {
    if (state.demoMode) {
      refreshNoemaView();
      return;
    }
    try {
      const res = await fetchNoemaTopology();
      if (res.ok && res.data) {
        state.noemaTopology = res.data;
      }
      refreshNoemaView();
    } catch {
      // Non-fatal; fleet banner handles connectivity errors
    }
  }

  function handleError(title, status, data) {
    const detail = data?.detail || data?.error?.message || `Request failed (HTTP ${status})`;
    if (status >= 500) {
      showAppBanner({
        severity: "error",
        title: `HTTP ${status} — ${title}`,
        detail,
        onRetry: onRetryLive,
        onOpenDemo,
      });
    }
    appendMessage({
      role: "ROLE_AGENT",
      harnessId: state.selectedHarnessId || "noema-hub",
      state: "TASK_STATE_FAILED",
      text: `${title}: ${detail}`,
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
        const hostId = hosts[i % hosts.length];
        const locus = {
          locusId: `locus-${role}-${seq}`,
          fieldRootId: topo.fieldRootId,
          entityName: "NOEMA",
          hostId,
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
        };
        created.push(locus);
      }
      // Insert newly spawned loci right after sovereign loci so operator sees them immediately
      const insertIdx = topo.loci.findIndex(
        (l) => l.role !== "prime" && l.role !== "acting_prime",
      );
      if (insertIdx >= 0) {
        topo.loci.splice(insertIdx, 0, ...created);
      } else {
        topo.loci.push(...created);
      }
      recomputeDemoSummary(topo);
      refreshNoemaView();
      const noun = count === 1 ? "locus" : "loci";
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: "NOEMA Field",
        state: "TASK_STATE_COMPLETED",
        text: `[Demo] Spawned +${count} ${role} ${noun} with offline Ed25519 lineage delegation (${topo.totalParallelLoci} parallel loci active).`,
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshNoemaView();
    try {
      const res = await postNoemaSpawn({
        count,
        role,
        ...(state.selectedHarnessId ? { targetHostId: state.selectedHarnessId } : {}),
      });
      if (!res.ok) {
        handleError("NOEMA Spawn Failed", res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: state.selectedHarnessId || "NOEMA Field",
        state: "TASK_STATE_COMPLETED",
        text: `Spawned ${res.data.spawned?.length ?? count} ${role} loci at Fencing Epoch #${res.data.fencingEpoch ?? "?"} (${res.data.totalActiveLoci ?? "?"} active).`,
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshNoemaView();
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
          item.ratchetStep = (item.ratchetStep ?? 0) + 1;
        }
      }
      topo.currentFencingEpoch = nextEpoch;
      topo.primeLocusId = locus.locusId;
      topo.loci.sort((a, b) => (a.role === "prime" ? -1 : b.role === "prime" ? 1 : 0));
      recomputeDemoSummary(topo);
      refreshNoemaView();
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: "NOEMA Field",
        state: "TASK_STATE_COMPLETED",
        text: `[Demo] Promoted ${locus.locusId} (${locus.hostId}) to Prime sovereignty under Fencing Epoch #${nextEpoch}.`,
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshNoemaView();
    try {
      const res = await postNoemaPromote(locus.locusId, {
        drainPreviousPrime: true,
        reason: `Operator promoted ${locus.locusId} to Prime`,
        ...(locus.hostId ? { targetHostId: locus.hostId } : {}),
      });
      if (!res.ok) {
        handleError("NOEMA Promote Failed", res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: locus.hostId || "NOEMA Field",
        state: "TASK_STATE_COMPLETED",
        text: `Promoted ${locus.locusId} to Prime sovereignty under Fencing Epoch #${res.data.lease?.fencingEpoch ?? "?"}.`,
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshNoemaView();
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
      refreshNoemaView();
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: "NOEMA Field",
        state: "TASK_STATE_COMPLETED",
        text: `[Demo] Drained and retired ${locus.locusId} (${topo.totalParallelLoci} active parallel loci remaining).`,
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshNoemaView();
    try {
      const res = await postNoemaRetire(locus.locusId, {
        drainActiveSessions: true,
        reason: "Operator retired locus from NOEMA Field console",
        ...(locus.hostId ? { targetHostId: locus.hostId } : {}),
      });
      if (!res.ok) {
        handleError("NOEMA Retire Failed", res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: locus.hostId || "NOEMA Field",
        state: "TASK_STATE_COMPLETED",
        text: `Retired ${locus.locusId} (${res.data.remainingActiveLoci ?? "?"} active loci remaining).`,
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshNoemaView();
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
      const runId = `mitosis-demo-${String(demoMitosisCounter++).padStart(3, "0")}`;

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
              { stage: "shadow_spawning", timestamp: nowIso, detail: "Verified standby shadow locus", fencingEpoch: startEpoch, durationMs: 4 },
              { stage: "checkpoint_streaming", timestamp: nowIso, detail: "Streamed relay-blind checkpoint", fencingEpoch: startEpoch, durationMs: 6 },
              { stage: "shadow_acting_prime", timestamp: nowIso, detail: "Shadow assumed Acting Prime", fencingEpoch: endEpoch, durationMs: 5 },
              { stage: "rolled_back_to_shadow", timestamp: nowIso, detail: "Candidate failed probe; shadow retained Acting Prime", fencingEpoch: endEpoch, durationMs: 11 },
            ],
            startedAt: nowIso,
            updatedAt: nowIso,
            summary: `Simulated candidate probe failure: zero-downtime failover retained Acting Prime on ${shadowId} at Epoch #${endEpoch}.`,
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
              { stage: "shadow_spawning", timestamp: nowIso, detail: "Prepared standby shadow", fencingEpoch: startEpoch, durationMs: 5 },
              { stage: "checkpoint_streaming", timestamp: nowIso, detail: "Streamed E2EE checkpoint", fencingEpoch: startEpoch, durationMs: 7 },
              { stage: "shadow_acting_prime", timestamp: nowIso, detail: "Shadow served live traffic", fencingEpoch: startEpoch + 1, durationMs: 6 },
              { stage: "primary_upgrading", timestamp: nowIso, detail: "Upgraded primary binary", fencingEpoch: startEpoch + 1, durationMs: 310 },
              { stage: "delta_sync_back", timestamp: nowIso, detail: "Synced encrypted delta", fencingEpoch: startEpoch + 1, durationMs: 6 },
              { stage: "primary_reclaimed", timestamp: nowIso, detail: "Primary reclaimed sovereignty", fencingEpoch: endEpoch, durationMs: 5 },
            ],
            startedAt: nowIso,
            updatedAt: nowIso,
            summary: `Living Mitosis upgraded ${primaryId} across Epochs #${startEpoch} → #${startEpoch + 1} → #${endEpoch} with 0 dropped requests.`,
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
      refreshNoemaView();
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: "NOEMA Living Mitosis",
        state: "TASK_STATE_COMPLETED",
        text: `[Demo] ${run.summary}`,
        ts: Date.now(),
      });
      return;
    }

    state.noemaBusy = true;
    refreshNoemaView();
    try {
      const res = await postNoemaMitosis({
        simulateCandidateFailure,
        keepShadowStandby: true,
        ...(state.selectedHarnessId ? { targetHostId: state.selectedHarnessId } : {}),
        reason: simulateCandidateFailure
          ? "Operator auto-rollback readiness drill"
          : "Operator Living Mitosis zero-downtime upgrade",
      });
      if (!res.ok) {
        handleError("Living Mitosis Failed", res.status, res.data);
        return;
      }
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        harnessId: state.selectedHarnessId || "NOEMA Living Mitosis",
        state: "TASK_STATE_COMPLETED",
        text: res.data.summary || `Living Mitosis ${res.data.stage} (${res.data.droppedRequests ?? 0} dropped requests).`,
        ts: Date.now(),
      });
    } finally {
      state.noemaBusy = false;
      refreshNoemaView();
    }
  }

  return { refreshNoemaTopology, onSpawn, onPromote, onRetire, onMitosis };
}
