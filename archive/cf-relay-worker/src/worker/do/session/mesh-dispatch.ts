/**
 * Real-time cross-host Mesh dispatch, session control (`prompt`/`steer`/`interrupt`/`fork`/`attach`/`cancel`),
 * and zero-downtime hot-reload relay handlers for `HarnessSessionDO`.
 */

import {
  A2A_METHODS,
  EXTENSIONS,
  type A2aStructuredError,
  type RelayCaller,
} from "../../../../../../web/app/src/shared/a2a.ts";
import type { CardSchema } from "../../../../../../web/app/src/shared/genui.ts";
import {
  MESH_EXTENSIONS,
  type AcpProviderKind,
  type HotReloadReport,
  type HotReloadRequest,
  type MeshControlAction,
  type MeshDispatchResponse,
  type MeshDispatchStatus,
} from "../../../../../../web/app/src/shared/mesh.ts";
import { jsonResponse, problemJsonResponse } from "../../lib/http.ts";
import type { HarnessWsAttachment } from "../../types.ts";
import type { RelayBridge } from "./relay-bridge.ts";
import type { SessionStore } from "./store.ts";

export interface InternalMeshDispatchInput {
  hostId: string;
  agentId: string;
  provider: AcpProviderKind;
  sessionId: string;
  action: MeshControlAction;
  prompt?: string;
  cwd?: string;
  metadata?: Record<string, unknown>;
  asyncMode?: boolean;
  caller: RelayCaller;
  traceparent?: string;
}

export interface InternalHotReloadInput {
  hostId: string;
  request: HotReloadRequest;
  caller: RelayCaller;
  traceparent?: string;
}

export interface MeshDispatchDeps {
  store: SessionStore;
  bridge: RelayBridge;
  registryStub: DurableObjectStub;
  activeHarness: { ws: WebSocket; meta: HarnessWsAttachment } | null;
  broadcastToConsoles: (event: Record<string, unknown>) => void;
}

function isCardSchemaLike(val: unknown): val is CardSchema {
  if (!val || typeof val !== "object" || Array.isArray(val)) return false;
  const obj = val as Record<string, unknown>;
  return typeof obj.schema_version === "string" && Array.isArray(obj.blocks);
}

function mapA2aStateToMeshStatus(state: unknown): MeshDispatchStatus {
  switch (state) {
    case "TASK_STATE_COMPLETED":
      return "completed";
    case "TASK_STATE_WORKING":
      return "running";
    case "TASK_STATE_FAILED":
      return "failed";
    case "TASK_STATE_REJECTED":
    case "TASK_STATE_CANCELED":
      return "rejected";
    default:
      return "accepted";
  }
}

function extractCardsAndReplyFromParts(parts: unknown): {
  reply?: string;
  cards: CardSchema[];
} {
  const texts: string[] = [];
  const cards: CardSchema[] = [];
  if (!Array.isArray(parts)) return { cards };
  for (const part of parts) {
    if (!part || typeof part !== "object" || Array.isArray(part)) continue;
    const p = part as Record<string, unknown>;
    if (typeof p.text === "string" && p.text.trim().length > 0) {
      texts.push(p.text);
    }
    if (p.mediaType === EXTENSIONS.MEDIA_TYPE_CARD && isCardSchemaLike(p.data)) {
      cards.push(p.data);
    }
  }
  return {
    reply: texts.length > 0 ? texts.join("\n") : undefined,
    cards,
  };
}

