/**
 * Animus Always-On Generative UI Client Renderer (Zero External CDNs, Zero DOM XSS, Zero-Pill).
 *
 * - Tier 1 (`CardSchema`): Native DOM rendering of all 7 block primitives using `textContent` ONLY:
 *   `summary`, `kpi_row`, `compare_table`, `diff_approval`, `dag_status`, `code_block`, `action_bar`.
 * - Tier 2 (`Tier2Widget`): Imports single-source sandbox/CSP/validation policy from `./genui-policy.js`
 *   and renders isolated previews inside `<iframe sandbox="allow-scripts">` with ONE global delegated
 *   `window.message` listener and automatic disconnect cleanup.
 */

import {
  TIER2_IFRAME_SANDBOX,
  buildSandboxedTier2Srcdoc,
  validateTier2Html,
} from "./genui-policy.js";
import { t } from "./i18n/index.js";
import { el } from "./store.js";
import { resolveEffectiveTheme } from "./theme.js";
import { copyTextWithFallback } from "./views/feedback.js";
import { createIcon } from "./views/icons.js";

const tier2Handlers = new Map();
let tier2ListenerInstalled = false;
let tier2WidgetSeq = 0;

export function pruneDisconnectedTier2Widgets() {
  for (const iframe of tier2Handlers.keys()) {
    if (iframe.isConnected === false) {
      tier2Handlers.delete(iframe);
    }
  }
}

export function disposeTier2WidgetsIn(container) {
  if (!container) return;
  if (tier2Handlers.has(container)) {
    tier2Handlers.delete(container);
    return;
  }
  if (typeof container.querySelectorAll === "function") {
    for (const iframe of container.querySelectorAll("iframe.tier2-iframe")) {
      tier2Handlers.delete(iframe);
    }
  }
  pruneDisconnectedTier2Widgets();
}

export function getRegisteredTier2WidgetCount() {
  pruneDisconnectedTier2Widgets();
  return tier2Handlers.size;
}

function resolveCurrentTheme() {
  if (typeof document !== "undefined") {
    const attr = document.documentElement?.getAttribute?.("data-theme");
    if (attr === "light" || attr === "dark") return attr;
  }
  return resolveEffectiveTheme("system");
}

export function syncTier2WidgetsTheme(theme) {
  pruneDisconnectedTier2Widgets();
  const next = theme === "light" || theme === "dark" ? theme : resolveCurrentTheme();
  for (const iframe of tier2Handlers.keys()) {
    try {
      iframe.contentWindow?.postMessage?.({ type: "animus.theme", theme: next }, "*");
    } catch {
      // Ignore unreachable frames
    }
  }
}

function handleDelegatedTier2Message(event) {
  pruneDisconnectedTier2Widgets();
  if (!event || !event.source || !event.data) return;
  const msgType = event.data.type;
  if (msgType !== "animus.action" && msgType !== "animus.resize") return;

  const msgWidgetId = typeof event.data.widgetId === "string" ? event.data.widgetId : "";
  for (const [iframe, entry] of tier2Handlers.entries()) {
    if (event.source === iframe.contentWindow) {
      if (msgWidgetId && entry.widgetId && msgWidgetId !== entry.widgetId) return;
      if (msgType === "animus.resize") {
        const rawH = Number(event.data.height);
        if (Number.isFinite(rawH) && rawH > 0) {
          const clamped = Math.min(Math.max(Math.ceil(rawH), 96), entry.maxHeight || 480);
          iframe.style.height = `${clamped}px`;
        }
        return;
      }
      const actionId = String(event.data.actionId || "").trim();
      if (!actionId) return;
      entry.onAction?.({
        actionId,
        payload: event.data.payload ?? null,
        fromTier2: true,
        widgetId: entry.widgetId,
      });
      return;
    }
  }
}

function ensureTier2DelegatedListener() {
  if (tier2ListenerInstalled || typeof window === "undefined") return;
  window.addEventListener("message", handleDelegatedTier2Message);
  tier2ListenerInstalled = true;
}

