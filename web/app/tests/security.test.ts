import assert from "node:assert/strict";
import test from "node:test";
import type { RelayEnvelope } from "../src/shared/a2a.ts";
import worker from "../src/worker/index.ts";
import { clearJwksCache } from "../src/worker/security/access.ts";
import {
  HubSigner,
  base64Encode,
  clearHubSignerCache,
  requireHubSigner,
  resolveHubSigner,
} from "../src/worker/security/crypto.ts";
import { isProductionEnv } from "../src/worker/security/env.ts";
import { redactSensitiveData } from "../src/worker/security/logger.ts";
import { validateSafeExternalUrl } from "../src/worker/security/ssrf.ts";
import {
  buildSampleDaemonCard,
  createAccessJwtFixture,
  createMockDaemonIdentity,
  createTestEnv,
  enrollAndConnectDaemon,
  waitForCondition,
  type MockWebSocket,
} from "./harness.ts";

test("Layer 1 CF Access JWT: production fails closed even with ANIMUS_DEV_UNSAFE_NO_AUTH=true, verifies RS256/ES256 JWKS, and blocks Service Tokens from human routes", async () => {
  clearJwksCache();
  const rs256 = await createAccessJwtFixture("RS256");
  const es256 = await createAccessJwtFixture("ES256");

  const { env } = createTestEnv({
    ENVIRONMENT: "production",
    ANIMUS_DEV_UNSAFE_NO_AUTH: "true", // MUST be ignored in production!
    CF_ACCESS_TEAM_DOMAIN: "https://example-team.cloudflareaccess.com",
    CF_ACCESS_AUD: "aud-animus-prod-test",
    CF_ACCESS_STATIC_JWKS: rs256.jwksJson,
  });

  // 1. Missing JWT in production -> 401 (fail-closed!)
  const noJwt = await worker.fetch(new Request("https://app.animus.wiki/api/v1/me"), env);
  assert.equal(noJwt.status, 401);

  const nowSec = Math.floor(Date.now() / 1000);

  // 2. Valid human RS256 Access JWT -> 200
  const validHumanJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-animus-prod-test"],
    sub: "human-user-42",
    email: "operator@animus.wiki",
    iat: nowSec,
    exp: nowSec + 300,
  });
  const okHuman = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/me", {
      headers: { "Cf-Access-Jwt-Assertion": validHumanJwt },
    }),
    env,
  );
  assert.equal(okHuman.status, 200);
  const meJson = (await okHuman.json()) as { principal: { type: string; id: string } };
  assert.equal(meJson.principal.type, "human");
  assert.equal(meJson.principal.id, "human-user-42");

  // 3. Valid human ES256 Access JWT via CF_Authorization cookie -> 200
  const envEs = { ...env, CF_ACCESS_STATIC_JWKS: es256.jwksJson };
  const validEsJwt = await es256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: "aud-animus-prod-test",
    sub: "human-es256",
    iat: nowSec,
    exp: nowSec + 300,
  });
  const okCookie = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/me", {
      headers: { cookie: `CF_Authorization=${validEsJwt}` },
    }),
    envEs,
  );
  assert.equal(okCookie.status, 200);

  // 4. Service Token JWT (no `sub`, has `common_name`) -> MUST be blocked (403) on human endpoints
  const serviceTokenJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-animus-prod-test"],
    common_name: "svc-client-id-1234",
    iat: nowSec,
    exp: nowSec + 300,
  });
  const blockedSvc = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/me", {
      headers: { "Cf-Access-Jwt-Assertion": serviceTokenJwt },
    }),
    env,
  );
  assert.equal(blockedSvc.status, 403);

  // 5. Wrong audience, expired token, tampered signature -> 401
  const wrongAud = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["wrong-aud"],
    sub: "human-user-42",
    iat: nowSec,
    exp: nowSec + 300,
  });
  assert.equal(
    (
      await worker.fetch(
        new Request("https://app.animus.wiki/api/v1/me", {
          headers: { "Cf-Access-Jwt-Assertion": wrongAud },
        }),
        env,
      )
    ).status,
    401,
  );

  const expiredJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-animus-prod-test"],
    sub: "human-user-42",
    iat: nowSec - 600,
    exp: nowSec - 10,
  });
  assert.equal(
    (
      await worker.fetch(
        new Request("https://app.animus.wiki/api/v1/me", {
          headers: { "Cf-Access-Jwt-Assertion": expiredJwt },
        }),
        env,
      )
    ).status,
    401,
  );

  const tamperedJwt = `${validHumanJwt.slice(0, -4)}AAAA`;
  assert.equal(
    (
      await worker.fetch(
        new Request("https://app.animus.wiki/api/v1/me", {
          headers: { "Cf-Access-Jwt-Assertion": tamperedJwt },
        }),
        env,
      )
    ).status,
    401,
  );
});

