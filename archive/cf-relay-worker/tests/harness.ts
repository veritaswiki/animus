/**
 * Offline SQLite + WebSocket Hibernation Durable Objects test harness for Node 22.
 * Uses real `node:sqlite` (`DatabaseSync`) and real WebCrypto (`Ed25519` / `RS256` / `ES256`).
 */

import { DatabaseSync } from "node:sqlite";
import {
  A2A_WIRE_VERSION,
  ANIMUS_VERSION,
  EXTENSIONS,
  type AgentCard,
  type Channel,
  type RelayEnvelope,
} from "../../../web/app/src/shared/a2a.ts";
import { HarnessSessionDO } from "../src/worker/do/harness-session-do.ts";
import { RegistryDO } from "../src/worker/do/registry-do.ts";
import {
  base64Encode,
  base64UrlEncode,
  buildEnrollPopTranscript,
  buildRelayAuthTranscript,
  canonicalizeJson,
  sha256Base64Url,
  toArrayBuffer,
  utf8ToBytes,
} from "../src/worker/security/crypto.ts";
import type { Env } from "../src/worker/types.ts";

class MockWebSocketRequestResponsePair {
  readonly request: string;
  readonly response: string;
  constructor(request: string, response: string) {
    this.request = request;
    this.response = response;
  }
}

export class MockWebSocket {
  peer: MockWebSocket | null = null;
  readyState = 1; // OPEN
  closeCode: number | null = null;
  closeReason: string | null = null;
  attachment: unknown = null;
  received: string[] = [];
  private listeners = new Map<string, Array<(ev: unknown) => void>>();
  onServerMessage?: (ws: MockWebSocket, data: string) => void | Promise<void>;
  onServerClose?: (ws: MockWebSocket) => void | Promise<void>;
  autoResponsePair: MockWebSocketRequestResponsePair | null = null;

  accept(): void {
    // No-op in mock
  }

  serializeAttachment(value: unknown): void {
    this.attachment = structuredClone(value);
  }

  deserializeAttachment(): unknown {
    return this.attachment;
  }

  addEventListener(type: string, fn: (ev: unknown) => void): void {
    const arr = this.listeners.get(type) ?? [];
    arr.push(fn);
    this.listeners.set(type, arr);
  }

  private emit(type: string, ev: unknown): void {
    for (const fn of this.listeners.get(type) ?? []) {
      fn(ev);
    }
  }

  private serverDeliveryChain: Promise<void> = Promise.resolve();

  send(data: string | ArrayBuffer): void {
    if (this.readyState !== 1) return;
    const str = typeof data === "string" ? data : new TextDecoder().decode(data);
    const target = this.peer;
    if (!target || target.readyState !== 1) return;

    // Emulate Cloudflare WebSocket Hibernation edge auto-response without waking DO!
    if (target.autoResponsePair && str === target.autoResponsePair.request) {
      this.received.push(target.autoResponsePair.response);
      this.emit("message", { data: target.autoResponsePair.response });
      return;
    }

    target.received.push(str);
    queueMicrotask(() => {
      if (target.readyState !== 1) return;
      target.emit("message", { data: str });
      if (target.onServerMessage) {
        target.serverDeliveryChain = target.serverDeliveryChain.then(async () => {
          if (target.readyState === 1 && target.onServerMessage) {
            await target.onServerMessage(target, str);
          }
        });
      }
    });
  }

  close(code = 1000, reason = ""): void {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.closeCode = code;
    this.closeReason = reason;
    this.emit("close", { code, reason });
    if (this.onServerClose) {
      void this.onServerClose(this);
    }
    if (this.peer && this.peer.readyState !== 3) {
      const p = this.peer;
      p.readyState = 3;
      p.closeCode = code;
      p.closeReason = reason;
      p.emit("close", { code, reason });
      if (p.onServerClose) {
        void p.onServerClose(p);
      }
    }
  }
}

class MockWebSocketPair {
  0: MockWebSocket;
  1: MockWebSocket;
  constructor() {
    const a = new MockWebSocket();
    const b = new MockWebSocket();
    a.peer = b;
    b.peer = a;
    this[0] = a;
    this[1] = b;
  }
}