export function renderDiffPreview(diffText) {
  const box = el("div", "diff-box");
  const lines = String(diffText || "").split("\n");
  for (const line of lines) {
    let cls = "diff-line-ctx";
    if (line.startsWith("+") && !line.startsWith("+++")) cls = "diff-line-add";
    else if (line.startsWith("-") && !line.startsWith("---")) cls = "diff-line-del";
    else if (line.startsWith("@@")) cls = "diff-line-hunk";
    box.appendChild(el("span", cls, line));
  }
  return box;
}

function renderCardBlock(block, onAction) {
  if (!block || typeof block !== "object") return el("div", "muted", "Unsupported card block");

  switch (block.type) {
    case "summary": {
      const sev = block.severity || "info";
      const wrap = el("div", `genui-summary sev-${sev}`);
      wrap.appendChild(el("h4", "", block.headline || "Summary"));
      wrap.appendChild(el("p", "", block.body || ""));
      if (Array.isArray(block.badges) && block.badges.length > 0) {
        wrap.appendChild(el("div", "meta-inline", block.badges.join(" · ")));
      }
      return wrap;
    }

    case "kpi_row": {
      const grid = el("div", "kpi-grid");
      for (const item of block.items || []) {
        const tile = el("div", "kpi-item");
        tile.appendChild(el("div", "kpi-label", item.label));
        tile.appendChild(el("div", "kpi-value tabular", item.value));
        if (item.delta) {
          tile.appendChild(el("div", `kpi-delta tabular ${item.tone || "neutral"}`, item.delta));
        }
        grid.appendChild(tile);
      }
      return grid;
    }

    case "compare_table": {
      const wrap = el("div", "table-wrap");
      const table = el("table", "genui-table");
      const thead = el("thead");
      const trHead = el("tr");
      const cols = Array.isArray(block.columns) ? block.columns : [];
      cols.forEach((col, idx) => {
        trHead.appendChild(el("th", block.highlight_column === idx ? "hl-col" : "", col));
      });
      thead.appendChild(trHead);
      table.appendChild(thead);

      const tbody = el("tbody");
      for (const row of block.rows || []) {
        const tr = el("tr");
        row.forEach((cell, idx) => {
          tr.appendChild(el("td", block.highlight_column === idx ? "hl-col" : "", cell));
        });
        tbody.appendChild(tr);
      }
      table.appendChild(tbody);
      wrap.appendChild(table);
      if (block.caption) {
        wrap.appendChild(el("div", "table-caption", block.caption));
      }
      return wrap;
    }

    case "diff_approval": {
      const box = el("div", "approval-item is-pending");
      const head = el("div", "approval-head");
      head.appendChild(el("strong", "approval-title", block.title || "Diff Approval"));
      head.appendChild(el("span", "approval-status pending", block.lane || "guarded"));
      box.appendChild(head);
      if (block.summary) box.appendChild(el("div", "muted", block.summary));

      for (const file of block.files || []) {
        const fileRow = el("div", "meta-inline");
        fileRow.appendChild(el("code", "mono", file.path));
        const counts = el("span", "diff-counts tabular");
        counts.appendChild(el("span", "diff-add-num", `+${file.additions}`));
        counts.appendChild(el("span", "diff-del-num", `-${file.deletions}`));
        fileRow.appendChild(counts);
        box.appendChild(fileRow);
        if (file.preview) {
          box.appendChild(renderDiffPreview(file.preview));
        }
      }

      const actions = el("div", "action-bar");
      const approveBtn = el("button", "btn btn-primary btn-sm", t("approvals.approve"));
      approveBtn.type = "button";
      approveBtn.addEventListener("click", () =>
        onAction?.({
          actionId: block.approve_action_id,
          payload: { proposal_id: block.proposal_id, decision: "approve" },
        }),
      );
      const rejectBtn = el("button", "btn btn-danger btn-sm", t("approvals.reject"));
      rejectBtn.type = "button";
      rejectBtn.addEventListener("click", () =>
        onAction?.({
          actionId: block.reject_action_id,
          payload: { proposal_id: block.proposal_id, decision: "reject" },
        }),
      );
      actions.append(approveBtn, rejectBtn);
      box.appendChild(actions);
      return box;
    }

    case "dag_status": {
      const wrap = el("div");
      const meta = el(
        "div",
        "meta-inline tabular",
        `${block.dag_id || "pipeline"} · ${block.active_rework_rounds ?? 0}/3`,
      );
      wrap.appendChild(meta);

      const list = el("div", "dag-list");
      for (const node of block.nodes || []) {
        const item = el("div", "dag-node");
        const dotCls =
          node.state === "succeeded"
            ? "ok"
            : node.state === "gate_failed" || node.state === "circuit_broken"
              ? "danger"
              : node.state === "running"
                ? "running"
                : "";
        item.appendChild(el("span", `status-dot ${dotCls}`.trim()));
        item.appendChild(el("span", "", node.label));
        item.appendChild(el("span", "subtle mono", node.kind));
        list.appendChild(item);
      }
      wrap.appendChild(list);
      return wrap;
    }

    case "code_block": {
      const box = el("div", "code-block");
      const head = el("div", "code-head");
      const label = [block.filename, block.language].filter(Boolean).join(" · ") || "code";
      head.appendChild(el("span", "truncate", label));

      const pre = el("pre", "code-pre");
      const code = el("code", "", block.code || "");
      if (block.max_lines) {
        pre.style.maxHeight = `${Math.max(4, Number(block.max_lines)) * 18}px`;
      }
      pre.appendChild(code);

      const acts = el("div", "code-head-actions");
      const previewBtn = el("button", "code-head-btn", t("chat.previewArtifact"));
      previewBtn.type = "button";
      previewBtn.addEventListener("click", () =>
        onAction?.({
          actionId: "artifact.open",
          payload: {
            kind: "code",
            title: label,
            language: block.language || "text",
            code: block.code || "",
          },
        }),
      );

      const copyBtn = el("button", "code-head-btn", t("chat.copy"));
      copyBtn.type = "button";
      copyBtn.addEventListener("click", async () => {
        const outcome = await copyTextWithFallback(block.code || "", code);
        if (outcome === "empty") return;
        copyBtn.textContent = outcome === "copied" ? t("chat.copied") : t("chat.copyManual");
        setTimeout(() => {
          copyBtn.textContent = t("chat.copy");
        }, outcome === "copied" ? 1400 : 2200);
      });
      acts.append(previewBtn, copyBtn);
      head.appendChild(acts);
      box.appendChild(head);
      box.appendChild(pre);
      return box;
    }

    case "action_bar": {
      const bar = el("div", "action-bar");
      for (const act of block.actions || []) {
        const styleClass =
          act.style === "primary"
            ? "btn-primary"
            : act.style === "danger"
              ? "btn-danger"
              : act.style === "ghost"
                ? "btn-ghost"
                : "";
        const btn = el("button", `btn btn-sm ${styleClass}`.trim(), act.label);
        btn.type = "button";
        let armedTimer = null;
        btn.addEventListener("click", () => {
          if (act.confirm && btn.dataset.confirmArmed !== "1") {
            btn.dataset.confirmArmed = "1";
            btn.textContent = `${act.label}?`;
            btn.classList.add("btn-danger");
            if (armedTimer) clearTimeout(armedTimer);
            armedTimer = setTimeout(() => {
              delete btn.dataset.confirmArmed;
              btn.textContent = act.label;
              if (act.style !== "danger") btn.classList.remove("btn-danger");
            }, 3000);
            return;
          }
          if (armedTimer) clearTimeout(armedTimer);
          delete btn.dataset.confirmArmed;
          btn.textContent = act.label;
          onAction?.({ actionId: act.id, payload: act.payload ?? null });
        });
        bar.appendChild(btn);
      }
      return bar;
    }

    default:
      return el("div", "muted", `Unsupported block: ${String(block.type)}`);
  }
}

