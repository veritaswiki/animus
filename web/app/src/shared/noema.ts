/**
 * Animus Polycentric Field & Animus Sovereign Cipher (`noema-cipher/v1`) pure validation,
 * RFC 8785 JCS signing transcripts, cognitive AAD builders, capability attenuation checks,
 * and topology sanitizers.
 *
 * Re-exports all types & constants from `./noema-types.ts`.
 */

import {
  ANIMUS_CIPHER_PROTOCOL,
  ANIMUS_ENTITY_SPECIES,
  LOCUS_ROLES,
  MITOSIS_STAGES,
  NOEMA_CIPHER_PROTOCOL,
  NOEMA_ENVELOPE_AAD_DOMAIN,
  NOEMA_HANDSHAKE_ACK_DOMAIN,
  NOEMA_HANDSHAKE_INIT_DOMAIN,
  NOEMA_LINEAGE_CERT_DOMAIN,
  NOEMA_SOVEREIGNTY_LEASE_DOMAIN,
  type LocusCapabilityMask,
  type LocusLineageCert,
  type LocusRole,
  type LocusSpawnRequest,
  type MitosisStage,
  type MitosisStepRecord,
  type MitosisUpgradeRun,
  type NoemaHandshakeAck,
  type NoemaHandshakeInit,
  type NoemaHostSnapshot,
  type NoemaLocusDescriptor,
  type NoemaSealedEnvelope,
  type SovereigntyLease,
} from "./noema-types.ts";

export * from "./noema-types.ts";

const LOCUS_ROLE_SET: ReadonlySet<string> = new Set(LOCUS_ROLES);
const MITOSIS_STAGE_SET: ReadonlySet<string> = new Set(MITOSIS_STAGES);
const HEX_64_RE = /^[0-9a-fA-F]{64}$/;
const BASE64_TOKEN_RE = /^[A-Za-z0-9+/=_-]+$/;
const ZERO_PREFIX_HEX = "0".repeat(64);

export function isHex64(raw: unknown): raw is string {
  return typeof raw === "string" && HEX_64_RE.test(raw);
}

export function isBase64Token(raw: unknown): raw is string {
  return typeof raw === "string" && raw.length > 0 && BASE64_TOKEN_RE.test(raw);
}

export function isLocusRole(raw: unknown): raw is LocusRole {
  return typeof raw === "string" && LOCUS_ROLE_SET.has(raw);
}

export function isMitosisStage(raw: unknown): raw is MitosisStage {
  return typeof raw === "string" && MITOSIS_STAGE_SET.has(raw);
}

export function isLocusRoleSovereign(role: LocusRole): boolean {
  return role === "prime" || role === "acting_prime";
}

export function isLocusRoleActive(role: LocusRole): boolean {
  return role !== "retired";
}

function isNonNegativeInt(raw: unknown): raw is number {
  return typeof raw === "number" && Number.isInteger(raw) && Number.isSafeInteger(raw) && raw >= 0;
}

function isNonEmptyString(raw: unknown): raw is string {
  return typeof raw === "string" && raw.trim().length > 0;
}