// Install global WebSocketPair & WebSocketRequestResponsePair for Node test runtime
(globalThis as unknown as Record<string, unknown>).WebSocketPair = MockWebSocketPair;
(globalThis as unknown as Record<string, unknown>).WebSocketRequestResponsePair =
  MockWebSocketRequestResponsePair;

class MockSqlStorage {
  private readonly db = new DatabaseSync(":memory:");

  exec(query: string, ...bindings: unknown[]) {
    const trimmed = query.trim();
    const isSelect = /^(SELECT|PRAGMA|WITH)\b/i.test(trimmed);
    const stmt = this.db.prepare(query);
    if (isSelect) {
      const rows = stmt.all(...(bindings as Array<string | number | null | Uint8Array>));
      return {
        toArray: () => rows,
        one: () => rows[0],
      };
    }
    stmt.run(...(bindings as Array<string | number | null | Uint8Array>));
    return {
      toArray: () => [],
      one: () => undefined,
    };
  }
}

export class MockDurableObjectState {
  readonly storage: {
    sql: MockSqlStorage;
    alarmAt: number | null;
    getAlarm: () => Promise<number | null>;
    setAlarm: (ts: number) => Promise<void>;
  };
  private readonly sockets = new Map<MockWebSocket, string[]>();
  autoResponse: MockWebSocketRequestResponsePair | null = null;
  instance: {
    webSocketMessage?: (ws: WebSocket, msg: string | ArrayBuffer) => void | Promise<void>;
    webSocketClose?: (ws: WebSocket) => void | Promise<void>;
    alarm?: () => Promise<void>;
  } | null = null;

  constructor() {
    const sql = new MockSqlStorage();
    this.storage = {
      sql,
      alarmAt: null,
      getAlarm: async () => this.storage.alarmAt,
      setAlarm: async (ts: number) => {
        this.storage.alarmAt = ts;
      },
    };
  }

  setWebSocketAutoResponse(pair: MockWebSocketRequestResponsePair): void {
    this.autoResponse = pair;
  }

  acceptWebSocket(ws: MockWebSocket, tags: string[] = []): void {
    this.sockets.set(ws, tags);
    ws.autoResponsePair = this.autoResponse;
    ws.onServerMessage = async (sock, data) => {
      if (this.instance?.webSocketMessage) {
        await this.instance.webSocketMessage(sock as unknown as WebSocket, data);
      }
    };
    ws.onServerClose = async (sock) => {
      this.sockets.delete(sock);
      if (this.instance?.webSocketClose) {
        await this.instance.webSocketClose(sock as unknown as WebSocket);
      }
    };
  }

  getWebSockets(tag?: string): WebSocket[] {
    const out: WebSocket[] = [];
    for (const [ws, tags] of this.sockets.entries()) {
      if (ws.readyState === 3) continue;
      if (!tag || tags.includes(tag)) {
        out.push(ws as unknown as WebSocket);
      }
    }
    return out;
  }
}

export function createTestEnv(overrides: Partial<Env> = {}): {
  env: Env;
  registryState: MockDurableObjectState;
  sessionStates: Map<string, { state: MockDurableObjectState; instance: HarnessSessionDO }>;
} {
  const registryState = new MockDurableObjectState();
  const sessionStates = new Map<string, { state: MockDurableObjectState; instance: HarnessSessionDO }>();

  let registryInstance: RegistryDO | null = null;

  const env: Env = {
    ENVIRONMENT: "development",
    A2A_PROTOCOL_VERSION: A2A_WIRE_VERSION,
    AUTH_MODE: "cloudflare_access",
    ANIMUS_DEV_UNSAFE_NO_AUTH: "true",
    ANIMUS_SYNC_TIMEOUT_MS: "3000",
    ASSETS: {
      async fetch(req: Request | string) {
        const u = new URL(typeof req === "string" ? req : req.url);
        if (u.pathname === "/" || u.pathname === "/index.html") {
          return new Response("<!doctype html><html><body>Animus SPA</body></html>", {
            status: 200,
            headers: { "content-type": "text/html; charset=utf-8" },
          });
        }
        return new Response("Not found", { status: 404 });
      },
    },
    REGISTRY: {
      idFromName: (name: string) => ({ toString: () => name } as unknown as DurableObjectId),
      get: () =>
        ({
          fetch: async (input: RequestInfo, init?: RequestInit) => {
            if (!registryInstance) {
              registryInstance = new RegistryDO(
                registryState as unknown as DurableObjectState,
                env,
              );
              registryState.instance = registryInstance;
            }
            const req = input instanceof Request ? input : new Request(String(input), init);
            return registryInstance.fetch(req);
          },
        }) as unknown as DurableObjectStub,
    } as unknown as DurableObjectNamespace,
    HARNESS_SESSION: {
      idFromName: (name: string) => ({ toString: () => name } as unknown as DurableObjectId),
      get: (id: DurableObjectId) => {
        const key = id.toString();
        return {
          fetch: async (input: RequestInfo, init?: RequestInit) => {
            let entry = sessionStates.get(key);
            if (!entry) {
              const st = new MockDurableObjectState();
              const inst = new HarnessSessionDO(st as unknown as DurableObjectState, env);
              st.instance = inst;
              entry = { state: st, instance: inst };
              sessionStates.set(key, entry);
            }
            const req = input instanceof Request ? input : new Request(String(input), init);
            return entry.instance.fetch(req);
          },
        } as unknown as DurableObjectStub;
      },
    } as unknown as DurableObjectNamespace,
    ...overrides,
  };

  return { env, registryState, sessionStates };
}

