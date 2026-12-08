import type { RelayCaller, RelayEnvelope } from "../../../../../web/app/src/shared/a2a.ts";
import { getRegistry, jsonResponse, safeJsonParse } from "../lib/http.ts";
import { randomBase64Url } from "../security/crypto.ts";
import type {
  ConsoleWsAttachment,
  Env,
  HarnessPendingWsAttachment,
  HarnessWsAttachment,
  SessionWsAttachment,
} from "../types.ts";
import {
  MAX_WS_FRAME_BYTES,
  createWebSocketPair,
  createWebSocketUpgradeResponse,
  enablePingPongAutoResponse,
  serializeSmallAttachment,
} from "../ws-compat.ts";
import { decideGuardedApproval } from "./session/approval.ts";
import {
  handleHarnessAuthVerify,
  handleHarnessCardUpdate,
  handleHarnessNoemaUpdate,
  handleHarnessPresenceUpdate,
} from "./session/handshake.ts";
import {
  executeMeshDispatch,
  executeMeshHotReload,
  type InternalHotReloadInput,
  type InternalMeshDispatchInput,
} from "./session/mesh-dispatch.ts";
import {
  executeNoemaControl,
  executeNoemaEnvelopeRelay,
  type InternalNoemaControlInput,
  type InternalNoemaEnvelopeInput,
} from "./session/noema-relay.ts";
import { RelayBridge, type ForwardedA2aRequest } from "./session/relay-bridge.ts";
import { SessionStore } from "./session/store.ts";

const AUTH_CHALLENGE_TIMEOUT_MS = 10_000;
const GC_ALARM_INTERVAL_MS = 5 * 60 * 1000;

const encoder = new TextEncoder();

function getWsAttachment(ws: WebSocket): SessionWsAttachment | null {
  try {
    return (ws.deserializeAttachment() as SessionWsAttachment | null) ?? null;
  } catch {
    return null;
  }
}

function safeDecodeUriComponent(raw: string): string | null {
  try {
    return decodeURIComponent(raw);
  } catch {
    return null;
  }
}

export class HarnessSessionDO {
  private readonly ctx: DurableObjectState;
  private readonly env: Env;
  private readonly store: SessionStore;
  private readonly bridge: RelayBridge;
  private scheduledAlarmAt: number | null = null;

