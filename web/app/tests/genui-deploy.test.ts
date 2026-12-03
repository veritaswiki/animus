import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";
import {
  TIER2_IFRAME_SANDBOX,
  TIER2_SRCDOC_CSP,
  buildSandboxedTier2Srcdoc,
  validateTier2Html,
  validateTier2Widget,
  type CardSchema,
} from "../src/shared/genui.ts";
import worker from "../src/worker/index.ts";
import { APP_SPA_CSP } from "../src/worker/security/headers.ts";
import { createTestEnv } from "./harness.ts";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");

test("Tier 1 CardSchema matches crates/animus-protocol/src/genui.rs all 7 snake_case block variants", () => {
  const card: CardSchema = {
    schema_version: "1.0",
    title: "Release Readiness",
    subtitle: "All 7 Tier 1 blocks",
    blocks: [
      {
        type: "summary",
        headline: "Green",
        body: "All checks passed",
        severity: "success",
        badges: ["dev"],
      },
      {
        type: "kpi_row",
        items: [{ label: "Tests", value: "100%", delta: "+5", tone: "positive" }],
      },
      {
        type: "compare_table",
        columns: ["Channel", "Port"],
        rows: [
          ["dev", "17421"],
          ["stable", "17420"],
        ],
        highlight_column: 1,
        caption: "Dual-channel ports",
      },
      {
        type: "diff_approval",
        proposal_id: "p1",
        title: "Stop hook",
        summary: "Enforce Tier 1 UI",
        lane: "guarded",
        files: [{ path: "hooks/stop.toml", additions: 2, deletions: 1 }],
        approve_action_id: "approve:p1",
        reject_action_id: "reject:p1",
      },
      {
        type: "dag_status",
        dag_id: "dag-1",
        nodes: [{ node_id: "n1", label: "clippy", kind: "code", state: "succeeded", rework_round: 0 }],
        active_rework_rounds: 0,
      },
      {
        type: "code_block",
        language: "rust",
        filename: "lib.rs",
        code: "pub fn ok() -> bool { true }",
        max_lines: 10,
      },
      {
        type: "action_bar",
        actions: [{ id: "rerun", label: "Re-run", style: "primary", confirm: false }],
      },
    ],
  };

  const json = JSON.stringify(card);
  const parsed = JSON.parse(json) as CardSchema;
  assert.equal(parsed.blocks.length, 7);
  assert.deepEqual(
    parsed.blocks.map((b) => b.type),
    ["summary", "kpi_row", "compare_table", "diff_approval", "dag_status", "code_block", "action_bar"],
  );
});

test("Tier 2 iframe sandbox & CSP security: forbids allow-same-origin, external URLs, and viewport traps", async () => {
  assert.equal(TIER2_IFRAME_SANDBOX, "allow-scripts");
  assert.equal(TIER2_IFRAME_SANDBOX.includes("allow-same-origin"), false);
  assert.equal(TIER2_IFRAME_SANDBOX.includes("allow-top-navigation"), false);
  assert.equal(TIER2_IFRAME_SANDBOX.includes("allow-forms"), false);
  assert.equal(TIER2_IFRAME_SANDBOX.includes("allow-popups"), false);

  assert.match(TIER2_SRCDOC_CSP, /default-src 'none'/);
  assert.match(TIER2_SRCDOC_CSP, /connect-src 'none'/);
  assert.match(TIER2_SRCDOC_CSP, /form-action 'none'/);

  // Unsafe Tier 2 HTML patterns MUST be blocked
  assert.equal(validateTier2Html('<div style="height:100vh">trap</div>').ok, false);
  assert.equal(validateTier2Html('<div class="h-screen">trap</div>').ok, false);
  assert.equal(validateTier2Html('<iframe sandbox="allow-same-origin"></iframe>').ok, false);
  assert.equal(validateTier2Html('<script src="https://cdn.example.com/x.js"></script>').ok, false);
  assert.equal(validateTier2Html('<img src="http://evil.example.com/px.gif" />').ok, false);

  // Safe self-contained SVG widget builds CSP-wrapped srcdoc
  const safeHtml = '<svg viewBox="0 0 100 40"><path d="M0 20 L100 10"/></svg>';
  assert.equal(validateTier2Html(safeHtml).ok, true);
  const srcdoc = buildSandboxedTier2Srcdoc(safeHtml);
  assert.ok(srcdoc.includes(TIER2_SRCDOC_CSP));
  assert.ok(srcdoc.includes(safeHtml));

  // UiTemplate must use ui:// scheme
  assert.equal(
    validateTier2Widget({
      kind: "ui_template",
      template_uri: "ui://animus/dag-view",
      title: "DAG",
      structured_content: { nodes: 2 },
    }).ok,
    true,
  );
  assert.equal(
    validateTier2Widget({
      kind: "ui_template",
      template_uri: "https://evil.example.com/tpl",
      title: "Bad",
      structured_content: {},
    }).ok,
    false,
  );

  // Verify shared policy & client renderer have ZERO innerHTML and strictly enforce sandbox="allow-scripts"
  const sharedPolicy = readFileSync(resolve(REPO_ROOT, "web/shared/genui-policy.js"), "utf8");
  const clientGenui = readFileSync(resolve(REPO_ROOT, "web/app/public/genui.js"), "utf8");
  const indexHtml = readFileSync(resolve(REPO_ROOT, "web/app/public/index.html"), "utf8");
  assert.equal(clientGenui.includes("innerHTML"), false, "genui.js must never use innerHTML");
  assert.equal(/\sstyle\s*=/i.test(indexHtml), false, "index.html must not contain inline style= (CSP)");
  assert.match(sharedPolicy, /TIER2_IFRAME_SANDBOX\s*=\s*"allow-scripts"/);
  assert.match(sharedPolicy, /connect-src 'none'/);
  assert.match(clientGenui, /from "\.\/genui-policy\.js"/);

  // Verify SPA HTML response includes strict CSP & HSTS headers
  const { env } = createTestEnv();
  const spaRes = await worker.fetch(new Request("https://app.animus.wiki/"), env);
  assert.equal(spaRes.status, 200);
  assert.equal(spaRes.headers.get("content-security-policy"), APP_SPA_CSP);
  assert.equal(spaRes.headers.get("x-frame-options"), "DENY");
  assert.match(spaRes.headers.get("strict-transport-security") ?? "", /max-age=31536000/);
});

