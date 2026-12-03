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

export function applySecurityHeaders(
  response: Response,
  options?: { isHtml?: boolean; allowCache?: boolean },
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
