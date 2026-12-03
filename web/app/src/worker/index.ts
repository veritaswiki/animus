/**
 * Animus Relay Hub & Web Console Worker (`app.animus.wiki`).
 *
 * Exports:
 * - default Fetch handler (Google A2A v1.0.1 JSON-RPC + HTTP+JSON+SSE + Cross-Harness Federation +
 *   Cloudflare Access / Ed25519 / WS Ticket security + Control Plane REST API + SPA Static Assets)
 * - `RegistryDO` (global SQLite Durable Object)
 * - `HarnessSessionDO` (per-harness SQLite Durable Object with WebSocket Hibernation)
 */

import {
  A2A_ERROR_CODES,
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_METHODS,
  A2A_SPEC_RELEASE,
  A2A_WIRE_VERSION,
  AGENT_CARD_WELL_KNOWN_PATH,
  ALL_A2A_METHODS,
  EXTENSIONS,
  JSON_RPC_VERSION,
  PUSH_A2A_METHODS,
  STREAMING_A2A_METHODS,
  buildHubAgentCard,
  formatHttpA2aErrorResponse,
  formatJsonRpcErrorResponse,
  makeA2aError,
  parseA2aExtensionsHeader,
  validateA2aVersionHeader,
  validateMessage,
  type A2aStructuredError,
  type AgentCard,
  type JsonRpcId,
  type JsonRpcRequest,
  type RelayCaller,
} from "../shared/a2a.ts";
import { HarnessSessionDO } from "./do/harness-session-do.ts";
import { RegistryDO } from "./do/registry-do.ts";
import { isUnsafeDevNoAuthEnabled, verifyCloudflareAccessRequest } from "./security/access.ts";
import { resolveHubSigner, sha256Hex, verifyHarnessPeerJwt } from "./security/crypto.ts";
import { normalizeEnvironment } from "./security/env.ts";
import { applySecurityHeaders, logSecure, validateSafeExternalUrl } from "./security/ssrf.ts";
import type { AuthPrincipal, Env, HarnessRecord } from "./types.ts";
import { parseWsTicketFromSubprotocol } from "./ws-compat.ts";

export { HarnessSessionDO, RegistryDO };

function jsonResponse(data: unknown, status = 200, extraHeaders?: Record<string, string>): Response {
  return applySecurityHeaders(
    new Response(JSON.stringify(data), {
      status,
      headers: {
        "content-type": "application/json; charset=utf-8",
        "cache-control": "no-store",
        ...extraHeaders,
      },
    }),
  );
}

function getRegistry(env: Env): DurableObjectStub {
  return env.REGISTRY.get(env.REGISTRY.idFromName("global"));
}

function getHarnessSession(env: Env, harnessId: string): DurableObjectStub {
  return env.HARNESS_SESSION.get(env.HARNESS_SESSION.idFromName(harnessId));
}

async function fetchHarnessRecord(env: Env, harnessId: string): Promise<HarnessRecord | null> {
  const res = await getRegistry(env).fetch(
    `https://registry.internal/internal/harnesses/${encodeURIComponent(harnessId)}`,
  );
  if (!res.ok) return null;
  const data = (await res.json()) as { harness?: HarnessRecord };
  return data.harness ?? null;
}

/**
 * Authenticates an incoming A2A request targeting `:harnessId`.
 * Supports BOTH:
 * 1) Peer Harness short-lived Ed25519 Bearer JWT (`Authorization: Bearer <jwt>`, verified + `b256` + `jti` + ACL)
 * 2) Human Cloudflare Zero Trust Access JWT (`Cf-Access-Jwt-Assertion` / `CF_Authorization`)
 */
async function authenticateA2aCaller(
  request: Request,
  env: Env,
  targetHarnessId: string,
  rawBodyBytes: Uint8Array,
  requestedSkill?: string,
): Promise<
  | { ok: true; principal: AuthPrincipal }
  | { ok: false; error: A2aStructuredError }
