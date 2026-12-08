/**
 * Google A2A v1.0.1 Worker ingress routes:
 * - `GET /a2a/:harnessId/.well-known/agent-card.json`
 * - `POST /a2a/:harnessId` (JSON-RPC 2.0 binding)
 * - `/a2a/:harnessId/...` (HTTP+JSON+SSE binding)
 *
 * Both bindings share a single authoritative `dispatchA2aRequest()` pipeline,
 * eliminating skill extraction and parameter validation drift.
 */

import {
  A2A_ERROR_CODES,
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_METHODS,
  A2A_WIRE_VERSION,
  ALL_A2A_METHODS,
  JSON_RPC_VERSION,
  STREAMING_A2A_METHODS,
  formatHttpA2aErrorResponse,
  formatJsonRpcErrorResponse,
  makeA2aError,
  parseA2aExtensionsHeader,
  validateA2aVersionHeader,
  type A2aStructuredError,
  type JsonRpcId,
  type JsonRpcRequest,
} from "../../../../../web/app/src/shared/a2a.ts";
import {
  extractRequestedSkill,
  parseBooleanQueryParam,
  parseNonNegativeIntParam,
  validateA2aMethodAndParams,
} from "../lib/a2a-validation.ts";
import {
  fetchHarnessRecord,
  formatA2aError,
  getHarnessSession,
  getRegistry,
  respondWithEtag,
  toRelayCaller,
  type A2aBinding,
} from "../lib/http.ts";
import { verifyCloudflareAccessRequest } from "../security/access.ts";
import { verifyHarnessPeerJwt } from "../security/crypto.ts";
import type { AuthPrincipal, Env } from "../types.ts";

/**
 * Authenticates an incoming A2A request targeting `:harnessId`:
 * 1) Peer Harness short-lived Ed25519 Bearer JWT (`b256` + `jti` anti-replay + ACL)
 * 2) Human Cloudflare Zero Trust Access JWT (`Cf-Access-Jwt-Assertion` / `CF_Authorization`)
 */
export async function authenticateA2aCaller(
  request: Request,
  env: Env,
  targetHarnessId: string,
  rawBodyBytes: Uint8Array,
  requestedSkill?: string,
): Promise<{ ok: true; principal: AuthPrincipal } | { ok: false; error: A2aStructuredError }> {
  const authHeader = request.headers.get("authorization")?.trim() ?? "";
  if (authHeader.toLowerCase().startsWith("bearer ")) {
    const token = authHeader.slice(7).trim();
    const url = new URL(request.url);
    const expectedAudience = `${url.origin}/a2a/${targetHarnessId}`;
    const peerResult = await verifyHarnessPeerJwt(
      token,
      expectedAudience,
      rawBodyBytes,
      async (callerId) => {
        const rec = await fetchHarnessRecord(env, callerId);
        if (!rec) return null;
        return {
          ed25519PubkeyB64: rec.ed25519PubkeyB64,
          keyId: rec.keyId,
          revoked: rec.revokedAt !== null,
        };
      },
    );
    if (!peerResult.ok) {
      return {
        ok: false,
        error: makeA2aError({
          code: A2A_ERROR_CODES.INVALID_REQUEST,
          httpStatus: 401,
          status: "UNAUTHENTICATED",
          reason: "INVALID_HARNESS_JWT",
          domain: "animus.wiki",
          message: peerResult.reason,
        }),
      };
    }

    const aclRes = await getRegistry(env).fetch("https://registry.internal/internal/acl/check", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        callerHarnessId: peerResult.claims.callerHarnessId,
        targetHarnessId,
        requestedSkill,
        jti: peerResult.claims.jti,
        expSec: peerResult.claims.exp,
      }),
    });
    if (!aclRes.ok) {
      const aclBody = (await aclRes.json().catch(() => ({}))) as { reason?: string };
      const isReplay = aclRes.status === 401;
      return {
        ok: false,
        error: makeA2aError({
          code: isReplay ? A2A_ERROR_CODES.INVALID_REQUEST : A2A_ERROR_CODES.APPROVAL_REQUIRED,
          httpStatus: isReplay ? 401 : 403,
          status: isReplay ? "UNAUTHENTICATED" : "PERMISSION_DENIED",
          reason: isReplay ? "REPLAY_DETECTED" : "ACL_DENIED",
          domain: "animus.wiki",
          message: aclBody.reason || "Cross-harness A2A invocation denied by ACL.",
        }),
      };
    }

    return {
      ok: true,
      principal: {
        type: "harness",
        id: peerResult.claims.callerHarnessId,
        scopes: ["a2a:invoke"],
        authIat: peerResult.claims.iat,
        jti: peerResult.claims.jti,
      },
    };
  }

  const access = await verifyCloudflareAccessRequest(request, env, { requireHuman: false });
  if (!access.ok) {
    return {
      ok: false,
      error: makeA2aError({
        code:
          access.status === 403
            ? A2A_ERROR_CODES.APPROVAL_REQUIRED
            : A2A_ERROR_CODES.INVALID_REQUEST,
        httpStatus: access.status,
        status: access.status === 403 ? "PERMISSION_DENIED" : "UNAUTHENTICATED",
        reason: "UNAUTHENTICATED",
        domain: "animus.wiki",
        message: access.reason,
      }),
    };
  }
  return { ok: true, principal: access.principal };
}

