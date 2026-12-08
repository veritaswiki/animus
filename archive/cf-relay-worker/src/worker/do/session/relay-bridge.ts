/**
 * A2A v1.0.1 HTTP/SSE/JSON-RPC ↔ Hibernatable WebSocket bridge & Console WS router
 * for `HarnessSessionDO`.
 */

import {
  A2A_ERROR_CODES,
  A2A_HEADER_EXTENSIONS,
  A2A_HEADER_VERSION,
  A2A_METHODS,
  A2A_WIRE_VERSION,
  EXTENSIONS,
  STREAMING_A2A_METHODS,
  isTerminalTaskState,
  makeA2aError,
  validateStreamResponse,
  type A2aStructuredError,
  type JsonRpcId,
  type RelayCaller,
  type RelayEnvelope,
  type StreamResponse,
  type TaskState,
} from "../../../../../../web/app/src/shared/a2a.ts";
import { validateA2aMethodAndParams } from "../../lib/a2a-validation.ts";
import {
  formatA2aError,
  formatA2aResult,
  formatSseChunk,
  formatSseErrorChunk,
  type A2aBinding,
} from "../../lib/http.ts";
import { logSecure } from "../../security/logger.ts";
import type { ConsoleWsAttachment, Env, HarnessWsAttachment } from "../../types.ts";
import { extractApprovalChallenge } from "./approval.ts";
import type { SessionStore } from "./store.ts";

interface SyncWaiter {
  resolve: (result: {
    result?: unknown;
    error?: A2aStructuredError;
    activatedExtensions?: string[];
  }) => void;
  timer: ReturnType<typeof setTimeout>;
}

const MAX_PENDING_SSE_WRITES = 64;

interface SseStreamHandle {
  writer: WritableStreamDefaultWriter<Uint8Array>;
  binding: A2aBinding;
  rpcId: JsonRpcId;
  keepaliveTimer: ReturnType<typeof setInterval>;
  writeChain: Promise<void>;
  pendingWrites: number;
  lastDeliveredSeq: number;
  closing: boolean;
  closed: boolean;
}

export interface ForwardedA2aRequest {
  binding: A2aBinding;
  rpcId?: JsonRpcId;
  method: string;
  params: Record<string, unknown>;
  streaming: boolean;
  caller: RelayCaller;
  a2aExtensions: string[];
  traceparent?: string;
}

const encoder = new TextEncoder();

export function extractTaskIdFromStreamPayload(payload: StreamResponse): string | null {
  if ("task" in payload && payload.task?.id) return payload.task.id;
  if ("statusUpdate" in payload && payload.statusUpdate?.taskId) return payload.statusUpdate.taskId;
  if ("artifactUpdate" in payload && payload.artifactUpdate?.taskId) {
    return payload.artifactUpdate.taskId;
  }
  if ("message" in payload && payload.message?.taskId) return payload.message.taskId;
  return null;
}

export function extractTaskStateFromStreamPayload(payload: StreamResponse): TaskState | null {
  if ("task" in payload && payload.task?.status?.state) return payload.task.status.state;
  if ("statusUpdate" in payload && payload.statusUpdate?.status?.state) {
    return payload.statusUpdate.status.state;
  }
  return null;
}

export class RelayBridge {
  private readonly env: Env;
  private readonly store: SessionStore;
  private readonly sendFrameToHarness: (ws: WebSocket, envelope: RelayEnvelope) => void;
  private readonly broadcastToConsoles: (event: Record<string, unknown>) => void;
  private readonly scheduleGc: (now: number) => Promise<void>;
  private readonly syncWaiters = new Map<string, SyncWaiter>();
  private readonly sseStreams = new Map<string, SseStreamHandle>();

  constructor(deps: {
    env: Env;
    store: SessionStore;
    sendFrameToHarness: (ws: WebSocket, envelope: RelayEnvelope) => void;
    broadcastToConsoles: (event: Record<string, unknown>) => void;
    scheduleGc: (now: number) => Promise<void>;
  }) {
    this.env = deps.env;
    this.store = deps.store;
    this.sendFrameToHarness = deps.sendFrameToHarness;
    this.broadcastToConsoles = deps.broadcastToConsoles;
    this.scheduleGc = deps.scheduleGc;
  }

  private enqueueSseWrite(streamId: string, chunk: Uint8Array, onError?: () => void): void {
    const handle = this.sseStreams.get(streamId);
    if (!handle || handle.closing || handle.closed) return;
    if (handle.pendingWrites >= MAX_PENDING_SSE_WRITES) {
      onError?.();
      this.closeSseStream(streamId);
      return;
    }
    handle.pendingWrites += 1;
    handle.writeChain = handle.writeChain
      .then(async () => {
        if (handle.closed) return;
        await handle.writer.write(chunk);
      })
      .catch(() => {
        onError?.();
        this.closeSseStream(streamId);
      })
      .finally(() => {
        handle.pendingWrites = Math.max(0, handle.pendingWrites - 1);
      });
  }