  constructor(ctx: DurableObjectState, env: Env) {
    this.ctx = ctx;
    this.env = env;
    this.store = new SessionStore(ctx.storage.sql);
    this.bridge = new RelayBridge({
      env,
      store: this.store,
      sendFrameToHarness: (ws, envelope) => this.sendFrameToHarness(ws, envelope),
      broadcastToConsoles: (event) => this.broadcastToConsoles(event),
      scheduleGc: (now) => this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS),
    });
    enablePingPongAutoResponse(this.ctx);
  }

  private getActiveHarnessSocket(): { ws: WebSocket; meta: HarnessWsAttachment } | null {
    let best: { ws: WebSocket; meta: HarnessWsAttachment } | null = null;
    for (const ws of this.ctx.getWebSockets("role:harness")) {
      const att = getWsAttachment(ws);
      if (att && att.role === "harness") {
        if (!best || att.epoch > best.meta.epoch) {
          best = { ws, meta: att };
        }
      }
    }
    return best;
  }

  private broadcastToConsoles(event: Record<string, unknown>): void {
    const payload = JSON.stringify(event);
    const now = Date.now();
    for (const ws of this.ctx.getWebSockets("role:console")) {
      const att = getWsAttachment(ws);
      if (att && att.role === "console" && (!Number.isFinite(att.exp) || now >= att.exp)) {
        try {
          ws.close(4401, "session_expired");
        } catch {
        }
        continue;
      }
      try {
        ws.send(payload);
      } catch {
      }
    }
  }

  private sendFrameToHarness(ws: WebSocket, envelope: RelayEnvelope): void {
    const serialized = JSON.stringify(envelope);
    if (encoder.encode(serialized).byteLength > MAX_WS_FRAME_BYTES) {
      throw new Error("Outbound RelayEnvelope exceeds 256 KiB frame cap");
    }
    ws.send(serialized);
  }

  private async scheduleAlarm(targetMs: number): Promise<void> {
    if (typeof this.ctx.storage.setAlarm !== "function") return;
    let currentAlarm: number | null = this.scheduledAlarmAt;
    if (typeof this.ctx.storage.getAlarm === "function") {
      try {
        currentAlarm = await this.ctx.storage.getAlarm();
      } catch {
        currentAlarm = this.scheduledAlarmAt;
      }
    }
    const now = Date.now();
    if (currentAlarm !== null && currentAlarm > now && currentAlarm <= targetMs) {
      return;
    }
    await this.ctx.storage.setAlarm(targetMs);
    this.scheduledAlarmAt = targetMs;
  }

  async alarm(): Promise<void> {
    this.store.ensureSchema();
    this.scheduledAlarmAt = null;
    const now = Date.now();
    let earliestPendingDeadline: number | null = null;
    let earliestConsoleExpiry: number | null = null;
    let hasActiveHarness = false;

    for (const ws of this.ctx.getWebSockets("role:harness")) {
      const att = getWsAttachment(ws);
      if (att && att.role === "harness-pending") {
        const deadline = att.challengeTs + AUTH_CHALLENGE_TIMEOUT_MS;
        if (now >= deadline) {
          try {
            ws.close(4401, "auth_timeout");
          } catch {
          }
        } else if (earliestPendingDeadline === null || deadline < earliestPendingDeadline) {
          earliestPendingDeadline = deadline;
        }
      } else if (att && att.role === "harness") {
        hasActiveHarness = true;
      }
    }

    for (const ws of this.ctx.getWebSockets("role:console")) {
      const att = getWsAttachment(ws);
      if (att && att.role === "console") {
        if (!Number.isFinite(att.exp) || now >= att.exp) {
          try {
            ws.close(4401, "session_expired");
          } catch {
          }
        } else if (earliestConsoleExpiry === null || att.exp < earliestConsoleExpiry) {
          earliestConsoleExpiry = att.exp;
        }
      }
    }

    this.store.sweepExpired(now);

    let nextAlarmAt: number | null = null;
    const consider = (ts: number | null): void => {
      if (ts !== null && (nextAlarmAt === null || ts < nextAlarmAt)) {
        nextAlarmAt = ts;
      }
    };
    consider(earliestPendingDeadline);
    consider(earliestConsoleExpiry);
    if (hasActiveHarness || this.store.hasPendingGcRows()) {
      consider(now + GC_ALARM_INTERVAL_MS);
    }
    if (nextAlarmAt !== null) {
      await this.scheduleAlarm(nextAlarmAt);
    }
  }

  async fetch(request: Request): Promise<Response> {
    this.store.ensureSchema();
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    if (method === "GET" && path === "/relay/v1/connect") {
      const harnessId =
        request.headers.get("x-animus-harness-id")?.trim() ||
        url.searchParams.get("harnessId")?.trim();
      const channelHeader =
        request.headers.get("x-animus-channel")?.trim() || url.searchParams.get("channel")?.trim();
      if (!harnessId) {
        return jsonResponse({ error: "Missing X-Animus-Harness-Id header" }, 400);
      }
      if (channelHeader !== "dev" && channelHeader !== "stable") {
        return jsonResponse({ error: "X-Animus-Channel must be 'dev' or 'stable'" }, 400);
      }

      const hubOrigin = request.headers.get("x-animus-hub-origin")?.trim() || url.origin;
      const nonce = randomBase64Url(32);
      const ts = Date.now();

      const { client, server } = createWebSocketPair();
      this.ctx.acceptWebSocket(server, ["role:harness"]);
      const pendingAttachment: HarnessPendingWsAttachment = {
        role: "harness-pending",
        harnessId,
        channel: channelHeader,
        nonce,
        challengeTs: ts,
        hubOrigin,
      };
      serializeSmallAttachment(server, pendingAttachment);

      const challenge: RelayEnvelope = {
        v: 1,
        type: "auth.challenge",
        nonce,
        ts,
        hubOrigin,
      };
      server.send(JSON.stringify(challenge));
      await this.scheduleAlarm(ts + AUTH_CHALLENGE_TIMEOUT_MS);

      return createWebSocketUpgradeResponse(client);
    }

    if (method === "GET" && path === "/internal/console/ws") {
      const sub = url.searchParams.get("sub") || "operator";
      const authIat = Number(url.searchParams.get("authIat") || Math.floor(Date.now() / 1000));
      const exp = Number(url.searchParams.get("exp") || Date.now() + 3600_000);
      const scopes = (url.searchParams.get("scopes") || "a2a:invoke,ops:read")
        .split(",")
        .filter(Boolean);

      const { client, server } = createWebSocketPair();
      this.ctx.acceptWebSocket(server, ["role:console"]);
      const attachment: ConsoleWsAttachment = {
        role: "console",
        sub,
        scopes,
        authIat,
        subscribedTasks: [],
        exp,
      };
      serializeSmallAttachment(server, attachment);
      if (Number.isFinite(exp)) {
        await this.scheduleAlarm(exp);
      }

      const active = this.getActiveHarnessSocket();
      const discoveredAgents = safeJsonParse<unknown[]>(
        this.store.getMeta("discovered_agents"),
        [],
      );
      const noemaTopology = safeJsonParse<unknown>(this.store.getMeta("noema_topology"), null);
      server.send(
        JSON.stringify({
          type: "session.snapshot",
          harnessOnline: Boolean(active),
          epoch: active?.meta.epoch ?? Number(this.store.getMeta("active_epoch") ?? 0),
          channel: active?.meta.channel ?? this.store.getMeta("channel"),
          agents: discoveredAgents,
          ...(noemaTopology ? { noema: noemaTopology } : {}),
          pendingApprovals: this.store.listApprovals(),
          recentEvents: this.store.getRecentStreamEvents(30),
        }),
      );

      return createWebSocketUpgradeResponse(client, {
        "sec-websocket-protocol": "animus-v1",
      });
    }

    if (method === "GET" && path === "/internal/approvals") {
      return jsonResponse({ approvals: this.store.listApprovals() });
    }

    const decideMatch = path.match(/^\/internal\/approvals\/([^/]+)\/decide$/);
    if (method === "POST" && decideMatch) {
      const approvalId = safeDecodeUriComponent(decideMatch[1]!);
      if (approvalId === null) {
        return jsonResponse({ error: "Malformed approvalId encoding" }, 400);
      }
      const body = (await request.json()) as {
        decision?: "approve" | "reject";
        reason?: string;
        caller: RelayCaller;
      };
      return decideGuardedApproval(approvalId, body, {
        env: this.env,
        store: this.store,
        registryStub: getRegistry(this.env),
        activeHarness: this.getActiveHarnessSocket(),
        sendFrameToHarness: (ws, envelope) => this.sendFrameToHarness(ws, envelope),
        broadcastToConsoles: (event) => this.broadcastToConsoles(event),
        scheduleGc: (now) => this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS),
      });
    }

    if (method === "POST" && path === "/internal/disconnect") {
      for (const ws of this.ctx.getWebSockets("role:harness")) {
        try {
          ws.close(4403, "harness_revoked");
        } catch {
        }
      }
      return jsonResponse({ ok: true });
    }

    if (method === "POST" && path === "/internal/a2a") {
      const reqBody = (await request.json()) as ForwardedA2aRequest;
      return this.bridge.handleForwardedA2a(reqBody, this.getActiveHarnessSocket());
    }

    if (method === "POST" && path === "/internal/mesh/dispatch") {
      const reqBody = (await request.json()) as InternalMeshDispatchInput;
      return executeMeshDispatch(reqBody, {
        store: this.store,
        bridge: this.bridge,
        registryStub: getRegistry(this.env),
        activeHarness: this.getActiveHarnessSocket(),
        broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
      });
    }

    if (method === "POST" && path === "/internal/mesh/hot-reload") {
      const reqBody = (await request.json()) as InternalHotReloadInput;
      return executeMeshHotReload(reqBody, {
        store: this.store,
        bridge: this.bridge,
        registryStub: getRegistry(this.env),
        activeHarness: this.getActiveHarnessSocket(),
        broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
      });
    }

    if (method === "POST" && path === "/internal/noema/envelopes") {
      const reqBody = (await request.json()) as InternalNoemaEnvelopeInput;
      return executeNoemaEnvelopeRelay(reqBody, {
        store: this.store,
        bridge: this.bridge,
        registryStub: getRegistry(this.env),
        activeHarness: this.getActiveHarnessSocket(),
        broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
      });
    }

    if (method === "POST" && path === "/internal/noema/control") {
      const reqBody = (await request.json()) as InternalNoemaControlInput;
      return executeNoemaControl(reqBody, {
        store: this.store,
        bridge: this.bridge,
        registryStub: getRegistry(this.env),
        activeHarness: this.getActiveHarnessSocket(),
        broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
      });
    }

    return jsonResponse({ error: `Unknown HarnessSessionDO route: ${method} ${path}` }, 404);
  }

  async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer): Promise<void> {
    this.store.ensureSchema();
    const rawStr = typeof message === "string" ? message : new TextDecoder().decode(message);
    if (encoder.encode(rawStr).byteLength > MAX_WS_FRAME_BYTES) {
      ws.close(1009, "frame_too_large");
      return;
    }

    if (rawStr === "ping") {
      ws.send("pong");
      return;
    }

    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(rawStr) as Record<string, unknown>;
    } catch {
      ws.close(1003, "invalid_json");
      return;
    }

    const attachment = getWsAttachment(ws);
    if (!attachment) {
      ws.close(4401, "missing_attachment");
      return;
    }

    if (attachment.role === "harness-pending") {
      await handleHarnessAuthVerify(ws, attachment, parsed, {
        ctx: this.ctx,
        env: this.env,
        store: this.store,
        getAttachment: getWsAttachment,
        broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
        scheduleGc: (now) => this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS),
      });
      return;
    }

    if (attachment.role === "harness") {
      if (parsed.v !== 1 || typeof parsed.type !== "string") return;
      const activeEpoch = Number(this.store.getMeta("active_epoch") ?? "0");
      if (attachment.epoch < activeEpoch) {
        ws.close(4001, "superseded_by_new_connection");
        return;
      }
      if (parsed.type === "card.update") {
        await handleHarnessCardUpdate(attachment, parsed, {
          env: this.env,
          store: this.store,
          broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
        });
      } else if (parsed.type === "presence.update" || parsed.type === "agents.update") {
        await handleHarnessPresenceUpdate(attachment, parsed, {
          env: this.env,
          store: this.store,
          broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
        });
      } else if (parsed.type === "noema.update") {
        await handleHarnessNoemaUpdate(attachment, parsed, {
          env: this.env,
          store: this.store,
          broadcastToConsoles: (ev) => this.broadcastToConsoles(ev),
        });
      } else if (parsed.type === "a2a.response") {
        this.bridge.handleHarnessA2aResponse(parsed);
      } else if (parsed.type === "a2a.stream_event") {
        await this.bridge.handleHarnessStreamEvent(ws, attachment, parsed);
      } else if (parsed.type === "a2a.stream_end") {
        this.bridge.handleHarnessStreamEnd(attachment, parsed);
      }
      return;
    }

    if (attachment.role === "console") {
      if (!Number.isFinite(attachment.exp) || Date.now() >= attachment.exp) {
        ws.close(4401, "session_expired");
        return;
      }
      await this.bridge.handleConsoleMessage(ws, attachment, parsed, this.getActiveHarnessSocket());
    }
  }

  async webSocketClose(ws: WebSocket): Promise<void> {
    this.store.ensureSchema();
    const att = getWsAttachment(ws);
    if (!att || att.role !== "harness") return;

    const activeEpoch = Number(this.store.getMeta("active_epoch") ?? "0");
    if (att.epoch < activeEpoch) return;

    await getRegistry(this.env).fetch(
      `https://registry.internal/internal/harnesses/${encodeURIComponent(att.harnessId)}/presence`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ status: "offline", epoch: att.epoch }),
      },
    );

    this.bridge.failAllInflightOnDisconnect();
    this.broadcastToConsoles({
      type: "harness.offline",
      harnessId: att.harnessId,
      epoch: att.epoch,
    });
  }

  async webSocketError(ws: WebSocket): Promise<void> {
    await this.webSocketClose(ws);
  }
}
