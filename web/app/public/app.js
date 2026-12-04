/**
 * Animus Flagship Web Console SPA entry point (zero-bundler native ES Modules).
 * Thin orchestrator connecting preferences/i18n, layout drawers, fleet runtime,
 * dual sidebars, streaming chat, Artifact drawer, Settings center, and ⌘K palette.
 */

import { fetchPreferences, patchPreferences, postCreateEnrollment } from "./api.js";
import { createFleetRuntime } from "./controllers/fleet-runtime.js";
import {
  closeDrawers,
  closePairModal,
  isMobileViewport,
  isNarrowDesktop,
  mountStaticIcons,
  openPairModal,
  setComposerMode,
  syncComposerSendState,
  syncLayoutVisibility,
  toggleLeftSidebar,
  toggleRightWorkbench,
  updateDemoButtons,
  updateTopbarContext,
} from "./controllers/layout.js";
import { getLocale, onLocaleChange, setLanguagePreference, t } from "./i18n/index.js";
import {
  $,
  createEmptyContextMeter,
  getLocalPreferencesTimestamp,
  saveLocalPreferences,
  state,
  syncActiveSessionSnapshot,
} from "./store.js";
import { syncTier2WidgetsTheme } from "./genui.js";
import { applyThemeMode, resolveEffectiveTheme } from "./theme.js";
import {
  appendChatMessage,
  clearChatStream,
  initChatStickyScroll,
  rebuildChatForLocale,
  refreshAllThinkingBlocks,
  renderChatStream,
} from "./views/chat.js";
import { copyTextWithFallback } from "./views/feedback.js";
import { createMeshActions } from "./views/mesh-actions.js";
import { renderComposerDock, renderComposerThinkingToggle } from "./views/mesh.js";
import { createNoemaActions } from "./views/noema-actions.js";
import { closeSessionMenu, refreshConnIndicator, renderSessionsSidebar } from "./views/sidebar.js";
import { createPacedStreamer } from "./views/streaming.js";
import {
  applyWorkbenchTab,
  renderAllWorkbenchPanels,
  renderChangesPanel,
} from "./views/workbench.js";

let stickyScroll = null;
let noemaActions = null;
let settingsModPromise = null;
let cmdModPromise = null;
let artifactModPromise = null;
let cmdListenersReady = false;

function loadSettingsMod() {
  if (!settingsModPromise) settingsModPromise = import("./views/settings.js");
  return settingsModPromise;
}

function loadCmdMod() {
  if (!cmdModPromise) {
    cmdModPromise = import("./views/command-palette.js").then((mod) => {
      if (!cmdListenersReady) {
        mod.initCommandPaletteListeners();
        cmdListenersReady = true;
      }
      return mod;
    });
  }
  return cmdModPromise;
}

function loadArtifactMod() {
  if (!artifactModPromise) artifactModPromise = import("./views/artifact-drawer.js");
  return artifactModPromise;
}

const pacedStreamFlush = createPacedStreamer(() => {
  renderChatStream(handleGenUiAction);
});

function appendMessage(entry) {
  appendChatMessage(entry, handleGenUiAction);
  syncActiveSessionSnapshot();
}

function persistInspectorVisible(next) {
  void updatePreference({ inspectorVisible: next });
}

function getSelfPrHandlers() {
  return {
    onApprove: (run) => void handleSelfPrDecision(run, "approve"),
    onReject: (run) => void handleSelfPrDecision(run, "reject"),
    onHotReload: (run) => void handleHotReload(run),
  };
}

function refreshWorkbench() {
  renderAllWorkbenchPanels({
    onRollover: runtime.handleContextRollover,
    onDecideApproval: runtime.decideApproval,
    selfPrHandlers: getSelfPrHandlers(),
    noemaHandlers: {
      ...(noemaActions || {}),
      onSelectHostAgent: (hostId, agent) => {
        state.selectedAgentId = agent.agentId;
        state.selectedProvider = agent.provider;
        void runtime.selectHarness(hostId, agent);
      },
    },
  });
}