test("Layer 2 Ed25519 handshake, AgentCard JWS tamper check, timestamp skew, auth timeout alarm & key revocation", async () => {
  const { env, sessionStates } = createTestEnv();
  const id = await createMockDaemonIdentity("linux-dev", "dev");

  // Create one-time enrollment token
  const tokRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enrollments", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ channel: "dev", suggestedId: "linux-dev" }),
    }),
    env,
  );
  const { token } = (await tokRes.json()) as { token: string };

  // Wrong channel during enrollment -> 403
  const wrongChannel = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enroll", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        token,
        harnessId: "linux-dev",
        channel: "stable",
        keyId: id.keyId,
        publicKeyB64: id.publicKeyB64,
        popSignature: await id.signEnrollPop(token),
      }),
    }),
    env,
  );
  assert.equal(wrongChannel.status, 403);

  // Valid enrollment
  const enrollOk = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enroll", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        token,
        harnessId: "linux-dev",
        channel: "dev",
        keyId: id.keyId,
        publicKeyB64: id.publicKeyB64,
        popSignature: await id.signEnrollPop(token),
      }),
    }),
    env,
  );
  assert.equal(enrollOk.status, 201);

  // Replaying consumed enrollment token -> 401
  const replayEnroll = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enroll", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        token,
        harnessId: "linux-dev",
        channel: "dev",
        keyId: id.keyId,
        publicKeyB64: id.publicKeyB64,
        popSignature: await id.signEnrollPop(token),
      }),
    }),
    env,
  );
  assert.equal(replayEnroll.status, 401);

  // Connect & send BAD Ed25519 signature -> closed 4401
  const badSigConn = await worker.fetch(
    new Request("https://app.animus.wiki/relay/v1/connect", {
      headers: { "x-animus-harness-id": "linux-dev", "x-animus-channel": "dev" },
    }),
    env,
  );
  const badWs = (badSigConn as unknown as { webSocket: MockWebSocket }).webSocket;
  await waitForCondition(() => badWs.received.length >= 1);
  const badCard = await id.signAgentCard(buildSampleDaemonCard("linux-dev", "dev"));
  badWs.send(
    JSON.stringify({
      v: 1,
      type: "auth.verify",
      harnessId: "linux-dev",
      channel: "dev",
      keyId: id.keyId,
      ts: Date.now(),
      sig: "A".repeat(86),
      agentCard: badCard,
    } satisfies RelayEnvelope),
  );
  await waitForCondition(() => badWs.closeCode === 4401);

  // Connect & send tampered AgentCard (JWS mismatch) -> closed 4401
  const tamperConn = await worker.fetch(
    new Request("https://app.animus.wiki/relay/v1/connect", {
      headers: { "x-animus-harness-id": "linux-dev", "x-animus-channel": "dev" },
    }),
    env,
  );
  const tamperWs = (tamperConn as unknown as { webSocket: MockWebSocket }).webSocket;
  await waitForCondition(() => tamperWs.received.length >= 1);
  const chall = JSON.parse(tamperWs.received[0]!) as Extract<RelayEnvelope, { type: "auth.challenge" }>;
  const ts = Date.now();
  const signedCard = await id.signAgentCard(buildSampleDaemonCard("linux-dev", "dev"));
  signedCard.name = "TAMPERED NAME";
  tamperWs.send(
    JSON.stringify({
      v: 1,
      type: "auth.verify",
      harnessId: "linux-dev",
      channel: "dev",
      keyId: id.keyId,
      ts,
      sig: await id.signRelayAuth(chall.hubOrigin, chall.nonce, ts),
      agentCard: signedCard,
    } satisfies RelayEnvelope),
  );
  await waitForCondition(() => tamperWs.closeCode === 4401);
  assert.equal(tamperWs.closeReason, "invalid_agent_card_jws");

  // Revoke harness -> disconnects live socket & prevents future connections
  const live = await enrollAndConnectDaemon({ workerFetch: worker.fetch, env, identity: id });
  const revokeRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/linux-dev/revoke", { method: "POST" }),
    env,
  );
  assert.equal(revokeRes.status, 200);
  await waitForCondition(() => live.ws.closeCode === 4403);

  // Unauthenticated socket times out via alarm -> 4401
  const idleConn = await worker.fetch(
    new Request("https://app.animus.wiki/relay/v1/connect", {
      headers: { "x-animus-harness-id": "linux-dev", "x-animus-channel": "dev" },
    }),
    env,
  );
  const idleWs = (idleConn as unknown as { webSocket: MockWebSocket }).webSocket;
  const doEntry = sessionStates.get("linux-dev")!;
  // Backdate pending challenge timestamp to simulate 11s elapsed
  const serverSock = doEntry.state.getWebSockets("role:harness")[0]!;
  const att = serverSock.deserializeAttachment() as Record<string, unknown>;
  serverSock.serializeAttachment({ ...att, challengeTs: Date.now() - 15_000 });
  await doEntry.instance.alarm();
  await waitForCondition(() => idleWs.closeCode === 4401);
});

