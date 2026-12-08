/**
 * Control Plane REST API & Console WebSocket routes (`/api/v1/*`).
 */

import { A2A_METHODS, A2A_WIRE_VERSION, EXTENSIONS, type AgentCard } from "../../../../../web/app/src/shared/a2a.ts";
import {
  fetchHarnessRecord,
  getHarnessSession,
  getRegistry,
  jsonResponse,
  safeJsonParse,
  toRelayCaller,
} from "../lib/http.ts";
import { verifyCloudflareAccessRequest } from "../security/access.ts";
import { isUnsafeDevNoAuthEnabled, normalizeEnvironment } from "../security/env.ts";
import type { Env, HarnessRecord } from "../types.ts";
import { parseWsTicketFromSubprotocol } from "../ws-compat.ts";

const ALLOWED_OPS = new Set(["ops.status", "ops.deploy", "ops.restart", "ops.rollback"]);

async function handleConsoleWsUpgrade(
  request: Request,
  env: Env,
  url: URL,
  path: string,
): Promise<Response> {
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
    return jsonResponse(
      { error: errBody.reason || "Invalid or expired WS ticket" },
      consumeRes.status,
    );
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

export async function handleConsoleApiRoute(
  request: Request,
  env: Env,
  url: URL,
): Promise<Response> {
  const path = url.pathname;
  const method = request.method.toUpperCase();

  // Daemon enrollment consumes a 5-min single-use token + Ed25519 PoP (no human Access JWT required)
  if (method === "POST" && path === "/api/v1/harnesses/enroll") {
    return getRegistry(env).fetch("https://registry.internal/internal/enroll", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: await request.text(),
    });
  }

  // Console / Fleet WebSockets authenticate via 30s single-use Sec-WebSocket-Protocol ticket
  if (
    method === "GET" &&
    (path === "/api/v1/fleet/ws" || /^\/api\/v1\/harnesses\/[^/]+\/ws$/.test(path))
  ) {
    return handleConsoleWsUpgrade(request, env, url, path);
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
    return getRegistry(env).fetch("https://registry.internal/internal/ws-tickets", {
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
      agents: h.agents ?? [],
      agentCard: safeJsonParse<AgentCard | null>(h.agentCardJson, null),
    }));
    return jsonResponse({ harnesses: enriched });
  }

  if (method === "POST" && path === "/api/v1/harnesses/enrollments") {
    const body = (await request.json().catch(() => ({}))) as {
      channel?: string;
      suggestedId?: string;
    };
    return getRegistry(env).fetch("https://registry.internal/internal/enrollments", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        channel: body.channel ?? "dev",
        suggestedId: body.suggestedId,
        createdBySub: human.id,
      }),
    });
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
    return res;
  }

  const approvalsListMatch = path.match(/^\/api\/v1\/harnesses\/([^/]+)\/approvals$/);
  if (method === "GET" && approvalsListMatch) {
    const harnessId = decodeURIComponent(approvalsListMatch[1]!);
    return getHarnessSession(env, harnessId).fetch("https://session.internal/internal/approvals");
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
    return getHarnessSession(env, harnessId).fetch(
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
  }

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
    if (!body.op || !ALLOWED_OPS.has(body.op)) {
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

    return getHarnessSession(env, harnessId).fetch("https://session.internal/internal/a2a", {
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
    });
  }

  if (path === "/api/v1/acl") {
    if (method === "GET") {
      return getRegistry(env).fetch("https://registry.internal/internal/acl");
    }
    if (method === "PUT") {
      const body = (await request.json().catch(() => ({}))) as Record<string, unknown>;
      return getRegistry(env).fetch("https://registry.internal/internal/acl", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ ...body, actorId: human.id }),
      });
    }
    if (method === "DELETE") {
      const deleteParams = new URLSearchParams(url.search);
      deleteParams.set("actorId", human.id);
      return getRegistry(env).fetch(
        `https://registry.internal/internal/acl?${deleteParams.toString()}`,
        { method: "DELETE" },
      );
    }
  }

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
    return getHarnessSession(env, body.targetHarnessId).fetch(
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
  }

  if (method === "GET" && path === "/api/v1/audit") {
    return getRegistry(env).fetch(`https://registry.internal/internal/audit${url.search}`);
  }

  if (path === "/api/v1/preferences" && (method === "GET" || method === "PATCH")) {
    const q = new URLSearchParams({ principalId: human.id });
    if (method === "GET") {
      return getRegistry(env).fetch(`https://registry.internal/internal/preferences?${q.toString()}`);
    }
    return getRegistry(env).fetch(
      `https://registry.internal/internal/preferences?${q.toString()}`,
      {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: await request.text(),
      },
    );
  }

  return jsonResponse({ error: `Not found: ${method} ${path}` }, 404);
}
