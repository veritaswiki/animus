/**
 * High-fidelity Demo Preview fixtures for Project NOEMA (3 hosts, 10 parallel loci,
 * and a completed zero-downtime Living Mitosis hot-upgrade record).
 * Strictly isolated from live state and cleared completely on Exit Demo.
 */

const DEMO_PREFIX_HASH = "5dee2b16fd597f367895b6cf1c61ba4273907ef5b911eaa744a08af465c42555";
const DEMO_FIELD_ROOT = "field-noema-demo-01";

const FULL_CAPS = {
  canSpawn: true,
  canPromotePrime: true,
  canReadMemory: true,
  canMutateCode: true,
  canHotUpgrade: true,
};

const SHADOW_CAPS = {
  canSpawn: false,
  canPromotePrime: true,
  canReadMemory: true,
  canMutateCode: false,
  canHotUpgrade: false,
};

const FORK_CAPS = {
  canSpawn: false,
  canPromotePrime: true,
  canReadMemory: true,
  canMutateCode: true,
  canHotUpgrade: false,
};

export function createDemoNoemaTopology() {
  const nowIso = new Date().toISOString();
  const loci = [
    {
      locusId: "locus-prime-01",
      fieldRootId: DEMO_FIELD_ROOT,
      entityName: "NOEMA",
      hostId: "cloud-dev",
      role: "prime",
      fencingEpoch: 9,
      lineageDepth: 0,
      ed25519PublicKeyB64: "0EqyMnQrtKs6E2i9RhXk5tAiSrcaAWuvhSCjMsl3hzc",
      x25519PublicKeyB64: "_y7kVgHsG2cxDHeQQEWFrmlzMe7hwfjPJBlzHB__Pms",
      bindAddr: "127.0.0.1:17421",
      version: "0.2.0",
      cognitivePrefixHash: DEMO_PREFIX_HASH,
      ratchetStep: 42,
      activeSessions: 3,
      healthy: true,
      capabilities: { ...FULL_CAPS },
      spawnedAt: "2026-06-01T12:00:00Z",
      lastHeartbeatAt: nowIso,
    },
    {
      locusId: "locus-shadow-01",
      fieldRootId: DEMO_FIELD_ROOT,
      entityName: "NOEMA",
      hostId: "macbook-stable",
      role: "shadow",
      fencingEpoch: 9,
      lineageDepth: 1,
      parentLocusId: "locus-prime-01",
      ed25519PublicKeyB64: "oJql9HpnWYAv-VX43C0qFKXJnSO-l_hkEn_5ODRVpPA",
      x25519PublicKeyB64: "OKtmS9hvd9fma92a4HkpE6lP2LM6EmACfktGwfSITGc",
      bindAddr: "127.0.0.1:17420",
      version: "0.2.0",
      cognitivePrefixHash: DEMO_PREFIX_HASH,
      ratchetStep: 42,
      activeSessions: 1,
      healthy: true,
      capabilities: { ...SHADOW_CAPS },
      spawnedAt: "2026-06-01T12:00:05Z",
      lastHeartbeatAt: nowIso,
    },
    {
      locusId: "locus-standby-02",
      fieldRootId: DEMO_FIELD_ROOT,
      entityName: "NOEMA",
      hostId: "edge-runner",
      role: "standby",
      fencingEpoch: 9,
      lineageDepth: 1,
      parentLocusId: "locus-prime-01",
      ed25519PublicKeyB64: "F8t5-ytBIPKx7GXkGY1uCLKOgT_rAeSkAIObheGAgM4",
      x25519PublicKeyB64: "IZ5NgA2paNKl_LAJx4T0dGxxOO257khEtznoMLBc9CQ",
      bindAddr: "127.0.0.1:17431",
      version: "0.2.0",
      cognitivePrefixHash: DEMO_PREFIX_HASH,
      ratchetStep: 39,
      activeSessions: 0,
      healthy: true,
      capabilities: { ...SHADOW_CAPS },
      spawnedAt: "2026-06-01T12:00:08Z",
      lastHeartbeatAt: nowIso,
    },
  ];

  const forkHosts = [
    { hostId: "cloud-dev", port: 17441, depth: 1, parent: "locus-prime-01" },
    { hostId: "cloud-dev", port: 17442, depth: 1, parent: "locus-prime-01" },
    { hostId: "macbook-stable", port: 17443, depth: 1, parent: "locus-prime-01" },
    { hostId: "edge-runner", port: 17444, depth: 2, parent: "locus-standby-02" },
    { hostId: "edge-runner", port: 17445, depth: 2, parent: "locus-standby-02" },
    { hostId: "cloud-dev", port: 17446, depth: 2, parent: "locus-shadow-01" },
    { hostId: "macbook-stable", port: 17447, depth: 2, parent: "locus-shadow-01" },
  ];

  forkHosts.forEach((cfg, idx) => {
    const n = String(idx + 1).padStart(2, "0");
    loci.push({
      locusId: `locus-fork-${n}`,
      fieldRootId: DEMO_FIELD_ROOT,
      entityName: "NOEMA",
      hostId: cfg.hostId,
      role: "fork",
      fencingEpoch: 9,
      lineageDepth: cfg.depth,
      parentLocusId: cfg.parent,
      ed25519PublicKeyB64: "F8t5-ytBIPKx7GXkGY1uCLKOgT_rAeSkAIObheGAgM4",
      x25519PublicKeyB64: "IZ5NgA2paNKl_LAJx4T0dGxxOO257khEtznoMLBc9CQ",
      bindAddr: `127.0.0.1:${cfg.port}`,
      version: "0.2.0",
      cognitivePrefixHash: DEMO_PREFIX_HASH,
      ratchetStep: 28 + idx,
      activeSessions: idx < 3 ? 1 : 0,
      healthy: true,
      capabilities: { ...FORK_CAPS },
      spawnedAt: `2026-06-01T12:00:${String(12 + idx).padStart(2, "0")}Z`,
      lastHeartbeatAt: nowIso,
    });
  });

  return {
    entityName: "NOEMA",
    fieldRootId: DEMO_FIELD_ROOT,
    protocol: "noema-cipher/v1",
    currentFencingEpoch: 9,
    primeLocusId: "locus-prime-01",
    loci,
    activeLease: {
      leaseId: "lease-noema-epoch-09",
      fieldRootId: DEMO_FIELD_ROOT,
      holderLocusId: "locus-prime-01",
      previousPrimeId: "locus-shadow-01",
      fencingEpoch: 9,
      issuedAt: "2026-06-01T12:01:05Z",
      expiresAt: "2026-06-01T12:31:05Z",
      reason: "Upgraded primary reclaimed Prime sovereignty after encrypted delta sync",
      signatureB64: "demo-lease-signature",
    },
    mitosisRuns: [
      {
        runId: "mitosis-demo-001",
        fieldRootId: DEMO_FIELD_ROOT,
        stage: "primary_reclaimed",
        primaryLocusId: "locus-prime-01",
        shadowLocusId: "locus-shadow-01",
        activeSovereignLocusId: "locus-prime-01",
        startEpoch: 7,
        currentEpoch: 9,
        checkpointEnvelopeId: "env-noema-ckpt-001",
        deltaEnvelopeId: "env-noema-delta-002",
        droppedRequests: 0,
        handoverLatencyMs: 18,
        rolledBack: false,
        steps: [
          { stage: "preparing", timestamp: "2026-06-01T12:01:00Z", detail: "Snapshot cognitive frame and verify shadow host", fencingEpoch: 7, durationMs: 4 },
          { stage: "shadow_spawning", timestamp: "2026-06-01T12:01:00Z", detail: "Spawned standby shadow locus with attenuated lineage cert", fencingEpoch: 7, durationMs: 12 },
          { stage: "checkpoint_streaming", timestamp: "2026-06-01T12:01:01Z", detail: "Streamed relay-blind NSRP ChaCha20-Poly1305 checkpoint", fencingEpoch: 7, durationMs: 9 },
          { stage: "shadow_verifying", timestamp: "2026-06-01T12:01:01Z", detail: "Verified cognitive prefix hash and session state parity", fencingEpoch: 7, durationMs: 5 },
          { stage: "shadow_acting_prime", timestamp: "2026-06-01T12:01:02Z", detail: "Issued Fencing Epoch #8 lease to locus-shadow-01", fencingEpoch: 8, durationMs: 6 },
          { stage: "primary_upgrading", timestamp: "2026-06-01T12:01:03Z", detail: "Upgraded primary daemon while shadow served live traffic", fencingEpoch: 8, durationMs: 420 },
          { stage: "delta_sync_back", timestamp: "2026-06-01T12:01:04Z", detail: "Synced encrypted delta envelope back to upgraded primary", fencingEpoch: 8, durationMs: 7 },
          { stage: "primary_reclaimed", timestamp: "2026-06-01T12:01:05Z", detail: "Primary reclaimed sovereignty at Epoch #9 with 0 dropped requests", fencingEpoch: 9, durationMs: 5 },
        ],
        startedAt: "2026-06-01T12:01:00Z",
        updatedAt: "2026-06-01T12:01:05Z",
        summary: "Living Mitosis completed with 0 dropped requests across Epochs #7 → #8 → #9.",
      },
    ],
    totalParallelLoci: loci.length,
    maxLineageDepth: 2,
  };
}
