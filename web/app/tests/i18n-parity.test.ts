/**
 * Bilingual i18n Parity, On-Demand Dynamic Loading & Zero-Jargon Enforcement Suite.
 *
 * Verifies:
 * 1. 100% exact key parity between `web/app/public/i18n/en.js` and `zh-CN.js` (0 missing, 0 orphans)
 * 2. 100% interpolation placeholder `{name}` parity and zero empty values
 * 3. Every `t("...")` and `data-i18n*` key referenced across `web/app/public/` exists in both catalogs
 * 4. True dynamic `import("./zh-CN.js")` lazy loading (zero static import in boot/entry graph)
 * 5. Zero raw engineering jargon / `TASK_STATE_*` leaked in user-facing UI catalogs & `index.html`
 * 6. `web/docs/` `data-docs-i18n` keys have complete `i18n-zh.js` coverage
 */

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { extname, resolve } from "node:path";
import test from "node:test";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");
const PUBLIC_DIR = resolve(REPO_ROOT, "web/app/public");

function collectFiles(dir: string, exts: string[]): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectFiles(full, exts));
    } else if (exts.includes(extname(full).toLowerCase())) {
      out.push(full);
    }
  }
  return out;
}

function extractPlaceholders(str: string): string[] {
  const matches = str.match(/\{[a-zA-Z0-9_]+\}/g) || [];
  return [...new Set(matches)].sort();
}

test("i18n Parity: en.js and zh-CN.js have 100% identical keys, placeholders, and zero empty strings", async () => {
  const enMod = (await import(resolve(PUBLIC_DIR, "i18n/en.js"))) as {
    locale: string;
    messages: Record<string, string>;
  };
  const zhMod = (await import(resolve(PUBLIC_DIR, "i18n/zh-CN.js"))) as {
    locale: string;
    messages: Record<string, string>;
  };

  assert.equal(enMod.locale, "en");
  assert.equal(zhMod.locale, "zh-CN");

  const enKeys = Object.keys(enMod.messages).sort();
  const zhKeys = Object.keys(zhMod.messages).sort();

  const missingInZh = enKeys.filter((k) => !(k in zhMod.messages));
  const extraInZh = zhKeys.filter((k) => !(k in enMod.messages));

  assert.deepEqual(missingInZh, [], `Keys missing from zh-CN.js: ${missingInZh.join(", ")}`);
  assert.deepEqual(extraInZh, [], `Orphan keys in zh-CN.js not in en.js: ${extraInZh.join(", ")}`);
  assert.ok(enKeys.length >= 120, `Expected comprehensive i18n catalog (>=120 keys), got ${enKeys.length}`);

  for (const key of enKeys) {
    const enVal = enMod.messages[key];
    const zhVal = zhMod.messages[key];
    assert.equal(typeof enVal, "string", `en.js key '${key}' must be a string`);
    assert.equal(typeof zhVal, "string", `zh-CN.js key '${key}' must be a string`);
    assert.ok(enVal!.trim().length > 0, `en.js key '${key}' must not be empty`);
    assert.ok(zhVal!.trim().length > 0, `zh-CN.js key '${key}' must not be empty`);

    const enPh = extractPlaceholders(enVal!);
    const zhPh = extractPlaceholders(zhVal!);
    assert.deepEqual(
      zhPh,
      enPh,
      `Interpolation placeholder mismatch for key '${key}': en=${JSON.stringify(enPh)} vs zh-CN=${JSON.stringify(zhPh)}`,
    );
  }
});

