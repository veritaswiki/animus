import assert from "node:assert/strict";
import test from "node:test";
import { resolve } from "node:path";

const DIST_DIR = resolve(import.meta.dirname, "../dist");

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
