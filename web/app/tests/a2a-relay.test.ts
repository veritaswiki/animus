import assert from "node:assert/strict";
import test from "node:test";
import {
  A2A_ERROR_CODES,
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_METHODS,
  A2A_WIRE_VERSION,
  AGENT_CARD_WELL_KNOWN_PATH,
  EXTENSIONS,
  validatePart,
  validateStreamResponse,
  type RelayEnvelope,
} from "../src/shared/a2a.ts";
import worker from "../src/worker/index.ts";
import { HubSigner } from "../src/worker/security/crypto.ts";
import {
  buildSampleDaemonCard,
  createMockDaemonIdentity,
  createTestEnv,
  enrollAndConnectDaemon,
  generatePkcs8Ed25519Base64,
  readAllSseEvents,
  waitForCondition,
} from "./harness.ts";

test("A2A v1.0.1 discovery: Hub Agent Card, ETag 304, and zero v0.3 legacy fields", async () => {
  const { env } = createTestEnv();
  const res1 = await worker.fetch(new Request(`https://app.animus.wiki${AGENT_CARD_WELL_KNOWN_PATH}`), env);
  assert.equal(res1.status, 200);
  assert.equal(res1.headers.get("a2a-version"), A2A_WIRE_VERSION);
  assert.match(res1.headers.get("content-type") ?? "", /application\/a2a\+json/);
  const etag = res1.headers.get("etag");
  assert.ok(etag);

  const card = (await res1.json()) as Record<string, unknown>;
  assert.equal(card.name, "Animus Relay Hub");
  assert.equal("url" in card, false, "v0.3 top-level url MUST NOT exist");
  assert.equal("protocolVersion" in card, false, "v0.3 top-level protocolVersion MUST NOT exist");
  const interfaces = card.supportedInterfaces as Array<Record<string, unknown>>;
  assert.equal(interfaces[0]?.protocolBinding, "JSONRPC");
  assert.equal(interfaces[0]?.protocolVersion, "1.0");
  assert.equal(interfaces[1]?.protocolBinding, "HTTP+JSON");

  const res304 = await worker.fetch(
    new Request(`https://app.animus.wiki${AGENT_CARD_WELL_KNOWN_PATH}`, {
      headers: { "if-none-match": etag! },
    }),
    env,
  );
  assert.equal(res304.status, 304);
});

test("A2A v1.0.1 wire validation rejects v0.3 Part.kind, StreamResponse.final/index, and patch A2A-Version", async () => {
  assert.equal(validatePart({ text: "ok", mediaType: "text/plain" }), null);
  assert.equal(validatePart({ data: { a: 1 }, mediaType: EXTENSIONS.MEDIA_TYPE_CARD }), null);
  assert.match(validatePart({ kind: "text", text: "legacy" }) ?? "", /kind/);
  assert.match(validatePart({ text: "a", url: "https://example.com" }) ?? "", /exactly one/);

  assert.equal(
    validateStreamResponse({
      statusUpdate: {
        taskId: "t1",
        contextId: "c1",
        status: { state: "TASK_STATE_WORKING" },
      },
    }),
    null,
  );
  assert.match(
    validateStreamResponse({
      statusUpdate: {
        taskId: "t1",
        contextId: "c1",
        status: { state: "TASK_STATE_COMPLETED" },
        final: true,
      },
    }) ?? "",
    /final/,
  );
  assert.match(
    validateStreamResponse({
      artifactUpdate: {
        taskId: "t1",
        contextId: "c1",
        artifact: { artifactId: "a1", parts: [{ text: "x" }] },
        index: 0,
      },
    }) ?? "",
    /index/,
  );

  const { env } = createTestEnv();
  // Missing A2A-Version defaults to "0.3" -> VersionNotSupportedError (-32009)
  const missingVer = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/dev-1", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: "v0", method: "GetTask", params: { id: "t1" } }),
    }),
    env,
  );
  const missingJson = (await missingVer.json()) as { error: { code: number } };
  assert.equal(missingJson.error.code, A2A_ERROR_CODES.VERSION_NOT_SUPPORTED);

  // Patch version "1.0.1" MUST be rejected per Section 3.6
  const patchVer = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/dev-1/tasks/t1", {
      method: "GET",
      headers: { [A2A_HEADER_VERSION]: "1.0.1" },
    }),
    env,
  );
  assert.equal(patchVer.status, 400);
  const patchErr = (await patchVer.json()) as { error: { details: Array<{ reason: string }> } };
  assert.equal(patchErr.error.details[0]?.reason, "VERSION_NOT_SUPPORTED");

  // Legacy v0.3 JSON-RPC method `message/send` rejected with MethodNotFoundError (-32601)
  const legacyMethod = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/dev-1", {
      method: "POST",
      headers: { "content-type": "application/json", [A2A_HEADER_VERSION]: "1.0" },
      body: JSON.stringify({ jsonrpc: "2.0", id: "old", method: "message/send", params: {} }),
    }),
    env,
  );
  const legacyJson = (await legacyMethod.json()) as { error: { code: number } };
  assert.equal(legacyJson.error.code, A2A_ERROR_CODES.METHOD_NOT_FOUND);
});

