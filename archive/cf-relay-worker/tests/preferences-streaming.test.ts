/**
 * Preferences API (`GET/PATCH /api/v1/preferences`), Streaming Markdown auto-close,
 * and 3-Layer Thinking visibility unit & integration tests.
 */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { closeSync, existsSync, openSync, readdirSync, readFileSync, statSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import test from "node:test";
import type { UiPreferences } from "../../../web/app/src/shared/preferences.ts";
import worker from "../src/worker/index.ts";
import { clearJwksCache } from "../src/worker/security/access.ts";
import { createAccessJwtFixture, createTestEnv } from "./harness.ts";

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

test("GET/PATCH /api/v1/preferences persists camelCase prefs matching golden contract and rejects invalid enums", async () => {
  const golden = JSON.parse(
    readFileSync(resolve(REPO_ROOT, "contracts/golden/daemon-api.json"), "utf8"),
  ) as { uiPreferences: UiPreferences };

  const { env } = createTestEnv();

  // 1. Default preferences
  const res1 = await worker.fetch(new Request("https://app.animus.wiki/api/v1/preferences"), env);
  assert.equal(res1.status, 200);
  const def = (await res1.json()) as UiPreferences;
  assert.equal(def.language, "system");
  assert.equal(def.thinkingDisplay, "auto_collapse");
  assert.equal(def.theme, "system");
  assert.equal(def.inspectorVisible, true);

  // 2. Patch with golden payload shape
  const patch1 = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/preferences", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        language: golden.uiPreferences.language,
        thinkingDisplay: "always_expand",
        theme: golden.uiPreferences.theme,
        inspectorVisible: false,
      }),
    }),
    env,
  );
  assert.equal(patch1.status, 200);
  const updated = (await patch1.json()) as UiPreferences;
  assert.equal(updated.language, "zh-CN");
  assert.equal(updated.thinkingDisplay, "always_expand");
  assert.equal(updated.theme, "dark");
  assert.equal(updated.inspectorVisible, false);
  assert.ok(typeof updated.updatedAt === "string" && updated.updatedAt.endsWith("Z"));

  // 3. Partial patch preserves untouched fields across subsequent GET
  const patch2 = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/preferences", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ thinkingDisplay: "always_hide" }),
    }),
    env,
  );
  assert.equal(patch2.status, 200);
  const getAfter = await worker.fetch(new Request("https://app.animus.wiki/api/v1/preferences"), env);
  const persisted = (await getAfter.json()) as UiPreferences;
  assert.equal(persisted.language, "zh-CN");
  assert.equal(persisted.thinkingDisplay, "always_hide");
  assert.equal(persisted.theme, "dark");
  assert.equal(persisted.inspectorVisible, false);

  // 4. Invalid enum -> 400
  for (const bad of [{ language: "fr" }, { theme: "neon" }, { thinkingDisplay: "invalid" }, { inspectorVisible: "yes" }]) {
    const badRes = await worker.fetch(
      new Request("https://app.animus.wiki/api/v1/preferences", {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(bad),
      }),
      env,
    );
    assert.equal(badRes.status, 400, `Expected 400 for invalid preferences patch ${JSON.stringify(bad)}`);
  }

  // 5. Production CF Access fail-closed on /api/v1/preferences
  clearJwksCache();
  const rs256 = await createAccessJwtFixture("RS256");
  const { env: prodEnv } = createTestEnv({
    ENVIRONMENT: "production",
    ANIMUS_DEV_UNSAFE_NO_AUTH: "true",
    CF_ACCESS_TEAM_DOMAIN: "https://example-team.cloudflareaccess.com",
    CF_ACCESS_AUD: "aud-pref-prod",
    CF_ACCESS_STATIC_JWKS: rs256.jwksJson,
  });
  const unauth = await worker.fetch(new Request("https://app.animus.wiki/api/v1/preferences"), prodEnv);
  assert.equal(unauth.status, 401);
});

