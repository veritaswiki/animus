/**
 * Outbound daemon Ed25519 challenge-response authentication, RFC 7515 AgentCard JWS verification,
 * Epoch Fencing (`4001`), and `card.update` presence synchronization for `HarnessSessionDO`.
 */

import type { AgentCard, HarnessHealth, RelayEnvelope } from "../../../../../../web/app/src/shared/a2a.ts";
import { normalizeMeshAgents, type MeshAgentDescriptor } from "../../../../../../web/app/src/shared/mesh.ts";
import { normalizeNoemaHostSnapshot, type NoemaHostSnapshot } from "../../../../../../web/app/src/shared/noema.ts";
import { computeEntityTag, getRegistry } from "../../lib/http.ts";
import {
  base64UrlDecode,
  buildRelayAuthTranscript,
  resolveHubSigner,
  utf8ToBytes,
  verifyAgentCardJws,
  verifyEd25519,
} from "../../security/crypto.ts";
import { logSecure } from "../../security/logger.ts";
import type {
  Env,
  HarnessPendingWsAttachment,
  HarnessRecord,
  HarnessWsAttachment,
  SessionWsAttachment,
} from "../../types.ts";
import { serializeSmallAttachment } from "../../ws-compat.ts";
import type { SessionStore } from "./store.ts";

const AUTH_TS_SKEW_MS = 60_000;
const HEARTBEAT_INTERVAL_MS = 25_000;

export interface HandshakeDeps {
  ctx: DurableObjectState;
  env: Env;
  store: SessionStore;
  getAttachment: (ws: WebSocket) => SessionWsAttachment | null;
  broadcastToConsoles: (event: Record<string, unknown>) => void;
  scheduleGc: (now: number) => Promise<void>;
}

function extractReportedAgents(
  harnessId: string,
  msg: Record<string, unknown>,
  fallbackVersion?: string,
): MeshAgentDescriptor[] | undefined {
  const rawTop = msg.agents;
  if (Array.isArray(rawTop)) {
    return normalizeMeshAgents(harnessId, rawTop, fallbackVersion);
  }
  const healthObj =
    msg.health && typeof msg.health === "object" && !Array.isArray(msg.health)
      ? (msg.health as Record<string, unknown>)
      : null;
  if (healthObj && Array.isArray(healthObj.agents)) {
    return normalizeMeshAgents(harnessId, healthObj.agents, fallbackVersion);
  }
  return undefined;
}

function extractReportedNoema(
  harnessId: string,
  msg: Record<string, unknown>,
  fallbackVersion?: string,
): NoemaHostSnapshot | null | undefined {
  if (msg.noema !== undefined) {
    return normalizeNoemaHostSnapshot(harnessId, msg.noema, fallbackVersion);
  }
  if (msg.noemaTopology !== undefined) {
    return normalizeNoemaHostSnapshot(harnessId, msg.noemaTopology, fallbackVersion);
  }
  return undefined;
}