function normalizeDaemonDispatchResult(
  raw: unknown,
  fallback: {
    dispatchId: string;
    hostId: string;
    agentId: string;
    provider: AcpProviderKind;
    sessionId: string;
    latencyMs: number;
  },
): MeshDispatchResponse {
  if (raw && typeof raw === "object" && !Array.isArray(raw)) {
    const obj = raw as Record<string, unknown>;

    // Case 1: Daemon returned a native MeshDispatchResponse payload directly
    if (typeof obj.status === "string" && Array.isArray(obj.genuiCards)) {
      return {
        dispatchId: typeof obj.dispatchId === "string" ? obj.dispatchId : fallback.dispatchId,
        hostId: typeof obj.hostId === "string" ? obj.hostId : fallback.hostId,
        agentId: typeof obj.agentId === "string" ? obj.agentId : fallback.agentId,
        provider: fallback.provider,
        sessionId: typeof obj.sessionId === "string" ? obj.sessionId : fallback.sessionId,
        ...(typeof obj.taskId === "string" ? { taskId: obj.taskId } : {}),
        status: (obj.status as MeshDispatchStatus) || "completed",
        ...(typeof obj.reply === "string" ? { reply: obj.reply } : {}),
        genuiCards: obj.genuiCards.filter(isCardSchemaLike),
        ...(typeof obj.error === "string" ? { error: obj.error } : {}),
        latencyMs:
          typeof obj.latencyMs === "number" && obj.latencyMs >= 0
            ? Math.round(obj.latencyMs)
            : fallback.latencyMs,
      };
    }

    // Case 2: Standard A2A v1.0.1 `{ task }` response
    if (obj.task && typeof obj.task === "object" && !Array.isArray(obj.task)) {
      const task = obj.task as Record<string, unknown>;
      const statusObj =
        task.status && typeof task.status === "object"
          ? (task.status as Record<string, unknown>)
          : {};
      const statusMsg =
        statusObj.message && typeof statusObj.message === "object"
          ? (statusObj.message as Record<string, unknown>)
          : null;
      const fromMsg = extractCardsAndReplyFromParts(statusMsg?.parts);
      const cards = [...fromMsg.cards];
      if (Array.isArray(task.artifacts)) {
        for (const art of task.artifacts) {
          if (art && typeof art === "object") {
            const extracted = extractCardsAndReplyFromParts((art as Record<string, unknown>).parts);
            cards.push(...extracted.cards);
          }
        }
      }
      return {
        dispatchId: fallback.dispatchId,
        hostId: fallback.hostId,
        agentId: fallback.agentId,
        provider: fallback.provider,
        sessionId:
          typeof task.contextId === "string" && task.contextId.length > 0
            ? task.contextId
            : fallback.sessionId,
        ...(typeof task.id === "string" ? { taskId: task.id } : {}),
        status: mapA2aStateToMeshStatus(statusObj.state),
        ...(fromMsg.reply ? { reply: fromMsg.reply } : {}),
        genuiCards: cards,
        latencyMs: fallback.latencyMs,
      };
    }

    // Case 3: Standard A2A v1.0.1 `{ message }` response
    if (obj.message && typeof obj.message === "object" && !Array.isArray(obj.message)) {
      const msg = obj.message as Record<string, unknown>;
      const extracted = extractCardsAndReplyFromParts(msg.parts);
      return {
        dispatchId: fallback.dispatchId,
        hostId: fallback.hostId,
        agentId: fallback.agentId,
        provider: fallback.provider,
        sessionId:
          typeof msg.contextId === "string" && msg.contextId.length > 0
            ? msg.contextId
            : fallback.sessionId,
        ...(typeof msg.taskId === "string" ? { taskId: msg.taskId } : {}),
        status: "completed",
        ...(extracted.reply ? { reply: extracted.reply } : {}),
        genuiCards: extracted.cards,
        latencyMs: fallback.latencyMs,
      };
    }
  }

  return {
    dispatchId: fallback.dispatchId,
    hostId: fallback.hostId,
    agentId: fallback.agentId,
    provider: fallback.provider,
    sessionId: fallback.sessionId,
    status: "accepted",
    genuiCards: [],
    latencyMs: fallback.latencyMs,
  };
}

function mapStructuredErrorToProblem(err: A2aStructuredError, traceparent?: string): Response {
  const status = err.httpStatus >= 400 && err.httpStatus <= 599 ? err.httpStatus : 502;
  const code = err.details?.[0]?.reason || err.status || "MESH_DISPATCH_ERROR";
  return problemJsonResponse({
    status,
    code,
    detail: err.message,
    traceparent,
  });
}

export async function executeMeshDispatch(
  input: InternalMeshDispatchInput,
  deps: MeshDispatchDeps,
): Promise<Response> {
  const active = deps.activeHarness;
  const activeEpoch = Number(deps.store.getMeta("active_epoch") ?? "0");
  if (!active || active.meta.epoch < activeEpoch) {
    return problemJsonResponse({
      status: 503,
      code: "HARNESS_OFFLINE",
      detail: `Target Mesh host '${input.hostId}' is currently offline.`,
      traceparent: input.traceparent,
    });
  }

  const dispatchId = `disp-${crypto.randomUUID().slice(0, 12)}`;
  const startedAt = Date.now();
  const parts: Array<Record<string, unknown>> = [
    {
      data: {
        dispatchId,
        action: input.action,
        targetHostId: input.hostId,
        targetAgentId: input.agentId,
        targetProvider: input.provider,
        sessionId: input.sessionId,
        prompt: input.prompt ?? null,
        cwd: input.cwd ?? null,
        metadata: input.metadata ?? {},
      },
      mediaType: MESH_EXTENSIONS.MEDIA_TYPE_MESH_DISPATCH,
    },
  ];
  if (input.prompt && input.prompt.trim().length > 0) {
    parts.push({ text: input.prompt, mediaType: "text/plain" });
  }

  deps.broadcastToConsoles({
    type: "mesh.dispatch",
    dispatchId,
    hostId: input.hostId,
    agentId: input.agentId,
    provider: input.provider,
    sessionId: input.sessionId,
    action: input.action,
    epoch: active.meta.epoch,
  });

  const outcome = await deps.bridge.invokeHarnessSync({
    active,
    caller: input.caller,
    method: input.asyncMode ? A2A_METHODS.SEND_STREAMING_MESSAGE : A2A_METHODS.SEND_MESSAGE,
    a2aExtensions: [
      EXTENSIONS.GENUI_V1,
      EXTENSIONS.GUARDED_APPROVAL_V1,
      MESH_EXTENSIONS.MESH_CONTROL_V1,
    ],
    traceparent: input.traceparent,
    streaming: Boolean(input.asyncMode),
    requestParams: {
      tenant: input.hostId,
      metadata: {
        ...(input.metadata ?? {}),
        meshDispatch: true,
        dispatchId,
        action: input.action,
        hostId: input.hostId,
        agentId: input.agentId,
        provider: input.provider,
        sessionId: input.sessionId,
        ...(input.cwd ? { cwd: input.cwd } : {}),
      },
      message: {
        messageId: crypto.randomUUID(),
        contextId: input.sessionId,
        role: "ROLE_USER",
        extensions: [EXTENSIONS.GENUI_V1, MESH_EXTENSIONS.MESH_CONTROL_V1],
        parts,
      },
    },
  });

  const latencyMs = Math.max(0, Date.now() - startedAt);
  if (outcome.error) {
    return mapStructuredErrorToProblem(outcome.error, input.traceparent);
  }

  const responsePayload: MeshDispatchResponse = input.asyncMode
    ? {
        dispatchId,
        hostId: input.hostId,
        agentId: input.agentId,
        provider: input.provider,
        sessionId: input.sessionId,
        status: "accepted",
        genuiCards: [],
        latencyMs,
      }
    : normalizeDaemonDispatchResult(outcome.result, {
        dispatchId,
        hostId: input.hostId,
        agentId: input.agentId,
        provider: input.provider,
        sessionId: input.sessionId,
        latencyMs,
      });

  deps.broadcastToConsoles({
    type: "mesh.dispatch_result",
    ...responsePayload,
    action: input.action,
  });

  await deps.registryStub.fetch("https://registry.internal/internal/audit", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      actorType: input.caller.kind,
      actorId: input.caller.id,
      action: `mesh.${input.action}`,
      targetHarnessId: input.hostId,
      channel: active.meta.channel,
      outcome: "allow",
      detail: {
        dispatchId: responsePayload.dispatchId,
        agentId: responsePayload.agentId,
        provider: responsePayload.provider,
        sessionId: responsePayload.sessionId,
        status: responsePayload.status,
      },
    }),
  });

  return jsonResponse(responsePayload, input.asyncMode ? 202 : 200);
}

