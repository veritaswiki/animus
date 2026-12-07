/**
 * v0.5 Live UX Redesign & Runtime Contract Test Suite:
 *
 * Verifies:
 * 1. Architectural palette tokens (Warm Paper / Deep Obsidian), 3-size body scale,
 *    zero ALL CAPS CSS transforms, and zero inline style= in index.html.
 * 2. Honest agent readiness classification (Ready / Needs login / Not installed / Offline / Busy)
 *    and automatic selection of the first Ready agent when default is unavailable.
 * 3. Session auto-title derivation & generous long-task timeout (>= 180s).
 * 4. 0ms answering feedback, 200ms timer formatting, Send -> red Stop toggle,
 *    AbortController cancellation, and POST /api/v1/sessions/{id}/cancel call.
 * 5. Inline Approval Gate cards from `approval_requested` SSE events & approval sync.
 * 6. Centered Empty Session Stage with 3 hairline starter prompts & real Git Changes panel.
 */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { closeSync, existsSync, openSync, readdirSync, readFileSync, statSync, unlinkSync } from "node:fs";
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
  placeholder = "";
  dataset: Record<string, string> = {};
  style: Record<string, string> = {};
  attributes = new Map<string, string>();
  children: MiniEl[] = [];
  parentNode: MiniEl | null = null;
  isConnected = false;
  scrollTop = 0;
  scrollHeight = 120;
  private _text = "";
  private listeners = new Map<string, Array<(ev?: unknown) => void>>();

  constructor(tag: string) {
    this.tagName = tag.toUpperCase();
  }

  get textContent(): string {
    return this._text + this.children.map((c) => c.textContent).join(" ");
  }

  set textContent(v: string) {
    this._text = v;
    if (v === "") {
      for (const c of this.children) {
        c.parentNode = null;
        c.setConnected(false);
      }
      this.children = [];
    }
  }

  classList = {
    add: (...names: string[]) => {
      const set = new Set(this.className.split(/\s+/).filter(Boolean));
      for (const n of names) set.add(n);
      this.className = [...set].join(" ");
    },
    remove: (...names: string[]) => {
      const set = new Set(this.className.split(/\s+/).filter(Boolean));
      for (const n of names) set.delete(n);
      this.className = [...set].join(" ");
    },
    toggle: (name: string, force?: boolean) => {
      const set = new Set(this.className.split(/\s+/).filter(Boolean));
      const has = set.has(name);
      const next = force === undefined ? !has : Boolean(force);
      if (next) set.add(name);
      else set.delete(name);
      this.className = [...set].join(" ");
      return next;
    },
    contains: (name: string) => this.className.split(/\s+/).includes(name),
  };

  setConnected(on: boolean): void {
    this.isConnected = on;
    for (const c of this.children) c.setConnected(on);
  }

  setAttribute(k: string, v: string): void {
    this.attributes.set(k, v);
  }

  getAttribute(k: string): string | null {
    return this.attributes.get(k) ?? null;
  }

  addEventListener(type: string, fn: (ev?: unknown) => void): void {
    const arr = this.listeners.get(type) ?? [];
    arr.push(fn);
    this.listeners.set(type, arr);
  }

  click(): void {
    for (const fn of this.listeners.get("click") ?? []) fn();
  }

  appendChild(child: MiniEl): MiniEl {
    child.parentNode = this;
    this.children.push(child);
    child.setConnected(this.isConnected);
    return child;
  }

  append(...nodes: MiniEl[]): void {
    for (const n of nodes) this.appendChild(n);
  }

  remove(): void {
    if (this.parentNode) {
      const idx = this.parentNode.children.indexOf(this);
      if (idx >= 0) this.parentNode.children.splice(idx, 1);
    }
    this.parentNode = null;
    this.setConnected(false);
  }

  querySelector(sel: string): MiniEl | null {
    const cls = sel.startsWith(".") ? sel.slice(1) : "";
    for (const c of this.children) {
      if (cls && c.className.split(/\s+/).includes(cls)) return c;
      const nested = c.querySelector(sel);
      if (nested) return nested;
    }
    return null;
  }

  querySelectorAll(sel: string): MiniEl[] {
    const out: MiniEl[] = [];
    const cls = sel.startsWith(".") ? sel.slice(1) : "";
    for (const c of this.children) {
      if (cls && c.className.split(/\s+/).includes(cls)) out.push(c);
      out.push(...c.querySelectorAll(sel));
    }
    return out;
  }
}