function refreshComposer() {
  renderComposerDock({
    onSelectHost: (hostId) => void runtime.selectHarness(hostId),
    onSelectAgent: (agent) => {
      state.selectedAgentId = agent.agentId;
      state.selectedProvider = agent.provider;
      refreshWorkbench();
    },
  });
}

function refreshSidebar() {
  renderSessionsSidebar({
    onSelectSession: (sess) => void switchToSession(sess),
    onRenameSession: (sess, nextTitle) => {
      const trimmed = String(nextTitle || "").trim();
      if (!trimmed) return;
      sess.title = trimmed;
      refreshSidebar();
      updateTopbarContext();
    },
    onForkSession: (sess) => {
      void switchToSession(sess).then(() => executeMeshAction("fork", ""));
    },
    onHotReloadSession: () => void handleHotReload(null),
    onOpsStatusSession: (sess) => {
      const h = state.harnesses.find((x) => x.harnessId === (sess.hostId || state.selectedHarnessId));
      if (h) void runtime.triggerOpsControl(h, "ops.status");
    },
    onReconnectSession: () => void runtime.connectHarnessWebSocket(),
    onArchiveSession: (sess) => {
      state.sessions = state.sessions.filter((s) => s.id !== sess.id);
      if (state.activeSessionId === sess.id) {
        if (state.sessions.length > 0) {
          void switchToSession(state.sessions[0]);
        } else {
          state.activeSessionId = `sess-${Date.now()}`;
          clearChatStream(handleGenUiAction);
        }
      }
      refreshSidebar();
      updateTopbarContext();
    },
  });
  refreshConnIndicator();
  updateTopbarContext();
}

const runtime = createFleetRuntime({
  appendMessage,
  handleGenUiAction,
  pacedStreamFlush,
  getStickyScroll: () => stickyScroll,
  refreshSidebar,
  refreshComposer,
  refreshWorkbench,
  getNoemaActions: () => noemaActions,
});

const { handleSelfPrDecision, handleHotReload, executeMeshAction } = createMeshActions({
  appendMessage,
  decideApproval: runtime.decideApproval,
  refreshWorkbench,
  refreshSidebar,
  onRetryLive: () => void runtime.loadLiveFleet(),
  onOpenDemo: () => void runtime.enableDemoMode(true),
});

noemaActions = createNoemaActions({
  appendMessage,
  refreshFieldView: () => refreshWorkbench(),
  onRetryLive: () => void runtime.loadLiveFleet(),
  onOpenDemo: () => void runtime.enableDemoMode(true),
});

async function updatePreference(patch, { syncServer = true } = {}) {
  state.preferences = { ...state.preferences, ...patch };
  saveLocalPreferences(state.preferences, { touch: syncServer });

  if (syncServer) {
    // Always sync user preferences (even in Demo mode); silently ignores offline/HTTP failures.
    void patchPreferences(patch);
  }

  if (patch.theme !== undefined) {
    applyThemeMode(state.preferences.theme);
    syncTier2WidgetsTheme(resolveEffectiveTheme(state.preferences.theme));
  }
  if (patch.language !== undefined) {
    await setLanguagePreference(state.preferences.language);
  }
  if (patch.thinkingDisplay !== undefined) {
    document.documentElement.setAttribute("data-thinking-display", state.preferences.thinkingDisplay);
    refreshAllThinkingBlocks();
    renderComposerThinkingToggle();
  }
  if (patch.inspectorVisible !== undefined) {
    document.documentElement.setAttribute(
      "data-inspector",
      state.preferences.inspectorVisible ? "visible" : "hidden",
    );
    syncLayoutVisibility();
  }
}

