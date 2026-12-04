/**
 * Minimalist Left Sessions Sidebar:
 * - 6px semantic status dot + single-line title + muted secondary line
 * - Live running indicator synchronized with active run stopwatch
 * - Hover/focus `⋯` action menu including Rename, Fork, Health, Reconnect, and Delete session
 */

import { t } from "../i18n/index.js";
import { $, el, state } from "../store.js";
import { formatElapsedTenths } from "./chat.js";
import { createIcon } from "./icons.js";

let openMenuSessionId = null;
let renamingSessionId = null;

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
    {
      label: t("sidebar.actionRename"),
      action: () => {
        renamingSessionId = session.id;
        renderSessionsSidebar(handlers);
      },
    },
    { label: t("sidebar.actionFork"), action: () => handlers.onForkSession?.(session) },
    { label: t("sidebar.actionHotReload"), action: () => handlers.onHotReloadSession?.(session) },
    { label: t("sidebar.actionOpsStatus"), action: () => handlers.onOpsStatusSession?.(session) },
    { label: t("sidebar.actionReconnect"), action: () => handlers.onReconnectSession?.(session) },
    {
      label: t("sidebar.actionDelete"),
      danger: true,
      action: () => (handlers.onDeleteSession || handlers.onArchiveSession)?.(session),
    },
  ];

  menu.textContent = "";
  for (const item of items) {
    if (item.danger) {
      const sep = document.createElement("div");
      sep.className = "popover-sep";
      sep.setAttribute("role", "separator");
      menu.appendChild(sep);
    }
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
  const menuW = menu.offsetWidth || 184;
  const menuH = menu.offsetHeight || 236;
  const top = Math.min(rect.bottom + 4, Math.max(8, window.innerHeight - menuH - 8));
  const left = Math.max(8, Math.min(rect.right - menuW, window.innerWidth - menuW - 8));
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
    const empty = el(
      "div",
      "muted",
      state.sessions.length > 0 ? t("sidebar.emptyFilter") : t("sidebar.empty"),
    );
    empty.style.padding = "12px 8px";
    container.appendChild(empty);
    return;
  }

  for (const sess of filtered) {
    const isRunning = state.activeRun?.sessionId === sess.id || sess.status === "running";
    const row = document.createElement("div");
    const isSelected = state.activeSessionId === sess.id;
    row.className = `session-row${isSelected ? " selected" : ""}`;
    row.setAttribute("role", "listitem");
    row.tabIndex = 0;
    row.dataset.sessionId = sess.id;

    const main = el("div", "session-row-main");

    if (renamingSessionId === sess.id) {
      const input = el("input", "session-rename-input");
      input.type = "text";
      input.value = sess.title || sess.id;
      input.setAttribute("aria-label", t("sidebar.renamePrompt"));
      let settled = false;
      const finish = (commit) => {
        if (settled) return;
        settled = true;
        renamingSessionId = null;
        const val = input.value.trim();
        if (commit && val && val !== (sess.title || sess.id)) {
          handlers.onRenameSession?.(sess, val);
        } else {
          renderSessionsSidebar(handlers);
        }
      };
      input.addEventListener("click", (ev) => ev.stopPropagation());
      input.addEventListener("keydown", (ev) => {
        ev.stopPropagation();
        if (ev.key === "Enter") {
          ev.preventDefault();
          finish(true);
        } else if (ev.key === "Escape") {
          ev.preventDefault();
          finish(false);
        }
      });
      input.addEventListener("blur", () => finish(true));
      main.appendChild(input);
      if (typeof requestAnimationFrame === "function") {
        requestAnimationFrame(() => {
          input.focus();
          input.select();
        });
      }
    } else {
      const titleEl = el("div", "session-row-title", sess.title || sess.id);
      titleEl.title = sess.title || sess.id;
      main.appendChild(titleEl);
    }

    const locText = [sess.hostId || "local", sess.branch || sess.channel || "dev"]
      .filter(Boolean)
      .join(" · ");
    const metaEl = el("div", "session-row-meta tabular");
    const locSpan = el("span", "session-row-meta-loc truncate", locText);
    locSpan.title = locText;

    if (isRunning) {
      const started =
        state.activeRun?.sessionId === sess.id
          ? state.activeRun.startedAt
          : sess.runStartedAt || Date.now();
      const liveSpan = el(
        "span",
        "session-row-meta-time session-row-live",
        `${t("sidebar.statusRunning")} · ${formatElapsedTenths(started)}`,
      );
      liveSpan.setAttribute("data-live-session", sess.id);
      metaEl.append(locSpan, liveSpan);
    } else {
      metaEl.append(locSpan, el("span", "session-row-meta-time", formatRelativeTime(sess.updatedAt)));
    }
    main.appendChild(metaEl);

    const moreWrap = el("div", "session-row-more-wrap");
    const moreBtn = el("button", "session-more-btn");
    moreBtn.type = "button";
    moreBtn.setAttribute("aria-label", t("sidebar.menuAria"));
    moreBtn.appendChild(createIcon("more", 15));
    moreBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      openSessionMenu(moreBtn, sess, handlers);
    });
    moreWrap.appendChild(moreBtn);

    row.append(
      el("span", `status-dot ${resolveDotClass(isRunning ? "running" : sess.status)}`.trim()),
      main,
      moreWrap,
    );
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
