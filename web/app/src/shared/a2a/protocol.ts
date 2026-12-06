/**
 * Google A2A v1.0.1 structured error formatting, header validation, and payload validators.
 */

import {
  A2A_ERROR_CODES,
  A2A_HEADER_EXTENSIONS,
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_WIRE_VERSION,
  ERROR_INFO_TYPE_URL,
  JSON_RPC_VERSION,
} from "./constants.ts";
import type {
  A2aErrorInfo,
  A2aStructuredError,
  JsonRpcId,
  JsonRpcResponse,
} from "./types.ts";

export function createErrorInfo(
  reason: string,
  domain = "a2a-protocol.org",
  metadata?: Record<string, string>,
): A2aErrorInfo {
  const info: A2aErrorInfo = {
    "@type": ERROR_INFO_TYPE_URL,
    reason,
    domain,
  };
  if (metadata && Object.keys(metadata).length > 0) {
    info.metadata = metadata;
  }
  return info;
}

export function makeA2aError(params: {
  code: number;
  httpStatus: number;
  status: string;
  reason: string;
  message: string;
  domain?: string;
  metadata?: Record<string, string>;
}): A2aStructuredError {
  return {
    code: params.code,
    httpStatus: params.httpStatus,
    status: params.status,
    message: params.message,
    details: [createErrorInfo(params.reason, params.domain ?? "a2a-protocol.org", params.metadata)],
  };
}

export function formatHttpA2aErrorResponse(err: A2aStructuredError): Response {
  const body = {
    error: {
      code: err.httpStatus,
      status: err.status,
      message: err.message,
      details: err.details ?? [],
    },
  };
  return new Response(JSON.stringify(body), {
    status: err.httpStatus,
    headers: {
      "content-type": `${A2A_MEDIA_TYPE}; charset=utf-8`,
      [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
      "cache-control": "no-store",
    },
  });
}

export function formatJsonRpcErrorResponse(id: JsonRpcId, err: A2aStructuredError): Response {
  const payload: JsonRpcResponse = {
    jsonrpc: JSON_RPC_VERSION,
    id,
    error: {
      code: err.code,
      message: err.message,
      data: err.details ?? [],
    },
  };
  return new Response(JSON.stringify(payload), {
    status: 200,
    headers: {
      "content-type": "application/json; charset=utf-8",
      [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
      "cache-control": "no-store",
    },
  });
}

export function formatJsonRpcResultResponse(
  id: JsonRpcId,
  result: unknown,
  activatedExtensions?: string[],
): Response {
  const payload: JsonRpcResponse = {
    jsonrpc: JSON_RPC_VERSION,
    id,
    result,
  };
  const headers: Record<string, string> = {
    "content-type": "application/json; charset=utf-8",
    [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
    "cache-control": "no-store",
  };
  if (activatedExtensions && activatedExtensions.length > 0) {
    headers[A2A_HEADER_EXTENSIONS] = activatedExtensions.join(",");
  }
  return new Response(JSON.stringify(payload), { status: 200, headers });
}

/**
 * Validates the `A2A-Version` service parameter per A2A v1.0.1 Section 3.6.
 * Empty header defaults to "0.3" per spec and MUST fail with VersionNotSupportedError (-32009).
 * Patch versions (e.g. "1.0.1") MUST be rejected; only Major.Minor "1.0" is valid on wire.
 */
export function validateA2aVersionHeader(request: Request): A2aStructuredError | null {
  const url = new URL(request.url);
  const raw =
    request.headers.get(A2A_HEADER_VERSION) ??
    url.searchParams.get(A2A_HEADER_VERSION) ??
    url.searchParams.get("a2a-version");
  const version = raw?.trim() || "0.3";
  if (version !== A2A_WIRE_VERSION) {
    return makeA2aError({
      code: A2A_ERROR_CODES.VERSION_NOT_SUPPORTED,
      httpStatus: 400,
      status: "FAILED_PRECONDITION",
      reason: "VERSION_NOT_SUPPORTED",
      message: `Unsupported A2A-Version '${version}'. Expected '${A2A_WIRE_VERSION}' (Major.Minor).`,
      metadata: { requestedVersion: version, supportedVersion: A2A_WIRE_VERSION },
    });
  }
  return null;
}

export function parseA2aExtensionsHeader(request: Request): string[] {
  const raw = request.headers.get(A2A_HEADER_EXTENSIONS);
  if (!raw) return [];
  return raw
    .split(",")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

/**
 * Validates an A2A v1.0.1 unified flat Part (rejects deprecated v0.3 `kind` discriminator).
 */
export function validatePart(raw: unknown): string | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return "Part must be a JSON object";
  }
  const obj = raw as Record<string, unknown>;
  if ("kind" in obj) {
    return "Legacy v0.3 Part.kind field is forbidden in A2A v1.0.1; use flat {text|raw|url|data}";
  }
  const present = ["text", "raw", "url", "data"].filter((k) => obj[k] !== undefined);
  if (present.length !== 1) {
    return `Part must contain exactly one of 'text', 'raw', 'url', 'data' (found ${present.length})`;
  }
  if ("text" in obj && typeof obj.text !== "string") return "Part.text must be a string";
  if ("raw" in obj && typeof obj.raw !== "string") return "Part.raw must be a base64 string";
  if ("url" in obj && typeof obj.url !== "string") return "Part.url must be a URI string";
  return null;
}

/**
 * Validates an A2A v1.0.1 Message object.
 */
export function validateMessage(raw: unknown): string | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return "message must be an object";
  }
  const obj = raw as Record<string, unknown>;
  if (typeof obj.messageId !== "string" || obj.messageId.trim().length === 0) {
    return "message.messageId is required";
  }
  if (obj.role !== "ROLE_USER" && obj.role !== "ROLE_AGENT") {
    return `message.role must be 'ROLE_USER' or 'ROLE_AGENT' (got '${String(obj.role)}')`;
  }
  if (!Array.isArray(obj.parts) || obj.parts.length === 0) {
    return "message.parts must be a non-empty array";
  }
  for (let i = 0; i < obj.parts.length; i++) {
    const err = validatePart(obj.parts[i]);
    if (err) return `message.parts[${i}]: ${err}`;
  }
  return null;
}

/**
 * Validates a StreamResponse frame conforms to A2A v1.0.1 (no `kind`, no `final`, no `index`).
 */
export function validateStreamResponse(raw: unknown): string | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return "StreamResponse must be an object";
  }
  const obj = raw as Record<string, unknown>;
  if ("kind" in obj) {
    return "Legacy v0.3 StreamResponse.kind is forbidden in A2A v1.0.1";
  }
  const keys = ["task", "message", "statusUpdate", "artifactUpdate"].filter(
    (k) => obj[k] !== undefined,
  );
  if (keys.length !== 1) {
    return "StreamResponse must contain exactly one of task|message|statusUpdate|artifactUpdate";
  }
  if (obj.statusUpdate && typeof obj.statusUpdate === "object") {
    const su = obj.statusUpdate as Record<string, unknown>;
    if ("final" in su) {
      return "TaskStatusUpdateEvent must not include deprecated 'final' boolean in A2A v1.0.1";
    }
  }
  if (obj.artifactUpdate && typeof obj.artifactUpdate === "object") {
    const au = obj.artifactUpdate as Record<string, unknown>;
    if ("index" in au) {
      return "TaskArtifactUpdateEvent must not include 'index' field per a2a.proto v1.0.1";
    }
  }
  return null;
}

/**
 * Builds the Hub-level aggregated A2A v1.0.1 AgentCard served at `/.well-known/agent-card.json`.
 */
