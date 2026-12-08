/**
 * Canonical environment & fail-closed production detection for the Cloudflare Worker.
 *
 * All production/dev guards MUST go through this module:
 * - Unset, blank, or differently cased `ENVIRONMENT` (e.g. `undefined`, `""`, `"Production"`)
 *   ALWAYS resolves to `"production"` (fail-closed).
 * - `ANIMUS_DEV_UNSAFE_NO_AUTH === "true"` is strictly ignored in production.
 */

export interface EnvironmentLike {
  ENVIRONMENT?: string;
  ANIMUS_DEV_UNSAFE_NO_AUTH?: string;
}

export function normalizeEnvironment(env: EnvironmentLike): string {
  const normalized = (env.ENVIRONMENT ?? "production").trim().toLowerCase();
  return normalized.length > 0 ? normalized : "production";
}

export function isProductionEnv(env: EnvironmentLike): boolean {
  return normalizeEnvironment(env) === "production";
}

export function isUnsafeDevNoAuthEnabled(env: EnvironmentLike): boolean {
  if (isProductionEnv(env)) {
    return false;
  }
  return env.ANIMUS_DEV_UNSAFE_NO_AUTH === "true";
}
