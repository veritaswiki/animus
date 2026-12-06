/**
 * Global Command Palette (`⌘K` / `Ctrl+K`) with 0ms keyboard navigation.
 *
 * Unifies: sessions, hosts/agents, zero-downtime hot reload & live upgrades,
 * streaming demo, stress-test toggle, language switching, theme switching,
 * left/right sidebar toggles, and Settings.
 */

import { t } from "../i18n/index.js";
import { $, state } from "../store.js";
import { createIcon } from "./icons.js";
import { formatProviderLabel, getHostAgents } from "./mesh.js";

let flatItems = [];
let activeIndex = 0;
let currentHandlers = {};

export function isCommandPaletteOpen() {
  return Boolean($("cmd-modal")?.classList?.contains("open"));
}

export function closeCommandPalette() {
  $("cmd-modal")?.classList.remove("open");
}

function formatAgentStatus(status) {
  if (status === "busy") return t("cmd.statusBusy");
  if (status === "offline") return t("cmd.statusOffline");
  return t("cmd.statusReady");
}

function buildCommands(handlers) {
  const groups = [];

  const sessionCmds = [
    {
      icon: "plus",
      label: t("cmd.newSession"),
      keywords: "new session chat 新建 会话",
      run: () => handlers.onNewSession?.(),
    },
    ...state.sessions.map((s) => ({
      icon: "chat",
      label: s.title || (s.id && s.id !== "sess-undefined" ? s.id : t("sidebar.newSession")),
      sub: `${s.hostId || "local"} · ${s.channel || "dev"}`,
      keywords: `${s.title || ""} ${s.id || ""} ${s.hostId || ""} ${s.branch || ""}`,
      run: () => handlers.onSelectSession?.(s),
    })),
  ];
  groups.push({ title: t("cmd.groupSessions"), items: sessionCmds });

  const hostCmds = [];
  for (const h of state.harnesses) {
    const hostName = h.displayName || h.harnessId || t("composer.noHost");
    const hostSub = [h.harnessId, h.channel].filter(Boolean).join(" · ");
    hostCmds.push({
      icon: "mesh",
      label: hostName,
      sub: hostSub,
      keywords: `host ${hostName} ${h.harnessId || ""} ${h.channel || ""} 主机`,
      run: () => handlers.onSelectHost?.(h.harnessId),
    });
    for (const ag of getHostAgents(h.harnessId)) {
      hostCmds.push({
        icon: "spark",
        label: t("cmd.agentOnHost", {
          agent: formatProviderLabel(ag.provider),
          host: hostName,
        }),
        sub: formatAgentStatus(ag.status),
        keywords: `agent ${ag.provider} ${h.harnessId} ${hostName} 运行时`,
        run: () => handlers.onSelectHostAgent?.(h.harnessId, ag),
      });
    }
  }
  if (hostCmds.length > 0) {
    groups.push({ title: t("cmd.groupHosts"), items: hostCmds });
  }

  groups.push({
    title: t("cmd.groupActions"),
    items: [
      {
        icon: "exec",
        label: t("cmd.streamDemo"),
        keywords: "stream demo thinking tool 演示 流式",
        run: () => handlers.onRunStreamDemo?.(),
      },
      {
        icon: "spark",
        label: t("cmd.toggleDemo"),
        sub: state.demoMode ? t("cmd.stateOn") : t("cmd.stateOff"),
        keywords: "demo preview mode 演示 模式",
        run: () => handlers.onToggleDemo?.(),
      },
      {
        icon: "refresh",
        label: t("cmd.hotReload"),
        keywords: "hot reload upgrade 热更新",
        run: () => handlers.onHotReload?.(),
      },
      {
        icon: "shield",
        label: t("cmd.mitosisUpgrade"),
        keywords: "mitosis live upgrade 零停机 升级 有丝分裂",
        run: () => handlers.onMitosisUpgrade?.(),
      },
      {
        icon: "branch",
        label: t("cmd.spawnUnit"),
        keywords: "spawn locus fork parallel 并行 裂变",
        run: () => handlers.onSpawnUnit?.(),
      },
      {
        icon: "test",
        label: t("cmd.toggleStress"),
        sub: state.stressMode ? t("cmd.stateOn") : t("cmd.stateOff"),
        keywords: "break-ui stress overflow test 压测 超长",
        run: () => handlers.onToggleStress?.(),
      },
      {
        icon: "link",
        label: t("cmd.openPair"),
        keywords: "pair enroll device 配对 设备",
        run: () => handlers.onOpenPair?.(),
      },
    ],
  });

  groups.push({
    title: t("cmd.groupPrefs"),
    items: [
      {
        icon: "globe",
        label: t("cmd.langZh"),
        keywords: "language chinese zh 中文 简体",
        run: () => handlers.onUpdatePreference?.({ language: "zh-CN" }),
      },
      {
        icon: "globe",
        label: t("cmd.langEn"),
        keywords: "language english en 英文",
        run: () => handlers.onUpdatePreference?.({ language: "en" }),
      },
      {
        icon: "globe",
        label: t("cmd.langSystem"),
        keywords: "language system 跟随系统 语言",
        run: () => handlers.onUpdatePreference?.({ language: "system" }),
      },
      {
        icon: "moon",
        label: t("cmd.themeDark"),
        keywords: "theme dark obsidian 深色 暗色 主题",
        run: () => handlers.onUpdatePreference?.({ theme: "dark" }),
      },
      {
        icon: "sun",
        label: t("cmd.themeLight"),
        keywords: "theme light porcelain 浅色 亮色 主题",
        run: () => handlers.onUpdatePreference?.({ theme: "light" }),
      },
      {
        icon: "spark",
        label: t("cmd.themeSystem"),
        keywords: "theme system 主题 跟随系统",
        run: () => handlers.onUpdatePreference?.({ theme: "system" }),
      },
      {
        icon: "sidebarLeft",
        label: t("cmd.toggleSidebar"),
        keywords: "sidebar left sessions 左侧 侧栏",
        run: () => handlers.onToggleLeftSidebar?.(),
      },
      {
        icon: "sidebarRight",
        label: t("cmd.toggleWorkbench"),
        kbd: "⌘⇧\\",
        keywords: "workbench inspector right panel 右侧 工作台",
        run: () => handlers.onToggleWorkbench?.(),
      },
      {
        icon: "settings",
        label: t("cmd.openSettings"),
        kbd: "⌘,",
        keywords: "settings preferences 设置 偏好",
        run: () => handlers.onOpenSettings?.(),
      },
    ],
  });

  return groups;
}