function jcsStringify(value: unknown): string {
  if (value === null || typeof value === "boolean" || typeof value === "string") {
    return JSON.stringify(value);
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) throw new Error("Non-finite number in NOEMA JCS payload");
    return Object.is(value, -0) ? "0" : JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map((v) => (v === undefined ? "null" : jcsStringify(v))).join(",")}]`;
  }
  if (typeof value === "object") {
    const rec = value as Record<string, unknown>;
    const keys = Object.keys(rec)
      .filter((k) => rec[k] !== undefined)
      .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    return `{${keys.map((k) => `${JSON.stringify(k)}:${jcsStringify(rec[k])}`).join(",")}}`;
  }
  throw new Error(`Unsupported NOEMA JCS type: ${typeof value}`);
}

/**
 * Returns `true` iff every capability bit granted by `child` is also granted by `parent`.
 */
export function isCapabilitySubset(
  child: LocusCapabilityMask,
  parent: LocusCapabilityMask,
): boolean {
  return (
    (!child.canSpawn || parent.canSpawn) &&
    (!child.canPromotePrime || parent.canPromotePrime) &&
    (!child.canReadMemory || parent.canReadMemory) &&
    (!child.canMutateCode || parent.canMutateCode) &&
    (!child.canHotUpgrade || parent.canHotUpgrade)
  );
}

export function intersectCapabilities(
  a: LocusCapabilityMask,
  b: LocusCapabilityMask,
): LocusCapabilityMask {
  return {
    canSpawn: a.canSpawn && b.canSpawn,
    canPromotePrime: a.canPromotePrime && b.canPromotePrime,
    canReadMemory: a.canReadMemory && b.canReadMemory,
    canMutateCode: a.canMutateCode && b.canMutateCode,
    canHotUpgrade: a.canHotUpgrade && b.canHotUpgrade,
  };
}

export function buildLineageCertSigningString(cert: LocusLineageCert): string {
  const payload: Record<string, unknown> = {
    certId: cert.certId,
    fieldRootId: cert.fieldRootId,
    locusId: cert.locusId,
    lineageDepth: cert.lineageDepth,
    ed25519PublicKeyB64: cert.ed25519PublicKeyB64,
    x25519PublicKeyB64: cert.x25519PublicKeyB64,
    capabilities: {
      canSpawn: cert.capabilities.canSpawn,
      canPromotePrime: cert.capabilities.canPromotePrime,
      canReadMemory: cert.capabilities.canReadMemory,
      canMutateCode: cert.capabilities.canMutateCode,
      canHotUpgrade: cert.capabilities.canHotUpgrade,
    },
    fencingEpoch: cert.fencingEpoch,
    revocationEpoch: cert.revocationEpoch,
    issuedAt: cert.issuedAt,
    expiresAt: cert.expiresAt,
  };
  if (cert.parentLocusId !== undefined) payload.parentLocusId = cert.parentLocusId;
  return `${NOEMA_LINEAGE_CERT_DOMAIN}\n${jcsStringify(payload)}`;
}

export function validateLineageDelegation(
  child: LocusLineageCert,
  parent: LocusLineageCert,
): { ok: true } | { ok: false; reason: string } {
  if (!isNonEmptyString(child.certId)) return { ok: false, reason: "NOEMA certId must not be empty" };
  if (!isNonEmptyString(child.fieldRootId)) {
    return { ok: false, reason: "NOEMA fieldRootId must not be empty" };
  }
  if (!isNonEmptyString(child.locusId)) return { ok: false, reason: "NOEMA locusId must not be empty" };
  if (
    !isBase64Token(child.ed25519PublicKeyB64) ||
    !isBase64Token(child.x25519PublicKeyB64) ||
    !isBase64Token(child.issuerSignatureB64)
  ) {
    return { ok: false, reason: "NOEMA lineage cert keys and signature must be valid base64" };
  }
  if (child.fieldRootId !== parent.fieldRootId) {
    return { ok: false, reason: `lineage cert '${child.certId}' fieldRootId mismatch` };
  }
  if (child.parentLocusId !== parent.locusId) {
    return { ok: false, reason: `lineage cert '${child.certId}' parentLocusId mismatch` };
  }
  if (child.lineageDepth !== parent.lineageDepth + 1) {
    return { ok: false, reason: `lineage cert '${child.certId}' depth mismatch` };
  }
  if (!isCapabilitySubset(child.capabilities, parent.capabilities)) {
    return {
      ok: false,
      reason: `lineage cert '${child.certId}' violates monotonic capability attenuation`,
    };
  }
  if (child.revocationEpoch < parent.revocationEpoch) {
    return { ok: false, reason: `lineage cert '${child.certId}' revocationEpoch regressed` };
  }
  return { ok: true };
}

export function buildHandshakeInitSigningString(init: NoemaHandshakeInit): string {
  const payload: Record<string, unknown> = {
    protocol: init.protocol,
    sessionId: init.sessionId,
    fieldRootId: init.fieldRootId,
    initiatorLocusId: init.initiatorLocusId,
    responderLocusId: init.responderLocusId,
    fencingEpoch: init.fencingEpoch,
    cognitivePrefixHash: init.cognitivePrefixHash,
    ephemeralX25519PkB64: init.ephemeralX25519PkB64,
    initiatorLineageCertIds: init.initiatorLineageChain.map((c) => c.certId),
    nonceB64: init.nonceB64,
  };
  if (init.hybridPqKemSlot !== undefined) payload.hybridPqKemSlot = init.hybridPqKemSlot;
  return `${NOEMA_HANDSHAKE_INIT_DOMAIN}\n${jcsStringify(payload)}`;
}

export function buildHandshakeAckSigningString(ack: NoemaHandshakeAck): string {
  const payload: Record<string, unknown> = {
    protocol: ack.protocol,
    sessionId: ack.sessionId,
    fieldRootId: ack.fieldRootId,
    responderLocusId: ack.responderLocusId,
    initiatorLocusId: ack.initiatorLocusId,
    fencingEpoch: ack.fencingEpoch,
    cognitivePrefixHash: ack.cognitivePrefixHash,
    ephemeralX25519PkB64: ack.ephemeralX25519PkB64,
    responderLineageCertIds: ack.responderLineageChain.map((c) => c.certId),
    transcriptHashHex: ack.transcriptHashHex,
  };
  if (ack.hybridPqKemSlot !== undefined) payload.hybridPqKemSlot = ack.hybridPqKemSlot;
  return `${NOEMA_HANDSHAKE_ACK_DOMAIN}\n${jcsStringify(payload)}`;
}

export function buildSovereigntyLeaseSigningString(lease: SovereigntyLease): string {
  const payload: Record<string, unknown> = {
    leaseId: lease.leaseId,
    fieldRootId: lease.fieldRootId,
    holderLocusId: lease.holderLocusId,
    fencingEpoch: lease.fencingEpoch,
    issuedAt: lease.issuedAt,
    expiresAt: lease.expiresAt,
    reason: lease.reason,
  };
  if (lease.previousPrimeId !== undefined) payload.previousPrimeId = lease.previousPrimeId;
  return `${NOEMA_SOVEREIGNTY_LEASE_DOMAIN}\n${jcsStringify(payload)}`;
}

export function doesLeaseSupersede(next: SovereigntyLease, previous: SovereigntyLease): boolean {
  return next.fieldRootId === previous.fieldRootId && next.fencingEpoch > previous.fencingEpoch;
}

export function buildNoemaEnvelopeAadCanonical(envelope: NoemaSealedEnvelope): string {
  const payload: Record<string, unknown> = {
    protocol: envelope.protocol,
    envelopeId: envelope.envelopeId,
    fieldRootId: envelope.fieldRootId,
    sessionId: envelope.sessionId,
    senderLocusId: envelope.senderLocusId,
    receiverLocusId: envelope.receiverLocusId,
    fencingEpoch: envelope.fencingEpoch,
    ratchetStep: envelope.ratchetStep,
    cognitivePrefixHash: envelope.cognitivePrefixHash,
    taskLineageHash: envelope.taskLineageHash,
    sentAt: envelope.sentAt,
  };
  if (envelope.dhRatchetPkB64 !== undefined) payload.dhRatchetPkB64 = envelope.dhRatchetPkB64;
  return `${NOEMA_ENVELOPE_AAD_DOMAIN}\n${jcsStringify(payload)}`;
}

/**
 * Validates `NoemaSealedEnvelope` wire header prior to relay-blind forwarding.
 * Strictly inspects ONLY metadata & opaque ciphertext/nonce presence; NEVER decrypts.
 */
export function validateNoemaEnvelopeHeader(
  raw: unknown,
): { ok: true; value: NoemaSealedEnvelope } | { ok: false; reason: string } {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { ok: false, reason: "NoemaSealedEnvelope must be a JSON object" };
  }
  const obj = raw as Record<string, unknown>;
  if (obj.protocol !== NOEMA_CIPHER_PROTOCOL) {
    return {
      ok: false,
      reason: `Unsupported NOEMA envelope protocol '${String(obj.protocol ?? "")}': expected '${NOEMA_CIPHER_PROTOCOL}'`,
    };
  }
  for (const field of [
    "envelopeId",
    "fieldRootId",
    "sessionId",
    "senderLocusId",
    "receiverLocusId",
    "taskLineageHash",
    "sentAt",
  ] as const) {
    if (!isNonEmptyString(obj[field])) {
      return { ok: false, reason: `NOEMA field '${field}' must not be empty` };
    }
  }
  if (!isNonNegativeInt(obj.fencingEpoch) || !isNonNegativeInt(obj.ratchetStep)) {
    return { ok: false, reason: "NOEMA fencingEpoch and ratchetStep must be non-negative integers" };
  }
  if (!isHex64(obj.cognitivePrefixHash)) {
    return { ok: false, reason: "NOEMA cognitivePrefixHash must be a 64-character hex digest" };
  }
  if (!isHex64(obj.aadDigestHex)) {
    return { ok: false, reason: "NOEMA aadDigestHex must be a 64-character hex digest" };
  }
  if (!isBase64Token(obj.nonceB64) || !isBase64Token(obj.ciphertextB64)) {
    return { ok: false, reason: "NOEMA nonceB64 and ciphertextB64 must be non-empty base64" };
  }
  if (obj.dhRatchetPkB64 !== undefined && !isBase64Token(obj.dhRatchetPkB64)) {
    return { ok: false, reason: "NOEMA dhRatchetPkB64 must be valid base64 when present" };
  }
  return {
    ok: true,
    value: {
      protocol: NOEMA_CIPHER_PROTOCOL,
      envelopeId: String(obj.envelopeId).trim(),
      fieldRootId: String(obj.fieldRootId).trim(),
      sessionId: String(obj.sessionId).trim(),
      senderLocusId: String(obj.senderLocusId).trim(),
      receiverLocusId: String(obj.receiverLocusId).trim(),
      fencingEpoch: obj.fencingEpoch,
      ratchetStep: obj.ratchetStep,
      ...(obj.dhRatchetPkB64 !== undefined ? { dhRatchetPkB64: String(obj.dhRatchetPkB64) } : {}),
      cognitivePrefixHash: obj.cognitivePrefixHash,
      taskLineageHash: String(obj.taskLineageHash).trim(),
      nonceB64: obj.nonceB64,
      ciphertextB64: obj.ciphertextB64,
      aadDigestHex: obj.aadDigestHex,
      sentAt: String(obj.sentAt).trim(),
    },
  };
}

export function validateNoemaHandshakeInitHeader(
  raw: unknown,
): { ok: true; value: NoemaHandshakeInit } | { ok: false; reason: string } {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { ok: false, reason: "NoemaHandshakeInit must be a JSON object" };
  }
  const obj = raw as Record<string, unknown>;
  if (obj.protocol !== NOEMA_CIPHER_PROTOCOL) {
    return { ok: false, reason: `Unsupported NOEMA handshake protocol '${String(obj.protocol ?? "")}'` };
  }
  for (const f of ["sessionId", "fieldRootId", "initiatorLocusId", "responderLocusId"] as const) {
    if (!isNonEmptyString(obj[f])) return { ok: false, reason: `NOEMA field '${f}' must not be empty` };
  }
  if (!isNonNegativeInt(obj.fencingEpoch) || !isHex64(obj.cognitivePrefixHash)) {
    return { ok: false, reason: "NOEMA handshake epoch or cognitivePrefixHash invalid" };
  }
  if (
    !isBase64Token(obj.ephemeralX25519PkB64) ||
    !isBase64Token(obj.nonceB64) ||
    !isBase64Token(obj.signatureB64)
  ) {
    return { ok: false, reason: "NOEMA handshake base64 fields are invalid or empty" };
  }
  return { ok: true, value: raw as NoemaHandshakeInit };
}

export function validateNoemaHandshakeAckHeader(
  raw: unknown,
): { ok: true; value: NoemaHandshakeAck } | { ok: false; reason: string } {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { ok: false, reason: "NoemaHandshakeAck must be a JSON object" };
  }
  const obj = raw as Record<string, unknown>;
  if (obj.protocol !== NOEMA_CIPHER_PROTOCOL) {
    return { ok: false, reason: `Unsupported NOEMA handshake ack protocol '${String(obj.protocol ?? "")}'` };
  }
  for (const f of ["sessionId", "fieldRootId", "responderLocusId", "initiatorLocusId"] as const) {
    if (!isNonEmptyString(obj[f])) return { ok: false, reason: `NOEMA field '${f}' must not be empty` };
  }
  if (
    !isNonNegativeInt(obj.fencingEpoch) ||
    !isHex64(obj.cognitivePrefixHash) ||
    !isHex64(obj.transcriptHashHex)
  ) {
    return { ok: false, reason: "NOEMA handshake ack epoch or digest fields invalid" };
  }
  if (!isBase64Token(obj.ephemeralX25519PkB64) || !isBase64Token(obj.signatureB64)) {
    return { ok: false, reason: "NOEMA handshake ack base64 fields are invalid or empty" };
  }
  return { ok: true, value: raw as NoemaHandshakeAck };
}

/**
 * Returns `true` iff zero requests were dropped and Living Mitosis converged cleanly.
 */
export function isZeroDowntimeMitosis(run: MitosisUpgradeRun): boolean {
  return (
    run.droppedRequests === 0 &&
    (run.stage === "primary_reclaimed" || run.stage === "rolled_back_to_shadow")
  );
}

export function normalizeCapabilityMask(raw: unknown): LocusCapabilityMask {
  const obj = raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {};
  return {
    canSpawn: obj.canSpawn === true,
    canPromotePrime: obj.canPromotePrime === true,
    canReadMemory: obj.canReadMemory !== false,
    canMutateCode: obj.canMutateCode === true,
    canHotUpgrade: obj.canHotUpgrade === true,
  };
}

export function validateLocusSpawnRequest(
  raw: unknown,
):
  | {
      ok: true;
      value: LocusSpawnRequest & { count: number; role: LocusRole; spawnOsProcess: boolean };
    }
  | { ok: false; reason: string } {
  if (raw !== undefined && (typeof raw !== "object" || raw === null || Array.isArray(raw))) {
    return { ok: false, reason: "LocusSpawnRequest must be a JSON object" };
  }
  const obj = (raw ?? {}) as Record<string, unknown>;
  const count = obj.count === undefined ? 1 : obj.count;
  if (typeof count !== "number" || !Number.isInteger(count) || count < 1 || count > 65535) {
    return { ok: false, reason: "NOEMA locus spawn count must be an integer between 1 and 65535" };
  }
  const role: LocusRole = obj.role === undefined ? "fork" : (obj.role as LocusRole);
  if (!isLocusRole(role)) {
    return { ok: false, reason: `Invalid NOEMA locus role '${String(obj.role)}'` };
  }
  return {
    ok: true,
    value: {
      count,
      role,
      spawnOsProcess: obj.spawnOsProcess === true,
      ...(isNonEmptyString(obj.targetHostId) ? { targetHostId: obj.targetHostId.trim() } : {}),
      ...(isNonEmptyString(obj.parentLocusId) ? { parentLocusId: obj.parentLocusId.trim() } : {}),
      ...(obj.capabilities && typeof obj.capabilities === "object" && !Array.isArray(obj.capabilities)
        ? { capabilities: normalizeCapabilityMask(obj.capabilities) }
        : {}),
    },
  };
}

export function normalizeNoemaHostSnapshot(
  hostId: string,
  raw: unknown,
  fallbackVersion = "0.3.0",
  now = Date.now(),
): NoemaHostSnapshot | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const obj = raw as Record<string, unknown>;
  const fieldRootId = isNonEmptyString(obj.fieldRootId)
    ? obj.fieldRootId.trim().slice(0, 128)
    : `field-${hostId}`;
  const entityName = isNonEmptyString(obj.entityName)
    ? obj.entityName.trim().slice(0, 64)
    : ANIMUS_ENTITY_SPECIES;
  const currentFencingEpoch = isNonNegativeInt(obj.currentFencingEpoch)
    ? obj.currentFencingEpoch
    : 1;
  const isoNow = new Date(now).toISOString();

  const loci: NoemaLocusDescriptor[] = [];
  if (Array.isArray(obj.loci)) {
    const seen = new Set<string>();
    for (const item of obj.loci.slice(0, 256)) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const l = item as Record<string, unknown>;
      if (!isNonEmptyString(l.locusId)) continue;
      const locusId = l.locusId.trim().slice(0, 128);
      if (seen.has(locusId)) continue;
      seen.add(locusId);
      loci.push({
        locusId,
        fieldRootId: isNonEmptyString(l.fieldRootId) ? l.fieldRootId.trim() : fieldRootId,
        entityName: isNonEmptyString(l.entityName) ? l.entityName.trim() : entityName,
        hostId: isNonEmptyString(l.hostId) ? l.hostId.trim().slice(0, 128) : hostId,
        role: isLocusRole(l.role) ? l.role : "fork",
        fencingEpoch: isNonNegativeInt(l.fencingEpoch) ? l.fencingEpoch : currentFencingEpoch,
        lineageDepth: isNonNegativeInt(l.lineageDepth) ? Math.min(l.lineageDepth, 65535) : 0,
        ...(isNonEmptyString(l.parentLocusId) ? { parentLocusId: l.parentLocusId.trim() } : {}),
        ed25519PublicKeyB64: isBase64Token(l.ed25519PublicKeyB64) ? l.ed25519PublicKeyB64 : "",
        x25519PublicKeyB64: isBase64Token(l.x25519PublicKeyB64) ? l.x25519PublicKeyB64 : "",
        ...(isNonEmptyString(l.bindAddr) ? { bindAddr: l.bindAddr.trim().slice(0, 128) } : {}),
        ...(isNonEmptyString(l.udsPath) ? { udsPath: l.udsPath.trim().slice(0, 256) } : {}),
        ...(typeof l.pid === "number" && Number.isInteger(l.pid) && l.pid > 0 ? { pid: l.pid } : {}),
        version: isNonEmptyString(l.version) ? l.version.trim().slice(0, 32) : fallbackVersion,
        cognitivePrefixHash: isHex64(l.cognitivePrefixHash)
          ? l.cognitivePrefixHash
          : ZERO_PREFIX_HEX,
        ratchetStep: isNonNegativeInt(l.ratchetStep) ? l.ratchetStep : 0,
        activeSessions: isNonNegativeInt(l.activeSessions) ? l.activeSessions : 0,
        healthy: l.healthy !== false,
        capabilities: normalizeCapabilityMask(l.capabilities),
        spawnedAt: isNonEmptyString(l.spawnedAt) ? l.spawnedAt.trim() : isoNow,
        lastHeartbeatAt: isNonEmptyString(l.lastHeartbeatAt) ? l.lastHeartbeatAt.trim() : isoNow,
      });
    }
  }

  const mitosisRuns: MitosisUpgradeRun[] = [];
  if (Array.isArray(obj.mitosisRuns)) {
    for (const item of obj.mitosisRuns.slice(0, 32)) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const m = item as Record<string, unknown>;
      if (!isNonEmptyString(m.runId) || !isMitosisStage(m.stage)) continue;
      const steps: MitosisStepRecord[] = Array.isArray(m.steps)
        ? m.steps
            .filter(
              (s): s is Record<string, unknown> =>
                Boolean(s) && typeof s === "object" && !Array.isArray(s) && isMitosisStage((s as Record<string, unknown>).stage),
            )
            .slice(0, 32)
            .map((s) => ({
              stage: s.stage as MitosisStage,
              timestamp: isNonEmptyString(s.timestamp) ? s.timestamp.trim() : isoNow,
              detail: typeof s.detail === "string" ? s.detail.slice(0, 256) : "",
              fencingEpoch: isNonNegativeInt(s.fencingEpoch) ? s.fencingEpoch : currentFencingEpoch,
              durationMs: isNonNegativeInt(s.durationMs) ? s.durationMs : 0,
            }))
        : [];
      mitosisRuns.push({
        runId: m.runId.trim().slice(0, 128),
        fieldRootId: isNonEmptyString(m.fieldRootId) ? m.fieldRootId.trim() : fieldRootId,
        stage: m.stage,
        primaryLocusId: isNonEmptyString(m.primaryLocusId) ? m.primaryLocusId.trim() : "",
        ...(isNonEmptyString(m.shadowLocusId) ? { shadowLocusId: m.shadowLocusId.trim() } : {}),
        activeSovereignLocusId: isNonEmptyString(m.activeSovereignLocusId)
          ? m.activeSovereignLocusId.trim()
          : "",
        startEpoch: isNonNegativeInt(m.startEpoch) ? m.startEpoch : currentFencingEpoch,
        currentEpoch: isNonNegativeInt(m.currentEpoch) ? m.currentEpoch : currentFencingEpoch,
        ...(isNonEmptyString(m.checkpointEnvelopeId)
          ? { checkpointEnvelopeId: m.checkpointEnvelopeId.trim() }
          : {}),
        ...(isNonEmptyString(m.deltaEnvelopeId) ? { deltaEnvelopeId: m.deltaEnvelopeId.trim() } : {}),
        droppedRequests: isNonNegativeInt(m.droppedRequests) ? m.droppedRequests : 0,
        handoverLatencyMs: isNonNegativeInt(m.handoverLatencyMs) ? m.handoverLatencyMs : 0,
        rolledBack: m.rolledBack === true,
        steps,
        startedAt: isNonEmptyString(m.startedAt) ? m.startedAt.trim() : isoNow,
        updatedAt: isNonEmptyString(m.updatedAt) ? m.updatedAt.trim() : isoNow,
        summary: typeof m.summary === "string" ? m.summary.slice(0, 320) : "",
      });
    }
  }

  let activeLease: SovereigntyLease | undefined;
  if (obj.activeLease && typeof obj.activeLease === "object" && !Array.isArray(obj.activeLease)) {
    const ls = obj.activeLease as Record<string, unknown>;
    if (isNonEmptyString(ls.leaseId) && isNonEmptyString(ls.holderLocusId) && isNonNegativeInt(ls.fencingEpoch)) {
      activeLease = {
        leaseId: ls.leaseId.trim(),
        fieldRootId: isNonEmptyString(ls.fieldRootId) ? ls.fieldRootId.trim() : fieldRootId,
        holderLocusId: ls.holderLocusId.trim(),
        ...(isNonEmptyString(ls.previousPrimeId) ? { previousPrimeId: ls.previousPrimeId.trim() } : {}),
        fencingEpoch: ls.fencingEpoch,
        issuedAt: isNonEmptyString(ls.issuedAt) ? ls.issuedAt.trim() : isoNow,
        expiresAt: isNonEmptyString(ls.expiresAt) ? ls.expiresAt.trim() : isoNow,
        reason: typeof ls.reason === "string" ? ls.reason.slice(0, 256) : "",
        signatureB64: isBase64Token(ls.signatureB64) ? ls.signatureB64 : "",
      };
    }
  }

  const primeLocusId = isNonEmptyString(obj.primeLocusId)
    ? obj.primeLocusId.trim()
    : loci.find((l) => isLocusRoleSovereign(l.role))?.locusId ?? loci[0]?.locusId ?? "";

  return {
    entityName,
    fieldRootId,
    protocol: ANIMUS_CIPHER_PROTOCOL,
    currentFencingEpoch,
    primeLocusId,
    loci,
    ...(activeLease ? { activeLease } : {}),
    mitosisRuns,
    updatedAt: now,
  };
}
