/**
 * Animus v0.2.0 Multi-ACP Agent Mesh, AI Cognitive Memory Fabric,
 * Autonomous Self-PR & Zero-Downtime Hot-Reload wire contracts.
 *
 * Strictly mirrors `contracts/golden/v02-mesh-memory-evolve.json`,
 * `contracts/schemas/v02-mesh-memory-evolve.schema.json`, and
 * `contracts/openapi/animus-daemon.openapi.yaml`.
 */

import type { Channel } from "./a2a.ts";
import type { CardSchema } from "./genui.ts";

export const MESH_EXTENSIONS = {
  MESH_CONTROL_V1: "https://animus.wiki/extensions/mesh-control/v1",
  HOT_RELOAD_V1: "https://animus.wiki/extensions/hot-reload/v1",
  MEDIA_TYPE_MESH_DISPATCH: "application/vnd.animus.mesh-dispatch+json",
  MEDIA_TYPE_HOT_RELOAD: "application/vnd.animus.hot-reload+json",
} as const;

export const ACP_PROVIDER_KINDS = [
  "antigravity",
  "claude-code",
  "codex",
  "pi",
  "opencode",
  "openai-compat",
  "custom",
] as const;

export type AcpProviderKind = (typeof ACP_PROVIDER_KINDS)[number];

export const MESH_AGENT_STATUSES = ["ready", "busy", "offline", "degraded"] as const;
export type MeshAgentStatus = (typeof MESH_AGENT_STATUSES)[number];

export const MESH_TRANSPORT_KINDS = ["local", "relay_ws", "direct_a2a"] as const;
export type MeshTransportKind = (typeof MESH_TRANSPORT_KINDS)[number];

export const MESH_CONTROL_ACTIONS = [
  "prompt",
  "steer",
  "interrupt",
  "fork",
  "attach",
  "cancel",
] as const;
export type MeshControlAction = (typeof MESH_CONTROL_ACTIONS)[number];

export const MESH_DISPATCH_STATUSES = [
  "accepted",
  "running",
  "completed",
  "failed",
  "rejected",
] as const;
export type MeshDispatchStatus = (typeof MESH_DISPATCH_STATUSES)[number];

export const MEMORY_SLOT_KINDS = [
  "identity_invariant",
  "active_goal",
  "causal_rule",
  "skill_pointer",
  "recent_outcome",
  "federated_recall",
] as const;
export type MemorySlotKind = (typeof MEMORY_SLOT_KINDS)[number];

export const ATTRIBUTION_VERDICTS = ["attributed", "confounded", "no_entry"] as const;
export type AttributionVerdict = (typeof ATTRIBUTION_VERDICTS)[number];

export const REQUIRED_VERIFICATION_LAYERS = [
  "privacy_scan",
  "arch_check",
  "unit_and_contract_tests",
  "shadow_replay",
] as const;
export type VerificationLayerKind = (typeof REQUIRED_VERIFICATION_LAYERS)[number];

export const SELF_PR_STAGES = [
  "diagnosing",
  "worktree_created",
  "patching",
  "verifying",
  "pr_opened",
  "awaiting_approval",
  "hot_reloaded",
  "auto_reverted",
  "rejected",
  "dry_run_complete",
] as const;
export type SelfPrStage = (typeof SELF_PR_STAGES)[number];

export interface AcpProviderCapabilities {
  streaming: boolean;
  mcpHttp: boolean;
  jsonSchemaOutput: boolean;
  interactiveSteer: boolean;
  forkSession: boolean;
  forbidCustomAgentFlag: boolean;
}

export interface MeshAgentDescriptor {
  agentId: string;
  hostId: string;
  provider: AcpProviderKind;
  displayName: string;
  version: string;
  available: boolean;
  status: MeshAgentStatus;
  activeSessions: number;
  capabilities: AcpProviderCapabilities;
  tags: string[];
}

export interface MeshHostSummary {
  hostId: string;
  hostname: string;
  os: string;
  arch: string;
  channel: Channel;
  version: string;
  online: boolean;
  transport: MeshTransportKind;
  endpointUrl?: string;
  lastSeenAt: string;
  agents: MeshAgentDescriptor[];
  activeSessionCount: number;
}

export interface MeshHostsResponse {
  localHostId: string;
  hosts: MeshHostSummary[];
  totalAgents: number;
  onlineHosts: number;
}

export interface MeshAgentsResponse {
  hostId: string;
  agents: MeshAgentDescriptor[];
}