async function switchToSession(sess) {
  if (!sess) return;
  syncActiveSessionSnapshot();
  state.activeSessionId = sess.id;
  state.messages = Array.isArray(sess.messages) ? sess.messages : [];
  state.touchedFiles = Array.isArray(sess.touchedFiles) ? sess.touchedFiles : [];
  state.memoryItems = Array.isArray(sess.memoryItems) ? sess.memoryItems : [];
  if (sess.contextMeter) state.contextMeter = { ...sess.contextMeter };
  if (sess.hostId && state.harnesses.some((h) => h.harnessId === sess.hostId)) {
    state.selectedHarnessId = sess.hostId;
  }
  if (isMobileViewport()) closeDrawers();
  refreshSidebar();
  refreshComposer();
  refreshWorkbench();
  rebuildChatForLocale(handleGenUiAction);
}

function createNewSession() {
  syncActiveSessionSnapshot();
  const hostId = state.selectedHarnessId || state.harnesses[0]?.harnessId || "local";
  const host = state.harnesses.find((h) => h.harnessId === hostId);
  const sess = {
    id: `sess-${Date.now().toString(36)}`,
    title: t("sidebar.newSession"),
    hostId,
    channel: host?.channel || "dev",
    branch: "main",
    status: "ok",
    updatedAt: Date.now(),
    messages: [],
    touchedFiles: [],
    memoryItems: [],
    contextMeter: createEmptyContextMeter(),
  };
  state.sessions.unshift(sess);
  void switchToSession(sess);
  $("chat-input")?.focus();
}

async function handleGenUiAction(evt) {
  if (evt.actionId === "app.openDemo") return runtime.enableDemoMode(true);
  if (evt.actionId === "app.openPair") return openPairModal();
  if (evt.actionId === "demo.stream") return runtime.triggerDemoStream();
  if (evt.actionId === "artifact.open") {
    const mod = await loadArtifactMod();
    mod.openArtifactDrawer(evt.payload, handleGenUiAction);
    return;
  }
  if (evt.actionId === "tool.inspect") {
    const step = evt.payload?.step || null;
    state.selectedToolStep = step;
    if (step?.target && Array.isArray(state.touchedFiles)) {
      const cleanTarget = String(step.target).split("#")[0];
      for (const file of state.touchedFiles) {
        if (file.path === cleanTarget || cleanTarget.endsWith(file.path) || file.path.endsWith(cleanTarget)) {
          file.expanded = true;
        }
      }
    }
    applyWorkbenchTab("changes");
    renderChangesPanel();
    if (isNarrowDesktop() || !state.preferences.inspectorVisible) {
      toggleRightWorkbench(persistInspectorVisible, true);
    }
    return;
  }
  if (evt.actionId === "demo.tier2") {
    let widget = runtime.getCachedDemoTier2();
    if (!widget) {
      const mod = await import("./demo-fixtures.js");
      widget = mod.createDemoFixtures(location.origin, getLocale()).tier2Widget;
    }
    const mod = await loadArtifactMod();
    mod.openArtifactDrawer({ kind: "widget", widget }, handleGenUiAction);
    return;
  }
  if (evt.actionId.startsWith("selfpr.inspect:")) {
    applyWorkbenchTab("approvals");
    if (isNarrowDesktop() || !state.preferences.inspectorVisible) {
      toggleRightWorkbench(persistInspectorVisible, true);
    }
    return;
  }
  if (evt.actionId.startsWith("selfpr.approve:") || evt.actionId.startsWith("selfpr.reject:")) {
    const decision = evt.actionId.startsWith("selfpr.approve:") ? "approve" : "reject";
    if (evt.payload?.run) await handleSelfPrDecision(evt.payload.run, decision);
    return;
  }
  if (evt.actionId.startsWith("selfpr.hot_reload:")) {
    await handleHotReload(evt.payload?.run || null);
    return;
  }
  if (evt.actionId.startsWith("approve:") || evt.actionId.startsWith("reject:")) {
    const [decision, id] = evt.actionId.split(":");
    await runtime.decideApproval(id, decision === "approve" ? "approve" : "reject", "");
    return;
  }
  if (evt.actionId === "ops.status") {
    const h = state.harnesses.find((x) => x.harnessId === state.selectedHarnessId);
    if (h) await runtime.triggerOpsControl(h, "ops.status");
    return;
  }
  appendMessage({
    role: "ROLE_AGENT",
    authorLabel: state.selectedHarnessId || t("chat.assistant"),
    text: t("demo.actionAck", { action: evt.actionId, target: state.selectedHarnessId || "workspace" }),
    ts: Date.now(),
  });
}

