/**
 * HarnessSessionDO (Sharded 1:1 per `harnessId`: `env.HARNESS_SESSION.idFromName(harnessId)`).
 *
 * Implements:
 * - Cloudflare WebSocket Hibernation API (`acceptWebSocket`, `setWebSocketAutoResponse("ping", "pong")`,
 *   `<1 KB` `serializeAttachment`, Epoch Fencing with close code `4001`)
 * - Outbound NAT-traversal daemon handshake (`auth.challenge` -> `auth.verify` Ed25519 + JWS AgentCard -> `auth.ok`)
 * - 10s auth challenge timeout alarm (`4401`)
 * - HTTP/SSE + JSON-RPC ↔ Hibernatable WebSocket A2A v1.0.1 bridge with `stream_buffer` replay
 * - Guarded Approval lifecycle (`TASK_STATE_INPUT_REQUIRED` -> SQLite `pending_approvals` ->
 *   fresh-session check + Hub PKCS#8 Attestation -> standard A2A `SendStreamingMessage`)
 */

import {
  A2A_ERROR_CODES,
  A2A_HEADER_EXTENSIONS,
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_METHODS,
  A2A_WIRE_VERSION,
  EXTENSIONS,
  JSON_RPC_VERSION,
  isTerminalTaskState,
  makeA2aError,
  validateStreamResponse,
  type A2aStructuredError,
  type AgentCard,
  type ApprovalChallenge,
  type Channel,
  type HarnessHealth,
  type JsonRpcId,
  type RelayCaller,
  type RelayEnvelope,
  type StreamResponse,
  type TaskState,
} from "../../shared/a2a.ts";
import {
  base64UrlDecode,
  buildRelayAuthTranscript,
  randomBase64Url,
  resolveHubSigner,
  sha256Hex,
  utf8ToBytes,
  verifyAgentCardJws,
  verifyEd25519,
} from "../security/crypto.ts";
import { logSecure } from "../security/ssrf.ts";
import type {
  ConsoleWsAttachment,
  Env,
  HarnessPendingWsAttachment,
  HarnessRecord,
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

const AUTH_CHALLENGE_TIMEOUT_MS = 10_000;
const AUTH_TS_SKEW_MS = 60_000;
const STABLE_APPROVAL_FRESH_SEC = 15 * 60;
const STREAM_BUFFER_MAX_PER_TASK = 200;
const STREAM_BUFFER_TTL_MS = 15 * 60 * 1000;
const GC_ALARM_INTERVAL_MS = 5 * 60 * 1000;
const HEARTBEAT_INTERVAL_MS = 25_000;

interface SyncWaiter {
  resolve: (result: { result?: unknown; error?: A2aStructuredError; activatedExtensions?: string[] }) => void;
  timer: ReturnType<typeof setTimeout>;
}

interface SseStreamHandle {
  writer: WritableStreamDefaultWriter<Uint8Array>;
  binding: "jsonrpc" | "http";
  rpcId: JsonRpcId;
  keepaliveTimer: ReturnType<typeof setInterval>;
  writeChain: Promise<void>;
  lastDeliveredSeq: number;
  closing: boolean;
  closed: boolean;
}

const encoder = new TextEncoder();

function jsonResponse(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
    },
  });
}

function getWsAttachment(ws: WebSocket): SessionWsAttachment | null {
  try {
    return (ws.deserializeAttachment() as SessionWsAttachment | null) ?? null;
  } catch {
    return null;
  }
}

function extractTaskIdFromStreamPayload(payload: StreamResponse): string | null {
  if ("task" in payload && payload.task?.id) return payload.task.id;
  if ("statusUpdate" in payload && payload.statusUpdate?.taskId) return payload.statusUpdate.taskId;
  if ("artifactUpdate" in payload && payload.artifactUpdate?.taskId) {
    return payload.artifactUpdate.taskId;
  }
  if ("message" in payload && payload.message?.taskId) return payload.message.taskId;
  return null;
}

function extractTaskStateFromStreamPayload(payload: StreamResponse): TaskState | null {
  if ("task" in payload && payload.task?.status?.state) return payload.task.status.state;
  if ("statusUpdate" in payload && payload.statusUpdate?.status?.state) {
    return payload.statusUpdate.status.state;
  }
  return null;
}

function extractApprovalChallenge(payload: StreamResponse): ApprovalChallenge | null {
  if (!("statusUpdate" in payload)) return null;
  const { status } = payload.statusUpdate;
  if (status.state !== "TASK_STATE_INPUT_REQUIRED") return null;
  const parts = status.message?.parts;
  if (!Array.isArray(parts)) return null;
  for (const part of parts) {
    if (
      part.mediaType === EXTENSIONS.MEDIA_TYPE_APPROVAL_CHALLENGE &&
      "data" in part &&
      part.data &&
      typeof part.data === "object"
    ) {
      const candidate = part.data as Partial<ApprovalChallenge>;
      if (
        typeof candidate.approvalId === "string" &&
        typeof candidate.taskId === "string" &&
        typeof candidate.diffSha256 === "string" &&
        typeof candidate.nonce === "string" &&
        typeof candidate.action === "string" &&
        typeof candidate.expiresAt === "string"
      ) {
        return {
          approvalId: candidate.approvalId,
          taskId: candidate.taskId,
          lane: candidate.lane ?? "guarded",
          channel: candidate.channel === "dev" ? "dev" : "stable",
          action: candidate.action,
          summary: candidate.summary ?? candidate.action,
          diffSha256: candidate.diffSha256,
          diffPreview: candidate.diffPreview,
          expiresAt: candidate.expiresAt,
          nonce: candidate.nonce,
        };
      }
    }
  }
  return null;
}

export class HarnessSessionDO {
  private readonly ctx: DurableObjectState;
  private readonly env: Env;
  private initialized = false;
  private scheduledAlarmAt: number | null = null;
  private readonly syncWaiters = new Map<string, SyncWaiter>();
  private readonly sseStreams = new Map<string, SseStreamHandle>();

