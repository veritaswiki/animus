/**
 * Canonical Tier 2 GenUI untrusted sandbox policy shared 1:1 between:
 * - Cloudflare Worker TypeScript (`web/app/src/shared/genui.ts`)
 * - Browser SPA ESM (`web/app/public/genui.js` -> copied to `dist/genui-policy.js`)
 *
 * Locked against `contracts/golden/genui-cards.json` and `crates/animus-protocol/src/genui.rs`.
 */

export const MAX_TIER2_HTML_BYTES = 262144;
export const DEFAULT_MAX_INLINE_HEIGHT_PX = 450;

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

export const FORBIDDEN_TIER2_HTML_TOKENS = Object.freeze([
  ["100vh", "viewport height '100vh' breaks embedded containers"],
  ["h-screen", "utility class 'h-screen' breaks embedded containers"],
  ["allow-same-origin", "'allow-same-origin' weakens untrusted iframe isolation"],
  ["http://", "external HTTP resources are forbidden in offline Tier 2 widgets"],
  ["https://", "external HTTPS CDN resources are forbidden in offline Tier 2 widgets"],
]);

const textEncoder = new TextEncoder();

/**
 * Deterministic static hygiene checks on Tier 2 HTML widgets (1:1 parity with `genui.rs`).
 */
export function validateTier2Html(html) {
  const source = String(html ?? "");
  const byteLen = textEncoder.encode(source).byteLength;
  if (byteLen > MAX_TIER2_HTML_BYTES) {
    return {
      ok: false,
      reason: `HtmlWidget exceeds ${MAX_TIER2_HTML_BYTES} byte cap (got ${byteLen} bytes)`,
    };
  }
  const lower = source.toLowerCase();
  for (const [token, reason] of FORBIDDEN_TIER2_HTML_TOKENS) {
    if (lower.includes(token)) {
      return { ok: false, reason };
    }
  }
  return { ok: true };
}

function isValidMaxHeight(value, maxInlineHeightPx) {
  return (
    value === undefined ||
    (typeof value === "number" &&
      Number.isInteger(value) &&
      value > 0 &&
      value <= maxInlineHeightPx * 4)
  );
}

function escapeInlineScriptJson(value) {
  return JSON.stringify(value)
    .replace(/</g, "\\u003c")
    .replace(/>/g, "\\u003e")
    .replace(/\u2028/g, "\\u2028")
    .replace(/\u2029/g, "\\u2029");
}

export function validateTier2Widget(widget, maxInlineHeightPx = DEFAULT_MAX_INLINE_HEIGHT_PX) {
  if (!widget || typeof widget !== "object") {
    return { ok: false, reason: "Tier 2 widget payload must be an object" };
  }
  if (widget.kind === "ui_template") {
    if (typeof widget.template_uri !== "string" || !widget.template_uri.startsWith("ui://")) {
      return {
        ok: false,
        reason: `UiTemplate URI must start with 'ui://', got '${String(widget.template_uri)}'`,
      };
    }
    if (!isValidMaxHeight(widget.max_height_px, maxInlineHeightPx)) {
      return {
        ok: false,
        reason: `UiTemplate height ${String(widget.max_height_px)}px is out of allowed bounds`,
      };
    }
    return { ok: true };
  }

  if (widget.kind !== "html_widget") {
    return {
      ok: false,
      reason: `Unknown Tier 2 widget kind '${String(widget.kind)}'; expected 'ui_template' or 'html_widget'`,
    };
  }

  if (typeof widget.summary !== "string" || widget.summary.trim().length === 0) {
    return {
      ok: false,
      reason: "HtmlWidget must provide a non-empty summary for UiArtifactRef",
    };
  }
  if (!isValidMaxHeight(widget.max_height_px, maxInlineHeightPx)) {
    return {
      ok: false,
      reason: `HtmlWidget height ${String(widget.max_height_px)}px is out of allowed bounds`,
    };
  }
  return validateTier2Html(widget.html);
}

/**
 * Wraps validated Tier 2 HTML inside an isolated `srcdoc` document carrying strict CSP,
 * theme-adaptive high-contrast tokens, auto-height reporting, and a safe
 * `window.animusEmitAction(actionId, payload)` postMessage bridge.
 */
export function buildSandboxedTier2Srcdoc(html, widgetId = "", options = {}) {
  const check = validateTier2Html(html);
  if (!check.ok) {
    throw new Error(`Unsafe Tier 2 HTML rejected: ${check.reason}`);
  }
  const safeWidgetId = escapeInlineScriptJson(String(widgetId || ""));
  const theme = options?.theme === "light" || options?.theme === "dark" ? options.theme : "";
  const themeAttr = theme ? ` data-theme="${theme}"` : "";
  return [
    "<!doctype html>",
    `<html lang="en"${themeAttr}>`,
    "<head>",
    '<meta charset="utf-8" />',
    `<meta http-equiv="Content-Security-Policy" content="${TIER2_SRCDOC_CSP}" />`,
    "<style>",
    ':root{color-scheme:light dark;font-family:-apple-system,BlinkMacSystemFont,"SF Pro Text","Inter","PingFang SC","Noto Sans CJK SC",system-ui,sans-serif;--t2-fg:light-dark(#14151a,#f1f3f6);--t2-muted:light-dark(#525763,#949eae);--t2-accent:light-dark(#0369a1,#38bdf8);--t2-border:light-dark(rgba(20,21,26,0.16),rgba(241,243,246,0.18));--t2-surface:light-dark(#f7f6f3,#171a22);}',
    ':root[data-theme="light"]{color-scheme:light;}',
    ':root[data-theme="dark"]{color-scheme:dark;}',
    "*{box-sizing:border-box;scrollbar-width:thin;}",
    "html{margin:0;padding:0;background:transparent;}",
    "body{margin:0;padding:12px;background:transparent;color:var(--t2-fg);overflow-x:auto;}",
    "</style>",
    "<script>",
    `window.animusEmitAction=function(actionId,payload){window.parent.postMessage({type:'animus.action',widgetId:${safeWidgetId},actionId:String(actionId||''),payload:payload??null},'*');};`,
    `(function(){var id=${safeWidgetId};function report(){var b=document.body;var h=b?Math.ceil(b.getBoundingClientRect().height):0;if(h>0){window.parent.postMessage({type:'animus.resize',widgetId:id,height:h+2},'*');}}window.addEventListener('message',function(e){if(e&&e.data&&e.data.type==='animus.theme'){if(e.data.theme==='light'||e.data.theme==='dark')document.documentElement.setAttribute('data-theme',e.data.theme);else document.documentElement.removeAttribute('data-theme');}});window.addEventListener('load',report);window.addEventListener('resize',report);if(typeof ResizeObserver==='function'){window.addEventListener('DOMContentLoaded',function(){if(document.body)new ResizeObserver(report).observe(document.body);report();});}else{window.addEventListener('DOMContentLoaded',report);}})();`,
    "</script>",
    "</head>",
    `<body>${html}</body>`,
    "</html>",
  ].join("");
}