function getSettingsHandlers() {
  return {
    onUpdatePreference: (patch) => updatePreference(patch),
    onToggleDemo: () => runtime.enableDemoMode(!state.demoMode),
    onOpenPair: openPairModal,
    onJumpApprovals: () => {
      applyWorkbenchTab("approvals");
      toggleRightWorkbench(persistInspectorVisible, true);
    },
    onRunFederation: runtime.handleRunFederation,
  };
}

function getCommandPaletteHandlers() {
  return {
    onNewSession: createNewSession,
    onSelectSession: (sess) => void switchToSession(sess),
    onSelectHost: (hostId) => void runtime.selectHarness(hostId),
    onSelectHostAgent: (hostId, ag) => {
      state.selectedAgentId = ag.agentId;
      state.selectedProvider = ag.provider;
      void runtime.selectHarness(hostId, ag);
    },
    onRunStreamDemo: () => void runtime.triggerDemoStream(),
    onToggleDemo: () => void runtime.enableDemoMode(!state.demoMode),
    onHotReload: () => void handleHotReload(null),
    onMitosisUpgrade: () => void noemaActions.onMitosis(false),
    onSpawnUnit: () => void noemaActions.onSpawn(1, "fork"),
    onToggleStress: () => void runtime.enableDemoMode(true, { stress: !state.stressMode }),
    onUpdatePreference: (patch) => void updatePreference(patch),
    onToggleLeftSidebar: toggleLeftSidebar,
    onToggleWorkbench: () => toggleRightWorkbench(persistInspectorVisible),
    onOpenSettings: () => void loadSettingsMod().then((m) => m.openSettingsModal(getSettingsHandlers())),
    onOpenPair: openPairModal,
  };
}

