/**
 * Project NOEMA Relay-Blind E2EE Envelope Router & Polycentric Field Control Dispatcher
 * for `HarnessSessionDO`.
 *
 * SECURITY INVARIANT (Relay-Blind E2EE):
 * - Cloudflare Workers / Durable Objects NEVER possess X25519 or ChaCha20-Poly1305 decryption keys.
 * - `ciphertextB64` and `nonceB64` are treated as completely opaque bytes and NEVER logged or decrypted.
 * - Every acknowledged envelope unconditionally reports `relayBlind: true`.
 */

import {
  A2A_METHODS,
  EXTENSIONS,
  type A2aStructuredError,
  type RelayCaller,
} from "../../../../../../web/app/src/shared/a2a.ts";
import {
  NOEMA_CIPHER_PROTOCOL,
  NOEMA_ENTITY_SPECIES,
  NOEMA_EXTENSIONS,
  normalizeNoemaHostSnapshot,
  validateNoemaEnvelopeHeader,
  type LocusPromoteRequest,
  type LocusPromoteResponse,
  type LocusRetireRequest,
  type LocusRetireResponse,
  type LocusSpawnRequest,
  type LocusSpawnResponse,
  type MitosisUpgradeRequest,
  type MitosisUpgradeRun,
  type NoemaEnvelopeAck,
  type NoemaHostSnapshot,
  type NoemaLocusDescriptor,
  type NoemaSealedEnvelope,
} from "../../../../../../web/app/src/shared/noema.ts";
import { jsonResponse, problemJsonResponse, safeJsonParse } from "../../lib/http.ts";
import type { HarnessWsAttachment } from "../../types.ts";
import type { RelayBridge } from "./relay-bridge.ts";
import type { SessionStore } from "./store.ts";

export interface InternalNoemaEnvelopeInput {
  hostId: string;
  envelope: NoemaSealedEnvelope;
  caller: RelayCaller;
  traceparent?: string;
}

export type NoemaControlOp = "spawn" | "promote" | "retire" | "mitosis";

export interface InternalNoemaControlInput {
  hostId: string;
  op: NoemaControlOp;
  locusId?: string;
  payload:
    | LocusSpawnRequest
    | LocusPromoteRequest
    | LocusRetireRequest
    | MitosisUpgradeRequest;
  caller: RelayCaller;
  traceparent?: string;
}

export interface NoemaRelayDeps {
  store: SessionStore;
  bridge: RelayBridge;
  registryStub: DurableObjectStub;
  activeHarness: { ws: WebSocket; meta: HarnessWsAttachment } | null;
  broadcastToConsoles: (event: Record<string, unknown>) => void;
}

function mapStructuredErrorToProblem(err: A2aStructuredError, traceparent?: string): Response {
  const status = err.httpStatus >= 400 && err.httpStatus <= 599 ? err.httpStatus : 502;
  const code = err.details?.[0]?.reason || err.status || "NOEMA_RELAY_ERROR";
  return problemJsonResponse({
    status,
    code,
    detail: err.message,
    traceparent,
  });
}

function extractResultObject(raw: unknown): Record<string, unknown> | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const obj = raw as Record<string, unknown>;
  // Unwrap standard A2A `{ message: { parts: [{ data }] } }` if daemon wrapped response in A2A Message
  if (obj.message && typeof obj.message === "object" && !Array.isArray(obj.message)) {
    const parts = (obj.message as Record<string, unknown>).parts;
    if (Array.isArray(parts)) {
      for (const p of parts) {
        if (p && typeof p === "object" && !Array.isArray(p)) {
          const data = (p as Record<string, unknown>).data;
          if (data && typeof data === "object" && !Array.isArray(data)) {
            return data as Record<string, unknown>;
          }
        }
      }
    }
  }
  return obj;
}

/**
 * Forwards an opaque `NoemaSealedEnvelope` to the target connected harness without decryption.
 */