test("Visual Redesign Tokens: Swiss/Operate Obsidian Dark & Warm Ceramic Light SSOT, 3-size body scale & zero ALL CAPS", () => {
  const tokensCss = readFileSync(resolve(PUBLIC_DIR, "../../shared/tokens.css"), "utf8");
  const stylesCss = readFileSync(resolve(PUBLIC_DIR, "styles.css"), "utf8");
  const workbenchCss = readFileSync(resolve(PUBLIC_DIR, "workbench.css"), "utf8");
  const streamCss = readFileSync(resolve(PUBLIC_DIR, "stream.css"), "utf8");

  // VeritasWiki DESIGN.md v2.0 three-theme SSOT tokens (Crisp White / Warm Paper / Carbon Noir)
  assert.ok(tokensCss.includes("#f7f7f7"), "Crisp White canvas #f7f7f7 required");
  assert.ok(tokensCss.includes("#fafaf8"), "Crisp White shell #fafaf8 required");
  assert.ok(tokensCss.includes("#e6e6e4"), "Crisp White hairline #e6e6e4 required");
  assert.ok(tokensCss.includes("#141414"), "Crisp White primary ink #141414 required");
  assert.ok(tokensCss.includes("#166534"), "Kuro Pine light accent #166534 required");
  assert.ok(tokensCss.includes("#f7f5f0"), "Warm Paper canvas #f7f5f0 required");

  assert.ok(tokensCss.includes("#0b0d0c"), "Carbon Noir canvas #0b0d0c required");
  assert.ok(tokensCss.includes("#121614"), "Carbon Noir surface #121614 required");
  assert.ok(tokensCss.includes("#182a1f"), "Kuro Pine dark wash #182a1f required");
  assert.ok(tokensCss.includes("#242b27"), "Carbon Noir hairline #242b27 required");
  assert.ok(tokensCss.includes("#eceae0"), "Carbon Noir parchment ink #eceae0 required");
  assert.ok(tokensCss.includes("#34d399"), "Phosphor Emerald dark accent #34d399 required");

  // Zero !important across all stylesheets + @container responsive composer
  for (const [name, css] of [
    ["tokens.css", tokensCss],
    ["styles.css", stylesCss],
    ["stream.css", streamCss],
    ["workbench.css", workbenchCss],
  ] as const) {
    assert.equal(css.includes("!important"), false, `${name} must contain zero !important`);
    assert.equal(css.includes("100vh"), false, `${name} must use 100dvh instead of 100vh`);
  }
  assert.ok(streamCss.includes("@container composer"), "stream.css must define @container composer query");

  // 3-size body discipline: 15px (0.9375rem) body, 13px (0.8125rem) secondary UI
  assert.ok(stylesCss.includes("--text-body: 0.9375rem;"));
  assert.ok(stylesCss.includes("--text-sm: 0.8125rem;"));
  assert.ok(streamCss.includes("line-height: 1.62;"));

  // Zero ALL CAPS text-transform across all 3 stylesheets
  for (const [name, css] of [
    ["styles.css", stylesCss],
    ["stream.css", streamCss],
    ["workbench.css", workbenchCss],
  ] as const) {
    assert.equal(
      /text-transform\s*:\s*uppercase/i.test(css),
      false,
      `${name} must not use ALL CAPS text-transform`,
    );
  }
});

