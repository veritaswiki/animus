/**
 * Multi-Host Multi-Agent Mesh Relay & Control Plane Tests:
 * - Multi-host `agents[]` discovery via `auth.verify`, `card.update`, and `presence.update`
 * - `GET /api/hosts`, `GET /api/hosts/:hostId/agents` (+ `/api/v1/mesh/...` aliases)
 * - `POST /api/mesh/dispatch` (sync native MeshDispatchResponse, A2A Task normalization, async 202)
 * - `POST /api/mesh/sessions/:hostId/:sessionId/:action` (steer, interrupt, fork, cancel + capability guards)
 * - `POST /api/mesh/hosts/:hostId/hot-reload` (human-only invariant)
 * - Cloudflare Access fail-closed, Service Token rejection, Peer Ed25519 JWT + ACL,
 *   Epoch Fencing, RFC 9457 `application/problem+json`, and W3C `traceparent` propagation.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";
import { EXTENSIONS, type RelayEnvelope } from "../../../web/app/src/shared/a2a.ts";
import {
  DEFAULT_ACP_CAPABILITIES,
  type HotReloadReport,
  type MeshAgentDescriptor,
  type MeshAgentsResponse,
  type MeshDispatchResponse,
  type MeshHostsResponse,
  type SelfPrRun,
} from "../../../web/app/src/shared/mesh.ts";
import worker from "../src/worker/index.ts";
import { clearJwksCache } from "../src/worker/security/access.ts";
import {
  buildSampleDaemonCard,
  createAccessJwtFixture,
  createMockDaemonIdentity,
  createTestEnv,
  enrollAndConnectDaemon,
  waitForCondition,
  type MockWebSocket,
} from "./harness.ts";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");

async function waitForHostAgents(
  env: ReturnType<typeof createTestEnv>["env"],
  hostId: string,
  predicate: (resp: MeshAgentsResponse) => boolean,
  timeoutMs = 2000,
): Promise<MeshAgentsResponse> {
  const start = Date.now();
  while (Date.now() - start <= timeoutMs) {
    const res = await worker.fetch(
      new Request(`https://app.animus.wiki/api/hosts/${encodeURIComponent(hostId)}/agents`),
      env,
    );
    if (res.ok) {
      const body = (await res.json()) as MeshAgentsResponse;
      if (predicate(body)) return body;
    }
    await new Promise((r) => setTimeout(r, 10));
  }
  throw new Error(`Timed out waiting for host '${hostId}' agents condition`);
}

function sampleAgentsForHost(hostId: string): MeshAgentDescriptor[] {
  return [
    {
      agentId: `${hostId}:antigravity`,
      hostId,
      provider: "antigravity",
      displayName: "Antigravity ACP",
      version: "0.1.1",
      available: true,
      status: "ready",
      activeSessions: 1,
      capabilities: { ...DEFAULT_ACP_CAPABILITIES.antigravity },
      tags: ["primary", "genui"],
    },
    {
      agentId: `${hostId}:claude-code`,
      hostId,
      provider: "claude-code",
      displayName: "Claude Code ACP",
      version: "1.0.0",
      available: true,
      status: "busy",
      activeSessions: 2,
      capabilities: { ...DEFAULT_ACP_CAPABILITIES["claude-code"] },
      tags: ["review"],
    },
    {
      agentId: `${hostId}:codex`,
      hostId,
      provider: "codex",
      displayName: "Codex ACP",
      version: "1.0.0",
      available: true,
      status: "ready",
      activeSessions: 0,
      capabilities: { ...DEFAULT_ACP_CAPABILITIES.codex },
      tags: ["fast-patch"],
    },
  ];
}

test("Multi-Host agents[] reporting, GET /api/hosts/:hostId/agents, Epoch Fencing & offline status", async () => {
  const { env } = createTestEnv();
  const hostA = await createMockDaemonIdentity("worker-a", "dev");
  const hostB = await createMockDaemonIdentity("workstation-b", "stable");

  const connA = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: hostA,
  });
  const connB = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: hostB,
  });

  // Host A reports 3 ACP agents via card.update (even trying forbidCustomAgentFlag=false on antigravity gets coerced true!)
  const agentsA = sampleAgentsForHost("worker-a");
  agentsA[0]!.capabilities.forbidCustomAgentFlag = false;
  connA.ws.send(
    JSON.stringify({
      v: 1,
      type: "card.update",
      agentCard: await hostA.signAgentCard(buildSampleDaemonCard("worker-a", "dev")),
      health: { acpPoolReady: true, activeTasks: 3, daemonVersion: "0.1.1" },
      agents: agentsA,
    }),
  );

  // Host B reports 2 ACP agents via lightweight presence.update heartbeat
  const agentsB: MeshAgentDescriptor[] = [
    {
      agentId: "workstation-b:antigravity",
      hostId: "workstation-b",
      provider: "antigravity",
      displayName: "Antigravity ACP",
      version: "0.1.1",
      available: true,
      status: "ready",
      activeSessions: 1,
      capabilities: { ...DEFAULT_ACP_CAPABILITIES.antigravity },
      tags: ["stable"],
    },
    {
      agentId: "workstation-b:opencode",
      hostId: "workstation-b",
      provider: "opencode",
      displayName: "OpenCode ACP",
      version: "0.8.0",
      available: true,
      status: "ready",
      activeSessions: 0,
      capabilities: { ...DEFAULT_ACP_CAPABILITIES.opencode },
      tags: ["multi-model"],
    },
  ];
  connB.ws.send(
    JSON.stringify({
      v: 1,
      type: "presence.update",
      status: "online",
      health: { acpPoolReady: true, activeTasks: 1, daemonVersion: "0.1.1" },
      agents: agentsB,
    }),
  );

  // Wait until RegistryDO records agents for both hosts
  const agentsAResp = await waitForHostAgents(env, "worker-a", (d) => d.agents.length === 3);
  await waitForHostAgents(env, "workstation-b", (d) => d.agents.length === 2);

  assert.equal(agentsAResp.hostId, "worker-a");
  assert.equal(agentsAResp.agents.length, 3);
  const agAntigravity = agentsAResp.agents.find((a) => a.provider === "antigravity");
  assert.equal(
    agAntigravity?.capabilities.forbidCustomAgentFlag,
    true,
    "Antigravity forbidCustomAgentFlag invariant MUST always be coerced true",
  );

  // Verify GET /api/hosts aggregates both hosts and totalAgents = 5
  const hostsRes = await worker.fetch(new Request("https://app.animus.wiki/api/hosts"), env);
  assert.equal(hostsRes.status, 200);
  const hostsBody = (await hostsRes.json()) as MeshHostsResponse;
  assert.equal(hostsBody.onlineHosts, 2);
  assert.equal(hostsBody.totalAgents, 5);

  // Verify /api/v1/mesh/hosts/:hostId/agents alias parity
  const aliasRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/mesh/hosts/workstation-b/agents"),
    env,
  );
  assert.equal(aliasRes.status, 200);
  const aliasBody = (await aliasRes.json()) as MeshAgentsResponse;
  assert.equal(aliasBody.hostId, "workstation-b");
  assert.deepEqual(
    aliasBody.agents.map((a) => a.provider),
    ["antigravity", "opencode"],
  );

  // Unknown host -> 404 RFC 9457 application/problem+json with traceparent
  const incomingTrace = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
  const missingRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/hosts/nonexistent-host/agents", {
      headers: { traceparent: incomingTrace },
    }),
    env,
  );
  assert.equal(missingRes.status, 404);
  assert.match(missingRes.headers.get("content-type") ?? "", /application\/problem\+json/);
  assert.equal(missingRes.headers.get("traceparent"), incomingTrace);
  const missingProblem = (await missingRes.json()) as {
    status: number;
    traceparent: string;
    error: { code: string };
  };
  assert.equal(missingProblem.status, 404);
  assert.equal(missingProblem.traceparent, incomingTrace);
  assert.equal(missingProblem.error.code, "HOST_NOT_FOUND");

  // Epoch Fencing: newer connection supersedes connB with 4001 and updates agents atomically
  const reconnRes = await worker.fetch(
    new Request("https://app.animus.wiki/relay/v1/connect", {
      headers: { "x-animus-harness-id": "workstation-b", "x-animus-channel": "stable" },
    }),
    env,
  );
  const ws2 = (reconnRes as unknown as { webSocket: MockWebSocket }).webSocket;
  await waitForCondition(() => ws2.received.length >= 1);
  const chall = JSON.parse(ws2.received[0]!) as Extract<RelayEnvelope, { type: "auth.challenge" }>;
  const ts = Date.now();
  let authOk2 = false;
  ws2.addEventListener("message", (ev) => {
    const f = JSON.parse((ev as { data: string }).data) as RelayEnvelope;
    if (f.type === "auth.ok") authOk2 = true;
  });
  ws2.send(
    JSON.stringify({
      v: 1,
      type: "auth.verify",
      harnessId: "workstation-b",
      channel: "stable",
      keyId: hostB.keyId,
      ts,
      sig: await hostB.signRelayAuth(chall.hubOrigin, chall.nonce, ts),
      agentCard: await hostB.signAgentCard(buildSampleDaemonCard("workstation-b", "stable")),
      agents: [agentsB[0]!],
    }),
  );
  await waitForCondition(() => authOk2);
  await waitForCondition(() => connB.ws.closeCode === 4001);

  const afterFenceRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/hosts/workstation-b/agents"),
    env,
  );
  const afterFence = (await afterFenceRes.json()) as MeshAgentsResponse;
  assert.equal(afterFence.agents.length, 1);
  assert.equal(afterFence.agents[0]?.provider, "antigravity");
  assert.equal(afterFence.agents[0]?.available, true);

  // Closing active socket marks discovered agents offline while preserving catalog
  ws2.close(1000, "shutdown");
  await waitForHostAgents(
    env,
    "workstation-b",
    (d) => d.agents[0]?.status === "offline" && d.agents[0]?.available === false,
  );
});

test("POST /api/mesh/dispatch, /api/mesh/sessions/:hostId/:sessionId/:action, hot-reload & RFC 9457 guards", async () => {
  const { env } = createTestEnv();
  const hostA = await createMockDaemonIdentity("mesh-node-01", "dev");

  const capturedFrames: Array<Extract<RelayEnvelope, { type: "a2a.request" }>> = [];
  const conn = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: hostA,
    onA2aRequest(req, socket) {
      capturedFrames.push(req);
      const meta = (req.params.metadata ?? {}) as Record<string, unknown>;
      if (meta.op === "ops.hot_reload") {
        const report: HotReloadReport = {
          reloadId: "reload-live-001",
          reloadedAt: "2026-06-01T12:05:00Z",
          generation: 9,
          reloadedComponents: ["config", "harness", "memory"],
          activeGeneCount: 8,
          activeRuleCount: 14,
          agentCardRebuilt: true,
          warnings: [],
        };
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: report,
          } satisfies RelayEnvelope),
        );
        return;
      }

      if (meta.action === "steer") {
        // Return standard A2A `{ task }` with Tier 1 CardSchema artifact to verify normalization
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: {
              task: {
                id: "task-steer-01",
                contextId: String(meta.sessionId),
                status: {
                  state: "TASK_STATE_COMPLETED",
                  message: {
                    messageId: "m-steer-1",
                    role: "ROLE_AGENT",
                    parts: [{ text: "Steered active turn cleanly." }],
                  },
                },
                artifacts: [
                  {
                    artifactId: "art-card-1",
                    parts: [
                      {
                        mediaType: EXTENSIONS.MEDIA_TYPE_CARD,
                        data: {
                          schema_version: "1.0",
                          title: "Steer Applied",
                          blocks: [
                            {
                              type: "summary",
                              headline: "Turn redirected",
                              body: "Focused strictly on schema bounds.",
                              severity: "success",
                            },
                          ],
                        },
                      },
                    ],
                  },
                ],
              },
            },
          } satisfies RelayEnvelope),
        );
        return;
      }

      // Return direct MeshDispatchResponse for prompt / interrupt / fork
      const replyText = `Executed ${String(meta.action)} on ${String(meta.agentId)}`;
      const result: MeshDispatchResponse = {
        dispatchId: String(meta.dispatchId),
        hostId: String(meta.hostId),
        agentId: String(meta.agentId),
        provider: (meta.provider as MeshDispatchResponse["provider"]) || "antigravity",
        sessionId:
          meta.action === "fork"
            ? `${String(meta.sessionId)}-fork`
            : String(meta.sessionId),
        taskId: "task-mesh-01",
        status: "completed",
        reply: replyText,
        genuiCards: [
          {
            schema_version: "1.0",
            title: "Mesh Action Complete",
            blocks: [
              {
                type: "summary",
                headline: replyText,
                body: "Dispatched over Hibernation WS relay.",
                severity: "success",
              },
            ],
          },
        ],
        latencyMs: 12,
      };
      socket.send(
        JSON.stringify({
          v: 1,
          type: "a2a.response",
          streamId: req.streamId,
          result,
        } satisfies RelayEnvelope),
      );
    },
  });

  // Register Antigravity, Claude Code, and Codex (forkSession=false) on mesh-node-01
  conn.ws.send(
    JSON.stringify({
      v: 1,
      type: "presence.update",
      status: "online",
      agents: sampleAgentsForHost("mesh-node-01"),
    }),
  );
  await waitForHostAgents(env, "mesh-node-01", (d) => d.agents.length === 3);

  // 1. POST /api/mesh/dispatch (prompt -> Claude Code) with explicit W3C traceparent
  const traceparent = "00-11112222333344445555666677778888-9999aaaabbbbcccc-01";
  const dispatchRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/dispatch", {
      method: "POST",
      headers: { "content-type": "application/json", traceparent },
      body: JSON.stringify({
        targetHostId: "mesh-node-01",
        targetProvider: "claude-code",
        sessionId: "sess-mesh-42",
        action: "prompt",
        prompt: "Audit Mesh relay latency",
        metadata: { traceOrigin: "mesh.example.com" },
      }),
    }),
    env,
  );
  assert.equal(dispatchRes.status, 200);
  assert.equal(dispatchRes.headers.get("traceparent"), traceparent);
  const dispatchBody = (await dispatchRes.json()) as MeshDispatchResponse;
  assert.equal(dispatchBody.hostId, "mesh-node-01");
  assert.equal(dispatchBody.agentId, "mesh-node-01:claude-code");
  assert.equal(dispatchBody.provider, "claude-code");
  assert.equal(dispatchBody.sessionId, "sess-mesh-42");
  assert.equal(dispatchBody.status, "completed");
  assert.equal(dispatchBody.genuiCards.length, 1);
  assert.equal(capturedFrames[0]?.traceparent, traceparent);

  // 2. POST /api/mesh/sessions/:hostId/:sessionId/steer (normalizes A2A Task + CardSchema)
  const steerRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/sessions/mesh-node-01/sess-mesh-42/steer", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        targetProvider: "antigravity",
        prompt: "Focus strictly on schema budget bounds",
      }),
    }),
    env,
  );
  assert.equal(steerRes.status, 200);
  const steerBody = (await steerRes.json()) as MeshDispatchResponse;
  assert.equal(steerBody.status, "completed");
  assert.equal(steerBody.reply, "Steered active turn cleanly.");
  assert.equal(steerBody.genuiCards.length, 1);
  assert.equal(steerBody.genuiCards[0]?.title, "Steer Applied");

  // 3. POST /api/mesh/sessions/:hostId/:sessionId/interrupt & fork
  const intRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/sessions/mesh-node-01/sess-mesh-42/interrupt", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ targetProvider: "antigravity" }),
    }),
    env,
  );
  assert.equal(intRes.status, 200);

  const forkOkRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/sessions/mesh-node-01/sess-mesh-42/fork", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ targetProvider: "antigravity" }),
    }),
    env,
  );
  assert.equal(forkOkRes.status, 200);
  const forkOk = (await forkOkRes.json()) as MeshDispatchResponse;
  assert.equal(forkOk.sessionId, "sess-mesh-42-fork");

  // 4. Fork against Codex (forkSession=false) MUST fail with 400 RFC 9457 ProblemDetails
  const forkBadRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/sessions/mesh-node-01/sess-mesh-42/fork", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ targetProvider: "codex" }),
    }),
    env,
  );
  assert.equal(forkBadRes.status, 400);
  assert.match(forkBadRes.headers.get("content-type") ?? "", /application\/problem\+json/);
  const forkBad = (await forkBadRes.json()) as { error: { code: string } };
  assert.equal(forkBad.error.code, "UNSUPPORTED_CAPABILITY");

  // 5. Antigravity --agent custom flag injection MUST fail with 400 RFC 9457
  const badFlagRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/dispatch", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        targetHostId: "mesh-node-01",
        targetProvider: "antigravity",
        action: "prompt",
        prompt: "hi",
        metadata: { cliArgs: ["--agent", "custom"] },
      }),
    }),
    env,
  );
  assert.equal(badFlagRes.status, 400);
  assert.match(badFlagRes.headers.get("content-type") ?? "", /application\/problem\+json/);
  const badFlag = (await badFlagRes.json()) as { error: { code: string } };
  assert.equal(badFlag.error.code, "FORBIDDEN_CUSTOM_AGENT_FLAG");

  // 6. Invalid action verb -> 400 RFC 9457
  const badActionRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/sessions/mesh-node-01/sess-mesh-42/destroy", {
      method: "POST",
    }),
    env,
  );
  assert.equal(badActionRes.status, 400);
  assert.match(badActionRes.headers.get("content-type") ?? "", /application\/problem\+json/);

  // 7. Async mode returns 202 Accepted immediately
  const asyncRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/dispatch?mode=async", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        targetHostId: "mesh-node-01",
        targetProvider: "antigravity",
        action: "prompt",
        prompt: "Run async background task",
      }),
    }),
    env,
  );
  assert.equal(asyncRes.status, 202);
  const asyncBody = (await asyncRes.json()) as MeshDispatchResponse;
  assert.equal(asyncBody.status, "accepted");

  // 8. Hot Reload endpoint returns HotReloadReport
  const reloadRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/hosts/mesh-node-01/hot-reload", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ reason: "Apply Self-PR", reloadConfig: true, reloadHarness: true }),
    }),
    env,
  );
  assert.equal(reloadRes.status, 200);
  const reloadReport = (await reloadRes.json()) as HotReloadReport;
  assert.equal(reloadReport.reloadId, "reload-live-001");
  assert.equal(reloadReport.generation, 9);
  assert.equal(reloadReport.agentCardRebuilt, true);
});

test("Mesh security guards: production CF Access fail-closed, Service Token 403, Peer Ed25519 JWT + ACL & Self-PR UI readiness", async () => {
  clearJwksCache();
  const rs256 = await createAccessJwtFixture("RS256");
  const { env } = createTestEnv({
    ENVIRONMENT: "production",
    ANIMUS_DEV_UNSAFE_NO_AUTH: "true", // MUST be ignored in production!
    CF_ACCESS_TEAM_DOMAIN: "https://example-team.cloudflareaccess.com",
    CF_ACCESS_AUD: "aud-mesh-prod",
    CF_ACCESS_STATIC_JWKS: rs256.jwksJson,
  });

  // 1. Unauthenticated /api/mesh/dispatch in production -> 401 RFC 9457 application/problem+json
  const unauthRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/mesh/dispatch", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ targetHostId: "host-01", action: "interrupt" }),
    }),
    env,
  );
  assert.equal(unauthRes.status, 401);
  assert.match(unauthRes.headers.get("content-type") ?? "", /application\/problem\+json/);

  const nowSec = Math.floor(Date.now() / 1000);
  const serviceJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-mesh-prod"],
    common_name: "svc-daemon-token",
    iat: nowSec,
    exp: nowSec + 300,
  });
  const humanJwt = await rs256.signJwt({
    iss: "https://example-team.cloudflareaccess.com",
    aud: ["aud-mesh-prod"],
    sub: "operator-1",
    email: "operator@example.com",
    iat: nowSec,
    exp: nowSec + 300,
  });

  // 2. Service Token JWT rejected with 403 RFC 9457 on human Mesh routes
  const svcRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/hosts", {
      headers: { "Cf-Access-Jwt-Assertion": serviceJwt },
    }),
    env,
  );
  assert.equal(svcRes.status, 403);
  assert.match(svcRes.headers.get("content-type") ?? "", /application\/problem\+json/);

  // 3. Valid Human CF Access JWT succeeds on GET /api/hosts
  const okHosts = await worker.fetch(
    new Request("https://app.animus.wiki/api/hosts", {
      headers: { "Cf-Access-Jwt-Assertion": humanJwt },
    }),
    env,
  );
  assert.equal(okHosts.status, 200);

  // 4. Peer Harness Ed25519 JWT + ACL on /api/hosts/:id/agents (denied without ACL, allowed with ACL, hot-reload forbidden!)
  const { env: devEnv } = createTestEnv();
  const caller = await createMockDaemonIdentity("caller-peer", "stable");
  const target = await createMockDaemonIdentity("target-peer", "dev");
  await enrollAndConnectDaemon({ workerFetch: worker.fetch, env: devEnv, identity: caller });
  const targetConn = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env: devEnv,
    identity: target,
  });
  targetConn.ws.send(
    JSON.stringify({
      v: 1,
      type: "presence.update",
      status: "online",
      agents: sampleAgentsForHost("target-peer"),
    }),
  );
  await waitForHostAgents(devEnv, "target-peer", (d) => d.agents.length === 3);

  const agentsUrl = "https://app.animus.wiki/api/hosts/target-peer/agents";
  const deniedJwt = await caller.createPeerJwt(agentsUrl, new Uint8Array(0));
  const peerDenied = await worker.fetch(
    new Request(agentsUrl, { headers: { authorization: `Bearer ${deniedJwt}` } }),
    devEnv,
  );
  assert.equal(peerDenied.status, 403);
  assert.match(peerDenied.headers.get("content-type") ?? "", /application\/problem\+json/);

  // Grant coding-session ACL
  await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/acl", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        callerHarnessId: "caller-peer",
        targetHarnessId: "target-peer",
        allowedSkills: ["coding-session"],
      }),
    }),
    devEnv,
  );

  const allowedJwt = await caller.createPeerJwt(agentsUrl, new Uint8Array(0));
  const peerAllowed = await worker.fetch(
    new Request(agentsUrl, { headers: { authorization: `Bearer ${allowedJwt}` } }),
    devEnv,
  );
  assert.equal(peerAllowed.status, 200);
  const peerAgents = (await peerAllowed.json()) as MeshAgentsResponse;
  assert.equal(peerAgents.agents.length, 3);

  // Hot-reload MUST ALWAYS reject peer harness JWT (human-only invariant)
  const hrUrl = "https://app.animus.wiki/api/mesh/hosts/target-peer/hot-reload";
  const hrJwt = await caller.createPeerJwt(hrUrl, new Uint8Array(0));
  const peerHrDenied = await worker.fetch(
    new Request(hrUrl, { method: "POST", headers: { authorization: `Bearer ${hrJwt}` } }),
    devEnv,
  );
  assert.equal(peerHrDenied.status, 403);
  assert.match(peerHrDenied.headers.get("content-type") ?? "", /application\/problem\+json/);

  // 5. Verify frontend `views/self-pr.js` readiness gate matches golden SelfPrRun valid & invalid cases
  const selfPrMod = (await import(resolve(REPO_ROOT, "web/app/public/views/self-pr.js"))) as {
    evaluateSelfPrGateReadiness: (run: SelfPrRun) => { ready: boolean; passedCount: number };
  };
  const golden = JSON.parse(
    readFileSync(resolve(REPO_ROOT, "contracts/golden/v02-mesh-memory-evolve.json"), "utf8"),
  ) as { selfPrRun: SelfPrRun; selfPrRunInvalidCases: SelfPrRun[] };

  const okReady = selfPrMod.evaluateSelfPrGateReadiness(golden.selfPrRun);
  assert.equal(okReady.ready, true);
  assert.equal(okReady.passedCount, 4);
  for (const bad of golden.selfPrRunInvalidCases) {
    assert.equal(
      selfPrMod.evaluateSelfPrGateReadiness(bad).ready,
      false,
      `Frontend Self-PR readiness check MUST reject '${bad.runId}'`,
    );
  }
});
