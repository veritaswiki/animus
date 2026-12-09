import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { extname, resolve } from "node:path";
import test from "node:test";

const WEB_APP_DIR = resolve(import.meta.dirname, "..");
const DIST_DIR = resolve(WEB_APP_DIR, "dist");

function collectSourceFiles(dir: string, exts: string[]): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "dist" || entry.name === "node_modules") continue;
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectSourceFiles(full, exts));
    } else if (exts.includes(extname(full).toLowerCase())) {
      out.push(full);
    }
  }
  return out;
}

test("api.js routes mesh, hot-reload, and noema calls cleanly across daemon and hub modes", async () => {
  const storeMod = (await import(resolve(DIST_DIR, "store.js"))) as {
    state: { apiMode: string };
  };
  const apiMod = (await import(resolve(DIST_DIR, "api.js"))) as {
    fetchHostAgents: (h: string) => Promise<unknown>;
    postMeshDispatch: (p: Record<string, unknown>) => Promise<{ ok: boolean }>;
    postMeshSessionAction: (
      h: string,
      id: string,
      a: string,
      p?: Record<string, unknown>,
    ) => Promise<{ ok: boolean }>;
    postMeshHotReload: (h: string, p?: Record<string, unknown>) => Promise<{ ok: boolean }>;
    fetchNoemaTopology: () => Promise<{ ok: boolean }>;
    postNoemaSpawn: (p?: Record<string, unknown>) => Promise<{ ok: boolean }>;
    postNoemaPromote: (id: string, p?: Record<string, unknown>) => Promise<{ ok: boolean }>;
    postNoemaRetire: (id: string, p?: Record<string, unknown>) => Promise<{ ok: boolean }>;
    postNoemaMitosis: (p?: Record<string, unknown>) => Promise<{ ok: boolean }>;
  };

  const calls: string[] = [];
  const origFetch = globalThis.fetch;
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    calls.push(url);
    return new Response(JSON.stringify({ agents: [], ok: true }), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  }) as typeof fetch;

  try {
    storeMod.state.apiMode = "daemon";
    await apiMod.fetchHostAgents("local-host");
    await apiMod.postMeshDispatch({ prompt: "hi" });
    await apiMod.postMeshSessionAction("local-host", "sess-1", "cancel");
    await apiMod.postMeshHotReload("local-host");
    await apiMod.fetchNoemaTopology();
    await apiMod.postNoemaSpawn({});
    await apiMod.postNoemaPromote("locus-1");
    await apiMod.postNoemaRetire("locus-1");
    await apiMod.postNoemaMitosis({});

    assert.deepEqual(calls, [
      "/api/v1/mesh/hosts/local-host/agents",
      "/api/v1/mesh/dispatch",
      "/api/v1/mesh/sessions/local-host/sess-1/cancel",
      "/api/v1/hot-reload",
      "/api/v1/noema/topology",
      "/api/v1/noema/loci/spawn",
      "/api/v1/noema/loci/locus-1/promote",
      "/api/v1/noema/loci/locus-1/retire",
      "/api/v1/noema/mitosis",
    ]);

    calls.length = 0;
    storeMod.state.apiMode = "hub";
    await apiMod.fetchHostAgents("cloud-dev");
    await apiMod.postMeshDispatch({ prompt: "hi" });
    await apiMod.postMeshSessionAction("cloud-dev", "sess-1", "cancel");
    await apiMod.postMeshHotReload("cloud-dev");
    await apiMod.fetchNoemaTopology();
    await apiMod.postNoemaSpawn({});
    await apiMod.postNoemaPromote("locus-1");
    await apiMod.postNoemaRetire("locus-1");
    await apiMod.postNoemaMitosis({});

    assert.deepEqual(calls, [
      "/api/hosts/cloud-dev/agents",
      "/api/mesh/dispatch",
      "/api/mesh/sessions/cloud-dev/sess-1/cancel",
      "/api/mesh/hosts/cloud-dev/hot-reload",
      "/api/noema/topology",
      "/api/noema/loci/spawn",
      "/api/noema/loci/locus-1/promote",
      "/api/noema/loci/locus-1/retire",
      "/api/noema/mitosis",
    ]);
  } finally {
    storeMod.state.apiMode = "hub";
    globalThis.fetch = origFetch;
  }
});