function renderList(query = "") {
  const list = $("cmd-list");
  if (!list) return;
  list.textContent = "";
  flatItems = [];

  const q = String(query || "").trim().toLowerCase();
  const groups = buildCommands(currentHandlers);

  for (const grp of groups) {
    const matched = grp.items.filter((item) => {
      if (!q) return true;
      return `${item.label} ${item.sub || ""} ${item.keywords || ""}`.toLowerCase().includes(q);
    });
    if (matched.length === 0) continue;

    const gLabel = document.createElement("div");
    gLabel.className = "cmd-group-label";
    gLabel.textContent = grp.title;
    list.appendChild(gLabel);

    for (const item of matched) {
      const idx = flatItems.length;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "cmd-item";
      btn.setAttribute("role", "option");

      const left = document.createElement("span");
      left.className = "cmd-item-left";
      left.appendChild(createIcon(item.icon || "spark", 15, "ui-icon cmd-item-icon"));
      const title = document.createElement("span");
      title.className = "truncate";
      title.textContent = item.label;
      left.appendChild(title);
      btn.appendChild(left);

      if (item.kbd) {
        const kbd = document.createElement("kbd");
        kbd.className = "cmd-kbd";
        kbd.textContent = item.kbd;
        btn.appendChild(kbd);
      } else if (item.sub) {
        const sub = document.createElement("span");
        sub.className = "cmd-item-sub";
        sub.textContent = item.sub;
        btn.appendChild(sub);
      }
      btn.addEventListener("mouseenter", () => {
        activeIndex = idx;
        syncHighlight();
      });
      btn.addEventListener("click", () => executeIndex(idx));
      list.appendChild(btn);
      flatItems.push({ item, btn });
    }
  }

  if (flatItems.length === 0) {
    const empty = document.createElement("div");
    empty.className = "muted";
    empty.style.padding = "14px 10px";
    empty.textContent = t("cmd.empty");
    list.appendChild(empty);
    activeIndex = -1;
    return;
  }

  activeIndex = Math.min(Math.max(0, activeIndex), flatItems.length - 1);
  syncHighlight();
}

function syncHighlight() {
  flatItems.forEach((entry, idx) => {
    const on = idx === activeIndex;
    entry.btn.classList.toggle("active", on);
    entry.btn.setAttribute("aria-selected", String(on));
    if (on) entry.btn.scrollIntoView?.({ block: "nearest" });
  });
}

function executeIndex(idx) {
  const entry = flatItems[idx];
  if (!entry) return;
  closeCommandPalette();
  entry.item.run?.();
}

export function openCommandPalette(handlers = {}) {
  currentHandlers = handlers;
  const modal = $("cmd-modal");
  const input = $("cmd-input");
  if (!modal) return;
  modal.classList.add("open");
  activeIndex = 0;
  if (input) input.value = "";
  renderList("");
  setTimeout(() => input?.focus(), 30);
}

export function initCommandPaletteListeners() {
  const input = $("cmd-input");
  if (!input) return;
  input.addEventListener("input", () => {
    activeIndex = 0;
    renderList(input.value);
  });
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex + 1) % flatItems.length;
        syncHighlight();
      }
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex - 1 + flatItems.length) % flatItems.length;
        syncHighlight();
      }
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      if (activeIndex >= 0) executeIndex(activeIndex);
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      closeCommandPalette();
    }
  });
}