export async function generatePkcs8Ed25519Base64(): Promise<{
  pkcs8Base64: string;
  publicKeyRaw: Uint8Array;
}> {
  const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, [
    "sign",
    "verify",
  ])) as CryptoKeyPair;
  const pkcs8 = new Uint8Array(
    (await crypto.subtle.exportKey("pkcs8", kp.privateKey)) as ArrayBuffer,
  );
  const rawPub = new Uint8Array(
    (await crypto.subtle.exportKey("raw", kp.publicKey)) as ArrayBuffer,
  );
  return { pkcs8Base64: base64Encode(pkcs8), publicKeyRaw: rawPub };
}

export interface MockDaemonIdentity {
  harnessId: string;
  channel: Channel;
  keyId: string;
  privateKey: CryptoKey;
  publicKeyRaw: Uint8Array;
  publicKeyB64: string;
  signBytes(data: Uint8Array): Promise<string>;
  signAgentCard(card: Omit<AgentCard, "signatures">): Promise<AgentCard>;
  signRelayAuth(hubOrigin: string, nonce: string, ts: number): Promise<string>;
  signEnrollPop(token: string): Promise<string>;
  createPeerJwt(audience: string, rawBody: Uint8Array, jti?: string, iatSec?: number): Promise<string>;
}

export async function createMockDaemonIdentity(
  harnessId: string,
  channel: Channel,
): Promise<MockDaemonIdentity> {
  const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, [
    "sign",
    "verify",
  ])) as CryptoKeyPair;
  const publicKeyRaw = new Uint8Array(
    (await crypto.subtle.exportKey("raw", kp.publicKey)) as ArrayBuffer,
  );
  const publicKeyB64 = base64UrlEncode(publicKeyRaw);
  const keyId = `${harnessId}-key-1`;

  async function signBytes(data: Uint8Array): Promise<string> {
    const sig = new Uint8Array(
      await crypto.subtle.sign({ name: "Ed25519" }, kp.privateKey, toArrayBuffer(data)),
    );
    return base64UrlEncode(sig);
  }

  return {
    harnessId,
    channel,
    keyId,
    privateKey: kp.privateKey,
    publicKeyRaw,
    publicKeyB64,
    signBytes,
    async signAgentCard(card) {
      const protectedHeader = base64UrlEncode(
        utf8ToBytes(JSON.stringify({ alg: "EdDSA", typ: "JOSE", kid: keyId })),
      );
      const payloadB64 = base64UrlEncode(utf8ToBytes(canonicalizeJson(card)));
      const signature = await signBytes(utf8ToBytes(`${protectedHeader}.${payloadB64}`));
      return {
        ...card,
        signatures: [{ protected: protectedHeader, signature }],
      };
    },
    async signRelayAuth(hubOrigin, nonce, ts) {
      return signBytes(
        utf8ToBytes(buildRelayAuthTranscript(hubOrigin, harnessId, channel, nonce, ts)),
      );
    },
    async signEnrollPop(token) {
      return signBytes(utf8ToBytes(buildEnrollPopTranscript(token, harnessId, channel, keyId)));
    },
    async createPeerJwt(audience, rawBody, jti = crypto.randomUUID(), iatSec = Math.floor(Date.now() / 1000)) {
      const header = base64UrlEncode(
        utf8ToBytes(JSON.stringify({ alg: "EdDSA", typ: "JWT", kid: keyId })),
      );
      const b256 = await sha256Base64Url(rawBody);
      const payload = base64UrlEncode(
        utf8ToBytes(
          JSON.stringify({
            iss: `harness:${harnessId}`,
            aud: audience,
            iat: iatSec,
            exp: iatSec + 60,
            jti,
            b256,
          }),
        ),
      );
      const sig = await signBytes(utf8ToBytes(`${header}.${payload}`));
      return `${header}.${payload}.${sig}`;
    },
  };
}

