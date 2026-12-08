/**
 * Guarded Approval challenge detection, fail-closed EdDSA attestation signing,
 * and A2A `SendStreamingMessage` task resumption for `HarnessSessionDO`.
 */

import {
  A2A_ERROR_CODES,
  A2A_METHODS,
  A2A_WIRE_VERSION,
  EXTENSIONS,
  makeA2aError,
  type ApprovalChallenge,
  type RelayCaller,
  type RelayEnvelope,
  type StreamResponse,
} from "../../../../../../web/app/src/shared/a2a.ts";
import { jsonResponse } from "../../lib/http.ts";
import { resolveHubSigner } from "../../security/crypto.ts";
import type { Env, HarnessWsAttachment } from "../../types.ts";
import type { SessionStore } from "./store.ts";

export const STABLE_APPROVAL_FRESH_SEC = 15 * 60;

export function extractApprovalChallenge(payload: StreamResponse): ApprovalChallenge | null {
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

export interface ApprovalDecisionContext {
  env: Env;
  store: SessionStore;
  registryStub: DurableObjectStub;
  activeHarness: { ws: WebSocket; meta: HarnessWsAttachment } | null;
  sendFrameToHarness: (ws: WebSocket, envelope: RelayEnvelope) => void;
  broadcastToConsoles: (event: Record<string, unknown>) => void;
  scheduleGc: (now: number) => Promise<void>;
}

export async function decideGuardedApproval(
  approvalId: string,
  body: {
    decision?: "approve" | "reject";
    reason?: string;
    caller: RelayCaller;
  },
  ctx: ApprovalDecisionContext,
): Promise<Response> {
  if (body.decision !== "approve" && body.decision !== "reject") {
    return jsonResponse(
      {
        error: makeA2aError({
          code: A2A_ERROR_CODES.INVALID_PARAMS,
          httpStatus: 400,
          status: "INVALID_ARGUMENT",
          reason: "INVALID_PARAMS",
          domain: "animus.wiki",
          message: "decision must be 'approve' or 'reject'",
        }),
      },
      400,
    );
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

  const row = ctx.store.getApproval(approvalId);
  if (!row) {
    return jsonResponse(
      {
        error: makeA2aError({
          code: A2A_ERROR_CODES.TASK_NOT_FOUND,
          httpStatus: 404,
          status: "NOT_FOUND",
          reason: "APPROVAL_NOT_FOUND",
          domain: "animus.wiki",
          message: "Approval challenge not found",
        }),
      },
      404,
    );
  }

  const now = Date.now();
  if (row.status !== "pending") {
    return jsonResponse(
      {
        error: makeA2aError({
          code: A2A_ERROR_CODES.UNSUPPORTED_OPERATION,
          httpStatus: 409,
          status: "FAILED_PRECONDITION",
          reason: "APPROVAL_ALREADY_FINALIZED",
          domain: "animus.wiki",
          message: `Approval '${approvalId}' already finalized with status '${row.status}'`,
        }),
      },
      409,
    );
  }

  if (row.expiresAt <= now) {
    ctx.store.markApprovalExpired(approvalId);
    return jsonResponse(
      {
        error: makeA2aError({
          code: A2A_ERROR_CODES.UNSUPPORTED_OPERATION,
          httpStatus: 410,
          status: "FAILED_PRECONDITION",
          reason: "APPROVAL_EXPIRED",
          domain: "animus.wiki",
          message: "Approval challenge expired",
        }),
      },
      410,
    );
  }

  const nowSec = Math.floor(now / 1000);
  if (
    row.channel === "stable" &&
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

  if (!ctx.activeHarness) {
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

  const hubSigner = await resolveHubSigner(ctx.env);
  if (!hubSigner) {
    return jsonResponse(
      {
        error: makeA2aError({
          code: A2A_ERROR_CODES.INTERNAL_ERROR,
          httpStatus: 503,
          status: "UNAVAILABLE",
          reason: "HUB_SIGNING_KEY_UNCONFIGURED",
          domain: "animus.wiki",
          message:
            "Hub Ed25519 PKCS#8 signing key (ANIMUS_HUB_SIGNING_KEY_PKCS8) is not configured (fail-closed)",
        }),
      },
      503,
    );
  }

  const issuedAt = new Date(now).toISOString();
  const expiresAtIso = new Date(row.expiresAt).toISOString();
  const attestation = await hubSigner.signApprovalAttestation({
    approvalId,
    taskId: row.taskId,
    diffSha256: row.diffSha256,
    decision: body.decision,
    approverSub: body.caller.id,
    nonce: row.nonce,
    issuedAt,
    expiresAt: expiresAtIso,
  });

  const nextStatus = body.decision === "approve" ? "approved" : "rejected";
  ctx.store.finalizeApproval(approvalId, nextStatus, body.caller.id, now);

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
      tenant: ctx.activeHarness.meta.harnessId,
      message: {
        messageId: crypto.randomUUID(),
        contextId: row.contextId,
        taskId: row.taskId,
        role: "ROLE_USER",
        extensions: [EXTENSIONS.GUARDED_APPROVAL_V1],
        parts: [
          {
            data: {
              approvalId,
              decision: body.decision,
              diffSha256: row.diffSha256,
              nonce: row.nonce,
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

  ctx.store.insertInflightCall({
    streamId,
    callerKind: "console_ws",
    callerId: body.caller.id,
    a2aMethod: A2A_METHODS.SEND_STREAMING_MESSAGE,
    taskId: row.taskId,
    now,
  });
  await ctx.scheduleGc(now);
  ctx.sendFrameToHarness(ctx.activeHarness.ws, a2aReq);

  ctx.broadcastToConsoles({
    type: "approval.decided",
    approvalId,
    taskId: row.taskId,
    decision: body.decision,
    decidedBy: body.caller.id,
    decidedAt: now,
    streamId,
  });

  await ctx.registryStub.fetch("https://registry.internal/internal/audit", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      actorType: "human",
      actorId: body.caller.id,
      action: `approval.${body.decision}`,
      targetHarnessId: ctx.activeHarness.meta.harnessId,
      channel: row.channel,
      outcome: "allow",
      detail: { approvalId, taskId: row.taskId, diffSha256: row.diffSha256 },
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
