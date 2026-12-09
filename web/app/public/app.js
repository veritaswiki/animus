import {
  buildPeerPairCommand,
  createRemoteSession,
  deleteRemoteSession,
  fetchPreferences,
  patchPreferences,
} from "./api.js";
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
import { syncTier2WidgetsTheme } from "./genui.js";
import { getLocale, onLocaleChange, setLanguagePreference, t } from "./i18n/index.js";
import {
  $,
  createEmptyContextMeter,
  getLocalPreferencesTimestamp,
  saveLocalPreferences,
  state,
  syncActiveSessionSnapshot,
} from "./store.js";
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
import { renderComposerDock, renderComposerThinkingToggle } from "./views/mesh.js";
import { closeSessionMenu, refreshConnIndicator, renderSessionsSidebar } from "./views/sidebar.js";
import { createPacedStreamer } from "./views/streaming.js";
import { applyWorkbenchTab, renderAllWorkbenchPanels, renderChangesPanel } from "./views/workbench.js";

let stickyScroll = null;
const lazyCache = Object.create(null);
const loadLazy = (key, loader) => (lazyCache[key] ||= loader());

const loadMeshActions = () =>
  loadLazy("mesh", () =>
    import("./views/mesh-actions.js").then((mod) =>
      mod.createMeshActions({
        appendMessage,
        decideApproval: runtime.decideApproval,
        refreshWorkbench,
        refreshSidebar,
        refreshWorkspaceChanges: runtime.refreshWorkspaceChanges,
        refreshApprovals: runtime.refreshApprovals,
        getStickyScroll: () => stickyScroll,
        onRetryLive: () => void runtime.loadLiveFleet(),
        onOpenDemo: () => void runtime.enableDemoMode(true),
      }),
    ),
  );
const loadSettingsMod = () => loadLazy("settings", () => import("./views/settings.js"));
const loadArtifactMod = () => loadLazy("artifact", () => import("./views/artifact-drawer.js"));
const loadCmdMod = () =>
  loadLazy("cmd", () =>
    import("./views/command-palette.js").then((mod) => {
      mod.initCommandPaletteListeners();
      return mod;
    }),
  );
const loadNoemaActions = () =>
  loadLazy("noema", () =>
    import("./views/noema-actions.js").then((mod) =>
      mod.createNoemaActions({
        appendMessage,
        refreshFieldView: () => refreshWorkbench(),
        onRetryLive: () => void runtime.loadLiveFleet(),
        onOpenDemo: () => void runtime.enableDemoMode(true),
      }),
    ),
  );

const pacedStreamFlush = createPacedStreamer(() => renderChatStream(handleGenUiAction));
const appendMessage = (entry) => {
  appendChatMessage(entry, handleGenUiAction);
  syncActiveSessionSnapshot();
};
const persistInspectorVisible = (next) => void updatePreference({ inspectorVisible: next });
const ensureWorkbenchOpen = (tab) => {
  applyWorkbenchTab(tab);
  if (isNarrowDesktop() || !state.preferences.inspectorVisible) toggleRightWorkbench(persistInspectorVisible, true);
};
const closeArtifactOrDrawers = () => {
  if (lazyCache.artifact) void lazyCache.artifact.then((m) => m.closeArtifactDrawer());
  else closeDrawers();
};

function refreshWorkbench() {
  renderAllWorkbenchPanels({
    onRollover: runtime.handleContextRollover,
    onDecideApproval: runtime.decideApproval,
    onRefreshChanges: () => void runtime.refreshWorkspaceChanges(state.activeSessionId),
    selfPrHandlers: {
      onApprove: (run) => void loadMeshActions().then((a) => a.handleSelfPrDecision(run, "approve")),
      onReject: (run) => void loadMeshActions().then((a) => a.handleSelfPrDecision(run, "reject")),
      onHotReload: (run) => void loadMeshActions().then((a) => a.handleHotReload(run)),
    },
    noemaHandlers: {
      onSpawn: (count, role) => void loadNoemaActions().then((a) => a.onSpawn(count, role)),
      onPromote: (locus) => void loadNoemaActions().then((a) => a.onPromote(locus)),
      onRetire: (locus) => void loadNoemaActions().then((a) => a.onRetire(locus)),
      onMitosis: (sim) => void loadNoemaActions().then((a) => a.onMitosis(sim)),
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
      if (state.messages.length === 0) renderChatStream(handleGenUiAction);
    },
  });
}