export function renderCardSchema(card, onAction) {
  const root = el("section", "genui-card");
  const head = el("div", "genui-card-head");
  const titleWrap = el("div");
  titleWrap.appendChild(el("div", "genui-card-title", card.title || "Summary"));
  if (card.subtitle) {
    titleWrap.appendChild(el("div", "genui-card-sub", card.subtitle));
  }
  head.appendChild(titleWrap);
  root.appendChild(head);

  const blocksWrap = el("div", "genui-blocks");
  for (const block of card.blocks || []) {
    blocksWrap.appendChild(renderCardBlock(block, onAction));
  }
  root.appendChild(blocksWrap);
  return root;
}

export function renderTier2Widget(widget, onAction, options = {}) {
  const wrap = el("section", `tier2-wrap${options.inDrawer ? " in-drawer" : ""}`);
  if (!options.inDrawer) {
    const bar = el("div", "tier2-bar");
    const left = el("div", "tier2-bar-left");
    left.appendChild(el("strong", "truncate", widget.title || t("artifact.title")));
    const note = el("span", "sandbox-note");
    note.appendChild(createIcon("shield", 13));
    note.appendChild(el("span", "", t("artifact.isolatedBadge")));
    left.appendChild(note);

    const actions = el("div", "tier2-bar-actions");
    const openBtn = el("button", "btn btn-ghost btn-sm", t("chat.openInPanel"));
    openBtn.type = "button";
    openBtn.addEventListener("click", () =>
      onAction?.({
        actionId: "artifact.open",
        payload: { kind: "widget", widget },
      }),
    );
    actions.appendChild(openBtn);
    bar.append(left, actions);
    wrap.appendChild(bar);
  }

  if (widget.kind === "ui_template") {
    const uri = String(widget.template_uri || "");
    if (!uri.startsWith("ui://")) {
      wrap.appendChild(el("div", "genui-blocks muted", t("artifact.blocked", { reason: uri })));
      return wrap;
    }
    const body = el("div", "genui-blocks");
    const pre = el("pre", "code-pre");
    pre.textContent = JSON.stringify(widget.structured_content ?? {}, null, 2);
    body.appendChild(pre);
    wrap.appendChild(body);
    return wrap;
  }

  const check = validateTier2Html(widget.html);
  if (!check.ok) {
    const errBox = el("div", "genui-blocks");
    errBox.appendChild(el("div", "muted", t("artifact.blocked", { reason: check.reason })));
    wrap.appendChild(errBox);
    return wrap;
  }

  const widgetId = String(widget.widgetId || widget.ui_artifact_id || `tier2-${++tier2WidgetSeq}`);
  const iframe = document.createElement("iframe");
  iframe.className = "tier2-iframe";
  iframe.dataset.widgetId = widgetId;
  // HARD SECURITY INVARIANT: sandbox strictly grants only allow-scripts (never same-origin/popups/forms).
  iframe.setAttribute("sandbox", TIER2_IFRAME_SANDBOX);
  iframe.setAttribute("referrerpolicy", "no-referrer");
  const declared = Number(widget.max_height_px || 180);
  const initHeight = options.inDrawer
    ? Math.min(Math.max(declared + 12, 140), 560)
    : Math.min(Math.max(declared, 120), 480);
  const maxHeight = options.inDrawer ? 560 : Math.min(Math.max(declared + 40, 200), 480);
  iframe.style.height = `${initHeight}px`;
  iframe.srcdoc = buildSandboxedTier2Srcdoc(widget.html, widgetId, { theme: resolveCurrentTheme() });

  ensureTier2DelegatedListener();
  pruneDisconnectedTier2Widgets();
  tier2Handlers.set(iframe, { onAction, widgetId, maxHeight });

  wrap.appendChild(iframe);
  return wrap;
}