test("api.js attaches Bearer auth with Headers instances and exchanges local auth session", async () => {
  const apiMod = (await import(resolve(DIST_DIR, "api.js"))) as {
    getLocalAuthToken: () => string;
    setLocalAuthToken: (t: string) => void;
    fetchWithTimeout: (url: string, init?: RequestInit, ms?: number) => Promise<Response>;
    postLocalAuthSession: () => Promise<{ ok: boolean; status: number; data: Record<string, unknown> }>;
  };

  const bag = new Map<string, string>();
  const origStorage = (globalThis as { sessionStorage?: Storage }).sessionStorage;
  const origFetch = globalThis.fetch;
  (globalThis as { sessionStorage?: unknown }).sessionStorage = {
    getItem: (k: string) => bag.get(k) ?? null,
    setItem: (k: string, v: string) => {
      bag.set(k, v);
    },
    removeItem: (k: string) => {
      bag.delete(k);
    },
  };

  const seen: Array<{ url: string; auth: string | null; custom: string | null }> = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const h = new Headers(init?.headers);
    seen.push({ url, auth: h.get("authorization"), custom: h.get("x-test-header") });
    return new Response(JSON.stringify({ authenticated: true }), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  }) as typeof fetch;

  try {
    apiMod.setLocalAuthToken("tok-123");
    assert.equal(apiMod.getLocalAuthToken(), "tok-123");
    const hdrs = new Headers({ "x-test-header": "keep-me" });
    await apiMod.fetchWithTimeout("/api/v1/sessions", { headers: hdrs }, 5000);
    const sessionRes = await apiMod.postLocalAuthSession();
    assert.equal(sessionRes.ok, true);
    assert.deepEqual(seen, [
      { url: "/api/v1/sessions", auth: "Bearer tok-123", custom: "keep-me" },
      { url: "/api/v1/auth/session", auth: "Bearer tok-123", custom: null },
    ]);
    apiMod.setLocalAuthToken("");
    assert.equal(apiMod.getLocalAuthToken(), "");
  } finally {
    globalThis.fetch = origFetch;
    if (origStorage === undefined) delete (globalThis as { sessionStorage?: Storage }).sessionStorage;
    else (globalThis as { sessionStorage?: Storage }).sessionStorage = origStorage;
  }
});

test("api.js buildPeerPairCommand builds zero-relay animus peer commands", async () => {
  const apiMod = (await import(resolve(DIST_DIR, "api.js"))) as {
    buildPeerPairCommand: (channel: string, peerId?: string, origin?: string) => string;
  };
  const cmdWithPeer = apiMod.buildPeerPairCommand("stable", "studio-mac", "http://127.0.0.1:17421/");
  assert.equal(cmdWithPeer, "animus peer pair --endpoint http://127.0.0.1:17421 --channel stable --peer studio-mac");
  const cmdDefault = apiMod.buildPeerPairCommand("dev", "", "http://127.0.0.1:17421");
  assert.equal(cmdDefault, "animus peer pair --endpoint http://127.0.0.1:17421 --channel dev");
  assert.equal(cmdWithPeer.includes("relay " + "enroll"), false);
});

test("Zero-Relay Convergence Gate: web/app forbids archive imports, workers-types/wrangler config, and legacy relay enroll strings", () => {
  const archiveNeedle = "archive/" + "cf-relay-worker";
  const workersTypesNeedle = "@cloudflare/" + "workers-types";
  const wranglerNeedle = "wran" + "gler";
  const relayEnrollNeedle = "animus relay " + "enroll";

  const codeFiles = [
    ...collectSourceFiles(resolve(WEB_APP_DIR, "src"), [".ts", ".js", ".mjs"]),
    ...collectSourceFiles(resolve(WEB_APP_DIR, "public"), [".js", ".mjs", ".html", ".css"]),
    ...collectSourceFiles(resolve(WEB_APP_DIR, "tests"), [".ts", ".js", ".mjs"]),
  ];

  for (const file of codeFiles) {
    const content = readFileSync(file, "utf8");
    assert.equal(
      content.includes(archiveNeedle),
      false,
      `Forbidden archive import/reference found in ${file}`,
    );
  }

  const runtimeAndConfigFiles = [
    resolve(WEB_APP_DIR, "tsconfig.json"),
    resolve(WEB_APP_DIR, "tsconfig.check.json"),
    ...collectSourceFiles(resolve(WEB_APP_DIR, "src"), [".ts", ".js", ".mjs"]),
    ...collectSourceFiles(resolve(WEB_APP_DIR, "public"), [".js", ".mjs", ".html"]),
  ];

  for (const file of runtimeAndConfigFiles) {
    const content = readFileSync(file, "utf8");
    assert.equal(
      content.includes(workersTypesNeedle),
      false,
      `Forbidden workers-types reference found in ${file}`,
    );
    assert.equal(
      content.toLowerCase().includes(wranglerNeedle),
      false,
      `Forbidden wrangler reference found in ${file}`,
    );
  }

  for (const file of collectSourceFiles(resolve(WEB_APP_DIR, "public"), [".js", ".mjs", ".html"])) {
    const content = readFileSync(file, "utf8");
    assert.equal(
      content.includes(relayEnrollNeedle),
      false,
      `Forbidden legacy relay enroll string found in ${file}`,
    );
  }
});
