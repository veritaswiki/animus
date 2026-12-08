/**
 * Animus Relay Hub & Web Console Worker (`app.animus.wiki`).
 *
 * Thin top-level router delegating to deep domain route modules with a single
 * outer security-header wrapper (automatically skipping 101 WebSocket upgrades).
 */

import { AGENT_CARD_WELL_KNOWN_PATH } from "../../../../web/app/src/shared/a2a.ts";
import { HarnessSessionDO } from "./do/harness-session-do.ts";
import { RegistryDO } from "./do/registry-do.ts";
import { jsonResponse } from "./lib/http.ts";
import {
  handleHttpRestA2a,
  handleJsonRpcA2a,
  handlePerHarnessAgentCard,
} from "./routes/a2a.ts";
import { handleConsoleApiRoute } from "./routes/console.ts";
import { handleHealthz, handleHubAgentCard, handleWellKnownJwks } from "./routes/health.ts";
import { handleMeshRoute } from "./routes/mesh.ts";
import { handleNoemaRoute } from "./routes/noema.ts";
import { handleRelayConnect } from "./routes/relay.ts";
import { applySecurityHeaders, resolveTraceparent } from "./security/headers.ts";
import { logSecure } from "./security/logger.ts";
import type { Env } from "./types.ts";

export { HarnessSessionDO, RegistryDO };

async function routeRequest(
  request: Request,
  env: Env,
  url: URL,
  traceparent: string,
): Promise<{ response: Response; isHtml?: boolean; allowCache?: boolean }> {
  const path = url.pathname;
  const method = request.method.toUpperCase();

  if (method === "GET" && path === "/healthz") {
    return { response: handleHealthz(env) };
  }

  if (method === "GET" && path === "/.well-known/jwks.json") {
    return { response: await handleWellKnownJwks(env), allowCache: true };
  }

  if (method === "GET" && path === AGENT_CARD_WELL_KNOWN_PATH) {
    return { response: await handleHubAgentCard(request, env, url), allowCache: true };
  }

  if (method === "GET" && path === "/relay/v1/connect") {
    return { response: await handleRelayConnect(request, env, url) };
  }

  const cardMatch = path.match(/^\/a2a\/([^/]+)\/\.well-known\/agent-card\.json$/);
  if (method === "GET" && cardMatch) {
    const harnessId = decodeURIComponent(cardMatch[1]!);
    return { response: await handlePerHarnessAgentCard(request, env, harnessId), allowCache: true };
  }

  const jsonRpcMatch = path.match(/^\/a2a\/([^/]+)\/?$/);
  if (method === "POST" && jsonRpcMatch) {
    const harnessId = decodeURIComponent(jsonRpcMatch[1]!);
    return { response: await handleJsonRpcA2a(request, env, harnessId) };
  }

  const restMatch = path.match(/^\/a2a\/([^/]+)(\/.+)$/);
  if (restMatch) {
    const harnessId = decodeURIComponent(restMatch[1]!);
    const subPath = restMatch[2]!;
    return { response: await handleHttpRestA2a(request, env, harnessId, subPath) };
  }

  if (
    path === "/api/hosts" ||
    path.startsWith("/api/hosts/") ||
    path.startsWith("/api/mesh/") ||
    path.startsWith("/api/v1/mesh/")
  ) {
    const meshRes = await handleMeshRoute(request, env, url, traceparent);
    if (meshRes) return { response: meshRes };
  }

  if (
    path.startsWith("/api/noema/") ||
    path.startsWith("/api/v1/noema/") ||
    path.startsWith("/api/field/") ||
    path.startsWith("/api/v1/field/")
  ) {
    const noemaRes = await handleNoemaRoute(request, env, url, traceparent);
    if (noemaRes) return { response: noemaRes };
  }

  if (path.startsWith("/api/v1/")) {
    return { response: await handleConsoleApiRoute(request, env, url) };
  }

  if (env.ASSETS) {
    const assetRes = await env.ASSETS.fetch(request);
    const contentType = assetRes.headers.get("content-type") ?? "";
    const isHtml = contentType.includes("text/html");
    return { response: assetRes, isHtml, allowCache: !isHtml };
  }

  return { response: jsonResponse({ error: "Not found" }, 404) };
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const traceparent = resolveTraceparent(request.headers.get("traceparent"));
    try {
      const { response, isHtml, allowCache } = await routeRequest(request, env, url, traceparent);
      return applySecurityHeaders(response, { isHtml, allowCache, traceparent });
    } catch (err) {
      logSecure("error", "worker.unhandled_error", {
        path: url.pathname,
        method: request.method.toUpperCase(),
        traceparent,
        message: err instanceof Error ? err.message : String(err),
      });
      return applySecurityHeaders(jsonResponse({ error: "Internal Worker error" }, 500), {
        traceparent,
      });
    }
  },
};