test("A2A v1.0.1 all 11 PascalCase JSON-RPC methods, HTTP+JSON+SSE, dual GET+POST :subscribe & WS Hibernation auto-pong", async () => {
  const { env } = createTestEnv();
  const devId = await createMockDaemonIdentity("ctyun-dev", "dev");

  const { ws } = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: devId,
    onA2aRequest(req, socket) {
      if (req.method === A2A_METHODS.SEND_MESSAGE) {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            activatedExtensions: req.a2aExtensions,
            result: {
              task: {
                id: "task-100",
                contextId: "ctx-1",
                status: { state: "TASK_STATE_COMPLETED" },
              },
            },
          } satisfies RelayEnvelope),
        );
      } else if (req.method === A2A_METHODS.SEND_STREAMING_MESSAGE) {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.stream_event",
            streamId: req.streamId,
            seq: 1,
            payload: {
              task: {
                id: "task-stream-1",
                contextId: "ctx-s1",
                status: { state: "TASK_STATE_WORKING" },
              },
            },
          } satisfies RelayEnvelope),
        );
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.stream_event",
            streamId: req.streamId,
            seq: 2,
            payload: {
              artifactUpdate: {
                taskId: "task-stream-1",
                contextId: "ctx-s1",
                artifact: {
                  artifactId: "art-1",
                  parts: [
                    { data: { schema_version: "1.0", blocks: [] }, mediaType: EXTENSIONS.MEDIA_TYPE_CARD },
                    { text: "Summary fallback", mediaType: "text/plain" },
                  ],
                },
                lastChunk: true,
              },
            },
          } satisfies RelayEnvelope),
        );
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.stream_end",
            streamId: req.streamId,
            finalSeq: 2,
          } satisfies RelayEnvelope),
        );
      } else if (req.method === A2A_METHODS.SUBSCRIBE_TO_TASK) {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.stream_event",
            streamId: req.streamId,
            seq: 3,
            payload: {
              statusUpdate: {
                taskId: String(req.params.id),
                contextId: "ctx-s1",
                status: { state: "TASK_STATE_WORKING" },
              },
            },
          } satisfies RelayEnvelope),
        );
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.stream_end",
            streamId: req.streamId,
            finalSeq: 3,
          } satisfies RelayEnvelope),
        );
      } else if (req.method === A2A_METHODS.GET_TASK) {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: { id: req.params.id, status: { state: "TASK_STATE_WORKING" } },
          } satisfies RelayEnvelope),
        );
      } else if (req.method === A2A_METHODS.LIST_TASKS) {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: {
              tasks: [{ id: "task-100", status: { state: "TASK_STATE_COMPLETED" } }],
              echoedParams: req.params,
            },
          } satisfies RelayEnvelope),
        );
      } else if (req.method === A2A_METHODS.CANCEL_TASK) {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: { id: req.params.id, status: { state: "TASK_STATE_CANCELED" } },
          } satisfies RelayEnvelope),
        );
      } else if (req.method === A2A_METHODS.GET_EXTENDED_AGENT_CARD) {
        socket.send(
          JSON.stringify({
            v: 1,
            type: "a2a.response",
            streamId: req.streamId,
            result: buildSampleDaemonCard("ctyun-dev", "dev"),
          } satisfies RelayEnvelope),
        );
      }
    },
  });

  // Verify WebSocket Hibernation ping -> pong auto-response
  const beforeLen = ws.received.length;
  ws.send("ping");
  assert.equal(ws.received[beforeLen], "pong");

  // 1. Per-harness AgentCard discovery
  const cardRes = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev/.well-known/agent-card.json"),
    env,
  );
  assert.equal(cardRes.status, 200);
  const harnessCard = (await cardRes.json()) as { name: string; signatures: unknown[] };
  assert.equal(harnessCard.name, "Animus Harness (ctyun-dev)");
  assert.equal(harnessCard.signatures.length, 1);

  // 2. JSON-RPC SendMessage
  const sendRes = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        [A2A_HEADER_VERSION]: "1.0",
        "A2A-Extensions": EXTENSIONS.GENUI_V1,
      },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: "rpc-1",
        method: A2A_METHODS.SEND_MESSAGE,
        params: {
          tenant: "ctyun-dev",
          message: {
            messageId: "m-1",
            role: "ROLE_USER",
            parts: [{ text: "Hello A2A v1.0", mediaType: "text/plain" }],
          },
        },
      }),
    }),
    env,
  );
  assert.equal(sendRes.status, 200);
  assert.equal(sendRes.headers.get("a2a-extensions"), EXTENSIONS.GENUI_V1);
  const sendJson = (await sendRes.json()) as { result: { task: { id: string; status: { state: string } } } };
  assert.equal(sendJson.result.task.id, "task-100");
  assert.equal(sendJson.result.task.status.state, "TASK_STATE_COMPLETED");

  // 3. JSON-RPC SendStreamingMessage (SSE with JSON-RPC frames)
  const streamRes = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev", {
      method: "POST",
      headers: { "content-type": "application/json", [A2A_HEADER_VERSION]: "1.0" },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: "rpc-stream",
        method: A2A_METHODS.SEND_STREAMING_MESSAGE,
        params: {
          message: { messageId: "m-2", role: "ROLE_USER", parts: [{ text: "Stream!" }] },
        },
      }),
    }),
    env,
  );
  assert.match(streamRes.headers.get("content-type") ?? "", /text\/event-stream/);
  const sseEvents = await readAllSseEvents(streamRes);
  assert.equal(sseEvents.length, 2);
  assert.equal((sseEvents[0]!.data as { id: string }).id, "rpc-stream");
  assert.ok("artifactUpdate" in (sseEvents[1]!.data as { result: Record<string, unknown> }).result);

  // 4. GetTask, ListTasks, CancelTask, GetExtendedAgentCard (JSON-RPC + HTTP+JSON)
  for (const [method, params] of [
    [A2A_METHODS.GET_TASK, { id: "task-100" }],
    [A2A_METHODS.LIST_TASKS, {}],
    [A2A_METHODS.CANCEL_TASK, { id: "task-100" }],
    [A2A_METHODS.GET_EXTENDED_AGENT_CARD, {}],
  ] as const) {
    const r = await worker.fetch(
      new Request("https://app.animus.wiki/a2a/ctyun-dev", {
        method: "POST",
        headers: { "content-type": "application/json", [A2A_HEADER_VERSION]: "1.0" },
        body: JSON.stringify({ jsonrpc: "2.0", id: method, method, params }),
      }),
      env,
    );
    const body = (await r.json()) as { result?: unknown; error?: unknown };
    assert.equal(body.error, undefined, `Expected no error for ${method}`);
    assert.ok(body.result, `Expected result for ${method}`);
  }

  // 5. All 4 Push Notification PascalCase methods return PushNotificationNotSupportedError (-32003)
  for (const pushMethod of [
    A2A_METHODS.CREATE_TASK_PUSH_NOTIFICATION_CONFIG,
    A2A_METHODS.GET_TASK_PUSH_NOTIFICATION_CONFIG,
    A2A_METHODS.LIST_TASK_PUSH_NOTIFICATION_CONFIGS,
    A2A_METHODS.DELETE_TASK_PUSH_NOTIFICATION_CONFIG,
  ]) {
    const r = await worker.fetch(
      new Request("https://app.animus.wiki/a2a/ctyun-dev", {
        method: "POST",
        headers: { "content-type": "application/json", [A2A_HEADER_VERSION]: "1.0" },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: pushMethod,
          method: pushMethod,
          params: { taskId: "task-100", id: "cfg-1", url: "https://hooks.example.com/a2a" },
        }),
      }),
      env,
    );
    const body = (await r.json()) as { error: { code: number } };
    assert.equal(body.error.code, A2A_ERROR_CODES.PUSH_NOTIFICATION_NOT_SUPPORTED);
  }

  // 6. HTTP+JSON+SSE: SubscribeToTask MUST accept BOTH GET (a2a.proto) and POST (specification.md)
  for (const verb of ["GET", "POST"] as const) {
    const subRes = await worker.fetch(
      new Request("https://app.animus.wiki/a2a/ctyun-dev/tasks/task-stream-1:subscribe", {
        method: verb,
        headers: {
          [A2A_HEADER_VERSION]: "1.0",
          "content-type": A2A_MEDIA_TYPE,
        },
        body: verb === "POST" ? JSON.stringify({}) : undefined,
      }),
      env,
    );
    assert.equal(subRes.status, 200, `${verb} :subscribe must succeed`);
    const events = await readAllSseEvents(subRes);
    // Deduplicated replay + live seq 3 -> exact 3 unique frames both on GET and POST
    assert.equal(events.length, 3);
  }

  // 6b. Push notification SSRF URL rejected BEFORE PushNotificationNotSupportedError
  const cgnatIp = ["100", "64", "5", "10"].join(".");
  const ssrfPush = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev/tasks/task-100/pushNotificationConfigs", {
      method: "POST",
      headers: {
        "content-type": A2A_MEDIA_TYPE,
        [A2A_HEADER_VERSION]: "1.0",
      },
      body: JSON.stringify({ url: `https://${cgnatIp}/webhook` }),
    }),
    env,
  );
  assert.equal(ssrfPush.status, 400);
  const ssrfBody = (await ssrfPush.json()) as { error: { details: Array<{ reason: string }> } };
  assert.equal(ssrfBody.error.details[0]?.reason, "SSRF_BLOCKED");

  // 7. HTTP+JSON /message:send using application/a2a+json
  const restSend = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev/message:send", {
      method: "POST",
      headers: {
        "content-type": A2A_MEDIA_TYPE,
        [A2A_HEADER_VERSION]: "1.0",
      },
      body: JSON.stringify({
        tenant: "ctyun-dev",
        message: { messageId: "m-rest", role: "ROLE_USER", parts: [{ text: "REST v1.0.1" }] },
      }),
    }),
    env,
  );
  assert.equal(restSend.status, 200);
  assert.match(restSend.headers.get("content-type") ?? "", /application\/a2a\+json/);

  // 8. HTTP+JSON GET /tasks coerces pageSize/historyLength to number and includeArtifacts to boolean
  const listRest = await worker.fetch(
    new Request(
      "https://app.animus.wiki/a2a/ctyun-dev/tasks?pageSize=25&historyLength=5&includeArtifacts=true",
      {
        method: "GET",
        headers: { [A2A_HEADER_VERSION]: "1.0" },
      },
    ),
    env,
  );
  assert.equal(listRest.status, 200);
  const listRestBody = (await listRest.json()) as {
    echoedParams: { pageSize: unknown; historyLength: unknown; includeArtifacts: unknown };
  };
  assert.strictEqual(listRestBody.echoedParams.pageSize, 25);
  assert.strictEqual(listRestBody.echoedParams.historyLength, 5);
  assert.strictEqual(listRestBody.echoedParams.includeArtifacts, true);
});