/**
 * Unified A2A v1.0.1 dispatch pipeline shared by JSON-RPC and HTTP+JSON bindings.
 */
async function dispatchA2aRequest(input: {
  request: Request;
  env: Env;
  binding: A2aBinding;
  rpcId: JsonRpcId;
  harnessId: string;
  method: string;
  params: Record<string, unknown>;
  rawBody: Uint8Array;
}): Promise<Response> {
  const { request, env, binding, rpcId, harnessId, method, params, rawBody } = input;
  const extensions = parseA2aExtensionsHeader(request);
  const requestedSkill = extractRequestedSkill(params, extensions);

  const auth = await authenticateA2aCaller(request, env, harnessId, rawBody, requestedSkill);
  if (!auth.ok) {
    return formatA2aError(binding, rpcId, auth.error);
  }

  const normalizedParams: Record<string, unknown> = {
    ...params,
    tenant: (params.tenant as string | undefined) ?? harnessId,
  };
  const paramErr = validateA2aMethodAndParams(
    harnessId,
    method,
    normalizedParams,
    extensions,
    auth.principal.type,
  );
  if (paramErr) {
    return formatA2aError(binding, rpcId, paramErr);
  }

  return getHarnessSession(env, harnessId).fetch("https://session.internal/internal/a2a", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      binding,
      rpcId,
      method,
      params: normalizedParams,
      streaming: STREAMING_A2A_METHODS.has(method),
      caller: toRelayCaller(auth.principal),
      a2aExtensions: extensions,
      traceparent: request.headers.get("traceparent") ?? undefined,
    }),
  });
}

export async function handlePerHarnessAgentCard(
  request: Request,
  env: Env,
  harnessId: string,
): Promise<Response> {
  const auth = await authenticateA2aCaller(request, env, harnessId, new Uint8Array(0));
  if (!auth.ok) {
    return formatHttpA2aErrorResponse(auth.error);
  }
  const rec = await fetchHarnessRecord(env, harnessId);
  if (!rec || !rec.agentCardJson) {
    return formatHttpA2aErrorResponse(
      makeA2aError({
        code: A2A_ERROR_CODES.HARNESS_OFFLINE,
        httpStatus: 404,
        status: "NOT_FOUND",
        reason: "AGENT_CARD_NOT_FOUND",
        domain: "animus.wiki",
        message: `No signed AgentCard registered for harness '${harnessId}'.`,
      }),
    );
  }
  return respondWithEtag(request, rec.agentCardJson, {
    etag: rec.cardEtag,
    contentType: `${A2A_MEDIA_TYPE}; charset=utf-8`,
    cacheControl: "private, max-age=60",
    extraHeaders: { [A2A_HEADER_VERSION]: A2A_WIRE_VERSION },
  });
}