export interface MeshDispatchRequest {
  targetHostId: string;
  targetProvider?: AcpProviderKind;
  targetAgentId?: string;
  sessionId?: string;
  action?: MeshControlAction;
  prompt?: string;
  cwd?: string;
  metadata?: Record<string, unknown>;
}

export interface MeshSessionControlRequest {
  targetProvider?: AcpProviderKind;
  targetAgentId?: string;
  prompt?: string;
  cwd?: string;
  metadata?: Record<string, unknown>;
}

export interface MeshDispatchResponse {
  dispatchId: string;
  hostId: string;
  agentId: string;
  provider: AcpProviderKind;
  sessionId: string;
  taskId?: string;
  status: MeshDispatchStatus;
  reply?: string;
  genuiCards: CardSchema[];
  error?: string;
  latencyMs: number;
}

export interface HotReloadRequest {
  reason?: string;
  reloadConfig?: boolean;
  reloadHarness?: boolean;
  reloadMemory?: boolean;
}

export interface HotReloadReport {
  reloadId: string;
  reloadedAt: string;
  generation: number;
  reloadedComponents: string[];
  activeGeneCount: number;
  activeRuleCount: number;
  agentCardRebuilt: boolean;
  warnings: string[];
}

export interface AttentionFrameSlot {
  slotId: string;
  kind: MemorySlotKind;
  priority: number;
  utilityScore: number;
  byteLen: number;
  stablePrefix: boolean;
  content: string;
  sourceRef?: string;
}

export interface AiMemoryFrame {
  frameId: string;
  compiledAt: string;
  maxBytes: number;
  usedBytes: number;
  prefixHash: string;
  slots: AttentionFrameSlot[];
  evictedCount: number;
}

export interface CausalMemoryEdge {
  edgeId: string;
  symptom: string;
  rootCause: string;
  invariant: string;
  verification: string;
  blastRadius: string;
  utilityScore: number;
  surpriseWeight: number;
  preventedFailures: number;
  hitCount: number;
  createdAt: string;
  lastUsedAt: string;
  attributionVerdict: AttributionVerdict;
  promotedToFederated: boolean;
}

export interface SkillIndexEntry {
  skillId: string;
  name: string;
  l0Summary: string;
  triggers: string[];
  l1Outline?: string;
  l2Uri?: string;
  tierLoaded: number;
  usageCount: number;
}

export interface MemoryGraphResponse {
  edges: CausalMemoryEdge[];
  skills: SkillIndexEntry[];
  totalEdges: number;
  federatedEdges: number;
  avgUtility: number;
}

export interface MemoryDecayRequest {
  halfLifeDays?: number;
  pruneThreshold?: number;
  dryRun?: boolean;
}

export interface MemoryDecayReport {
  evaluatedEdges: number;
  decayedEdges: number;
  prunedEdges: number;
  preservedInvariants: number;
  avgUtilityBefore: number;
  avgUtilityAfter: number;
  dryRun: boolean;
}

export interface SelfCritiqueDefect {
  defectId: string;
  source:
    | "transcript_failure"
    | "revert_telemetry"
    | "impossible_log"
    | "arch_gate_violation"
    | "latency_regression"
    | "manual_audit";
  severity: "p0" | "p1" | "p2" | "p3";
  title: string;
  description: string;
  fileHint?: string;
  lineHint?: number;
  evidenceHash: string;
  definitionOfDone: string;
  recurrenceCount: number;
  score: number;
}

export interface VerificationLayerResult {
  layer: VerificationLayerKind;
  passed: boolean;
  durationMs: number;
  summary: string;
}

export interface SelfImproveRequest {
  dryRun?: boolean;
  autoOpenPr?: boolean;
  provider?: AcpProviderKind;
  maxDefects?: number;
  targetDefectId?: string;
}

export interface SelfPrRun {
  runId: string;
  createdAt: string;
  updatedAt: string;
  stage: SelfPrStage;
  dryRun: boolean;
  provider: AcpProviderKind;
  defect: SelfCritiqueDefect;
  worktreeBranch?: string;
  diffSha256?: string;
  attributionVerdict: AttributionVerdict;
  verificationLayers: VerificationLayerResult[];
  prUrl?: string;
  prNumber?: number;
  killDate?: string;
  revertRateBefore: number;
  revertRateAfter?: number;
  approvalChallengeId?: string;
  summary: string;
}

export interface SelfImproveResponse {
  runs: SelfPrRun[];
  diagnosedDefects: number;
  dryRun: boolean;
}

