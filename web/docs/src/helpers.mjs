/**
 * Shared HTML rendering helpers and academic textbook semantic primitives for `animus.wiki`.
 * Strictly zero inline `style=` attributes, zero inline `<script>` tags, zero external CDNs.
 */
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));

export function readWorkspaceVersion() {
  try {
    const cargoToml = readFileSync(resolve(__dirname, "../../../Cargo.toml"), "utf8");
    const match = cargoToml.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
    if (match?.[1]) return match[1];
  } catch {
    // Fallback if built outside workspace
  }
  return "0.3.0";
}

export const WORKSPACE_VERSION = readWorkspaceVersion();
export const RELEASE_TAG = `v${WORKSPACE_VERSION}`;

export function escapeHtml(str) {
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function codeBlock(label, code, labelI18nKey = "") {
  const i18nAttr = labelI18nKey ? ` data-docs-i18n="${escapeHtml(labelI18nKey)}"` : "";
  return `<div class="code-wrap">
  <div class="code-bar"><span${i18nAttr}>${escapeHtml(label)}</span><button type="button" class="copy-btn" data-copy-target>Copy</button></div>
  <pre><code>${escapeHtml(code.trim())}</code></pre>
</div>`;
}

export function extractTocItems(content) {
  const items = [];
  const h2Re = /<h2\b([^>]*)>([\s\S]*?)<\/h2>/gi;
  let match;
  while ((match = h2Re.exec(content)) !== null) {
    const attrs = match[1] || "";
    const innerHtml = match[2] || "";
    const idMatch = attrs.match(/\bid="([^"]+)"/i);
    if (!idMatch?.[1]) continue;
    const i18nMatch = attrs.match(/\bdata-docs-i18n="([^"]+)"/i);
    const plain = innerHtml.replace(/<[^>]+>/g, "").replace(/\s+/g, " ").trim();
    items.push({
      id: idMatch[1],
      i18nKey: i18nMatch?.[1] || "",
      labelHtml: innerHtml.trim(),
      plainLabel: plain,
    });
  }
  return items;
}

export function tbChapterHeader({ kickerKey, kickerEn, titleKey, titleEn, leadKey, leadEn, meta = [] }) {
  const metaHtml = meta.length
    ? `<div class="tb-meta">${meta
        .map((m, idx) => {
          const sep = idx > 0 ? `<span class="spec-sep" aria-hidden="true">·</span>` : "";
          const attr = m.key ? ` data-docs-i18n="${escapeHtml(m.key)}"` : "";
          return `${sep}<span${attr}>${m.html}</span>`;
        })
        .join("")}</div>`
    : "";
  return `<header class="tb-header">
  <div class="tb-kicker" data-docs-i18n="${escapeHtml(kickerKey)}">${kickerEn}</div>
  <h1 data-docs-i18n="${escapeHtml(titleKey)}">${titleEn}</h1>
  <p class="tb-lead" data-docs-i18n="${escapeHtml(leadKey)}">${leadEn}</p>
  ${metaHtml}
</header>`;
}

export function tbBlock(kind, labelKey, labelEn, titleKey, titleEn, bodyHtml) {
  return `<section class="tb-block tb-${escapeHtml(kind)}">
  <div class="tb-block-head">
    <span class="tb-block-label" data-docs-i18n="${escapeHtml(labelKey)}">${escapeHtml(labelEn)}</span>
    <span class="tb-block-title" data-docs-i18n="${escapeHtml(titleKey)}">${titleEn}</span>
  </div>
  <div class="tb-block-body">${bodyHtml}</div>
</section>`;
}

export function tbDef(labelKey, labelEn, titleKey, titleEn, bodyHtml) {
  return tbBlock("def", labelKey, labelEn, titleKey, titleEn, bodyHtml);
}

export function tbTheorem(labelKey, labelEn, titleKey, titleEn, bodyHtml) {
  return tbBlock("theorem", labelKey, labelEn, titleKey, titleEn, bodyHtml);
}

export function tbExample(labelKey, labelEn, titleKey, titleEn, bodyHtml) {
  return tbBlock("example", labelKey, labelEn, titleKey, titleEn, bodyHtml);
}

export function tbFormula(labelKey, labelEn, exprText) {
  return `<figure class="tb-formula">
  <figcaption class="tb-formula-label" data-docs-i18n="${escapeHtml(labelKey)}">${escapeHtml(labelEn)}</figcaption>
  <pre class="tb-formula-code"><code>${escapeHtml(exprText.trim())}</code></pre>
</figure>`;
}

export function tbDiagram(captionKey, captionEn, svgHtml) {
  return `<figure class="tb-figure">
  ${svgHtml}
  <figcaption class="tb-caption" data-docs-i18n="${escapeHtml(captionKey)}">${captionEn}</figcaption>
</figure>`;
}

export function tbTakeaways(items) {
  const lis = items
    .map((item) => `<li data-docs-i18n="${escapeHtml(item.key)}">${item.html}</li>`)
    .join("\n    ");
  return `<section class="tb-takeaways">
  <h3 class="tb-takeaways-head" data-docs-i18n="tb.takeaways.heading">Key Takeaways</h3>
  <ol>
    ${lis}
  </ol>
</section>`;
}
