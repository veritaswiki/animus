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

// 3. Verify all 18 built pages exist, contain expected tokens, zero CDN/inline-style/inline-script,
//    zero broken internal links, and 100% zh-CN coverage (both global docsZh and per-page lazy chunks).
const expectedPages = [
  {
    file: "index.html",
    mode: "home",
    mustContain: [
      "<title>Animus",
      "1.36 ms",
      "27 ms",
      "2.62 MiB",
      "74.94 KiB",
      "0 unsafe",
      "animus-daemon",
      "Animus.apk",
      "/textbook/",
      "/textbook/ch01/",
      "/textbook/ch08/",
      `v${WORKSPACE_VERSION}`,
      'viewBox="0 0 960 316"',
    ],
  },
  {
    file: "textbook/index.html",
    mode: "textbook",
    mustContain: ["Foundations of Animus", "reading-progress", "book-filter", "tb-figure", "/textbook/ch01/", "/textbook/ch08/"],
  },
  {
    file: "textbook/ch01/index.html",
    mode: "textbook",
    mustContain: ["Animus Field", "SovereigntyLease", "Fencing Epoch", "ActingPrime", "Split-Brain", "tb-def", "tb-theorem", "tb-example"],
  },
  {
    file: "textbook/ch02/index.html",
    mode: "textbook",
    mustContain: ["1.36 ms", "animus-hook", "--process-per-session", "forbid_custom_agent_flag", "animus-mcp.sock", "900 tokens"],
  },
  {
    file: "textbook/ch03/index.html",
    mode: "textbook",
    mustContain: ["3072", "prefix_hash", "CausalMemoryEdge", "prevented_failures", "0.5^(t / H)", "AttributionVerdict"],
  },
  {
    file: "textbook/ch04/index.html",
    mode: "textbook",
    mustContain: ["noema-cipher/v1", "LocusLineageCert", "revocation_epoch", "ml-kem-768-slot-reserved", "ChaCha20-Poly1305", "Zeroize", "relayBlind: true"],
  },
  {
    file: "textbook/ch05/index.html",
    mode: "textbook",
    mustContain: ["27 ms", "Living Mitosis", "PrimaryReclaimed", "RolledBackToShadow", "dropped_requests", "SIGTERM"],
  },
  {
    file: "textbook/ch06/index.html",
    mode: "textbook",
    mustContain: ["evolve/auto-", "privacy-scan.sh", "arch-check.sh", "Gemini 4 Carbon", "Gemini 4 Hydrogen", "revert_rate_after"],
  },
  {
    file: "textbook/ch07/index.html",
    mode: "textbook",
    mustContain: ["MyGo", "Animus.app", "Jetpack Compose", "Animus.apk", "74.94 KiB", "Smart Sticky Scroll", "ToolActivityGroup"],
  },
  {
    file: "textbook/ch08/index.html",
    mode: "textbook",
    mustContain: ["17421", "17420", "zstd -19", "2.62 MiB", "CycloneDX 1.5", "peer_cred()", "launchctl kickstart -k"],
  },
  {
    file: "docs/noema/index.html",
    mode: "docs",
    mustContain: ["Animus Field", "Living Mitosis", "NSRP v1", "noema-cipher/v1", "Relay-Blind", "ChaCha20-Poly1305", "LocusLineageCert", "SovereigntyLease", "/api/noema/envelopes"],
  },
  {
    file: "docs/architecture/index.html",
    mode: "docs",
    mustContain: ["Harness²", "FreeHand", "MyGo", "Android", "process-per-session", "UiArtifactRef", "AiMemoryFrame", "CausalMemoryEdge", "SelfPrRun", "hot-reload"],
  },
  {
    file: "docs/channels/index.html",
    mode: "docs",
    mustContain: ["17421", "17420", ".animus-dev", "wiki.veritas.animus", "dev-ctyun.sh"],
  },
  {
    file: "docs/a2a/index.html",
    mode: "docs",
    mustContain: ["A2A-Version: 1.0", "/.well-known/agent-card.json", "SendStreamingMessage", "/api/mesh/dispatch", "/api/hosts/:hostId/agents", "deploy-cf.mjs", "Cloudflare"],
  },
  {
    file: "docs/a2a-relay/index.html",
    mode: "docs",
    mustContain: ["A2A-Version: 1.0", "/.well-known/agent-card.json", "SendStreamingMessage", "deploy-cf.mjs"],
  },
  {
    file: "docs/security/index.html",
    mode: "docs",
    mustContain: ["Varlock", "@secret:", "SCRUB_ENV", "allow-scripts", "privacy-scan.sh", "forbid(unsafe_code)", "Gate 11"],
  },
  {
    file: "docs/releases/index.html",
    mode: "docs",
    mustContain: ["https://github.com/veritaswiki/animus/releases", "SHA256SUMS", "install-stable-macos.sh", "--rollback", "tar.zst", "sbom.cdx.json", "android-universal.apk", "Route A", `v${WORKSPACE_VERSION}`],
  },
  {
    file: "404.html",
    mode: "home",
    mustContain: ["404", "Return Home", "/textbook/"],
  },
];