  constructor(ctx: DurableObjectState, env: Env) {
    this.ctx = ctx;
    this.env = env;
    enablePingPongAutoResponse(this.ctx);
  }

  private ensureSchema(): void {
    if (this.initialized) return;
    const sql = this.ctx.storage.sql;
    sql.exec(`
      CREATE TABLE IF NOT EXISTS session_meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS inflight_calls (
        stream_id  TEXT PRIMARY KEY,
        caller_kind TEXT NOT NULL CHECK (caller_kind IN ('http_sync', 'http_sse', 'console_ws', 'a2a_peer')),
        caller_id  TEXT NOT NULL,
        a2a_method TEXT NOT NULL,
        task_id    TEXT,
        last_seq   INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS pending_approvals (
        approval_id    TEXT PRIMARY KEY,
        task_id        TEXT NOT NULL,
        context_id     TEXT NOT NULL,
        action         TEXT NOT NULL,
        channel        TEXT NOT NULL,
        diff_sha256    TEXT NOT NULL,
        nonce          TEXT NOT NULL,
        challenge_json TEXT NOT NULL,
        status         TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'rejected', 'expired')),
        decided_by     TEXT,
        decided_at     INTEGER,
        expires_at     INTEGER NOT NULL
      );
    `);
    sql.exec(`
      CREATE TABLE IF NOT EXISTS stream_buffer (
        task_id    TEXT NOT NULL,
        seq        INTEGER NOT NULL,
        event_json TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (task_id, seq)
      );
    `);
    this.initialized = true;
  }

  private getMeta(key: string): string | null {
    const rows = this.ctx.storage.sql
      .exec(`SELECT value FROM session_meta WHERE key = ?`, key)
      .toArray();
    if (rows.length === 0) return null;
    return String((rows[0] as Record<string, unknown>).value);
  }