export async function executeNoemaEnvelopeRelay(
  input: InternalNoemaEnvelopeInput,
  deps: NoemaRelayDeps,
): Promise<Response> {
  const headerCheck = validateNoemaEnvelopeHeader(input.envelope);
  if (!headerCheck.ok) {
    return problemJsonResponse({
      status: 400,
      code: "INVALID_NOEMA_ENVELOPE",
      detail: headerCheck.reason,
      traceparent: input.traceparent,
    });
  }
  const envelope = headerCheck.value;

  const active = deps.activeHarness;
  const activeEpoch = Number(deps.store.getMeta("active_epoch") ?? "0");
  if (!active || active.meta.epoch < activeEpoch) {
    return problemJsonResponse({
      status: 503,
      code: "HARNESS_OFFLINE",
      detail: `Target NOEMA host '${input.hostId}' is currently offline.`,
      traceparent: input.traceparent,
    });
  }

  const outcome = await deps.bridge.invokeHarnessSync({
    active,
    caller: input.caller,
    method: A2A_METHODS.SEND_MESSAGE,
    a2aExtensions: [NOEMA_EXTENSIONS.NOEMA_CIPHER_V1, NOEMA_EXTENSIONS.NOEMA_FIELD_V1],
    traceparent: input.traceparent,
    requestParams: {
      tenant: input.hostId,
      metadata: {
        op: "noema.envelope",
        relayBlind: true,
        envelopeId: envelope.envelopeId,
        fieldRootId: envelope.fieldRootId,
        sessionId: envelope.sessionId,
        senderLocusId: envelope.senderLocusId,
        receiverLocusId: envelope.receiverLocusId,
        fencingEpoch: envelope.fencingEpoch,
        ratchetStep: envelope.ratchetStep,
      },
      message: {
        messageId: crypto.randomUUID(),
        contextId: envelope.sessionId,
        role: "ROLE_USER",
        extensions: [NOEMA_EXTENSIONS.NOEMA_CIPHER_V1],
        parts: [
          {
            data: envelope,
            mediaType: NOEMA_EXTENSIONS.MEDIA_TYPE_NOEMA_ENVELOPE,
          },
        ],
      },
    },
  });

  if (outcome.error) {
    return mapStructuredErrorToProblem(outcome.error, input.traceparent);
  }

  const raw = extractResultObject(outcome.result);
  const ack: NoemaEnvelopeAck = {
    envelopeId:
      raw && typeof raw.envelopeId === "string" ? raw.envelopeId : envelope.envelopeId,
    accepted: raw && typeof raw.accepted === "boolean" ? raw.accepted : true,
    receiverLocusId:
      raw && typeof raw.receiverLocusId === "string"
        ? raw.receiverLocusId
        : envelope.receiverLocusId,
    fencingEpoch:
      raw && typeof raw.fencingEpoch === "number" ? raw.fencingEpoch : envelope.fencingEpoch,
    ratchetStep:
      raw && typeof raw.ratchetStep === "number" ? raw.ratchetStep : envelope.ratchetStep,
    // Relay-Blind E2EE invariant: Cloudflare Relay NEVER decrypts ciphertextB64.
    relayBlind: true,
    ...(raw && typeof raw.decryptedSummary === "string"
      ? { decryptedSummary: raw.decryptedSummary }
      : {}),
  };

  // Broadcast strictly metadata-only notification (zero ciphertext/nonce)
  deps.broadcastToConsoles({
    type: "noema.envelope_relayed",
    hostId: input.hostId,
    envelopeId: ack.envelopeId,
    senderLocusId: envelope.senderLocusId,
    receiverLocusId: ack.receiverLocusId,
    fencingEpoch: ack.fencingEpoch,
    ratchetStep: ack.ratchetStep,
    relayBlind: true,
  });

  await deps.registryStub.fetch("https://registry.internal/internal/audit", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      actorType: input.caller.kind,
      actorId: input.caller.id,
      action: "noema.envelope_relay",
      targetHarnessId: input.hostId,
      channel: active.meta.channel,
      outcome: ack.accepted ? "allow" : "deny",
      detail: {
        envelopeId: ack.envelopeId,
        senderLocusId: envelope.senderLocusId,
        receiverLocusId: ack.receiverLocusId,
        fencingEpoch: ack.fencingEpoch,
        ratchetStep: ack.ratchetStep,
        relayBlind: true,
      },
    }),
  });

  return jsonResponse(ack, 200);
}

