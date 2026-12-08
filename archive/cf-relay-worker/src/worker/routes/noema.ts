/**
 * Animus Polycentric Field & Relay-Blind Sovereign Cipher Control Plane routes:
 * - `GET  /api/{field,noema}/topology` & `/api/v1/{field,noema}/topology`
 * - `POST /api/{field,noema}/envelopes` & `/api/v1/{field,noema}/envelopes` (Relay-Blind E2EE router)
 * - `POST /api/{field,noema}/loci/spawn` & `/api/v1/{field,noema}/loci/spawn` (Human-only)
 * - `POST /api/{field,noema}/loci/:locusId/promote` & `/api/v1/{field,noema}/loci/:locusId/promote` (Human-only)
 * - `POST /api/{field,noema}/loci/:locusId/retire` & `/api/v1/{field,noema}/loci/:locusId/retire` (Human-only)
 * - `POST /api/{field,noema}/mitosis` & `/api/v1/{field,noema}/mitosis` (Human-only)
 *
 * Enforces strict Cloudflare Access (human-only for sovereignty mutations) OR
 * Ed25519 Harness Peer JWT (`b256` + `jti` + default-deny ACL for envelope relay),
 * RFC 9457 `application/problem+json` error payloads, and W3C `traceparent` propagation.
 */

import {
  validateLocusSpawnRequest,
  validateNoemaEnvelopeHeader,
  type LocusPromoteRequest,
  type LocusRetireRequest,
  type MitosisUpgradeRequest,
  type NoemaTopologyResponse,
} from "../../../../../web/app/src/shared/noema.ts";
import {
  fetchHarnessRecord,
  getHarnessSession,
  getRegistry,
  jsonResponse,
  problemJsonResponse,
  toRelayCaller,
} from "../lib/http.ts";
import { verifyCloudflareAccessRequest } from "../security/access.ts";
import { verifyHarnessPeerJwt, type VerifiedHarnessJwt } from "../security/crypto.ts";
import type { AuthPrincipal, Env } from "../types.ts";

interface AggregatedTopologyPayload {
  topology: NoemaTopologyResponse;
  locusOwners: Record<string, string>;
  onlineHostIds: string[];
}

async function fetchAggregatedTopology(env: Env): Promise<AggregatedTopologyPayload> {
  const res = await getRegistry(env).fetch("https://registry.internal/internal/noema/topology");
  return (await res.json()) as AggregatedTopologyPayload;
}

async function resolveLocusOwnerHost(env: Env, locusId: string): Promise<string | null> {
  const res = await getRegistry(env).fetch(
    `https://registry.internal/internal/noema/loci/${encodeURIComponent(locusId)}/host`,
  );
  if (!res.ok) return null;
  const data = (await res.json()) as { hostId?: string };
  return typeof data.hostId === "string" && data.hostId.length > 0 ? data.hostId : null;
}

async function requireHumanCaller(
  request: Request,
  env: Env,
  traceparent: string,
): Promise<{ ok: true; principal: AuthPrincipal } | { ok: false; response: Response }> {
  const authHeader = request.headers.get("authorization")?.trim() ?? "";
  if (authHeader.toLowerCase().startsWith("bearer ")) {
    return {
      ok: false,
      response: problemJsonResponse({
        status: 403,
        code: "HUMAN_REQUIRED",
        detail:
          "High-privilege Animus field sovereignty operations require an authenticated human Cloudflare Access session.",
        traceparent,
      }),
    };
  }
  const access = await verifyCloudflareAccessRequest(request, env, { requireHuman: true });
  if (!access.ok) {
    return {
      ok: false,
      response: problemJsonResponse({
        status: access.status,
        code: access.status === 403 ? "FORBIDDEN" : "UNAUTHENTICATED",
        detail: access.reason,
        traceparent,
      }),
    };
  }
  return { ok: true, principal: access.principal };
}

