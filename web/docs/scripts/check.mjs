import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { extname, resolve } from "node:path";
import { docsZh } from "../public/assets/i18n-zh.js";
import { PAGES, WORKSPACE_VERSION } from "../src/pages.mjs";

// 1. Validate wrangler.jsonc contains zero personal/account/zone bindings
const wranglerRaw = readFileSync(resolve("wrangler.jsonc"), "utf8");
for (const forbidden of [/"account_id"\s*:/i, /"zone_id"\s*:/i, /"routes"\s*:/i, /\.cloudflareaccess\.com/i]) {
  assert.equal(
    forbidden.test(wranglerRaw),
    false,
    `web/docs/wrangler.jsonc violates zero-personal-config policy (${forbidden})`,
  );
}
assert.match(wranglerRaw, /"not_found_handling"\s*:\s*"404-page"/);

// 2. Build static site into dist/
execFileSync(process.execPath, [resolve("scripts/build.mjs")], { stdio: "inherit" });

// 3. Verify all built pages exist, contain expected content, zero external CDNs, zero inline styles/scripts
const expectedTopics = [
  { file: "index.html", isDocs: false, mustContain: ["<title>Animus", "Project NOEMA", "Multi-ACP", "Cognitive Memory", "Self-PR", "MyGo", "A2A v1.0.1", "zstd", `v${WORKSPACE_VERSION}`, 'viewBox="0 0 960 316"'] },
  { file: "docs/noema/index.html", isDocs: true, mustContain: ["NOEMA", "Living Mitosis", "NOEMA-CIPHER v1", "NSRP", "Relay-Blind", "ChaCha20-Poly1305", "X25519", "LocusLineageCert", "SovereigntyLease", "ml-kem-768-slot-reserved", "/api/noema/envelopes"] },
  { file: "docs/architecture/index.html", isDocs: true, mustContain: ["Harness²", "FreeHand", "MyGo", "process-per-session", "UiArtifactRef", "AiMemoryFrame", "CausalMemoryEdge", "SelfPrRun", "hot-reload"] },
  { file: "docs/channels/index.html", isDocs: true, mustContain: ["17421", "17420", ".animus-dev", "wiki.veritas.animus", "dev-ctyun.sh"] },
  { file: "docs/a2a/index.html", isDocs: true, mustContain: ["A2A-Version: 1.0", "/.well-known/agent-card.json", "SendStreamingMessage", "/api/mesh/dispatch", "/api/hosts/:hostId/agents", "deploy-cf.mjs", "Cloudflare"] },
  { file: "docs/security/index.html", isDocs: true, mustContain: ["Varlock", "@secret:", "SCRUB_ENV", "allow-scripts", "privacy-scan.sh", "forbid(unsafe_code)", "Gate 11"] },
  { file: "docs/releases/index.html", isDocs: true, mustContain: ["https://github.com/veritaswiki/animus/releases", "SHA256SUMS", "install-stable-macos.sh", "--rollback", "tar.zst", "sbom.cdx.json", "Route A", `v${WORKSPACE_VERSION}`] },
  { file: "404.html", isDocs: false, mustContain: ["404", "Return Home"] },
];

const EXTERNAL_ASSET_RE =
  /(?:<script[^>]+src\s*=\s*["']https?:\/\/|<link[^>]+href\s*=\s*["']https?:\/\/|https?:\/\/(?:cdn\.|unpkg\.com|cdnjs\.|fonts\.googleapis\.com|esm\.sh))/i;
const INLINE_SCRIPT_RE = /<script(?![^>]*\bsrc=)[^>]*>/i;

const allReferencedKeys = new Set();

for (const { file, isDocs, mustContain } of expectedTopics) {
  const full = resolve("dist", file);
  assert.equal(existsSync(full), true, `Missing built docs page: dist/${file}`);
  const html = readFileSync(full, "utf8");
  for (const needle of mustContain) {
    assert.equal(
      html.includes(needle),
      true,
      `dist/${file} is missing required section/token: ${needle}`,
    );
  }
  assert.equal(
    EXTERNAL_ASSET_RE.test(html),
    false,
    `dist/${file} must not depend on external CDNs or remote scripts/stylesheets`,
  );
  assert.equal(
    /\sstyle\s*=/i.test(html),
    false,
    `dist/${file} must not contain inline style= attributes`,
  );
  assert.equal(
    INLINE_SCRIPT_RE.test(html),
    false,
    `dist/${file} must not contain inline <script> tags`,
  );

  // Verify every data-docs-i18n and data-docs-title-key resolves in docsZh
  for (const re of [/data-docs-i18n="([a-zA-Z0-9_.-]+)"/g, /data-docs-title-key="([a-zA-Z0-9_.-]+)"/g]) {
    let m;
    while ((m = re.exec(html)) !== null) {
      const key = m[1];
      allReferencedKeys.add(key);
      assert.equal(
        typeof docsZh[key] === "string" && docsZh[key].trim().length > 0,
        true,
        `dist/${file}: missing zh-CN translation for '${key}'`,
      );
    }
  }

  // Verify docs subpages render On-This-Page TOC (desktop sidebar + mobile jump bar)
  if (isDocs) {
    assert.equal(html.includes('class="toc-list"'), true, `dist/${file} missing desktop On-This-Page TOC`);
    assert.equal(html.includes('class="mobile-toc"'), true, `dist/${file} missing mobile On-This-Page TOC`);
    assert.equal(html.includes('class="toc-link'), true, `dist/${file} has empty On-This-Page TOC`);
  }
}

// 4. Verify all built static assets exist
for (const asset of [
  "assets/tokens.css",
  "assets/style.css",
  "assets/theme.js",
  "assets/boot.js",
  "assets/i18n-zh.js",
  "assets/i18n/zh-common.js",
  "assets/i18n/zh-home.js",
  "assets/i18n/zh-noema.js",
  "assets/i18n/zh-arch-channels.js",
  "assets/i18n/zh-a2a-sec-rel.js",
  "assets/site.js",
  "assets/favicon.svg",
]) {
  assert.equal(existsSync(resolve("dist", asset)), true, `Missing built static asset: dist/${asset}`);
}

// 5. Verify zero innerHTML in client JS and <= 750 LOC ceiling across all web/docs source files
function walkFiles(dir, exts) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walkFiles(full, exts));
    } else if (exts.includes(extname(full).toLowerCase())) {
      out.push(full);
    }
  }
  return out;
}

for (const jsFile of walkFiles(resolve("public/assets"), [".js"])) {
  const src = readFileSync(jsFile, "utf8");
  assert.equal(/\binnerHTML\b/.test(src), false, `Forbidden innerHTML usage in ${jsFile}`);
}

for (const srcFile of [
  ...walkFiles(resolve("src"), [".mjs", ".js"]),
  ...walkFiles(resolve("public/assets"), [".js", ".css"]),
  ...walkFiles(resolve("scripts"), [".mjs", ".js"]),
]) {
  const loc = readFileSync(srcFile, "utf8").split("\n").length;
  assert.ok(loc <= 750, `File exceeds 750 LOC ceiling (${loc} LOC): ${srcFile}`);
}

assert.equal(PAGES.length, 8);
assert.ok(allReferencedKeys.size >= 200, `Expected comprehensive zh-CN key coverage (>=200), got ${allReferencedKeys.size}`);
console.log(
  `[web/docs] check passed (${PAGES.length} pages, ${allReferencedKeys.size} bilingual keys + shared static assets verified)`,
);
