/**
 * Animus Polycentric Field & Animus Sovereign Cipher (`noema-cipher/v1`) wire
 * protocol constants, enums, capability presets, and DTO interfaces mirroring
 * `crates/animus-protocol/src/noema.rs` and `contracts/openapi/animus-daemon.openapi.yaml`.
 */

export const NOEMA_CIPHER_PROTOCOL = "noema-cipher/v1" as const;
export const ANIMUS_CIPHER_PROTOCOL = NOEMA_CIPHER_PROTOCOL;
export const ANIMUS_ENTITY_SPECIES = "Animus" as const;
export const NOEMA_ENTITY_SPECIES = ANIMUS_ENTITY_SPECIES;
export const NOEMA_LINEAGE_CERT_DOMAIN = "noema-lineage-cert-v1" as const;
export const NOEMA_HANDSHAKE_INIT_DOMAIN = "noema-handshake-init-v1" as const;
export const NOEMA_HANDSHAKE_ACK_DOMAIN = "noema-handshake-ack-v1" as const;
export const NOEMA_SOVEREIGNTY_LEASE_DOMAIN = "noema-sovereignty-lease-v1" as const;
export const NOEMA_ENVELOPE_AAD_DOMAIN = "noema-envelope-aad-v1" as const;
export const NOEMA_AEAD_NONCE_BYTES = 12 as const;

export const NOEMA_EXTENSIONS = {
  NOEMA_FIELD_V1: "https://animus.wiki/extensions/noema-field/v1",
  NOEMA_CIPHER_V1: "https://animus.wiki/extensions/noema-cipher/v1",
  MEDIA_TYPE_NOEMA_ENVELOPE: "application/vnd.animus.noema-envelope+json",
  MEDIA_TYPE_NOEMA_CONTROL: "application/vnd.animus.noema-control+json",
} as const;

export const LOCUS_ROLES = [
  "prime",
  "acting_prime",
  "shadow",
  "fork",
  "draining",
  "standby",
  "retired",
] as const;
export type LocusRole = (typeof LOCUS_ROLES)[number];

export const MITOSIS_STAGES = [
  "preparing",
  "shadow_spawning",
  "checkpoint_streaming",
  "shadow_verifying",
  "shadow_acting_prime",
  "primary_upgrading",
  "delta_sync_back",
  "primary_reclaimed",
  "rolled_back_to_shadow",
  "aborted",
] as const;
export type MitosisStage = (typeof MITOSIS_STAGES)[number];

export interface LocusCapabilityMask {
  canSpawn: boolean;
  canPromotePrime: boolean;
  canReadMemory: boolean;
  canMutateCode: boolean;
  canHotUpgrade: boolean;
}

export const CAPABILITY_PRESETS: Readonly<{
  sovereignFull: LocusCapabilityMask;
  shadowStandby: LocusCapabilityMask;
}> = {
  sovereignFull: {
    canSpawn: true,
    canPromotePrime: true,
    canReadMemory: true,
    canMutateCode: true,
    canHotUpgrade: true,
  },
  shadowStandby: {
    canSpawn: false,
    canPromotePrime: true,
    canReadMemory: true,
    canMutateCode: false,
    canHotUpgrade: false,
  },
};

export interface LocusLineageCert {
  certId: string;
  fieldRootId: string;
  locusId: string;
  parentLocusId?: string;
  lineageDepth: number;
  ed25519PublicKeyB64: string;
  x25519PublicKeyB64: string;
  capabilities: LocusCapabilityMask;
  fencingEpoch: number;
  revocationEpoch: number;
  issuedAt: string;
  expiresAt: string;
  issuerSignatureB64: string;
}

export interface NoemaLocusDescriptor {
  locusId: string;
  fieldRootId: string;
  entityName: string;
  hostId: string;
  role: LocusRole;
  fencingEpoch: number;
  lineageDepth: number;
  parentLocusId?: string;
  ed25519PublicKeyB64: string;
  x25519PublicKeyB64: string;
  bindAddr?: string;
  udsPath?: string;
  pid?: number;
  version: string;
  cognitivePrefixHash: string;
  ratchetStep: number;
  activeSessions: number;
  healthy: boolean;
  capabilities: LocusCapabilityMask;
  spawnedAt: string;
  lastHeartbeatAt: string;
}

export interface SovereigntyLease {
  leaseId: string;
  fieldRootId: string;
  holderLocusId: string;
  previousPrimeId?: string;
  fencingEpoch: number;
  issuedAt: string;
  expiresAt: string;
  reason: string;
  signatureB64: string;
}