export function buildSampleDaemonCard(harnessId: string, channel: Channel): Omit<AgentCard, "signatures"> {
  return {
    name: `Animus Harness (${harnessId})`,
    description: `Test harness running on channel=${channel}`,
    supportedInterfaces: [
      {
        url: `https://app.animus.wiki/a2a/${harnessId}`,
        protocolBinding: "JSONRPC",
        protocolVersion: A2A_WIRE_VERSION,
        tenant: harnessId,
      },
      {
        url: `https://app.animus.wiki/a2a/${harnessId}`,
        protocolBinding: "HTTP+JSON",
        protocolVersion: A2A_WIRE_VERSION,
        tenant: harnessId,
      },
    ],
    provider: { organization: "Animus Open Source", url: "https://animus.wiki" },
    version: ANIMUS_VERSION,
    documentationUrl: "https://animus.wiki/docs/a2a",
    capabilities: {
      streaming: true,
      pushNotifications: false,
      extendedAgentCard: true,
      extensions: [
        { uri: EXTENSIONS.GENUI_V1, required: false },
        { uri: EXTENSIONS.GUARDED_APPROVAL_V1, required: false },
        { uri: EXTENSIONS.OPS_CONTROL_V1, required: false, params: { channel } },
      ],
    },
    defaultInputModes: ["text/plain", "application/json"],
    defaultOutputModes: ["text/plain", "application/json", EXTENSIONS.MEDIA_TYPE_CARD],
    skills: [
      {
        id: "coding-session",
        name: "ACP Coding Session",
        description: "Runs isolated ACP tasks",
        tags: ["acp", "genui"],
      },
    ],
  };
}

export async function waitForCondition(
  predicate: () => boolean,
  timeoutMs = 1500,
): Promise<void> {
  const start = Date.now();
  while (!predicate()) {
    if (Date.now() - start > timeoutMs) {
      throw new Error("Timed out waiting for condition");
    }
    await new Promise((r) => setTimeout(r, 10));
  }
}

export async function readAllSseEvents(response: Response): Promise<Array<{ event?: string; data: unknown }>> {
  const text = await response.text();
  const blocks = text.split("\n\n").filter((b) => b.trim().length > 0 && !b.trim().startsWith(":"));
  const out: Array<{ event?: string; data: unknown }> = [];
  for (const block of blocks) {
    let eventName: string | undefined;
    const dataLines: string[] = [];
    for (const line of block.split("\n")) {
      if (line.startsWith("event:")) eventName = line.slice(6).trim();
      else if (line.startsWith("data:")) dataLines.push(line.slice(5).trim());
    }
    if (dataLines.length > 0) {
      out.push({ event: eventName, data: JSON.parse(dataLines.join("\n")) });
    }
  }
  return out;
}