test("i18n Coverage: every t(...) and data-i18n* reference in web/app/public/ resolves in both en and zh-CN", async () => {
  const enMod = (await import(resolve(PUBLIC_DIR, "i18n/en.js"))) as {
    messages: Record<string, string>;
  };
  const zhMod = (await import(resolve(PUBLIC_DIR, "i18n/zh-CN.js"))) as {
    messages: Record<string, string>;
  };

  const referencedKeys = new Set<string>();
  const jsFiles = collectFiles(PUBLIC_DIR, [".js"]);
  const tCallRe = /\bt\(\s*["']([a-zA-Z0-9_.-]+)["']/g;
  const connKeyRe = /setConnStatus\(\s*["']([a-zA-Z0-9_.-]+)["']/g;

  for (const file of jsFiles) {
    const src = readFileSync(file, "utf8");
    for (const re of [tCallRe, connKeyRe]) {
      let m: RegExpExecArray | null;
      while ((m = re.exec(src)) !== null) {
        referencedKeys.add(m[1]!);
      }
    }
  }

  const indexHtml = readFileSync(resolve(PUBLIC_DIR, "index.html"), "utf8");
  const attrRe = /data-i18n(?:-[a-z]+)?\s*=\s*["']([a-zA-Z0-9_.-]+)["']/g;
  let attrMatch: RegExpExecArray | null;
  while ((attrMatch = attrRe.exec(indexHtml)) !== null) {
    referencedKeys.add(attrMatch[1]!);
  }

  assert.ok(referencedKeys.size >= 80, `Expected >= 80 referenced i18n keys, found ${referencedKeys.size}`);

  for (const key of referencedKeys) {
    assert.ok(key in enMod.messages, `Referenced key '${key}' is missing from i18n/en.js`);
    assert.ok(key in zhMod.messages, `Referenced key '${key}' is missing from i18n/zh-CN.js`);
  }
});

test("i18n Runtime: zh-CN loads lazily via dynamic import(), interpolates params & strips raw TASK_STATE_*", async () => {
  const indexSrc = readFileSync(resolve(PUBLIC_DIR, "i18n/index.js"), "utf8");
  const appSrc = readFileSync(resolve(PUBLIC_DIR, "app.js"), "utf8");

  assert.match(indexSrc, /import\(\s*["']\.\/zh-CN\.js["']\s*\)/, "i18n/index.js MUST dynamically import ./zh-CN.js");
  assert.equal(
    /^import\s+.*["']\.\/zh-CN\.js["']/m.test(indexSrc),
    false,
    "i18n/index.js MUST NOT statically import zh-CN.js",
  );
  assert.equal(
    appSrc.includes("zh-CN.js"),
    false,
    "app.js MUST NOT directly reference zh-CN.js",
  );

  const i18n = (await import(resolve(PUBLIC_DIR, "i18n/index.js"))) as {
    setLanguagePreference: (pref: string) => Promise<string>;
    t: (key: string, params?: Record<string, unknown>) => string;
    formatTaskState: (raw: string) => string;
    getLocale: () => string;
  };

  assert.equal(await i18n.setLanguagePreference("en"), "en");
  assert.equal(i18n.getLocale(), "en");
  assert.equal(i18n.t("thinking.summaryDefault", { duration: "2.4s" }), "Thought for 2.4s");
  assert.equal(i18n.formatTaskState("TASK_STATE_WORKING"), "Running");
  assert.equal(i18n.formatTaskState("TASK_STATE_INPUT_REQUIRED").includes("TASK_STATE_"), false);

  assert.equal(await i18n.setLanguagePreference("zh-CN"), "zh-CN");
  assert.equal(i18n.getLocale(), "zh-CN");
  assert.equal(i18n.t("thinking.summaryDefault", { duration: "2.4s" }), "已思考 2.4s");
  assert.equal(i18n.formatTaskState("TASK_STATE_WORKING"), "运行中");
  assert.equal(i18n.formatTaskState("TASK_STATE_COMPLETED"), "已完成");

  // Restore default en for subsequent tests in same process
  await i18n.setLanguagePreference("en");
});

test("Zero Jargon & Docs i18n Parity: forbids raw engineering banners in UI and checks web/docs zh-CN catalog", async () => {
  const enSrc = readFileSync(resolve(PUBLIC_DIR, "i18n/en.js"), "utf8");
  const zhSrc = readFileSync(resolve(PUBLIC_DIR, "i18n/zh-CN.js"), "utf8");
  const indexHtml = readFileSync(resolve(PUBLIC_DIR, "index.html"), "utf8");

  for (const forbidden of [
    "A2A v1.0.1 Relay",
    "Zero-Port WebSocket Hibernation",
    "TIER 2 UNTRUSTED WEBVIEW",
    "NOEMA",
    "NOEMA-CIPHER",
    "TASK_STATE_WORKING",
    "TASK_STATE_COMPLETED",
    "animus relay enroll",
  ]) {
    assert.equal(enSrc.includes(forbidden), false, `en.js must not expose jargon '${forbidden}'`);
    assert.equal(zhSrc.includes(forbidden), false, `zh-CN.js must not expose jargon '${forbidden}'`);
    assert.equal(indexHtml.includes(forbidden), false, `index.html must not expose jargon '${forbidden}'`);
  }

  // Verify web/docs bilingual catalog covers every data-docs-i18n key in pages.mjs & noema-page.mjs
  const docsSources = [
    readFileSync(resolve(REPO_ROOT, "web/docs/src/pages.mjs"), "utf8"),
    readFileSync(resolve(REPO_ROOT, "web/docs/src/noema-page.mjs"), "utf8"),
  ];
  const docsZhMod = (await import(resolve(REPO_ROOT, "web/docs/public/assets/i18n-zh.js"))) as {
    docsZh: Record<string, string>;
  };
  const docsKeyRe = /data-docs-i18n="([a-zA-Z0-9_.-]+)"/g;
  const docsKeys = new Set<string>();
  for (const src of docsSources) {
    let m: RegExpExecArray | null;
    while ((m = docsKeyRe.exec(src)) !== null) {
      docsKeys.add(m[1]!);
    }
  }
  assert.ok(docsKeys.size >= 40, `Expected >= 40 web/docs data-docs-i18n keys, found ${docsKeys.size}`);
  for (const k of docsKeys) {
    assert.ok(
      typeof docsZhMod.docsZh[k] === "string" && docsZhMod.docsZh[k]!.trim().length > 0,
      `web/docs i18n-zh.js missing translation for '${k}'`,
    );
  }
});