const EXTERNAL_ASSET_RE =
  /(?:<script[^>]+src\s*=\s*["']https?:\/\/|<link[^>]+href\s*=\s*["']https?:\/\/|https?:\/\/(?:cdn\.|unpkg\.com|cdnjs\.|fonts\.googleapis\.com|esm\.sh))/i;
const INLINE_SCRIPT_RE = /<script(?![^>]*\bsrc=)[^>]*>/i;

const chunkExports = {
  common: (await import("../public/assets/i18n/zh-common.js")).zhCommon,
  home: (await import("../public/assets/i18n/zh-home.js")).zhHome,
  noema: (await import("../public/assets/i18n/zh-noema.js")).zhNoema,
  "arch-channels": (await import("../public/assets/i18n/zh-arch-channels.js")).zhArchChannels,
  "a2a-sec-rel": (await import("../public/assets/i18n/zh-a2a-sec-rel.js")).zhA2aSecRel,
  "tb-index": (await import("../public/assets/i18n/zh-tb-index.js")).zhTbIndex,
  "tb-ch01": (await import("../public/assets/i18n/zh-tb-ch01.js")).zhTbCh01,
  "tb-ch02": (await import("../public/assets/i18n/zh-tb-ch02.js")).zhTbCh02,
  "tb-ch03": (await import("../public/assets/i18n/zh-tb-ch03.js")).zhTbCh03,
  "tb-ch04": (await import("../public/assets/i18n/zh-tb-ch04.js")).zhTbCh04,
  "tb-ch05": (await import("../public/assets/i18n/zh-tb-ch05.js")).zhTbCh05,
  "tb-ch06": (await import("../public/assets/i18n/zh-tb-ch06.js")).zhTbCh06,
  "tb-ch07": (await import("../public/assets/i18n/zh-tb-ch07.js")).zhTbCh07,
  "tb-ch08": (await import("../public/assets/i18n/zh-tb-ch08.js")).zhTbCh08,
};

const allReferencedKeys = new Set();
const htmlByRoute = new Map();
const idsByRoute = new Map();

function fileToRoute(file) {
  if (file === "index.html") return "/";
  if (file.endsWith("/index.html")) return `/${file.slice(0, -"index.html".length)}`;
  return `/${file}`;
}

for (const { file, mode, mustContain } of expectedPages) {
  const full = resolve("dist", file);
  assert.equal(existsSync(full), true, `Missing built page: dist/${file}`);
  const html = readFileSync(full, "utf8");
  const route = fileToRoute(file);
  htmlByRoute.set(route, html);

  const ids = new Set();
  for (const m of html.matchAll(/\bid="([^"]+)"/g)) ids.add(m[1]);
  idsByRoute.set(route, ids);

  for (const needle of mustContain) {
    assert.equal(html.includes(needle), true, `dist/${file} is missing required token: ${needle}`);
  }
  assert.equal(EXTERNAL_ASSET_RE.test(html), false, `dist/${file} must not reference external CDNs/fonts`);
  assert.equal(/\sstyle\s*=/i.test(html), false, `dist/${file} must not contain inline style= attributes`);
  assert.equal(INLINE_SCRIPT_RE.test(html), false, `dist/${file} must not contain inline <script> tags`);

  const chunkMatch = html.match(/data-docs-chunk="([a-zA-Z0-9_-]+)"/);
  const chunkName = chunkMatch?.[1] || "";
  const pageDict = Object.assign(
    {},
    chunkExports.common,
    chunkName === "home" || chunkName.startsWith("tb-") ? chunkExports["tb-index"] : {},
    chunkName && chunkExports[chunkName] ? chunkExports[chunkName] : {},
  );

  for (const re of [
    /data-docs-i18n="([a-zA-Z0-9_.-]+)"/g,
    /data-docs-title-key="([a-zA-Z0-9_.-]+)"/g,
    /data-docs-placeholder="([a-zA-Z0-9_.-]+)"/g,
  ]) {
    let m;
    while ((m = re.exec(html)) !== null) {
      const key = m[1];
      allReferencedKeys.add(key);
      assert.equal(
        typeof docsZh[key] === "string" && docsZh[key].trim().length > 0,
        true,
        `dist/${file}: missing global docsZh translation for '${key}'`,
      );
      assert.equal(
        typeof pageDict[key] === "string" && pageDict[key].trim().length > 0,
        true,
        `dist/${file} (chunk=${chunkName}): missing lazy chunk zh-CN translation for '${key}'`,
      );
    }
  }

  if (mode === "docs" || mode === "textbook") {
    assert.equal(html.includes('class="toc-list"'), true, `dist/${file} missing desktop On-This-Page TOC`);
    assert.equal(html.includes('class="mobile-toc"'), true, `dist/${file} missing mobile On-This-Page TOC`);
    assert.equal(html.includes('class="toc-link'), true, `dist/${file} has empty On-This-Page TOC`);
    assert.equal(html.includes('id="reading-progress"'), true, `dist/${file} missing 2px reading progress bar`);
  }
  if (mode === "textbook") {
    assert.equal(html.includes('class="textbook-layout"'), true, `dist/${file} missing 3-col textbook layout`);
    assert.equal(html.includes('class="mobile-book-drawer"'), true, `dist/${file} missing collapsible mobile book drawer`);
    assert.equal(html.includes("<svg "), true, `dist/${file} missing chapter SVG diagram`);
  }
}

// 4. Verify zero broken internal links & hash fragments across all 18 pages
let checkedLinks = 0;
for (const [route, html] of htmlByRoute.entries()) {
  for (const m of html.matchAll(/\bhref="([^"]+)"/g)) {
    const href = m[1];
    if (href.startsWith("http://") || href.startsWith("https://") || href.startsWith("mailto:")) continue;
    checkedLinks++;
    if (href.startsWith("#")) {
      const frag = href.slice(1);
      assert.equal(idsByRoute.get(route)?.has(frag), true, `Broken local anchor ${href} on ${route}`);
      continue;
    }
    if (href.startsWith("/assets/")) {
      assert.equal(existsSync(resolve("dist", href.slice(1))), true, `Missing static asset ${href} referenced on ${route}`);
      continue;
    }
    const [rawPath, frag] = href.split("#");
    const targetRoute = rawPath.endsWith("/") || rawPath.includes(".") ? rawPath : `${rawPath}/`;
    assert.equal(htmlByRoute.has(targetRoute), true, `Broken internal link '${href}' on ${route}`);
    if (frag) {
      assert.equal(idsByRoute.get(targetRoute)?.has(frag), true, `Broken target anchor '${href}' on ${route}`);
    }
  }
}

// 5. Verify all required static assets exist
for (const asset of [
  "assets/tokens.css",
  "assets/style.css",
  "assets/textbook.css",
  "assets/theme.js",
  "assets/boot.js",
  "assets/site.js",
  "assets/favicon.svg",
  "assets/i18n-zh.js",
  "assets/i18n/zh-common.js",
  "assets/i18n/zh-home.js",
  "assets/i18n/zh-noema.js",
  "assets/i18n/zh-arch-channels.js",
  "assets/i18n/zh-a2a-sec-rel.js",
  "assets/i18n/zh-tb-index.js",
  "assets/i18n/zh-tb-ch01.js",
  "assets/i18n/zh-tb-ch02.js",
  "assets/i18n/zh-tb-ch03.js",
  "assets/i18n/zh-tb-ch04.js",
  "assets/i18n/zh-tb-ch05.js",
  "assets/i18n/zh-tb-ch06.js",
  "assets/i18n/zh-tb-ch07.js",
  "assets/i18n/zh-tb-ch08.js",
]) {
  assert.equal(existsSync(resolve("dist", asset)), true, `Missing built static asset: dist/${asset}`);
}

// 6. Verify zero innerHTML in client JS and <= 750 LOC ceiling across every source file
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

let maxLoc = 0;
let maxLocFile = "";
for (const srcFile of [
  ...walkFiles(resolve("src"), [".mjs", ".js"]),
  ...walkFiles(resolve("public/assets"), [".js", ".css"]),
  ...walkFiles(resolve("scripts"), [".mjs", ".js"]),
]) {
  const loc = readFileSync(srcFile, "utf8").split("\n").length;
  if (loc > maxLoc) {
    maxLoc = loc;
    maxLocFile = srcFile;
  }
  assert.ok(loc <= 750, `File exceeds 750 LOC ceiling (${loc} LOC): ${srcFile}`);
}

assert.equal(PAGES.length, expectedPages.length, `Expected ${expectedPages.length} pages, got ${PAGES.length}`);
assert.ok(allReferencedKeys.size >= 336, `Expected comprehensive zh-CN key coverage (>=336), got ${allReferencedKeys.size}`);
console.log(
  `[web/docs] check passed (${PAGES.length} pages, ${allReferencedKeys.size} bilingual keys, ${checkedLinks} internal links, max file ${maxLoc} LOC: ${maxLocFile.split("/").pop()})`,
);