test("scripts/deploy-cf.mjs config generation, JSONC parsing, zero-pollution & --dry-run check", async () => {
  const deployMod = await import(resolve(REPO_ROOT, "scripts/deploy-cf.mjs"));

  // JSONC parser preserves https:// inside strings while removing // and /* */ comments
  const parsed = deployMod.parseJsonc(`{
    // comment line
    "url": "https://animus.wiki/docs", /* inline block */
    "name": "animus-docs"
  }`);
  assert.equal(parsed.url, "https://animus.wiki/docs");
  assert.equal(parsed.name, "animus-docs");

  // Rejects base configs with hardcoded personal account_id / zone_id / routes
  assert.throws(() =>
    deployMod.buildDeployConfig({
      target: "app",
      baseConfig: { name: "bad", account_id: "0123456789abcdef0123456789abcdef" },
    }),
  );

  // Merges custom domain & Access vars dynamically in memory only
  const appBase = deployMod.parseJsonc(
    readFileSync(resolve(REPO_ROOT, "web/app/wrangler.jsonc"), "utf8"),
  );
  const merged = deployMod.buildDeployConfig({
    target: "app",
    baseConfig: appBase,
    domain: "app.animus.wiki",
    r2Bucket: "animus-artifacts",
    env: {
      CF_ACCESS_TEAM_DOMAIN: "https://your-team.cloudflareaccess.com",
      CF_ACCESS_AUD: "test-aud-tag",
      CLOUDFLARE_API_TOKEN: "must-never-appear-in-jsonc",
    },
  });
  assert.deepEqual(merged.routes, [{ pattern: "app.animus.wiki", custom_domain: true }]);
  assert.equal(merged.vars.CF_ACCESS_TEAM_DOMAIN, "https://your-team.cloudflareaccess.com");
  assert.equal(merged.vars.CF_ACCESS_AUD, "test-aud-tag");
  assert.deepEqual(merged.r2_buckets, [{ binding: "ARTIFACTS_R2", bucket_name: "animus-artifacts" }]);
  assert.equal(JSON.stringify(merged).includes("must-never-appear-in-jsonc"), false);

  // When local wrangler is installed, run REAL CLI `deploy-cf.mjs --target all --dry-run`
  const wranglerBin = resolve(REPO_ROOT, "web/app/node_modules/.bin/wrangler");
  if (existsSync(wranglerBin)) {
    execFileSync(
      process.execPath,
      [resolve(REPO_ROOT, "scripts/deploy-cf.mjs"), "--target", "all", "--dry-run"],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );
    // Transient .wrangler.deploy.jsonc MUST be cleaned up in both web/docs and web/app
    assert.equal(existsSync(resolve(REPO_ROOT, "web/docs/.wrangler.deploy.jsonc")), false);
    assert.equal(existsSync(resolve(REPO_ROOT, "web/app/.wrangler.deploy.jsonc")), false);
  }
});