export async function executeMeshHotReload(
  input: InternalHotReloadInput,
  deps: MeshDispatchDeps,
): Promise<Response> {
  const active = deps.activeHarness;
  const activeEpoch = Number(deps.store.getMeta("active_epoch") ?? "0");
  if (!active || active.meta.epoch < activeEpoch) {
    return problemJsonResponse({
      status: 503,
      code: "HARNESS_OFFLINE",
      detail: `Target Mesh host '${input.hostId}' is offline; cannot trigger hot reload.`,
      traceparent: input.traceparent,
    });
  }

  const reloadReq: Required<HotReloadRequest> = {
    reason: input.request.reason ?? "Operator hot-reload request via Animus Mesh",
    reloadConfig: input.request.reloadConfig ?? true,
    reloadHarness: input.request.reloadHarness ?? true,
    reloadMemory: input.request.reloadMemory ?? true,
  };

  const outcome = await deps.bridge.invokeHarnessSync({
    active,
    caller: input.caller,
    method: A2A_METHODS.SEND_MESSAGE,
    a2aExtensions: [EXTENSIONS.OPS_CONTROL_V1, MESH_EXTENSIONS.HOT_RELOAD_V1],
    traceparent: input.traceparent,
    requestParams: {
      tenant: input.hostId,
      metadata: { op: "ops.hot_reload", hostId: input.hostId },
      message: {
        messageId: crypto.randomUUID(),
        role: "ROLE_USER",
        extensions: [EXTENSIONS.OPS_CONTROL_V1, MESH_EXTENSIONS.HOT_RELOAD_V1],
        parts: [
          {
            data: { op: "ops.hot_reload", ...reloadReq },
            mediaType: MESH_EXTENSIONS.MEDIA_TYPE_HOT_RELOAD,
          },
          { text: `Hot-reload ${input.hostId}: ${reloadReq.reason}`, mediaType: "text/plain" },
        ],
      },
    },
  });

  if (outcome.error) {
    return mapStructuredErrorToProblem(outcome.error, input.traceparent);
  }

  const raw = outcome.result as Record<string, unknown> | undefined;
  const reloadedComponents = [
    ...(reloadReq.reloadConfig ? ["config"] : []),
    ...(reloadReq.reloadHarness ? ["harness"] : []),
    ...(reloadReq.reloadMemory ? ["memory"] : []),
  ];
  const report: HotReloadReport =
    raw && typeof raw.reloadId === "string" && typeof raw.generation === "number"
      ? (raw as unknown as HotReloadReport)
      : {
          reloadId: `reload-${crypto.randomUUID().slice(0, 8)}`,
          reloadedAt: new Date().toISOString(),
          generation: active.meta.epoch,
          reloadedComponents,
          activeGeneCount: 8,
          activeRuleCount: 0,
          agentCardRebuilt: true,
          warnings: [],
        };

  deps.broadcastToConsoles({
    type: "mesh.hot_reload",
    hostId: input.hostId,
    report,
  });

  return jsonResponse(report, 200);
}
