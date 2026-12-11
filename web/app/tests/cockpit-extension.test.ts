import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";

const WEB_APP_DIR = resolve(import.meta.dirname, "..");
const DIST_DIR = resolve(WEB_APP_DIR, "dist");

interface MockNode {
  tag: string;
  className: string;
  textContent: string;
  type?: string;
  attrs: Record<string, string>;
  children: MockNode[];
  listeners: Record<string, Array<() => void>>;
  appendChild: (child: MockNode) => MockNode;
  setAttribute: (k: string, v: string) => void;
  addEventListener: (ev: string, fn: () => void) => void;
}

function makeMockNode(tag: string): MockNode {
  const node: MockNode = {
    tag,
    className: "",
    textContent: "",
    attrs: {},
    children: [],
    listeners: {},
    appendChild(child: MockNode) {
      node.children.push(child);
      return child;
    },
    setAttribute(k: string, v: string) {
      node.attrs[k] = v;
    },
    addEventListener(ev: string, fn: () => void) {
      if (!node.listeners[ev]) node.listeners[ev] = [];
      node.listeners[ev].push(fn);
    },
  };
  return node;
}

function collectNodes(root: MockNode, out: MockNode[] = []): MockNode[] {
  out.push(root);
  for (const child of root.children) collectNodes(child, out);
  return out;
}

test("cockpit.js exports zero-fork DSH manifest and mounts all 5 projection slots", async () => {
  const mod = (await import(resolve(DIST_DIR, "views/cockpit.js"))) as {
    ANIMUS_COCKPIT_MANIFEST: {
      extensionId: string;
      schemaVersion: number;
      zeroFork: boolean;
      slots: readonly string[];
      endpoints: Record<string, string>;
    };
    mountAnimusCockpit: (
      container: MockNode,
      opts: { documentRef: { createElement: (t: string) => MockNode }; onSweep?: () => void },
    ) => {
      manifest: unknown;
      update: (proj: Record<string, unknown>) => void;
      destroy: () => void;
    };
  };

  assert.equal(Object.isFrozen(mod.ANIMUS_COCKPIT_MANIFEST), true);
  assert.equal(mod.ANIMUS_COCKPIT_MANIFEST.extensionId, "animus.cockpit.v1");
  assert.equal(mod.ANIMUS_COCKPIT_MANIFEST.zeroFork, true);
  assert.deepEqual(mod.ANIMUS_COCKPIT_MANIFEST.slots, [
    "flywheel",
    "write_domain_locks",
    "prefix_cache_gauge",
    "guardrail_receipts",
    "evolution_draft_queue",
  ]);

  let swept = false;
  const container = makeMockNode("div");
  const handle = mod.mountAnimusCockpit(container, {
    documentRef: { createElement: makeMockNode },
    onSweep: () => {
      swept = true;
    },
  });

  handle.update({
    flywheel: {
      health: "degraded",
      totalEvaluations: 12,
      allowedCount: 9,
      deniedCount: 3,
      frictionEvents: 2,
      autoPromotedDrafts: 1,
    },
    writeDomainLocks: {
      activeCount: 1,
      conflictCount: 2,
      activeLocks: [{ owner: "worker-a", paths: ["crates/animus-protocol/src"], fenceToken: 7 }],
    },
    prefixCacheGauge: {
      state: "breach",
      threshold: 0.95,
      aggregateRatio: 0.88,
      stableTurns: 22,
      totalTurns: 25,
      breachedSessions: 1,
    },
    guardrailReceipts: [
      { op: "evaluate", decision: "deny", code: "DENY_WRITE_DOMAIN_CONFLICT" },
    ],
    evolutionDraftQueue: {
      queuedCount: 1,
      promotedCount: 0,
      prunedCount: 0,
      drafts: [
        {
          draftId: "evo-draft-abc-1",
          occurrenceCount: 2,
          status: "queued",
          killDateMs: 1_800_000_000_000,
        },
      ],
    },
  });

  const all = collectNodes(container);
  const slots = all.map((n) => n.attrs["data-slot"]).filter(Boolean);
  assert.deepEqual(slots, [
    "flywheel",
    "prefix_cache_gauge",
    "write_domain_locks",
    "guardrail_receipts",
    "evolution_draft_queue",
  ]);
  const progress = all.find((n) => n.tag === "progress");
  assert.ok(progress);
  assert.equal(progress.attrs.value, "88");

  const sweepBtn = all.find((n) => n.tag === "button" && n.textContent === "Sweep Kill Dates");
  assert.ok(sweepBtn);
  sweepBtn.listeners.click?.[0]?.();
  assert.equal(swept, true);

  handle.destroy();
  assert.equal(container.children[0].textContent, "");
});

test("cockpit.js enforces strict CSP hygiene and api.js exposes cockpit endpoints", async () => {
  const src = readFileSync(resolve(WEB_APP_DIR, "public/views/cockpit.js"), "utf8");
  assert.equal(/\binnerHTML\b/.test(src), false);
  assert.equal(/\bstyle\s*=/.test(src), false);
  assert.equal(src.includes("allow-same-origin"), false);

  const apiMod = (await import(resolve(DIST_DIR, "api.js"))) as {
    fetchCockpitProjection: () => Promise<unknown>;
    postCockpitFriction: (p: Record<string, unknown>) => Promise<{ ok: boolean }>;
    postCockpitSweep: () => Promise<{ ok: boolean }>;
  };

  const calls: string[] = [];
  const origFetch = globalThis.fetch;
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    calls.push(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
    return new Response(JSON.stringify({ ok: true }), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  }) as typeof fetch;

  try {
    await apiMod.fetchCockpitProjection();
    await apiMod.postCockpitFriction({ kind: "gate_failure", summary: "test" });
    await apiMod.postCockpitSweep();
    assert.deepEqual(calls, ["/api/v1/cockpit", "/api/v1/cockpit/friction", "/api/v1/cockpit/sweep"]);
  } finally {
    globalThis.fetch = origFetch;
  }
});
