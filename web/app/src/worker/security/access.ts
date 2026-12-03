/**
 * Layer 1 Security: Cloudflare Zero Trust Access JWT (`Cf-Access-Jwt-Assertion`) JWKS verification.
 *
 * Zero runtime dependencies: verifies RS256, ES256, and EdDSA JWS signatures directly with WebCrypto.
 * - Production (`ENVIRONMENT === "production"` or unset) is ALWAYS fail-closed.
 * - `ANIMUS_DEV_UNSAFE_NO_AUTH === "true"` is ONLY honored when `ENVIRONMENT !== "production"`.
 * - Strictly distinguishes Human (`sub` present) vs Service Token (`!sub && common_name`);
 *   Service Tokens are NEVER permitted to perform human Guarded Diff approvals.
 */

import type { AuthPrincipal, Env } from "../types.ts";
import { base64UrlDecode, bytesToUtf8, toArrayBuffer, utf8ToBytes } from "./crypto.ts";

interface JwksDocument {
  keys: Array<JsonWebKey & { kid?: string; alg?: string; use?: string }>;
}

interface CachedJwks {
  fetchedAt: number;
  keys: JwksDocument["keys"];
}

const jwksCache = new Map<string, CachedJwks>();
const JWKS_TTL_MS = 5 * 60 * 1000;

export function clearJwksCache(): void {
  jwksCache.clear();
}

export function isUnsafeDevNoAuthEnabled(env: Env): boolean {
  const environment = (env.ENVIRONMENT ?? "production").trim().toLowerCase();
  if (environment === "production") {
    return false;
  }
  return env.ANIMUS_DEV_UNSAFE_NO_AUTH === "true";
}

export function extractAccessJwtFromRequest(request: Request): string | null {
  const headerToken = request.headers.get("cf-access-jwt-assertion")?.trim();
  if (headerToken) return headerToken;

  const cookieHeader = request.headers.get("cookie");
  if (!cookieHeader) return null;

  for (const part of cookieHeader.split(";")) {
    const eq = part.indexOf("=");
    if (eq <= 0) continue;
    const key = part.slice(0, eq).trim();
    if (key === "CF_Authorization") {
      const value = part.slice(eq + 1).trim();
      if (value) return decodeURIComponent(value);
    }
  }
  return null;
}

async function loadJwks(
  env: Env,
  forceRefresh: boolean,
  fetcher: typeof fetch = fetch,
): Promise<JwksDocument["keys"]> {
  if (env.CF_ACCESS_STATIC_JWKS) {
    const parsed = JSON.parse(env.CF_ACCESS_STATIC_JWKS) as JwksDocument;
    return Array.isArray(parsed.keys) ? parsed.keys : [];
  }

  const teamDomain = env.CF_ACCESS_TEAM_DOMAIN?.trim().replace(/\/+$/g, "");
  if (!teamDomain) {
    throw new Error("CF_ACCESS_TEAM_DOMAIN is not configured");
  }
  const url = `${teamDomain}/cdn-cgi/access/certs`;
  const existing = jwksCache.get(url);
  const now = Date.now();
  if (!forceRefresh && existing && now - existing.fetchedAt < JWKS_TTL_MS) {
    return existing.keys;
  }

  const res = await fetcher(url, {
    headers: { accept: "application/json" },
  });
  if (!res.ok) {
    throw new Error(`Failed to fetch Cloudflare Access JWKS (${res.status})`);
  }
  const doc = (await res.json()) as JwksDocument;
  const keys = Array.isArray(doc.keys) ? doc.keys : [];
  jwksCache.set(url, { fetchedAt: now, keys });
  return keys;
}

async function verifyJwtWithJwk(
  jwk: JsonWebKey,
  alg: string,
  signingInput: Uint8Array,
  signature: Uint8Array,
): Promise<boolean> {
  if (alg === "RS256") {
    const key = await crypto.subtle.importKey(
      "jwk",
      jwk,
      { name: "RSASSA-PKCS1-v1_5", hash: { name: "SHA-256" } },
      false,
      ["verify"],
    );
    return crypto.subtle.verify(
      { name: "RSASSA-PKCS1-v1_5" },
      key,
      toArrayBuffer(signature),
      toArrayBuffer(signingInput),
    );
  }
  if (alg === "ES256") {
    const key = await crypto.subtle.importKey(
      "jwk",
      jwk,
      { name: "ECDSA", namedCurve: "P-256" },
      false,
      ["verify"],
    );
    return crypto.subtle.verify(
      { name: "ECDSA", hash: { name: "SHA-256" } },
      key,
      toArrayBuffer(signature),
      toArrayBuffer(signingInput),
    );
  }
  if (alg === "EdDSA") {
    const key = await crypto.subtle.importKey("jwk", jwk, { name: "Ed25519" }, false, ["verify"]);
    return crypto.subtle.verify(
      { name: "Ed25519" },
      key,
      toArrayBuffer(signature),
      toArrayBuffer(signingInput),
    );
  }
  return false;
}

export type AccessVerifyResult =
  | { ok: true; principal: AuthPrincipal }
  | { ok: false; status: number; reason: string };

