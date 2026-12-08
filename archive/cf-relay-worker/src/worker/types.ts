import type { Channel, HarnessHealth } from "../../../../web/app/src/shared/a2a.ts";
import type { MeshAgentDescriptor } from "../../../../web/app/src/shared/mesh.ts";
import type { NoemaHostSnapshot } from "../../../../web/app/src/shared/noema.ts";

export interface Env {
  ASSETS?: {
    fetch(request: Request | string): Promise<Response>;
  };
  REGISTRY: DurableObjectNamespace;
  HARNESS_SESSION: DurableObjectNamespace;
  ARTIFACTS_R2?: R2Bucket;

  ENVIRONMENT?: string;
  A2A_PROTOCOL_VERSION?: string;
  AUTH_MODE?: string;
  CF_ACCESS_TEAM_DOMAIN?: string;
  CF_ACCESS_AUD?: string;
  /**
   * Local-development-only escape hatch. Strictly IGNORED when ENVIRONMENT === "production".
   */
  ANIMUS_DEV_UNSAFE_NO_AUTH?: string;
  /**
   * Base64-encoded Ed25519 PKCS#8 private key (`alg: "EdDSA"`) injected via `wrangler secret put`.
   */
  ANIMUS_HUB_SIGNING_KEY_PKCS8?: string;
  ANIMUS_HUB_SIGNING_KEY_ID?: string;
  /**
   * Optional JSON JWKS override for deterministic offline testing.
   */
  CF_ACCESS_STATIC_JWKS?: string;
  /**
   * Optional sync RPC timeout in ms (defaults to 120_000).
   */
  ANIMUS_SYNC_TIMEOUT_MS?: string;
}

export type PrincipalType = "human" | "service_token" | "harness";

export interface AuthPrincipal {
  type: PrincipalType;
  id: string;
  email?: string;
  scopes: string[];
  /**
   * Original JWT `iat` in epoch seconds (used for stable-channel approval freshness checks).
   */
  authIat: number;
  /**
   * For harness-to-harness A2A JWT calls, the `jti` claim for replay protection.
   */
  jti?: string;
}

export interface HarnessWsAttachment {
  role: "harness";
  harnessId: string;
  channel: Channel;
  epoch: number;
  keyId: string;
  connectedAt: number;
}

export interface HarnessPendingWsAttachment {
  role: "harness-pending";
  harnessId: string;
  channel: Channel;
  nonce: string;
  challengeTs: number;
  hubOrigin: string;
}

export interface ConsoleWsAttachment {
  role: "console";
  sub: string;
  scopes: string[];
  authIat: number;
  subscribedTasks: string[];
  exp: number;
}

export interface FleetWsAttachment {
  role: "fleet";
  sub: string;
  exp: number;
}

export type SessionWsAttachment =
  | HarnessWsAttachment
  | HarnessPendingWsAttachment
  | ConsoleWsAttachment;

export interface HarnessRecord {
  harnessId: string;
  displayName: string;
  channel: Channel;
  keyId: string;
  ed25519PubkeyB64: string;
  agentCardJson: string | null;
  cardEtag: string | null;
  healthJson: string | null;
  health?: HarnessHealth | null;
  agentsJson: string | null;
  agents: MeshAgentDescriptor[];
  noemaJson?: string | null;
  noema?: NoemaHostSnapshot | null;
  status: "online" | "offline" | "draining";
  lastSeenAt: number | null;
  activeEpoch: number;
  createdAt: number;
  revokedAt: number | null;
}

export interface AclRule {
  callerHarnessId: string;
  targetHarnessId: string;
  allowedSkills: string[];
  allowedOps: string[];
  createdAt: number;
}

export interface AuditEntry {
  id: string;
  ts: number;
  actorType: string;
  actorId: string;
  action: string;
  targetHarnessId: string | null;
  channel: string | null;
  outcome: "allow" | "deny" | "error";
  detail: Record<string, unknown>;
}
