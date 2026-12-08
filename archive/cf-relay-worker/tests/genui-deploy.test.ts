import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { closeSync, existsSync, openSync, readdirSync, readFileSync, statSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import test from "node:test";
import {
  TIER2_IFRAME_SANDBOX,
  TIER2_SRCDOC_CSP,
  buildSandboxedTier2Srcdoc,
  validateTier2Html,
  validateTier2Widget,
  type CardSchema,
} from "../../../web/app/src/shared/genui.ts";
import worker from "../src/worker/index.ts";
import { APP_SPA_CSP } from "../src/worker/security/headers.ts";
import { createTestEnv } from "./harness.ts";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");
const PUBLIC_DIR = resolve(REPO_ROOT, "web/app/public");
const SHARED_DIR = resolve(REPO_ROOT, "web/shared");
const DIST_DIR = resolve(REPO_ROOT, "web/app/dist");
const DIST_CRITICAL_FILES = [
  "api.js",
  "store.js",
  "genui.js",
  "controllers/fleet-runtime.js",
  "views/chat.js",
  "views/mesh.js",
  "views/workbench.js",
];
const DIST_SLEEP_BUF = new Int32Array(new SharedArrayBuffer(4));

function latestMtimeMs(dir: string): number {
  let latest = 0;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      const sub = latestMtimeMs(full);
      if (sub > latest) latest = sub;
    } else {
      const m = statSync(full).mtimeMs;
      if (m > latest) latest = m;
    }
  }
  return latest;
}

function isDistFresh(): boolean {
  try {
    let oldestDist = Number.POSITIVE_INFINITY;
    for (const rel of DIST_CRITICAL_FILES) {
      const full = resolve(DIST_DIR, rel);
      if (!existsSync(full)) return false;
      const m = statSync(full).mtimeMs;
      if (m < oldestDist) oldestDist = m;
    }
    if (!Number.isFinite(oldestDist)) return false;
    if (latestMtimeMs(PUBLIC_DIR) > oldestDist) return false;
    if (existsSync(SHARED_DIR) && latestMtimeMs(SHARED_DIR) > oldestDist) return false;
    return true;
  } catch {
    return false;
  }
}

