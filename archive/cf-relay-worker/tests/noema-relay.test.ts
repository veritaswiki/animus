/**
 * Project NOEMA Relay-Blind E2EE Router & Polycentric Control Plane Tests:
 * - Multi-host NOEMA topology reporting (`noema.update`, `presence.update`) & aggregation
 *   on `GET /api/noema/topology` and `/api/v1/noema/topology`
 * - Relay-Blind E2EE forwarding on `POST /api/noema/envelopes` (`relayBlind: true`, opaque
 *   `ciphertextB64` preserved byte-for-byte, zero decryption keys, ciphertext redacted in logs)
 * - Strict 400 RFC 9457 rejection of forged/malformed protocol headers, non-64-hex prefix,
 *   and empty ciphertext/nonce
 * - Parallel Locus spawn (`count=10`), promote, retire & Living Mitosis (+ auto-rollback)
 * - Production Cloudflare Access fail-closed, Service Token 403, Peer Ed25519 JWT + ACL
 *   (allowed on envelope relay, 403 HUMAN_REQUIRED on spawn/promote/retire/mitosis)
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";
import type { RelayEnvelope } from "../../../web/app/src/shared/a2a.ts";
import {
  ANIMUS_CIPHER_PROTOCOL,
  ANIMUS_ENTITY_SPECIES,
  CAPABILITY_PRESETS,
  NOEMA_CIPHER_PROTOCOL,
  NOEMA_ENTITY_SPECIES,
  isZeroDowntimeMitosis,
  type LocusPromoteResponse,
  type LocusRetireResponse,
  type LocusSpawnResponse,
  type MitosisUpgradeRun,
  type NoemaEnvelopeAck,
  type NoemaLocusDescriptor,
  type NoemaSealedEnvelope,
  type NoemaTopologyResponse,
} from "../../../web/app/src/shared/noema.ts";
import worker from "../src/worker/index.ts";
import { clearJwksCache } from "../src/worker/security/access.ts";
import { redactSensitiveData } from "../src/worker/security/logger.ts";
import {
  createAccessJwtFixture,
  createMockDaemonIdentity,
  createTestEnv,
  enrollAndConnectDaemon,
  waitForCondition,
} from "./harness.ts";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");

function loadNoemaGolden(): {
  sealedEnvelope: NoemaSealedEnvelope;
  invalidSealedEnvelopes: NoemaSealedEnvelope[];
  envelopeAck: NoemaEnvelopeAck;
  mitosisUpgradeRun: MitosisUpgradeRun;
  mitosisRollbackRun: MitosisUpgradeRun;
  locusPromoteResponse: LocusPromoteResponse;
  locusRetireResponse: LocusRetireResponse;
  noemaTopologyResponse: NoemaTopologyResponse;
} {
  return JSON.parse(
    readFileSync(resolve(REPO_ROOT, "contracts/golden/v03-noema-field-cipher.json"), "utf8"),
  );
}

async function waitForTopology(
  env: ReturnType<typeof createTestEnv>["env"],
  predicate: (topo: NoemaTopologyResponse) => boolean,
  timeoutMs = 2000,
): Promise<NoemaTopologyResponse> {
  const start = Date.now();
  while (Date.now() - start <= timeoutMs) {
    const res = await worker.fetch(new Request("https://app.animus.wiki/api/noema/topology"), env);
    if (res.ok) {
      const topo = (await res.json()) as NoemaTopologyResponse;
      if (predicate(topo)) return topo;
    }
    await new Promise((r) => setTimeout(r, 10));
  }
  throw new Error("Timed out waiting for NOEMA topology condition");
}

function makeLocus(
  locusId: string,
  hostId: string,
  role: NoemaLocusDescriptor["role"],
  epoch: number,
  depth = 1,
): NoemaLocusDescriptor {
  return {
    locusId,
    fieldRootId: "field-noema-test-01",
    entityName: NOEMA_ENTITY_SPECIES,
    hostId,
    role,
    fencingEpoch: epoch,
    lineageDepth: depth,
    ...(depth > 0 ? { parentLocusId: "locus-prime-01" } : {}),
    ed25519PublicKeyB64: "0EqyMnQrtKs6E2i9RhXk5tAiSrcaAWuvhSCjMsl3hzc",
    x25519PublicKeyB64: "_y7kVgHsG2cxDHeQQEWFrmlzMe7hwfjPJBlzHB__Pms",
    bindAddr: depth === 0 ? "127.0.0.1:17421" : "127.0.0.1:17431",
    version: "0.2.0",
    cognitivePrefixHash: "5dee2b16fd597f367895b6cf1c61ba4273907ef5b911eaa744a08af465c42555",
    ratchetStep: epoch,
    activeSessions: role === "prime" ? 3 : 1,
    healthy: true,
    capabilities:
      role === "prime" ? { ...CAPABILITY_PRESETS.sovereignFull } : { ...CAPABILITY_PRESETS.shadowStandby },
    spawnedAt: "2026-06-01T12:00:00Z",
    lastHeartbeatAt: "2026-06-01T12:01:05Z",
  };
}

test("NOEMA multi-host topology aggregation, Relay-Blind E2EE envelope forwarding & 400 malformed header rejection", async () => {
  const golden = loadNoemaGolden();
  const { env } = createTestEnv();

  const hostPrime = await createMockDaemonIdentity("prime-host", "dev");
  const hostShadow = await createMockDaemonIdentity("shadow-host", "stable");

  const forwardedEnvelopes: NoemaSealedEnvelope[] = [];
  let capturedTraceparent: string | undefined;

  const connPrime = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: hostPrime,
  });
  const connShadow = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: hostShadow,
    onA2aRequest(req, socket) {
      capturedTraceparent = req.traceparent;
      const msg = req.params.message as { parts?: Array<{ data?: unknown }> } | undefined;
      const envData = msg?.parts?.[0]?.data as NoemaSealedEnvelope | undefined;
      if (envData) forwardedEnvelopes.push(envData);
      // Intentionally return relayBlind: false to prove the Worker enforces relayBlind: true!
      socket.send(
        JSON.stringify({
          v: 1,
          type: "a2a.response",
          streamId: req.streamId,
          result: {
            envelopeId: envData?.envelopeId ?? "unknown",
            accepted: true,
            receiverLocusId: envData?.receiverLocusId ?? "locus-shadow-01",
            fencingEpoch: envData?.fencingEpoch ?? 7,
            ratchetStep: envData?.ratchetStep ?? 1,
            relayBlind: false,
            decryptedSummary: "end-to-end verified by shadow locus",
          },
        } satisfies RelayEnvelope),
      );
    },
  });

  // Host 1 pushes Prime + Fork via `noema.update`
  connPrime.ws.send(
    JSON.stringify({
      v: 1,
      type: "noema.update",
      noema: {
        entityName: NOEMA_ENTITY_SPECIES,
        fieldRootId: "field-noema-test-01",
        protocol: NOEMA_CIPHER_PROTOCOL,
        currentFencingEpoch: 9,
        primeLocusId: "locus-prime-01",
        loci: [
          makeLocus("locus-prime-01", "prime-host", "prime", 9, 0),
          makeLocus("locus-fork-01", "prime-host", "fork", 9, 1),
        ],
        mitosisRuns: [golden.mitosisUpgradeRun],
      },
    }),
  );

  // Host 2 pushes Shadow locus via `presence.update`
  connShadow.ws.send(
    JSON.stringify({
      v: 1,
      type: "presence.update",
      status: "online",
      noema: {
        entityName: NOEMA_ENTITY_SPECIES,
        fieldRootId: "field-noema-test-01",
        protocol: NOEMA_CIPHER_PROTOCOL,
        currentFencingEpoch: 9,
        primeLocusId: "locus-prime-01",
        loci: [makeLocus("locus-shadow-01", "shadow-host", "shadow", 9, 2)],
        mitosisRuns: [],
      },
    }),
  );

  // Wait for multi-host aggregation across both online hosts
  const topo = await waitForTopology(env, (t) => t.loci.length === 3);
  assert.equal(topo.entityName, NOEMA_ENTITY_SPECIES);
  assert.equal(topo.protocol, NOEMA_CIPHER_PROTOCOL);
  assert.equal(topo.currentFencingEpoch, 9);
  assert.equal(topo.primeLocusId, "locus-prime-01");
  assert.equal(topo.totalParallelLoci, 3);
  assert.equal(topo.maxLineageDepth, 2);
  assert.equal(topo.mitosisRuns.length, 1);

  // Verify `/api/v1/noema/topology`, `/api/field/topology`, and `/api/v1/field/topology` alias parity
  for (const aliasPath of [
    "/api/v1/noema/topology",
    "/api/field/topology",
    "/api/v1/field/topology",
  ]) {
    const aliasRes = await worker.fetch(new Request(`https://app.animus.wiki${aliasPath}`), env);
    assert.equal(aliasRes.status, 200, `Expected 200 on ${aliasPath}`);
    const aliasTopo = (await aliasRes.json()) as NoemaTopologyResponse;
    assert.equal(aliasTopo.entityName, ANIMUS_ENTITY_SPECIES);
    assert.equal(aliasTopo.entityName, "Animus");
    assert.equal(aliasTopo.protocol, ANIMUS_CIPHER_PROTOCOL);
    assert.equal(aliasTopo.loci.length, 3);
  }

  // Relay-Blind E2EE: forward valid golden NoemaSealedEnvelope to locus-shadow-01 on shadow-host
  const incomingTrace = "00-aa11bb22cc33dd44ee55ff6677889900-1122334455667788-01";
  const envRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/noema/envelopes", {
      method: "POST",
      headers: { "content-type": "application/json", traceparent: incomingTrace },
      body: JSON.stringify(golden.sealedEnvelope),
    }),
    env,
  );
  assert.equal(envRes.status, 200);
  assert.equal(envRes.headers.get("traceparent"), incomingTrace);
  assert.equal(capturedTraceparent, incomingTrace);

  const ack = (await envRes.json()) as NoemaEnvelopeAck;
  assert.equal(ack.accepted, true);
  assert.equal(ack.envelopeId, golden.sealedEnvelope.envelopeId);
  assert.equal(ack.receiverLocusId, "locus-shadow-01");
  assert.equal(ack.relayBlind, true, "Cloudflare Relay MUST always enforce relayBlind: true");

  // Verify opaque ciphertextB64 & nonceB64 arrived byte-for-byte untouched
  assert.equal(forwardedEnvelopes.length, 1);
  assert.equal(forwardedEnvelopes[0]!.ciphertextB64, golden.sealedEnvelope.ciphertextB64);
  assert.equal(forwardedEnvelopes[0]!.nonceB64, golden.sealedEnvelope.nonceB64);
  assert.equal(forwardedEnvelopes[0]!.aadDigestHex, golden.sealedEnvelope.aadDigestHex);

  // Verify logger redacts ciphertextB64 and nonceB64 automatically
  const redacted = redactSensitiveData({
    envelopeId: golden.sealedEnvelope.envelopeId,
    ciphertextB64: golden.sealedEnvelope.ciphertextB64,
    nonceB64: golden.sealedEnvelope.nonceB64,
  }) as Record<string, string>;
  assert.equal(redacted.ciphertextB64, "[REDACTED]");
  assert.equal(redacted.nonceB64, "[REDACTED]");
  assert.equal(redacted.envelopeId, golden.sealedEnvelope.envelopeId);

  // Malformed / forged envelope headers MUST be rejected with 400 RFC 9457 Problem Details
  for (const badEnv of golden.invalidSealedEnvelopes) {
    const badRes = await worker.fetch(
      new Request("https://app.animus.wiki/api/noema/envelopes", {
        method: "POST",
        headers: { "content-type": "application/json", traceparent: incomingTrace },
        body: JSON.stringify(badEnv),
      }),
      env,
    );
    assert.equal(badRes.status, 400, `Expected 400 for malformed envelope '${badEnv.envelopeId}'`);
    assert.match(badRes.headers.get("content-type") ?? "", /application\/problem\+json/);
    assert.equal(badRes.headers.get("traceparent"), incomingTrace);
    const problem = (await badRes.json()) as { error: { code: string } };
    assert.equal(problem.error.code, "INVALID_NOEMA_ENVELOPE");
  }

  // Closing shadow-host excludes its loci from active online topology
  connShadow.ws.close(1000, "shutdown");
  await waitForTopology(env, (t) => t.loci.length === 2);
});

test("NOEMA control plane: parallel Spawn (+10), Promote, Retire & Living Mitosis (+ Auto-Rollback)", async () => {
  const golden = loadNoemaGolden();
  const { env } = createTestEnv();
  const host = await createMockDaemonIdentity("noema-prime-node", "dev");

  const receivedOps: Array<{ op: string; payload: Record<string, unknown> }> = [];
  const conn = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: host,
    onA2aRequest(req, socket) {
      const msg = req.params.message as { parts?: Array<{ data?: Record<string, unknown> }> } | undefined;
      const data = msg?.parts?.[0]?.data ?? {};
      const op = String(data.op ?? "");
      receivedOps.push({ op, payload: data });

      if (op === "noema.spawn") {
        const count = Number(data.count ?? 1);
        const role = (data.role as NoemaLocusDescriptor["role"]) ?? "fork";
        const spawned: NoemaLocusDescriptor[] = [];
        for (let i = 1; i <= count; i++) {
          spawned.push(makeLocus(`locus-spawn-${i}`, "noema-prime-node", role, 9, 1));
        }
        const resp: LocusSpawnResponse = {
          fieldRootId: "field-noema-test-01",
          fencingEpoch: 9,
          spawned,
          totalActiveLoci: 2 + count,
        };
        socket.send(
          JSON.stringify({ v: 1, type: "a2a.response", streamId: req.streamId, result: resp }),
        );
        return;
      }

      if (op === "noema.promote") {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: golden.locusPromoteResponse,
          }),
        );
        return;
      }

      if (op === "noema.retire") {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: golden.locusRetireResponse,
          }),
        );
        return;
      }

      if (op === "noema.mitosis") {
        const run =
          data.simulateCandidateFailure === true
            ? golden.mitosisRollbackRun
            : golden.mitosisUpgradeRun;
        socket.send(
          JSON.stringify({ v: 1, type: "a2a.response", streamId: req.streamId, result: run }),
        );
      }
    },
  });

  // Seed initial Prime + Shadow topology
  conn.ws.send(
    JSON.stringify({
      v: 1,
      type: "noema.update",
      noema: {
        entityName: NOEMA_ENTITY_SPECIES,
        fieldRootId: "field-noema-test-01",
        protocol: NOEMA_CIPHER_PROTOCOL,
        currentFencingEpoch: 7,
        primeLocusId: "locus-prime-01",
        loci: [
          makeLocus("locus-prime-01", "noema-prime-node", "prime", 7, 0),
          makeLocus("locus-shadow-01", "noema-prime-node", "shadow", 7, 1),
        ],
        mitosisRuns: [],
      },
    }),
  );
  await waitForTopology(env, (t) => t.loci.length === 2);

  // 1. Spawn 10 parallel forks
  const spawnRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/noema/loci/spawn", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ count: 10, role: "fork", targetHostId: "noema-prime-node" }),
    }),
    env,
  );
  assert.equal(spawnRes.status, 200);
  const spawnBody = (await spawnRes.json()) as LocusSpawnResponse;
  assert.equal(spawnBody.spawned.length, 10);
  assert.equal(spawnBody.totalActiveLoci, 12);

  // Invalid count=0 -> 400 RFC 9457
  const badSpawn = await worker.fetch(
    new Request("https://app.animus.wiki/api/noema/loci/spawn", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ count: 0 }),
    }),
    env,
  );
  assert.equal(badSpawn.status, 400);
  assert.match(badSpawn.headers.get("content-type") ?? "", /application\/problem\+json/);

  // 2. Promote locus-shadow-01
  const promoteRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/noema/loci/locus-shadow-01/promote", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ reason: "Promote verified standby shadow" }),
    }),
    env,
  );
  assert.equal(promoteRes.status, 200);
  const promoteBody = (await promoteRes.json()) as LocusPromoteResponse;
  assert.equal(promoteBody.lease.fencingEpoch, 9);

  // 3. Retire fork locus
  const retireRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/noema/loci/locus-spawn-1/retire", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ reason: "Completed parallel batch" }),
    }),
    env,
  );
  assert.equal(retireRes.status, 200);
  const retireBody = (await retireRes.json()) as LocusRetireResponse;
  assert.equal(retireBody.retired.role, "retired");

  // 4. Living Mitosis normal upgrade & simulated auto-rollback
  const mitOkRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/noema/mitosis", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ targetVersion: "0.3.0", keepShadowStandby: true }),
    }),
    env,
  );
  assert.equal(mitOkRes.status, 200);
  const mitOk = (await mitOkRes.json()) as MitosisUpgradeRun;
  assert.equal(isZeroDowntimeMitosis(mitOk), true);
  assert.equal(mitOk.stage, "primary_reclaimed");

  const mitRbRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/noema/mitosis", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ simulateCandidateFailure: true }),
    }),
    env,
  );
  assert.equal(mitRbRes.status, 200);
  const mitRb = (await mitRbRes.json()) as MitosisUpgradeRun;
  assert.equal(isZeroDowntimeMitosis(mitRb), true);
  assert.equal(mitRb.stage, "rolled_back_to_shadow");
  assert.equal(mitRb.rolledBack, true);

  assert.deepEqual(
    receivedOps.map((r) => r.op),
    ["noema.spawn", "noema.promote", "noema.retire", "noema.mitosis", "noema.mitosis"],
  );
});

test("NOEMA security guards: production CF Access fail-closed, Service Token 403, Peer JWT ACL on envelopes & HUMAN_REQUIRED on sovereignty", async () => {
  clearJwksCache();
  const golden = loadNoemaGolden();
  const rs256 = await createAccessJwtFixture("RS256");

  const { env: prodEnv } = createTestEnv({
    ENVIRONMENT: "production",
    ANIMUS_DEV_UNSAFE_NO_AUTH: "true", // MUST be ignored in production!
    CF_ACCESS_TEAM_DOMAIN: "https://example-team.cloudflareaccess.com",
    CF_ACCESS_AUD: "aud-noema-prod",
    CF_ACCESS_STATIC_JWKS: rs256.jwksJson,
  });

  // 1. Unauthenticated requests in production MUST fail closed (401 RFC 9457) across all NOEMA routes
  for (const [method, path, body] of [
    ["GET", "/api/noema/topology", undefined],
    ["POST", "/api/noema/envelopes", JSON.stringify(golden.sealedEnvelope)],
    ["POST", "/api/noema/loci/spawn", JSON.stringify({ count: 1 })],
    ["POST", "/api/noema/loci/locus-shadow-01/promote", "{}"],
    ["POST", "/api/noema/mitosis", "{}"],
  ] as const) {
    const res = await worker.fetch(
      new Request(`https://app.animus.wiki${path}`, {
        method,
        headers: body ? { "content-type": "application/json" } : {},
        body,
      }),
      prodEnv,
    );
    assert.equal(res.status, 401, `Production MUST reject unauthenticated ${method} ${path}`);
    assert.match(res.headers.get("content-type") ?? "", /application\/problem\+json/);
  }

  const nowSec = Math.floor(Date.now() / 1000);
  const serviceJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-noema-prod"],
    common_name: "svc-noema-daemon",
    iat: nowSec,
    exp: nowSec + 300,
  });
  const humanJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-noema-prod"],
    sub: "noema-operator-1",
    email: "operator@example.com",
    iat: nowSec,
    exp: nowSec + 300,
  });

  // 2. Service Token JWT MUST be rejected with 403 on human NOEMA routes
  for (const [method, path] of [
    ["GET", "/api/noema/topology"],
    ["POST", "/api/noema/loci/spawn"],
    ["POST", "/api/noema/mitosis"],
  ] as const) {
    const svcRes = await worker.fetch(
      new Request(`https://app.animus.wiki${path}`, {
        method,
        headers: { "Cf-Access-Jwt-Assertion": serviceJwt },
      }),
      prodEnv,
    );
    assert.equal(svcRes.status, 403, `Service token MUST be rejected on ${method} ${path}`);
    assert.match(svcRes.headers.get("content-type") ?? "", /application\/problem\+json/);
  }

  // 3. Valid Human CF Access JWT succeeds on GET /api/noema/topology
  const okTopo = await worker.fetch(
    new Request("https://app.animus.wiki/api/noema/topology", {
      headers: { "Cf-Access-Jwt-Assertion": humanJwt },
    }),
    prodEnv,
  );
  assert.equal(okTopo.status, 200);

  // 4. Peer Ed25519 JWT + ACL on /api/noema/envelopes vs HUMAN_REQUIRED on /spawn, /promote, /mitosis
  const { env: devEnv } = createTestEnv();
  const peerA = await createMockDaemonIdentity("peer-sender", "dev");
  const peerB = await createMockDaemonIdentity("peer-receiver", "stable");

  await enrollAndConnectDaemon({ workerFetch: worker.fetch, env: devEnv, identity: peerA });
  const connB = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env: devEnv,
    identity: peerB,
    onA2aRequest(req, socket) {
      socket.send(
        JSON.stringify({
          v: 1,
          type: "a2a.response",
          streamId: req.streamId,
          result: { ...golden.envelopeAck },
        }),
      );
    },
  });
  connB.ws.send(
    JSON.stringify({
      v: 1,
      type: "noema.update",
      noema: {
        entityName: NOEMA_ENTITY_SPECIES,
        fieldRootId: "field-noema-golden-01",
        protocol: NOEMA_CIPHER_PROTOCOL,
        currentFencingEpoch: 7,
        primeLocusId: "locus-shadow-01",
        loci: [makeLocus("locus-shadow-01", "peer-receiver", "shadow", 7, 1)],
        mitosisRuns: [],
      },
    }),
  );
  await waitForTopology(devEnv, (t) => t.loci.some((l) => l.locusId === "locus-shadow-01"));

  const envUrl = "https://app.animus.wiki/api/noema/envelopes";
  const envBytes = new TextEncoder().encode(JSON.stringify(golden.sealedEnvelope));

  // Denied by default-deny ACL
  const deniedJwt = await peerA.createPeerJwt(envUrl, envBytes);
  const deniedRes = await worker.fetch(
    new Request(envUrl, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${deniedJwt}` },
      body: envBytes,
    }),
    devEnv,
  );
  assert.equal(deniedRes.status, 403);
  assert.match(deniedRes.headers.get("content-type") ?? "", /application\/problem\+json/);

  // Grant coding-session ACL
  await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/acl", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        callerHarnessId: "peer-sender",
        targetHarnessId: "peer-receiver",
        allowedSkills: ["coding-session"],
      }),
    }),
    devEnv,
  );

  const allowedJwt = await peerA.createPeerJwt(envUrl, envBytes);
  const allowedRes = await worker.fetch(
    new Request(envUrl, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${allowedJwt}` },
      body: envBytes,
    }),
    devEnv,
  );
  assert.equal(allowedRes.status, 200);
  const allowedAck = (await allowedRes.json()) as NoemaEnvelopeAck;
  assert.equal(allowedAck.relayBlind, true);

  // Replaying same Peer JWT jti -> 401 REPLAY_DETECTED
  const replayRes = await worker.fetch(
    new Request(envUrl, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${allowedJwt}` },
      body: envBytes,
    }),
    devEnv,
  );
  assert.equal(replayRes.status, 401);

  // Peer JWT MUST be blocked (403 HUMAN_REQUIRED) on high-privilege human-only routes
  for (const path of [
    "/api/noema/loci/spawn",
    "/api/noema/loci/locus-shadow-01/promote",
    "/api/noema/mitosis",
  ]) {
    const fullUrl = `https://app.animus.wiki${path}`;
    const bodyBytes = new TextEncoder().encode("{}");
    const peerJwt = await peerA.createPeerJwt(fullUrl, bodyBytes);
    const blocked = await worker.fetch(
      new Request(fullUrl, {
        method: "POST",
        headers: { "content-type": "application/json", authorization: `Bearer ${peerJwt}` },
        body: bodyBytes,
      }),
      devEnv,
    );
    assert.equal(blocked.status, 403, `Peer JWT MUST be rejected on ${path}`);
    const prob = (await blocked.json()) as { error: { code: string } };
    assert.equal(prob.error.code, "HUMAN_REQUIRED");
  }
  await waitForCondition(() => true);
});

test("NOEMA frontend demo fixture & pure field summarizer parity (3 hosts, 10 parallel loci, zero-downtime mitosis)", async () => {
  const demoMod = (await import(resolve(REPO_ROOT, "web/app/public/demo-noema.js"))) as {
    createDemoNoemaTopology: () => NoemaTopologyResponse;
  };
  const viewMod = (await import(resolve(REPO_ROOT, "web/app/public/views/noema.js"))) as {
    summarizeNoemaField: (topo: NoemaTopologyResponse | null) => {
      connected: boolean;
      fencingEpoch: number;
      parallelLoci: number;
      maxDepth: number;
      hostCount: number;
      latestMitosis: MitosisUpgradeRun | null;
    };
  };

  const demoTopo = demoMod.createDemoNoemaTopology();
  assert.equal(demoTopo.entityName, "Animus");
  assert.equal(demoTopo.loci.every((l) => l.entityName === "Animus"), true);
  const summary = viewMod.summarizeNoemaField(demoTopo);
  assert.equal(summary.connected, true);
  assert.equal(summary.hostCount, 3);
  assert.equal(summary.parallelLoci, 10);
  assert.equal(summary.maxDepth, 2);
  assert.ok(summary.latestMitosis);
  assert.equal(isZeroDowntimeMitosis(summary.latestMitosis!), true);

  // Empty/null state after Exit Demo
  const cleared = viewMod.summarizeNoemaField(null);
  assert.equal(cleared.connected, false);
  assert.equal(cleared.parallelLoci, 0);
  assert.equal(cleared.latestMitosis, null);
});