function wireEvents() {
  stickyScroll = initChatStickyScroll();

  $("sidebar-toggle-btn")?.addEventListener("click", toggleLeftSidebar);
  $("workbench-toggle-btn")?.addEventListener("click", () => toggleRightWorkbench(persistInspectorVisible));
  $("workbench-close-btn")?.addEventListener("click", () => {
    closeDrawers();
    syncLayoutVisibility();
  });
  $("drawer-backdrop")?.addEventListener("click", () => {
    closeDrawers();
    if (artifactModPromise) void artifactModPromise.then((m) => m.closeArtifactDrawer());
  });
  $("artifact-close-btn")?.addEventListener("click", () => {
    if (artifactModPromise) void artifactModPromise.then((m) => m.closeArtifactDrawer());
    else closeDrawers();
  });
  $("new-session-btn")?.addEventListener("click", createNewSession);
  $("demo-toggle-btn")?.addEventListener("click", () => void runtime.enableDemoMode(!state.demoMode));
  $("stream-demo-btn")?.addEventListener("click", () => void runtime.triggerDemoStream());
  $("cmd-open-btn")?.addEventListener("click", () =>
    void loadCmdMod().then((m) => m.openCommandPalette(getCommandPaletteHandlers())),
  );
  $("settings-open-btn")?.addEventListener("click", () =>
    void loadSettingsMod().then((m) => m.openSettingsModal(getSettingsHandlers())),
  );
  $("settings-close-btn")?.addEventListener("click", () =>
    $("settings-modal")?.classList.remove("open"),
  );
  $("conn-status-btn")?.addEventListener("click", () =>
    void loadSettingsMod().then((m) => m.openSettingsModal(getSettingsHandlers())),
  );

  $("settings-modal")?.addEventListener("click", (ev) => {
    if (ev.target === $("settings-modal")) $("settings-modal")?.classList.remove("open");
  });
  $("cmd-modal")?.addEventListener("click", (ev) => {
    if (ev.target === $("cmd-modal")) $("cmd-modal")?.classList.remove("open");
  });
  $("pair-modal")?.addEventListener("click", (ev) => {
    if (ev.target === $("pair-modal")) closePairModal();
  });
  $("settings-search")?.addEventListener("input", (ev) => {
    void loadSettingsMod().then((m) => m.renderSettingsBody(ev.target.value, getSettingsHandlers()));
  });

  document.querySelectorAll("[data-channel-filter]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.channelFilter = btn.dataset.channelFilter || "all";
      document.querySelectorAll("[data-channel-filter]").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      refreshSidebar();
    });
  });

  document.querySelectorAll("[data-animus-panel]").forEach((btn) => {
    btn.addEventListener("click", () => applyWorkbenchTab(btn.dataset.animusPanel));
  });

  $("composer-thinking-btn")?.addEventListener("click", () => {
    const order = ["auto_collapse", "always_hide", "always_expand"];
    const next = order[(order.indexOf(state.preferences.thinkingDisplay) + 1) % order.length];
    void updatePreference({ thinkingDisplay: next });
  });

  $("chat-form")?.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const input = $("chat-input");
    const text = input?.value?.trim() || "";
    if (!text) return;
    input.value = "";
    syncComposerSendState();
    stickyScroll?.pinAndScroll({ smooth: false });
    await executeMeshAction(state.composerMode || "prompt", text);
  });

  $("chat-input")?.addEventListener("input", syncComposerSendState);
  $("chat-input")?.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && !ev.shiftKey && !ev.isComposing) {
      ev.preventDefault();
      $("chat-form")?.requestSubmit?.();
    }
  });
  window.matchMedia?.("(max-width: 768px)")?.addEventListener?.("change", () => {
    setComposerMode(state.composerMode);
  });

  document.querySelectorAll("[data-mesh-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (btn.dataset.meshMode) setComposerMode(btn.dataset.meshMode);
      $("chat-input")?.focus();
    });
  });

  document.querySelectorAll("[data-mesh-action]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const action = btn.dataset.meshAction;
      if (!action) return;
      const text = $("chat-input")?.value?.trim() || "";
      await executeMeshAction(action, text);
    });
  });

  $("pair-close-btn")?.addEventListener("click", closePairModal);
  $("pair-copy-btn")?.addEventListener("click", async () => {
    const cmdEl = $("pair-command");
    const cmd = cmdEl?.textContent || "";
    if (!cmd) return;
    const outcome = await copyTextWithFallback(cmd, cmdEl);
    const btn = $("pair-copy-btn");
    if (!btn || outcome === "empty") return;
    btn.textContent = outcome === "copied" ? t("chat.copied") : t("chat.copyManual");
    setTimeout(() => {
      btn.textContent = t("chat.copy");
    }, 1500);
  });
  $("pair-generate-btn")?.addEventListener("click", async () => {
    const channel = $("pair-channel").value;
    const suggestedId = $("pair-suggested-id").value.trim() || undefined;
    if (state.demoMode) {
      $("pair-command").textContent =
        `animus relay enroll --hub ${location.origin} --channel ${channel}${suggestedId ? ` --id ${suggestedId}` : ""} --token <one-time-demo-token>`;
      $("pair-result").classList.remove("hidden");
      return;
    }
    const { ok, status, data } = await postCreateEnrollment(channel, suggestedId);
    $("pair-command").textContent = ok
      ? `animus relay enroll --hub ${location.origin} --channel ${data.channel}${data.suggestedId ? ` --id ${data.suggestedId}` : ""} --token ${data.token}`
      : `ERROR (${status}): ${data.error || "failed"}`;
    $("pair-result").classList.remove("hidden");
  });

  document.addEventListener("click", (ev) => {
    if (!ev.target.closest?.("#session-menu") && !ev.target.closest?.(".session-more-btn")) {
      closeSessionMenu();
    }
  });

  document.addEventListener("keydown", (ev) => {
    const mod = ev.metaKey || ev.ctrlKey;
    if (mod && ev.key.toLowerCase() === "k") {
      ev.preventDefault();
      if ($("cmd-modal")?.classList.contains("open")) $("cmd-modal")?.classList.remove("open");
      else void loadCmdMod().then((m) => m.openCommandPalette(getCommandPaletteHandlers()));
      return;
    }
    if (mod && ev.key === ",") {
      ev.preventDefault();
      if ($("settings-modal")?.classList.contains("open")) $("settings-modal")?.classList.remove("open");
      else void loadSettingsMod().then((m) => m.openSettingsModal(getSettingsHandlers()));
      return;
    }
    if (mod && ev.shiftKey && (ev.key === "\\" || ev.key === "|")) {
      ev.preventDefault();
      toggleRightWorkbench(persistInspectorVisible);
      return;
    }
    if (ev.key === "Escape") {
      closeSessionMenu();
      $("cmd-modal")?.classList.remove("open");
      $("settings-modal")?.classList.remove("open");
      closePairModal();
      closeDrawers();
      if (artifactModPromise) void artifactModPromise.then((m) => m.closeArtifactDrawer());
    }
  });

  onLocaleChange(() => {
    updateDemoButtons();
    setComposerMode(state.composerMode);
    if (state.demoMode && !state.streamingActive) {
      void runtime.enableDemoMode(true, { stress: state.stressMode });
    } else {
      refreshSidebar();
      refreshComposer();
      refreshWorkbench();
      rebuildChatForLocale(handleGenUiAction);
    }
    if (artifactModPromise) {
      void artifactModPromise.then((m) => m.refreshArtifactDrawerLocale(handleGenUiAction));
    }
    if ($("settings-modal")?.classList.contains("open") && settingsModPromise) {
      void settingsModPromise.then((m) =>
        m.renderSettingsBody($("settings-search")?.value || "", getSettingsHandlers()),
      );
    }
  });
}

