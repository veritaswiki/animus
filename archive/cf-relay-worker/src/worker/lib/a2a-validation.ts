/**
 * Single authoritative A2A v1.0.1 parameter & skill validator.
 *
 * Shared across ALL three ingress transports:
 * - JSON-RPC 2.0 (`POST /a2a/:harnessId`)
 * - HTTP+JSON+SSE (`/a2a/:harnessId/...`)
 * - Console WebSocket (`HarnessSessionDO.handleConsoleMessage`)
 */

import {
  A2A_ERROR_CODES,
  A2A_METHODS,
  ALL_A2A_METHODS,
  EXTENSIONS,
  PUSH_A2A_METHODS,
  makeA2aError,
  validateMessage,
  type A2aStructuredError,
} from "../../../../../web/app/src/shared/a2a.ts";
import { validateSafeExternalUrl } from "../security/ssrf.ts";
import type { PrincipalType } from "../types.ts";

export function parseNonNegativeIntParam(
  raw: unknown,
  paramName: string,
): { ok: true; value: number } | { ok: false; error: A2aStructuredError } {
  let num: number;
  if (typeof raw === "number") {
    num = raw;
  } else if (typeof raw === "string") {
    const trimmed = raw.trim();
    if (!/^\d+$/.test(trimmed)) {
      return {
        ok: false,
        error: makeA2aError({
          code: A2A_ERROR_CODES.INVALID_PARAMS,
          httpStatus: 400,
          status: "INVALID_ARGUMENT",
          reason: "INVALID_PARAMS",
          message: `Parameter '${paramName}' must be a non-negative integer.`,
        }),
      };
    }
    num = Number(trimmed);
  } else {
    return {
      ok: false,
      error: makeA2aError({
        code: A2A_ERROR_CODES.INVALID_PARAMS,
        httpStatus: 400,
        status: "INVALID_ARGUMENT",
        reason: "INVALID_PARAMS",
        message: `Parameter '${paramName}' must be a non-negative integer.`,
      }),
    };
  }

  if (!Number.isSafeInteger(num) || num < 0) {
    return {
      ok: false,
      error: makeA2aError({
        code: A2A_ERROR_CODES.INVALID_PARAMS,
        httpStatus: 400,
        status: "INVALID_ARGUMENT",
        reason: "INVALID_PARAMS",
        message: `Parameter '${paramName}' must be a non-negative integer.`,
      }),
    };
  }
  return { ok: true, value: num };
}

export function parseBooleanQueryParam(
  raw: string,
  paramName: string,
): { ok: true; value: boolean } | { ok: false; error: A2aStructuredError } {
  const lower = raw.trim().toLowerCase();
  if (lower === "true" || lower === "1") {
    return { ok: true, value: true };
  }
  if (lower === "false" || lower === "0") {
    return { ok: true, value: false };
  }
  return {
    ok: false,
    error: makeA2aError({
      code: A2A_ERROR_CODES.INVALID_PARAMS,
      httpStatus: 400,
      status: "INVALID_ARGUMENT",
      reason: "INVALID_PARAMS",
      message: `Query parameter '${paramName}' must be a boolean ('true' or 'false').`,
    }),
  };
}

/**
 * Authoritative requested-skill extraction shared identically across JSON-RPC and HTTP+JSON.
 * Ensures peer-harness ACL skill checks cannot be bypassed by switching wire bindings.
 */
export function extractRequestedSkill(
  params: Record<string, unknown>,
  extensions: string[],
): string | undefined {
  if (extensions.includes(EXTENSIONS.OPS_CONTROL_V1)) {
    return "ops-control";
  }
  if (typeof params.skill === "string" && params.skill.trim().length > 0) {
    return params.skill.trim();
  }
  const meta = params.metadata;
  if (meta && typeof meta === "object" && !Array.isArray(meta)) {
    const metaSkill = (meta as Record<string, unknown>).skill;
    if (typeof metaSkill === "string" && metaSkill.trim().length > 0) {
      return metaSkill.trim();
    }
  }
  return undefined;
}

function validatePushConfigOrReject(
  method: string,
  params: Record<string, unknown>,
): A2aStructuredError | null {
  if (!PUSH_A2A_METHODS.has(method)) return null;

  if (method === A2A_METHODS.CREATE_TASK_PUSH_NOTIFICATION_CONFIG) {
    const rawUrl = typeof params.url === "string" ? params.url : "";
    const ssrf = validateSafeExternalUrl(rawUrl);
    if (!ssrf.ok) {
      return makeA2aError({
        code: A2A_ERROR_CODES.INVALID_PARAMS,
        httpStatus: 400,
        status: "INVALID_ARGUMENT",
        reason: "SSRF_BLOCKED",
        domain: "animus.wiki",
        message: ssrf.reason ?? "Unsafe webhook URL rejected by SSRF guard",
      });
    }
  }

  return makeA2aError({
    code: A2A_ERROR_CODES.PUSH_NOTIFICATION_NOT_SUPPORTED,
    httpStatus: 400,
    status: "FAILED_PRECONDITION",
    reason: "PUSH_NOTIFICATION_NOT_SUPPORTED",
    message: "Push notifications are disabled on this Animus Relay Hub.",
  });
}

