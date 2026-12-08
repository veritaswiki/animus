/**
 * Lightweight Effect-style typed error channel & composable task primitives
 * for Cloudflare Worker routes and Durable Objects (zero runtime dependencies,
 * strict RFC 9457 Problem Details mapping).
 */

export type TaggedDomainError =
  | { readonly _tag: "UnauthenticatedError"; readonly detail: string }
  | { readonly _tag: "AclDeniedError"; readonly detail: string; readonly scope?: string }
  | { readonly _tag: "ReplayDetectedError"; readonly detail: string; readonly jti?: string }
  | { readonly _tag: "HarnessOfflineError"; readonly harnessId: string; readonly detail: string }
  | { readonly _tag: "RateLimitedError"; readonly retryAfterSec: number; readonly detail: string }
  | { readonly _tag: "SchemaDecodeError"; readonly detail: string };

export type EffectResult<A, E = TaggedDomainError> =
  | { readonly _tag: "Ok"; readonly value: A }
  | { readonly _tag: "Err"; readonly error: E };

export const ok = <A, E = never>(value: A): EffectResult<A, E> => ({
  _tag: "Ok",
  value,
});

export const err = <E, A = never>(error: E): EffectResult<A, E> => ({
  _tag: "Err",
  error,
});

export const map = <A, B, E>(
  res: EffectResult<A, E>,
  f: (a: A) => B,
): EffectResult<B, E> => (res._tag === "Ok" ? ok(f(res.value)) : res);

export const flatMap = <A, B, E, E2>(
  res: EffectResult<A, E>,
  f: (a: A) => EffectResult<B, E2>,
): EffectResult<B, E | E2> => (res._tag === "Ok" ? f(res.value) : res);

export const matchEffect = <A, E, R>(
  res: EffectResult<A, E>,
  handlers: { readonly onOk: (a: A) => R; readonly onErr: (e: E) => R },
): R => (res._tag === "Ok" ? handlers.onOk(res.value) : handlers.onErr(res.error));

/** Maps any typed domain error losslessly to an RFC 9457 Problem Details HTTP Response. */
export function domainErrorToProblemResponse(error: TaggedDomainError): Response {
  const mapping: Record<
    TaggedDomainError["_tag"],
    { status: number; title: string; type: string }
  > = {
    UnauthenticatedError: {
      status: 401,
      title: "Unauthorized",
      type: "https://animus.dev/problems/unauthenticated",
    },
    AclDeniedError: {
      status: 403,
      title: "Forbidden",
      type: "https://animus.dev/problems/acl-denied",
    },
    ReplayDetectedError: {
      status: 409,
      title: "Replay Detected",
      type: "https://animus.dev/problems/replay-detected",
    },
    HarnessOfflineError: {
      status: 503,
      title: "Harness Offline",
      type: "https://animus.dev/problems/harness-offline",
    },
    RateLimitedError: {
      status: 429,
      title: "Too Many Requests",
      type: "https://animus.dev/problems/rate-limited",
    },
    SchemaDecodeError: {
      status: 400,
      title: "Bad Request",
      type: "https://animus.dev/problems/schema-decode",
    },
  };

  const meta = mapping[error._tag];
  const headers = new Headers({
    "content-type": "application/problem+json; charset=utf-8",
    "cache-control": "no-store",
  });
  if (error._tag === "RateLimitedError") {
    headers.set("retry-after", String(Math.max(1, Math.trunc(error.retryAfterSec))));
  }

  return new Response(
    JSON.stringify({
      type: meta.type,
      title: meta.title,
      status: meta.status,
      detail: error.detail,
    }),
    { status: meta.status, headers },
  );
}
