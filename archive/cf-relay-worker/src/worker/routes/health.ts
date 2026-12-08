/**
 * Public discovery & health routes:
 * - `GET /healthz`
 * - `GET /.well-known/jwks.json`
 * - `GET /.well-known/agent-card.json`
 */

import {
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_SPEC_RELEASE,
  A2A_WIRE_VERSION,
  buildHubAgentCard,
} from "../../../../../web/app/src/shared/a2a.ts";
import { getRegistry, jsonResponse, respondWithEtag } from "../lib/http.ts";
import { resolveHubSigner } from "../security/crypto.ts";
import { normalizeEnvironment } from "../security/env.ts";
import { logSecure } from "../security/logger.ts";
import type { Env, HarnessRecord } from "../types.ts";

export function handleHealthz(env: Env): Response {
  return jsonResponse({
    ok: true,
    service: "animus-relay-hub",
    a2aVersion: A2A_WIRE_VERSION,
    specRelease: A2A_SPEC_RELEASE,
    environment: normalizeEnvironment(env),
  });
}

export async function handleWellKnownJwks(env: Env): Promise<Response> {
  const signer = await resolveHubSigner(env);
  const keys = signer ? [signer.getPublicKeyInfo().jwk] : [];
  return new Response(JSON.stringify({ keys }), {
    status: 200,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "public, max-age=300",
    },
  });
}

export async function handleHubAgentCard(request: Request, env: Env, url: URL): Promise<Response> {
  let onlineHarnesses: Array<{ harnessId: string; displayName: string; channel: "dev" | "stable" }> =
    [];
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
  } catch (err) {
    logSecure("warn", "hub.agent_card.registry_unavailable", {
      message: err instanceof Error ? err.message : String(err),
    });
  }

  const card = buildHubAgentCard(url.origin, onlineHarnesses);
  return respondWithEtag(request, JSON.stringify(card), {
    contentType: `${A2A_MEDIA_TYPE}; charset=utf-8`,
    cacheControl: "public, max-age=300",
    extraHeaders: { [A2A_HEADER_VERSION]: A2A_WIRE_VERSION },
  });
}