export const DEFAULT_ACP_CAPABILITIES: Record<AcpProviderKind, AcpProviderCapabilities> = {
  antigravity: {
    streaming: true,
    mcpHttp: true,
    jsonSchemaOutput: true,
    interactiveSteer: true,
    forkSession: true,
    forbidCustomAgentFlag: true,
  },
  "claude-code": {
    streaming: true,
    mcpHttp: true,
    jsonSchemaOutput: true,
    interactiveSteer: true,
    forkSession: true,
    forbidCustomAgentFlag: false,
  },
  codex: {
    streaming: true,
    mcpHttp: true,
    jsonSchemaOutput: true,
    interactiveSteer: true,
    forkSession: false,
    forbidCustomAgentFlag: false,
  },
  pi: {
    streaming: true,
    mcpHttp: false,
    jsonSchemaOutput: true,
    interactiveSteer: true,
    forkSession: true,
    forbidCustomAgentFlag: false,
  },
  opencode: {
    streaming: true,
    mcpHttp: true,
    jsonSchemaOutput: true,
    interactiveSteer: true,
    forkSession: true,
    forbidCustomAgentFlag: false,
  },
  "openai-compat": {
    streaming: true,
    mcpHttp: false,
    jsonSchemaOutput: true,
    interactiveSteer: false,
    forkSession: false,
    forbidCustomAgentFlag: false,
  },
  custom: {
    streaming: true,
    mcpHttp: false,
    jsonSchemaOutput: false,
    interactiveSteer: false,
    forkSession: false,
    forbidCustomAgentFlag: false,
  },
};

export const ACP_PROVIDER_LABELS: Record<AcpProviderKind, string> = {
  antigravity: "Antigravity",
  "claude-code": "Claude Code",
  codex: "Codex",
  pi: "Pi",
  opencode: "OpenCode",
  "openai-compat": "OpenAI Compat",
  custom: "Custom ACP",
};

const ACP_PROVIDER_SET: ReadonlySet<string> = new Set(ACP_PROVIDER_KINDS);
const MESH_STATUS_SET: ReadonlySet<string> = new Set(MESH_AGENT_STATUSES);
const MESH_ACTION_SET: ReadonlySet<string> = new Set(MESH_CONTROL_ACTIONS);

export function isAcpProviderKind(raw: unknown): raw is AcpProviderKind {
  return typeof raw === "string" && ACP_PROVIDER_SET.has(raw);
}

export function isMeshAgentStatus(raw: unknown): raw is MeshAgentStatus {
  return typeof raw === "string" && MESH_STATUS_SET.has(raw);
}

export function isMeshControlAction(raw: unknown): raw is MeshControlAction {
  return typeof raw === "string" && MESH_ACTION_SET.has(raw);
}

export function defaultCapabilitiesForProvider(provider: AcpProviderKind): AcpProviderCapabilities {
  return { ...DEFAULT_ACP_CAPABILITIES[provider] };
}

/**
 * Sanitizes and normalizes an untrusted array of `MeshAgentDescriptor` records reported by a host.
 * Enforces canonical `hostId`, valid provider enum, non-negative `activeSessions`, and
 * `forbidCustomAgentFlag = true` invariant for `antigravity`.
 */
