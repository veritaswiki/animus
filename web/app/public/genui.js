/**
 * Animus Always-On Generative UI Client Renderer (Zero External CDNs, Zero XSS).
 *
 * - Tier 1 (`CardSchema`): Native DOM rendering of all 7 block primitives using `textContent` ONLY:
 *   `summary`, `kpi_row`, `compare_table`, `diff_approval`, `dag_status`, `code_block`, `action_bar`.
 * - Tier 2 (`Tier2Widget`): Renders `html_widget` strictly inside `<iframe sandbox="allow-scripts">`
 *   (NEVER `allow-same-origin`) with injected zero-egress CSP meta tag and safe postMessage bridge.
 */

export const TIER2_SANDBOX_ATTR = "allow-scripts";
export const TIER2_CSP_POLICY =
  "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none';";

const FORBIDDEN_TIER2_TOKENS = [
  ["100vh", "viewport height '100vh' breaks embedded containers"],
  ["h-screen", "utility class 'h-screen' breaks embedded containers"],
  ["allow-same-origin", "'allow-same-origin' weakens untrusted iframe isolation"],
  ["http://", "external HTTP resources are forbidden in offline Tier 2 widgets"],
  ["https://", "external HTTPS CDN resources are forbidden in offline Tier 2 widgets"],
];

export function validateTier2Html(html) {
  const lower = String(html || "").toLowerCase();
  for (const [token, reason] of FORBIDDEN_TIER2_TOKENS) {
    if (lower.includes(token)) {
      return { ok: false, reason };
    }
  }
  return { ok: true };
}

export function buildSandboxedTier2Srcdoc(html, widgetId = "") {
  const check = validateTier2Html(html);
  if (!check.ok) {
    throw new Error(`Unsafe Tier 2 HTML rejected: ${check.reason}`);
  }
  const safeWidgetId = JSON.stringify(String(widgetId || ""));
  return [
    "<!doctype html>",
    '<html lang="en">',
    "<head>",
    '<meta charset="utf-8" />',
    `<meta http-equiv="Content-Security-Policy" content="${TIER2_CSP_POLICY}" />`,
    "<style>",
    ":root{color-scheme:light dark;font-family:system-ui,-apple-system,sans-serif;}",
    "html,body{margin:0;padding:12px;background:transparent;overflow-x:auto;}",
    "</style>",
    "<script>",
    `window.animusEmitAction=function(actionId,payload){window.parent.postMessage({type:'animus.action',widgetId:${safeWidgetId},actionId:String(actionId||''),payload:payload??null},'*');};`,
    "</script>",
    "</head>",
    `<body>${html}</body>`,
    "</html>",
  ].join("");
}

/**
 * Single global delegated `window.message` dispatcher for all Tier 2 sandboxed iframes.
 * Routes strictly by `event.source === iframe.contentWindow` (and optional `widgetId`),
 * lazily pruning disconnected iframes to guarantee O(1) global listeners and zero leaks.
 */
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

function handleDelegatedTier2Message(event) {
  pruneDisconnectedTier2Widgets();
  if (!event || !event.source || !event.data || event.data.type !== "animus.action") return;
  const actionId = String(event.data.actionId || "").trim();
  if (!actionId) return;
  const msgWidgetId = typeof event.data.widgetId === "string" ? event.data.widgetId : "";
  for (const [iframe, entry] of tier2Handlers.entries()) {
    if (event.source === iframe.contentWindow) {
      if (msgWidgetId && entry.widgetId && msgWidgetId !== entry.widgetId) return;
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

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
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
        const row = el("div", "badge-row");
        for (const badge of block.badges) {
          row.appendChild(el("span", "pill pill-info", badge));
        }
        wrap.appendChild(row);
      }
      return wrap;
    }

    case "kpi_row": {
      const grid = el("div", "kpi-grid");
      for (const item of block.items || []) {
        const tile = el("div", "kpi-item");
        tile.appendChild(el("div", "kpi-label", item.label));
        tile.appendChild(el("div", "kpi-value", item.value));
        if (item.delta) {
          tile.appendChild(el("div", `kpi-delta ${item.tone || "neutral"}`, item.delta));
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
        const th = el("th", block.highlight_column === idx ? "hl-col" : "", col);
        trHead.appendChild(th);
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
      const box = el("div", "card");
      const head = el("div", "harness-top");
      head.appendChild(el("strong", "", block.title || "Diff Approval"));
      const laneClass =
        block.lane === "closed" ? "pill-danger" : block.lane === "open" ? "pill-ok" : "pill-warn";
      head.appendChild(el("span", `pill ${laneClass}`, `lane: ${block.lane || "guarded"}`));
      box.appendChild(head);
      box.appendChild(el("div", "muted", block.summary || ""));

      for (const file of block.files || []) {
        const fileRow = el("div", "harness-meta");
        fileRow.appendChild(el("code", "mono", file.path));
        fileRow.appendChild(el("span", "pill pill-ok", `+${file.additions}`));
        fileRow.appendChild(el("span", "pill pill-danger", `-${file.deletions}`));
        box.appendChild(fileRow);
        if (file.preview) {
          box.appendChild(renderDiffPreview(file.preview));
        }
      }

      const actions = el("div", "action-bar");
      const approveBtn = el("button", "btn btn-primary btn-sm", "Approve Diff");
      approveBtn.type = "button";
      approveBtn.addEventListener("click", () =>
        onAction?.({
          actionId: block.approve_action_id,
          payload: { proposal_id: block.proposal_id, decision: "approve" },
        }),
      );
      const rejectBtn = el("button", "btn btn-danger btn-sm", "Reject");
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
      const meta = el("div", "harness-meta");
      meta.appendChild(el("span", "mono", `DAG ${block.dag_id}`));
      meta.appendChild(el("span", "pill", `rework rounds: ${block.active_rework_rounds ?? 0}/3`));
      wrap.appendChild(meta);

      const list = el("div", "dag-list");
      list.style.marginTop = "8px";
      for (const node of block.nodes || []) {
        const item = el("div", "dag-node");
        const stateCls =
          node.state === "succeeded"
            ? "pill-ok"
            : node.state === "gate_failed" || node.state === "circuit_broken"
              ? "pill-danger"
              : node.state === "running"
                ? "pill-info"
                : "";
        item.appendChild(el("span", `pill ${stateCls}`, node.state));
        item.appendChild(el("strong", "", node.label));
        item.appendChild(el("span", "muted", `[${node.kind}]`));
        list.appendChild(item);
      }
      wrap.appendChild(list);
      return wrap;
    }

    case "code_block": {
      const box = el("div", "code-block");
      const head = el("div", "code-head");
      const label = [block.filename, block.language].filter(Boolean).join(" · ") || "code";
      head.appendChild(el("span", "mono", label));
      const copyBtn = el("button", "btn btn-ghost btn-sm", "Copy");
      copyBtn.type = "button";
      copyBtn.addEventListener("click", () => {
        navigator.clipboard?.writeText(block.code || "").then(() => {
          copyBtn.textContent = "Copied";
          setTimeout(() => {
            copyBtn.textContent = "Copy";
          }, 1200);
        });
      });
      head.appendChild(copyBtn);
      box.appendChild(head);

      const pre = el("pre", "code-pre");
      const code = el("code", "", block.code || "");
      if (block.max_lines) {
        pre.style.maxHeight = `${Math.max(4, Number(block.max_lines)) * 18}px`;
      }
      pre.appendChild(code);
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
        const btn = el("button", `btn btn-sm ${styleClass}`, act.label);
        btn.type = "button";
        btn.addEventListener("click", () => {
          if (act.confirm && !window.confirm(`Confirm action: ${act.label}?`)) {
            return;
          }
          onAction?.({ actionId: act.id, payload: act.payload ?? null });
        });
        bar.appendChild(btn);
      }
      return bar;
    }

    default:
      return el("div", "muted", `Unknown Tier 1 block type: ${String(block.type)}`);
  }
}