> {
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
          code: A2A_ERROR_CODES.APPROVAL_REQUIRED,
          httpStatus: 401,
          status: "UNAUTHENTICATED",
          reason: "INVALID_HARNESS_JWT",
          domain: "animus.wiki",
          message: peerResult.reason,
        }),
      };
    }

    // Enforce Cross-Harness ACL + atomic `jti` anti-replay in RegistryDO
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
      return {
        ok: false,
        error: makeA2aError({
          code: A2A_ERROR_CODES.APPROVAL_REQUIRED,
          httpStatus: aclRes.status === 401 ? 401 : 403,
          status: aclRes.status === 401 ? "UNAUTHENTICATED" : "PERMISSION_DENIED",
          reason: aclRes.status === 401 ? "REPLAY_DETECTED" : "ACL_DENIED",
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

  // Fallback to Layer 1 Cloudflare Access JWT (human operator or dev local mode)
  const access = await verifyCloudflareAccessRequest(request, env, { requireHuman: false });
  if (!access.ok) {
    return {
      ok: false,
      error: makeA2aError({
        code: A2A_ERROR_CODES.APPROVAL_REQUIRED,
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

function validatePushConfigOrReject(
  method: string,
  params: Record<string, unknown>,
): A2aStructuredError | null {
  if (!PUSH_A2A_METHODS.has(method)) return null;

  // Always enforce SSRF validation on any webhook URL passed to push config creation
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

  // Default AgentCard declares capabilities.pushNotifications = false
  return makeA2aError({
    code: A2A_ERROR_CODES.PUSH_NOTIFICATION_NOT_SUPPORTED,
    httpStatus: 400,
    status: "FAILED_PRECONDITION",
    reason: "PUSH_NOTIFICATION_NOT_SUPPORTED",
    message: "Push notifications are disabled on this Animus Relay Hub.",
  });
}

function validateA2aMethodParams(
  harnessId: string,
  method: string,
  params: Record<string, unknown>,
  extensions: string[],
  principal: AuthPrincipal,
): A2aStructuredError | null {
  // Enforce tenant match when explicitly provided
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

  // Forbid peer harnesses or service tokens from invoking ops-control/v1
  if (extensions.includes(EXTENSIONS.OPS_CONTROL_V1) && principal.type !== "human") {
    return makeA2aError({
      code: A2A_ERROR_CODES.APPROVAL_REQUIRED,
      httpStatus: 403,
      status: "PERMISSION_DENIED",
      reason: "APPROVAL_REQUIRED",
      domain: "animus.wiki",
      message: "ops-control/v1 extension may only be invoked by an authenticated human operator.",
    });
  }

  // Push notification methods (SSRF check + PushNotificationNotSupportedError)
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
    if (cfg?.taskPushNotificationConfig && typeof cfg.taskPushNotificationConfig === "object") {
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

  return null;
}

function toRelayCaller(principal: AuthPrincipal): RelayCaller {
  return {
    kind: principal.type,
    id: principal.id,
    scopes: principal.scopes,
    authIat: principal.authIat,
  };
}

async function handleJsonRpcA2a(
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
    return applySecurityHeaders(
      formatJsonRpcErrorResponse(
        null,
        makeA2aError({
          code: A2A_ERROR_CODES.JSON_PARSE_ERROR,
          httpStatus: 400,
          status: "INVALID_ARGUMENT",
          reason: "JSON_PARSE_ERROR",
          message: "Malformed JSON-RPC 2.0 request body.",
        }),
      ),
    );
  }

  const rpcId: JsonRpcId =
    typeof rpc.id === "string" || typeof rpc.id === "number" || rpc.id === null ? rpc.id : null;

  if (versionErr) {
    return applySecurityHeaders(formatJsonRpcErrorResponse(rpcId, versionErr));
  }

  if (rpc.jsonrpc !== JSON_RPC_VERSION || typeof rpc.method !== "string") {
    return applySecurityHeaders(
      formatJsonRpcErrorResponse(
        rpcId,
        makeA2aError({
          code: A2A_ERROR_CODES.INVALID_REQUEST,
          httpStatus: 400,
          status: "INVALID_ARGUMENT",
          reason: "INVALID_REQUEST",
          message: "Expected valid JSON-RPC 2.0 request with 'jsonrpc': '2.0' and 'method'.",
        }),
      ),
    );
  }

  if (!ALL_A2A_METHODS.has(rpc.method)) {
    return applySecurityHeaders(
      formatJsonRpcErrorResponse(
        rpcId,
        makeA2aError({
          code: A2A_ERROR_CODES.METHOD_NOT_FOUND,
          httpStatus: 404,
          status: "NOT_FOUND",
          reason: "METHOD_NOT_FOUND",
          message: `Unknown A2A v1.0.1 method '${rpc.method}'. Use PascalCase methods (e.g. SendMessage, SendStreamingMessage, GetTask, ListTasks, CancelTask, SubscribeToTask, GetExtendedAgentCard).`,
        }),
      ),
    );
  }

  const extensions = parseA2aExtensionsHeader(request);
  const params =
    rpc.params && typeof rpc.params === "object" && !Array.isArray(rpc.params)
      ? rpc.params
      : {};
  const requestedSkill =
    extensions.includes(EXTENSIONS.OPS_CONTROL_V1)
      ? "ops-control"
      : typeof params.skill === "string"
        ? params.skill
        : undefined;

  const auth = await authenticateA2aCaller(request, env, harnessId, rawBody, requestedSkill);
  if (!auth.ok) {
    return applySecurityHeaders(formatJsonRpcErrorResponse(rpcId, auth.error));
  }

  const paramErr = validateA2aMethodParams(harnessId, rpc.method, params, extensions, auth.principal);
  if (paramErr) {
    return applySecurityHeaders(formatJsonRpcErrorResponse(rpcId, paramErr));
  }

  const doRes = await getHarnessSession(env, harnessId).fetch("https://session.internal/internal/a2a", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      binding: "jsonrpc",
      rpcId,
      method: rpc.method,
      params: { ...params, tenant: harnessId },
      streaming: STREAMING_A2A_METHODS.has(rpc.method),
      caller: toRelayCaller(auth.principal),
      a2aExtensions: extensions,
      traceparent: request.headers.get("traceparent") ?? undefined,
    }),
  });
  return applySecurityHeaders(doRes);
}

async function handleHttpRestA2a(
  request: Request,
  env: Env,
  harnessId: string,
  subPath: string,
): Promise<Response> {
  const versionErr = validateA2aVersionHeader(request);
  if (versionErr) {
    return applySecurityHeaders(formatHttpA2aErrorResponse(versionErr));
  }

  const methodUpper = request.method.toUpperCase();
  const url = new URL(request.url);
  let a2aMethod: string | null = null;
  let params: Record<string, unknown> = { tenant: harnessId };
  let rawBody = new Uint8Array(0);

  if (methodUpper === "POST" || methodUpper === "PUT") {
    const ct = (request.headers.get("content-type") ?? "").toLowerCase();
    if (
      ct.length > 0 &&
      !ct.includes(A2A_MEDIA_TYPE) &&
      !ct.includes("application/json")
    ) {
      return applySecurityHeaders(
        formatHttpA2aErrorResponse(
          makeA2aError({
            code: A2A_ERROR_CODES.CONTENT_TYPE_NOT_SUPPORTED,
            httpStatus: 415,
            status: "INVALID_ARGUMENT",
            reason: "CONTENT_TYPE_NOT_SUPPORTED",
            message: `Expected Content-Type '${A2A_MEDIA_TYPE}' or 'application/json'.`,
          }),
        ),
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
        return applySecurityHeaders(
          formatHttpA2aErrorResponse(
            makeA2aError({
              code: A2A_ERROR_CODES.JSON_PARSE_ERROR,
              httpStatus: 400,
              status: "INVALID_ARGUMENT",
              reason: "JSON_PARSE_ERROR",
              message: "Invalid JSON request body.",
            }),
          ),
        );
      }
    }
  }

  // Map A2A v1.0.1 HTTP+JSON routes (no /v1 prefix; dual GET+POST tolerance on :subscribe)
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
        const parsed = Number(val);
        if (!Number.isInteger(parsed) || parsed < 0) {
          return applySecurityHeaders(
            formatHttpA2aErrorResponse(
              makeA2aError({
                code: A2A_ERROR_CODES.INVALID_PARAMS,
                httpStatus: 400,
                status: "INVALID_ARGUMENT",
                reason: "INVALID_PARAMS",
                message: `Query parameter '${numKey}' must be a non-negative integer.`,
              }),
            ),
          );
        }
        params[numKey] = parsed;
      }
    }
    const incRaw = url.searchParams.get("includeArtifacts");
    if (incRaw !== null) {
      const lower = incRaw.trim().toLowerCase();
      if (lower === "true" || lower === "1") {
        params.includeArtifacts = true;
      } else if (lower === "false" || lower === "0") {
        params.includeArtifacts = false;
      } else {
        return applySecurityHeaders(
          formatHttpA2aErrorResponse(
            makeA2aError({
              code: A2A_ERROR_CODES.INVALID_PARAMS,
              httpStatus: 400,
              status: "INVALID_ARGUMENT",
              reason: "INVALID_PARAMS",
              message: "Query parameter 'includeArtifacts' must be a boolean ('true' or 'false').",
            }),
          ),
        );
      }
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
      // Upstream spec dual-verb tolerance: accept BOTH GET (a2a.proto) and POST (specification.md)
      a2aMethod = A2A_METHODS.SUBSCRIBE_TO_TASK;
      params.id = decodeURIComponent(subscribeMatch[1]!);
    } else if (methodUpper === "GET" && taskGetMatch) {
      a2aMethod = A2A_METHODS.GET_TASK;
      params.id = decodeURIComponent(taskGetMatch[1]!);
      const hl = url.searchParams.get("historyLength");
      if (hl !== null) params.historyLength = Number(hl);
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
    return applySecurityHeaders(
      formatHttpA2aErrorResponse(
        makeA2aError({
          code: A2A_ERROR_CODES.METHOD_NOT_FOUND,
          httpStatus: 404,
          status: "NOT_FOUND",
          reason: "ROUTE_NOT_FOUND",
          message: `Unknown A2A v1.0.1 HTTP+JSON endpoint: ${methodUpper} /a2a/${harnessId}${subPath}`,
        }),
      ),
    );
  }

  const extensions = parseA2aExtensionsHeader(request);
  const requestedSkill = extensions.includes(EXTENSIONS.OPS_CONTROL_V1) ? "ops-control" : undefined;
  const auth = await authenticateA2aCaller(request, env, harnessId, rawBody, requestedSkill);
  if (!auth.ok) {
    return applySecurityHeaders(formatHttpA2aErrorResponse(auth.error));
  }

  const paramErr = validateA2aMethodParams(harnessId, a2aMethod, params, extensions, auth.principal);
  if (paramErr) {
    return applySecurityHeaders(formatHttpA2aErrorResponse(paramErr));
  }

  const doRes = await getHarnessSession(env, harnessId).fetch("https://session.internal/internal/a2a", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      binding: "http",
      method: a2aMethod,
      params,
      streaming: STREAMING_A2A_METHODS.has(a2aMethod),
      caller: toRelayCaller(auth.principal),
      a2aExtensions: extensions,
      traceparent: request.headers.get("traceparent") ?? undefined,
    }),
  });
  return applySecurityHeaders(doRes);
}