async function authenticateEnvelopeCallerPreAcl(params: {
  request: Request;
  env: Env;
  url: URL;
  rawBody: Uint8Array;
  traceparent: string;
}): Promise<
  | { ok: true; mode: "human"; principal: AuthPrincipal }
  | { ok: true; mode: "peer"; claims: VerifiedHarnessJwt }
  | { ok: false; response: Response }
> {
  const { request, env, url, rawBody, traceparent } = params;
  const authHeader = request.headers.get("authorization")?.trim() ?? "";
  if (authHeader.toLowerCase().startsWith("bearer ")) {
    const token = authHeader.slice(7).trim();
    const expectedAudience = `${url.origin}${url.pathname}`;
    const peerResult = await verifyHarnessPeerJwt(
      token,
      expectedAudience,
      rawBody,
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
        response: problemJsonResponse({
          status: 401,
          code: "INVALID_HARNESS_JWT",
          detail: peerResult.reason,
          traceparent,
        }),
      };
    }
    return { ok: true, mode: "peer", claims: peerResult.claims };
  }

  const access = await verifyCloudflareAccessRequest(request, env, { requireHuman: true });
  if (!access.ok) {
    return {
      ok: false,
      response: problemJsonResponse({
        status: access.status,
        code: access.status === 403 ? "FORBIDDEN" : "UNAUTHENTICATED",
        detail: access.reason,
        traceparent,
      }),
    };
  }
  return { ok: true, mode: "human", principal: access.principal };
}

async function authorizePeerAcl(
  env: Env,
  claims: VerifiedHarnessJwt,
  targetHostId: string,
  traceparent: string,
): Promise<{ ok: true; principal: AuthPrincipal } | { ok: false; response: Response }> {
  const aclRes = await getRegistry(env).fetch("https://registry.internal/internal/acl/check", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      callerHarnessId: claims.callerHarnessId,
      targetHarnessId: targetHostId,
      requestedSkill: "coding-session",
      jti: claims.jti,
      expSec: claims.exp,
    }),
  });
  if (!aclRes.ok) {
    const aclBody = (await aclRes.json().catch(() => ({}))) as { reason?: string };
    const isReplay = aclRes.status === 401;
    return {
      ok: false,
      response: problemJsonResponse({
        status: isReplay ? 401 : 403,
        code: isReplay ? "REPLAY_DETECTED" : "ACL_DENIED",
        detail: aclBody.reason || "Cross-host NOEMA envelope relay denied by ACL.",
        traceparent,
      }),
    };
  }
  return {
    ok: true,
    principal: {
      type: "harness",
      id: claims.callerHarnessId,
      scopes: ["a2a:invoke", "noema:envelope"],
      authIat: claims.iat,
      jti: claims.jti,
    },
  };
}

async function resolveTargetHostOrProblem(params: {
  env: Env;
  explicitHostId?: string;
  locusId?: string;
  traceparent: string;
}): Promise<{ ok: true; hostId: string } | { ok: false; response: Response }> {
  const { env, explicitHostId, locusId, traceparent } = params;
  let candidate = explicitHostId?.trim() || "";

  if (!candidate && locusId) {
    candidate = (await resolveLocusOwnerHost(env, locusId)) ?? "";
  }

  if (!candidate) {
    const agg = await fetchAggregatedTopology(env);
    if (agg.topology.primeLocusId && agg.locusOwners[agg.topology.primeLocusId]) {
      candidate = agg.locusOwners[agg.topology.primeLocusId]!;
    } else if (agg.onlineHostIds.length > 0) {
      candidate = agg.onlineHostIds[0]!;
    }
  }

  if (!candidate) {
    return {
      ok: false,
      response: problemJsonResponse({
        status: 503,
        code: "NO_ONLINE_NOEMA_HOST",
        detail: "No online NOEMA harness is currently connected to the Relay Hub.",
        traceparent,
      }),
    };
  }

  const host = await fetchHarnessRecord(env, candidate);
  if (!host) {
    return {
      ok: false,
      response: problemJsonResponse({
        status: 404,
        code: "HOST_NOT_FOUND",
        detail: `Target NOEMA host '${candidate}' is not enrolled.`,
        traceparent,
      }),
    };
  }
  if (host.revokedAt !== null) {
    return {
      ok: false,
      response: problemJsonResponse({
        status: 403,
        code: "HARNESS_REVOKED",
        detail: `Target NOEMA host '${candidate}' has been revoked.`,
        traceparent,
      }),
    };
  }
  return { ok: true, hostId: host.harnessId };
}