/**
 * Validates A2A v1.0.1 method existence, tenant binding, human-only extensions,
 * push-config SSRF rules, message/part structure, and integer parameters (`historyLength`, `pageSize`).
 */
export function validateA2aMethodAndParams(
  harnessId: string,
  method: string,
  params: Record<string, unknown>,
  extensions: string[],
  callerKind: PrincipalType,
): A2aStructuredError | null {
  if (!ALL_A2A_METHODS.has(method)) {
    return makeA2aError({
      code: A2A_ERROR_CODES.METHOD_NOT_FOUND,
      httpStatus: 404,
      status: "NOT_FOUND",
      reason: "METHOD_NOT_FOUND",
      message: `Unknown A2A v1.0.1 method '${method}'. Use PascalCase methods (e.g. SendMessage, SendStreamingMessage, GetTask, ListTasks, CancelTask, SubscribeToTask, GetExtendedAgentCard).`,
    });
  }

  if (typeof params.tenant === "string" && params.tenant.length > 0 && params.tenant !== harnessId) {
    return makeA2aError({
      code: A2A_ERROR_CODES.INVALID_PARAMS,
      httpStatus: 400,
      status: "INVALID_ARGUMENT",
      reason: "TENANT_MISMATCH",
      domain: "animus.wiki",
      message: `Request tenant '${params.tenant}' does not match target harness '${harnessId}'.`,
    });
  }

  if (extensions.includes(EXTENSIONS.OPS_CONTROL_V1) && callerKind !== "human") {
    return makeA2aError({
      code: A2A_ERROR_CODES.APPROVAL_REQUIRED,
      httpStatus: 403,
      status: "PERMISSION_DENIED",
      reason: "APPROVAL_REQUIRED",
      domain: "animus.wiki",
      message: "ops-control/v1 extension may only be invoked by an authenticated human operator.",
    });
  }

  const pushErr = validatePushConfigOrReject(method, params);
  if (pushErr) return pushErr;

  if (method === A2A_METHODS.SEND_MESSAGE || method === A2A_METHODS.SEND_STREAMING_MESSAGE) {
    const msgErr = validateMessage(params.message);
    if (msgErr) {
      return makeA2aError({
        code: A2A_ERROR_CODES.INVALID_PARAMS,
        httpStatus: 400,
        status: "INVALID_ARGUMENT",
        reason: "INVALID_MESSAGE",
        message: msgErr,
      });
    }
    const cfg = params.configuration as Record<string, unknown> | undefined;
    if (cfg && typeof cfg === "object" && !Array.isArray(cfg)) {
      if (cfg.historyLength !== undefined) {
        const hl = parseNonNegativeIntParam(cfg.historyLength, "configuration.historyLength");
        if (!hl.ok) return hl.error;
      }
      if (cfg.taskPushNotificationConfig && typeof cfg.taskPushNotificationConfig === "object") {
        const pushCfg = cfg.taskPushNotificationConfig as Record<string, unknown>;
        const ssrf = validateSafeExternalUrl(String(pushCfg.url ?? ""));
        if (!ssrf.ok) {
          return makeA2aError({
            code: A2A_ERROR_CODES.INVALID_PARAMS,
            httpStatus: 400,
            status: "INVALID_ARGUMENT",
            reason: "SSRF_BLOCKED",
            domain: "animus.wiki",
            message: ssrf.reason ?? "Unsafe inline push notification URL rejected",
          });
        }
        return makeA2aError({
          code: A2A_ERROR_CODES.PUSH_NOTIFICATION_NOT_SUPPORTED,
          httpStatus: 400,
          status: "FAILED_PRECONDITION",
          reason: "PUSH_NOTIFICATION_NOT_SUPPORTED",
          message: "Inline taskPushNotificationConfig is not supported while pushNotifications=false.",
        });
      }
    }
  }

  if (
    (method === A2A_METHODS.GET_TASK ||
      method === A2A_METHODS.CANCEL_TASK ||
      method === A2A_METHODS.SUBSCRIBE_TO_TASK) &&
    (typeof params.id !== "string" || params.id.trim().length === 0)
  ) {
    return makeA2aError({
      code: A2A_ERROR_CODES.INVALID_PARAMS,
      httpStatus: 400,
      status: "INVALID_ARGUMENT",
      reason: "INVALID_PARAMS",
      message: `${method} requires non-empty string 'id'.`,
    });
  }

  if (method === A2A_METHODS.GET_TASK || method === A2A_METHODS.LIST_TASKS) {
    if (params.historyLength !== undefined) {
      const hl = parseNonNegativeIntParam(params.historyLength, "historyLength");
      if (!hl.ok) return hl.error;
      params.historyLength = hl.value;
    }
  }

  if (method === A2A_METHODS.LIST_TASKS && params.pageSize !== undefined) {
    const ps = parseNonNegativeIntParam(params.pageSize, "pageSize");
    if (!ps.ok) return ps.error;
    params.pageSize = ps.value;
  }

  return null;
}