test("Incremental Streaming Markdown parser auto-closes unfinished fences and resolves Thinking disclosure modes", async () => {
  const mdMod = (await import(resolve(REPO_ROOT, "web/app/public/views/markdown-stream.js"))) as {
    parseStreamingMarkdownBlocks: (src: string) => Array<{
      type: string;
      lang?: string;
      code?: string;
      closed?: boolean;
      headers?: string[];
      rows?: string[][];
    }>;
  };
  const streamMod = (await import(resolve(REPO_ROOT, "web/app/public/views/streaming.js"))) as {
    resolveThinkingVisibility: (
      thinking: { status: string; userExpanded?: boolean },
      mode: string,
    ) => { visible: boolean; expanded: boolean };
  };

  // Unfinished fenced code block auto-closes cleanly while streaming
  const partial = "## Heading\n\nIntro line\n\n```rust\npub fn hello() -> bool {\n  true";
  const blocks = mdMod.parseStreamingMarkdownBlocks(partial);
  assert.equal(blocks.length, 3);
  assert.equal(blocks[0]?.type, "heading");
  assert.equal(blocks[1]?.type, "paragraph");
  assert.equal(blocks[2]?.type, "code");
  assert.equal(blocks[2]?.lang, "rust");
  assert.equal(blocks[2]?.closed, false);
  assert.ok(blocks[2]?.code?.includes("pub fn hello()"));

  // Table parsing & .md-table-wrap wrapper
  const withTable = "| A | B |\n|---|---|\n| 1 | 2 |";
  const tblBlocks = mdMod.parseStreamingMarkdownBlocks(withTable);
  assert.equal(tblBlocks[0]?.type, "table");
  assert.deepEqual(tblBlocks[0]?.headers, ["A", "B"]);
  assert.deepEqual(tblBlocks[0]?.rows, [["1", "2"]]);

  const mdSrc = readFileSync(resolve(REPO_ROOT, "web/app/public/views/markdown-stream.js"), "utf8");
  assert.ok(mdSrc.includes("md-table-wrap"), "markdown-stream.js MUST wrap tables in .md-table-wrap");
  const streamCss = readFileSync(resolve(REPO_ROOT, "web/app/public/stream.css"), "utf8");
  assert.ok(streamCss.includes(".md-table-wrap th { white-space: nowrap; }"));
  assert.ok(streamCss.includes(".md-table-wrap td { overflow-wrap: break-word;"));
  const wbCss = readFileSync(resolve(REPO_ROOT, "web/app/public/workbench.css"), "utf8");
  assert.ok(
    /\.settings-search-wrap input\s*\{[^}]*flex:\s*1;[^}]*width:\s*100%;/s.test(wbCss),
    "workbench.css MUST stretch #settings-search to full width so clear button right-aligns",
  );
  const meshSrc = readFileSync(resolve(REPO_ROOT, "web/app/public/views/mesh.js"), "utf8");
  assert.ok(
    meshSrc.includes("`${h.channel} · ${hostLabel}`"),
    "mesh.js MUST prefix channel before host name in #mesh-host-select so channel is never truncated",
  );

  // 3-Mode Thinking visibility
  assert.deepEqual(streamMod.resolveThinkingVisibility({ status: "summarized" }, "auto_collapse"), {
    visible: true,
    expanded: false,
  });
  assert.deepEqual(streamMod.resolveThinkingVisibility({ status: "summarized" }, "always_hide"), {
    visible: false,
    expanded: false,
  });
  assert.deepEqual(streamMod.resolveThinkingVisibility({ status: "summarized" }, "always_expand"), {
    visible: true,
    expanded: true,
  });
  assert.deepEqual(
    streamMod.resolveThinkingVisibility({ status: "summarized", userExpanded: true }, "auto_collapse"),
    { visible: true, expanded: true },
  );

  // Regression guard (P0-1): updatePreference must always sync to /api/v1/preferences even in demo mode
  const appSrc = readFileSync(resolve(REPO_ROOT, "web/app/public/app.js"), "utf8");
  assert.equal(
    appSrc.includes("if (syncServer && !state.demoMode)"),
    false,
    "updatePreference MUST NOT skip PATCH /api/v1/preferences in demoMode",
  );
  assert.ok(
    appSrc.includes("getLocalPreferencesTimestamp"),
    "boot() MUST guard against stale server defaults overwriting newer local preferences",
  );
  assert.equal(
    appSrc.includes("window.prompt("),
    false,
    "app.js MUST use inline session rename rather than native window.prompt()",
  );
});