function parseOptionalJsonObject(
  rawBody: Uint8Array,
  traceparent: string,
  label: string,
): { ok: true; value: Record<string, unknown> } | { ok: false; response: Response } {
  if (rawBody.byteLength === 0) return { ok: true, value: {} };
  try {
    const parsed = JSON.parse(new TextDecoder().decode(rawBody)) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return {
        ok: false,
        response: problemJsonResponse({
          status: 400,
          code: "INVALID_JSON",
          detail: `${label} request body must be a JSON object.`,
          traceparent,
        }),
      };
    }
    return { ok: true, value: parsed as Record<string, unknown> };
  } catch {
    return {
      ok: false,
      response: problemJsonResponse({
        status: 400,
        code: "INVALID_JSON",
        detail: `${label} request body must be valid JSON.`,
        traceparent,
      }),
    };
  }
}

/**
 * Handles all `/api/{field,noema}/*` and `/api/v1/{field,noema}/*` routes.
 * Returns `null` if the path does not belong to the Animus Field namespace.
 */
export async function handleNoemaRoute(
  request: Request,
  env: Env,
  url: URL,
  traceparent: string,
): Promise<Response | null> {
  const path = url.pathname;
  const matchedPrefix = [
    "/api/v1/noema",
    "/api/noema",
    "/api/v1/field",
    "/api/field",
  ].find((prefix) => path.startsWith(`${prefix}/`));
  if (!matchedPrefix) {
    return null;
  }
  const method = request.method.toUpperCase();
  const subPath = path.slice(matchedPrefix.length);

  // 1. GET /api/noema/topology | GET /api/v1/noema/topology
  if (method === "GET" && subPath === "/topology") {
    const auth = await requireHumanCaller(request, env, traceparent);
    if (!auth.ok) return auth.response;
    const { topology } = await fetchAggregatedTopology(env);
    return jsonResponse(topology, 200);
  }

  // 2. POST /api/noema/envelopes | POST /api/v1/noema/envelopes (Relay-Blind E2EE)
  if (method === "POST" && subPath === "/envelopes") {
    const rawBody = new Uint8Array(await request.arrayBuffer());
    const authPre = await authenticateEnvelopeCallerPreAcl({
      request,
      env,
      url,
      rawBody,
      traceparent,
    });
    if (!authPre.ok) return authPre.response;

    let parsedBody: unknown;
    try {
      parsedBody = JSON.parse(new TextDecoder().decode(rawBody));
    } catch {
      return problemJsonResponse({
        status: 400,
        code: "INVALID_JSON",
        detail: "NoemaSealedEnvelope request body must be valid JSON.",
        traceparent,
      });
    }

    const envCheck = validateNoemaEnvelopeHeader(parsedBody);
    if (!envCheck.ok) {
      return problemJsonResponse({
        status: 400,
        code: "INVALID_NOEMA_ENVELOPE",
        detail: envCheck.reason,
        traceparent,
      });
    }
    const envelope = envCheck.value;

    const explicitHost =
      request.headers.get("x-animus-target-host")?.trim() ||
      url.searchParams.get("targetHostId")?.trim() ||
      undefined;
    const ownerHost = await resolveLocusOwnerHost(env, envelope.receiverLocusId);
    const targetHostId = ownerHost || explicitHost;
    if (!targetHostId) {
      return problemJsonResponse({
        status: 404,
        code: "LOCUS_NOT_FOUND",
        detail: `No enrolled NOEMA host owns receiver locus '${envelope.receiverLocusId}'.`,
        traceparent,
      });
    }

    const host = await fetchHarnessRecord(env, targetHostId);
    if (!host) {
      return problemJsonResponse({
        status: 404,
        code: "HOST_NOT_FOUND",
        detail: `Target NOEMA host '${targetHostId}' is not enrolled.`,
        traceparent,
      });
    }
    if (host.revokedAt !== null) {
      return problemJsonResponse({
        status: 403,
        code: "HARNESS_REVOKED",
        detail: `Target NOEMA host '${targetHostId}' has been revoked.`,
        traceparent,
      });
    }

    let principal: AuthPrincipal;
    if (authPre.mode === "peer") {
      const acl = await authorizePeerAcl(env, authPre.claims, targetHostId, traceparent);
      if (!acl.ok) return acl.response;
      principal = acl.principal;
    } else {
      principal = authPre.principal;
    }

    return getHarnessSession(env, targetHostId).fetch(
      "https://session.internal/internal/noema/envelopes",
      {
        method: "POST",
        headers: { "content-type": "application/json", traceparent },
        body: JSON.stringify({
          hostId: targetHostId,
          envelope,
          caller: toRelayCaller(principal),
          traceparent,
        }),
      },
    );
  }

  // 3. POST /api/noema/loci/spawn | POST /api/v1/noema/loci/spawn (Human-only)
  if (method === "POST" && subPath === "/loci/spawn") {
    const auth = await requireHumanCaller(request, env, traceparent);
    if (!auth.ok) return auth.response;

    const rawBody = new Uint8Array(await request.arrayBuffer());
    const parsed = parseOptionalJsonObject(rawBody, traceparent, "LocusSpawnRequest");
    if (!parsed.ok) return parsed.response;

    const spawnCheck = validateLocusSpawnRequest(parsed.value);
    if (!spawnCheck.ok) {
      return problemJsonResponse({
        status: 400,
        code: "INVALID_SPAWN_REQUEST",
        detail: spawnCheck.reason,
        traceparent,
      });
    }

    const target = await resolveTargetHostOrProblem({
      env,
      explicitHostId: spawnCheck.value.targetHostId || url.searchParams.get("targetHostId") || undefined,
      locusId: spawnCheck.value.parentLocusId,
      traceparent,
    });
    if (!target.ok) return target.response;

    return getHarnessSession(env, target.hostId).fetch(
      "https://session.internal/internal/noema/control",
      {
        method: "POST",
        headers: { "content-type": "application/json", traceparent },
        body: JSON.stringify({
          hostId: target.hostId,
          op: "spawn",
          payload: spawnCheck.value,
          caller: toRelayCaller(auth.principal),
          traceparent,
        }),
      },
    );
  }

  // 4. POST /api/noema/loci/:locusId/promote | /api/v1/noema/loci/:locusId/promote (Human-only)
  const promoteMatch = subPath.match(/^\/loci\/([^/]+)\/promote$/);
  if (method === "POST" && promoteMatch) {
    const auth = await requireHumanCaller(request, env, traceparent);
    if (!auth.ok) return auth.response;
    const locusId = decodeURIComponent(promoteMatch[1]!);

    const rawBody = new Uint8Array(await request.arrayBuffer());
    const parsed = parseOptionalJsonObject(rawBody, traceparent, "LocusPromoteRequest");
    if (!parsed.ok) return parsed.response;
    const body = parsed.value as LocusPromoteRequest;

    const target = await resolveTargetHostOrProblem({
      env,
      explicitHostId:
        (typeof body.targetHostId === "string" ? body.targetHostId : undefined) ||
        url.searchParams.get("targetHostId") ||
        undefined,
      locusId,
      traceparent,
    });
    if (!target.ok) return target.response;

    return getHarnessSession(env, target.hostId).fetch(
      "https://session.internal/internal/noema/control",
      {
        method: "POST",
        headers: { "content-type": "application/json", traceparent },
        body: JSON.stringify({
          hostId: target.hostId,
          op: "promote",
          locusId,
          payload: {
            drainPreviousPrime: body.drainPreviousPrime !== false,
            ...(typeof body.reason === "string" && body.reason.trim()
              ? { reason: body.reason.trim() }
              : {}),
          } satisfies LocusPromoteRequest,
          caller: toRelayCaller(auth.principal),
          traceparent,
        }),
      },
    );
  }

  // 5. POST /api/noema/loci/:locusId/retire | /api/v1/noema/loci/:locusId/retire (Human-only)
  const retireMatch = subPath.match(/^\/loci\/([^/]+)\/retire$/);
  if (method === "POST" && retireMatch) {
    const auth = await requireHumanCaller(request, env, traceparent);
    if (!auth.ok) return auth.response;
    const locusId = decodeURIComponent(retireMatch[1]!);

    const rawBody = new Uint8Array(await request.arrayBuffer());
    const parsed = parseOptionalJsonObject(rawBody, traceparent, "LocusRetireRequest");
    if (!parsed.ok) return parsed.response;
    const body = parsed.value as LocusRetireRequest;

    const target = await resolveTargetHostOrProblem({
      env,
      explicitHostId:
        (typeof body.targetHostId === "string" ? body.targetHostId : undefined) ||
        url.searchParams.get("targetHostId") ||
        undefined,
      locusId,
      traceparent,
    });
    if (!target.ok) return target.response;

    return getHarnessSession(env, target.hostId).fetch(
      "https://session.internal/internal/noema/control",
      {
        method: "POST",
        headers: { "content-type": "application/json", traceparent },
        body: JSON.stringify({
          hostId: target.hostId,
          op: "retire",
          locusId,
          payload: {
            drainActiveSessions: body.drainActiveSessions !== false,
            ...(typeof body.reason === "string" && body.reason.trim()
              ? { reason: body.reason.trim() }
              : {}),
          } satisfies LocusRetireRequest,
          caller: toRelayCaller(auth.principal),
          traceparent,
        }),
      },
    );
  }

  // 6. POST /api/noema/mitosis | POST /api/v1/noema/mitosis (Human-only)
  if (method === "POST" && subPath === "/mitosis") {
    const auth = await requireHumanCaller(request, env, traceparent);
    if (!auth.ok) return auth.response;

    const rawBody = new Uint8Array(await request.arrayBuffer());
    const parsed = parseOptionalJsonObject(rawBody, traceparent, "MitosisUpgradeRequest");
    if (!parsed.ok) return parsed.response;
    const body = parsed.value as MitosisUpgradeRequest;

    const target = await resolveTargetHostOrProblem({
      env,
      explicitHostId:
        (typeof body.targetHostId === "string" ? body.targetHostId : undefined) ||
        url.searchParams.get("targetHostId") ||
        undefined,
      traceparent,
    });
    if (!target.ok) return target.response;

    return getHarnessSession(env, target.hostId).fetch(
      "https://session.internal/internal/noema/control",
      {
        method: "POST",
        headers: { "content-type": "application/json", traceparent },
        body: JSON.stringify({
          hostId: target.hostId,
          op: "mitosis",
          payload: {
            ...(typeof body.targetVersion === "string" ? { targetVersion: body.targetVersion } : {}),
            ...(typeof body.targetHostId === "string" ? { targetHostId: body.targetHostId } : {}),
            ...(typeof body.targetBinaryPath === "string"
              ? { targetBinaryPath: body.targetBinaryPath }
              : {}),
            simulateCandidateFailure: body.simulateCandidateFailure === true,
            keepShadowStandby: body.keepShadowStandby !== false,
            ...(typeof body.reason === "string" && body.reason.trim()
              ? { reason: body.reason.trim() }
              : {}),
          } satisfies MitosisUpgradeRequest,
          caller: toRelayCaller(auth.principal),
          traceparent,
        }),
      },
    );
  }

  return problemJsonResponse({
    status: 404,
    code: "ROUTE_NOT_FOUND",
    detail: `Unknown NOEMA endpoint: ${method} ${path}`,
    traceparent,
  });
}
