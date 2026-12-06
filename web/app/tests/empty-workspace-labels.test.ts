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
import { existsSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");
const DIST_DIR = resolve(REPO_ROOT, "web/app/dist");

function ensureDistBuilt(): void {
  if (!existsSync(resolve(DIST_DIR, "controllers/fleet-runtime.js"))) {
    execFileSync(process.execPath, [resolve(REPO_ROOT, "web/app/scripts/build.mjs")], {
      cwd: resolve(REPO_ROOT, "web/app"),
      stdio: "pipe",
    });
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