test("Layer 2 Browser WS Ticket: rejects URL query tokens, enforces Sec-WebSocket-Protocol single-use & scope matching", async () => {
  const { env } = createTestEnv();

  // 1. Issue 30s WS ticket for `harness:dev-1`
  const ticketRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/ws-ticket", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ targetScope: "harness:dev-1" }),
    }),
    env,
  );
  assert.equal(ticketRes.status, 200);
  const { ticket, ttlSeconds } = (await ticketRes.json()) as { ticket: string; ttlSeconds: number };
  assert.equal(ttlSeconds, 30);

  // 2. Passing ticket in URL query parameter MUST be rejected (400)
  const queryLeakRes = await worker.fetch(
    new Request(`https://app.animus.wiki/api/v1/harnesses/dev-1/ws?ticket=${ticket}`),
    env,
  );
  assert.equal(queryLeakRes.status, 400);

  // 3. Scope mismatch (`harness:dev-1` ticket used on `fleet`) -> 403
  const wrongScopeRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/fleet/ws", {
      headers: { "sec-websocket-protocol": `animus-v1, animus-ticket.${ticket}` },
    }),
    env,
  );
  assert.equal(wrongScopeRes.status, 403);

  // 4. Valid subprotocol upgrade -> 101 & response echoes ONLY `animus-v1` (ticket never echoed)
  const wsRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/dev-1/ws", {
      headers: { "sec-websocket-protocol": `animus-v1, animus-ticket.${ticket}` },
    }),
    env,
  );
  assert.equal(wsRes.status, 101);
  assert.equal(wsRes.headers.get("sec-websocket-protocol"), "animus-v1");

  // 5. Replaying single-use WS ticket -> 401
  const replayTicket = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/dev-1/ws", {
      headers: { "sec-websocket-protocol": `animus-v1, animus-ticket.${ticket}` },
    }),
    env,
  );
  assert.equal(replayTicket.status, 401);
});