export interface NoemaHandshakeInit {
  protocol: string;
  sessionId: string;
  fieldRootId: string;
  initiatorLocusId: string;
  responderLocusId: string;
  fencingEpoch: number;
  cognitivePrefixHash: string;
  ephemeralX25519PkB64: string;
  hybridPqKemSlot?: string;
  initiatorLineageChain: LocusLineageCert[];
  nonceB64: string;
  signatureB64: string;
}

export interface NoemaHandshakeAck {
  protocol: string;
  sessionId: string;
  fieldRootId: string;
  responderLocusId: string;
  initiatorLocusId: string;
  fencingEpoch: number;
  cognitivePrefixHash: string;
  ephemeralX25519PkB64: string;
  hybridPqKemSlot?: string;
  responderLineageChain: LocusLineageCert[];
  transcriptHashHex: string;
  signatureB64: string;
}

export interface NoemaSealedEnvelope {
  protocol: string;
  envelopeId: string;
  fieldRootId: string;
  sessionId: string;
  senderLocusId: string;
  receiverLocusId: string;
  fencingEpoch: number;
  ratchetStep: number;
  dhRatchetPkB64?: string;
  cognitivePrefixHash: string;
  taskLineageHash: string;
  nonceB64: string;
  ciphertextB64: string;
  aadDigestHex: string;
  sentAt: string;
}

export interface NoemaEnvelopeAck {
  envelopeId: string;
  accepted: boolean;
  receiverLocusId: string;
  fencingEpoch: number;
  ratchetStep: number;
  relayBlind: boolean;
  decryptedSummary?: string;
}

export interface MitosisStepRecord {
  stage: MitosisStage;
  timestamp: string;
  detail: string;
  fencingEpoch: number;
  durationMs: number;
}

export interface MitosisUpgradeRequest {
  targetVersion?: string;
  targetHostId?: string;
  targetBinaryPath?: string;
  simulateCandidateFailure?: boolean;
  keepShadowStandby?: boolean;
  reason?: string;
}

export interface MitosisUpgradeRun {
  runId: string;
  fieldRootId: string;
  stage: MitosisStage;
  primaryLocusId: string;
  shadowLocusId?: string;
  activeSovereignLocusId: string;
  startEpoch: number;
  currentEpoch: number;
  checkpointEnvelopeId?: string;
  deltaEnvelopeId?: string;
  droppedRequests: number;
  handoverLatencyMs: number;
  rolledBack: boolean;
  steps: MitosisStepRecord[];
  startedAt: string;
  updatedAt: string;
  summary: string;
}

export interface LocusSpawnRequest {
  count?: number;
  role?: LocusRole;
  targetHostId?: string;
  parentLocusId?: string;
  spawnOsProcess?: boolean;
  capabilities?: LocusCapabilityMask;
}

export interface LocusSpawnResponse {
  fieldRootId: string;
  fencingEpoch: number;
  spawned: NoemaLocusDescriptor[];
  totalActiveLoci: number;
}

export interface LocusPromoteRequest {
  reason?: string;
  drainPreviousPrime?: boolean;
  targetHostId?: string;
}

export interface LocusPromoteResponse {
  lease: SovereigntyLease;
  newPrime: NoemaLocusDescriptor;
  previousPrime?: NoemaLocusDescriptor;
}

export interface LocusRetireRequest {
  reason?: string;
  drainActiveSessions?: boolean;
  targetHostId?: string;
}

export interface LocusRetireResponse {
  retired: NoemaLocusDescriptor;
  fencingEpoch: number;
  remainingActiveLoci: number;
}

export interface NoemaTopologyResponse {
  entityName: string;
  fieldRootId: string;
  protocol: string;
  currentFencingEpoch: number;
  primeLocusId: string;
  loci: NoemaLocusDescriptor[];
  activeLease?: SovereigntyLease;
  mitosisRuns: MitosisUpgradeRun[];
  totalParallelLoci: number;
  maxLineageDepth: number;
}

/**
 * Per-host sanitized NOEMA topology snapshot persisted by `RegistryDO` and `HarnessSessionDO`.
 */
export interface NoemaHostSnapshot {
  entityName: string;
  fieldRootId: string;
  protocol: string;
  currentFencingEpoch: number;
  primeLocusId: string;
  loci: NoemaLocusDescriptor[];
  activeLease?: SovereigntyLease;
  mitosisRuns: MitosisUpgradeRun[];
  updatedAt: number;
}