export async function handleHarnessAuthVerify(
  ws: WebSocket,
  pending: HarnessPendingWsAttachment,
  msg: Record<string, unknown>,
  deps: HandshakeDeps,
): Promise<void> {
  if (msg.v !== 1 || msg.type !== "auth.verify") {
    ws.close(4401, "expected_auth_verify");
    return;
  }

  const harnessId = typeof msg.harnessId === "string" ? msg.harnessId : "";
  const channel = msg.channel === "dev" || msg.channel === "stable" ? msg.channel : null;
  const keyId = typeof msg.keyId === "string" ? msg.keyId : "";
  const ts = typeof msg.ts === "number" ? msg.ts : 0;
  const sig = typeof msg.sig === "string" ? msg.sig : "";
  const agentCard = msg.agentCard as AgentCard | undefined;

  if (
    !harnessId ||
    harnessId !== pending.harnessId ||
    !channel ||
    channel !== pending.channel ||
    !keyId ||
    !sig ||
    !agentCard
  ) {
    ws.close(4401, "invalid_auth_verify_fields");
    return;
  }

  const now = Date.now();
  if (Math.abs(now - ts) > AUTH_TS_SKEW_MS) {
    ws.close(4401, "timestamp_skew_exceeded");
    return;
  }

  const regRes = await getRegistry(deps.env).fetch(
    `https://registry.internal/internal/harnesses/${encodeURIComponent(harnessId)}`,
  );
  if (!regRes.ok) {
    ws.close(4403, "harness_not_enrolled");
    return;
  }
  const { harness } = (await regRes.json()) as { harness: HarnessRecord };
  if (harness.revokedAt !== null) {
    ws.close(4403, "harness_revoked");
    return;
  }
  if (harness.channel !== channel) {
    ws.close(4403, "channel_mismatch");
    return;
  }
  if (harness.keyId !== keyId) {
    ws.close(4403, "key_id_mismatch");
    return;
  }

  let pubKeyRaw: Uint8Array;
  let sigBytes: Uint8Array;
  try {
    pubKeyRaw = base64UrlDecode(harness.ed25519PubkeyB64);
    sigBytes = base64UrlDecode(sig);
  } catch {
    ws.close(4401, "malformed_key_or_sig");
    return;
  }

  const transcript = utf8ToBytes(
    buildRelayAuthTranscript(pending.hubOrigin, harnessId, channel, pending.nonce, ts),
  );
  if (!(await verifyEd25519(pubKeyRaw, sigBytes, transcript))) {
    ws.close(4401, "invalid_ed25519_signature");
    return;
  }

  const cardCheck = await verifyAgentCardJws(agentCard, pubKeyRaw, keyId);
  if (!cardCheck.ok) {
    ws.close(4401, "invalid_agent_card_jws");
    return;
  }

  const prevEpoch = Number(deps.store.getMeta("active_epoch") ?? "0");
  const nextEpoch = prevEpoch + 1;

  // Persist new active_epoch & promote socket BEFORE evicting older sockets
  const liveAttachment: HarnessWsAttachment = {
    role: "harness",
    harnessId,
    channel,
    epoch: nextEpoch,
    keyId,
    connectedAt: now,
  };
  serializeSmallAttachment(ws, liveAttachment);

  deps.store.setMeta("active_epoch", String(nextEpoch));
  deps.store.setMeta("harness_id", harnessId);
  deps.store.setMeta("channel", channel);
  deps.store.setMeta("ed25519_pubkey_b64", harness.ed25519PubkeyB64);
  deps.store.setMeta("key_id", keyId);

  for (const existingWs of deps.ctx.getWebSockets("role:harness")) {
    if (existingWs === ws) continue;
    const att = deps.getAttachment(existingWs);
    if (att && att.role === "harness") {
      try {
        existingWs.close(4001, "superseded_by_new_connection");
      } catch {
        // Ignore
      }
    }
  }

  const cardJson = JSON.stringify(agentCard);
  const cardEtag = await computeEntityTag(cardJson);
  const health =
    msg.health && typeof msg.health === "object" && !Array.isArray(msg.health)
      ? (msg.health as HarnessHealth)
      : undefined;
  const reportedAgents = extractReportedAgents(
    harnessId,
    msg,
    health?.daemonVersion ?? agentCard.version,
  );
  if (reportedAgents !== undefined) {
    deps.store.setMeta("discovered_agents", JSON.stringify(reportedAgents));
  }
  const reportedNoema = extractReportedNoema(
    harnessId,
    msg,
    health?.daemonVersion ?? agentCard.version,
  );
  if (reportedNoema) {
    deps.store.setMeta("noema_topology", JSON.stringify(reportedNoema));
  }
  await getRegistry(deps.env).fetch(
    `https://registry.internal/internal/harnesses/${encodeURIComponent(harnessId)}/presence`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        status: "online",
        epoch: nextEpoch,
        agentCardJson: cardJson,
        cardEtag,
        ...(health ? { health } : {}),
        ...(reportedAgents !== undefined ? { agents: reportedAgents } : {}),
        ...(reportedNoema ? { noema: reportedNoema } : {}),
      }),
    },
  );

  const hubSigner = await resolveHubSigner(deps.env);
  const hubInfo = hubSigner?.getPublicKeyInfo();

  const okFrame: RelayEnvelope = {
    v: 1,
    type: "auth.ok",
    epoch: nextEpoch,
    hubKeyId: hubInfo?.hubKeyId ?? "unconfigured",
    hubPubKeyB64: hubInfo?.hubPubKeyB64 ?? "",
    serverTime: now,
    heartbeatMs: HEARTBEAT_INTERVAL_MS,
  };
  ws.send(JSON.stringify(okFrame));
  await deps.scheduleGc(now);

  deps.broadcastToConsoles({
    type: "harness.online",
    harnessId,
    channel,
    epoch: nextEpoch,
    agentCard,
    ...(reportedAgents !== undefined ? { agents: reportedAgents } : {}),
  });
}

