/**
 * Layer 5 Security: Strict HTTP security headers & SPA Content-Security-Policy.
 */

export const APP_SPA_CSP = [
  "default-src 'self'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self' data: blob:",
  "font-src 'self' data:",
  "connect-src 'self' wss: https:",
  "frame-src 'self'",
  "frame-ancestors 'none'",
  "object-src 'none'",
  "base-uri 'self'",
  "form-action 'self'",
].join("; ");

const TRACEPARENT_RE = /^00-(?!0{32})[0-9a-f]{32}-(?!0{16})[0-9a-f]{16}-[0-9a-f]{2}$/;

function randomHex(byteLen: number): string {
  const bytes = new Uint8Array(byteLen);
  crypto.getRandomValues(bytes);
  let out = "";
  for (let i = 0; i < bytes.length; i += 1) {
    out += bytes[i]!.toString(16).padStart(2, "0");
  }
  return out;
}

/** Validates an incoming W3C `traceparent` or mints a compliant `00-<32hex>-<16hex>-01` value. */
export function resolveTraceparent(incoming: string | null): string {
  if (incoming && TRACEPARENT_RE.test(incoming.trim())) {
    return incoming.trim();
  }
  return `00-${randomHex(16)}-${randomHex(8)}-01`;
}

export function applySecurityHeaders(
  response: Response,
  options?: { isHtml?: boolean; allowCache?: boolean; traceparent?: string },
): Response {
  // Never wrap or reconstruct 101 Switching Protocols WebSocket upgrade responses.
  if (response.status === 101) {
    return response;
  }

  const headers = new Headers(response.headers);
  headers.set("strict-transport-security", "max-age=31536000; includeSubDomains");
  headers.set("x-content-type-options", "nosniff");
  headers.set("x-frame-options", "DENY");
  headers.set("referrer-policy", "no-referrer");
  headers.set("permissions-policy", "camera=(), microphone=(), geolocation=()");
  headers.set("cross-origin-opener-policy", "same-origin");
  headers.set("cross-origin-resource-policy", "same-origin");
  if (options?.traceparent) {
    headers.set("traceparent", options.traceparent);
  }

  if (options?.isHtml) {
    headers.set("content-security-policy", APP_SPA_CSP);
  }
  if (!options?.allowCache && !headers.has("cache-control")) {
    headers.set("cache-control", "no-store");
  }

  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}
