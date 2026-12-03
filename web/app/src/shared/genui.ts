/**
 * Always-On Tiered Generative UI contracts aligned 1:1 with `crates/animus-protocol/src/genui.rs`.
 *
 * Notice: Rust `genui.rs` uses `snake_case` field names and tags (`type` for `CardBlock`,
 * `kind` for `Tier2Widget`). Tier 2 sandbox/CSP/validation logic is imported from
 * `web/shared/genui-policy.js` so Worker TS and Browser JS execute the exact same code.
 */

import type { ApprovalLane } from "./a2a.ts";
export {
  DEFAULT_MAX_INLINE_HEIGHT_PX,
  FORBIDDEN_TIER2_HTML_TOKENS,
  MAX_TIER2_HTML_BYTES,
  TIER2_IFRAME_SANDBOX,
  TIER2_SRCDOC_CSP,
  buildSandboxedTier2Srcdoc,
  validateTier2Html,
  validateTier2Widget,
  type Tier2ValidationResult,
} from "../../../shared/genui-policy.js";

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