async function handleApiRoute(request: Request, env: Env, url: URL): Promise<Response> {
  const path = url.pathname;
  const method = request.method.toUpperCase();

  // Daemon pairing endpoint consumes a 5-min single-use enrollment token + Ed25519 PoP
  // (does NOT require a human Access JWT so headless daemons behind NAT can enroll cleanly).
  if (method === "POST" && path === "/api/v1/harnesses/enroll") {
    const body = await request.text();
    const res = await getRegistry(env).fetch("https://registry.internal/internal/enroll", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body,
    });
    return applySecurityHeaders(res);
  }

  // WebSocket endpoints authenticate via single-use 30s ticket carried in Sec-WebSocket-Protocol
  // (NEVER via URL query string).
  if (method === "GET" && (path === "/api/v1/fleet/ws" || /^\/api\/v1\/harnesses\/[^/]+\/ws$/.test(path))) {
    if (url.searchParams.has("ticket") || url.searchParams.has("token")) {
      return jsonResponse(
        {
          error:
            "Security policy forbids passing tokens or tickets in URL query parameters; use Sec-WebSocket-Protocol: animus-v1, animus-ticket.<ticket>",
        },
        400,
      );
    }

    const { ticket, hasAnimusProtocol } = parseWsTicketFromSubprotocol(request);
    if (!hasAnimusProtocol || !ticket) {
      return jsonResponse(
        {
          error:
            "Missing Sec-WebSocket-Protocol subprotocols 'animus-v1, animus-ticket.<ticket>'",
        },
        401,
      );
    }

    const harnessWsMatch = path.match(/^\/api\/v1\/harnesses\/([^/]+)\/ws$/);
    const requiredScope = harnessWsMatch
      ? `harness:${decodeURIComponent(harnessWsMatch[1]!)}`
      : "fleet";

    const consumeRes = await getRegistry(env).fetch(
      "https://registry.internal/internal/ws-tickets/consume",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ ticket, requiredScope }),
      },
    );
    if (!consumeRes.ok) {
      const errBody = (await consumeRes.json().catch(() => ({}))) as { reason?: string };
      return jsonResponse({ error: errBody.reason || "Invalid or expired WS ticket" }, consumeRes.status);
    }
    const ticketData = (await consumeRes.json()) as {
      principalId: string;
      scopes: string[];
      authIat: number;
      expiresAt: number;
    };

    if (harnessWsMatch) {
      const harnessId = decodeURIComponent(harnessWsMatch[1]!);
      const q = new URLSearchParams({
        sub: ticketData.principalId,
        authIat: String(ticketData.authIat),
        exp: String(ticketData.expiresAt),
        scopes: ticketData.scopes.join(","),
      });
      return getHarnessSession(env, harnessId).fetch(
        `https://session.internal/internal/console/ws?${q.toString()}`,
        { headers: request.headers },
      );
    }

    const q = new URLSearchParams({
      sub: ticketData.principalId,
      exp: String(ticketData.expiresAt),
    });
    return getRegistry(env).fetch(`https://registry.internal/internal/fleet/ws?${q.toString()}`, {
      headers: request.headers,
    });
  }

  // All remaining `/api/v1/*` control plane routes require authenticated human Cloudflare Access JWT
  const auth = await verifyCloudflareAccessRequest(request, env, { requireHuman: true });
  if (!auth.ok) {
    return jsonResponse({ error: auth.reason }, auth.status);
  }
  const human = auth.principal;

  if (method === "GET" && path === "/api/v1/me") {
    return jsonResponse({
      principal: human,
      environment: normalizeEnvironment(env),
      unsafeDevNoAuth: isUnsafeDevNoAuthEnabled(env),
      a2aWireVersion: A2A_WIRE_VERSION,
    });
  }

  if (method === "POST" && path === "/api/v1/ws-ticket") {
    const body = (await request.json().catch(() => ({}))) as { targetScope?: string };
    const targetScope = body.targetScope?.trim() || "fleet";
    const res = await getRegistry(env).fetch("https://registry.internal/internal/ws-tickets", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        principalType: "human",
        principalId: human.id,
        targetScope,
        scopes: human.scopes,
        authIat: human.authIat,
      }),
    });
    return applySecurityHeaders(res);
  }

  if (method === "GET" && path === "/api/v1/harnesses") {
    const res = await getRegistry(env).fetch("https://registry.internal/internal/harnesses");
    const data = (await res.json()) as { harnesses: HarnessRecord[] };
    const enriched = data.harnesses.map((h) => ({
      harnessId: h.harnessId,
      displayName: h.displayName,
      channel: h.channel,
      keyId: h.keyId,
      status: h.status,
      lastSeenAt: h.lastSeenAt,
      activeEpoch: h.activeEpoch,
      createdAt: h.createdAt,
      revokedAt: h.revokedAt,
      health: h.health ?? null,
      agentCard: h.agentCardJson ? (JSON.parse(h.agentCardJson) as AgentCard) : null,
    }));
    return jsonResponse({ harnesses: enriched });
  }

  if (method === "POST" && path === "/api/v1/harnesses/enrollments") {
    const body = (await request.json().catch(() => ({}))) as {
      channel?: string;
      suggestedId?: string;
    };
    const res = await getRegistry(env).fetch("https://registry.internal/internal/enrollments", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        channel: body.channel ?? "dev",
        suggestedId: body.suggestedId,
        createdBySub: human.id,
      }),
    });
    return applySecurityHeaders(res);
  }

  const revokeMatch = path.match(/^\/api\/v1\/harnesses\/([^/]+)\/revoke$/);
  if (method === "POST" && revokeMatch) {
    const harnessId = decodeURIComponent(revokeMatch[1]!);
    const res = await getRegistry(env).fetch(
      `https://registry.internal/internal/harnesses/${encodeURIComponent(harnessId)}/revoke`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ actorId: human.id }),
      },
    );
    await getHarnessSession(env, harnessId).fetch("https://session.internal/internal/disconnect", {
      method: "POST",
    });
    return applySecurityHeaders(res);
  }

  const approvalsListMatch = path.match(/^\/api\/v1\/harnesses\/([^/]+)\/approvals$/);
  if (method === "GET" && approvalsListMatch) {
    const harnessId = decodeURIComponent(approvalsListMatch[1]!);
    const res = await getHarnessSession(env, harnessId).fetch(
      "https://session.internal/internal/approvals",
    );
    return applySecurityHeaders(res);
  }

  const approvalDecideMatch = path.match(
    /^\/api\/v1\/harnesses\/([^/]+)\/approvals\/([^/]+)\/decide$/,
  );
  if (method === "POST" && approvalDecideMatch) {
    const harnessId = decodeURIComponent(approvalDecideMatch[1]!);
    const approvalId = decodeURIComponent(approvalDecideMatch[2]!);
    const body = (await request.json().catch(() => ({}))) as {
      decision?: "approve" | "reject";
      reason?: string;
    };
    const res = await getHarnessSession(env, harnessId).fetch(
      `https://session.internal/internal/approvals/${encodeURIComponent(approvalId)}/decide`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          decision: body.decision,
          reason: body.reason,
          caller: toRelayCaller(human),
        }),
      },
    );
    return applySecurityHeaders(res);
  }

  // Ops Control (`ops.status`, `ops.deploy`, `ops.restart`, `ops.rollback`) over standard A2A!
  const opsMatch = path.match(/^\/api\/v1\/harnesses\/([^/]+)\/ops$/);
  if (method === "POST" && opsMatch) {
    const harnessId = decodeURIComponent(opsMatch[1]!);
    const body = (await request.json().catch(() => ({}))) as {
      op?: string;
      releaseTag?: string;
      branch?: string;
      reason?: string;
      sha256Sums?: string;
      releaseSignature?: string;
      signedRelease?: boolean;
      rollbackTarget?: string;
    };
    const allowedOps = new Set(["ops.status", "ops.deploy", "ops.restart", "ops.rollback"]);
    if (!body.op || !allowedOps.has(body.op)) {
      return jsonResponse(
        { error: "op must be one of ops.status | ops.deploy | ops.restart | ops.rollback" },
        400,
      );
    }

    const record = await fetchHarnessRecord(env, harnessId);
    if (!record) {
      return jsonResponse({ error: `Unknown harness '${harnessId}'` }, 404);
    }

    // Hard redline on `stable` channel deploy: ONLY strict SemVer release tags `vX.Y.Z`
    if (record.channel === "stable" && body.op === "ops.deploy") {
      if (!body.releaseTag || !/^v\d+\.\d+\.\d+$/.test(body.releaseTag)) {
        return jsonResponse(
          {
            error:
              "Stable-channel ops.deploy strictly requires an official SemVer release tag (e.g. v0.2.0); branch or dirty builds are forbidden.",
          },
          400,
        );
      }
    }

    const doRes = await getHarnessSession(env, harnessId).fetch(
      "https://session.internal/internal/a2a",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          binding: "http",
          method: A2A_METHODS.SEND_STREAMING_MESSAGE,
          params: {
            tenant: harnessId,
            message: {
              messageId: crypto.randomUUID(),
              role: "ROLE_USER",
              extensions: [EXTENSIONS.OPS_CONTROL_V1],
              parts: [
                {
                  data: {
                    op: body.op,
                    channel: record.channel,
                    targetChannel: record.channel,
                    releaseTag: body.releaseTag ?? null,
                    branch: record.channel === "dev" ? (body.branch ?? null) : null,
                    reason: body.reason ?? null,
                    ...(body.sha256Sums !== undefined ? { sha256Sums: body.sha256Sums } : {}),
                    ...(body.releaseSignature !== undefined
                      ? { releaseSignature: body.releaseSignature }
                      : {}),
                    ...(body.signedRelease !== undefined
                      ? { signedRelease: body.signedRelease }
                      : {}),
                    ...(body.rollbackTarget !== undefined
                      ? { rollbackTarget: body.rollbackTarget }
                      : {}),
                  },
                  mediaType: "application/json",
                },
                {
                  text: `Execute ${body.op} on ${harnessId} (${record.channel})`,
                  mediaType: "text/plain",
                },
              ],
            },
          },
          streaming: true,
          caller: toRelayCaller(human),
          a2aExtensions: [EXTENSIONS.OPS_CONTROL_V1, EXTENSIONS.GUARDED_APPROVAL_V1],
        }),
      },
    );
    return applySecurityHeaders(doRes);
  }

  // Cross-Harness ACL management
  if (path === "/api/v1/acl") {
    if (method === "GET") {
      const res = await getRegistry(env).fetch("https://registry.internal/internal/acl");
      return applySecurityHeaders(res);
    }
    if (method === "PUT") {
      const body = (await request.json().catch(() => ({}))) as Record<string, unknown>;
      const res = await getRegistry(env).fetch("https://registry.internal/internal/acl", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ ...body, actorId: human.id }),
      });
      return applySecurityHeaders(res);
    }
    if (method === "DELETE") {
      const res = await getRegistry(env).fetch(
        `https://registry.internal/internal/acl${url.search}`,
        { method: "DELETE" },
      );
      return applySecurityHeaders(res);
    }
  }

  // Console-triggered Cross-Harness A2A dispatch (streams SSE directly back to UI)
  if (method === "POST" && path === "/api/v1/a2a/federate") {
    const body = (await request.json().catch(() => ({}))) as {
      sourceHarnessId?: string;
      targetHarnessId?: string;
      prompt?: string;
      skill?: string;
    };
    if (!body.targetHarnessId || !body.prompt?.trim()) {
      return jsonResponse({ error: "targetHarnessId and prompt are required" }, 400);
    }
    const doRes = await getHarnessSession(env, body.targetHarnessId).fetch(
      "https://session.internal/internal/a2a",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          binding: "http",
          method: A2A_METHODS.SEND_STREAMING_MESSAGE,
          params: {
            tenant: body.targetHarnessId,
            metadata: {
              delegatedFrom: body.sourceHarnessId ?? "web-console",
              skill: body.skill ?? "coding-session",
            },
            message: {
              messageId: crypto.randomUUID(),
              role: "ROLE_USER",
              extensions: [EXTENSIONS.GENUI_V1],
              parts: [{ text: body.prompt, mediaType: "text/plain" }],
            },
          },
          streaming: true,
          caller: toRelayCaller(human),
          a2aExtensions: [EXTENSIONS.GENUI_V1, EXTENSIONS.GUARDED_APPROVAL_V1],
        }),
      },
    );
    return applySecurityHeaders(doRes);
  }

  if (method === "GET" && path === "/api/v1/audit") {
    const res = await getRegistry(env).fetch(
      `https://registry.internal/internal/audit${url.search}`,
    );
    return applySecurityHeaders(res);
  }

  return jsonResponse({ error: `Not found: ${method} ${path}` }, 404);
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    try {
      // 1. Health check
      if (method === "GET" && path === "/healthz") {
        return jsonResponse({
          ok: true,
          service: "animus-relay-hub",
          a2aVersion: A2A_WIRE_VERSION,
          specRelease: A2A_SPEC_RELEASE,
          environment: normalizeEnvironment(env),
        });
      }

      // 2. Hub Public JWKS (for Daemon pinning of Guarded Approval Attestation key)
      if (method === "GET" && path === "/.well-known/jwks.json") {
        const signer = await resolveHubSigner(env);
        const keys = signer ? [signer.getPublicKeyInfo().jwk] : [];
        return applySecurityHeaders(
          new Response(JSON.stringify({ keys }), {
            status: 200,
            headers: {
              "content-type": "application/json; charset=utf-8",
              "cache-control": "public, max-age=300",
            },
          }),
          { allowCache: true },
        );
      }

      // 3. Hub Aggregated A2A v1.0.1 Agent Card (`GET /.well-known/agent-card.json`)
      if (method === "GET" && path === AGENT_CARD_WELL_KNOWN_PATH) {
        let onlineHarnesses: Array<{ harnessId: string; displayName: string; channel: "dev" | "stable" }> = [];
        try {
          const listRes = await getRegistry(env).fetch("https://registry.internal/internal/harnesses");
          if (listRes.ok) {
            const { harnesses } = (await listRes.json()) as { harnesses: HarnessRecord[] };
            onlineHarnesses = harnesses
              .filter((h) => h.status === "online" && h.revokedAt === null)
              .map((h) => ({
                harnessId: h.harnessId,
                displayName: h.displayName,
                channel: h.channel,
              }));
          }
        } catch {
          // Graceful fallback if registry unavailable
        }
        const card = buildHubAgentCard(url.origin, onlineHarnesses);
        const body = JSON.stringify(card);
        const etag = `"${(await sha256Hex(body)).slice(0, 16)}"`;
        if (request.headers.get("if-none-match") === etag) {
          return applySecurityHeaders(
            new Response(null, {
              status: 304,
              headers: {
                etag,
                "cache-control": "public, max-age=300",
                [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
              },
            }),
            { allowCache: true },
          );
        }
        return applySecurityHeaders(
          new Response(body, {
            status: 200,
            headers: {
              "content-type": `${A2A_MEDIA_TYPE}; charset=utf-8`,
              [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
              "cache-control": "public, max-age=300",
              etag,
            },
          }),
          { allowCache: true },
        );
      }

      // 4. Outbound NAT-private Daemon WebSocket Relay (`GET /relay/v1/connect`)
      if (method === "GET" && path === "/relay/v1/connect") {
        const harnessId =
          request.headers.get("x-animus-harness-id")?.trim() ||
          url.searchParams.get("harnessId")?.trim();
        if (!harnessId) {
          return jsonResponse({ error: "Missing X-Animus-Harness-Id header" }, 400);
        }
        const forwardHeaders = new Headers(request.headers);
        forwardHeaders.set("x-animus-hub-origin", url.origin);
        return getHarnessSession(env, harnessId).fetch(
          new Request(`https://session.internal/relay/v1/connect${url.search}`, {
            method: "GET",
            headers: forwardHeaders,
          }),
        );
      }

      // 5. Per-Harness A2A v1.0.1 Agent Card Discovery (`GET /a2a/:harnessId/.well-known/agent-card.json`)
      const cardMatch = path.match(/^\/a2a\/([^/]+)\/\.well-known\/agent-card\.json$/);
      if (method === "GET" && cardMatch) {
        const harnessId = decodeURIComponent(cardMatch[1]!);
        const auth = await authenticateA2aCaller(request, env, harnessId, new Uint8Array(0));
        if (!auth.ok) {
          return applySecurityHeaders(formatHttpA2aErrorResponse(auth.error));
        }
        const rec = await fetchHarnessRecord(env, harnessId);
        if (!rec || !rec.agentCardJson) {
          return applySecurityHeaders(
            formatHttpA2aErrorResponse(
              makeA2aError({
                code: A2A_ERROR_CODES.HARNESS_OFFLINE,
                httpStatus: 404,
                status: "NOT_FOUND",
                reason: "AGENT_CARD_NOT_FOUND",
                domain: "animus.wiki",
                message: `No signed AgentCard registered for harness '${harnessId}'.`,
              }),
            ),
          );
        }
        const etag = rec.cardEtag ?? `"${(await sha256Hex(rec.agentCardJson)).slice(0, 16)}"`;
        if (request.headers.get("if-none-match") === etag) {
          return applySecurityHeaders(
            new Response(null, {
              status: 304,
              headers: {
                etag,
                "cache-control": "private, max-age=60",
                [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
              },
            }),
            { allowCache: true },
          );
        }
        return applySecurityHeaders(
          new Response(rec.agentCardJson, {
            status: 200,
            headers: {
              "content-type": `${A2A_MEDIA_TYPE}; charset=utf-8`,
              [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
              "cache-control": "private, max-age=60",
              etag,
            },
          }),
          { allowCache: true },
        );
      }

      // 6. Per-Harness A2A v1.0.1 JSON-RPC 2.0 (`POST /a2a/:harnessId`)
      const jsonRpcMatch = path.match(/^\/a2a\/([^/]+)\/?$/);
      if (method === "POST" && jsonRpcMatch) {
        const harnessId = decodeURIComponent(jsonRpcMatch[1]!);
        return handleJsonRpcA2a(request, env, harnessId);
      }

      // 7. Per-Harness A2A v1.0.1 HTTP+JSON+SSE (`/a2a/:harnessId/...`)
      const restMatch = path.match(/^\/a2a\/([^/]+)(\/.+)$/);
      if (restMatch) {
        const harnessId = decodeURIComponent(restMatch[1]!);
        const subPath = restMatch[2]!;
        return handleHttpRestA2a(request, env, harnessId, subPath);
      }

      // 8. Control Plane REST & Console WebSockets (`/api/v1/*`)
      if (path.startsWith("/api/v1/")) {
        return handleApiRoute(request, env, url);
      }

      // 9. Static SPA Assets fallback
      if (env.ASSETS) {
        const assetRes = await env.ASSETS.fetch(request);
        const contentType = assetRes.headers.get("content-type") ?? "";
        return applySecurityHeaders(assetRes, {
          isHtml: contentType.includes("text/html"),
          allowCache: !contentType.includes("text/html"),
        });
      }

      return jsonResponse({ error: "Not found" }, 404);
    } catch (err) {
      logSecure("error", "worker.unhandled_error", {
        path,
        method,
        message: err instanceof Error ? err.message : String(err),
      });
      return jsonResponse({ error: "Internal Worker error" }, 500);
    }
  },
};