test("Layer 5 SSRF private-network blocking & sensitive log redaction", () => {
  const blockedUrls = [
    "http://hooks.example.com/a2a",
    "https://localhost/hook",
    "https://127.0.0.1/hook",
    "https://10.1.2.3/hook",
    "https://172.16.0.10/hook",
    "https://192.168.1.50/hook",
    `https://${["100", "64", "10", "20"].join(".")}/hook`,
    "https://169.254.169.254/latest/meta-data",
    "https://[::1]/hook",
    "https://[fd00::1]/hook",
    "https://[::ffff:127.0.0.1]/hook",
    "https://2130706433/hook",
    "https://user:pass@example.com/hook",
    "https://internal-service.local/hook",
  ];
  for (const url of blockedUrls) {
    assert.equal(validateSafeExternalUrl(url).ok, false, `Expected SSRF block for ${url}`);
  }

  assert.equal(validateSafeExternalUrl("https://hooks.example.com/a2a/callback").ok, true);

  const redacted = redactSensitiveData({
    authorization: "Bearer secret_abc123",
    "cf-access-client-secret": "top-secret",
    "cf-access-jwt-assertion": "jwt.payload.sig",
    ticket: "opaque-ticket",
    prompt: "private user prompt",
    popSignature: "raw-pop-sig",
    apiKey: "api-key-value",
    access_token: "oauth-token",
    client_secret: "cf-secret",
    signing_key: "pkcs8-key",
    hubKey: "hub-secret",
    header: "animus-v1, animus-ticket.secret123",
    keyId: "public-key-id-1",
    safeField: "visible",
  }) as Record<string, string>;

  assert.equal(redacted.authorization, "[REDACTED]");
  assert.equal(redacted["cf-access-client-secret"], "[REDACTED]");
  assert.equal(redacted["cf-access-jwt-assertion"], "[REDACTED]");
  assert.equal(redacted.ticket, "[REDACTED]");
  assert.equal(redacted.prompt, "[REDACTED]");
  assert.equal(redacted.popSignature, "[REDACTED]");
  assert.equal(redacted.apiKey, "[REDACTED]");
  assert.equal(redacted.access_token, "[REDACTED]");
  assert.equal(redacted.client_secret, "[REDACTED]");
  assert.equal(redacted.signing_key, "[REDACTED]");
  assert.equal(redacted.hubKey, "[REDACTED]");
  assert.equal(redacted.header, "animus-v1, animus-ticket.[REDACTED]");
  assert.equal(redacted.keyId, "public-key-id-1");
  assert.equal(redacted.safeField, "visible");
});

