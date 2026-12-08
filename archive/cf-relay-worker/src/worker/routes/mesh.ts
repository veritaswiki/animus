/**
 * Multi-Host Multi-Agent Mesh Control Plane routes:
 * - `GET  /api/hosts` & `/api/v1/mesh/hosts`
 * - `GET  /api/hosts/:hostId/agents` & `/api/v1/mesh/hosts/:hostId/agents`
 * - `POST /api/mesh/dispatch` & `/api/v1/mesh/dispatch`
 * - `POST /api/mesh/sessions/:hostId/:sessionId/:action` & `/api/v1/mesh/sessions/:hostId/:sessionId/:action`
 * - `POST /api/mesh/hosts/:hostId/hot-reload` & `/api/v1/mesh/hosts/:hostId/hot-reload`
 *
 * Enforces strict Cloudflare Access (human-only) OR Ed25519 Harness Peer JWT (`b256` + `jti` + ACL),
 * Epoch Fencing inside `HarnessSessionDO`, RFC 9457 `application/problem+json` error payloads,
 * and W3C Trace Context `traceparent` propagation.
 */

import { ANIMUS_VERSION } from "../../../../../web/app/src/shared/a2a.ts";
import {
  isAcpProviderKind,
  isMeshControlAction,
  type AcpProviderKind,
  type HotReloadRequest,
  type MeshAgentDescriptor,
  type MeshAgentsResponse,
  type MeshControlAction,
  type MeshDispatchRequest,
  type MeshHostSummary,
  type MeshHostsResponse,
  type MeshSessionControlRequest,
} from "../../../../../web/app/src/shared/mesh.ts";
import {
  fetchHarnessRecord,
  getHarnessSession,
  getRegistry,
  jsonResponse,
  problemJsonResponse,
  toRelayCaller,
} from "../lib/http.ts";
import { verifyCloudflareAccessRequest } from "../security/access.ts";
import { verifyHarnessPeerJwt } from "../security/crypto.ts";
import type { AuthPrincipal, Env, HarnessRecord } from "../types.ts";

const ACTIONS_REQUIRING_PROMPT: ReadonlySet<MeshControlAction> = new Set(["prompt", "steer"]);