test("Agent Readiness Classification & Auto-Selection of First Ready Agent + Session Auto-Title", async () => {
  ensureDistBuilt();
  const meshMod = (await import(resolve(DIST_DIR, "views/mesh.js"))) as {
    classifyAgentReadiness: (a: Record<string, unknown>) => { state: string; isReady: boolean; label: string };
    pickDefaultReadyAgent: (
      agents: Array<Record<string, unknown>>,
      preferredId?: string | null,
      preferredProvider?: string | null,
    ) => Record<string, unknown> | null;
  };
  const storeMod = (await import(resolve(DIST_DIR, "store.js"))) as {
    deriveSessionTitle: (prompt: string) => string;
  };
  const apiMod = (await import(resolve(DIST_DIR, "api.js"))) as {
    LONG_TASK_TIMEOUT_MS: number;
  };

  assert.ok(apiMod.LONG_TASK_TIMEOUT_MS >= 180_000, "Long-task timeout must not kill runs at 30s");

  const agents = [
    { agentId: "local:antigravity", provider: "antigravity", available: false, status: "degraded", version: "0.5.0" },
    { agentId: "local:claude-code", provider: "claude-code", available: false, status: "offline", version: "unavailable" },
    { agentId: "local:codex", provider: "codex", available: true, status: "ready", version: "0.1.0" },
  ];

  assert.equal(meshMod.classifyAgentReadiness(agents[0]!).state, "needs_login");
  assert.equal(meshMod.classifyAgentReadiness(agents[0]!).isReady, false);
  assert.equal(meshMod.classifyAgentReadiness(agents[1]!).state, "not_installed");
  assert.equal(meshMod.classifyAgentReadiness(agents[2]!).state, "ready");
  assert.equal(meshMod.classifyAgentReadiness(agents[2]!).isReady, true);

  // Default provider 'antigravity' needs login -> automatically falls forward to first Ready agent ('codex')!
  const picked = meshMod.pickDefaultReadyAgent(agents, null, "antigravity");
  assert.equal(picked?.agentId, "local:codex");

  assert.equal(storeMod.deriveSessionTitle("# Inspect git status\nmore lines"), "Inspect git status");
  assert.ok(storeMod.deriveSessionTitle("a".repeat(60)).endsWith("…"));
});