export function normalizeMeshAgents(
  hostId: string,
  rawAgents: unknown,
  fallbackVersion = "0.4.1",
): MeshAgentDescriptor[] {
  if (!Array.isArray(rawAgents)) return [];
  const dedup = new Map<string, MeshAgentDescriptor>();
  for (const item of rawAgents.slice(0, 32)) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const obj = item as Record<string, unknown>;
    const provider: AcpProviderKind = isAcpProviderKind(obj.provider) ? obj.provider : "custom";
    const agentId =
      typeof obj.agentId === "string" && obj.agentId.trim().length > 0
        ? obj.agentId.trim().slice(0, 128)
        : `${hostId}:${provider}`;
    const displayName =
      typeof obj.displayName === "string" && obj.displayName.trim().length > 0
        ? obj.displayName.trim().slice(0, 80)
        : `${ACP_PROVIDER_LABELS[provider]} ACP`;
    const version =
      typeof obj.version === "string" && obj.version.trim().length > 0
        ? obj.version.trim().slice(0, 32)
        : fallbackVersion;
    const status: MeshAgentStatus = isMeshAgentStatus(obj.status)
      ? obj.status
      : obj.available === false
        ? "offline"
        : "ready";
    const available = typeof obj.available === "boolean" ? obj.available : status !== "offline";
    const rawSessions = typeof obj.activeSessions === "number" ? obj.activeSessions : 0;
    const activeSessions =
      Number.isFinite(rawSessions) && rawSessions >= 0 ? Math.floor(rawSessions) : 0;

    const defaults = defaultCapabilitiesForProvider(provider);
    const rawCap =
      obj.capabilities && typeof obj.capabilities === "object" && !Array.isArray(obj.capabilities)
        ? (obj.capabilities as Record<string, unknown>)
        : {};
    const capabilities: AcpProviderCapabilities = {
      streaming: typeof rawCap.streaming === "boolean" ? rawCap.streaming : defaults.streaming,
      mcpHttp: typeof rawCap.mcpHttp === "boolean" ? rawCap.mcpHttp : defaults.mcpHttp,
      jsonSchemaOutput:
        typeof rawCap.jsonSchemaOutput === "boolean"
          ? rawCap.jsonSchemaOutput
          : defaults.jsonSchemaOutput,
      interactiveSteer:
        typeof rawCap.interactiveSteer === "boolean"
          ? rawCap.interactiveSteer
          : defaults.interactiveSteer,
      forkSession:
        typeof rawCap.forkSession === "boolean" ? rawCap.forkSession : defaults.forkSession,
      forbidCustomAgentFlag:
        provider === "antigravity"
          ? true
          : typeof rawCap.forbidCustomAgentFlag === "boolean"
            ? rawCap.forbidCustomAgentFlag
            : defaults.forbidCustomAgentFlag,
    };

    const tags = Array.isArray(obj.tags)
      ? obj.tags
          .filter((t): t is string => typeof t === "string" && t.trim().length > 0)
          .slice(0, 12)
          .map((t) => t.trim().slice(0, 32))
      : [];

    dedup.set(agentId, {
      agentId,
      hostId,
      provider,
      displayName,
      version,
      available,
      status,
      activeSessions,
      capabilities,
      tags,
    });
  }
  return Array.from(dedup.values());
}

/**
 * Validates `AiMemoryFrame` invariants (mirrors Rust `AiMemoryFrame::validate_budget()`):
 * 1. `usedBytes <= maxBytes`
 * 2. `usedBytes === sum(slot.byteLen)`
 * 3. KV-cache prefix stability: all `stablePrefix: true` slots MUST precede any `stablePrefix: false` slot.
 */
export function validateAiMemoryFrame(
  frame: AiMemoryFrame,
): { ok: true } | { ok: false; reason: string } {
  if (frame.usedBytes > frame.maxBytes) {
    return {
      ok: false,
      reason: `AiMemoryFrame usedBytes (${frame.usedBytes}) exceeds maxBytes (${frame.maxBytes})`,
    };
  }
  let sumBytes = 0;
  let sawDynamic = false;
  for (const slot of frame.slots) {
    sumBytes += slot.byteLen;
    if (!slot.stablePrefix) {
      sawDynamic = true;
    } else if (sawDynamic) {
      return {
        ok: false,
        reason: `KV-cache prefix violation: stablePrefix slot '${slot.slotId}' appeared after a dynamic slot`,
      };
    }
  }
  if (sumBytes !== frame.usedBytes) {
    return {
      ok: false,
      reason: `AiMemoryFrame usedBytes (${frame.usedBytes}) does not equal sum of slot byteLen (${sumBytes})`,
    };
  }
  return { ok: true };
}

/**
 * Validates whether a `SelfPrRun` is eligible for Guarded HITL approval & merge:
 * - All 4 required verification layers MUST be present and have `passed === true`
 * - `attributionVerdict` MUST be `"attributed"` (rejecting `"confounded"` / `"no_entry"`).
 */
export function validateSelfPrApprovalReadiness(
  run: SelfPrRun,
): { ok: true } | { ok: false; reason: string } {
  if (run.attributionVerdict !== "attributed") {
    return {
      ok: false,
      reason: `SelfPrRun '${run.runId}' has non-attributed verdict '${run.attributionVerdict}'`,
    };
  }
  const byLayer = new Map<VerificationLayerKind, VerificationLayerResult>();
  for (const res of run.verificationLayers) {
    byLayer.set(res.layer, res);
  }
  for (const reqLayer of REQUIRED_VERIFICATION_LAYERS) {
    const entry = byLayer.get(reqLayer);
    if (!entry) {
      return {
        ok: false,
        reason: `SelfPrRun '${run.runId}' missing required verification layer '${reqLayer}'`,
      };
    }
    if (!entry.passed) {
      return {
        ok: false,
        reason: `SelfPrRun '${run.runId}' failed verification layer '${reqLayer}'`,
      };
    }
  }
  return { ok: true };
}