function ensureDistBuilt(): void {
  const lockKey = Buffer.from(DIST_DIR).toString("hex").slice(-16);
  const lockPath = resolve(tmpdir(), `animus-web-app-dist-${lockKey}.lock`);
  const deadline = Date.now() + 35_000;
  let fd: number | null = null;
  while (fd === null) {
    try {
      fd = openSync(lockPath, "wx");
    } catch (err: unknown) {
      const code = (err as NodeJS.ErrnoException)?.code;
      if (code !== "EEXIST") throw err;
      try {
        if (Date.now() - statSync(lockPath).mtimeMs > 30_000) {
          unlinkSync(lockPath);
          continue;
        }
      } catch {
      }
      if (Date.now() > deadline) {
        throw new Error(`Timed out waiting for dist build lock: ${lockPath}`);
      }
      Atomics.wait(DIST_SLEEP_BUF, 0, 0, 50);
    }
  }
  try {
    if (!isDistFresh()) {
      execFileSync(process.execPath, [resolve(REPO_ROOT, "web/app/scripts/build.mjs")], {
        cwd: resolve(REPO_ROOT, "web/app"),
        stdio: "pipe",
      });
    }
  } finally {
    try {
      closeSync(fd);
    } catch {}
    try {
      unlinkSync(lockPath);
    } catch {}
  }
}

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

  // Safe self-contained SVG widget builds CSP-wrapped srcdoc (with optional theme adaptation)
  const safeHtml = '<svg viewBox="0 0 100 40"><path d="M0 20 L100 10"/></svg>';
  assert.equal(validateTier2Html(safeHtml).ok, true);
  const srcdoc = buildSandboxedTier2Srcdoc(safeHtml);
  assert.ok(srcdoc.includes(TIER2_SRCDOC_CSP));
  assert.ok(srcdoc.includes(safeHtml));
  const lightSrcdoc = buildSandboxedTier2Srcdoc(safeHtml, "w-light", { theme: "light" });
  assert.ok(lightSrcdoc.includes('data-theme="light"'));
  assert.ok(lightSrcdoc.includes("--t2-accent"));
  assert.ok(lightSrcdoc.includes("animus.resize"));
  assert.ok(lightSrcdoc.includes("animus.theme"));

  // buildSandboxedTier2Srcdoc MUST escape </script>, <!--, and JS line separators in widgetId
  const hostileWidgetId = '</script><script>alert(1)</script><!--\u2028\u2029';
  const escapedSrcdoc = buildSandboxedTier2Srcdoc(safeHtml, hostileWidgetId);
  const headScriptMatch = escapedSrcdoc.match(/<head>[\s\S]*?<script>([\s\S]*?)<\/script>/);
  assert.ok(headScriptMatch, "expected inline action bridge script in <head>");
  const headScript = headScriptMatch[1]!;
  assert.equal(headScript.includes("</script>"), false, "raw </script> must never appear in inline script");
  assert.equal(headScript.includes("<!--"), false, "raw <!-- must never appear in inline script");
  assert.equal(headScript.includes("\u2028"), false, "raw U+2028 must be escaped in inline script");
  assert.equal(headScript.includes("\u2029"), false, "raw U+2029 must be escaped in inline script");
  assert.ok(headScript.includes("\\u003c/script\\u003e"));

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

  // Unknown widget.kind and non-positive / NaN / non-integer max_height_px MUST be rejected
  assert.equal(
    validateTier2Widget({
      kind: "unknown_kind" as unknown as "html_widget",
      title: "Bad kind",
      html: safeHtml,
      summary: "bad",
    }).ok,
    false,
  );
  for (const badHeight of [0, -10, Number.NaN, Number.POSITIVE_INFINITY, 120.5, 1801]) {
    assert.equal(
      validateTier2Widget({
        kind: "html_widget",
        title: "Bad height",
        html: safeHtml,
        summary: "bad",
        max_height_px: badHeight,
      }).ok,
      false,
      `html_widget must reject invalid max_height_px=${String(badHeight)}`,
    );
    assert.equal(
      validateTier2Widget({
        kind: "ui_template",
        template_uri: "ui://animus/dag-view",
        title: "Bad height",
        structured_content: {},
        max_height_px: badHeight,
      }).ok,
      false,
      `ui_template must reject invalid max_height_px=${String(badHeight)}`,
    );
  }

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