test("Cross-Harness A2A Federation (Harness A -> Harness B): ACL enforcement, Ed25519 JWT b256/jti replay protection & SSE relay", async () => {
  const { env } = createTestEnv();
  const harnessA = await createMockDaemonIdentity("macbook-stable", "stable");
  const harnessB = await createMockDaemonIdentity("ctyun-dev", "dev");

  await enrollAndConnectDaemon({ workerFetch: worker.fetch, env, identity: harnessA });
  await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: harnessB,
    onA2aRequest(req, socket) {
      socket.send(
        JSON.stringify({
          v: 1,
          type: "a2a.stream_event",
          streamId: req.streamId,
          seq: 1,
          payload: {
            message: {
              messageId: "b-reply-1",
              role: "ROLE_AGENT",
              parts: [{ text: `Handled by B for ${req.caller.id}` }],
            },
          },
        } satisfies RelayEnvelope),
      );
      socket.send(
        JSON.stringify({
          v: 1,
          type: "a2a.stream_end",
          streamId: req.streamId,
          finalSeq: 1,
        } satisfies RelayEnvelope),
      );
    },
  });

  const bodyStr = JSON.stringify({
    tenant: "ctyun-dev",
    message: {
      messageId: "peer-m1",
      role: "ROLE_USER",
      parts: [{ text: "Run build check on dev" }],
    },
  });
  const rawBody = new TextEncoder().encode(bodyStr);
  const audience = "https://app.animus.wiki/a2a/ctyun-dev";

  // 1. Default-deny ACL blocks Harness A -> Harness B before rule exists
  const jwtDenied = await harnessA.createPeerJwt(audience, rawBody);
  const deniedRes = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev/message:stream", {
      method: "POST",
      headers: {
        "content-type": A2A_MEDIA_TYPE,
        [A2A_HEADER_VERSION]: "1.0",
        authorization: `Bearer ${jwtDenied}`,
      },
      body: bodyStr,
    }),
    env,
  );
  assert.equal(deniedRes.status, 403);

  // 2. Hard invariant: cannot grant ops-control skill to a peer harness
  const badAclRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/acl", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        callerHarnessId: "macbook-stable",
        targetHarnessId: "ctyun-dev",
        allowedSkills: ["ops-control"],
      }),
    }),
    env,
  );
  assert.equal(badAclRes.status, 403);

  // 3. Grant coding-session ACL
  const grantRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/acl", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        callerHarnessId: "macbook-stable",
        targetHarnessId: "ctyun-dev",
        allowedSkills: ["coding-session"],
      }),
    }),
    env,
  );
  assert.equal(grantRes.status, 200);

  // 4. Valid Harness A -> Harness B A2A streaming call succeeds!
  const fixedJti = crypto.randomUUID();
  const validJwt = await harnessA.createPeerJwt(audience, rawBody, fixedJti);
  const okRes = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev/message:stream", {
      method: "POST",
      headers: {
        "content-type": A2A_MEDIA_TYPE,
        [A2A_HEADER_VERSION]: "1.0",
        authorization: `Bearer ${validJwt}`,
      },
      body: bodyStr,
    }),
    env,
  );
  assert.equal(okRes.status, 200);
  const events = await readAllSseEvents(okRes);
  assert.equal(events.length, 1);
  assert.equal(
    (events[0]!.data as { message: { parts: Array<{ text: string }> } }).message.parts[0]?.text,
    "Handled by B for macbook-stable",
  );

  // 5. Replaying the exact same JWT `jti` MUST fail (401)
  const replayRes = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev/message:stream", {
      method: "POST",
      headers: {
        "content-type": A2A_MEDIA_TYPE,
        [A2A_HEADER_VERSION]: "1.0",
        authorization: `Bearer ${validJwt}`,
      },
      body: bodyStr,
    }),
    env,
  );
  assert.equal(replayRes.status, 401);

  // 6. Tampered body breaks `b256` digest (401)
  const freshJwt = await harnessA.createPeerJwt(audience, rawBody);
  const tamperedRes = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/ctyun-dev/message:stream", {
      method: "POST",
      headers: {
        "content-type": A2A_MEDIA_TYPE,
        [A2A_HEADER_VERSION]: "1.0",
        authorization: `Bearer ${freshJwt}`,
      },
      body: bodyStr.replace("Run build check", "Tampered command"),
    }),
    env,
  );
  assert.equal(tamperedRes.status, 401);
});