export async function verifyCloudflareAccessRequest(
  request: Request,
  env: Env,
  options?: {
    requireHuman?: boolean;
    nowSec?: number;
    fetcher?: typeof fetch;
  },
): Promise<AccessVerifyResult> {
  const nowSec = options?.nowSec ?? Math.floor(Date.now() / 1000);
  const requireHuman = options?.requireHuman ?? false;

  if (isUnsafeDevNoAuthEnabled(env)) {
    const devSub = request.headers.get("x-animus-dev-user")?.trim() || "dev-local-operator";
    return {
      ok: true,
      principal: {
        type: "human",
        id: devSub,
        email: "dev@animus.wiki",
        scopes: ["a2a:invoke", "ops:read", "ops:admin", "approval:decide"],
        authIat: nowSec,
      },
    };
  }

  const teamDomain = env.CF_ACCESS_TEAM_DOMAIN?.trim().replace(/\/+$/g, "");
  const expectedAud = env.CF_ACCESS_AUD?.trim();
  if (!teamDomain || !expectedAud) {
    return {
      ok: false,
      status: 401,
      reason: "Cloudflare Access authentication is required (CF_ACCESS_TEAM_DOMAIN / CF_ACCESS_AUD not configured)",
    };
  }

  const token = extractAccessJwtFromRequest(request);
  if (!token) {
    return {
      ok: false,
      status: 401,
      reason: "Missing Cloudflare Access JWT assertion (Cf-Access-Jwt-Assertion or CF_Authorization)",
    };
  }

  const segments = token.split(".");
  if (segments.length !== 3) {
    return { ok: false, status: 401, reason: "Malformed Cloudflare Access JWT" };
  }
  const [headerB64, payloadB64, sigB64] = segments as [string, string, string];

  let header: Record<string, unknown>;
  let payload: Record<string, unknown>;
  try {
    header = JSON.parse(bytesToUtf8(base64UrlDecode(headerB64))) as Record<string, unknown>;
    payload = JSON.parse(bytesToUtf8(base64UrlDecode(payloadB64))) as Record<string, unknown>;
  } catch {
    return { ok: false, status: 401, reason: "Invalid JWT JSON encoding" };
  }

  const alg = typeof header.alg === "string" ? header.alg : "";
  if (alg !== "RS256" && alg !== "ES256" && alg !== "EdDSA") {
    return { ok: false, status: 401, reason: `Unsupported Access JWT alg '${alg}'` };
  }

  // Validate issuer, audience, expiration, not-before
  const iss = typeof payload.iss === "string" ? payload.iss.replace(/\/+$/g, "") : "";
  if (iss !== teamDomain) {
    return { ok: false, status: 401, reason: "Access JWT issuer mismatch" };
  }

  const audRaw = payload.aud;
  const audList = Array.isArray(audRaw)
    ? audRaw.filter((a): a is string => typeof a === "string")
    : typeof audRaw === "string"
      ? [audRaw]
      : [];
  if (!audList.includes(expectedAud)) {
    return { ok: false, status: 401, reason: "Access JWT audience mismatch" };
  }

  const exp = typeof payload.exp === "number" ? payload.exp : 0;
  const iat = typeof payload.iat === "number" ? payload.iat : 0;
  const nbf = typeof payload.nbf === "number" ? payload.nbf : iat;
  if (exp <= nowSec) {
    return { ok: false, status: 401, reason: "Access JWT has expired" };
  }
  if (nbf > nowSec + 60) {
    return { ok: false, status: 401, reason: "Access JWT not yet valid (nbf)" };
  }

  let keys: JwksDocument["keys"];
  try {
    keys = await loadJwks(env, false, options?.fetcher);
  } catch (err) {
    return {
      ok: false,
      status: 503,
      reason: err instanceof Error ? err.message : "Failed to load Access JWKS",
    };
  }

  const kid = typeof header.kid === "string" ? header.kid : undefined;
  let matching = kid ? keys.filter((k) => k.kid === kid) : keys;
  if (matching.length === 0 && !env.CF_ACCESS_STATIC_JWKS) {
    // Key rotation miss: refresh JWKS once
    try {
      keys = await loadJwks(env, true, options?.fetcher);
      matching = kid ? keys.filter((k) => k.kid === kid) : keys;
    } catch {
      // Handled below
    }
  }
  if (matching.length === 0) {
    return { ok: false, status: 401, reason: "No matching signing key in Access JWKS" };
  }

  const signingInput = utf8ToBytes(`${headerB64}.${payloadB64}`);
  let sigBytes: Uint8Array;
  try {
    sigBytes = base64UrlDecode(sigB64);
  } catch {
    return { ok: false, status: 401, reason: "Malformed Access JWT signature" };
  }

  let verified = false;
  for (const jwk of matching) {
    try {
      if (await verifyJwtWithJwk(jwk, alg, signingInput, sigBytes)) {
        verified = true;
        break;
      }
    } catch {
      // Try next candidate key
    }
  }

  if (!verified) {
    return { ok: false, status: 401, reason: "Access JWT signature verification failed" };
  }

  // Strictly distinguish human (`sub` present) vs Cloudflare Access Service Token (`common_name`)
  const sub = typeof payload.sub === "string" ? payload.sub.trim() : "";
  const commonName = typeof payload.common_name === "string" ? payload.common_name.trim() : "";
  const email = typeof payload.email === "string" ? payload.email : undefined;

  if (sub.length > 0) {
    return {
      ok: true,
      principal: {
        type: "human",
        id: sub,
        email,
        scopes: ["a2a:invoke", "ops:read", "ops:admin", "approval:decide"],
        authIat: iat || nowSec,
      },
    };
  }

  if (commonName.length > 0) {
    if (requireHuman) {
      return {
        ok: false,
        status: 403,
        reason: "Cloudflare Access Service Token cannot perform human-only actions",
      };
    }
    return {
      ok: true,
      principal: {
        type: "service_token",
        id: commonName,
        scopes: ["a2a:invoke", "ops:read"],
        authIat: iat || nowSec,
      },
    };
  }

  return {
    ok: false,
    status: 401,
    reason: "Access JWT missing both 'sub' and 'common_name' principal claims",
  };
}
