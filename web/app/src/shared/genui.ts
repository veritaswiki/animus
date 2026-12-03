/**
 * Always-On Tiered Generative UI contracts aligned 1:1 with `crates/animus-protocol/src/genui.rs`.
 *
 * Notice: Rust `genui.rs` uses `snake_case` field names and tags (`type` for `CardBlock`,
 * `kind` for `Tier2Widget`). All TypeScript definitions below mirror exact wire keys.
 */

import type { ApprovalLane } from "./a2a.ts";

export type GenUiMode = "strict_genui" | "compact" | "plain";
export type Severity = "info" | "success" | "warning" | "error";
export type KpiTone = "neutral" | "positive" | "warning" | "negative";
export type ActionStyle = "primary" | "secondary" | "danger" | "ghost";
export type DagNodeKind = "agent" | "code";
export type DagNodeState =
  | "pending"
  | "running"
  | "gate_failed"
  | "succeeded"
  | "circuit_broken"
  | "skipped";

export interface KpiItem {
  label: string;
  value: string;
  delta?: string;
  tone?: KpiTone;
}

export interface DiffFileSummary {
  path: string;
  additions: number;
  deletions: number;
  preview?: string;
}

export interface DagNodeView {
  node_id: string;
  label: string;
  kind: DagNodeKind;
  state: DagNodeState;
  rework_round?: number;
}

export interface ActionButton {
  id: string;
  label: string;
  style?: ActionStyle;
  payload?: unknown;
  confirm?: boolean;
}

export type CardBlock =
  | {
      type: "summary";
      headline: string;
      body: string;
      severity?: Severity;
      badges?: string[];
    }
  | {
      type: "kpi_row";
      items: KpiItem[];
    }
  | {
      type: "compare_table";
      columns: string[];
      rows: string[][];
      highlight_column?: number;
      caption?: string;
    }
  | {
      type: "diff_approval";
      proposal_id: string;
      title: string;
      summary: string;
      lane: ApprovalLane;
      files: DiffFileSummary[];
      approve_action_id: string;
      reject_action_id: string;
    }
  | {
      type: "dag_status";
      dag_id: string;
      nodes: DagNodeView[];
      active_rework_rounds?: number;
    }
  | {
      type: "code_block";
      language?: string;
      filename?: string;
      code: string;
      max_lines?: number;
    }
  | {
      type: "action_bar";
      actions: ActionButton[];
    };

export interface CardSchema {
  schema_version: string;
  title?: string;
  subtitle?: string;
  blocks: CardBlock[];
}

export type Tier2Widget =
  | {
      kind: "ui_template";
      template_uri: string;
      title: string;
      structured_content: unknown;
      max_height_px?: number;
    }
  | {
      kind: "html_widget";
      title: string;
      html: string;
      max_height_px?: number;
      summary: string;
    };

export type UiArtifactKind = "card_schema" | "ui_template" | "html_widget";

export interface UiArtifactRef {
  ui_artifact_id: string;
  summary: string;
  kind?: UiArtifactKind;
  content_sha256?: string;
}

/**
 * Mandatory Tier 2 iframe sandbox attribute: ONLY `allow-scripts` is allowed.
 * `allow-same-origin`, `allow-top-navigation`, `allow-forms`, `allow-popups` are FORBIDDEN.
 */
export const TIER2_IFRAME_SANDBOX = "allow-scripts";

/**
 * Mandatory CSP meta policy injected inside every Tier 2 `srcdoc` iframe.
 * Mirrors MyGo desktop `Untrusted: true` zero-egress isolation.
 */
export const TIER2_SRCDOC_CSP =
  "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none';";

const FORBIDDEN_TIER2_HTML_TOKENS: ReadonlyArray<[string, string]> = [
  ["100vh", "viewport height '100vh' breaks embedded containers"],
  ["h-screen", "utility class 'h-screen' breaks embedded containers"],
  ["allow-same-origin", "'allow-same-origin' weakens untrusted iframe isolation"],
  ["http://", "external HTTP resources are forbidden in offline Tier 2 widgets"],
  ["https://", "external HTTPS CDN resources are forbidden in offline Tier 2 widgets"],
];

/**
 * Deterministic static hygiene checks on Tier 2 HTML widgets (1:1 parity with `genui.rs`).
 */
export function validateTier2Html(html: string): { ok: true } | { ok: false; reason: string } {
  const lower = html.toLowerCase();
  for (const [token, reason] of FORBIDDEN_TIER2_HTML_TOKENS) {
    if (lower.includes(token)) {
      return { ok: false, reason };
    }
  }
  return { ok: true };
}

export function validateTier2Widget(
  widget: Tier2Widget,
  maxInlineHeightPx = 450,
): { ok: true } | { ok: false; reason: string } {
  if (widget.kind === "ui_template") {
    if (!widget.template_uri.startsWith("ui://")) {
      return {
        ok: false,
        reason: `UiTemplate URI must start with 'ui://', got '${widget.template_uri}'`,
      };
    }
    if (
      widget.max_height_px !== undefined &&
      (widget.max_height_px === 0 || widget.max_height_px > maxInlineHeightPx * 4)
    ) {
      return {
        ok: false,
        reason: `UiTemplate height ${widget.max_height_px}px is out of allowed bounds`,
      };
    }
    return { ok: true };
  }

  if (!widget.summary || widget.summary.trim().length === 0) {
    return {
      ok: false,
      reason: "HtmlWidget must provide a non-empty summary for UiArtifactRef",
    };
  }
  if (
    widget.max_height_px !== undefined &&
    (widget.max_height_px === 0 || widget.max_height_px > maxInlineHeightPx * 4)
  ) {
    return {
      ok: false,
      reason: `HtmlWidget height ${widget.max_height_px}px is out of allowed bounds`,
    };
  }
  return validateTier2Html(widget.html);
}

/**
 * Wraps validated Tier 2 HTML inside an isolated `srcdoc` document carrying strict CSP
 * and a safe `window.animusEmitAction(actionId, payload)` postMessage bridge.
 */
export function buildSandboxedTier2Srcdoc(html: string): string {
  const check = validateTier2Html(html);
  if (!check.ok) {
    throw new Error(`Unsafe Tier 2 HTML rejected: ${check.reason}`);
  }
  return [
    "<!doctype html>",
    '<html lang="en">',
    "<head>",
    '<meta charset="utf-8" />',
    `<meta http-equiv="Content-Security-Policy" content="${TIER2_SRCDOC_CSP}" />`,
    "<style>",
    ":root{color-scheme:light dark;font-family:system-ui,-apple-system,sans-serif;}",
    "html,body{margin:0;padding:12px;background:transparent;overflow-x:auto;}",
    "</style>",
    "<script>",
    "window.animusEmitAction=function(actionId,payload){window.parent.postMessage({type:'animus.action',actionId:String(actionId||''),payload:payload??null},'*');};",
    "</script>",
    "</head>",
    `<body>${html}</body>`,
    "</html>",
  ].join("");
}