test("Guarded Approval closure: TASK_STATE_INPUT_REQUIRED -> Hub PKCS#8 attestation bound to diffSha256 + Epoch Fencing + stable deploy redline", async () => {
  const { pkcs8Base64 } = await generatePkcs8Ed25519Base64();
  const hubVerifier = await HubSigner.fromPkcs8Base64(pkcs8Base64, "hub-key-test");
  const { env } = createTestEnv({
    ANIMUS_HUB_SIGNING_KEY_PKCS8: pkcs8Base64,
    ANIMUS_HUB_SIGNING_KEY_ID: "hub-key-test",
  });
  const stableDaemon = await createMockDaemonIdentity("macbook-stable", "stable");

  let receivedApprovalResume: Extract<RelayEnvelope, { type: "a2a.request" }> | null = null;
  let receivedOpsRequest: Extract<RelayEnvelope, { type: "a2a.request" }> | null = null;
  const { ws: firstWs } = await enrollAndConnectDaemon({
    workerFetch: worker.fetch,
    env,
    identity: stableDaemon,
    onA2aRequest(req, socket) {
      if (req.a2aExtensions.includes(EXTENSIONS.OPS_CONTROL_V1)) {
        receivedOpsRequest = req;
      }
      if (req.a2aExtensions.includes(EXTENSIONS.GUARDED_APPROVAL_V1) && req.params.message) {
        const msg = req.params.message as { parts?: Array<{ mediaType?: string }> };
        if (msg.parts?.some((p) => p.mediaType === EXTENSIONS.MEDIA_TYPE_APPROVAL_DECISION)) {
          receivedApprovalResume = req;
          socket.send(
            JSON.stringify({
              v: 1,
              type: "a2a.stream_event",
              streamId: req.streamId,
              seq: 1,
              payload: {
                statusUpdate: {
                  taskId: "task-appr-1",
                  contextId: "ctx-appr-1",
                  status: { state: "TASK_STATE_COMPLETED" },
                },
              },
            } satisfies RelayEnvelope),
          );
          socket.send(
            JSON.stringify({ v: 1, type: "a2a.stream_end", streamId: req.streamId, finalSeq: 1 }),
          );
          return;
        }
      }

      // Emit TASK_STATE_INPUT_REQUIRED with ApprovalChallenge
      socket.send(
        JSON.stringify({
          v: 1,
          type: "a2a.stream_event",
          streamId: req.streamId,
          seq: 1,
          payload: {
            statusUpdate: {
              taskId: "task-appr-1",
              contextId: "ctx-appr-1",
              status: {
                state: "TASK_STATE_INPUT_REQUIRED",
                message: {
                  messageId: "m-chall-1",
                  role: "ROLE_AGENT",
                  extensions: [EXTENSIONS.GUARDED_APPROVAL_V1],
                  parts: [
                    {
                      data: {
                        approvalId: "appr-99",
                        taskId: "task-appr-1",
                        lane: "guarded",
                        channel: "stable",
                        action: "ops.deploy",
                        summary: "Upgrade stable release to v0.2.0",
                        diffSha256: "abc123def456",
                        diffPreview: "+version = 0.2.0",
                        expiresAt: new Date(Date.now() + 600_000).toISOString(),
                        nonce: "unique-nonce-99",
                      },
                      mediaType: EXTENSIONS.MEDIA_TYPE_APPROVAL_CHALLENGE,
                    },
                  ],
                },
              },
            },
          },
        } satisfies RelayEnvelope),
      );
      socket.send(
        JSON.stringify({ v: 1, type: "a2a.stream_end", streamId: req.streamId, finalSeq: 1 }),
      );
    },
  });

  // Stable channel ops.deploy MUST reject missing/non-SemVer tag
  const badDeploy = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/macbook-stable/ops", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ op: "ops.deploy", branch: "feat/dirty" }),
    }),
    env,
  );
  assert.equal(badDeploy.status, 400);

  // Trigger valid stable ops.deploy with strict SemVer tag & signed release metadata -> emits TASK_STATE_INPUT_REQUIRED
  const deployStream = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/macbook-stable/ops", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        op: "ops.deploy",
        releaseTag: "v0.2.0",
        sha256Sums: "deadbeef  animus-v0.2.0.tar.gz",
        releaseSignature: "sig-v0.2.0",
        signedRelease: true,
        rollbackTarget: "v0.1.1",
      }),
    }),
    env,
  );
  assert.equal(deployStream.status, 200);
  await readAllSseEvents(deployStream);
  assert.ok(receivedOpsRequest);
  const opsData = (
    (receivedOpsRequest!.params.message as { parts: Array<{ data?: Record<string, unknown> }> })
      .parts[0]!.data!
  );
  assert.equal(opsData.targetChannel, "stable");
  assert.equal(opsData.channel, "stable");
  assert.equal(opsData.sha256Sums, "deadbeef  animus-v0.2.0.tar.gz");
  assert.equal(opsData.releaseSignature, "sig-v0.2.0");
  assert.equal(opsData.signedRelease, true);
  assert.equal(opsData.rollbackTarget, "v0.1.1");

  // Human approves Guarded challenge
  const decideRes = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/macbook-stable/approvals/appr-99/decide", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ decision: "approve" }),
    }),
    env,
  );
  assert.equal(decideRes.status, 200);
  const decided = (await decideRes.json()) as {
    ok: boolean;
    attestation: Parameters<HubSigner["verifyApprovalAttestation"]>[0];
  };
  assert.equal(decided.ok, true);
  assert.equal(decided.attestation.payload.diffSha256, "abc123def456");
  assert.equal(decided.attestation.payload.nonce, "unique-nonce-99");
  assert.equal(await hubVerifier.verifyApprovalAttestation(decided.attestation), true);

  await waitForCondition(() => receivedApprovalResume !== null);
  assert.equal(receivedApprovalResume!.method, A2A_METHODS.SEND_STREAMING_MESSAGE);
  const resumeData = (
    (receivedApprovalResume!.params.message as { parts: Array<{ data?: Record<string, unknown> }> })
      .parts[0]!.data!
  );
  assert.equal(resumeData.diffSha256, "abc123def456");
  assert.equal(resumeData.nonce, "unique-nonce-99");

  // Double-approving same approvalId MUST fail with 409 Conflict
  const doubleDecide = await worker.fetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/macbook-stable/approvals/appr-99/decide", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ decision: "approve" }),
    }),
    env,
  );
  assert.equal(doubleDecide.status, 409);

  // Epoch Fencing: connecting a fresh daemon socket evicts the old one with 4001 and keeps harness online
  const connRes2 = await worker.fetch(
    new Request("https://app.animus.wiki/relay/v1/connect", {
      method: "GET",
      headers: {
        upgrade: "websocket",
        "x-animus-harness-id": "macbook-stable",
        "x-animus-channel": "stable",
      },
    }),
    env,
  );
  const ws2 = (connRes2 as unknown as { webSocket: typeof firstWs }).webSocket;
  await waitForCondition(() => ws2.received.length >= 1);
  const chall2 = JSON.parse(ws2.received[0]!) as Extract<RelayEnvelope, { type: "auth.challenge" }>;
  const ts2 = Date.now();
  ws2.send(
    JSON.stringify({
      v: 1,
      type: "auth.verify",
      harnessId: "macbook-stable",
      channel: "stable",
      keyId: stableDaemon.keyId,
      ts: ts2,
      sig: await stableDaemon.signRelayAuth(chall2.hubOrigin, chall2.nonce, ts2),
      agentCard: await stableDaemon.signAgentCard(buildSampleDaemonCard("macbook-stable", "stable")),
    } satisfies RelayEnvelope),
  );
  await waitForCondition(() => firstWs.closeCode === 4001);
  assert.equal(firstWs.closeReason, "superseded_by_new_connection");

  // Harness remains online at epoch 2
  const listRes = await worker.fetch(new Request("https://app.animus.wiki/api/v1/harnesses"), env);
  const listJson = (await listRes.json()) as { harnesses: Array<{ harnessId: string; status: string; activeEpoch: number }> };
  const stableRec = listJson.harnesses.find((h) => h.harnessId === "macbook-stable");
  assert.equal(stableRec?.status, "online");
  assert.equal(stableRec?.activeEpoch, 2);

  // SubscribeToTask on a terminal (COMPLETED) task MUST return UnsupportedOperationError (-32004 / HTTP 400)
  const termSub = await worker.fetch(
    new Request("https://app.animus.wiki/a2a/macbook-stable/tasks/task-appr-1:subscribe", {
      method: "GET",
      headers: { [A2A_HEADER_VERSION]: "1.0" },
    }),
    env,
  );
  assert.equal(termSub.status, 400);
  const termErr = (await termSub.json()) as { error: { details: Array<{ reason: string }> } };
  assert.equal(termErr.error.details[0]?.reason, "UNSUPPORTED_OPERATION");

  // CardUpdate pushes health metrics (Context Meter + Revert Rate) to RegistryDO
  const updatedCard = await stableDaemon.signAgentCard(
    buildSampleDaemonCard("macbook-stable", "stable"),
  );
  ws2.send(
    JSON.stringify({
      v: 1,
      type: "card.update",
      agentCard: updatedCard,
      health: {
        acpPoolReady: true,
        activeTasks: 1,
        revertRate: 0.02,
        daemonVersion: "0.2.0",
        contextUtilization: 0.42,
        cacheHitRatio: 0.91,
      },
    } satisfies RelayEnvelope),
  );
  await new Promise((r) => setTimeout(r, 40));
  const listRes2 = await worker.fetch(new Request("https://app.animus.wiki/api/v1/harnesses"), env);
  const listJson2 = (await listRes2.json()) as {
    harnesses: Array<{ harnessId: string; health?: { revertRate?: number; daemonVersion?: string } }>;
  };
  const updatedRec = listJson2.harnesses.find((h) => h.harnessId === "macbook-stable");
  assert.equal(updatedRec?.health?.daemonVersion, "0.2.0");
  assert.equal(updatedRec?.health?.revertRate, 0.02);
});