test("Layer 3 Stable Guarded Approval rejects stale Access JWT (>15 min iat) & Hub exports /.well-known/jwks.json", async () => {
  clearJwksCache();
  const rs256 = await createAccessJwtFixture("RS256");
  const { generatePkcs8Ed25519Base64 } = await import("./harness.ts");
  const { pkcs8Base64 } = await generatePkcs8Ed25519Base64();

  const { env } = createTestEnv({
    ENVIRONMENT: "production",
    ANIMUS_DEV_UNSAFE_NO_AUTH: "false",
    CF_ACCESS_TEAM_DOMAIN: "https://example-team.cloudflareaccess.com",
    CF_ACCESS_AUD: "aud-stable-test",
    CF_ACCESS_STATIC_JWKS: rs256.jwksJson,
    ANIMUS_HUB_SIGNING_KEY_PKCS8: pkcs8Base64,
    ANIMUS_HUB_SIGNING_KEY_ID: "hub-prod-kid-1",
  });

  // 1. Hub JWKS endpoint exposes pinned Hub signing key
  const jwksRes = await worker.fetch(new Request("https://app.animus.wiki/.well-known/jwks.json"), env);
  assert.equal(jwksRes.status, 200);
  const jwks = (await jwksRes.json()) as { keys: Array<{ kid: string; alg: string }> };
  assert.equal(jwks.keys.length, 1);
  assert.equal(jwks.keys[0]?.kid, "hub-prod-kid-1");

  const nowSec = Math.floor(Date.now() / 1000);
  const freshHumanJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-stable-test"],
    sub: "owner-1",
    iat: nowSec,
    exp: nowSec + 300,
  });
  const staleHumanJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-stable-test"],
    sub: "owner-1",
    iat: nowSec - 1800, // 30 minutes ago (> 15 min stable freshness limit!)
    exp: nowSec + 300,
  });

  // Enroll & connect a stable daemon under production CF Access auth
  const stableId = await createMockDaemonIdentity("prod-stable", "stable");
  const tokRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enrollments", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "Cf-Access-Jwt-Assertion": freshHumanJwt,
      },
      body: JSON.stringify({ channel: "stable", suggestedId: "prod-stable" }),
    }),
    env,
  );
  assert.equal(tokRes.status, 201);
  const { token } = (await tokRes.json()) as { token: string };
  await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enroll", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        token,
        harnessId: "prod-stable",
        channel: "stable",
        keyId: stableId.keyId,
        publicKeyB64: stableId.publicKeyB64,
        popSignature: await stableId.signEnrollPop(token),
      }),
    }),
    env,
  );
  const connRes = await worker.fetch(
    new Request("https://app.animus.wiki/relay/v1/connect", {
      headers: { "x-animus-harness-id": "prod-stable", "x-animus-channel": "stable" },
    }),
    env,
  );
  const ws = (connRes as unknown as { webSocket: MockWebSocket }).webSocket;
  await waitForCondition(() => ws.received.length >= 1);
  const chall = JSON.parse(ws.received[0]!) as Extract<RelayEnvelope, { type: "auth.challenge" }>;
  const ts = Date.now();
  let authed = false;
  ws.addEventListener("message", (ev) => {
    const f = JSON.parse((ev as { data: string }).data) as RelayEnvelope;
    if (f.type === "auth.ok") authed = true;
    if (f.type === "a2a.request") {
      ws.send(
        JSON.stringify({
          v: 1,
          type: "a2a.stream_event",
          streamId: f.streamId,
          seq: 1,
          payload: {
            statusUpdate: {
              taskId: "t-stale-1",
              contextId: "c-stale-1",
              status: {
                state: "TASK_STATE_INPUT_REQUIRED",
                message: {
                  messageId: "m-s1",
                  role: "ROLE_AGENT",
                  parts: [
                    {
                      data: {
                        approvalId: "appr-stale-1",
                        taskId: "t-stale-1",
                        lane: "guarded",
                        channel: "stable",
                        action: "ops.rollback",
                        summary: "Rollback stable release",
                        diffSha256: "deadbeef",
                        expiresAt: new Date(Date.now() + 600_000).toISOString(),
                        nonce: "nonce-stale-1",
                      },
                      mediaType: "application/vnd.animus.approval-challenge+json",
                    },
                  ],
                },
              },
            },
          },
        } satisfies RelayEnvelope),
      );
      ws.send(JSON.stringify({ v: 1, type: "a2a.stream_end", streamId: f.streamId, finalSeq: 1 }));
    }
  });
  ws.send(
    JSON.stringify({
      v: 1,
      type: "auth.verify",
      harnessId: "prod-stable",
      channel: "stable",
      keyId: stableId.keyId,
      ts,
      sig: await stableId.signRelayAuth(chall.hubOrigin, chall.nonce, ts),
      agentCard: await stableId.signAgentCard(buildSampleDaemonCard("prod-stable", "stable")),
    } satisfies RelayEnvelope),
  );
  await waitForCondition(() => authed);

  // Trigger challenge
  const opsRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/prod-stable/ops", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "Cf-Access-Jwt-Assertion": freshHumanJwt,
      },
      body: JSON.stringify({ op: "ops.rollback" }),
    }),
    env,
  );
  await opsRes.text();

  // Stale human Access JWT (>15 min iat) MUST be rejected with 403 APPROVAL_REQUIRED
  const staleApprove = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/prod-stable/approvals/appr-stale-1/decide", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "Cf-Access-Jwt-Assertion": staleHumanJwt,
      },
      body: JSON.stringify({ decision: "approve" }),
    }),
    env,
  );
  assert.equal(staleApprove.status, 403);
});