export async function handleJsonRpcA2a(
  request: Request,
  env: Env,
  harnessId: string,
): Promise<Response> {
  const versionErr = validateA2aVersionHeader(request);
  const rawBody = new Uint8Array(await request.arrayBuffer());
  const bodyText = new TextDecoder().decode(rawBody);

  let rpc: JsonRpcRequest;
  try {
    rpc = JSON.parse(bodyText) as JsonRpcRequest;
  } catch {
    return formatJsonRpcErrorResponse(
      null,
      makeA2aError({
        code: A2A_ERROR_CODES.JSON_PARSE_ERROR,
        httpStatus: 400,
        status: "INVALID_ARGUMENT",
        reason: "JSON_PARSE_ERROR",
        message: "Malformed JSON-RPC 2.0 request body.",
      }),
    );
  }

  const rpcId: JsonRpcId =
    typeof rpc.id === "string" || typeof rpc.id === "number" || rpc.id === null ? rpc.id : null;

  if (versionErr) {
    return formatJsonRpcErrorResponse(rpcId, versionErr);
  }

  if (rpc.jsonrpc !== JSON_RPC_VERSION || typeof rpc.method !== "string") {
    return formatJsonRpcErrorResponse(
      rpcId,
      makeA2aError({
        code: A2A_ERROR_CODES.INVALID_REQUEST,
        httpStatus: 400,
        status: "INVALID_ARGUMENT",
        reason: "INVALID_REQUEST",
        message: "Expected valid JSON-RPC 2.0 request with 'jsonrpc': '2.0' and 'method'.",
      }),
    );
  }

  if (!ALL_A2A_METHODS.has(rpc.method)) {
    return formatJsonRpcErrorResponse(
      rpcId,
      makeA2aError({
        code: A2A_ERROR_CODES.METHOD_NOT_FOUND,
        httpStatus: 404,
        status: "NOT_FOUND",
        reason: "METHOD_NOT_FOUND",
        message: `Unknown A2A v1.0.1 method '${rpc.method}'. Use PascalCase methods (e.g. SendMessage, SendStreamingMessage, GetTask, ListTasks, CancelTask, SubscribeToTask, GetExtendedAgentCard).`,
      }),
    );
  }

  const params =
    rpc.params && typeof rpc.params === "object" && !Array.isArray(rpc.params) ? rpc.params : {};

  return dispatchA2aRequest({
    request,
    env,
    binding: "jsonrpc",
    rpcId,
    harnessId,
    method: rpc.method,
    params,
    rawBody,
  });
}

