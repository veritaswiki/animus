/**
 * Layer 5 Security: SSRF private-network blocking, strict CSP & HSTS headers, and redacting logger.
 */

export interface SsrfCheckResult {
  ok: boolean;
  reason?: string;
}

function parseIpv4Octets(hostname: string): [number, number, number, number] | null {
  const parts = hostname.split(".");
  if (parts.length !== 4) return null;
  const nums: number[] = [];
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) return null;
    // Reject leading zeroes (octal ambiguity)
    if (part.length > 1 && part.startsWith("0")) return null;
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) return null;
    nums.push(n);
  }
  return [nums[0]!, nums[1]!, nums[2]!, nums[3]!];
}

function isPrivateIpv4(octets: [number, number, number, number]): string | null {
  const [a, b] = octets;
  if (a === 0) return "0.0.0.0/8 unspecified network";
  if (a === 10) return "10.0.0.0/8 private RFC1918 network";
  if (a === 127) return "127.0.0.0/8 loopback network";
  if (a === 169 && b === 254) return "169.254.0.0/16 link-local/metadata network";
  if (a === 172 && b >= 16 && b <= 31) return "172.16.0.0/12 private RFC1918 network";
  if (a === 192 && b === 168) return "192.168.0.0/16 private RFC1918 network";
  if (a === 100 && b >= 64 && b <= 127) return "100.64.0.0/10 CGNAT/Tailscale private network";
  if (a === 198 && (b === 18 || b === 19)) return "198.18.0.0/15 benchmark network";
  if (a >= 224) return "224.0.0.0/4 multicast/reserved network";
  return null;
}

function isPrivateIpv6(rawHost: string): string | null {
  const host = rawHost.replace(/^\[|\]$/g, "").toLowerCase();
  if (!host.includes(":")) return null;

  if (host === "::1" || host === "::" || host === "0:0:0:0:0:0:0:1" || host === "0:0:0:0:0:0:0:0") {
    return "IPv6 loopback/unspecified address";
  }

  // IPv4-mapped IPv6 e.g. ::ffff:127.0.0.1 or ::ffff:7f00:1
  const mappedPrefix = "::ffff:";
  if (host.startsWith(mappedPrefix)) {
    const tail = host.slice(mappedPrefix.length);
    const v4 = parseIpv4Octets(tail);
    if (v4) {
      return isPrivateIpv4(v4) ?? "IPv4-mapped IPv6 address";
    }
    // Check hex form like 7f00:0001
    const hexParts = tail.split(":");
    if (hexParts.length === 2) {
      const hi = Number.parseInt(hexParts[0]!, 16);
      const lo = Number.parseInt(hexParts[1]!, 16);
      if (Number.isFinite(hi) && Number.isFinite(lo)) {
        const octets: [number, number, number, number] = [
          (hi >> 8) & 0xff,
          hi & 0xff,
          (lo >> 8) & 0xff,
          lo & 0xff,
        ];
        const reason = isPrivateIpv4(octets);
        if (reason) return `IPv4-mapped ${reason}`;
      }
    }
  }

  const firstHextet = host.split(":")[0] || "0";
  const firstVal = Number.parseInt(firstHextet, 16);
  if (Number.isFinite(firstVal)) {
    // fc00::/7 Unique Local Address (fc00..fdff)
    if ((firstVal & 0xfe00) === 0xfc00) {
      return "fc00::/7 IPv6 unique local address";
    }
    // fe80::/10 Link-Local
    if ((firstVal & 0xffc0) === 0xfe80) {
      return "fe80::/10 IPv6 link-local address";
    }
    // ff00::/8 Multicast
    if ((firstVal & 0xff00) === 0xff00) {
      return "ff00::/8 IPv6 multicast address";
    }
  }

  return null;
}

/**
 * Validates outbound webhook / push notification URLs against SSRF (A2A Section 13.2).
 * Requires HTTPS and rejects loopback, RFC1918, CGNAT/Tailscale, link-local, ULA, and local domains.
 */
export function validateSafeExternalUrl(rawUrl: string): SsrfCheckResult {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return { ok: false, reason: "Malformed URL" };
  }

  if (parsed.protocol !== "https:") {
    return { ok: false, reason: `Only https: URLs are permitted (got '${parsed.protocol}')` };
  }
  if (parsed.username || parsed.password) {
    return { ok: false, reason: "Embedded URL credentials are forbidden" };
  }

  const hostname = parsed.hostname.toLowerCase().replace(/\.$/, "");
  if (!hostname) {
    return { ok: false, reason: "URL hostname is empty" };
  }

  // Reject local hostnames and single-label internal names
  if (
    hostname === "localhost" ||
    hostname.endsWith(".localhost") ||
    hostname.endsWith(".local") ||
    hostname.endsWith(".internal") ||
    hostname.endsWith(".arpa") ||
    hostname === "metadata.google.internal"
  ) {
    return { ok: false, reason: `Forbidden local/internal hostname '${hostname}'` };
  }

  // Reject integer / hex / octal obfuscated IPv4 hostnames (e.g. 2130706433 or 0x7f000001)
  if (/^(?:0x[0-9a-f]+|\d+)$/i.test(hostname)) {
    return { ok: false, reason: "Numeric/hex obfuscated IP hostnames are forbidden" };
  }

  const ipv4 = parseIpv4Octets(hostname);
  if (ipv4) {
    const blocked = isPrivateIpv4(ipv4);
    if (blocked) {
      return { ok: false, reason: `SSRF blocked: target resolves to ${blocked}` };
    }
  }

  const ipv6Blocked = isPrivateIpv6(hostname);
  if (ipv6Blocked) {
    return { ok: false, reason: `SSRF blocked: target resolves to ${ipv6Blocked}` };
  }

  if (!hostname.includes(".") && !hostname.includes(":")) {
    return { ok: false, reason: "Single-label internal hostnames are forbidden" };
  }

  return { ok: true };
}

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

const SENSITIVE_KEY_PATTERN =
  /^(authorization|cf-access-client-secret|cf-access-jwt-assertion|cookie|set-cookie|ws-ticket|ticket|token|secret|password|credentials|privatekey|pkcs8|prompt|sig)$/i;

export function redactSensitiveData(value: unknown, depth = 0): unknown {
  if (depth > 8) return "[TRUNCATED]";
  if (value === null || value === undefined) return value;
  if (typeof value === "string") {
    if (/^Bearer\s+\S+/i.test(value)) return "Bearer [REDACTED]";
    if (value.includes("animus-ticket.")) {
      return value.replace(/animus-ticket\.[^\s,]+/g, "animus-ticket.[REDACTED]");
    }
    return value;
  }
  if (Array.isArray(value)) {
    return value.map((item) => redactSensitiveData(item, depth + 1));
  }
  if (typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      if (SENSITIVE_KEY_PATTERN.test(k)) {
        out[k] = "[REDACTED]";
      } else {
        out[k] = redactSensitiveData(v, depth + 1);
      }
    }
    return out;
  }
  return value;
}

export function logSecure(
  level: "info" | "warn" | "error",
  event: string,
  meta: Record<string, unknown> = {},
): void {
  const safeEntry = {
    ts: new Date().toISOString(),
    level,
    event,
    ...(redactSensitiveData(meta) as Record<string, unknown>),
  };
  const line = JSON.stringify(safeEntry);
  if (level === "error") {
    console.error(line);
  } else if (level === "warn") {
    console.warn(line);
  } else {
    console.log(line);
  }
}