function mergeControlResultIntoSnapshot(
  hostId: string,
  op: NoemaControlOp,
  existing: NoemaHostSnapshot | null,
  result: Record<string, unknown>,
  now: number,
): NoemaHostSnapshot | null {
  if (result.topology && typeof result.topology === "object") {
    return normalizeNoemaHostSnapshot(hostId, result.topology, "0.4.1", now);
  }
  const base: NoemaHostSnapshot = existing ?? {
    entityName: NOEMA_ENTITY_SPECIES,
    fieldRootId:
      typeof result.fieldRootId === "string" && result.fieldRootId.trim()
        ? result.fieldRootId
        : `field-${hostId}`,
    protocol: NOEMA_CIPHER_PROTOCOL,
    currentFencingEpoch:
      typeof result.fencingEpoch === "number"
        ? result.fencingEpoch
        : typeof result.currentEpoch === "number"
          ? result.currentEpoch
          : 1,
    primeLocusId: "",
    loci: [],
    mitosisRuns: [],
    updatedAt: now,
  };

  const lociMap = new Map<string, NoemaLocusDescriptor>();
  for (const l of base.loci) lociMap.set(l.locusId, { ...l });
  const runsMap = new Map<string, MitosisUpgradeRun>();
  for (const r of base.mitosisRuns) runsMap.set(r.runId, r);

  let currentEpoch = base.currentFencingEpoch;
  let primeLocusId = base.primeLocusId;
  let activeLease = base.activeLease;

  if (op === "spawn") {
    const resp = result as unknown as Partial<LocusSpawnResponse>;
    if (typeof resp.fencingEpoch === "number" && resp.fencingEpoch > currentEpoch) {
      currentEpoch = resp.fencingEpoch;
    }
    if (Array.isArray(resp.spawned)) {
      for (const s of resp.spawned) {
        if (s && typeof s.locusId === "string") {
          lociMap.set(s.locusId, { ...s, hostId: s.hostId || hostId });
        }
      }
    }
  } else if (op === "promote") {
    const resp = result as unknown as Partial<LocusPromoteResponse>;
    if (resp.lease && typeof resp.lease.fencingEpoch === "number") {
      activeLease = resp.lease;
      currentEpoch = Math.max(currentEpoch, resp.lease.fencingEpoch);
      primeLocusId = resp.lease.holderLocusId;
    }
    if (resp.newPrime && typeof resp.newPrime.locusId === "string") {
      lociMap.set(resp.newPrime.locusId, { ...resp.newPrime, hostId: resp.newPrime.hostId || hostId });
      primeLocusId = resp.newPrime.locusId;
    }
    if (resp.previousPrime && typeof resp.previousPrime.locusId === "string") {
      lociMap.set(resp.previousPrime.locusId, {
        ...resp.previousPrime,
        hostId: resp.previousPrime.hostId || hostId,
      });
    }
  } else if (op === "retire") {
    const resp = result as unknown as Partial<LocusRetireResponse>;
    if (typeof resp.fencingEpoch === "number") {
      currentEpoch = Math.max(currentEpoch, resp.fencingEpoch);
    }
    if (resp.retired && typeof resp.retired.locusId === "string") {
      lociMap.set(resp.retired.locusId, { ...resp.retired, hostId: resp.retired.hostId || hostId });
    }
  } else if (op === "mitosis") {
    const run = result as unknown as Partial<MitosisUpgradeRun>;
    if (typeof run.runId === "string" && typeof run.stage === "string") {
      runsMap.set(run.runId, run as MitosisUpgradeRun);
      if (typeof run.currentEpoch === "number") {
        currentEpoch = Math.max(currentEpoch, run.currentEpoch);
      }
      if (typeof run.activeSovereignLocusId === "string" && run.activeSovereignLocusId) {
        primeLocusId = run.activeSovereignLocusId;
      }
    }
  }

  return {
    ...base,
    currentFencingEpoch: currentEpoch,
    primeLocusId: primeLocusId || base.primeLocusId,
    ...(activeLease ? { activeLease } : {}),
    loci: Array.from(lociMap.values()),
    mitosisRuns: Array.from(runsMap.values()),
    updatedAt: now,
  };
}

