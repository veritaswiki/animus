/**
 * Outbound NAT-private daemon WebSocket relay ingress (`GET /relay/v1/connect`).
 */

import { getHarnessSession, jsonResponse } from "../lib/http.ts";
import type { Env } from "../types.ts";

export async function handleRelayConnect(
  request: Request,
  env: Env,
  url: URL,
): Promise<Response> {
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
