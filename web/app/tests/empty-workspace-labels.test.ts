/**
 * Empty Workspace & Missing-Field Label Guard Regression Suite:
 *
 * Ensures that empty workspaces (`harnesses: []`), partial/malformed harness
 * payloads (`{ channel: "stable" }`), and daemon-shaped host records
 * (`{ hostId, hostname, online, agents }`) NEVER render literal `undefined`,
 * `null`, `sess-undefined`, `stable · undefined`, or leading `· ` separators.
 */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { closeSync, existsSync, openSync, readdirSync, statSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import test from "node:test";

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

class MiniEl {
  tagName: string;
  id = "";
  className = "";
  type = "";
  value = "";
  title = "";
  disabled = false;
  tabIndex = 0;
  dataset: Record<string, string> = {};
  style: Record<string, string> = {};
  attributes = new Map<string, string>();
  children: MiniEl[] = [];
  selectedIndex = 0;
  onchange: (() => void) | null = null;
  private _text = "";

  constructor(tag: string) {
    this.tagName = tag.toUpperCase();
  }

  get options(): MiniEl[] {
    return this.children;
  }

  get textContent(): string {
    return this._text + this.children.map((c) => c.textContent).join(" ");
  }

  set textContent(v: string) {
    this._text = v;
    if (v === "") this.children = [];
  }

  setAttribute(k: string, v: string): void {
    this.attributes.set(k, v);
  }

  addEventListener(): void {}

  appendChild(child: MiniEl): MiniEl {
    this.children.push(child);
    return child;
  }

  append(...nodes: Array<MiniEl | string>): void {
    for (const n of nodes) {
      if (typeof n === "string") this._text += n;
      else this.appendChild(n);
    }
  }
}

function installMiniDom(): Map<string, MiniEl> {
  const byId = new Map<string, MiniEl>();
  const register = (id: string, tag: string) => {
    const el = new MiniEl(tag);
    el.id = id;
    byId.set(id, el);
    return el;
  };
  register("mesh-host-select", "select");
  register("mesh-agent-select", "select");
  register("mesh-action-steer", "button");
  register("composer-thinking-btn", "button");
  register("session-list", "div");
  register("active-session-title", "span");
  register("active-session-meta", "span");
  register("chat-stream", "div");
  register("conn-status-label", "span");
  register("conn-status-dot", "span");

  (globalThis as Record<string, unknown>).document = {
    getElementById: (id: string) => byId.get(id) ?? null,
    createElement: (tag: string) => new MiniEl(tag),
    createElementNS: (_ns: string, tag: string) => new MiniEl(tag),
    querySelectorAll: () => [],
  };
  return byId;
}

const BAD_LABEL_RE = /\bundefined\b|\bnull\b|sess-undefined|^\s*·/i;

test("normalizeHarnessRecord & buildHubSessionForHarness handle daemon, partial, and empty records safely", async () => {
  ensureDistBuilt();
  installMiniDom();
  const { normalizeHarnessRecord, buildHubSessionForHarness } = await import(
    resolve(DIST_DIR, "controllers/fleet-runtime.js")
  );

  // Daemon-shaped record (hostId / hostname / online / agents with id) normalizes cleanly.
  const daemonNorm = normalizeHarnessRecord({
    hostId: "animus-journey-host",
    hostname: "animus-journey-host",
    channel: "stable",
    online: true,
    agents: [{ id: "antigravity", name: "Antigravity", available: true, status: "ready" }],
  });
  assert.ok(daemonNorm);
  assert.equal(daemonNorm.harnessId, "animus-journey-host");
  assert.equal(daemonNorm.displayName, "animus-journey-host");
  assert.equal(daemonNorm.channel, "stable");
  assert.equal(daemonNorm.status, "online");
  assert.equal(daemonNorm.agents.length, 1);
  assert.equal(daemonNorm.agents[0].agentId, "antigravity");
  assert.equal(daemonNorm.agents[0].provider, "antigravity");

  const sess = buildHubSessionForHarness(daemonNorm);
  assert.equal(sess.id, "sess-animus-journey-host");
  assert.equal(sess.title, "animus-journey-host");
  assert.equal(sess.hostId, "animus-journey-host");
  assert.doesNotMatch(sess.id, BAD_LABEL_RE);
  assert.doesNotMatch(sess.title, BAD_LABEL_RE);

  // Partial/malformed record without any identifier is dropped instead of producing `sess-undefined`.
  assert.equal(normalizeHarnessRecord({ channel: "stable", status: "offline" }), null);
  assert.equal(normalizeHarnessRecord({ harnessId: "undefined", displayName: "null", channel: "stable" }), null);
  assert.equal(normalizeHarnessRecord(null), null);

  // Direct call to buildHubSessionForHarness with missing fields still never yields `sess-undefined`.
  const fallbackSess = buildHubSessionForHarness({ channel: "stable" });
  assert.equal(fallbackSess.id, "sess-local");
  assert.equal(fallbackSess.hostId, "local");
  assert.doesNotMatch(fallbackSess.id, BAD_LABEL_RE);
  assert.doesNotMatch(fallbackSess.title, BAD_LABEL_RE);
});

test("formatHostOptionLabel, renderComposerDock, renderEmptyStage & renderSessionsSidebar never emit undefined labels", async () => {
  ensureDistBuilt();
  const dom = installMiniDom();
  const { state } = await import(resolve(DIST_DIR, "store.js"));
  const { formatHostOptionLabel, renderComposerDock } = await import(
    resolve(DIST_DIR, "views/mesh.js")
  );
  const { renderEmptyStage } = await import(resolve(DIST_DIR, "views/chat-stage.js"));
  const { renderSessionsSidebar } = await import(resolve(DIST_DIR, "views/sidebar.js"));

  assert.equal(formatHostOptionLabel({ channel: "stable" }), "No host connected");
  assert.equal(
    formatHostOptionLabel({ channel: "stable", harnessId: "undefined", displayName: undefined }),
    "No host connected",
  );
  assert.equal(
    formatHostOptionLabel({ channel: "stable", harnessId: "studio-mac", displayName: "Studio Mac" }),
    "stable · Studio Mac",
  );

  // Case 1: Truly empty workspace (`harnesses: []`, `sessions: []`)
  state.demoMode = false;
  state.harnesses = [];
  state.hostAgents = {};
  state.sessions = [];
  state.selectedHarnessId = null;
  state.activeSessionId = null;
  state.channelFilter = "all";

  renderComposerDock({});
  renderSessionsSidebar({});
  const stageEmpty = new MiniEl("div");
  renderEmptyStage(stageEmpty);

  const hostSelect = dom.get("mesh-host-select")!;
  const sessionList = dom.get("session-list")!;
  assert.equal(hostSelect.disabled, true);
  assert.equal(hostSelect.children[0]?.textContent, "No host connected");
  assert.doesNotMatch(hostSelect.textContent, BAD_LABEL_RE);
  assert.doesNotMatch(sessionList.textContent, BAD_LABEL_RE);
  assert.doesNotMatch(stageEmpty.textContent, BAD_LABEL_RE);
  assert.match(stageEmpty.textContent, /No local workspace connected yet/);

  // Case 2: Defensive render guard even if corrupted harness/session objects are injected into state
  state.harnesses = [{ channel: "stable", status: "offline" }];
  state.sessions = [{ id: "sess-undefined", title: undefined, hostId: undefined, channel: "stable", status: "ok" }];
  state.selectedHarnessId = undefined;
  state.activeSessionId = "sess-undefined";

  renderComposerDock({});
  renderSessionsSidebar({});
  const stageCorrupt = new MiniEl("div");
  renderEmptyStage(stageCorrupt);

  assert.doesNotMatch(hostSelect.textContent, BAD_LABEL_RE);
  assert.doesNotMatch(sessionList.textContent, BAD_LABEL_RE);
  assert.doesNotMatch(stageCorrupt.textContent, BAD_LABEL_RE);
  assert.match(sessionList.textContent, /New session/);
  assert.match(stageCorrupt.textContent, /No local workspace connected yet/);
});

test("handleContextRollover calls real daemon endpoint, activates returned session, and surfaces honest errors", async () => {
  ensureDistBuilt();
  installMiniDom();
  const { state, createEmptyContextMeter } = await import(resolve(DIST_DIR, "store.js"));
  const { createFleetRuntime } = await import(resolve(DIST_DIR, "controllers/fleet-runtime.js"));

  const g = globalThis as unknown as Record<string, unknown>;
  const prevFetch = g.fetch;
  const fetchCalls: Array<{ url: string; method: string }> = [];
  let mode: "ok" | "fail500" = "ok";

  g.fetch = async (url: string, init?: { method?: string }) => {
    fetchCalls.push({ url, method: init?.method || "GET" });
    if (url === "/api/v1/sessions/sess-old-01/rollover" && init?.method === "POST") {
      if (mode === "fail500") {
        return new Response(JSON.stringify({ detail: "rollover journal write failed" }), {
          status: 500,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(
        JSON.stringify({
          oldSessionId: "sess-old-01",
          newSessionId: "sess-new-99",
          session: {
            sessionId: "sess-new-99",
            title: "Rolled over session",
            channel: "dev",
            branch: "main",
            messages: [],
            meter: {
              inputTokens: 1200,
              outputTokens: 80,
              cacheReadTokens: 900,
              contextWindowTokens: 200000,
              rolloverRecommended: false,
              turn: 1,
            },
          },
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    return new Response("{}", { status: 200, headers: { "content-type": "application/json" } });
  };

  try {
    const appended: Array<Record<string, unknown>> = [];
    let sidebarRefreshes = 0;
    let workbenchRefreshes = 0;
    const runtime = createFleetRuntime({
      appendMessage: (msg: Record<string, unknown>) => appended.push(msg),
      handleGenUiAction: () => {},
      pacedStreamFlush: { schedule: () => {}, flushNow: () => {} },
      getStickyScroll: () => null,
      refreshSidebar: () => { sidebarRefreshes += 1; },
      refreshComposer: () => {},
      refreshWorkbench: () => { workbenchRefreshes += 1; },
      getNoemaActions: () => null,
    });

    state.demoMode = false;
    state.apiMode = "daemon";
    state.harnesses = [{ harnessId: "local-dev", channel: "dev", status: "online" }];
    state.selectedHarnessId = "local-dev";
    state.sessions = [
      {
        id: "sess-old-01",
        title: "Old session",
        hostId: "local-dev",
        channel: "dev",
        branch: "main",
        status: "ok",
        messages: [],
        touchedFiles: [],
        memoryItems: [],
        contextMeter: { ...createEmptyContextMeter(), inputTokens: 170_000, rolloverRecommended: true, turn: 12 },
      },
    ];
    state.activeSessionId = "sess-old-01";
    state.contextMeter = { ...state.sessions[0].contextMeter };

    await runtime.handleContextRollover();

    assert.ok(
      fetchCalls.some((c) => c.method === "POST" && c.url === "/api/v1/sessions/sess-old-01/rollover"),
      "must call POST /api/v1/sessions/{id}/rollover",
    );
    assert.equal(state.activeSessionId, "sess-new-99");
    assert.equal(state.contextMeter.inputTokens, 1200);
    assert.equal(state.contextMeter.outputTokens, 80);
    assert.equal(state.contextMeter.rolloverRecommended, false);
    assert.ok(sidebarRefreshes >= 1);
    assert.ok(workbenchRefreshes >= 1);
    assert.equal(appended.at(-1)?.state, "TASK_STATE_COMPLETED");
    assert.match(String(appended.at(-1)?.text || ""), /sess-new-99/);

    mode = "fail500";
    state.activeSessionId = "sess-old-01";
    state.contextMeter = { ...createEmptyContextMeter(), inputTokens: 175_000, rolloverRecommended: true, turn: 14 };
    await runtime.handleContextRollover();

    assert.equal(state.activeSessionId, "sess-old-01");
    assert.equal(state.contextMeter.inputTokens, 175_000);
    assert.notEqual(state.contextMeter.inputTokens, 12_400);
    assert.equal(appended.at(-1)?.state, "TASK_STATE_FAILED");
    assert.match(String(appended.at(-1)?.errorDetail || ""), /rollover journal write failed/);

    state.apiMode = "hub";
    await runtime.handleContextRollover();
    assert.equal(state.contextMeter.inputTokens, 175_000);
    assert.equal(appended.at(-1)?.state, "TASK_STATE_FAILED");
  } finally {
    if (prevFetch === undefined) delete g.fetch;
    else g.fetch = prevFetch;
  }
});

test("openDaemonEventsSse dispatches resync_required and error callbacks cleanly", async () => {
  ensureDistBuilt();
  const { openDaemonEventsSse } = await import(resolve(DIST_DIR, "api.js"));

  const g = globalThis as unknown as Record<string, unknown>;
  const prevEventSource = g.EventSource;

  class FakeEventSource {
    static lastInstance: FakeEventSource | null = null;
    url: string;
    closed = false;
    listeners = new Map<string, Array<(ev: unknown) => void>>();
    constructor(url: string) {
      this.url = url;
      FakeEventSource.lastInstance = this;
    }
    addEventListener(type: string, fn: (ev: unknown) => void) {
      const list = this.listeners.get(type) ?? [];
      list.push(fn);
      this.listeners.set(type, list);
    }
    emit(type: string, ev: unknown = {}) {
      for (const fn of this.listeners.get(type) ?? []) fn(ev);
    }
    close() {
      this.closed = true;
    }
  }

  g.EventSource = FakeEventSource;
  try {
    const resyncPayloads: unknown[] = [];
    let errorCount = 0;
    let openCount = 0;

    const handle = openDaemonEventsSse({
      onOpen: () => { openCount += 1; },
      onResync: (payload: unknown) => { resyncPayloads.push(payload); },
      onError: () => { errorCount += 1; },
    });

    assert.ok(handle);
    const es = FakeEventSource.lastInstance!;
    assert.equal(es.url, "/api/v1/events");

    es.emit("open");
    es.emit("resync_required", { data: JSON.stringify({ skipped: 7 }) });
    es.emit("error");

    assert.equal(openCount, 1);
    assert.equal(errorCount, 1);
    assert.deepEqual(resyncPayloads, [{ skipped: 7 }]);

    handle.close();
    assert.equal(es.closed, true);

    es.emit("resync_required", { data: JSON.stringify({ skipped: 99 }) });
    es.emit("error");
    assert.equal(resyncPayloads.length, 1);
    assert.equal(errorCount, 1);
  } finally {
    if (prevEventSource === undefined) delete g.EventSource;
    else g.EventSource = prevEventSource;
  }
});

test("openHarnessWebSocket handles fetch errors safely and connectHarnessWebSocket cancels reconnect on resetLiveState", async () => {
  ensureDistBuilt();
  installMiniDom();
  const { openHarnessWebSocket } = await import(resolve(DIST_DIR, "api.js"));
  const { state } = await import(resolve(DIST_DIR, "store.js"));
  const { createFleetRuntime } = await import(resolve(DIST_DIR, "controllers/fleet-runtime.js"));

  const g = globalThis as unknown as Record<string, unknown>;
  const prevFetch = g.fetch;
  const prevWebSocket = g.WebSocket;
  const prevSetTimeout = g.setTimeout;
  const prevClearTimeout = g.clearTimeout;

  g.fetch = async () => {
    throw new Error("ECONNREFUSED");
  };
  let capturedErr: unknown = null;
  const failedHandle = await openHarnessWebSocket("hub-host-1", {
    onError: (err: unknown) => { capturedErr = err; },
  });
  assert.equal(failedHandle, null);
  assert.ok(capturedErr instanceof Error);
  assert.match(capturedErr.message, /ECONNREFUSED/);

  class FakeWebSocket {
    static OPEN = 1;
    static CONNECTING = 0;
    static lastInstance: FakeWebSocket | null = null;
    readyState = 1;
    listeners = new Map<string, Array<(ev?: unknown) => void>>();
    constructor(_url: string, _protocols?: string[]) {
      FakeWebSocket.lastInstance = this;
    }
    addEventListener(type: string, fn: (ev?: unknown) => void) {
      const arr = this.listeners.get(type) ?? [];
      arr.push(fn);
      this.listeners.set(type, arr);
    }
    emit(type: string, ev?: unknown) {
      for (const fn of this.listeners.get(type) ?? []) fn(ev);
    }
    send() {}
    close() {
      this.readyState = 3;
    }
  }

  const scheduledTimers = new Map<number, { delay: number; fn: () => void }>();
  const clearedTimers: number[] = [];
  let nextTimerId = 100;

  g.WebSocket = FakeWebSocket;
  g.fetch = async () =>
    new Response(JSON.stringify({ ticket: "tk-test-01" }), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  g.setTimeout = ((fn: () => void, delay?: number) => {
    const id = ++nextTimerId;
    scheduledTimers.set(id, { delay: Number(delay || 0), fn });
    return id;
  }) as unknown as typeof setTimeout;
  g.clearTimeout = ((id: number) => {
    clearedTimers.push(id);
    scheduledTimers.delete(id);
  }) as unknown as typeof clearTimeout;

  try {
    const runtime = createFleetRuntime({
      appendMessage: () => {},
      handleGenUiAction: () => {},
      pacedStreamFlush: { schedule: () => {}, flushNow: () => {} },
      getStickyScroll: () => null,
      refreshSidebar: () => {},
      refreshComposer: () => {},
      refreshWorkbench: () => {},
      getNoemaActions: () => null,
    });

    state.demoMode = false;
    state.apiMode = "hub";
    state.selectedHarnessId = "hub-host-1";
    state.harnesses = [{ harnessId: "hub-host-1", channel: "dev", status: "online" }];

    await runtime.connectHarnessWebSocket();
    assert.ok(FakeWebSocket.lastInstance);

    FakeWebSocket.lastInstance!.emit("open");
    FakeWebSocket.lastInstance!.emit("close");

    assert.equal(scheduledTimers.size, 1, "unexpected close must schedule reconnect timer");
    const [[timerId, timerEntry]] = [...scheduledTimers.entries()];
    assert.equal(timerEntry.delay, 1000, "first backoff delay must be 1000ms");

    runtime.resetLiveState();
    assert.ok(clearedTimers.includes(timerId), "resetLiveState must cancel pending WS reconnect timer");
    assert.equal(scheduledTimers.size, 0);
  } finally {
    if (prevFetch === undefined) delete g.fetch;
    else g.fetch = prevFetch;
    if (prevWebSocket === undefined) delete g.WebSocket;
    else g.WebSocket = prevWebSocket;
    g.setTimeout = prevSetTimeout;
    g.clearTimeout = prevClearTimeout;
  }
});

test("loadLiveFleet keeps demoMode false and harnesses empty when local daemon is unreachable", async () => {
  ensureDistBuilt();
  installMiniDom();
  const { state } = await import(resolve(DIST_DIR, "store.js"));
  const { createFleetRuntime } = await import(resolve(DIST_DIR, "controllers/fleet-runtime.js"));

  const g = globalThis as unknown as Record<string, unknown>;
  const prevFetch = g.fetch;
  let mode: "http503" | "network" = "http503";

  g.fetch = async () => {
    if (mode === "network") throw new Error("ECONNREFUSED");
    return new Response(JSON.stringify({ detail: "daemon unavailable" }), {
      status: 503,
      headers: { "content-type": "application/json" },
    });
  };

  try {
    const runtime = createFleetRuntime({
      appendMessage: () => {},
      handleGenUiAction: () => {},
      pacedStreamFlush: { schedule: () => {}, flushNow: () => {} },
      getStickyScroll: () => null,
      refreshSidebar: () => {},
      refreshComposer: () => {},
      refreshWorkbench: () => {},
      getNoemaActions: () => null,
    });

    state.demoMode = false;
    state.harnesses = [];
    state.sessions = [];
    await runtime.loadLiveFleet();
    assert.equal(state.demoMode, false, "HTTP 503 must not silently enable demoMode");
    assert.equal(state.harnesses.length, 0, "HTTP 503 must not inject synthetic harnesses");

    mode = "network";
    state.demoMode = false;
    state.harnesses = [];
    state.sessions = [];
    await runtime.loadLiveFleet();
    assert.equal(state.demoMode, false, "Network error must not silently enable demoMode");
    assert.equal(state.harnesses.length, 0, "Network error must not inject synthetic harnesses");
  } finally {
    if (prevFetch === undefined) delete g.fetch;
    else g.fetch = prevFetch;
  }
});