async function boot() {
  mountStaticIcons();
  applyThemeMode(state.preferences.theme);
  await setLanguagePreference(state.preferences.language);
  document.documentElement.setAttribute("data-thinking-display", state.preferences.thinkingDisplay);
  syncLayoutVisibility();
  wireEvents();
  setComposerMode(state.composerMode);
  syncComposerSendState();
  applyWorkbenchTab("pulse");

  const params = new URLSearchParams(location.search);
  const wantStress = params.get("break_ui") === "1";
  const wantDemo = params.get("demo") === "1" || wantStress;

  if (wantDemo) {
    await runtime.enableDemoMode(true, { stress: wantStress });
    return;
  }

  void fetchPreferences().then(async (remote) => {
    if (!remote || typeof remote !== "object") return;
    const patch = {};
    if (remote.language && remote.language !== state.preferences.language) patch.language = remote.language;
    if (remote.theme && remote.theme !== state.preferences.theme) patch.theme = remote.theme;
    if (remote.thinkingDisplay && remote.thinkingDisplay !== state.preferences.thinkingDisplay) {
      patch.thinkingDisplay = remote.thinkingDisplay;
    }
    if (
      typeof remote.inspectorVisible === "boolean" &&
      remote.inspectorVisible !== state.preferences.inspectorVisible
    ) {
      patch.inspectorVisible = remote.inspectorVisible;
    }
    if (Object.keys(patch).length === 0) return;

    const localTs = getLocalPreferencesTimestamp();
    const remoteTs = remote.updatedAt ? Date.parse(remote.updatedAt) : 0;
    if (localTs > 0 && (!Number.isFinite(remoteTs) || remoteTs <= localTs)) {
      // Preserve explicit local preference; quietly bring server up to date without bouncing UI.
      void patchPreferences({
        language: state.preferences.language,
        theme: state.preferences.theme,
        thinkingDisplay: state.preferences.thinkingDisplay,
        inspectorVisible: state.preferences.inspectorVisible,
      });
      return;
    }

    await updatePreference(patch, { syncServer: false });
  });

  await runtime.loadLiveFleet();
}

void boot();