export async function handleHttpRestA2a(
  request: Request,
  env: Env,
  harnessId: string,
  subPath: string,
): Promise<Response> {
  const versionErr = validateA2aVersionHeader(request);
  if (versionErr) {
    return formatHttpA2aErrorResponse(versionErr);
  }

  const methodUpper = request.method.toUpperCase();
  const url = new URL(request.url);
  let a2aMethod: string | null = null;
  let params: Record<string, unknown> = { tenant: harnessId };
  let rawBody = new Uint8Array(0);

  if (methodUpper === "POST" || methodUpper === "PUT") {
    const ct = (request.headers.get("content-type") ?? "").toLowerCase();
    if (ct.length > 0 && !ct.includes(A2A_MEDIA_TYPE) && !ct.includes("application/json")) {
      return formatHttpA2aErrorResponse(
        makeA2aError({
          code: A2A_ERROR_CODES.CONTENT_TYPE_NOT_SUPPORTED,
          httpStatus: 415,
          status: "INVALID_ARGUMENT",
          reason: "CONTENT_TYPE_NOT_SUPPORTED",
          message: `Expected Content-Type '${A2A_MEDIA_TYPE}' or 'application/json'.`,
        }),
      );
    }
    rawBody = new Uint8Array(await request.arrayBuffer());
    if (rawBody.byteLength > 0) {
      try {
        const parsed = JSON.parse(new TextDecoder().decode(rawBody)) as Record<string, unknown>;
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          params = { ...parsed, tenant: (parsed.tenant as string | undefined) ?? harnessId };
        }
      } catch {
        return formatHttpA2aErrorResponse(
          makeA2aError({
            code: A2A_ERROR_CODES.JSON_PARSE_ERROR,
            httpStatus: 400,
            status: "INVALID_ARGUMENT",
            reason: "JSON_PARSE_ERROR",
            message: "Invalid JSON request body.",
          }),
        );
      }
    }
  }

  // Optional query `skill` supported uniformly across HTTP+JSON GET/POST endpoints
  const querySkill = url.searchParams.get("skill");
  if (querySkill && !params.skill) {
    params.skill = querySkill;
  }

  if (methodUpper === "POST" && subPath === "/message:send") {
    a2aMethod = A2A_METHODS.SEND_MESSAGE;
  } else if (methodUpper === "POST" && subPath === "/message:stream") {
    a2aMethod = A2A_METHODS.SEND_STREAMING_MESSAGE;
  } else if (methodUpper === "GET" && subPath === "/tasks") {
    a2aMethod = A2A_METHODS.LIST_TASKS;
    for (const key of ["contextId", "status", "pageToken", "statusTimestampAfter"]) {
      const val = url.searchParams.get(key);
      if (val !== null) params[key] = val;
    }
    for (const numKey of ["pageSize", "historyLength"]) {
      const val = url.searchParams.get(numKey);
      if (val !== null) {
        const parsed = parseNonNegativeIntParam(val, numKey);
        if (!parsed.ok) return formatHttpA2aErrorResponse(parsed.error);
        params[numKey] = parsed.value;
      }
    }
    const incRaw = url.searchParams.get("includeArtifacts");
    if (incRaw !== null) {
      const parsed = parseBooleanQueryParam(incRaw, "includeArtifacts");
      if (!parsed.ok) return formatHttpA2aErrorResponse(parsed.error);
      params.includeArtifacts = parsed.value;
    }
  } else if (methodUpper === "GET" && subPath === "/extendedAgentCard") {
    a2aMethod = A2A_METHODS.GET_EXTENDED_AGENT_CARD;
  } else {
    const cancelMatch = subPath.match(/^\/tasks\/([^/:]+):cancel$/);
    const subscribeMatch = subPath.match(/^\/tasks\/([^/:]+):subscribe$/);
    const taskGetMatch = subPath.match(/^\/tasks\/([^/:]+)$/);
    const pushListCreateMatch = subPath.match(/^\/tasks\/([^/:]+)\/pushNotificationConfigs$/);
    const pushItemMatch = subPath.match(/^\/tasks\/([^/:]+)\/pushNotificationConfigs\/([^/]+)$/);

    if (methodUpper === "POST" && cancelMatch) {
      a2aMethod = A2A_METHODS.CANCEL_TASK;
      params.id = decodeURIComponent(cancelMatch[1]!);
    } else if ((methodUpper === "GET" || methodUpper === "POST") && subscribeMatch) {
      a2aMethod = A2A_METHODS.SUBSCRIBE_TO_TASK;
      params.id = decodeURIComponent(subscribeMatch[1]!);
    } else if (methodUpper === "GET" && taskGetMatch) {
      a2aMethod = A2A_METHODS.GET_TASK;
      params.id = decodeURIComponent(taskGetMatch[1]!);
      const hl = url.searchParams.get("historyLength");
      if (hl !== null) {
        const parsed = parseNonNegativeIntParam(hl, "historyLength");
        if (!parsed.ok) return formatHttpA2aErrorResponse(parsed.error);
        params.historyLength = parsed.value;
      }
    } else if (pushListCreateMatch) {
      params.taskId = decodeURIComponent(pushListCreateMatch[1]!);
      if (methodUpper === "POST") {
        a2aMethod = A2A_METHODS.CREATE_TASK_PUSH_NOTIFICATION_CONFIG;
      } else if (methodUpper === "GET") {
        a2aMethod = A2A_METHODS.LIST_TASK_PUSH_NOTIFICATION_CONFIGS;
      }
    } else if (pushItemMatch) {
      params.taskId = decodeURIComponent(pushItemMatch[1]!);
      params.id = decodeURIComponent(pushItemMatch[2]!);
      if (methodUpper === "GET") {
        a2aMethod = A2A_METHODS.GET_TASK_PUSH_NOTIFICATION_CONFIG;
      } else if (methodUpper === "DELETE") {
        a2aMethod = A2A_METHODS.DELETE_TASK_PUSH_NOTIFICATION_CONFIG;
      }
    }
  }

  if (!a2aMethod) {
    return formatHttpA2aErrorResponse(
      makeA2aError({
        code: A2A_ERROR_CODES.METHOD_NOT_FOUND,
        httpStatus: 404,
        status: "NOT_FOUND",
        reason: "ROUTE_NOT_FOUND",
        message: `Unknown A2A v1.0.1 HTTP+JSON endpoint: ${methodUpper} /a2a/${harnessId}${subPath}`,
      }),
    );
  }

  return dispatchA2aRequest({
    request,
    env,
    binding: "http",
    rpcId: null,
    harnessId,
    method: a2aMethod,
    params,
    rawBody,
  });
}