test("SPA Tier 2 delegated window.message listener zero-leak & incremental append-only chat rendering", async () => {
  ensureDistBuilt();

  // Minimal DOM + Window harness to test real SPA modules deterministically under Node 22
  class FakeElement {
    tagName: string;
    className = "";
    dataset: Record<string, string> = {};
    style: Record<string, string> = {};
    attributes = new Map<string, string>();
    children: FakeElement[] = [];
    parentNode: FakeElement | null = null;
    isConnected = false;
    srcdoc = "";
    contentWindow: Record<string, unknown> | null = null;
    scrollTop = 0;
    scrollHeight = 100;
    private _textContent = "";

    constructor(tag: string) {
      this.tagName = tag.toUpperCase();
      if (this.tagName === "IFRAME") {
        this.contentWindow = { __iframeRef: this };
      }
    }

    get textContent(): string {
      return this._textContent;
    }

    set textContent(v: string) {
      this._textContent = v;
      if (v === "") {
        for (const c of this.children) {
          c.setConnectedRecursive(false);
          c.parentNode = null;
        }
        this.children = [];
      }
    }

    setConnectedRecursive(connected: boolean): void {
      this.isConnected = connected;
      for (const c of this.children) c.setConnectedRecursive(connected);
    }

    setAttribute(k: string, v: string): void {
      this.attributes.set(k, v);
    }

    getAttribute(k: string): string | null {
      return this.attributes.get(k) ?? null;
    }

    addEventListener(): void {
      // No-op for unit mock
    }

    appendChild(child: FakeElement): FakeElement {
      child.parentNode = this;
      this.children.push(child);
      child.setConnectedRecursive(this.isConnected);
      return child;
    }

    append(...nodes: FakeElement[]): void {
      for (const n of nodes) this.appendChild(n);
    }

    remove(): void {
      if (this.parentNode) {
        const idx = this.parentNode.children.indexOf(this);
        if (idx >= 0) this.parentNode.children.splice(idx, 1);
      }
      this.parentNode = null;
      this.setConnectedRecursive(false);
    }

    querySelector(selector: string): FakeElement | null {
      const cls = selector.startsWith(".") ? selector.slice(1) : "";
      for (const c of this.children) {
        if (cls && c.className.split(/\s+/).includes(cls)) return c;
        const found = c.querySelector(selector);
        if (found) return found;
      }
      return null;
    }

    querySelectorAll(selector: string): FakeElement[] {
      const out: FakeElement[] = [];
      const [tagPart, clsPart] = selector.split(".");
      for (const c of this.children) {
        const tagOk = !tagPart || c.tagName === tagPart.toUpperCase();
        const clsOk = !clsPart || c.className.split(/\s+/).includes(clsPart);
        if (tagOk && clsOk) out.push(c);
        out.push(...c.querySelectorAll(selector));
      }
      return out;
    }
  }

  let iframeCreatedCount = 0;
  const windowMessageListeners: Array<(ev: unknown) => void> = [];
  const g = globalThis as unknown as Record<string, unknown>;
  const prevDoc = g.document;
  const prevWin = g.window;

  const chatContainer = new FakeElement("div");
  chatContainer.isConnected = true;

  g.document = {
    createElement(tag: string) {
      if (tag.toLowerCase() === "iframe") iframeCreatedCount += 1;
      return new FakeElement(tag);
    },
    getElementById(id: string) {
      return id === "chat-stream" ? chatContainer : null;
    },
  };
  g.window = {
    addEventListener(type: string, fn: (ev: unknown) => void) {
      if (type === "message") windowMessageListeners.push(fn);
    },
    confirm: () => true,
  };

  try {
    const genuiMod = (await import(resolve(REPO_ROOT, "web/app/dist/genui.js"))) as {
      renderTier2Widget: (w: unknown, cb: (e: unknown) => void) => FakeElement;
      getRegisteredTier2WidgetCount: () => number;
    };
    const chatMod = (await import(resolve(REPO_ROOT, "web/app/dist/views/chat.js"))) as {
      appendChatMessage: (entry: unknown, cb: (e: unknown) => void, container?: unknown) => void;
      clearChatStream: (cb: (e: unknown) => void, container?: unknown) => void;
    };

    const actions: Array<{ actionId: string; widgetId?: string; payload?: unknown }> = [];
    const onAction = (evt: unknown) => actions.push(evt as { actionId: string; widgetId?: string; payload?: unknown });

    // 1. Append a Tier 2 widget message into chat stream
    chatMod.appendChatMessage(
      {
        artifactId: "art-tier2-1",
        role: "ROLE_AGENT",
        harnessId: "dev-1",
        tier2: {
          kind: "html_widget",
          widgetId: "w-1",
          title: "Sparkline",
          summary: "Offline SVG",
          html: "<svg viewBox=\"0 0 10 10\"></svg>",
        },
        ts: Date.now(),
      },
      onAction,
      chatContainer,
    );

    const firstIframe = chatContainer.querySelectorAll("iframe.tier2-iframe")[0]!;
    assert.ok(firstIframe);
    assert.equal(firstIframe.attributes.get("sandbox"), "allow-scripts");
    assert.equal(iframeCreatedCount, 1);
    assert.equal(windowMessageListeners.length, 1, "MUST install exactly ONE delegated window.message listener");

    // 2. Append 5 subsequent messages & update an existing message -> Tier 2 iframe MUST NEVER be recreated!
    for (let i = 0; i < 5; i++) {
      chatMod.appendChatMessage(
        {
          messageId: `msg-${i}`,
          role: "ROLE_AGENT",
          harnessId: "dev-1",
          text: `Stream chunk ${i}`,
          ts: Date.now(),
        },
        onAction,
        chatContainer,
      );
    }
    chatMod.appendChatMessage(
      {
        messageId: "msg-0",
        role: "ROLE_AGENT",
        harnessId: "dev-1",
        state: "TASK_STATE_COMPLETED",
        text: "Stream chunk 0 (updated)",
        ts: Date.now(),
      },
      onAction,
      chatContainer,
    );

    const iframesAfter = chatContainer.querySelectorAll("iframe.tier2-iframe");
    assert.equal(iframesAfter.length, 1);
    assert.strictEqual(iframesAfter[0], firstIframe, "Existing Tier 2 iframe DOM node MUST be preserved across new messages");
    assert.equal(iframeCreatedCount, 1, "Zero iframe rebuilds permitted on incremental chat append");

    // 2b. Regression guard (P0-1): Tool activity group MUST NOT duplicate across repeated stream re-renders
    chatMod.appendChatMessage(
      {
        id: "turn-with-tools",
        role: "ROLE_AGENT",
        harnessId: "dev-1",
        toolGroups: [
          {
            group_id: "grp-demo-01",
            status: "completed",
            semantic_label: "Completed 4 actions",
            completed_count: 4,
            total_count: 4,
            duration_ms: 1890,
            steps: [
              { step_id: "s1", category: "read", title: "Inspect", status: "completed", duration_ms: 90 },
            ],
          },
        ],
        text: "Initial turn text",
        ts: Date.now(),
      },
      onAction,
      chatContainer,
    );
    assert.equal(chatContainer.querySelectorAll("div.tool-group").length, 1);

    // Trigger 3 subsequent stream updates & sibling appends -> still strictly 1 tool-group node!
    for (let k = 0; k < 3; k++) {
      chatMod.appendChatMessage(
        {
          id: `stream-sibling-${k}`,
          role: "ROLE_AGENT",
          harnessId: "dev-1",
          text: `Streaming delta ${k}`,
          ts: Date.now(),
        },
        onAction,
        chatContainer,
      );
    }
    assert.equal(
      chatContainer.querySelectorAll("div.tool-group").length,
      1,
      "P0-1 regression: tool activity group MUST be reused idempotently without DOM cloning",
    );

    // 3. Render 8 additional Tier 2 widgets -> STILL only 1 global window.message listener!
    const extraIframes: FakeElement[] = [];
    for (let i = 0; i < 8; i++) {
      const card = genuiMod.renderTier2Widget(
        {
          kind: "html_widget",
          widgetId: `extra-${i}`,
          title: `Extra ${i}`,
          summary: "Offline",
          html: "<p>ok</p>",
        },
        onAction,
      );
      chatContainer.appendChild(card);
      extraIframes.push(card.querySelectorAll("iframe.tier2-iframe")[0]!);
    }
    assert.equal(
      windowMessageListeners.length,
      1,
      "Global window.message listener count MUST remain O(1) = 1 across 9 Tier 2 widgets",
    );
    assert.equal(genuiMod.getRegisteredTier2WidgetCount(), 9);

    // 4. Delegated listener routes strictly by contentWindow & rejects spoofed source
    const listener = windowMessageListeners[0]!;
    listener({
      source: extraIframes[3]!.contentWindow,
      data: { type: "animus.action", widgetId: "extra-3", actionId: "ping.widget", payload: { n: 3 } },
    });
    listener({
      source: { unknownWindow: true },
      data: { type: "animus.action", widgetId: "extra-3", actionId: "spoofed", payload: null },
    });
    assert.equal(actions.length, 1);
    assert.equal(actions[0]?.actionId, "ping.widget");
    assert.equal(actions[0]?.widgetId, "extra-3");

    // 5. Clearing chat disposes all registered Tier 2 widget handlers -> 0 retained references!
    chatMod.clearChatStream(onAction, chatContainer);
    assert.equal(genuiMod.getRegisteredTier2WidgetCount(), 0);
  } finally {
    if (prevDoc === undefined) delete g.document;
    else g.document = prevDoc;
    if (prevWin === undefined) delete g.window;
    else g.window = prevWin;
  }
});