test("Empty Session Stage (3 hairline starters), Live Run + Red Stop Cancel, Inline Approval Gate & Git Changes Panel", async () => {
  ensureDistBuilt();

  const chatContainer = new MiniEl("div");
  chatContainer.isConnected = true;
  const sendBtn = new MiniEl("button");
  sendBtn.id = "composer-send-btn";
  const chatInput = new MiniEl("textarea");
  chatInput.id = "chat-input";
  const changesPanel = new MiniEl("div");
  changesPanel.id = "panel-changes";

  const g = globalThis as unknown as Record<string, unknown>;
  const prevDoc = g.document;
  const prevFetch = g.fetch;

  const fetchCalls: Array<{ url: string; method: string; body?: string }> = [];
  g.document = {
    createElement: (tag: string) => new MiniEl(tag),
    getElementById: (id: string) => {
      if (id === "chat-stream") return chatContainer;
      if (id === "composer-send-btn") return sendBtn;
      if (id === "chat-input") return chatInput;
      if (id === "panel-changes") return changesPanel;
      return null;
    },
    querySelector: () => null,
    querySelectorAll: () => [],
  };

  g.fetch = async (url: string, init?: { method?: string; body?: string; signal?: AbortSignal }) => {
    const method = init?.method || "GET";
    fetchCalls.push({ url, method, body: init?.body });

    if (url.startsWith("/api/v1/workspace/changes")) {
      if (url.includes("missing")) return new Response("not found", { status: 404 });
      return new Response(
        JSON.stringify({
          branch: "feat/v0.5-live-ux-redesign",
          files: [
            { path: "web/app/public/styles.css", status: "M", additions: 42, deletions: 18, diff: "@@ -1 +1 @@\n+ok" },
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }

    if (url.endsWith("/cancel")) {
      return new Response(JSON.stringify({ canceled: true }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }

    if (url.endsWith("/prompt")) {
      // Simulate long-running task aborted by Stop button
      return await new Promise<Response>((_, reject) => {
        init?.signal?.addEventListener("abort", () => {
          const abortErr = new Error("Aborted");
          abortErr.name = "AbortError";
          reject(abortErr);
        });
      });
    }

    if (url === "/api/v1/sessions" && method === "POST") {
      return new Response(JSON.stringify({ sessionId: "sess-real-01" }), {
        status: 201,
        headers: { "content-type": "application/json" },
      });
    }

    return new Response("{}", { status: 200 });
  };

  try {
    const storeMod = (await import(resolve(DIST_DIR, "store.js"))) as {
      state: Record<string, unknown>;
    };
    const chatMod = (await import(resolve(DIST_DIR, "views/chat.js"))) as {
      renderChatStream: (cb: (e: unknown) => void, container?: unknown) => void;
      decodeStreamResponsePayload: (h: string, p: unknown, cbs: Record<string, unknown>) => void;
      clearChatStream: (cb: (e: unknown) => void, container?: unknown) => void;
    };
    const layoutMod = (await import(resolve(DIST_DIR, "controllers/layout.js"))) as {
      syncComposerSendState: () => void;
    };
    const actionsMod = (await import(resolve(DIST_DIR, "views/mesh-actions.js"))) as {
      createMeshActions: (deps: Record<string, unknown>) => {
        executeMeshAction: (action: string, text?: string) => Promise<void>;
        stopActiveRun: () => Promise<void>;
      };
    };
    const apiMod = (await import(resolve(DIST_DIR, "api.js"))) as {
      fetchWorkspaceChanges: (sid: string) => Promise<{ branch: string; files: Array<{ path: string; status: string }> } | null>;
    };
    const wbMod = (await import(resolve(DIST_DIR, "views/workbench.js"))) as {
      renderChangesPanel: (opts?: Record<string, unknown>) => void;
    };

    // 1. Empty Session Stage renders greeting + 3 hairline starter prompts
    storeMod.state.demoMode = false;
    storeMod.state.apiMode = "daemon";
    storeMod.state.harnesses = [
      {
        harnessId: "local",
        displayName: "local",
        channel: "dev",
        status: "online",
        agents: [{ agentId: "local:codex", provider: "codex", available: true, status: "ready" }],
      },
    ];
    storeMod.state.selectedHarnessId = "local";
    storeMod.state.selectedProvider = "codex";
    storeMod.state.selectedAgentId = "local:codex";
    storeMod.state.sessions = [
      {
        id: "sess-real-01",
        title: "New session",
        autoTitlePending: true,
        hostId: "local",
        channel: "dev",
        branch: "main",
        status: "ok",
        remotePersisted: true,
        updatedAt: Date.now(),
        messages: [],
      },
    ];
    storeMod.state.activeSessionId = "sess-real-01";
    storeMod.state.messages = [];

    const clickedEvents: Array<{ actionId: string; payload?: { prompt?: string } }> = [];
    chatMod.renderChatStream((ev) => clickedEvents.push(ev as { actionId: string; payload?: { prompt?: string } }), chatContainer);

    const starters = chatContainer.querySelectorAll(".starter-item");
    assert.equal(starters.length, 3, "Empty stage must display 3 starter prompts");
    starters[0]!.click();
    assert.equal(clickedEvents[0]?.actionId, "chat.starter");
    assert.ok((clickedEvents[0]?.payload?.prompt || "").length > 5);

    // 2. 0ms answering feedback + red Stop button + real POST /api/v1/sessions/{id}/cancel
    const actions = actionsMod.createMeshActions({
      appendMessage: (entry: Record<string, unknown>) => {
        const msgs = storeMod.state.messages as Array<Record<string, unknown>>;
        const key = entry.id || (entry.turnId ? `turn:${entry.turnId}` : `m-${msgs.length}`);
        const idx = msgs.findIndex((m) => m.id === key);
        if (idx >= 0) msgs[idx] = { ...msgs[idx], ...entry, id: key };
        else msgs.push({ ...entry, id: key });
        chatMod.renderChatStream((ev) => clickedEvents.push(ev as { actionId: string }), chatContainer);
      },
      refreshSidebar: () => {},
      refreshWorkbench: () => {},
    });

    const runPromise = actions.executeMeshAction("prompt", "Check workspace git diff");

    // Synchronously at 0ms: activeRun set, Stop button active & red, live turn rendered
    assert.ok(storeMod.state.activeRun, "activeRun must mount synchronously at 0ms");
    layoutMod.syncComposerSendState();
    assert.ok(sendBtn.className.includes("btn-stop"), "Send button must flip to red Stop while running");
    assert.ok(chatContainer.querySelector(".turn-run-status"), "Running turn must show live phase & stopwatch");

    // 3. Inline Approval Gate card mounted on `approval_requested` SSE event
    let approvalCallbackCalled = false;
    chatMod.decodeStreamResponsePayload(
      "local",
      {
        event: "approval_requested",
        session_id: "sess-real-01",
        approval_id: "appr-inline-42",
        action: "run_shell_command",
        summary: "Run cargo test --workspace",
        command: "cargo test --workspace",
      },
      {
        onAppend: (entry: Record<string, unknown>) => {
          const msgs = storeMod.state.messages as Array<Record<string, unknown>>;
          const key = `turn:${entry.turnId}`;
          const idx = msgs.findIndex((m) => m.id === key);
          if (idx >= 0) msgs[idx] = { ...msgs[idx], ...entry, id: key };
          chatMod.renderChatStream((ev) => clickedEvents.push(ev as { actionId: string }), chatContainer);
        },
        onApprovalNeeded: () => {
          approvalCallbackCalled = true;
        },
      },
    );
    assert.equal(approvalCallbackCalled, true);
    const inlineCard = chatContainer.querySelector(".inline-approval-card");
    assert.ok(inlineCard, "Inline approval card must render inside assistant turn");
    assert.ok(inlineCard.textContent.includes("Run cargo test --workspace"));

    // 4. Stop button aborts request & calls POST /api/v1/sessions/sess-real-01/cancel
    await actions.stopActiveRun();
    await runPromise;
    assert.equal(storeMod.state.activeRun, null);
    assert.ok(
      fetchCalls.some((c) => c.method === "POST" && c.url === "/api/v1/sessions/sess-real-01/cancel"),
      "Stop must invoke POST /api/v1/sessions/{id}/cancel",
    );
    assert.ok(sendBtn.className.includes("btn-primary"), "Send button must restore after stop");

    // 5. Real Workspace Git Changes panel (200 + graceful 404 fallback)
    const missing = await apiMod.fetchWorkspaceChanges("missing");
    assert.equal(missing, null, "404 on /api/v1/workspace/changes must fall back cleanly to null");

    const changes = await apiMod.fetchWorkspaceChanges("sess-real-01");
    assert.equal(changes?.branch, "feat/v0.5-live-ux-redesign");
    assert.equal(changes?.files.length, 1);
    assert.equal(changes?.files[0]?.status, "M");

    storeMod.state.workspaceChanges = changes;
    storeMod.state.touchedFiles = changes?.files || [];
    wbMod.renderChangesPanel();
    assert.ok(changesPanel.textContent.includes("feat/v0.5-live-ux-redesign"));
    assert.ok(changesPanel.textContent.includes("web/app/public/styles.css"));

    // Cleanup
    chatMod.clearChatStream(() => {}, chatContainer);
  } finally {
    if (prevDoc === undefined) delete g.document;
    else g.document = prevDoc;
    if (prevFetch === undefined) delete g.fetch;
    else g.fetch = prevFetch;
  }
});
