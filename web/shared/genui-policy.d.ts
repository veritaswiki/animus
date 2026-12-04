export declare const MAX_TIER2_HTML_BYTES: 262144;
export declare const DEFAULT_MAX_INLINE_HEIGHT_PX: 450;
export declare const TIER2_IFRAME_SANDBOX: "allow-scripts";
export declare const TIER2_SRCDOC_CSP: string;
export declare const FORBIDDEN_TIER2_HTML_TOKENS: ReadonlyArray<readonly [string, string]>;

export type Tier2ValidationResult = { ok: true } | { ok: false; reason: string };

export interface Tier2WidgetInput {
  kind: "ui_template" | "html_widget";
  title?: string;
  template_uri?: string;
  structured_content?: unknown;
  html?: string;
  summary?: string;
  max_height_px?: number;
}

export declare function validateTier2Html(html: string): Tier2ValidationResult;
export declare function validateTier2Widget(
  widget: Tier2WidgetInput,
  maxInlineHeightPx?: number,
): Tier2ValidationResult;
export interface Tier2SrcdocOptions {
  theme?: "light" | "dark" | "system";
}

export declare function buildSandboxedTier2Srcdoc(
  html: string,
  widgetId?: string,
  options?: Tier2SrcdocOptions,
): string;