export async function createAccessJwtFixture(alg: "RS256" | "ES256" = "RS256") {
  const keyParams =
    alg === "RS256"
      ? {
          name: "RSASSA-PKCS1-v1_5",
          modulusLength: 2048,
          publicExponent: new Uint8Array([1, 0, 1]),
          hash: "SHA-256",
        }
      : { name: "ECDSA", namedCurve: "P-256" };
  const kp = (await crypto.subtle.generateKey(keyParams, true, ["sign", "verify"])) as CryptoKeyPair;
  const pubJwk = (await crypto.subtle.exportKey("jwk", kp.publicKey)) as JsonWebKey;
  const kid = `cf-access-${alg.toLowerCase()}-1`;
  const jwksJson = JSON.stringify({
    keys: [{ ...pubJwk, kid, alg, use: "sig" }],
  });

  async function signJwt(claims: Record<string, unknown>, customKid = kid): Promise<string> {
    const header = base64UrlEncode(
      utf8ToBytes(JSON.stringify({ alg, typ: "JWT", kid: customKid })),
    );
    const payload = base64UrlEncode(utf8ToBytes(JSON.stringify(claims)));
    const signAlgo =
      alg === "RS256"
        ? { name: "RSASSA-PKCS1-v1_5" }
        : { name: "ECDSA", hash: { name: "SHA-256" } };
    const sig = new Uint8Array(
      await crypto.subtle.sign(signAlgo, kp.privateKey, toArrayBuffer(utf8ToBytes(`${header}.${payload}`))),
    );
    return `${header}.${payload}.${base64UrlEncode(sig)}`;
  }

  return { jwksJson, kid, signJwt };
}

export async function enrollAndConnectDaemon(params: {
  workerFetch: (req: Request, env: Env) => Promise<Response>;
  env: Env;
  identity: MockDaemonIdentity;
  onA2aRequest?: (req: Extract<RelayEnvelope, { type: "a2a.request" }>, ws: MockWebSocket) => void | Promise<void>;
}): Promise<{ ws: MockWebSocket; authOk: Extract<RelayEnvelope, { type: "auth.ok" }>; card: AgentCard }> {
  const { workerFetch, env, identity, onA2aRequest } = params;

  // 1. Human creates 5-min enrollment token
  const tokRes = await workerFetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enrollments", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ channel: identity.channel, suggestedId: identity.harnessId }),
    }),
    env,
  );
  if (!tokRes.ok) throw new Error(`Enrollment token creation failed: ${tokRes.status}`);
  const { token } = (await tokRes.json()) as { token: string };

  // 2. Daemon completes Ed25519 Proof-of-Possession enrollment
  const popSignature = await identity.signEnrollPop(token);
  const enrollRes = await workerFetch(
    new Request("https://app.animus.wiki/api/v1/harnesses/enroll", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        token,
        harnessId: identity.harnessId,
        channel: identity.channel,
        keyId: identity.keyId,
        publicKeyB64: identity.publicKeyB64,
        popSignature,
      }),
    }),
    env,
  );
  if (!enrollRes.ok) {
    throw new Error(`Daemon enroll failed (${enrollRes.status}): ${await enrollRes.text()}`);
  }

  // 3. Daemon opens outbound WebSocket to `/relay/v1/connect`
  const connRes = await workerFetch(
    new Request("https://app.animus.wiki/relay/v1/connect", {
      method: "GET",
      headers: {
        upgrade: "websocket",
        "x-animus-harness-id": identity.harnessId,
        "x-animus-channel": identity.channel,
      },
    }),
    env,
  );
  const ws = (connRes as unknown as { webSocket: MockWebSocket }).webSocket;
  await waitForCondition(() => ws.received.length >= 1);
  const challenge = JSON.parse(ws.received[0]!) as Extract<RelayEnvelope, { type: "auth.challenge" }>;

  const ts = Date.now();
  const sig = await identity.signRelayAuth(challenge.hubOrigin, challenge.nonce, ts);
  const card = await identity.signAgentCard(
    buildSampleDaemonCard(identity.harnessId, identity.channel),
  );

  let authOk: Extract<RelayEnvelope, { type: "auth.ok" }> | null = null;
  ws.addEventListener("message", (ev) => {
    const raw = (ev as { data: string }).data;
    if (raw === "pong") return;
    const frame = JSON.parse(raw) as RelayEnvelope;
    if (frame.type === "auth.ok") {
      authOk = frame;
    } else if (frame.type === "a2a.request" && onA2aRequest) {
      void onA2aRequest(frame, ws);
    }
  });

  ws.send(
    JSON.stringify({
      v: 1,
      type: "auth.verify",
      harnessId: identity.harnessId,
      channel: identity.channel,
      keyId: identity.keyId,
      ts,
      sig,
      agentCard: card,
    } satisfies RelayEnvelope),
  );

  await waitForCondition(() => authOk !== null);
  return { ws, authOk: authOk!, card };
}