  closeSseStream(streamId: string, error?: A2aStructuredError): void {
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
          await handle.writer.write(formatSseErrorChunk(handle.binding, handle.rpcId, error));
        }
        await handle.writer.close();
      })
      .catch(() => {
        handle.closed = true;
        this.sseStreams.delete(streamId);
      });
  }

  async handleForwardedA2a(
    req: ForwardedA2aRequest,
    active: { ws: WebSocket; meta: HarnessWsAttachment } | null,
  ): Promise<Response> {
    const rpcId: JsonRpcId = req.rpcId ?? null;
    if (!active) {
      return formatA2aError(
        req.binding,
        rpcId,
        makeA2aError({
          code: A2A_ERROR_CODES.HARNESS_OFFLINE,
          httpStatus: 503,
          status: "UNAVAILABLE",
          reason: "HARNESS_OFFLINE",
          domain: "animus.wiki",
          message: "Target Animus harness is currently offline.",
        }),
      );
    }

    let bufferedReplay: Array<{ seq: number; payload: StreamResponse }> = [];
    if (req.method === A2A_METHODS.SUBSCRIBE_TO_TASK && typeof req.params.id === "string") {
      bufferedReplay = this.store.getBufferedEventsForTask(req.params.id);
      for (let i = bufferedReplay.length - 1; i >= 0; i--) {
        const st = extractTaskStateFromStreamPayload(bufferedReplay[i]!.payload);
        if (st && isTerminalTaskState(st)) {
          return formatA2aError(
            req.binding,
            rpcId,
            makeA2aError({
              code: A2A_ERROR_CODES.UNSUPPORTED_OPERATION,
              httpStatus: 400,
              status: "FAILED_PRECONDITION",
              reason: "UNSUPPORTED_OPERATION",
              message: `Cannot subscribe to task '${req.params.id}' in terminal state '${st}'.`,
            }),
          );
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

    this.store.insertInflightCall({
      streamId,
      callerKind,
      callerId: req.caller.id,
      a2aMethod: req.method,
      taskId: typeof req.params.id === "string" ? req.params.id : null,
      now,
    });
    await this.scheduleGc(now);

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
          this.store.deleteInflightCall(streamId);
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
        return formatA2aError(req.binding, rpcId, outcome.error);
      }
      return formatA2aResult(req.binding, rpcId, outcome.result, outcome.activatedExtensions);
    }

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
      pendingWrites: 0,
      lastDeliveredSeq: replayedMaxSeq,
      closing: false,
      closed: false,
    });

    for (const ev of bufferedReplay) {
      this.enqueueSseWrite(streamId, formatSseChunk(req.binding, rpcId, ev.payload));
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

  handleHarnessA2aResponse(msg: Record<string, unknown>): void {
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
    this.store.deleteInflightCall(streamId);
    this.broadcastToConsoles({
      type: "a2a.response",
      streamId,
      result: msg.result ?? null,
      error: msg.error ?? null,
    });
  }

  async handleHarnessStreamEvent(
    ws: WebSocket,
    meta: HarnessWsAttachment,
    msg: Record<string, unknown>,
  ): Promise<void> {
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
      this.store.appendStreamEvent(taskId, seq, payload, now);
      this.store.updateInflightCallProgress(streamId, taskId, seq);
      await this.scheduleGc(now);
    }

    const challenge = extractApprovalChallenge(payload);
    if (challenge) {
      const contextId =
        "statusUpdate" in payload ? payload.statusUpdate.contextId : "default-context";
      const expiresAtMs = Date.parse(challenge.expiresAt) || now + 10 * 60 * 1000;
      this.store.savePendingApproval(challenge, contextId, meta.channel, expiresAtMs);
      this.broadcastToConsoles({
        type: "approval.requested",
        harnessId: meta.harnessId,
        challenge,
      });
    }

    const handle = this.sseStreams.get(streamId);
    if (handle && !handle.closing && !handle.closed && (seq === 0 || seq > handle.lastDeliveredSeq)) {
      if (seq > handle.lastDeliveredSeq) {
        handle.lastDeliveredSeq = seq;
      }
      this.enqueueSseWrite(streamId, formatSseChunk(handle.binding, handle.rpcId, payload), () => {
        this.sendFrameToHarness(ws, {
          v: 1,
          type: "a2a.cancel",
          streamId,
          taskId: taskId ?? undefined,
          reason: "sse_client_disconnected",
        });
      });
    }

    this.broadcastToConsoles({
      type: "a2a.stream_event",
      harnessId: meta.harnessId,
      streamId,
      seq,
      taskId,
      payload,
    });
  }

  handleHarnessStreamEnd(meta: HarnessWsAttachment, msg: Record<string, unknown>): void {
    const streamId = typeof msg.streamId === "string" ? msg.streamId : "";
    const error = msg.error as A2aStructuredError | undefined;
    this.closeSseStream(streamId, error);
    this.store.deleteInflightCall(streamId);
    this.broadcastToConsoles({
      type: "a2a.stream_end",
      harnessId: meta.harnessId,
      streamId,
      finalSeq: typeof msg.finalSeq === "number" ? msg.finalSeq : 0,
      error: error ?? null,
    });
  }

  async handleConsoleMessage(
    ws: WebSocket,
    att: ConsoleWsAttachment,
    msg: Record<string, unknown>,
    active: { ws: WebSocket; meta: HarnessWsAttachment } | null,
  ): Promise<void> {
    if (msg.type === "a2a.send") {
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
      const params: Record<string, unknown> =
        msg.params && typeof msg.params === "object" && !Array.isArray(msg.params)
          ? { ...(msg.params as Record<string, unknown>), tenant: active.meta.harnessId }
          : { tenant: active.meta.harnessId };
      const extensions = Array.isArray(msg.extensions)
        ? msg.extensions.filter((e): e is string => typeof e === "string")
        : [EXTENSIONS.GENUI_V1, EXTENSIONS.GUARDED_APPROVAL_V1];

      // Enforce the exact same authoritative A2A validation used by JSON-RPC and HTTP+JSON!
      const validationErr = validateA2aMethodAndParams(
        active.meta.harnessId,
        method,
        params,
        extensions,
        "human",
      );
      if (validationErr) {
        ws.send(
          JSON.stringify({
            type: "console.error",
            code: validationErr.details?.[0]?.reason ?? "INVALID_PARAMS",
            errorCode: validationErr.code,
            message: validationErr.message,
          }),
        );
        return;
      }

      const now = Date.now();
      this.store.insertInflightCall({
        streamId,
        callerKind: "console_ws",
        callerId: att.sub,
        a2aMethod: method,
        taskId: typeof params.id === "string" ? params.id : null,
        now,
      });
      await this.scheduleGc(now);

      this.sendFrameToHarness(active.ws, {
        v: 1,
        type: "a2a.request",
        streamId,
        caller: {
          kind: "human",
          id: att.sub,
          scopes: att.scopes,
          authIat: att.authIat,
        },
        a2aVersion: A2A_WIRE_VERSION,
        a2aExtensions: extensions,
        method,
        params,
        streaming: STREAMING_A2A_METHODS.has(method),
      });
      ws.send(JSON.stringify({ type: "a2a.dispatched", streamId, method }));
      return;
    }

    if (msg.type === "a2a.cancel" && typeof msg.streamId === "string") {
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

  async invokeHarnessSync(params: {
    active: { ws: WebSocket; meta: HarnessWsAttachment };
    caller: RelayCaller;
    method: string;
    requestParams: Record<string, unknown>;
    a2aExtensions: string[];
    traceparent?: string;
    streaming?: boolean;
  }): Promise<{
    streamId: string;
    result?: unknown;
    error?: A2aStructuredError;
    activatedExtensions?: string[];
  }> {
    const streamId = crypto.randomUUID();
    const now = Date.now();
    this.store.insertInflightCall({
      streamId,
      callerKind: params.caller.kind === "harness" ? "a2a_peer" : "http_sync",
      callerId: params.caller.id,
      a2aMethod: params.method,
      taskId: typeof params.requestParams.id === "string" ? params.requestParams.id : null,
      now,
    });
    await this.scheduleGc(now);

    const envelope: RelayEnvelope = {
      v: 1,
      type: "a2a.request",
      streamId,
      traceparent: params.traceparent,
      caller: params.caller,
      a2aVersion: A2A_WIRE_VERSION,
      a2aExtensions: params.a2aExtensions,
      method: params.method,
      params: params.requestParams,
      streaming: Boolean(params.streaming),
    };

    if (params.streaming) {
      this.sendFrameToHarness(params.active.ws, envelope);
      return { streamId };
    }

    const timeoutMs = Math.max(1000, Number(this.env.ANIMUS_SYNC_TIMEOUT_MS || 120_000));
    const waitPromise = new Promise<{
      result?: unknown;
      error?: A2aStructuredError;
      activatedExtensions?: string[];
    }>((resolve) => {
      const timer = setTimeout(() => {
        this.syncWaiters.delete(streamId);
        this.store.deleteInflightCall(streamId);
        resolve({
          error: makeA2aError({
            code: A2A_ERROR_CODES.INTERNAL_ERROR,
            httpStatus: 504,
            status: "DEADLINE_EXCEEDED",
            reason: "DEADLINE_EXCEEDED",
            domain: "animus.wiki",
            message: "Timed out waiting for remote Animus daemon response.",
          }),
        });
      }, timeoutMs);
      this.syncWaiters.set(streamId, { resolve, timer });
    });

    this.sendFrameToHarness(params.active.ws, envelope);
    const outcome = await waitPromise;
    return { streamId, ...outcome };
  }

  failAllInflightOnDisconnect(): void {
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
    this.store.clearAllInflightCalls();
  }
}
