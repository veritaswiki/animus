/**
 * Interactive action controllers for Parallel Work Units & Zero-Downtime Upgrades
 * (Spawn, Promote, Retire, Live Upgrade & Auto-Rollback Drill).
 * Demo-mode topology mutations load lazily from `../demo-noema.js` on demand.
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

  async function runBusy(fn) {
    state.noemaBusy = true;
    refreshFieldView();
    try {
      await fn();
    } finally {
      state.noemaBusy = false;
      refreshFieldView();
    }
  }

  async function onSpawn(count = 1, role = "fork") {
    if (state.demoMode && state.noemaTopology) {
      const { demoSpawnLoci } = await import("../demo-noema.js");
      const total = demoSpawnLoci(state.noemaTopology, count, role);
      refreshFieldView();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.spawnedUnits", { count, total }),
        ts: Date.now(),
      });
      return;
    }

    await runBusy(async () => {
      const res = await postNoemaSpawn({
        count,
        role,
        ...(state.selectedHarnessId ? { targetHostId: state.selectedHarnessId } : {}),
      });
      if (!res.ok) return handleError(res.status, res.data);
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
    });
  }

  async function onPromote(locus) {
    if (!locus?.locusId) return;
    if (state.demoMode && state.noemaTopology) {
      const { demoPromoteLocus } = await import("../demo-noema.js");
      const epoch = demoPromoteLocus(state.noemaTopology, locus.locusId);
      refreshFieldView();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.promotedUnit", { unit: locus.locusId, epoch }),
        ts: Date.now(),
      });
      return;
    }

    await runBusy(async () => {
      const res = await postNoemaPromote(locus.locusId, {
        drainPreviousPrime: true,
        reason: `Promote ${locus.locusId} to primary`,
        ...(locus.hostId ? { targetHostId: locus.hostId } : {}),
      });
      if (!res.ok) return handleError(res.status, res.data);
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
    });
  }

  async function onRetire(locus) {
    if (!locus?.locusId) return;
    if (state.demoMode && state.noemaTopology) {
      const { demoRetireLocus } = await import("../demo-noema.js");
      const remaining = demoRetireLocus(state.noemaTopology, locus.locusId);
      refreshFieldView();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: t("field.heading"),
        state: "TASK_STATE_COMPLETED",
        text: t("demo.retiredUnit", { unit: locus.locusId, remaining }),
        ts: Date.now(),
      });
      return;
    }

    await runBusy(async () => {
      const res = await postNoemaRetire(locus.locusId, {
        drainActiveSessions: true,
        reason: "Retire work unit",
        ...(locus.hostId ? { targetHostId: locus.hostId } : {}),
      });
      if (!res.ok) return handleError(res.status, res.data);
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
    });
  }

  async function onMitosis(simulateCandidateFailure = false) {
    if (state.demoMode && state.noemaTopology) {
      const { demoRunMitosis } = await import("../demo-noema.js");
      const run = demoRunMitosis(state.noemaTopology, simulateCandidateFailure, (rolledBack, params) =>
        rolledBack ? t("demo.upgradeRollbackSummary", params) : t("demo.upgradeSuccessSummary", params),
      );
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

    await runBusy(async () => {
      const res = await postNoemaMitosis({
        simulateCandidateFailure,
        keepShadowStandby: true,
        ...(state.selectedHarnessId ? { targetHostId: state.selectedHarnessId } : {}),
        reason: simulateCandidateFailure ? "Auto-rollback drill" : "Live zero-downtime upgrade",
      });
      if (!res.ok) return handleError(res.status, res.data);
      await refreshNoemaTopology();
      appendMessage({
        role: "ROLE_AGENT",
        authorLabel: state.selectedHarnessId || t("field.upgradeHeading"),
        state: "TASK_STATE_COMPLETED",
        text: res.data.summary || `${t("field.upgradeHeading")}: ${t("field.upgradeZeroDrop")}`,
        ts: Date.now(),
      });
    });
  }

  return { refreshNoemaTopology, onSpawn, onPromote, onRetire, onMitosis };
}
