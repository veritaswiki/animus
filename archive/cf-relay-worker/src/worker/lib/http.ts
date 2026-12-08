/**
 * Shared HTTP / A2A / ETag / Durable Object lookup helpers for Worker & DOs.
 * Eliminates duplicated `jsonResponse`, `formatA2aError`, ETag/304, and unsafe `JSON.parse` sites.
 */

import {
  A2A_HEADER_EXTENSIONS,
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_WIRE_VERSION,
  JSON_RPC_VERSION,
  formatHttpA2aErrorResponse,
  formatJsonRpcErrorResponse,
  formatJsonRpcResultResponse,
  type A2aStructuredError,
  type JsonRpcId,
  type RelayCaller,
  type StreamResponse,
} from "../../../../../web/app/src/shared/a2a.ts";
import { sha256Hex } from "../security/crypto.ts";
import type { AuthPrincipal, Env, HarnessRecord } from "../types.ts";

export type A2aBinding = "jsonrpc" | "http";

const textEncoder = new TextEncoder();

export function jsonResponse(
  data: unknown,
  status = 200,
  extraHeaders?: Record<string, string>,
): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
      ...extraHeaders,
    },
  });
}

const HTTP_STATUS_TITLES: Record<number, string> = {
  400: "Bad Request",
  401: "Unauthorized",
  403: "Forbidden",
  404: "Not Found",
  405: "Method Not Allowed",
  409: "Conflict",
  410: "Gone",
  415: "Unsupported Media Type",
  422: "Unprocessable Entity",
  429: "Too Many Requests",
  500: "Internal Server Error",
  502: "Bad Gateway",
  503: "Service Unavailable",
  504: "Gateway Timeout",
};

/**
 * RFC 9457 Problem Details (`application/problem+json`) with backwards-compatible `error` envelope
 * and W3C Trace Context `traceparent`, aligned with `contracts/openapi/animus-daemon.openapi.yaml`.
 */
export function problemJsonResponse(params: {
  status: number;
  code: string;
  detail: string;
  title?: string;
  traceparent?: string;
  extraHeaders?: Record<string, string>;
}): Response {
  const slug = params.code.toLowerCase().replace(/[^a-z0-9_-]+/g, "-");
  const body: Record<string, unknown> = {
    type: `https://animus.wiki/problems/${slug}`,
    title: params.title ?? HTTP_STATUS_TITLES[params.status] ?? "Error",
    status: params.status,
    detail: params.detail,
    error: {
      code: params.code,
      message: params.detail,
    },
  };
  if (params.traceparent) {
    body.traceparent = params.traceparent;
  }
  return new Response(JSON.stringify(body), {
    status: params.status,
    headers: {
      "content-type": "application/problem+json; charset=utf-8",
      "cache-control": "no-store",
      ...(params.traceparent ? { traceparent: params.traceparent } : {}),
      ...params.extraHeaders,
    },
  });
}

export function formatA2aError(
  binding: A2aBinding,
  rpcId: JsonRpcId,
  err: A2aStructuredError,
): Response {
  return binding === "jsonrpc"
    ? formatJsonRpcErrorResponse(rpcId, err)
    : formatHttpA2aErrorResponse(err);
}

export function formatA2aResult(
  binding: A2aBinding,
  rpcId: JsonRpcId,
  result: unknown,
  activatedExtensions?: string[],
): Response {
  if (binding === "jsonrpc") {
    return formatJsonRpcResultResponse(rpcId, result, activatedExtensions);
  }
  const headers: Record<string, string> = {
    "content-type": `${A2A_MEDIA_TYPE}; charset=utf-8`,
    [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
    "cache-control": "no-store",
  };
  if (activatedExtensions && activatedExtensions.length > 0) {
    headers[A2A_HEADER_EXTENSIONS] = activatedExtensions.join(",");
  }
  return new Response(JSON.stringify(result), { status: 200, headers });
}

export function formatSseChunk(
  binding: A2aBinding,
  rpcId: JsonRpcId,
  payload: StreamResponse,
): Uint8Array {
  const data =
    binding === "jsonrpc"
      ? JSON.stringify({ jsonrpc: JSON_RPC_VERSION, id: rpcId, result: payload })
      : JSON.stringify(payload);
  return textEncoder.encode(`data: ${data}\n\n`);
}

export function formatSseErrorChunk(
  binding: A2aBinding,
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
  return textEncoder.encode(`event: error\ndata: ${data}\n\n`);
}

export async function computeEntityTag(body: string): Promise<string> {
  return `"${(await sha256Hex(body)).slice(0, 16)}"`;
}

export async function respondWithEtag(
  request: Request,
  body: string,
  options: {
    etag?: string | null;
    contentType: string;
    cacheControl: string;
    extraHeaders?: Record<string, string>;
  },
): Promise<Response> {
  const etag = options.etag ?? (await computeEntityTag(body));
  if (request.headers.get("if-none-match") === etag) {
    return new Response(null, {
      status: 304,
      headers: {
        etag,
        "cache-control": options.cacheControl,
        ...options.extraHeaders,
      },
    });
  }
  return new Response(body, {
    status: 200,
    headers: {
      "content-type": options.contentType,
      "cache-control": options.cacheControl,
      etag,
      ...options.extraHeaders,
    },
  });
}

export function safeJsonParse<T>(raw: string | null | undefined, fallback: T): T {
  if (!raw) return fallback;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function getRegistry(env: Env): DurableObjectStub {
  return env.REGISTRY.get(env.REGISTRY.idFromName("global"));
}

export function getHarnessSession(env: Env, harnessId: string): DurableObjectStub {
  return env.HARNESS_SESSION.get(env.HARNESS_SESSION.idFromName(harnessId));
}

export async function fetchHarnessRecord(env: Env, harnessId: string): Promise<HarnessRecord | null> {
  const res = await getRegistry(env).fetch(
    `https://registry.internal/internal/harnesses/${encodeURIComponent(harnessId)}`,
  );
  if (!res.ok) return null;
  const data = (await res.json()) as { harness?: HarnessRecord };
  return data.harness ?? null;
}

export function toRelayCaller(principal: AuthPrincipal): RelayCaller {
  return {
    kind: principal.type,
    id: principal.id,
    scopes: principal.scopes,
    authIat: principal.authIat,
  };
}