async function handleDeleteSession(sess) {
  if (!sess) return;
  if (!state.demoMode && sess.remotePersisted !== false) void deleteRemoteSession(sess.id);
  state.sessions = state.sessions.filter((s) => s.id !== sess.id);
  if (state.activeSessionId === sess.id) {
    if (state.sessions.length > 0) await switchToSession(state.sessions[0]);
    else {
      state.activeSessionId = `sess-${Date.now().toString(36)}`;
      clearChatStream(handleGenUiAction);
    }
  }
  refreshSidebar();
  updateTopbarContext();
}

function refreshSidebar() {
  renderSessionsSidebar({
    onSelectSession: (sess) => void switchToSession(sess),
    onRenameSession: (sess, nextTitle) => {
      const trimmed = String(nextTitle || "").trim();
      if (!trimmed) return;
      sess.title = trimmed;
      sess.autoTitlePending = false;
      refreshSidebar();
      updateTopbarContext();
    },
    onForkSession: (sess) => void switchToSession(sess).then(() => loadMeshActions().then((a) => a.executeMeshAction("fork", ""))),
    onHotReloadSession: () => void loadMeshActions().then((a) => a.handleHotReload(null)),
    onOpsStatusSession: (sess) => {
      const h = state.harnesses.find((x) => x.harnessId === (sess.hostId || state.selectedHarnessId));
      if (h) void runtime.triggerOpsControl(h, "ops.status");
    },
    onReconnectSession: () => void runtime.connectHarnessWebSocket(),
    onDeleteSession: (sess) => void handleDeleteSession(sess),
    onArchiveSession: (sess) => void handleDeleteSession(sess),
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
  getNoemaActions: () => loadNoemaActions(),
});

async function updatePreference(patch, { syncServer = true } = {}) {
  state.preferences = { ...state.preferences, ...patch };
  saveLocalPreferences(state.preferences, { touch: syncServer });
  if (syncServer) void patchPreferences(patch);
  if (patch.theme !== undefined) {
    applyThemeMode(state.preferences.theme);
    syncTier2WidgetsTheme(resolveEffectiveTheme(state.preferences.theme));
  }
  if (patch.language !== undefined) await setLanguagePreference(state.preferences.language);
  if (patch.thinkingDisplay !== undefined) {
    document.documentElement.setAttribute("data-thinking-display", state.preferences.thinkingDisplay);
    refreshAllThinkingBlocks();
    renderComposerThinkingToggle();
  }
  if (patch.inspectorVisible !== undefined) {
    document.documentElement.setAttribute("data-inspector", state.preferences.inspectorVisible ? "visible" : "hidden");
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
  if (sess.hostId && state.harnesses.some((h) => h.harnessId === sess.hostId)) state.selectedHarnessId = sess.hostId;
  if (isMobileViewport()) closeDrawers();
  refreshSidebar();
  refreshComposer();
  refreshWorkbench();
  rebuildChatForLocale(handleGenUiAction);
  if (!state.demoMode) void runtime.refreshWorkspaceChanges(sess.id);
}

async function createNewSession() {
  syncActiveSessionSnapshot();
  const hostId = state.selectedHarnessId || state.harnesses[0]?.harnessId || "local";
  const host = state.harnesses.find((h) => h.harnessId === hostId);
  let id = `sess-${Date.now().toString(36)}`;
  let remotePersisted = false;
  if (!state.demoMode && state.apiMode === "daemon") {
    const created = await createRemoteSession({ provider: state.selectedProvider || "antigravity" });
    if (created.ok && (created.data?.sessionId || created.data?.session_id)) {
      id = created.data.sessionId || created.data.session_id;
      remotePersisted = true;
    }
  }
  const sess = {
    id,
    title: t("sidebar.newSession"),
    autoTitlePending: true,
    hostId,
    channel: host?.channel || "dev",
    branch: state.workspaceChanges?.branch || "main",
    status: "ok",
    remotePersisted,
    updatedAt: Date.now(),
    messages: [],
    touchedFiles: [],
    memoryItems: [],
    contextMeter: createEmptyContextMeter(),
  };
  state.sessions.unshift(sess);
  await switchToSession(sess);
  $("chat-input")?.focus();
}

async function handleGenUiAction(evt) {
  const { actionId, payload } = evt;
  if (actionId === "app.openDemo") return runtime.enableDemoMode(true);
  if (actionId === "app.openPair") return openPairModal();
  if (actionId === "demo.stream") return runtime.triggerDemoStream();
  if ((actionId === "chat.starter" || actionId === "chat.retry") && payload?.prompt) {
    stickyScroll?.pinAndScroll({ smooth: false });
    const actions = await loadMeshActions();
    return actions.executeMeshAction("prompt", payload.prompt, actionId === "chat.retry" ? { skipUserAppend: true } : undefined);
  }
  if (actionId === "artifact.open") {
    return (await loadArtifactMod()).openArtifactDrawer(payload, handleGenUiAction);
  }
  if (actionId === "tool.inspect") {
    const step = payload?.step || null;
    state.selectedToolStep = step;
    if (step?.target && Array.isArray(state.touchedFiles)) {
      const cleanTarget = String(step.target).split("#")[0];
      for (const file of state.touchedFiles) {
        if (file.path === cleanTarget || cleanTarget.endsWith(file.path) || file.path.endsWith(cleanTarget)) file.expanded = true;
      }
    }
    ensureWorkbenchOpen("changes");
    renderChangesPanel({ onRefreshChanges: () => void runtime.refreshWorkspaceChanges(state.activeSessionId) });
    return;
  }
  if (actionId === "demo.tier2") {
    const widget = runtime.getCachedDemoTier2() || (await import("./demo-fixtures.js")).createDemoFixtures(location.origin, getLocale()).tier2Widget;
    return (await loadArtifactMod()).openArtifactDrawer({ kind: "widget", widget }, handleGenUiAction);
  }
  if (actionId.startsWith("selfpr.inspect:")) return ensureWorkbenchOpen("approvals");
  if (actionId.startsWith("selfpr.approve:") || actionId.startsWith("selfpr.reject:")) {
    if (payload?.run) await (await loadMeshActions()).handleSelfPrDecision(payload.run, actionId.startsWith("selfpr.approve:") ? "approve" : "reject");
    return;
  }
  if (actionId.startsWith("selfpr.hot_reload:")) return (await loadMeshActions()).handleHotReload(payload?.run || null);
  if (actionId.startsWith("approve:") || actionId.startsWith("reject:")) {
    const [decision, id] = actionId.split(":");
    return runtime.decideApproval(id, decision === "approve" ? "approve" : "reject", "");
  }
  if (actionId === "ops.status") {
    const h = state.harnesses.find((x) => x.harnessId === state.selectedHarnessId);
    if (h) await runtime.triggerOpsControl(h, "ops.status");
    return;
  }
  appendMessage({
    role: "ROLE_AGENT",
    authorLabel: state.selectedHarnessId || t("chat.assistant"),
    text: t("demo.actionAck", { action: actionId, target: state.selectedHarnessId || "workspace" }),
    ts: Date.now(),
  });
}

const getSettingsHandlers = () => ({
  onUpdatePreference: (patch) => updatePreference(patch),
  onToggleDemo: () => runtime.enableDemoMode(!state.demoMode),
  onOpenPair: openPairModal,
  onAuthRefresh: () => runtime.loadLiveFleet(),
  onJumpApprovals: () => {
    applyWorkbenchTab("approvals");
    toggleRightWorkbench(persistInspectorVisible, true);
  },
  onRunFederation: runtime.handleRunFederation,
});

const getCommandPaletteHandlers = () => ({
  onNewSession: () => void createNewSession(),
  onSelectSession: (sess) => void switchToSession(sess),
  onSelectHost: (hostId) => void runtime.selectHarness(hostId),
  onSelectHostAgent: (hostId, ag) => {
    state.selectedAgentId = ag.agentId;
    state.selectedProvider = ag.provider;
    void runtime.selectHarness(hostId, ag);
  },
  onRunStreamDemo: () => void runtime.triggerDemoStream(),
  onToggleDemo: () => void runtime.enableDemoMode(!state.demoMode),
  onHotReload: () => void loadMeshActions().then((a) => a.handleHotReload(null)),
  onMitosisUpgrade: () => void loadNoemaActions().then((a) => a.onMitosis(false)),
  onSpawnUnit: () => void loadNoemaActions().then((a) => a.onSpawn(1, "fork")),
  onToggleStress: () => void runtime.enableDemoMode(true, { stress: !state.stressMode }),
  onUpdatePreference: (patch) => void updatePreference(patch),
  onToggleLeftSidebar: toggleLeftSidebar,
  onToggleWorkbench: () => toggleRightWorkbench(persistInspectorVisible),
  onOpenSettings: () => void loadSettingsMod().then((m) => m.openSettingsModal(getSettingsHandlers())),
  onOpenPair: openPairModal,
});

function wireEvents() {
  stickyScroll = initChatStickyScroll();
  const onClick = (id, fn) => $(id)?.addEventListener("click", fn);
  const onBackdrop = (id, fn) => $(id)?.addEventListener("click", (ev) => { if (ev.target === $(id)) fn(); });
  const openSettings = () => void loadSettingsMod().then((m) => m.openSettingsModal(getSettingsHandlers()));

  onClick("sidebar-toggle-btn", toggleLeftSidebar);
  onClick("workbench-toggle-btn", () => toggleRightWorkbench(persistInspectorVisible));
  onClick("workbench-close-btn", () => { closeDrawers(); syncLayoutVisibility(); });
  onClick("drawer-backdrop", () => { closeDrawers(); if (lazyCache.artifact) void lazyCache.artifact.then((m) => m.closeArtifactDrawer()); });
  onClick("artifact-close-btn", closeArtifactOrDrawers);
  onClick("new-session-btn", () => void createNewSession());
  onClick("demo-toggle-btn", () => void runtime.enableDemoMode(!state.demoMode));
  onClick("stream-demo-btn", () => void runtime.triggerDemoStream());
  onClick("cmd-open-btn", () => void loadCmdMod().then((m) => m.openCommandPalette(getCommandPaletteHandlers())));
  onClick("settings-open-btn", openSettings);
  onClick("conn-status-btn", openSettings);
  onClick("settings-close-btn", () => $("settings-modal")?.classList.remove("open"));
  onClick("pair-close-btn", closePairModal);
  onBackdrop("settings-modal", () => $("settings-modal")?.classList.remove("open"));
  onBackdrop("cmd-modal", () => $("cmd-modal")?.classList.remove("open"));
  onBackdrop("pair-modal", closePairModal);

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
    btn.addEventListener("click", () => {
      const tab = btn.dataset.animusPanel;
      applyWorkbenchTab(tab);
      if (state.demoMode) return;
      if (tab === "field" && !state.noemaTopology) void loadNoemaActions().then((a) => a.refreshNoemaTopology());
      else if (tab === "changes") void runtime.refreshWorkspaceChanges(state.activeSessionId);
      else if (tab === "approvals") void runtime.refreshApprovals(state.selectedHarnessId);
    });
  });

  onClick("composer-thinking-btn", () => {
    const order = ["auto_collapse", "always_hide", "always_expand"];
    void updatePreference({ thinkingDisplay: order[(order.indexOf(state.preferences.thinkingDisplay) + 1) % order.length] });
  });
  onClick("composer-send-btn", () => { if (state.activeRun) void loadMeshActions().then((a) => a.stopActiveRun()); });

  $("chat-form")?.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const actions = await loadMeshActions();
    if (state.activeRun) return actions.stopActiveRun();
    const input = $("chat-input");
    const text = input?.value?.trim() || "";
    if (!text) return;
    input.value = "";
    syncComposerSendState();
    stickyScroll?.pinAndScroll({ smooth: false });
    await actions.executeMeshAction(state.composerMode || "prompt", text);
  });

  $("chat-input")?.addEventListener("input", syncComposerSendState);
  $("chat-input")?.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && !ev.shiftKey && !ev.isComposing) {
      ev.preventDefault();
      if (!state.activeRun) $("chat-form")?.requestSubmit?.();
    }
  });
  window.matchMedia?.("(max-width: 768px)")?.addEventListener?.("change", () => setComposerMode(state.composerMode));

  document.querySelectorAll("[data-mesh-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (btn.dataset.meshMode) setComposerMode(btn.dataset.meshMode);
      $("chat-input")?.focus();
    });
  });

  onClick("pair-copy-btn", async () => {
    const cmdEl = $("pair-command");
    const cmd = cmdEl?.textContent || "";
    if (!cmd) return;
    const outcome = await copyTextWithFallback(cmd, cmdEl);
    const btn = $("pair-copy-btn");
    if (!btn || outcome === "empty") return;
    btn.textContent = outcome === "copied" ? t("chat.copied") : t("chat.copyManual");
    setTimeout(() => { btn.textContent = t("chat.copy"); }, 1500);
  });
  onClick("pair-generate-btn", () => {
    const channel = $("pair-channel")?.value || "dev";
    const suggestedId = $("pair-suggested-id")?.value?.trim() || "";
    const cmdEl = $("pair-command");
    if (cmdEl) cmdEl.textContent = buildPeerPairCommand(channel, suggestedId, location.origin);
    $("pair-result")?.classList.remove("hidden");
  });

  document.addEventListener("click", (ev) => {
    if (!ev.target.closest?.("#session-menu") && !ev.target.closest?.(".session-more-btn")) closeSessionMenu();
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
      else openSettings();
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
      if (lazyCache.artifact) void lazyCache.artifact.then((m) => m.closeArtifactDrawer());
    }
  });

  onLocaleChange(() => {
    updateDemoButtons();
    setComposerMode(state.composerMode);
    syncComposerSendState();
    if (state.demoMode && !state.streamingActive) {
      void runtime.enableDemoMode(true, { stress: state.stressMode });
    } else {
      refreshSidebar();
      refreshComposer();
      refreshWorkbench();
      rebuildChatForLocale(handleGenUiAction);
    }
    if (lazyCache.artifact) void lazyCache.artifact.then((m) => m.refreshArtifactDrawerLocale(handleGenUiAction));
    if ($("settings-modal")?.classList.contains("open") && lazyCache.settings) {
      void lazyCache.settings.then((m) => m.renderSettingsBody($("settings-search")?.value || "", getSettingsHandlers()));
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
    document.documentElement.removeAttribute("data-i18n-loading");
    return;
  }
  document.documentElement.removeAttribute("data-i18n-loading");

  void fetchPreferences().then(async (remote) => {
    if (!remote || typeof remote !== "object") return;
    const patch = {};
    for (const k of ["language", "theme", "thinkingDisplay"]) {
      if (remote[k] && remote[k] !== state.preferences[k]) patch[k] = remote[k];
    }
    if (typeof remote.inspectorVisible === "boolean" && remote.inspectorVisible !== state.preferences.inspectorVisible) {
      patch.inspectorVisible = remote.inspectorVisible;
    }
    if (!Object.keys(patch).length) return;
    const localTs = getLocalPreferencesTimestamp();
    const remoteTs = remote.updatedAt ? Date.parse(remote.updatedAt) : 0;
    if (localTs > 0 && (!Number.isFinite(remoteTs) || remoteTs <= localTs)) {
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