export function renderCardSchema(card, onAction) {
  const root = el("section", "genui-card");
  const head = el("div", "genui-card-head");
  const titleWrap = el("div");
  titleWrap.appendChild(el("div", "genui-card-title", card.title || "Animus Card"));
  if (card.subtitle) {
    titleWrap.appendChild(el("div", "genui-card-sub", card.subtitle));
  }
  head.appendChild(titleWrap);
  head.appendChild(el("span", "pill pill-info", `Tier 1 · v${card.schema_version || "1.0"}`));
  root.appendChild(head);

  const blocksWrap = el("div", "genui-blocks");
  for (const block of card.blocks || []) {
    blocksWrap.appendChild(renderCardBlock(block, onAction));
  }
  root.appendChild(blocksWrap);
  return root;
}

export function renderTier2Widget(widget, onAction) {
  const wrap = el("section", "tier2-wrap");
  const bar = el("div", "tier2-bar");
  bar.appendChild(el("strong", "", widget.title || "Tier 2 Sandboxed Widget"));
  bar.appendChild(el("span", "pill pill-warn", "Tier 2 · Isolated Null-Origin Sandbox"));
  wrap.appendChild(bar);

  if (widget.kind === "ui_template") {
    const uri = String(widget.template_uri || "");
    if (!uri.startsWith("ui://")) {
      wrap.appendChild(el("div", "muted", `Blocked unsafe template URI: ${uri}`));
      return wrap;
    }
    const body = el("div", "genui-blocks");
    body.appendChild(el("div", "pill pill-info", uri));
    const pre = el("pre", "code-pre");
    pre.textContent = JSON.stringify(widget.structured_content ?? {}, null, 2);
    body.appendChild(pre);
    wrap.appendChild(body);
    return wrap;
  }

  const check = validateTier2Html(widget.html);
  if (!check.ok) {
    const errBox = el("div", "genui-blocks");
    errBox.appendChild(el("div", "pill pill-danger", `Blocked Tier 2 Widget: ${check.reason}`));
    wrap.appendChild(errBox);
    return wrap;
  }

  const widgetId = String(widget.widgetId || widget.ui_artifact_id || `tier2-${++tier2WidgetSeq}`);
  const iframe = document.createElement("iframe");
  iframe.className = "tier2-iframe";
  iframe.dataset.widgetId = widgetId;
  // HARD SECURITY INVARIANT: NEVER add allow-same-origin, allow-top-navigation, allow-forms, or allow-popups!
  iframe.setAttribute("sandbox", TIER2_SANDBOX_ATTR);
  iframe.setAttribute("referrerpolicy", "no-referrer");
  iframe.style.height = `${Math.min(Math.max(Number(widget.max_height_px || 260), 120), 600)}px`;
  iframe.srcdoc = buildSandboxedTier2Srcdoc(widget.html, widgetId);

  ensureTier2DelegatedListener();
  pruneDisconnectedTier2Widgets();
  tier2Handlers.set(iframe, { onAction, widgetId });

  wrap.appendChild(iframe);
  return wrap;
}
