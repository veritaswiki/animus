/**
 * Cross-Language Golden Contract Verification Suite (TypeScript / JS vs Rust SSOT).
 *
 * Directly consumes all 5 authoritative vectors from repository root `contracts/golden/*.json`:
 * 1. `channel-specs.json`
 * 2. `genui-cards.json`
 * 3. `a2a-v1.json`
 * 4. `daemon-api.json`
 * 5. `approval-attestation-vector.json` (byte-exact RFC 8785 JCS + WebCrypto Ed25519 verification)
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";
import {
  A2A_ERROR_CODES,
  A2A_HEADER_EXTENSIONS,
  A2A_HEADER_VERSION,
  A2A_MEDIA_TYPE,
  A2A_METHODS,
  A2A_SPEC_RELEASE,
  A2A_WIRE_VERSION,
  AGENT_CARD_WELL_KNOWN_PATH,
  ALL_A2A_METHODS,
  ANIMUS_VERSION,
  EXTENSIONS,
  JSON_RPC_VERSION,
  validateMessage,
  validatePart,
  validateStreamResponse,
  type ApprovalAttestation,
  type ApprovalChallenge,
  type StreamResponse,
} from "../src/shared/a2a.ts";
import {
  DEFAULT_MAX_INLINE_HEIGHT_PX,
  FORBIDDEN_TIER2_HTML_TOKENS,
  MAX_TIER2_HTML_BYTES,
  TIER2_IFRAME_SANDBOX,
  TIER2_SRCDOC_CSP,
  buildSandboxedTier2Srcdoc,
  validateTier2Html,
  validateTier2Widget,
  type CardSchema,
  type Tier2Widget,
} from "../src/shared/genui.ts";
import {
  ACP_PROVIDER_KINDS,
  DEFAULT_ACP_CAPABILITIES,
  MESH_CONTROL_ACTIONS,
  normalizeMeshAgents,
  validateAiMemoryFrame,
  validateSelfPrApprovalReadiness,
  type AcpProviderCapabilities,
  type AcpProviderKind,
  type AiMemoryFrame,
  type CausalMemoryEdge,
  type HotReloadReport,
  type HotReloadRequest,
  type MemoryDecayReport,
  type MemoryDecayRequest,
  type MemoryGraphResponse,
  type MeshAgentsResponse,
  type MeshDispatchRequest,
  type MeshDispatchResponse,
  type MeshHostSummary,
  type MeshHostsResponse,
  type MeshSessionControlRequest,
  type SelfImproveRequest,
  type SelfImproveResponse,
  type SelfPrRun,
  type SkillIndexEntry,
} from "../src/shared/mesh.ts";
import {
  ANIMUS_CIPHER_PROTOCOL,
  ANIMUS_ENTITY_SPECIES,
  CAPABILITY_PRESETS,
  LOCUS_ROLES,
  MITOSIS_STAGES,
  NOEMA_AEAD_NONCE_BYTES,
  NOEMA_CIPHER_PROTOCOL,
  NOEMA_ENTITY_SPECIES,
  NOEMA_ENVELOPE_AAD_DOMAIN,
  NOEMA_HANDSHAKE_ACK_DOMAIN,
  NOEMA_HANDSHAKE_INIT_DOMAIN,
  NOEMA_LINEAGE_CERT_DOMAIN,
  NOEMA_SOVEREIGNTY_LEASE_DOMAIN,
  buildHandshakeAckSigningString,
  buildHandshakeInitSigningString,
  buildLineageCertSigningString,
  buildNoemaEnvelopeAadCanonical,
  buildSovereigntyLeaseSigningString,
  doesLeaseSupersede,
  isCapabilitySubset,
  isZeroDowntimeMitosis,
  validateLineageDelegation,
  validateLocusSpawnRequest,
  validateNoemaEnvelopeHeader,
  validateNoemaHandshakeAckHeader,
  validateNoemaHandshakeInitHeader,
  type LocusCapabilityMask,
  type LocusLineageCert,
  type LocusPromoteRequest,
  type LocusPromoteResponse,
  type LocusRetireRequest,
  type LocusRetireResponse,
  type LocusSpawnRequest,
  type LocusSpawnResponse,
  type MitosisUpgradeRequest,
  type MitosisUpgradeRun,
  type NoemaEnvelopeAck,
  type NoemaHandshakeAck,
  type NoemaHandshakeInit,
  type NoemaSealedEnvelope,
  type NoemaTopologyResponse,
  type SovereigntyLease,
} from "../src/shared/noema.ts";
import { extractApprovalChallenge } from "../../../archive/cf-relay-worker/src/worker/do/session/approval.ts";
import {
  APPROVAL_ATTESTATION_DOMAIN,
  HubSigner,
  base64Encode,
  base64UrlDecode,
  buildApprovalAttestationTranscript,
  canonicalizeJson,
  sha256Hex,
  utf8ToBytes,
  verifyApprovalAttestationWithPublicKey,
  verifyEd25519,
} from "../../../archive/cf-relay-worker/src/worker/security/crypto.ts";

const REPO_ROOT = resolve(import.meta.dirname, "../../..");
const GOLDEN_DIR = resolve(REPO_ROOT, "contracts/golden");

function loadGolden<T>(filename: string): T {
  return JSON.parse(readFileSync(resolve(GOLDEN_DIR, filename), "utf8")) as T;
}

test("Golden Contract [1/5]: channel-specs.json matches Web UI, Docs, Scripts & .env.example", () => {
  interface ChannelSpecGolden {
    schemaVersion: string;
    envVars: { channel: string; profileDir: string };
    channels: {
      dev: {
        http_port: number;
        http_bind_addr: string;
        macos_bundle_id: string;
        macos_app_name: string;
        systemd_service: string;
        launchd_plist: string;
        daemon_binary_name: string;
        app_data_dir: string;
      };
      stable: {
        http_port: number;
        http_bind_addr: string;
        macos_bundle_id: string;
        macos_app_name: string;
        systemd_service: string;
        launchd_plist: string;
        daemon_binary_name: string;
        app_data_dir: string;
      };
    };
  }

  const golden = loadGolden<ChannelSpecGolden>("channel-specs.json");
  assert.equal(golden.schemaVersion, "1.0");
  assert.equal(golden.channels.dev.http_port, 17421);
  assert.equal(golden.channels.stable.http_port, 17420);

  const envExample = readFileSync(resolve(REPO_ROOT, ".env.example"), "utf8");
  assert.ok(envExample.includes(golden.envVars.channel));
  assert.ok(envExample.includes(golden.envVars.profileDir));

  const indexHtml = readFileSync(resolve(REPO_ROOT, "web/app/public/index.html"), "utf8");
  assert.ok(indexHtml.includes(String(golden.channels.dev.http_port)));
  assert.ok(indexHtml.includes(String(golden.channels.stable.http_port)));

  const devScript = readFileSync(resolve(REPO_ROOT, "scripts/dev-ctyun.sh"), "utf8");
  assert.ok(devScript.includes(golden.channels.dev.http_bind_addr));
  assert.ok(devScript.includes(golden.channels.dev.systemd_service));
  assert.ok(devScript.includes(golden.channels.dev.app_data_dir));
  assert.ok(devScript.includes(golden.channels.dev.daemon_binary_name));

  const macosScript = readFileSync(resolve(REPO_ROOT, "scripts/install-stable-macos.sh"), "utf8");
  assert.ok(macosScript.includes(golden.channels.stable.macos_app_name));
  assert.ok(macosScript.includes(golden.channels.stable.macos_bundle_id));
  assert.ok(macosScript.includes(golden.channels.stable.daemon_binary_name));

  const docsPages = readFileSync(resolve(REPO_ROOT, "web/docs/src/pages.mjs"), "utf8");
  for (const ch of [golden.channels.dev, golden.channels.stable]) {
    assert.ok(docsPages.includes(ch.http_bind_addr));
    assert.ok(docsPages.includes(ch.macos_bundle_id));
    assert.ok(docsPages.includes(ch.systemd_service));
    assert.ok(docsPages.includes(ch.launchd_plist));
    assert.ok(docsPages.includes(ch.app_data_dir));
  }
});

test("Golden Contract [2/5]: genui-cards.json locks all 7 Tier 1 blocks, Tier 2 forbidden tokens & positive/negative cases", async () => {
  interface GenUiGolden {
    schemaVersion: string;
    cardSchemaAll7: CardSchema;
    genUiModes: string[];
    tier2Constraints: {
      defaultMaxInlineHeightPx: number;
      maxHtmlBytes: number;
      iframeSandbox: string;
      srcdocCsp: string;
      forbiddenPatterns: Array<{ token: string; reason: string }>;
    };
    tier2InvalidHtmlCases: Array<{ id: string; html: string; expectedToken: string }>;
    tier2InvalidWidgets: Tier2Widget[];
    tier2ValidWidgets: Tier2Widget[];
    uiArtifactRef: { ui_artifact_id: string; kind: string; summary: string; content_sha256: string };
  }

  const golden = loadGolden<GenUiGolden>("genui-cards.json");
  const sharedPolicy = await import(resolve(REPO_ROOT, "web/shared/genui-policy.js"));

  // Constants parity across Rust golden -> web/shared/genui-policy.js -> web/app/src/shared/genui.ts
  assert.equal(TIER2_IFRAME_SANDBOX, golden.tier2Constraints.iframeSandbox);
  assert.equal(sharedPolicy.TIER2_IFRAME_SANDBOX, golden.tier2Constraints.iframeSandbox);
  assert.equal(TIER2_SRCDOC_CSP, golden.tier2Constraints.srcdocCsp);
  assert.equal(sharedPolicy.TIER2_SRCDOC_CSP, golden.tier2Constraints.srcdocCsp);
  assert.equal(MAX_TIER2_HTML_BYTES, golden.tier2Constraints.maxHtmlBytes);
  assert.equal(DEFAULT_MAX_INLINE_HEIGHT_PX, golden.tier2Constraints.defaultMaxInlineHeightPx);

  assert.deepEqual(
    FORBIDDEN_TIER2_HTML_TOKENS.map(([token, reason]) => ({ token, reason })),
    golden.tier2Constraints.forbiddenPatterns,
  );

  // All 7 Tier 1 CardSchema blocks
  assert.equal(golden.cardSchemaAll7.blocks.length, 7);
  assert.deepEqual(
    golden.cardSchemaAll7.blocks.map((b) => b.type),
    ["summary", "kpi_row", "compare_table", "diff_approval", "dag_status", "code_block", "action_bar"],
  );

  // Negative HTML cases (all 5 forbidden tokens)
  for (const tc of golden.tier2InvalidHtmlCases) {
    const res = validateTier2Html(tc.html);
    assert.equal(res.ok, false, `Expected golden invalid HTML '${tc.id}' to be rejected`);
    const browserRes = sharedPolicy.validateTier2Html(tc.html);
    assert.equal(browserRes.ok, false, `Expected browser policy to reject '${tc.id}'`);
  }

  // Size limit enforcement (256 KiB cap)
  const oversized = `<p>${"x".repeat(golden.tier2Constraints.maxHtmlBytes + 1)}</p>`;
  assert.equal(validateTier2Html(oversized).ok, false);

  // Negative Tier 2 widgets
  for (const badWidget of golden.tier2InvalidWidgets) {
    assert.equal(
      validateTier2Widget(badWidget).ok,
      false,
      `Expected invalid widget '${badWidget.title}' to be rejected`,
    );
  }

  // Positive Tier 2 widgets
  for (const goodWidget of golden.tier2ValidWidgets) {
    assert.equal(
      validateTier2Widget(goodWidget).ok,
      true,
      `Expected valid widget '${goodWidget.title}' to pass`,
    );
    if (goodWidget.kind === "html_widget") {
      const srcdoc = buildSandboxedTier2Srcdoc(goodWidget.html, golden.uiArtifactRef.ui_artifact_id);
      assert.ok(srcdoc.includes(golden.tier2Constraints.srcdocCsp));
      assert.ok(srcdoc.includes(goodWidget.html));
    }
  }
});

test("Golden Contract [3/5]: a2a-v1.json locks all 11 methods, 16 error codes, Extension URIs, flat Parts & StreamResponses", () => {
  interface A2aGolden {
    constants: {
      agentCardWellKnownPath: string;
      wireVersion: string;
      specRelease: string;
      mediaType: string;
      headerVersion: string;
      headerExtensions: string;
      jsonRpcVersion: string;
      methods: Record<string, string>;
      errorCodes: Record<string, number>;
      extensions: {
        genuiV1: string;
        guardedApprovalV1: string;
        opsControlV1: string;
        bindingRelayWsV1: string;
      };
      mediaTypes: {
        card: string;
        uiTemplate: string;
        htmlWidgetRef: string;
        approvalChallenge: string;
        approvalDecision: string;
      };
    };
    agentCard: { version: string; defaultOutputModes: string[] };
    parts: Array<Record<string, unknown>>;
    sendMessageRequest: { message: Record<string, unknown> };
    streamResponses: StreamResponse[];
    approvalChallenge: ApprovalChallenge;
  }

  const golden = loadGolden<A2aGolden>("a2a-v1.json");
  const c = golden.constants;

  assert.equal(AGENT_CARD_WELL_KNOWN_PATH, c.agentCardWellKnownPath);
  assert.equal(A2A_WIRE_VERSION, c.wireVersion);
  assert.equal(A2A_SPEC_RELEASE, c.specRelease);
  assert.equal(A2A_MEDIA_TYPE, c.mediaType);
  assert.equal(A2A_HEADER_VERSION, c.headerVersion);
  assert.equal(A2A_HEADER_EXTENSIONS, c.headerExtensions);
  assert.equal(JSON_RPC_VERSION, c.jsonRpcVersion);
  assert.equal(golden.agentCard.version, ANIMUS_VERSION);

  // All 11 PascalCase methods
  assert.equal(ALL_A2A_METHODS.size, 11);
  assert.deepEqual(
    Object.values(A2A_METHODS).sort(),
    Object.values(c.methods).sort(),
  );

  // All 16 error codes
  assert.deepEqual(
    {
      jsonParseError: A2A_ERROR_CODES.JSON_PARSE_ERROR,
      invalidRequest: A2A_ERROR_CODES.INVALID_REQUEST,
      methodNotFound: A2A_ERROR_CODES.METHOD_NOT_FOUND,
      invalidParams: A2A_ERROR_CODES.INVALID_PARAMS,
      internalError: A2A_ERROR_CODES.INTERNAL_ERROR,
      taskNotFound: A2A_ERROR_CODES.TASK_NOT_FOUND,
      taskNotCancelable: A2A_ERROR_CODES.TASK_NOT_CANCELABLE,
      pushNotificationNotSupported: A2A_ERROR_CODES.PUSH_NOTIFICATION_NOT_SUPPORTED,
      unsupportedOperation: A2A_ERROR_CODES.UNSUPPORTED_OPERATION,
      contentTypeNotSupported: A2A_ERROR_CODES.CONTENT_TYPE_NOT_SUPPORTED,
      invalidAgentResponse: A2A_ERROR_CODES.INVALID_AGENT_RESPONSE,
      extendedAgentCardNotConfigured: A2A_ERROR_CODES.EXTENDED_AGENT_CARD_NOT_CONFIGURED,
      extensionSupportRequired: A2A_ERROR_CODES.EXTENSION_SUPPORT_REQUIRED,
      versionNotSupported: A2A_ERROR_CODES.VERSION_NOT_SUPPORTED,
      harnessOffline: A2A_ERROR_CODES.HARNESS_OFFLINE,
      approvalRequired: A2A_ERROR_CODES.APPROVAL_REQUIRED,
    },
    c.errorCodes,
  );

  // All 4 Extension URIs + all 5 MediaTypes including MEDIA_TYPE_APPROVAL_DECISION
  assert.equal(EXTENSIONS.GENUI_V1, c.extensions.genuiV1);
  assert.equal(EXTENSIONS.GUARDED_APPROVAL_V1, c.extensions.guardedApprovalV1);
  assert.equal(EXTENSIONS.OPS_CONTROL_V1, c.extensions.opsControlV1);
  assert.equal(EXTENSIONS.BINDING_RELAY_WS_V1, c.extensions.bindingRelayWsV1);
  assert.equal(EXTENSIONS.MEDIA_TYPE_CARD, c.mediaTypes.card);
  assert.equal(EXTENSIONS.MEDIA_TYPE_UI_TEMPLATE, c.mediaTypes.uiTemplate);
  assert.equal(EXTENSIONS.MEDIA_TYPE_HTML_WIDGET_REF, c.mediaTypes.htmlWidgetRef);
  assert.equal(EXTENSIONS.MEDIA_TYPE_APPROVAL_CHALLENGE, c.mediaTypes.approvalChallenge);
  assert.equal(EXTENSIONS.MEDIA_TYPE_APPROVAL_DECISION, c.mediaTypes.approvalDecision);
  assert.ok(golden.agentCard.defaultOutputModes.includes(EXTENSIONS.MEDIA_TYPE_APPROVAL_DECISION));

  // All 4 flat Parts (zero `kind`)
  assert.equal(golden.parts.length, 4);
  for (const part of golden.parts) {
    assert.equal("kind" in part, false);
    assert.equal(validatePart(part), null);
  }

  // SendMessage request message
  assert.equal(validateMessage(golden.sendMessageRequest.message), null);

  // All 4 StreamResponse variants
  assert.equal(golden.streamResponses.length, 4);
  for (const sr of golden.streamResponses) {
    assert.equal(validateStreamResponse(sr), null);
  }

  // ApprovalChallenge extraction
  const challengeFrame: StreamResponse = {
    statusUpdate: {
      taskId: golden.approvalChallenge.taskId,
      contextId: "ctx-golden-001",
      status: {
        state: "TASK_STATE_INPUT_REQUIRED",
        message: {
          messageId: "m-golden-challenge",
          role: "ROLE_AGENT",
          parts: [
            {
              data: golden.approvalChallenge,
              mediaType: EXTENSIONS.MEDIA_TYPE_APPROVAL_CHALLENGE,
            },
          ],
        },
      },
    },
  };
  const extracted = extractApprovalChallenge(challengeFrame);
  assert.deepEqual(extracted, golden.approvalChallenge);
});

test("Golden Contract [4/5]: daemon-api.json locks versions, widgetActionRequest, streamEvents & attestation parity", async () => {
  interface DaemonApiGolden {
    healthResponse: { version: string; channel: string; bindAddr: string };
    opsStatusResponse: { daemonVersion: string; channel: string; bindAddr: string };
    approvalDecideRequest: {
      decision: string;
      diffSha256: string;
      nonce: string;
      attestation: ApprovalAttestation;
    };
    widgetActionRequest: { actionId: string; payload: Record<string, unknown> };
    widgetActionResponse: { accepted: boolean; artifactId: string };
    streamEvents: Array<Record<string, unknown>>;
  }

  const golden = loadGolden<DaemonApiGolden>("daemon-api.json");
  const attVector = loadGolden<{ publicKeyB64Url: string; keyId: string }>(
    "approval-attestation-vector.json",
  );

  assert.equal(golden.healthResponse.version, ANIMUS_VERSION);
  assert.equal(golden.opsStatusResponse.daemonVersion, ANIMUS_VERSION);
  assert.equal(typeof golden.widgetActionRequest.actionId, "string");
  assert.equal(typeof golden.widgetActionRequest.payload, "object");
  assert.equal(golden.streamEvents.length, 12);

  // Embedded GenUI widget event passes shared Tier 2 validator
  const widgetEv = golden.streamEvents.find((e) => e.event === "gen_ui_widget") as
    | { widget: Tier2Widget }
    | undefined;
  assert.ok(widgetEv);
  assert.equal(validateTier2Widget(widgetEv.widget).ok, true);

  // Approval attestation inside daemon-api.json verifies against Rust Ed25519 golden public key
  const verified = await verifyApprovalAttestationWithPublicKey(
    golden.approvalDecideRequest.attestation,
    base64UrlDecode(attVector.publicKeyB64Url),
    attVector.keyId,
  );
  assert.equal(verified, true);
});

test("Golden Contract [5/5]: approval-attestation-vector.json byte-exact RFC 8785 JCS + WebCrypto Ed25519 parity with Rust", async () => {
  interface AttestationVector {
    alg: string;
    domain: string;
    keyId: string;
    testSeedB64Url: string;
    publicKeyB64Url: string;
    diffContent: string;
    diffSha256: string;
    canonicalJcsPayload: string;
    signingInputUtf8: string;
    signingInputSha256Hex: string;
    signatureB64Url: string;
    attestation: ApprovalAttestation;
    jcsEdgeCases: Array<{ id: string; input: unknown; expectedJcs: string }>;
  }

  const vec = loadGolden<AttestationVector>("approval-attestation-vector.json");

  // 1. All RFC 8785 JCS edge cases (nested sort, -0 -> 0, UTF-16 code unit ordering)
  for (const edge of vec.jcsEdgeCases) {
    assert.equal(
      canonicalizeJson(edge.input),
      edge.expectedJcs,
      `JCS edge case '${edge.id}' diverged from Rust`,
    );
  }

  // 2. Domain prefix, diff SHA-256, JCS canonical payload, and .000Z signing transcript
  assert.equal(vec.alg, "EdDSA");
  assert.equal(APPROVAL_ATTESTATION_DOMAIN, vec.domain);
  assert.equal(await sha256Hex(vec.diffContent), vec.diffSha256);
  assert.equal(canonicalizeJson(vec.attestation.payload), vec.canonicalJcsPayload);
  assert.equal(buildApprovalAttestationTranscript(vec.attestation.payload), vec.signingInputUtf8);
  assert.equal(await sha256Hex(vec.signingInputUtf8), vec.signingInputSha256Hex);
  assert.match(vec.attestation.payload.issuedAt, /\.000Z$/);
  assert.match(vec.attestation.payload.expiresAt, /\.000Z$/);

  // 3. Verify Rust-generated Ed25519 signature using WebCrypto
  const pubKeyRaw = base64UrlDecode(vec.publicKeyB64Url);
  assert.equal(pubKeyRaw.byteLength, 32);
  assert.equal(
    await verifyApprovalAttestationWithPublicKey(vec.attestation, pubKeyRaw, vec.keyId),
    true,
  );

  // 4. Deterministic byte-for-byte re-signing using RFC 8410 Ed25519 PKCS#8 DER wrapper around raw 32B test seed
  const seedRaw = base64UrlDecode(vec.testSeedB64Url);
  assert.equal(seedRaw.byteLength, 32);
  const ED25519_PKCS8_PREFIX = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
  ]);
  const pkcs8Der = new Uint8Array(ED25519_PKCS8_PREFIX.length + seedRaw.length);
  pkcs8Der.set(ED25519_PKCS8_PREFIX, 0);
  pkcs8Der.set(seedRaw, ED25519_PKCS8_PREFIX.length);

  const signer = await HubSigner.fromPkcs8Base64(base64Encode(pkcs8Der), vec.keyId);
  assert.equal(signer.getPublicKeyInfo().alg, "EdDSA");
  assert.equal(signer.getPublicKeyInfo().hubPubKeyB64, vec.publicKeyB64Url);

  const reSigned = await signer.signApprovalAttestation(vec.attestation.payload);
  assert.equal(reSigned.alg, "EdDSA");
  assert.equal(reSigned.keyId, vec.keyId);
  assert.equal(
    reSigned.signature,
    vec.signatureB64Url,
    "TS WebCrypto Ed25519 signature MUST match Rust ed25519-dalek byte-for-byte!",
  );
  assert.equal(await signer.verifyApprovalAttestation(vec.attestation), true);

  // 5. Negative tamper checks (wrong alg, tampered decision, wrong keyId)
  assert.equal(
    await verifyApprovalAttestationWithPublicKey(
      { ...vec.attestation, alg: "ES256" },
      pubKeyRaw,
      vec.keyId,
    ),
    false,
  );
  assert.equal(
    await verifyApprovalAttestationWithPublicKey(
      {
        ...vec.attestation,
        payload: { ...vec.attestation.payload, decision: "reject" },
      },
      pubKeyRaw,
      vec.keyId,
    ),
    false,
  );
  assert.equal(
    await verifyApprovalAttestationWithPublicKey(vec.attestation, pubKeyRaw, "wrong-kid"),
    false,
  );
});

test("Golden Contract [6/6]: v02-mesh-memory-evolve.json locks Multi-ACP Mesh, AI Memory Frame, Causal Graph, Self-PR 4-Layer Gates & Hot-Reload", () => {
  interface V02Golden {
    schemaVersion: string;
    sourceOfTruth: string;
    acpProviders: Array<{
      provider: AcpProviderKind;
      wireName: string;
      forbidCustomAgentFlag: boolean;
      defaultCapabilities: AcpProviderCapabilities;
    }>;
    meshControlActions: string[];
    meshAgentsResponse: MeshAgentsResponse;
    meshHostSummary: MeshHostSummary;
    meshHostsResponse: MeshHostsResponse;
    meshDispatchRequest: MeshDispatchRequest;
    meshDispatchResponse: MeshDispatchResponse;
    meshSessionControlRequest: MeshSessionControlRequest;
    aiMemoryFrame: AiMemoryFrame;
    aiMemoryFrameInvalidCases: AiMemoryFrame[];
    causalMemoryEdge: CausalMemoryEdge;
    skillIndexEntry: SkillIndexEntry;
    memoryGraphResponse: MemoryGraphResponse;
    memoryDecayRequest: MemoryDecayRequest;
    memoryDecayReport: MemoryDecayReport;
    selfImproveRequest: SelfImproveRequest;
    selfImproveResponse: SelfImproveResponse;
    selfPrRun: SelfPrRun;
    selfPrRunInvalidCases: SelfPrRun[];
    hotReloadRequest: HotReloadRequest;
    hotReloadReport: HotReloadReport;
  }

  const golden = loadGolden<V02Golden>("v02-mesh-memory-evolve.json");
  assert.equal(golden.schemaVersion, "1.0");
  assert.ok(golden.sourceOfTruth.includes("animus-protocol"));

  // 1. All 6 ACP Providers & exact capability matrices (Antigravity forbids --agent, Codex forkSession=false)
  assert.deepEqual(
    golden.acpProviders.map((p) => p.provider),
    [...ACP_PROVIDER_KINDS],
  );
  for (const p of golden.acpProviders) {
    assert.equal(p.wireName, p.provider);
    assert.deepEqual(p.defaultCapabilities, DEFAULT_ACP_CAPABILITIES[p.provider]);
    assert.equal(
      p.forbidCustomAgentFlag,
      DEFAULT_ACP_CAPABILITIES[p.provider].forbidCustomAgentFlag,
    );
  }
  assert.equal(DEFAULT_ACP_CAPABILITIES.antigravity.forbidCustomAgentFlag, true);
  assert.equal(DEFAULT_ACP_CAPABILITIES.codex.forkSession, false);

  // 2. All 6 Mesh control actions
  assert.deepEqual(golden.meshControlActions, [...MESH_CONTROL_ACTIONS]);

  // 3. Mesh Hosts, Agents & Dispatch structures + normalization parity
  assert.equal(golden.meshHostSummary.version, ANIMUS_VERSION);
  assert.equal(golden.meshHostsResponse.onlineHosts, 1);
  assert.equal(golden.meshHostsResponse.totalAgents, golden.meshAgentsResponse.agents.length);
  const normalizedAgents = normalizeMeshAgents(
    golden.meshAgentsResponse.hostId,
    golden.meshAgentsResponse.agents,
  );
  assert.deepEqual(normalizedAgents, golden.meshAgentsResponse.agents);
  assert.equal(golden.meshDispatchRequest.action, "prompt");
  assert.equal(golden.meshDispatchResponse.status, "completed");
  assert.equal(golden.meshDispatchResponse.genuiCards.length, 1);
  assert.equal(golden.meshDispatchResponse.genuiCards[0]?.schema_version, "1.0");
  assert.equal(typeof golden.meshSessionControlRequest.prompt, "string");

  // 4. AI Memory Frame invariants (budget <= 3072B + KV-cache stable prefix ordering)
  assert.equal(validateAiMemoryFrame(golden.aiMemoryFrame).ok, true);
  assert.equal(golden.aiMemoryFrameInvalidCases.length, 2);
  for (const invalidFrame of golden.aiMemoryFrameInvalidCases) {
    assert.equal(
      validateAiMemoryFrame(invalidFrame).ok,
      false,
      `Expected invalid AiMemoryFrame '${invalidFrame.frameId}' to be rejected`,
    );
  }

  // 5. Causal Memory Graph, Progressive Skill Index & Utility Decay contracts
  assert.equal(golden.causalMemoryEdge.attributionVerdict, "attributed");
  assert.equal(golden.memoryGraphResponse.totalEdges, golden.memoryGraphResponse.edges.length);
  assert.equal(golden.skillIndexEntry.tierLoaded, 1);
  assert.ok(golden.skillIndexEntry.l2Uri?.includes("example.com"));
  assert.equal(golden.memoryDecayRequest.halfLifeDays, 14.0);
  assert.equal(golden.memoryDecayReport.dryRun, true);

  // 6. Self-PR 4-Layer Verification Gate & Causal Attribution invariants
  assert.equal(validateSelfPrApprovalReadiness(golden.selfPrRun).ok, true);
  assert.equal(golden.selfImproveResponse.runs.length, 1);
  assert.equal(validateSelfPrApprovalReadiness(golden.selfImproveResponse.runs[0]!).ok, true);
  assert.equal(golden.selfPrRunInvalidCases.length, 3);
  for (const badRun of golden.selfPrRunInvalidCases) {
    assert.equal(
      validateSelfPrApprovalReadiness(badRun).ok,
      false,
      `Expected invalid SelfPrRun '${badRun.runId}' to be rejected`,
    );
  }

  // 7. Zero-downtime Hot Reload request/report contract
  assert.equal(golden.hotReloadRequest.reloadConfig, true);
  assert.equal(golden.hotReloadReport.agentCardRebuilt, true);
  assert.deepEqual(golden.hotReloadReport.reloadedComponents, ["config", "harness", "memory"]);
});

test("Golden Contract [7/7]: v03-noema-field-cipher.json locks Polycentric NOEMA Field, Living Mitosis & Relay-Blind NOEMA-CIPHER v1 parity", async () => {
  interface V03NoemaGolden {
    schemaVersion: string;
    sourceOfTruth: string;
    warning: string;
    constants: {
      cipherProtocol: string;
      entitySpecies: string;
      lineageCertDomain: string;
      handshakeInitDomain: string;
      handshakeAckDomain: string;
      sovereigntyLeaseDomain: string;
      envelopeAadDomain: string;
      aeadNonceBytes: number;
    };
    locusRoles: string[];
    mitosisStages: string[];
    capabilityPresets: {
      sovereignFull: LocusCapabilityMask;
      shadowStandby: LocusCapabilityMask;
    };
    lineageCertChain: LocusLineageCert[];
    invalidLineageEscalationCert: LocusLineageCert;
    handshakeInit: NoemaHandshakeInit;
    handshakeAck: NoemaHandshakeAck;
    sealedEnvelope: NoemaSealedEnvelope;
    sealedEnvelopeAadCanonical: string;
    invalidSealedEnvelopes: NoemaSealedEnvelope[];
    envelopeAck: NoemaEnvelopeAck;
    sovereigntyLeases: {
      shadowActing: SovereigntyLease;
      primaryReclaimed: SovereigntyLease;
    };
    mitosisUpgradeRequest: MitosisUpgradeRequest;
    mitosisUpgradeRun: MitosisUpgradeRun;
    mitosisRollbackRun: MitosisUpgradeRun;
    invalidMitosisRuns: MitosisUpgradeRun[];
    locusSpawnRequest: LocusSpawnRequest;
    locusSpawnResponse: LocusSpawnResponse;
    locusPromoteRequest: LocusPromoteRequest;
    locusPromoteResponse: LocusPromoteResponse;
    locusRetireRequest: LocusRetireRequest;
    locusRetireResponse: LocusRetireResponse;
    noemaTopologyResponse: NoemaTopologyResponse;
  }

  const golden = loadGolden<V03NoemaGolden>("v03-noema-field-cipher.json");
  assert.equal(golden.schemaVersion, "1.0");
  assert.ok(golden.warning.includes("TEST_VECTOR_ONLY"));
  assert.ok(golden.sourceOfTruth.includes("noema.rs"));

  // 1. Constants, 7 LocusRoles, 10 MitosisStages & Capability Presets
  assert.equal(ANIMUS_CIPHER_PROTOCOL, NOEMA_CIPHER_PROTOCOL);
  assert.equal(ANIMUS_CIPHER_PROTOCOL, golden.constants.cipherProtocol);
  assert.equal(ANIMUS_ENTITY_SPECIES, "Animus");
  assert.equal(NOEMA_ENTITY_SPECIES, ANIMUS_ENTITY_SPECIES);
  assert.equal(ANIMUS_ENTITY_SPECIES, golden.constants.entitySpecies);
  assert.equal(NOEMA_LINEAGE_CERT_DOMAIN, golden.constants.lineageCertDomain);
  assert.equal(NOEMA_HANDSHAKE_INIT_DOMAIN, golden.constants.handshakeInitDomain);
  assert.equal(NOEMA_HANDSHAKE_ACK_DOMAIN, golden.constants.handshakeAckDomain);
  assert.equal(NOEMA_SOVEREIGNTY_LEASE_DOMAIN, golden.constants.sovereigntyLeaseDomain);
  assert.equal(NOEMA_ENVELOPE_AAD_DOMAIN, golden.constants.envelopeAadDomain);
  assert.equal(NOEMA_AEAD_NONCE_BYTES, golden.constants.aeadNonceBytes);
  assert.deepEqual([...LOCUS_ROLES], golden.locusRoles);
  assert.deepEqual([...MITOSIS_STAGES], golden.mitosisStages);
  assert.deepEqual(CAPABILITY_PRESETS.sovereignFull, golden.capabilityPresets.sovereignFull);
  assert.deepEqual(CAPABILITY_PRESETS.shadowStandby, golden.capabilityPresets.shadowStandby);

  // 2. Monotonic capability attenuation & Ed25519 lineage cert signatures (cross-language parity!)
  const [rootCert, shadowCert, forkCert] = golden.lineageCertChain;
  assert.ok(rootCert && shadowCert && forkCert);
  assert.equal(isCapabilitySubset(shadowCert.capabilities, rootCert.capabilities), true);
  assert.equal(isCapabilitySubset(forkCert.capabilities, rootCert.capabilities), true);
  assert.equal(isCapabilitySubset(rootCert.capabilities, shadowCert.capabilities), false);
  assert.equal(validateLineageDelegation(shadowCert, rootCert).ok, true);
  assert.equal(validateLineageDelegation(forkCert, rootCert).ok, true);

  // Privilege escalation cert MUST be rejected
  assert.equal(
    isCapabilitySubset(golden.invalidLineageEscalationCert.capabilities, shadowCert.capabilities),
    false,
  );
  assert.equal(
    validateLineageDelegation(golden.invalidLineageEscalationCert, shadowCert).ok,
    false,
  );

  // Verify Rust-generated Ed25519 signatures on all 3 lineage certs using WebCrypto
  const rootPk = base64UrlDecode(rootCert.ed25519PublicKeyB64);
  const shadowPk = base64UrlDecode(shadowCert.ed25519PublicKeyB64);
  for (const cert of golden.lineageCertChain) {
    assert.equal(
      await verifyEd25519(
        rootPk,
        base64UrlDecode(cert.issuerSignatureB64),
        utf8ToBytes(buildLineageCertSigningString(cert)),
      ),
      true,
      `WebCrypto Ed25519 MUST verify Rust lineage cert '${cert.certId}'`,
    );
  }

  // 3. NSRP Mutual Handshake Init & Ack header validation + WebCrypto Ed25519 signatures
  assert.equal(validateNoemaHandshakeInitHeader(golden.handshakeInit).ok, true);
  assert.equal(validateNoemaHandshakeAckHeader(golden.handshakeAck).ok, true);
  assert.equal(
    await verifyEd25519(
      rootPk,
      base64UrlDecode(golden.handshakeInit.signatureB64),
      utf8ToBytes(buildHandshakeInitSigningString(golden.handshakeInit)),
    ),
    true,
  );
  assert.equal(
    await verifyEd25519(
      shadowPk,
      base64UrlDecode(golden.handshakeAck.signatureB64),
      utf8ToBytes(buildHandshakeAckSigningString(golden.handshakeAck)),
    ),
    true,
  );

  // 4. Relay-Blind NoemaSealedEnvelope header, byte-exact AAD canonical & SHA-256 parity + negative cases
  assert.equal(validateNoemaEnvelopeHeader(golden.sealedEnvelope).ok, true);
  const aadCanonical = buildNoemaEnvelopeAadCanonical(golden.sealedEnvelope);
  assert.equal(aadCanonical, golden.sealedEnvelopeAadCanonical);
  assert.equal(await sha256Hex(aadCanonical), golden.sealedEnvelope.aadDigestHex);
  assert.equal(golden.envelopeAck.accepted, true);
  assert.equal(golden.envelopeAck.relayBlind, true);

  assert.equal(golden.invalidSealedEnvelopes.length, 3);
  for (const badEnv of golden.invalidSealedEnvelopes) {
    assert.equal(
      validateNoemaEnvelopeHeader(badEnv).ok,
      false,
      `Invalid NoemaSealedEnvelope '${badEnv.envelopeId}' MUST be rejected`,
    );
  }

  // 5. Monotonic SovereigntyLease supersession & Ed25519 verification
  const { shadowActing, primaryReclaimed } = golden.sovereigntyLeases;
  assert.equal(doesLeaseSupersede(primaryReclaimed, shadowActing), true);
  assert.equal(doesLeaseSupersede(shadowActing, primaryReclaimed), false);
  assert.equal(
    await verifyEd25519(
      rootPk,
      base64UrlDecode(shadowActing.signatureB64),
      utf8ToBytes(buildSovereigntyLeaseSigningString(shadowActing)),
    ),
    true,
  );
  assert.equal(
    await verifyEd25519(
      shadowPk,
      base64UrlDecode(primaryReclaimed.signatureB64),
      utf8ToBytes(buildSovereigntyLeaseSigningString(primaryReclaimed)),
    ),
    true,
  );

  // 6. Living Mitosis zero-downtime invariants (positive reclaimed, positive rollback, negative dropped/aborted)
  assert.equal(isZeroDowntimeMitosis(golden.mitosisUpgradeRun), true);
  assert.equal(golden.mitosisUpgradeRun.steps.length, 8);
  assert.equal(isZeroDowntimeMitosis(golden.mitosisRollbackRun), true);
  assert.equal(golden.mitosisRollbackRun.rolledBack, true);
  assert.equal(golden.invalidMitosisRuns.length, 2);
  for (const badRun of golden.invalidMitosisRuns) {
    assert.equal(
      isZeroDowntimeMitosis(badRun),
      false,
      `Invalid MitosisUpgradeRun '${badRun.runId}' MUST fail isZeroDowntimeMitosis`,
    );
  }

  // 7. Spawn / Promote / Retire / Topology API parity
  assert.equal(validateLocusSpawnRequest(golden.locusSpawnRequest).ok, true);
  assert.equal(golden.locusSpawnRequest.count, 16);
  assert.equal(validateLocusSpawnRequest({ count: 0 }).ok, false);
  assert.equal(golden.locusSpawnResponse.totalActiveLoci, 3);
  assert.equal(golden.locusPromoteRequest.drainPreviousPrime, true);
  assert.equal(golden.locusPromoteResponse.lease.fencingEpoch, 9);
  assert.equal(golden.locusRetireRequest.drainActiveSessions, true);
  assert.equal(golden.locusRetireResponse.retired.role, "retired");
  assert.equal(golden.noemaTopologyResponse.entityName, ANIMUS_ENTITY_SPECIES);
  assert.equal(golden.noemaTopologyResponse.entityName, "Animus");
  assert.equal(golden.noemaTopologyResponse.protocol, ANIMUS_CIPHER_PROTOCOL);
  assert.equal(golden.noemaTopologyResponse.totalParallelLoci, 3);
  assert.equal(golden.noemaTopologyResponse.loci.length, 3);
});