export async function handleHarnessCardUpdate(
  meta: HarnessWsAttachment,
  msg: Record<string, unknown>,
  deps: Pick<HandshakeDeps, "env" | "store" | "broadcastToConsoles">,
): Promise<void> {
  const agentCard = msg.agentCard as AgentCard | undefined;
  const health = msg.health as HarnessHealth | undefined;
  if (!agentCard) return;

  const pubB64 = deps.store.getMeta("ed25519_pubkey_b64");
  if (!pubB64) return;

  const check = await verifyAgentCardJws(agentCard, base64UrlDecode(pubB64), meta.keyId);
  if (!check.ok) {
    logSecure("warn", "harness_session.invalid_card_update_jws", {
      harnessId: meta.harnessId,
    });
    return;
  }

  const cardJson = JSON.stringify(agentCard);
  const cardEtag = await computeEntityTag(cardJson);
  const reportedAgents = extractReportedAgents(
    meta.harnessId,
    msg,
    health?.daemonVersion ?? agentCard.version,
  );
  if (reportedAgents !== undefined) {
    deps.store.setMeta("discovered_agents", JSON.stringify(reportedAgents));
  }
  const reportedNoema = extractReportedNoema(
    meta.harnessId,
    msg,
    health?.daemonVersion ?? agentCard.version,
  );
  if (reportedNoema) {
    deps.store.setMeta("noema_topology", JSON.stringify(reportedNoema));
  }
  await getRegistry(deps.env).fetch(
    `https://registry.internal/internal/harnesses/${encodeURIComponent(meta.harnessId)}/presence`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        status: "online",
        epoch: meta.epoch,
        agentCardJson: cardJson,
        cardEtag,
        health,
        ...(reportedAgents !== undefined ? { agents: reportedAgents } : {}),
        ...(reportedNoema ? { noema: reportedNoema } : {}),
      }),
    },
  );
  deps.broadcastToConsoles({
    type: "card.update",
    harnessId: meta.harnessId,
    agentCard,
    health: health ?? null,
    ...(reportedAgents !== undefined ? { agents: reportedAgents } : {}),
    ...(reportedNoema ? { noema: reportedNoema } : {}),
  });
}

/**
 * Handles lightweight heartbeat presence/agent updates (`presence.update` / `agents.update`)
 * from an already Ed25519-authenticated, epoch-fenced daemon socket.
 */
export async function handleHarnessPresenceUpdate(
  meta: HarnessWsAttachment,
  msg: Record<string, unknown>,
  deps: Pick<HandshakeDeps, "env" | "store" | "broadcastToConsoles">,
): Promise<void> {
  const health =
    msg.health && typeof msg.health === "object" && !Array.isArray(msg.health)
      ? (msg.health as HarnessHealth)
      : undefined;
  const status = msg.status === "draining" ? "draining" : "online";
  const reportedAgents = extractReportedAgents(meta.harnessId, msg, health?.daemonVersion);
  if (reportedAgents !== undefined) {
    deps.store.setMeta("discovered_agents", JSON.stringify(reportedAgents));
  }
  const reportedNoema = extractReportedNoema(meta.harnessId, msg, health?.daemonVersion);
  if (reportedNoema) {
    deps.store.setMeta("noema_topology", JSON.stringify(reportedNoema));
  }
  await getRegistry(deps.env).fetch(
    `https://registry.internal/internal/harnesses/${encodeURIComponent(meta.harnessId)}/presence`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        status,
        epoch: meta.epoch,
        ...(health ? { health } : {}),
        ...(reportedAgents !== undefined ? { agents: reportedAgents } : {}),
        ...(reportedNoema ? { noema: reportedNoema } : {}),
      }),
    },
  );
  deps.broadcastToConsoles({
    type: "presence.update",
    harnessId: meta.harnessId,
    epoch: meta.epoch,
    status,
    health: health ?? null,
    ...(reportedAgents !== undefined ? { agents: reportedAgents } : {}),
    ...(reportedNoema ? { noema: reportedNoema } : {}),
  });
}

/**
 * Handles dedicated `noema.update` topology sync frames from an authenticated daemon socket.
 */
export async function handleHarnessNoemaUpdate(
  meta: HarnessWsAttachment,
  msg: Record<string, unknown>,
  deps: Pick<HandshakeDeps, "env" | "store" | "broadcastToConsoles">,
): Promise<void> {
  const reportedNoema =
    extractReportedNoema(meta.harnessId, msg) ??
    normalizeNoemaHostSnapshot(meta.harnessId, msg.topology);
  if (!reportedNoema) return;

  deps.store.setMeta("noema_topology", JSON.stringify(reportedNoema));
  await getRegistry(deps.env).fetch(
    `https://registry.internal/internal/harnesses/${encodeURIComponent(meta.harnessId)}/noema`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ epoch: meta.epoch, noema: reportedNoema }),
    },
  );
  deps.broadcastToConsoles({
    type: "noema.topology",
    harnessId: meta.harnessId,
    epoch: meta.epoch,
    noema: reportedNoema,
  });
}