async function authenticateMeshCaller(params: {
  request: Request;
  env: Env;
  url: URL;
  rawBody: Uint8Array;
  targetHostId?: string;
  allowPeerHarness: boolean;
  traceparent: string;
}): Promise<{ ok: true; principal: AuthPrincipal } | { ok: false; response: Response }> {
  const { request, env, url, rawBody, targetHostId, allowPeerHarness, traceparent } = params;
  const authHeader = request.headers.get("authorization")?.trim() ?? "";

  if (authHeader.toLowerCase().startsWith("bearer ")) {
    if (!allowPeerHarness || !targetHostId) {
      return {
        ok: false,
        response: problemJsonResponse({
          status: 403,
          code: "HUMAN_REQUIRED",
          detail: "This Mesh operation requires an authenticated human Cloudflare Access session.",
          traceparent,
        }),
      };
    }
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

    const aclRes = await getRegistry(env).fetch("https://registry.internal/internal/acl/check", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        callerHarnessId: peerResult.claims.callerHarnessId,
        targetHarnessId: targetHostId,
        requestedSkill: "coding-session",
        jti: peerResult.claims.jti,
        expSec: peerResult.claims.exp,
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
          detail: aclBody.reason || "Cross-host Mesh call denied by ACL.",
          traceparent,
        }),
      };
    }

    return {
      ok: true,
      principal: {
        type: "harness",
        id: peerResult.claims.callerHarnessId,
        scopes: ["a2a:invoke", "mesh:control"],
        authIat: peerResult.claims.iat,
        jti: peerResult.claims.jti,
      },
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

function hasForbiddenCustomAgentFlag(metadata?: Record<string, unknown>): boolean {
  if (!metadata || typeof metadata !== "object") return false;
  if (metadata.customAgentFlag || metadata.custom_agent_flag) return true;
  const serialized = JSON.stringify(metadata);
  return /(?:^|[\s"'])--agent(?:$|[\s="'\\])/i.test(serialized);
}

function resolveTargetAgent(
  host: HarnessRecord,
  requestedAgentId?: string,
  requestedProvider?: AcpProviderKind,
):
  | { ok: true; agentId: string; provider: AcpProviderKind; descriptor: MeshAgentDescriptor | null }
  | { ok: false; status: number; code: string; detail: string } {
  const agents = host.agents ?? [];

  if (requestedAgentId) {
    const exact = agents.find((a) => a.agentId === requestedAgentId);
    if (exact) {
      if (!exact.available || exact.status === "offline") {
        return {
          ok: false,
          status: 503,
          code: "AGENT_OFFLINE",
          detail: `Target ACP agent '${requestedAgentId}' on host '${host.harnessId}' is offline.`,
        };
      }
      return { ok: true, agentId: exact.agentId, provider: exact.provider, descriptor: exact };
    }
    if (agents.length > 0) {
      return {
        ok: false,
        status: 404,
        code: "AGENT_NOT_FOUND",
        detail: `Agent '${requestedAgentId}' is not registered on host '${host.harnessId}'.`,
      };
    }
    return {
      ok: true,
      agentId: requestedAgentId,
      provider: requestedProvider ?? "antigravity",
      descriptor: null,
    };
  }

  if (requestedProvider) {
    const byProvider =
      agents.find((a) => a.provider === requestedProvider && a.available && a.status !== "offline") ??
      agents.find((a) => a.provider === requestedProvider);
    if (byProvider) {
      if (!byProvider.available || byProvider.status === "offline") {
        return {
          ok: false,
          status: 503,
          code: "AGENT_OFFLINE",
          detail: `ACP provider '${requestedProvider}' on host '${host.harnessId}' is currently offline.`,
        };
      }
      return {
        ok: true,
        agentId: byProvider.agentId,
        provider: byProvider.provider,
        descriptor: byProvider,
      };
    }
    if (agents.length > 0) {
      return {
        ok: false,
        status: 404,
        code: "AGENT_NOT_FOUND",
        detail: `No '${requestedProvider}' ACP agent discovered on host '${host.harnessId}'.`,
      };
    }
    return {
      ok: true,
      agentId: `${host.harnessId}:${requestedProvider}`,
      provider: requestedProvider,
      descriptor: null,
    };
  }

  const firstReady = agents.find((a) => a.available && a.status !== "offline") ?? agents[0];
  if (firstReady) {
    return {
      ok: true,
      agentId: firstReady.agentId,
      provider: firstReady.provider,
      descriptor: firstReady,
    };
  }

  return {
    ok: true,
    agentId: `${host.harnessId}:antigravity`,
    provider: "antigravity",
    descriptor: null,
  };
}

function toMeshHostSummary(h: HarnessRecord, origin: string): MeshHostSummary {
  const agents =
    h.status === "online"
      ? h.agents
      : h.agents.map((a) => ({ ...a, available: false, status: "offline" as const }));
  const activeSessionCount = agents.reduce((acc, a) => acc + (a.activeSessions || 0), 0);
  return {
    hostId: h.harnessId,
    hostname: h.displayName || h.harnessId,
    os: "unknown",
    arch: "unknown",
    channel: h.channel,
    version: h.health?.daemonVersion || ANIMUS_VERSION,
    online: h.status === "online",
    transport: "relay_ws",
    endpointUrl: `${origin}/a2a/${encodeURIComponent(h.harnessId)}`,
    lastSeenAt: new Date(h.lastSeenAt ?? h.createdAt ?? Date.now()).toISOString(),
    agents,
    activeSessionCount: Math.max(activeSessionCount, h.health?.activeTasks ?? 0),
  };
}

async function dispatchResolvedMeshCommand(params: {
  request: Request;
  env: Env;
  url: URL;
  traceparent: string;
  rawBody: Uint8Array;
  targetHostId: string;
  action: MeshControlAction;
  targetProvider?: unknown;
  targetAgentId?: string;
  sessionId?: string;
  prompt?: string;
  cwd?: string;
  metadata?: Record<string, unknown>;
  asyncMode?: boolean;
}): Promise<Response> {
  const { request, env, url, traceparent, rawBody, targetHostId, action } = params;

  const auth = await authenticateMeshCaller({
    request,
    env,
    url,
    rawBody,
    targetHostId,
    allowPeerHarness: true,
    traceparent,
  });
  if (!auth.ok) return auth.response;

  let provider: AcpProviderKind | undefined;
  if (params.targetProvider !== undefined) {
    if (!isAcpProviderKind(params.targetProvider)) {
      return problemJsonResponse({
        status: 400,
        code: "INVALID_PROVIDER",
        detail: `Unsupported targetProvider '${String(params.targetProvider)}'.`,
        traceparent,
      });
    }
    provider = params.targetProvider;
  }

  if (ACTIONS_REQUIRING_PROMPT.has(action) && (!params.prompt || !params.prompt.trim())) {
    return problemJsonResponse({
      status: 400,
      code: "MISSING_PROMPT",
      detail: `Mesh control action '${action}' requires a non-empty 'prompt'.`,
      traceparent,
    });
  }

  const host = await fetchHarnessRecord(env, targetHostId);
  if (!host) {
    return problemJsonResponse({
      status: 404,
      code: "HOST_NOT_FOUND",
      detail: `Mesh host '${targetHostId}' is not enrolled.`,
      traceparent,
    });
  }
  if (host.revokedAt !== null) {
    return problemJsonResponse({
      status: 403,
      code: "HARNESS_REVOKED",
      detail: `Mesh host '${targetHostId}' has been revoked.`,
      traceparent,
    });
  }

  const resolved = resolveTargetAgent(host, params.targetAgentId?.trim(), provider);
  if (!resolved.ok) {
    return problemJsonResponse({
      status: resolved.status,
      code: resolved.code,
      detail: resolved.detail,
      traceparent,
    });
  }

  if (
    resolved.provider === "antigravity" &&
    hasForbiddenCustomAgentFlag(params.metadata)
  ) {
    return problemJsonResponse({
      status: 400,
      code: "FORBIDDEN_CUSTOM_AGENT_FLAG",
      detail: "Antigravity ACP strictly forbids passing custom '--agent' flags.",
      traceparent,
    });
  }

  if (action === "fork" && resolved.descriptor && !resolved.descriptor.capabilities.forkSession) {
    return problemJsonResponse({
      status: 400,
      code: "UNSUPPORTED_CAPABILITY",
      detail: `ACP agent '${resolved.agentId}' (${resolved.provider}) does not support session fork.`,
      traceparent,
    });
  }

  const sessionId = params.sessionId?.trim() || `sess-${crypto.randomUUID().slice(0, 12)}`;
  return getHarnessSession(env, targetHostId).fetch(
    "https://session.internal/internal/mesh/dispatch",
    {
      method: "POST",
      headers: { "content-type": "application/json", traceparent },
      body: JSON.stringify({
        hostId: targetHostId,
        agentId: resolved.agentId,
        provider: resolved.provider,
        sessionId,
        action,
        prompt: params.prompt,
        cwd: params.cwd,
        metadata: params.metadata,
        asyncMode: params.asyncMode,
        caller: toRelayCaller(auth.principal),
        traceparent,
      }),
    },
  );
}

/**
 * Handles all `/api/hosts*`, `/api/mesh/*`, and `/api/v1/mesh/*` routes.
 * Returns `null` if the path does not belong to the Mesh namespace.
 */
export async function handleMeshRoute(
  request: Request,
  env: Env,
  url: URL,
  traceparent: string,
): Promise<Response | null> {
  const path = url.pathname;
  const method = request.method.toUpperCase();

  // 1. GET /api/hosts | GET /api/v1/mesh/hosts
  if (method === "GET" && (path === "/api/hosts" || path === "/api/v1/mesh/hosts")) {
    const auth = await authenticateMeshCaller({
      request,
      env,
      url,
      rawBody: new Uint8Array(0),
      allowPeerHarness: false,
      traceparent,
    });
    if (!auth.ok) return auth.response;

    const res = await getRegistry(env).fetch("https://registry.internal/internal/harnesses");
    const data = (await res.json()) as { harnesses: HarnessRecord[] };
    const hosts = data.harnesses.map((h) => toMeshHostSummary(h, url.origin));
    const payload: MeshHostsResponse = {
      localHostId: "relay-hub",
      hosts,
      totalAgents: hosts.reduce((acc, h) => acc + h.agents.length, 0),
      onlineHosts: hosts.filter((h) => h.online).length,
    };
    return jsonResponse(payload);
  }

  // 2. GET /api/hosts/:hostId/agents | GET /api/v1/mesh/hosts/:hostId/agents
  const agentsMatch = path.match(/^\/api(?:\/v1\/mesh)?\/hosts\/([^/]+)\/agents$/);
  if (method === "GET" && agentsMatch) {
    const hostId = decodeURIComponent(agentsMatch[1]!);
    const auth = await authenticateMeshCaller({
      request,
      env,
      url,
      rawBody: new Uint8Array(0),
      targetHostId: hostId,
      allowPeerHarness: true,
      traceparent,
    });
    if (!auth.ok) return auth.response;

    const regRes = await getRegistry(env).fetch(
      `https://registry.internal/internal/harnesses/${encodeURIComponent(hostId)}/agents`,
    );
    if (!regRes.ok) {
      return problemJsonResponse({
        status: 404,
        code: "HOST_NOT_FOUND",
        detail: `Mesh host '${hostId}' not found.`,
        traceparent,
      });
    }
    const regData = (await regRes.json()) as {
      hostId: string;
      agents: MeshAgentDescriptor[];
    };
    const payload: MeshAgentsResponse = {
      hostId: regData.hostId,
      agents: regData.agents,
    };
    return jsonResponse(payload);
  }

  // 3. POST /api/mesh/dispatch | POST /api/v1/mesh/dispatch
  if (method === "POST" && (path === "/api/mesh/dispatch" || path === "/api/v1/mesh/dispatch")) {
    const rawBody = new Uint8Array(await request.arrayBuffer());
    let body: MeshDispatchRequest & { async?: boolean };
    try {
      body = JSON.parse(new TextDecoder().decode(rawBody)) as MeshDispatchRequest & {
        async?: boolean;
      };
    } catch {
      return problemJsonResponse({
        status: 400,
        code: "INVALID_JSON",
        detail: "Request body must be valid JSON.",
        traceparent,
      });
    }

    const targetHostId = typeof body?.targetHostId === "string" ? body.targetHostId.trim() : "";
    if (!targetHostId) {
      return problemJsonResponse({
        status: 400,
        code: "MISSING_TARGET_HOST",
        detail: "Field 'targetHostId' is required.",
        traceparent,
      });
    }

    const rawAction = body.action ?? "prompt";
    if (!isMeshControlAction(rawAction)) {
      return problemJsonResponse({
        status: 400,
        code: "INVALID_ACTION",
        detail: `Unsupported Mesh action '${String(rawAction)}'. Expected one of: prompt, steer, interrupt, fork, attach, cancel.`,
        traceparent,
      });
    }

    return dispatchResolvedMeshCommand({
      request,
      env,
      url,
      traceparent,
      rawBody,
      targetHostId,
      action: rawAction,
      targetProvider: body.targetProvider,
      targetAgentId: body.targetAgentId,
      sessionId: body.sessionId,
      prompt: body.prompt,
      cwd: body.cwd,
      metadata: body.metadata,
      asyncMode: body.async === true || url.searchParams.get("mode") === "async",
    });
  }

  // 4. POST /api/mesh/sessions/:hostId/:sessionId/:action | /api/v1/mesh/sessions/:hostId/:sessionId/:action
  const sessionCtrlMatch = path.match(
    /^\/api(?:\/v1)?\/mesh\/sessions\/([^/]+)\/([^/]+)\/([^/]+)$/,
  );
  if (method === "POST" && sessionCtrlMatch) {
    const hostId = decodeURIComponent(sessionCtrlMatch[1]!);
    const sessionId = decodeURIComponent(sessionCtrlMatch[2]!);
    const actionRaw = decodeURIComponent(sessionCtrlMatch[3]!);
    if (!isMeshControlAction(actionRaw)) {
      return problemJsonResponse({
        status: 400,
        code: "INVALID_ACTION",
        detail: `Unsupported session control action '${actionRaw}'. Expected one of: prompt, steer, interrupt, fork, attach, cancel.`,
        traceparent,
      });
    }

    const rawBody = new Uint8Array(await request.arrayBuffer());
    let body: MeshSessionControlRequest & { async?: boolean } = {};
    if (rawBody.byteLength > 0) {
      try {
        body = JSON.parse(new TextDecoder().decode(rawBody)) as MeshSessionControlRequest & {
          async?: boolean;
        };
      } catch {
        return problemJsonResponse({
          status: 400,
          code: "INVALID_JSON",
          detail: "Session control request body must be valid JSON.",
          traceparent,
        });
      }
    }

    return dispatchResolvedMeshCommand({
      request,
      env,
      url,
      traceparent,
      rawBody,
      targetHostId: hostId,
      action: actionRaw,
      targetProvider: body.targetProvider,
      targetAgentId: body.targetAgentId,
      sessionId,
      prompt: body.prompt,
      cwd: body.cwd,
      metadata: body.metadata,
      asyncMode: body.async === true || url.searchParams.get("mode") === "async",
    });
  }

  // 5. POST /api/mesh/hosts/:hostId/hot-reload | /api/v1/mesh/hosts/:hostId/hot-reload
  const hotReloadMatch = path.match(/^\/api(?:\/v1)?\/mesh\/hosts\/([^/]+)\/hot-reload$/);
  if (method === "POST" && hotReloadMatch) {
    const hostId = decodeURIComponent(hotReloadMatch[1]!);
    const rawBody = new Uint8Array(await request.arrayBuffer());
    const auth = await authenticateMeshCaller({
      request,
      env,
      url,
      rawBody,
      targetHostId: hostId,
      allowPeerHarness: false,
      traceparent,
    });
    if (!auth.ok) return auth.response;

    let body: HotReloadRequest = {};
    if (rawBody.byteLength > 0) {
      try {
        body = JSON.parse(new TextDecoder().decode(rawBody)) as HotReloadRequest;
      } catch {
        return problemJsonResponse({
          status: 400,
          code: "INVALID_JSON",
          detail: "Hot-reload request body must be valid JSON.",
          traceparent,
        });
      }
    }

    const host = await fetchHarnessRecord(env, hostId);
    if (!host) {
      return problemJsonResponse({
        status: 404,
        code: "HOST_NOT_FOUND",
        detail: `Mesh host '${hostId}' is not enrolled.`,
        traceparent,
      });
    }

    return getHarnessSession(env, hostId).fetch(
      "https://session.internal/internal/mesh/hot-reload",
      {
        method: "POST",
        headers: { "content-type": "application/json", traceparent },
        body: JSON.stringify({
          hostId,
          request: body,
          caller: toRelayCaller(auth.principal),
          traceparent,
        }),
      },
    );
  }

  if (path.startsWith("/api/hosts") || path.startsWith("/api/mesh/") || path.startsWith("/api/v1/mesh/")) {
    return problemJsonResponse({
      status: 404,
      code: "ROUTE_NOT_FOUND",
      detail: `Unknown Mesh endpoint: ${method} ${path}`,
      traceparent,
    });
  }

  return null;
}
