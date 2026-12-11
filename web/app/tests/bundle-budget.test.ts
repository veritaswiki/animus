/**
 * Frontend Bundle-Size Budget, Lazy Split, Anti-God-File & CSS Craft Assertions.
 *
 * Prevents frontend bloat in CI:
 * - Initial critical-path boot JS + CSS (excluding lazy non-active locale chunks & lazy Demo/Stress fixtures)
 *   MUST stay strictly below 75 KiB gzipped.
 * - Total static JS + CSS MUST stay strictly below 115 KiB gzipped.
 * - Non-active locale chunk (`i18n/zh-CN.js`) MUST stay split and < 12 KiB gzipped.
 * - Every production `.js` and `.css` file under `web/app/public/` MUST stay <= 750 LOC.
 * - Strictly zero `transition: all`, zero inline `<script>`, and zero inline `style=`.
 */

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { extname, relative, resolve } from "node:path";
import test from "node:test";
import { gzipSync } from "node:zlib";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");
const PUBLIC_DIR = resolve(REPO_ROOT, "web/app/public");
const SHARED_DIR = resolve(REPO_ROOT, "web/shared");

const INITIAL_BOOT_GZIP_LIMIT_BYTES = 75 * 1024; // 75 KiB
const TOTAL_STATIC_GZIP_LIMIT_BYTES = 115 * 1024; // 115 KiB
const LAZY_LOCALE_GZIP_LIMIT_BYTES = 12 * 1024; // 12 KiB
const MAX_FILE_LOC = 750;

const LAZY_CHUNK_REL_PATHS = new Set([
  "i18n/zh-CN.js",
  "demo-fixtures.js",
  "demo-noema.js",
  "demo-stream.js",
  "demo-stress.js",
  "views/mesh-actions.js",
  "views/self-pr.js",
  "views/noema.js",
  "views/noema-actions.js",
  "views/settings.js",
  "views/command-palette.js",
  "views/artifact-drawer.js",
  "views/cockpit.js",
]);

function collectAssets(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectAssets(full));
    } else if ([".js", ".css"].includes(extname(full).toLowerCase())) {
      out.push(full);
    }
  }
  return out;
}

test("Bundle Budget: initial boot JS+CSS gzip < 75 KiB, total < 115 KiB, lazy locale split < 12 KiB", () => {
  const publicFiles = collectAssets(PUBLIC_DIR);
  const sharedFiles = ["tokens.css", "theme.js", "genui-policy.js"].map((f) =>
    resolve(SHARED_DIR, f),
  );

  let initialRaw = 0;
  let initialGzip = 0;
  let totalRaw = 0;
  let totalGzip = 0;
  let zhGzip = 0;

  for (const full of publicFiles) {
    const rel = relative(PUBLIC_DIR, full).replace(/\\/g, "/");
    const buf = readFileSync(full);
    const gz = gzipSync(buf, { level: 9 }).byteLength;
    const loc = buf.toString("utf8").split("\n").length;

    assert.ok(
      loc <= MAX_FILE_LOC,
      `web/app/public/${rel} has ${loc} lines, exceeding ${MAX_FILE_LOC} LOC ceiling`,
    );

    totalRaw += buf.byteLength;
    totalGzip += gz;

    if (rel === "i18n/zh-CN.js") {
      zhGzip = gz;
    }
    if (!LAZY_CHUNK_REL_PATHS.has(rel)) {
      initialRaw += buf.byteLength;
      initialGzip += gz;
    }
  }

  for (const full of sharedFiles) {
    const buf = readFileSync(full);
    const gz = gzipSync(buf, { level: 9 }).byteLength;
    initialRaw += buf.byteLength;
    initialGzip += gz;
    totalRaw += buf.byteLength;
    totalGzip += gz;
  }

  assert.ok(zhGzip > 0, "Lazy zh-CN.js locale chunk must exist and be non-empty");
  assert.ok(
    zhGzip < LAZY_LOCALE_GZIP_LIMIT_BYTES,
    `zh-CN.js gzip (${(zhGzip / 1024).toFixed(2)} KiB) exceeds 12 KiB budget`,
  );
  assert.ok(
    initialGzip < INITIAL_BOOT_GZIP_LIMIT_BYTES,
    `Initial boot JS+CSS gzip (${(initialGzip / 1024).toFixed(2)} KiB, raw ${(initialRaw / 1024).toFixed(1)} KiB) exceeds 75 KiB budget`,
  );
  assert.ok(
    totalGzip < TOTAL_STATIC_GZIP_LIMIT_BYTES,
    `Total static JS+CSS gzip (${(totalGzip / 1024).toFixed(2)} KiB, raw ${(totalRaw / 1024).toFixed(1)} KiB) exceeds 115 KiB budget`,
  );

  // Verify every declared lazy chunk is truly excluded from static top-level imports in app.js
  const appSrc = readFileSync(resolve(PUBLIC_DIR, "app.js"), "utf8");
  for (const lazyRel of LAZY_CHUNK_REL_PATHS) {
    const escaped = lazyRel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const staticImportRe = new RegExp(`^import\\s+[^;]*?from\\s+["']\\.\\/${escaped}["']`, "m");
    const sideEffectImportRe = new RegExp(`^import\\s+["']\\.\\/${escaped}["']`, "m");
    assert.equal(
      staticImportRe.test(appSrc) || sideEffectImportRe.test(appSrc),
      false,
      `Declared lazy chunk '${lazyRel}' MUST NOT be statically imported in app.js`,
    );
  }
});

test("Strict CSP & Motion Hygiene: zero inline <script>, zero inline style=, zero transition: all", () => {
  const indexHtml = readFileSync(resolve(PUBLIC_DIR, "index.html"), "utf8");

  // Every <script> in index.html must load an external local src= (zero inline scripts!)
  const scriptTags = indexHtml.match(/<script\b[^>]*>/gi) || [];
  assert.ok(scriptTags.length >= 2, "Expected external boot.js and app.js script tags");
  for (const tag of scriptTags) {
    assert.match(tag, /\bsrc\s*=\s*["']\/[^"']+["']/i, `Inline or remote script forbidden: ${tag}`);
  }
  assert.equal(/\sstyle\s*=/i.test(indexHtml), false, "index.html must contain zero inline style=");
  assert.equal(/\son[a-z]+\s*=/i.test(indexHtml), false, "index.html must contain zero inline on*= handlers");

  const cssFiles = [
    resolve(SHARED_DIR, "tokens.css"),
    ...collectAssets(PUBLIC_DIR).filter((p) => p.endsWith(".css")),
  ];
  for (const cssPath of cssFiles) {
    const cssNoComments = readFileSync(cssPath, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    assert.equal(
      /transition\s*:\s*all\b/i.test(cssNoComments),
      false,
      `${relative(REPO_ROOT, cssPath)} MUST NOT use forbidden 'transition: all'`,
    );
  }
});