/**
 * Dispatches human-only NOEMA control commands (`spawn`, `promote`, `retire`, `mitosis`)
 * to the connected daemon over WebSocket Hibernation and keeps RegistryDO topology synced.
 */
export async function executeNoemaControl(
  input: InternalNoemaControlInput,
  deps: NoemaRelayDeps,
): Promise<Response> {
  const active = deps.activeHarness;
  const activeEpoch = Number(deps.store.getMeta("active_epoch") ?? "0");
  if (!active || active.meta.epoch < activeEpoch) {
    return problemJsonResponse({
      status: 503,
      code: "HARNESS_OFFLINE",
      detail: `Target NOEMA host '${input.hostId}' is currently offline.`,
      traceparent: input.traceparent,
    });
  }

  const opName = `noema.${input.op}`;
  const outcome = await deps.bridge.invokeHarnessSync({
    active,
    caller: input.caller,
    method: A2A_METHODS.SEND_MESSAGE,
    a2aExtensions: [EXTENSIONS.OPS_CONTROL_V1, NOEMA_EXTENSIONS.NOEMA_FIELD_V1],
    traceparent: input.traceparent,
    requestParams: {
      tenant: input.hostId,
      metadata: {
        op: opName,
        hostId: input.hostId,
        ...(input.locusId ? { locusId: input.locusId } : {}),
      },
      message: {
        messageId: crypto.randomUUID(),
        role: "ROLE_USER",
        extensions: [EXTENSIONS.OPS_CONTROL_V1, NOEMA_EXTENSIONS.NOEMA_FIELD_V1],
        parts: [
          {
            data: {
              op: opName,
              ...(input.locusId ? { locusId: input.locusId } : {}),
              ...input.payload,
            },
            mediaType: NOEMA_EXTENSIONS.MEDIA_TYPE_NOEMA_CONTROL,
          },
          {
            text: `Execute ${opName}${input.locusId ? ` on ${input.locusId}` : ""} (${input.hostId})`,
            mediaType: "text/plain",
          },
        ],
      },
    },
  });

  if (outcome.error) {
    return mapStructuredErrorToProblem(outcome.error, input.traceparent);
  }

  const resultObj = extractResultObject(outcome.result) ?? {};
  const now = Date.now();
  const cached = safeJsonParse<NoemaHostSnapshot | null>(deps.store.getMeta("noema_topology"), null);
  const updated = mergeControlResultIntoSnapshot(input.hostId, input.op, cached, resultObj, now);
  if (updated) {
    deps.store.setMeta("noema_topology", JSON.stringify(updated));
    await deps.registryStub.fetch(
      `https://registry.internal/internal/harnesses/${encodeURIComponent(input.hostId)}/noema`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ epoch: active.meta.epoch, noema: updated }),
      },
    );
  }

  deps.broadcastToConsoles({
    type: "noema.control_applied",
    op: input.op,
    hostId: input.hostId,
    ...(input.locusId ? { locusId: input.locusId } : {}),
    result: resultObj,
  });

  await deps.registryStub.fetch("https://registry.internal/internal/audit", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      actorType: input.caller.kind,
      actorId: input.caller.id,
      action: opName,
      targetHarnessId: input.hostId,
      channel: active.meta.channel,
      outcome: "allow",
      detail: {
        ...(input.locusId ? { locusId: input.locusId } : {}),
        epoch: active.meta.epoch,
      },
    }),
  });

  return jsonResponse(resultObj, 200);
}
