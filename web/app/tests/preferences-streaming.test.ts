/**
 * Preferences API (`GET/PATCH /api/v1/preferences`), Streaming Markdown auto-close,
 * and 3-Layer Thinking visibility unit & integration tests.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";
import type { UiPreferences } from "../src/shared/preferences.ts";
import worker from "../src/worker/index.ts";
import { clearJwksCache } from "../src/worker/security/access.ts";
import { createAccessJwtFixture, createTestEnv } from "./harness.ts";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");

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

  // Table parsing
  const withTable = "| A | B |\n|---|---|\n| 1 | 2 |";
  const tblBlocks = mdMod.parseStreamingMarkdownBlocks(withTable);
  assert.equal(tblBlocks[0]?.type, "table");
  assert.deepEqual(tblBlocks[0]?.headers, ["A", "B"]);
  assert.deepEqual(tblBlocks[0]?.rows, [["1", "2"]]);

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
});
