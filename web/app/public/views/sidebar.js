/**
 * Minimalist Left Sessions & Parallel Work Units Sidebar (Orca + T3 discipline).
 *
 * Each row shows ONLY:
 * - 6px semantic status dot
 * - Clear single-line title + muted secondary line (host · branch/channel · relative time)
 * - Hover/focus-within solid-background gradient fade mask revealing 1 `⋯` action button
 *   opening an anchored context menu popover (zero text collision, zero pill clutter).
 */

import { t } from "../i18n/index.js";
import { $, state } from "../store.js";
import { createIcon } from "./icons.js";

let openMenuSessionId = null;

function formatRelativeTime(ts) {
  if (!ts) return t("sidebar.justNow");
  const diffSec = Math.max(0, Math.round((Date.now() - ts) / 1000));
  if (diffSec < 10) return t("sidebar.justNow");
  if (diffSec < 60) return t("sidebar.secondsAgo", { n: diffSec });
  const mins = Math.round(diffSec / 60);
  if (mins < 60) return t("sidebar.minutesAgo", { n: mins });
  return t("sidebar.hoursAgo", { n: Math.round(mins / 60) });
}

function resolveDotClass(status) {
  switch (status) {
    case "running":
      return "running";
    case "approval":
      return "approval";
    case "error":
      return "danger";
    case "offline":
      return "";
    default:
      return "ok";
  }
}

export function setConnStatus(labelKey, online, params = null) {
  state.connLabelKey = labelKey;
  state.connLabelParams = params;
  state.connOnline = Boolean(online);
  refreshConnIndicator();
}

export function refreshConnIndicator() {
  const dot = $("conn-dot");
  const label = $("conn-label");
  if (dot) {
    dot.className = `status-dot ${state.connOnline ? "online" : ""}`.trim();
  }
  if (label) {
    label.textContent = t(state.connLabelKey || "conn.connecting", state.connLabelParams || undefined);
  }
}

export function closeSessionMenu() {
  openMenuSessionId = null;
  const menu = $("session-menu");
  if (menu) {
    menu.classList?.add("hidden");
    menu.textContent = "";
  }
  document.querySelectorAll?.(".session-row.menu-open").forEach((r) => {
    r.classList.remove("menu-open");
  });
}

function openSessionMenu(anchorBtn, session, handlers) {
  const menu = $("session-menu");
  if (!menu) return;
  if (openMenuSessionId === session.id) {
    closeSessionMenu();
    return;
  }
  closeSessionMenu();
  openMenuSessionId = session.id;
  anchorBtn.closest?.(".session-row")?.classList.add("menu-open");

  const items = [
    { label: t("sidebar.actionRename"), action: () => handlers.onRenameSession?.(session) },
    { label: t("sidebar.actionFork"), action: () => handlers.onForkSession?.(session) },
    { label: t("sidebar.actionHotReload"), action: () => handlers.onHotReloadSession?.(session) },
    { label: t("sidebar.actionOpsStatus"), action: () => handlers.onOpsStatusSession?.(session) },
    { label: t("sidebar.actionReconnect"), action: () => handlers.onReconnectSession?.(session) },
    {
      label: t("sidebar.actionArchive"),
      danger: true,
      action: () => handlers.onArchiveSession?.(session),
    },
  ];

  menu.textContent = "";
  for (const item of items) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `popover-item${item.danger ? " danger" : ""}`;
    btn.setAttribute("role", "menuitem");
    btn.textContent = item.label;
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      closeSessionMenu();
      item.action();
    });
    menu.appendChild(btn);
  }

  menu.classList.remove("hidden");
  const rect = anchorBtn.getBoundingClientRect();
  const top = Math.min(rect.bottom + 4, Math.max(8, window.innerHeight - 230));
  const left = Math.min(rect.left, Math.max(8, window.innerWidth - 200));
  menu.style.top = `${top}px`;
  menu.style.left = `${left}px`;
}

export function renderSessionsSidebar(handlers = {}) {
  const container = $("session-list");
  if (!container) return;
  container.textContent = "";

  const filtered = state.sessions.filter(
    (s) => state.channelFilter === "all" || s.channel === state.channelFilter,
  );

  if (filtered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "muted";
    empty.style.padding = "12px 8px";
    empty.textContent =
      state.sessions.length > 0 ? t("sidebar.emptyFilter") : t("sidebar.empty");
    container.appendChild(empty);
    return;
  }

  for (const sess of filtered) {
    const row = document.createElement("div");
    const isSelected = state.activeSessionId === sess.id;
    row.className = `session-row${isSelected ? " selected" : ""}`;
    row.setAttribute("role", "listitem");
    row.tabIndex = 0;
    row.dataset.sessionId = sess.id;

    const dot = document.createElement("span");
    dot.className = `status-dot ${resolveDotClass(sess.status)}`.trim();

    const main = document.createElement("div");
    main.className = "session-row-main";
    const titleEl = document.createElement("div");
    titleEl.className = "session-row-title";
    titleEl.textContent = sess.title || sess.id;
    titleEl.title = sess.title || sess.id;

    const metaParts = [
      sess.hostId || "local",
      sess.branch || sess.channel || "dev",
      formatRelativeTime(sess.updatedAt),
    ].filter(Boolean);
    const metaEl = document.createElement("div");
    metaEl.className = "session-row-meta tabular";
    metaEl.textContent = metaParts.join(" · ");
    main.append(titleEl, metaEl);

    const moreWrap = document.createElement("div");
    moreWrap.className = "session-row-more-wrap";
    const moreBtn = document.createElement("button");
    moreBtn.type = "button";
    moreBtn.className = "session-more-btn";
    moreBtn.setAttribute("aria-label", t("sidebar.menuAria"));
    moreBtn.appendChild(createIcon("more", 15));
    moreBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      openSessionMenu(moreBtn, sess, handlers);
    });
    moreWrap.appendChild(moreBtn);

    row.append(dot, main, moreWrap);
    row.addEventListener("click", () => {
      closeSessionMenu();
      handlers.onSelectSession?.(sess);
    });
    row.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        closeSessionMenu();
        handlers.onSelectSession?.(sess);
      }
    });
    container.appendChild(row);
  }
}