  private setMeta(key: string, value: string): void {
    this.ctx.storage.sql.exec(
      `INSERT INTO session_meta (key, value) VALUES (?, ?)
       ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
      key,
      value,
    );
  }

  private getRegistryStub(): DurableObjectStub {
    return this.env.REGISTRY.get(this.env.REGISTRY.idFromName("global"));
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
    for (const ws of this.ctx.getWebSockets("role:console")) {
      try {
        ws.send(payload);
      } catch {
        // Ignore broken console sockets
      }
    }
  }

  private listApprovals(): Array<Record<string, unknown>> {
    const now = Date.now();
    this.ctx.storage.sql.exec(
      `UPDATE pending_approvals SET status = 'expired' WHERE status = 'pending' AND expires_at <= ?`,
      now,
    );
    const rows = this.ctx.storage.sql
      .exec(`SELECT * FROM pending_approvals ORDER BY expires_at DESC LIMIT 50`)
      .toArray();
    return rows.map((r) => {
      const row = r as Record<string, unknown>;
      return {
        approvalId: String(row.approval_id),
        taskId: String(row.task_id),
        contextId: String(row.context_id),
        action: String(row.action),
        channel: String(row.channel),
        diffSha256: String(row.diff_sha256),
        status: String(row.status),
        decidedBy: row.decided_by ? String(row.decided_by) : null,
        decidedAt: typeof row.decided_at === "number" ? row.decided_at : null,
        expiresAt: Number(row.expires_at),
        challenge: JSON.parse(String(row.challenge_json)) as ApprovalChallenge,
      };
    });
  }

  private formatSseChunk(
    binding: "jsonrpc" | "http",
    rpcId: JsonRpcId,
    payload: StreamResponse,
  ): Uint8Array {
    const data =
      binding === "jsonrpc"
        ? JSON.stringify({ jsonrpc: JSON_RPC_VERSION, id: rpcId, result: payload })
        : JSON.stringify(payload);
    return encoder.encode(`data: ${data}\n\n`);
  }

  private formatSseErrorChunk(
    binding: "jsonrpc" | "http",
    rpcId: JsonRpcId,
    error: A2aStructuredError,
  ): Uint8Array {
    const data =
      binding === "jsonrpc"
        ? JSON.stringify({
            jsonrpc: JSON_RPC_VERSION,
            id: rpcId,
            error: { code: error.code, message: error.message, data: error.details ?? [] },
          })
        : JSON.stringify({
            error: {
              code: error.httpStatus,
              status: error.status,
              message: error.message,
              details: error.details ?? [],
            },
          });
    return encoder.encode(`event: error\ndata: ${data}\n\n`);
  }

  private enqueueSseWrite(
    streamId: string,
    chunk: Uint8Array,
    onError?: () => void,
  ): void {
    const handle = this.sseStreams.get(streamId);
    if (!handle || handle.closing || handle.closed) return;
    handle.writeChain = handle.writeChain
      .then(async () => {
        if (handle.closed) return;
        await handle.writer.write(chunk);
      })
      .catch(() => {
        onError?.();
        this.closeSseStream(streamId);
      });
  }

  private closeSseStream(streamId: string, error?: A2aStructuredError): void {
    const handle = this.sseStreams.get(streamId);
    if (!handle || handle.closing || handle.closed) return;
    handle.closing = true;
    clearInterval(handle.keepaliveTimer);
    handle.writeChain = handle.writeChain
      .then(async () => {
        if (handle.closed) return;
        handle.closed = true;
        this.sseStreams.delete(streamId);
        if (error) {
          await handle.writer.write(this.formatSseErrorChunk(handle.binding, handle.rpcId, error));
        }
        await handle.writer.close();
      })
      .catch(() => {
        handle.closed = true;
        this.sseStreams.delete(streamId);
      });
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

  private hasPendingGcRows(): boolean {
    const bufRows = this.ctx.storage.sql.exec(`SELECT 1 AS ok FROM stream_buffer LIMIT 1`).toArray();
    if (bufRows.length > 0) return true;
    const inflightRows = this.ctx.storage.sql
      .exec(`SELECT 1 AS ok FROM inflight_calls LIMIT 1`)
      .toArray();
    if (inflightRows.length > 0) return true;
    const pendingApprovalRows = this.ctx.storage.sql
      .exec(`SELECT 1 AS ok FROM pending_approvals WHERE status = 'pending' LIMIT 1`)
      .toArray();
    return pendingApprovalRows.length > 0;
  }

  async alarm(): Promise<void> {
    this.ensureSchema();
    this.scheduledAlarmAt = null;
    const now = Date.now();
    let earliestPendingDeadline: number | null = null;
    let hasActiveHarness = false;

    for (const ws of this.ctx.getWebSockets("role:harness")) {
      const att = getWsAttachment(ws);
      if (att && att.role === "harness-pending") {
        const deadline = att.challengeTs + AUTH_CHALLENGE_TIMEOUT_MS;
        if (now >= deadline) {
          try {
            ws.close(4401, "auth_timeout");
          } catch {
            // Already closed
          }
        } else if (earliestPendingDeadline === null || deadline < earliestPendingDeadline) {
          earliestPendingDeadline = deadline;
        }
      } else if (att && att.role === "harness") {
        hasActiveHarness = true;
      }
    }

    // Prune expired stream_buffer & zombie inflight_calls rows, and mark overdue approvals expired.
    this.ctx.storage.sql.exec(
      `DELETE FROM stream_buffer WHERE created_at <= ?`,
      now - STREAM_BUFFER_TTL_MS,
    );
    this.ctx.storage.sql.exec(`DELETE FROM inflight_calls WHERE expires_at <= ?`, now);
    this.ctx.storage.sql.exec(
      `UPDATE pending_approvals SET status = 'expired' WHERE status = 'pending' AND expires_at <= ?`,
      now,
    );

    // Reschedule periodic GC while long-lived WS connections are active or buffered rows remain,
    // while keeping completely idle hibernating DOs at zero idle wakeups.
    if (earliestPendingDeadline !== null) {
      await this.scheduleAlarm(earliestPendingDeadline);
    } else if (hasActiveHarness || this.hasPendingGcRows()) {
      await this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS);
    }
  }

  async fetch(request: Request): Promise<Response> {
    this.ensureSchema();
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    // 1. Outbound `animus-daemon` WebSocket connection (`/relay/v1/connect`)
    if (method === "GET" && path === "/relay/v1/connect") {
      const harnessId = request.headers.get("x-animus-harness-id")?.trim() || url.searchParams.get("harnessId")?.trim();
      const channelHeader = request.headers.get("x-animus-channel")?.trim() || url.searchParams.get("channel")?.trim();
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

    // 2. Browser console WebSocket upgrade (`/internal/console/ws`)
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

      const active = this.getActiveHarnessSocket();
      const recentRows = this.ctx.storage.sql
        .exec(`SELECT task_id, seq, event_json FROM stream_buffer ORDER BY created_at DESC LIMIT 30`)
        .toArray()
        .reverse();

      server.send(
        JSON.stringify({
          type: "session.snapshot",
          harnessOnline: Boolean(active),
          epoch: active?.meta.epoch ?? Number(this.getMeta("active_epoch") ?? 0),
          channel: active?.meta.channel ?? this.getMeta("channel"),
          pendingApprovals: this.listApprovals(),
          recentEvents: recentRows.map((r) => {
            const row = r as Record<string, unknown>;
            return {
              taskId: String(row.task_id),
              seq: Number(row.seq),
              payload: JSON.parse(String(row.event_json)),
            };
          }),
        }),
      );

      return createWebSocketUpgradeResponse(client, {
        "sec-websocket-protocol": "animus-v1",
      });
    }

    // 3. List approvals for this harness
    if (method === "GET" && path === "/internal/approvals") {
      return jsonResponse({ approvals: this.listApprovals() });
    }

    // 4. Decide a Guarded Approval (Human only + fresh session for stable + Hub PKCS#8 attestation)
    const decideMatch = path.match(/^\/internal\/approvals\/([^/]+)\/decide$/);
    if (method === "POST" && decideMatch) {
      const approvalId = decodeURIComponent(decideMatch[1]!);
      const body = (await request.json()) as {
        decision?: "approve" | "reject";
        reason?: string;
        caller: RelayCaller;
      };
      if (body.decision !== "approve" && body.decision !== "reject") {
        return jsonResponse({ error: "decision must be 'approve' or 'reject'" }, 400);
      }
      if (!body.caller || body.caller.kind !== "human") {
        return jsonResponse(
          {
            error: makeA2aError({
              code: A2A_ERROR_CODES.APPROVAL_REQUIRED,
              httpStatus: 403,
              status: "PERMISSION_DENIED",
              reason: "APPROVAL_REQUIRED",
              domain: "animus.wiki",
              message: "Only an authenticated human operator may approve or reject Guarded actions.",
            }),
          },
          403,
        );
      }

      const rows = this.ctx.storage.sql
        .exec(`SELECT * FROM pending_approvals WHERE approval_id = ?`, approvalId)
        .toArray();
      if (rows.length === 0) {
        return jsonResponse({ error: "Approval challenge not found" }, 404);
      }
      const row = rows[0] as Record<string, unknown>;
      const now = Date.now();
      if (row.status !== "pending") {
        return jsonResponse(
          { error: `Approval '${approvalId}' already finalized with status '${String(row.status)}'` },
          409,
        );
      }
      if (Number(row.expires_at) <= now) {
        this.ctx.storage.sql.exec(
          `UPDATE pending_approvals SET status = 'expired' WHERE approval_id = ?`,
          approvalId,
        );
        return jsonResponse({ error: "Approval challenge expired" }, 410);
      }

      // Fresh human Access session required for `stable` channel
      const channel = String(row.channel) as Channel;
      const nowSec = Math.floor(now / 1000);
      if (
        channel === "stable" &&
        (!body.caller.authIat || nowSec - body.caller.authIat > STABLE_APPROVAL_FRESH_SEC)
      ) {
        return jsonResponse(
          {
            error: makeA2aError({
              code: A2A_ERROR_CODES.APPROVAL_REQUIRED,
              httpStatus: 403,
              status: "PERMISSION_DENIED",
              reason: "APPROVAL_REQUIRED",
              domain: "animus.wiki",
              message:
                "Stable-channel Guarded approval requires a fresh Cloudflare Access login within the last 15 minutes.",
            }),
          },
          403,
        );
      }

      const active = this.getActiveHarnessSocket();
      if (!active) {
        return jsonResponse(
          {
            error: makeA2aError({
              code: A2A_ERROR_CODES.HARNESS_OFFLINE,
              httpStatus: 503,
              status: "UNAVAILABLE",
              reason: "HARNESS_OFFLINE",
              domain: "animus.wiki",
              message: "Target harness is offline; cannot deliver approval attestation.",
            }),
          },
          503,
        );
      }

      const hubSigner = await resolveHubSigner(this.env);
      if (!hubSigner) {
        return jsonResponse(
          {
            error:
              "Hub Ed25519 PKCS#8 signing key (ANIMUS_HUB_SIGNING_KEY_PKCS8) is not configured (fail-closed)",
          },
          503,
        );
      }

      const issuedAt = new Date(now).toISOString();
      const expiresAtIso = new Date(Number(row.expires_at)).toISOString();
      const attestation = await hubSigner.signApprovalAttestation({
        approvalId,
        taskId: String(row.task_id),
        diffSha256: String(row.diff_sha256),
        decision: body.decision,
        approverSub: body.caller.id,
        nonce: String(row.nonce),
        issuedAt,
        expiresAt: expiresAtIso,
      });

      const nextStatus = body.decision === "approve" ? "approved" : "rejected";
      this.ctx.storage.sql.exec(
        `UPDATE pending_approvals SET status = ?, decided_by = ?, decided_at = ?
         WHERE approval_id = ? AND status = 'pending'`,
        nextStatus,
        body.caller.id,
        now,
        approvalId,
      );

      // Inject standard A2A SendStreamingMessage with guarded-approval/v1 extension
      const streamId = crypto.randomUUID();
      const a2aReq: RelayEnvelope = {
        v: 1,
        type: "a2a.request",
        streamId,
        caller: body.caller,
        a2aVersion: A2A_WIRE_VERSION,
        a2aExtensions: [EXTENSIONS.GUARDED_APPROVAL_V1],
        method: A2A_METHODS.SEND_STREAMING_MESSAGE,
        params: {
          tenant: active.meta.harnessId,
          message: {
            messageId: crypto.randomUUID(),
            contextId: String(row.context_id),
            taskId: String(row.task_id),
            role: "ROLE_USER",
            extensions: [EXTENSIONS.GUARDED_APPROVAL_V1],
            parts: [
              {
                data: {
                  approvalId,
                  decision: body.decision,
                  diffSha256: String(row.diff_sha256),
                  nonce: String(row.nonce),
                  reason: body.reason ?? null,
                  attestation,
                },
                mediaType: EXTENSIONS.MEDIA_TYPE_APPROVAL_DECISION,
              },
              {
                text: `${body.decision.toUpperCase()} approval ${approvalId}${body.reason ? `: ${body.reason}` : ""}`,
                mediaType: "text/plain",
              },
            ],
          },
        },
        streaming: true,
      };
      this.ctx.storage.sql.exec(
        `INSERT INTO inflight_calls (stream_id, caller_kind, caller_id, a2a_method, task_id, last_seq, created_at, expires_at)
         VALUES (?, 'console_ws', ?, ?, ?, 0, ?, ?)`,
        streamId,
        body.caller.id,
        A2A_METHODS.SEND_STREAMING_MESSAGE,
        String(row.task_id),
        now,
        now + 300_000,
      );
      await this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS);
      this.sendFrameToHarness(active.ws, a2aReq);

      this.broadcastToConsoles({
        type: "approval.decided",
        approvalId,
        taskId: String(row.task_id),
        decision: body.decision,
        decidedBy: body.caller.id,
        decidedAt: now,
        streamId,
      });

      await this.getRegistryStub().fetch("https://registry.internal/internal/audit", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          actorType: "human",
          actorId: body.caller.id,
          action: `approval.${body.decision}`,
          targetHarnessId: active.meta.harnessId,
          channel,
          outcome: "allow",
          detail: { approvalId, taskId: String(row.task_id), diffSha256: String(row.diff_sha256) },
        }),
      });

      return jsonResponse({
        ok: true,
        approvalId,
        status: nextStatus,
        streamId,
        attestation,
      });
    }

    // 5. Force disconnect (called when harness key is revoked)
    if (method === "POST" && path === "/internal/disconnect") {
      for (const ws of this.ctx.getWebSockets("role:harness")) {
        try {
          ws.close(4403, "harness_revoked");
        } catch {
          // Ignore
        }
      }
      return jsonResponse({ ok: true });
    }

    // 6. Forwarded A2A v1.0.1 request from Worker (`POST /internal/a2a`)
    if (method === "POST" && path === "/internal/a2a") {
      const reqBody = (await request.json()) as {
        binding: "jsonrpc" | "http";
        rpcId?: JsonRpcId;
        method: string;
        params: Record<string, unknown>;
        streaming: boolean;
        caller: RelayCaller;
        a2aExtensions: string[];
        traceparent?: string;
      };
      return this.handleForwardedA2a(reqBody);
    }

    return jsonResponse({ error: `Unknown HarnessSessionDO route: ${method} ${path}` }, 404);
  }

  private async handleForwardedA2a(req: {
    binding: "jsonrpc" | "http";
    rpcId?: JsonRpcId;
    method: string;
    params: Record<string, unknown>;
    streaming: boolean;
    caller: RelayCaller;
    a2aExtensions: string[];
    traceparent?: string;
  }): Promise<Response> {
    const rpcId: JsonRpcId = req.rpcId ?? null;
    const active = this.getActiveHarnessSocket();
    if (!active) {
      const err = makeA2aError({
        code: A2A_ERROR_CODES.HARNESS_OFFLINE,
        httpStatus: 503,
        status: "UNAVAILABLE",
        reason: "HARNESS_OFFLINE",
        domain: "animus.wiki",
        message: "Target Animus harness is currently offline.",
      });
      return this.formatA2aError(req.binding, rpcId, err);
    }

    // For SubscribeToTask, check buffered state for terminal task (spec: UnsupportedOperationError)
    let bufferedReplay: Array<{ seq: number; payload: StreamResponse }> = [];
    if (req.method === A2A_METHODS.SUBSCRIBE_TO_TASK && typeof req.params.id === "string") {
      const rows = this.ctx.storage.sql
        .exec(
          `SELECT seq, event_json FROM stream_buffer WHERE task_id = ? ORDER BY seq ASC`,
          req.params.id,
        )
        .toArray();
      bufferedReplay = rows.map((r) => {
        const row = r as Record<string, unknown>;
        return {
          seq: Number(row.seq),
          payload: JSON.parse(String(row.event_json)) as StreamResponse,
        };
      });
      for (let i = bufferedReplay.length - 1; i >= 0; i--) {
        const st = extractTaskStateFromStreamPayload(bufferedReplay[i]!.payload);
        if (st && isTerminalTaskState(st)) {
          const err = makeA2aError({
            code: A2A_ERROR_CODES.UNSUPPORTED_OPERATION,
            httpStatus: 400,
            status: "FAILED_PRECONDITION",
            reason: "UNSUPPORTED_OPERATION",
            message: `Cannot subscribe to task '${req.params.id}' in terminal state '${st}'.`,
          });
          return this.formatA2aError(req.binding, rpcId, err);
        }
        if (st) break;
      }
    }

    const streamId = crypto.randomUUID();
    const now = Date.now();
    const callerKind =
      req.caller.kind === "harness"
        ? "a2a_peer"
        : req.streaming
          ? "http_sse"
          : "http_sync";

    this.ctx.storage.sql.exec(
      `INSERT INTO inflight_calls (stream_id, caller_kind, caller_id, a2a_method, task_id, last_seq, created_at, expires_at)
       VALUES (?, ?, ?, ?, ?, 0, ?, ?)`,
      streamId,
      callerKind,
      req.caller.id,
      req.method,
      typeof req.params.id === "string" ? req.params.id : null,
      now,
      now + 300_000,
    );
    await this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS);

    const envelope: RelayEnvelope = {
      v: 1,
      type: "a2a.request",
      streamId,
      traceparent: req.traceparent,
      caller: req.caller,
      a2aVersion: A2A_WIRE_VERSION,
      a2aExtensions: req.a2aExtensions,
      method: req.method,
      params: req.params,
      streaming: req.streaming,
    };

    if (!req.streaming) {
      const timeoutMs = Math.max(1000, Number(this.env.ANIMUS_SYNC_TIMEOUT_MS || 120_000));
      const waitPromise = new Promise<{
        result?: unknown;
        error?: A2aStructuredError;
        activatedExtensions?: string[];
      }>((resolve) => {
        const timer = setTimeout(() => {
          this.syncWaiters.delete(streamId);
          this.ctx.storage.sql.exec(`DELETE FROM inflight_calls WHERE stream_id = ?`, streamId);
          resolve({
            error: makeA2aError({
              code: A2A_ERROR_CODES.INTERNAL_ERROR,
              httpStatus: 504,
              status: "DEADLINE_EXCEEDED",
              reason: "DEADLINE_EXCEEDED",
              domain: "animus.wiki",
              message:
                "Synchronous A2A request timed out waiting for harness response; consider SendStreamingMessage or returnImmediately.",
            }),
          });
        }, timeoutMs);
        this.syncWaiters.set(streamId, { resolve, timer });
      });

      this.sendFrameToHarness(active.ws, envelope);
      const outcome = await waitPromise;
      if (outcome.error) {
        return this.formatA2aError(req.binding, rpcId, outcome.error);
      }

      const headers: Record<string, string> = {
        "content-type":
          req.binding === "jsonrpc"
            ? "application/json; charset=utf-8"
            : `${A2A_MEDIA_TYPE}; charset=utf-8`,
        [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
        "cache-control": "no-store",
      };
      if (outcome.activatedExtensions && outcome.activatedExtensions.length > 0) {
        headers[A2A_HEADER_EXTENSIONS] = outcome.activatedExtensions.join(",");
      }
      const bodyPayload =
        req.binding === "jsonrpc"
          ? { jsonrpc: JSON_RPC_VERSION, id: rpcId, result: outcome.result }
          : outcome.result;
      return new Response(JSON.stringify(bodyPayload), { status: 200, headers });
    }

    // Streaming SSE response bridged to hibernatable WebSocket
    const { readable, writable } = new TransformStream<Uint8Array, Uint8Array>();
    const writer = writable.getWriter();
    const keepaliveTimer = setInterval(() => {
      const h = this.sseStreams.get(streamId);
      if (!h || h.closing || h.closed) {
        clearInterval(keepaliveTimer);
        return;
      }
      this.enqueueSseWrite(streamId, encoder.encode(": keepalive\n\n"));
    }, 15_000);
    // Avoid blocking Node process exit in tests
    if (typeof (keepaliveTimer as unknown as { unref?: () => void }).unref === "function") {
      (keepaliveTimer as unknown as { unref: () => void }).unref();
    }

    const replayedMaxSeq =
      bufferedReplay.length > 0 ? bufferedReplay[bufferedReplay.length - 1]!.seq : 0;

    this.sseStreams.set(streamId, {
      writer,
      binding: req.binding,
      rpcId,
      keepaliveTimer,
      writeChain: Promise.resolve(),
      lastDeliveredSeq: replayedMaxSeq,
      closing: false,
      closed: false,
    });

    // Queue buffered events for SubscribeToTask before live stream events arrive
    // (never await backpressure before returning the readable Response!)
    for (const ev of bufferedReplay) {
      this.enqueueSseWrite(streamId, this.formatSseChunk(req.binding, rpcId, ev.payload));
    }

    this.sendFrameToHarness(active.ws, envelope);

    const sseHeaders: Record<string, string> = {
      "content-type": "text/event-stream; charset=utf-8",
      "cache-control": "no-cache, no-transform",
      connection: "keep-alive",
      [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
    };
    if (req.a2aExtensions.length > 0) {
      sseHeaders[A2A_HEADER_EXTENSIONS] = req.a2aExtensions.join(",");
    }
    return new Response(readable, { status: 200, headers: sseHeaders });
  }

  private formatA2aError(
    binding: "jsonrpc" | "http",
    rpcId: JsonRpcId,
    err: A2aStructuredError,
  ): Response {
    if (binding === "jsonrpc") {
      return new Response(
        JSON.stringify({
          jsonrpc: JSON_RPC_VERSION,
          id: rpcId,
          error: { code: err.code, message: err.message, data: err.details ?? [] },
        }),
        {
          status: 200,
          headers: {
            "content-type": "application/json; charset=utf-8",
            [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
            "cache-control": "no-store",
          },
        },
      );
    }
    return new Response(
      JSON.stringify({
        error: {
          code: err.httpStatus,
          status: err.status,
          message: err.message,
          details: err.details ?? [],
        },
      }),
      {
        status: err.httpStatus,
        headers: {
          "content-type": `${A2A_MEDIA_TYPE}; charset=utf-8`,
          [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
          "cache-control": "no-store",
        },
      },
    );
  }

  async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer): Promise<void> {
    this.ensureSchema();
    const rawStr = typeof message === "string" ? message : new TextDecoder().decode(message);
    if (encoder.encode(rawStr).byteLength > MAX_WS_FRAME_BYTES) {
      ws.close(1009, "frame_too_large");
      return;
    }

    // Raw text keepalive fallback (in workerd, auto-response handles this without waking DO)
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
      await this.handleHarnessAuthVerify(ws, attachment, parsed);
      return;
    }

    if (attachment.role === "harness") {
      await this.handleHarnessFrame(ws, attachment, parsed);
      return;
    }

    if (attachment.role === "console") {
      await this.handleConsoleMessage(ws, attachment, parsed);
    }
  }

  private async handleHarnessAuthVerify(
    ws: WebSocket,
    pending: HarnessPendingWsAttachment,
    msg: Record<string, unknown>,
  ): Promise<void> {
    if (msg.v !== 1 || msg.type !== "auth.verify") {
      ws.close(4401, "expected_auth_verify");
      return;
    }

    const harnessId = typeof msg.harnessId === "string" ? msg.harnessId : "";
    const channel = msg.channel === "dev" || msg.channel === "stable" ? msg.channel : null;
    const keyId = typeof msg.keyId === "string" ? msg.keyId : "";
    const ts = typeof msg.ts === "number" ? msg.ts : 0;
    const sig = typeof msg.sig === "string" ? msg.sig : "";
    const agentCard = msg.agentCard as AgentCard | undefined;

    if (
      !harnessId ||
      harnessId !== pending.harnessId ||
      !channel ||
      channel !== pending.channel ||
      !keyId ||
      !sig ||
      !agentCard
    ) {
      ws.close(4401, "invalid_auth_verify_fields");
      return;
    }

    const now = Date.now();
    if (Math.abs(now - ts) > AUTH_TS_SKEW_MS) {
      ws.close(4401, "timestamp_skew_exceeded");
      return;
    }

    // Look up registered harness & Ed25519 public key from RegistryDO
    const regRes = await this.getRegistryStub().fetch(
      `https://registry.internal/internal/harnesses/${encodeURIComponent(harnessId)}`,
    );
    if (!regRes.ok) {
      ws.close(4403, "harness_not_enrolled");
      return;
    }
    const { harness } = (await regRes.json()) as { harness: HarnessRecord };
    if (harness.revokedAt !== null) {
      ws.close(4403, "harness_revoked");
      return;
    }
    if (harness.channel !== channel) {
      ws.close(4403, "channel_mismatch");
      return;
    }
    if (harness.keyId !== keyId) {
      ws.close(4403, "key_id_mismatch");
      return;
    }

    let pubKeyRaw: Uint8Array;
    let sigBytes: Uint8Array;
    try {
      pubKeyRaw = base64UrlDecode(harness.ed25519PubkeyB64);
      sigBytes = base64UrlDecode(sig);
    } catch {
      ws.close(4401, "malformed_key_or_sig");
      return;
    }

    const transcript = utf8ToBytes(
      buildRelayAuthTranscript(pending.hubOrigin, harnessId, channel, pending.nonce, ts),
    );
    const sigValid = await verifyEd25519(pubKeyRaw, sigBytes, transcript);
    if (!sigValid) {
      ws.close(4401, "invalid_ed25519_signature");
      return;
    }

    // Verify RFC 8785 JCS + RFC 7515 JWS signature on AgentCard
    const cardCheck = await verifyAgentCardJws(agentCard, pubKeyRaw, keyId);
    if (!cardCheck.ok) {
      ws.close(4401, "invalid_agent_card_jws");
      return;
    }

    const prevEpoch = Number(this.getMeta("active_epoch") ?? "0");
    const nextEpoch = prevEpoch + 1;

    // Persist the new active_epoch and promote the new socket BEFORE closing superseded
    // sockets so synchronous/queued webSocketClose callbacks always see `att.epoch < activeEpoch`.
    const liveAttachment: HarnessWsAttachment = {
      role: "harness",
      harnessId,
      channel,
      epoch: nextEpoch,
      keyId,
      connectedAt: now,
    };
    serializeSmallAttachment(ws, liveAttachment);

    this.setMeta("active_epoch", String(nextEpoch));
    this.setMeta("harness_id", harnessId);
    this.setMeta("channel", channel);
    this.setMeta("ed25519_pubkey_b64", harness.ed25519PubkeyB64);
    this.setMeta("key_id", keyId);

    // Epoch Fencing: evict any older authenticated harness connections
    for (const existingWs of this.ctx.getWebSockets("role:harness")) {
      if (existingWs === ws) continue;
      const att = getWsAttachment(existingWs);
      if (att && att.role === "harness") {
        try {
          existingWs.close(4001, "superseded_by_new_connection");
        } catch {
          // Ignore
        }
      }
    }

    const cardJson = JSON.stringify(agentCard);
    const cardEtag = `"${(await sha256Hex(cardJson)).slice(0, 16)}"`;
    await this.getRegistryStub().fetch(
      `https://registry.internal/internal/harnesses/${encodeURIComponent(harnessId)}/presence`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          status: "online",
          epoch: nextEpoch,
          agentCardJson: cardJson,
          cardEtag,
        }),
      },
    );

    const hubSigner = await resolveHubSigner(this.env);
    const hubInfo = hubSigner?.getPublicKeyInfo();

    const okFrame: RelayEnvelope = {
      v: 1,
      type: "auth.ok",
      epoch: nextEpoch,
      hubKeyId: hubInfo?.hubKeyId ?? "unconfigured",
      hubPubKeyB64: hubInfo?.hubPubKeyB64 ?? "",
      serverTime: now,
      heartbeatMs: HEARTBEAT_INTERVAL_MS,
    };
    ws.send(JSON.stringify(okFrame));
    await this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS);

    this.broadcastToConsoles({
      type: "harness.online",
      harnessId,
      channel,
      epoch: nextEpoch,
      agentCard,
    });
  }

  private async handleHarnessFrame(
    ws: WebSocket,
    meta: HarnessWsAttachment,
    msg: Record<string, unknown>,
  ): Promise<void> {
    if (msg.v !== 1 || typeof msg.type !== "string") {
      return;
    }

    // Ignore frames from superseded epochs
    const activeEpoch = Number(this.getMeta("active_epoch") ?? "0");
    if (meta.epoch < activeEpoch) {
      ws.close(4001, "superseded_by_new_connection");
      return;
    }

    if (msg.type === "card.update") {
      const agentCard = msg.agentCard as AgentCard | undefined;
      const health = msg.health as HarnessHealth | undefined;
      if (!agentCard) return;
      const pubB64 = this.getMeta("ed25519_pubkey_b64");
      if (!pubB64) return;
      const check = await verifyAgentCardJws(agentCard, base64UrlDecode(pubB64), meta.keyId);
      if (!check.ok) {
        logSecure("warn", "harness_session.invalid_card_update_jws", {
          harnessId: meta.harnessId,
        });
        return;
      }
      const cardJson = JSON.stringify(agentCard);
      const cardEtag = `"${(await sha256Hex(cardJson)).slice(0, 16)}"`;
      await this.getRegistryStub().fetch(
        `https://registry.internal/internal/harnesses/${encodeURIComponent(meta.harnessId)}/presence`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            status: "online",
            epoch: meta.epoch,
            agentCardJson: cardJson,
            cardEtag,
            health,
          }),
        },
      );
      this.broadcastToConsoles({
        type: "card.update",
        harnessId: meta.harnessId,
        agentCard,
        health: health ?? null,
      });
      return;
    }

    if (msg.type === "a2a.response") {
      const streamId = typeof msg.streamId === "string" ? msg.streamId : "";
      const waiter = this.syncWaiters.get(streamId);
      if (waiter) {
        clearTimeout(waiter.timer);
        this.syncWaiters.delete(streamId);
        waiter.resolve({
          result: msg.result,
          error: msg.error as A2aStructuredError | undefined,
          activatedExtensions: Array.isArray(msg.activatedExtensions)
            ? (msg.activatedExtensions as string[])
            : undefined,
        });
      }
      this.ctx.storage.sql.exec(`DELETE FROM inflight_calls WHERE stream_id = ?`, streamId);
      this.broadcastToConsoles({
        type: "a2a.response",
        streamId,
        result: msg.result ?? null,
        error: msg.error ?? null,
      });
      return;
    }

    if (msg.type === "a2a.stream_event") {
      const streamId = typeof msg.streamId === "string" ? msg.streamId : "";
      const seq = typeof msg.seq === "number" ? msg.seq : 0;
      const payload = msg.payload as StreamResponse | undefined;
      if (!streamId || !payload) return;

      const validationErr = validateStreamResponse(payload);
      if (validationErr) {
        logSecure("warn", "harness_session.invalid_stream_response", {
          harnessId: meta.harnessId,
          reason: validationErr,
        });
        return;
      }

      const taskId = extractTaskIdFromStreamPayload(payload);
      const now = Date.now();
      if (taskId) {
        this.ctx.storage.sql.exec(
          `INSERT OR REPLACE INTO stream_buffer (task_id, seq, event_json, created_at)
           VALUES (?, ?, ?, ?)`,
          taskId,
          seq,
          JSON.stringify(payload),
          now,
        );
        // Keep last 200 frames per task
        this.ctx.storage.sql.exec(
          `DELETE FROM stream_buffer
           WHERE task_id = ?
             AND seq NOT IN (SELECT seq FROM stream_buffer WHERE task_id = ? ORDER BY seq DESC LIMIT ?)`,
          taskId,
          taskId,
          STREAM_BUFFER_MAX_PER_TASK,
        );
        this.ctx.storage.sql.exec(
          `UPDATE inflight_calls SET task_id = ?, last_seq = ? WHERE stream_id = ?`,
          taskId,
          seq,
          streamId,
        );
        await this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS);
      }

      // Detect Guarded Approval challenge embedded inside TASK_STATE_INPUT_REQUIRED
      const challenge = extractApprovalChallenge(payload);
      if (challenge) {
        const contextId =
          "statusUpdate" in payload ? payload.statusUpdate.contextId : "default-context";
        const expiresAtMs = Date.parse(challenge.expiresAt) || now + 10 * 60 * 1000;
        this.ctx.storage.sql.exec(
          `INSERT OR REPLACE INTO pending_approvals
             (approval_id, task_id, context_id, action, channel, diff_sha256, nonce, challenge_json, status, expires_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?)`,
          challenge.approvalId,
          challenge.taskId,
          contextId,
          challenge.action,
          meta.channel,
          challenge.diffSha256,
          challenge.nonce,
          JSON.stringify(challenge),
          expiresAtMs,
        );
        this.broadcastToConsoles({
          type: "approval.requested",
          harnessId: meta.harnessId,
          challenge,
        });
      }

      // Enqueue SSE chunk in strict FIFO order if an HTTP streaming client is attached
      const handle = this.sseStreams.get(streamId);
      if (handle && !handle.closing && !handle.closed && (seq === 0 || seq > handle.lastDeliveredSeq)) {
        if (seq > handle.lastDeliveredSeq) {
          handle.lastDeliveredSeq = seq;
        }
        this.enqueueSseWrite(
          streamId,
          this.formatSseChunk(handle.binding, handle.rpcId, payload),
          () => {
            this.sendFrameToHarness(ws, {
              v: 1,
              type: "a2a.cancel",
              streamId,
              taskId: taskId ?? undefined,
              reason: "sse_client_disconnected",
            });
          },
        );
      }

      this.broadcastToConsoles({
        type: "a2a.stream_event",
        harnessId: meta.harnessId,
        streamId,
        seq,
        taskId,
        payload,
      });
      return;
    }

    if (msg.type === "a2a.stream_end") {
      const streamId = typeof msg.streamId === "string" ? msg.streamId : "";
      const error = msg.error as A2aStructuredError | undefined;
      this.closeSseStream(streamId, error);
      this.ctx.storage.sql.exec(`DELETE FROM inflight_calls WHERE stream_id = ?`, streamId);
      this.broadcastToConsoles({
        type: "a2a.stream_end",
        harnessId: meta.harnessId,
        streamId,
        finalSeq: typeof msg.finalSeq === "number" ? msg.finalSeq : 0,
        error: error ?? null,
      });
    }
  }

  private async handleConsoleMessage(
    ws: WebSocket,
    att: ConsoleWsAttachment,
    msg: Record<string, unknown>,
  ): Promise<void> {
    if (msg.type === "a2a.send") {
      const active = this.getActiveHarnessSocket();
      if (!active) {
        ws.send(
          JSON.stringify({
            type: "console.error",
            code: "HARNESS_OFFLINE",
            message: "Target harness is currently offline.",
          }),
        );
        return;
      }
      const streamId = typeof msg.streamId === "string" ? msg.streamId : crypto.randomUUID();
      const method =
        typeof msg.method === "string" ? msg.method : A2A_METHODS.SEND_STREAMING_MESSAGE;
      const params =
        msg.params && typeof msg.params === "object"
          ? (msg.params as Record<string, unknown>)
          : {};
      const extensions = Array.isArray(msg.extensions)
        ? (msg.extensions as string[])
        : [EXTENSIONS.GENUI_V1, EXTENSIONS.GUARDED_APPROVAL_V1];

      const now = Date.now();
      this.ctx.storage.sql.exec(
        `INSERT INTO inflight_calls (stream_id, caller_kind, caller_id, a2a_method, task_id, last_seq, created_at, expires_at)
         VALUES (?, 'console_ws', ?, ?, NULL, 0, ?, ?)`,
        streamId,
        att.sub,
        method,
        now,
        now + 300_000,
      );
      await this.scheduleAlarm(now + GC_ALARM_INTERVAL_MS);

      this.sendFrameToHarness(active.ws, {
        v: 1,
        type: "a2a.request",
        streamId,
        caller: {
          kind: "console_ws",
          id: att.sub,
          scopes: att.scopes,
          authIat: att.authIat,
        },
        a2aVersion: A2A_WIRE_VERSION,
        a2aExtensions: extensions,
        method,
        params: { ...params, tenant: active.meta.harnessId },
        streaming: method === A2A_METHODS.SEND_STREAMING_MESSAGE,
      });
      ws.send(JSON.stringify({ type: "a2a.dispatched", streamId, method }));
      return;
    }

    if (msg.type === "a2a.cancel" && typeof msg.streamId === "string") {
      const active = this.getActiveHarnessSocket();
      if (active) {
        this.sendFrameToHarness(active.ws, {
          v: 1,
          type: "a2a.cancel",
          streamId: msg.streamId,
          taskId: typeof msg.taskId === "string" ? msg.taskId : undefined,
          reason: "canceled_by_console",
        });
      }
    }
  }

  async webSocketClose(ws: WebSocket): Promise<void> {
    this.ensureSchema();
    const att = getWsAttachment(ws);
    if (!att || att.role !== "harness") return;

    const activeEpoch = Number(this.getMeta("active_epoch") ?? "0");
    if (att.epoch < activeEpoch) {
      // Closed because a newer epoch superseded this socket; do NOT mark harness offline!
      return;
    }

    await this.getRegistryStub().fetch(
      `https://registry.internal/internal/harnesses/${encodeURIComponent(att.harnessId)}/presence`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          status: "offline",
          epoch: att.epoch,
        }),
      },
    );

    const offlineErr = makeA2aError({
      code: A2A_ERROR_CODES.HARNESS_OFFLINE,
      httpStatus: 503,
      status: "UNAVAILABLE",
      reason: "HARNESS_OFFLINE",
      domain: "animus.wiki",
      message: "Harness disconnected while request was in flight.",
    });

    for (const [streamId, waiter] of this.syncWaiters.entries()) {
      clearTimeout(waiter.timer);
      waiter.resolve({ error: offlineErr });
      this.syncWaiters.delete(streamId);
    }
    for (const streamId of Array.from(this.sseStreams.keys())) {
      this.closeSseStream(streamId, offlineErr);
    }
    // Clear SQLite inflight_calls rows associated with the disconnected active session
    this.ctx.storage.sql.exec(`DELETE FROM inflight_calls`);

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
