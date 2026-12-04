import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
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

// 3. Verify all built pages exist, contain expected content, zero external CDNs, and zero inline styles
const expectedTopics = [
  { file: "index.html", mustContain: ["<title>Animus", "Project NOEMA", "Multi-ACP", "Cognitive Memory", "Self-PR", "MyGo", "A2A v1.0.1", "zstd", `v${WORKSPACE_VERSION}`] },
  { file: "docs/noema/index.html", mustContain: ["NOEMA", "Living Mitosis", "NOEMA-CIPHER v1", "NSRP", "Relay-Blind", "ChaCha20-Poly1305", "X25519", "LocusLineageCert", "SovereigntyLease", "ml-kem-768-slot-reserved", "/api/noema/envelopes"] },
  { file: "docs/architecture/index.html", mustContain: ["Harness²", "FreeHand", "MyGo", "process-per-session", "UiArtifactRef", "AiMemoryFrame", "CausalMemoryEdge", "SelfPrRun", "hot-reload"] },
  { file: "docs/channels/index.html", mustContain: ["17421", "17420", ".animus-dev", "wiki.veritas.animus", "dev-ctyun.sh"] },
  { file: "docs/a2a/index.html", mustContain: ["A2A-Version: 1.0", "/.well-known/agent-card.json", "SendStreamingMessage", "/api/mesh/dispatch", "/api/hosts/:hostId/agents", "deploy-cf.mjs", "Cloudflare"] },
  { file: "docs/security/index.html", mustContain: ["Varlock", "@secret:", "SCRUB_ENV", "allow-scripts", "privacy-scan.sh", "forbid(unsafe_code)", "Gate 11"] },
  { file: "docs/releases/index.html", mustContain: ["https://github.com/veritaswiki/animus/releases", "SHA256SUMS", "install-stable-macos.sh", "--rollback", "tar.zst", "sbom.cdx.json", "Route A", `v${WORKSPACE_VERSION}`] },
  { file: "404.html", mustContain: ["404", "Return Home"] },
];

const EXTERNAL_ASSET_RE =
  /(?:<script[^>]+src\s*=\s*["']https?:\/\/|<link[^>]+href\s*=\s*["']https?:\/\/|https?:\/\/(?:cdn\.|unpkg\.com|cdnjs\.|fonts\.googleapis\.com|esm\.sh))/i;

for (const { file, mustContain } of expectedTopics) {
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
}

for (const asset of [
  "assets/tokens.css",
  "assets/style.css",
  "assets/theme.js",
  "assets/boot.js",
  "assets/i18n-zh.js",
  "assets/site.js",
  "assets/favicon.svg",
]) {
  assert.equal(existsSync(resolve("dist", asset)), true, `Missing built static asset: dist/${asset}`);
}

assert.equal(PAGES.length, 8);
console.log(`[web/docs] check passed (${PAGES.length} pages + shared static assets verified)`);
