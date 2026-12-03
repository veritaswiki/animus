export declare const MAX_TIER2_HTML_BYTES: 262144;
export declare const DEFAULT_MAX_INLINE_HEIGHT_PX: 450;
export declare const TIER2_IFRAME_SANDBOX: "allow-scripts";
export declare const TIER2_SRCDOC_CSP: string;
export declare const FORBIDDEN_TIER2_HTML_TOKENS: ReadonlyArray<readonly [string, string]>;

export type Tier2ValidationResult = { ok: true } | { ok: false; reason: string };

export declare function validateTier2Html(html: string): Tier2ValidationResult;
export declare function validateTier2Widget(
  widget: {
    kind: "ui_template" | "html_widget";
    template_uri?: string;
    html?: string;
    summary?: string;
    max_height_px?: number;
  },
  maxInlineHeightPx?: number,
): Tier2ValidationResult;
export declare function buildSandboxedTier2Srcdoc(html: string, widgetId?: string): string;
