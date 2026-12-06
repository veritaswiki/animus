/**
 * Responsive shell layout, drawer visibility, topbar context, and Send/Stop button sync.
 */

import { t } from "../i18n/index.js";
import { $, getActiveSession, state } from "../store.js";
import { createIcon } from "../views/icons.js";

export function isNarrowDesktop() {
  return typeof window !== "undefined" && window.innerWidth <= 1279;
}

export function isMobileViewport() {
  return typeof window !== "undefined" && window.innerWidth <= 768;
}

export function closeDrawers() {
  state.leftDrawerOpen = false;
  state.rightDrawerOpen = false;
  $("sidebar-left")?.classList.remove("drawer-open");
  $("pane-workbench")?.classList.remove("drawer-open");
  $("artifact-drawer")?.classList.remove("open");
  $("drawer-backdrop")?.classList.remove("open");
}

export function syncLayoutVisibility() {
  const body = $("app-body");
  if (!body) return;
  const lc = Boolean(state.leftCollapsed);
  const rc = !state.preferences.inspectorVisible;
  body.classList.toggle("left-collapsed", lc);
  body.classList.toggle("right-collapsed", rc);
  const setHidden = (id, h) => { const el = $(id); if (el) { el.inert = h; el.setAttribute("aria-hidden", String(h)); } };
  setHidden("sidebar-left", !isMobileViewport() && lc);
  setHidden("pane-workbench", !isNarrowDesktop() && rc);

  const wbBtn = $("workbench-toggle-btn");
  if (wbBtn) {
    const active = isNarrowDesktop()
      ? state.rightDrawerOpen
      : Boolean(state.preferences.inspectorVisible);
    wbBtn.classList.toggle("btn-active", active);
  }
}

export function toggleLeftSidebar() {
  if (isMobileViewport()) {
    const next = !state.leftDrawerOpen;
    closeDrawers();
    state.leftDrawerOpen = next;
    $("sidebar-left")?.classList.toggle("drawer-open", next);
    $("drawer-backdrop")?.classList.toggle("open", next);
    return;
  }
  state.leftCollapsed = !state.leftCollapsed;
  syncLayoutVisibility();
}

export function toggleRightWorkbench(onPersistVisible, forceOpen = null) {
  if (isNarrowDesktop()) {
    const next = forceOpen !== null ? Boolean(forceOpen) : !state.rightDrawerOpen;
    closeDrawers();
    state.rightDrawerOpen = next;
    $("pane-workbench")?.classList.toggle("drawer-open", next);
    $("drawer-backdrop")?.classList.toggle("open", next);
    syncLayoutVisibility();
    return;
  }
  const next = forceOpen !== null ? Boolean(forceOpen) : !state.preferences.inspectorVisible;
  onPersistVisible?.(next);
}

export function updateTopbarContext() {
  const sess = getActiveSession();
  const host = state.harnesses.find((h) => h.harnessId === state.selectedHarnessId);
  const titleEl = $("active-session-title");
  const metaEl = $("active-session-meta");
  if (titleEl) {
    titleEl.textContent = sess?.title || host?.displayName || host?.harnessId || t("app.title");
    titleEl.title = titleEl.textContent;
  }
  if (metaEl) {
    const parts = [
      host?.harnessId || sess?.hostId || "",
      host?.channel || sess?.channel || "",
      state.stressMode ? t("demo.stressActive") : "",
    ].filter(Boolean);
    metaEl.textContent = parts.join(" · ");
  }
}

export function setComposerMode(mode) {
  const next = mode === "steer" ? "steer" : "prompt";
  state.composerMode = next;
  document.querySelectorAll("[data-mesh-mode]").forEach((btn) => {
    const isActive = btn.dataset.meshMode === next;
    btn.classList.toggle("active", isActive);
    btn.setAttribute("aria-pressed", String(isActive));
  });
  const input = $("chat-input");
  if (input) {
    input.placeholder =
      next === "steer"
        ? t("composer.placeholderSteer")
        : isMobileViewport()
          ? t("composer.placeholderPromptMobile")
          : t("composer.placeholderPrompt");
  }
}

export function syncComposerSendState() {
  const sendBtn = $("composer-send-btn");
  const input = $("chat-input");
  if (!sendBtn) return;

  if (state.activeRun) {
    sendBtn.type = "button";
    sendBtn.className = "btn btn-stop btn-sm";
    sendBtn.textContent = t("composer.actionInterrupt");
    sendBtn.dataset.mode = "stop";
    sendBtn.disabled = false;
    return;
  }

  sendBtn.type = "submit";
  sendBtn.className = "btn btn-primary btn-sm";
  sendBtn.textContent = t("composer.send");
  sendBtn.dataset.mode = "send";
  const hasText = Boolean(input?.value?.trim());
  sendBtn.disabled = !hasText;
}

export function updateDemoButtons() {
  const demoBtn = $("demo-toggle-btn");
  const streamBtn = $("stream-demo-btn");
  if (demoBtn) demoBtn.textContent = state.demoMode ? t("nav.demoExit") : t("nav.demoStart");
  if (streamBtn) {
    streamBtn.classList.toggle("hidden", !state.demoMode);
    streamBtn.textContent = t("nav.streamDemo");
  }
}

export function openPairModal() {
  $("pair-modal")?.classList.add("open");
  $("pair-result")?.classList.add("hidden");
}

export function closePairModal() {
  $("pair-modal")?.classList.remove("open");
}

export function mountStaticIcons() {
  $("sidebar-toggle-btn")?.appendChild(createIcon("sidebarLeft", 16));
  const wbBtn = $("workbench-toggle-btn");
  if (wbBtn) wbBtn.prepend(createIcon("sidebarRight", 16));
  $("workbench-close-btn")?.appendChild(createIcon("close", 15));
  $("cmd-open-icon")?.appendChild(createIcon("search", 16));
  $("jump-latest-icon")?.appendChild(createIcon("arrowDown", 13));
  $("mesh-host-chev")?.appendChild(createIcon("chevronDown", 12));
  $("mesh-agent-chev")?.appendChild(createIcon("chevronDown", 12));
  $("settings-open-btn")?.appendChild(createIcon("settings", 16));
  $("new-session-icon")?.appendChild(createIcon("plus", 14));
  $("settings-search-icon")?.appendChild(createIcon("search", 15));
  $("cmd-search-icon")?.appendChild(createIcon("search", 15));
}