test("P0-2 & P1/P2 Regressions: zeroed default contextMeter, offline Pulse empty state, approval dedup & basename path truncation", async () => {
  const storeMod = (await import(resolve(REPO_ROOT, "web/app/public/store.js"))) as {
    createEmptyContextMeter: () => Record<string, unknown>;
    state: {
      demoMode: boolean;
      harnesses: unknown[];
      approvals: Array<{ approvalId: string; status: string }>;
      selfPrRuns: Array<{ runId: string; stage: string; approvalChallengeId?: string }>;
      contextMeter: Record<string, unknown>;
    };
  };
  const streamMod = (await import(resolve(REPO_ROOT, "web/app/public/views/streaming.js"))) as {
    formatTargetPath: (raw: string) => string;
  };

  // P0-2: Default initial state.contextMeter MUST be zeroed (never fake Demo numbers!)
  const emptyMeter = storeMod.createEmptyContextMeter();
  assert.equal(emptyMeter.inputTokens, 0);
  assert.equal(emptyMeter.outputTokens, 0);
  assert.equal(emptyMeter.cacheReadTokens, 0);
  assert.equal(emptyMeter.memoryFrameBytes, 0);
  assert.equal(emptyMeter.avgLatencyMs, 0);
  assert.equal(emptyMeter.turn, 0);
  assert.equal(emptyMeter.rolloverRecommended, false);
  assert.equal(storeMod.state.contextMeter.inputTokens, 0);
  assert.equal(storeMod.state.contextMeter.memoryFrameBytes, 0);

  // Verify fleet-runtime resets contextMeter via createEmptyContextMeter() on 401/offline & live load
  const runtimeSrc = readFileSync(
    resolve(REPO_ROOT, "web/app/public/controllers/fleet-runtime.js"),
    "utf8",
  );
  assert.ok(
    runtimeSrc.includes("state.contextMeter = createEmptyContextMeter()"),
    "fleet-runtime.js MUST zero state.contextMeter on resetLiveState() and loadLiveFleet()",
  );
  assert.equal(
    runtimeSrc.includes("contextMeter: { ...state.contextMeter }"),
    false,
    "loadLiveFleet() MUST NOT shallow-copy stale state.contextMeter into new live sessions",
  );

  // P2-3: Basename-preserving target path truncation
  assert.equal(
    streamMod.formatTargetPath("web/app/public/views/streaming.js"),
    "…/views/streaming.js",
  );
  assert.equal(streamMod.formatTargetPath("web/shared/tokens.css"), "web/shared/tokens.css");

  // P0-2 & P1-11: Verify Pulse empty state (disabled Rollover, zero fake metrics) and Approval dedup
  const distWbPath = resolve(REPO_ROOT, "web/app/dist/views/workbench.js");
  ensureDistBuilt();

  class MiniNode {
    tagName: string;
    className = "";
    disabled = false;
    title = "";
    type = "";
    style: Record<string, string> = {};
    children: MiniNode[] = [];
    private _text = "";
    constructor(tag: string) {
      this.tagName = tag.toUpperCase();
    }
    get textContent(): string {
      return this._text + this.children.map((c) => c.textContent).join(" ");
    }
    set textContent(v: string) {
      this._text = v;
      if (v === "") this.children = [];
    }
    appendChild(c: MiniNode): MiniNode {
      this.children.push(c);
      return c;
    }
    append(...nodes: MiniNode[]): void {
      for (const n of nodes) this.children.push(n);
    }
    addEventListener(): void {}
    setAttribute(): void {}
    findButtons(): MiniNode[] {
      const out: MiniNode[] = [];
      if (this.tagName === "BUTTON") out.push(this);
      for (const c of this.children) out.push(...c.findButtons());
      return out;
    }
  }

  const pulseEl = new MiniNode("div");
  const g = globalThis as unknown as Record<string, unknown>;
  const prevDoc = g.document;
  g.document = {
    createElement: (tag: string) => new MiniNode(tag),
    getElementById: (id: string) => (id === "panel-pulse" ? pulseEl : null),
  };

  try {
    const distStore = (await import(resolve(REPO_ROOT, "web/app/dist/store.js"))) as typeof storeMod;
    const wbMod = (await import(distWbPath)) as {
      renderPulsePanel: () => void;
      getPendingApprovalCount: () => number;
    };

    // Offline / 401 state -> Pulse shows empty explanation & Rollover disabled & zero fake numbers
    distStore.state.demoMode = false;
    distStore.state.harnesses = [];
    distStore.state.contextMeter = distStore.createEmptyContextMeter();
    wbMod.renderPulsePanel();
    assert.equal(pulseEl.textContent.includes("41%"), false, "Offline Pulse MUST NOT show fake 41%");
    assert.equal(pulseEl.textContent.includes("91.4%"), false, "Offline Pulse MUST NOT show fake 91.4%");
    const buttons = pulseEl.findButtons();
    assert.equal(buttons.length, 1);
    assert.equal(buttons[0]?.disabled, true, "Offline Pulse MUST disable Rollover button");

    // Connected 0-turn session -> cache hit rate and latency show "—"
    distStore.state.harnesses = [{ harnessId: "h1", channel: "dev" }];
    wbMod.renderPulsePanel();
    assert.ok(pulseEl.textContent.includes("—"), "0-turn session MUST display '—' for latency/cache hit");

    // P1-11: Self-PR linked to approvalChallengeId counts ONCE, not twice
    distStore.state.selfPrRuns = [
      { runId: "selfpr-1", stage: "awaiting_approval", approvalChallengeId: "appr-1" },
    ];
    distStore.state.approvals = [{ approvalId: "appr-1", status: "pending" }];
    assert.equal(
      wbMod.getPendingApprovalCount(),
      1,
      "Self-PR + linked approvalChallengeId MUST deduplicate to 1 pending item",
    );
  } finally {
    if (prevDoc === undefined) delete g.document;
    else g.document = prevDoc;
  }
});