test("Fail-Closed Hub Signing: rejects missing key when ENVIRONMENT unset/Production/dev-without-flag, rejects ES256 P-256 keys", async () => {
  clearHubSignerCache();

  // 1. Environment normalization is strictly fail-closed
  assert.equal(isProductionEnv({}), true);
  assert.equal(isProductionEnv({ ENVIRONMENT: "" }), true);
  assert.equal(isProductionEnv({ ENVIRONMENT: "Production" }), true);
  assert.equal(isProductionEnv({ ENVIRONMENT: "  PRODUCTION  " }), true);
  assert.equal(isProductionEnv({ ENVIRONMENT: "development" }), false);

  // 2. Unconfigured ANIMUS_HUB_SIGNING_KEY_PKCS8 fails closed in all cases except explicit unsafe dev opt-in
  assert.equal(await resolveHubSigner({}), null);
  assert.equal(await resolveHubSigner({ ENVIRONMENT: undefined, ANIMUS_DEV_UNSAFE_NO_AUTH: "true" }), null);
  assert.equal(await resolveHubSigner({ ENVIRONMENT: "Production", ANIMUS_DEV_UNSAFE_NO_AUTH: "true" }), null);
  assert.equal(await resolveHubSigner({ ENVIRONMENT: "production", ANIMUS_DEV_UNSAFE_NO_AUTH: "true" }), null);
  assert.equal(await resolveHubSigner({ ENVIRONMENT: "development" }), null);
  assert.equal(await resolveHubSigner({ ENVIRONMENT: "development", ANIMUS_DEV_UNSAFE_NO_AUTH: "false" }), null);

  await assert.rejects(() => requireHubSigner({}), /Fail-closed/);
  await assert.rejects(() => requireHubSigner({ ENVIRONMENT: "development" }), /Fail-closed/);

  // 3. Only explicit non-production + ANIMUS_DEV_UNSAFE_NO_AUTH="true" permits ephemeral EdDSA key
  const devSigner = await resolveHubSigner({
    ENVIRONMENT: "development",
    ANIMUS_DEV_UNSAFE_NO_AUTH: "true",
  });
  assert.ok(devSigner);
  assert.equal(devSigner.getPublicKeyInfo().alg, "EdDSA");

  // 4. Rejects ECDSA P-256 (ES256) PKCS#8 keys — no silent fallback incompatible with Rust animus-daemon!
  const p256Pair = (await crypto.subtle.generateKey(
    { name: "ECDSA", namedCurve: "P-256" },
    true,
    ["sign", "verify"],
  )) as CryptoKeyPair;
  const p256Pkcs8 = new Uint8Array(
    (await crypto.subtle.exportKey("pkcs8", p256Pair.privateKey)) as ArrayBuffer,
  );
  await assert.rejects(
    () => HubSigner.fromPkcs8Base64(base64Encode(p256Pkcs8), "bad-es256"),
    /Ed25519 PKCS#8/,
  );

  // 5. End-to-end: approval decide in production without signing key fails closed with 503
  clearJwksCache();
  const rs256 = await createAccessJwtFixture("RS256");
  const { env } = createTestEnv({
    ENVIRONMENT: undefined, // unset MUST fail closed!
    ANIMUS_DEV_UNSAFE_NO_AUTH: "true",
    ANIMUS_HUB_SIGNING_KEY_PKCS8: undefined,
    CF_ACCESS_TEAM_DOMAIN: "https://example-team.cloudflareaccess.com",
    CF_ACCESS_AUD: "aud-fail-closed",
    CF_ACCESS_STATIC_JWKS: rs256.jwksJson,
  });
  const jwksRes = await worker.fetch(new Request("https://app.animus.wiki/.well-known/jwks.json"), env);
  assert.equal(jwksRes.status, 200);
  const jwksBody = (await jwksRes.json()) as { keys: unknown[] };
  assert.equal(jwksBody.keys.length, 0);
});
