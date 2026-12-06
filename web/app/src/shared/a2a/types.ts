/**
 * Google A2A v1.0.1 & Animus Relay Frame TypeScript interfaces and discriminated unions.
 */

import type {
  ApprovalLane,
  Channel,
  ERROR_INFO_TYPE_URL,
  JSON_RPC_VERSION,
  Role,
  TaskState,
} from "./constants.ts";

export interface AgentInterface {
  url: string;
  protocolBinding: string;
  protocolVersion: string;
  tenant?: string;
}

export interface AgentProvider {
  organization: string;
  url: string;
}

export interface AgentExtension {
  uri: string;
  description?: string;
  required?: boolean;
  params?: Record<string, unknown>;
}

export interface AgentCapabilities {
  streaming?: boolean;
  pushNotifications?: boolean;
  extendedAgentCard?: boolean;
  extensions?: AgentExtension[];
}

export interface StringList {
  list: string[];
}

export interface SecurityRequirement {
  schemes: Record<string, StringList>;
}

export interface AgentSkill {
  id: string;
  name: string;
  description: string;
  tags: string[];
  examples?: string[];
  inputModes?: string[];
  outputModes?: string[];
  securityRequirements?: SecurityRequirement[];
}

export interface ApiKeySecurityScheme {
  description?: string;
  location: "query" | "header" | "cookie";
  name: string;
}

export interface HttpAuthSecurityScheme {
  description?: string;
  scheme: string;
  bearerFormat?: string;
}

export interface OAuth2SecurityScheme {
  description?: string;
  flows: Record<string, unknown>;
  oauth2MetadataUrl?: string;
}

export interface OpenIdConnectSecurityScheme {
  description?: string;
  openIdConnectUrl: string;
}

export interface MutualTlsSecurityScheme {
  description?: string;
}

export type SecurityScheme =
  | { apiKeySecurityScheme: ApiKeySecurityScheme }
  | { httpAuthSecurityScheme: HttpAuthSecurityScheme }
  | { oauth2SecurityScheme: OAuth2SecurityScheme }
  | { openIdConnectSecurityScheme: OpenIdConnectSecurityScheme }
  | { mtlsSecurityScheme: MutualTlsSecurityScheme };

export interface AgentCardSignature {
  protected: string;
  signature: string;
  header?: Record<string, unknown>;
}

export interface AgentCard {
  name: string;
  description: string;
  supportedInterfaces: AgentInterface[];
  provider?: AgentProvider;
  version: string;
  documentationUrl?: string;
  iconUrl?: string;
  capabilities: AgentCapabilities;
  securitySchemes?: Record<string, SecurityScheme>;
  securityRequirements?: SecurityRequirement[];
  defaultInputModes: string[];
  defaultOutputModes: string[];
  skills: AgentSkill[];
  signatures?: AgentCardSignature[];
}

export type PartContent =
  | { text: string }
  | { raw: string }
  | { url: string }
  | { data: unknown };

export type Part = PartContent & {
  metadata?: Record<string, unknown>;
  filename?: string;
  mediaType?: string;
};

export interface Message {
  messageId: string;
  contextId?: string;
  taskId?: string;
  role: Role;
  parts: Part[];
  metadata?: Record<string, unknown>;
  extensions?: string[];
  referenceTaskIds?: string[];
}

export interface TaskStatus {
  state: TaskState;
  message?: Message;
  timestamp?: string;
}

export interface Artifact {
  artifactId: string;
  name?: string;
  description?: string;
  parts: Part[];
  metadata?: Record<string, unknown>;
  extensions?: string[];
}

export interface Task {
  id: string;
  contextId?: string;
  status: TaskStatus;
  artifacts?: Artifact[];
  history?: Message[];
  metadata?: Record<string, unknown>;
}

export interface PushAuthenticationInfo {
  scheme: string;
  credentials?: string;
}

export interface TaskPushNotificationConfig {
  tenant?: string;
  id?: string;
  taskId?: string;
  url: string;
  token?: string;
  authentication?: PushAuthenticationInfo;
}

export interface SendMessageConfiguration {
  acceptedOutputModes?: string[];
  taskPushNotificationConfig?: TaskPushNotificationConfig;
  historyLength?: number;
  returnImmediately?: boolean;
}

export interface SendMessageRequest {
  tenant?: string;
  message: Message;
  configuration?: SendMessageConfiguration;
  metadata?: Record<string, unknown>;
}

export type SendMessageResponse = { task: Task } | { message: Message };

export interface TaskStatusUpdateEvent {
  taskId: string;
  contextId: string;
  status: TaskStatus;
  metadata?: Record<string, unknown>;
}

export interface TaskArtifactUpdateEvent {
  taskId: string;
  contextId: string;
  artifact: Artifact;
  append?: boolean;
  lastChunk?: boolean;
  metadata?: Record<string, unknown>;
}

export type StreamResponse =
  | { task: Task }
  | { message: Message }
  | { statusUpdate: TaskStatusUpdateEvent }
  | { artifactUpdate: TaskArtifactUpdateEvent };

export interface A2aErrorInfo {
  "@type": typeof ERROR_INFO_TYPE_URL;
  reason: string;
  domain: string;
  metadata?: Record<string, string>;
}

export interface A2aStructuredError {
  code: number;
  httpStatus: number;
  status: string;
  message: string;
  details?: A2aErrorInfo[];
}

export type JsonRpcId = string | number | null;

export interface JsonRpcRequest {
  jsonrpc: string;
  id?: JsonRpcId;
  method: string;
  params?: Record<string, unknown>;
}

export interface JsonRpcError {
  code: number;
  message: string;
  data?: unknown;
}

export interface JsonRpcResponse {
  jsonrpc: typeof JSON_RPC_VERSION;
  id: JsonRpcId;
  result?: unknown;
  error?: JsonRpcError;
}

export interface ApprovalChallenge {
  approvalId: string;
  taskId: string;
  lane: ApprovalLane;
  channel: Channel;
  action: string;
  summary: string;
  diffSha256: string;
  diffPreview?: string;
  expiresAt: string;
  nonce: string;
}

export interface ApprovalAttestationPayload {
  approvalId: string;
  taskId: string;
  diffSha256: string;
  decision: "approve" | "reject";
  approverSub: string;
  nonce: string;
  issuedAt: string;
  expiresAt: string;
}

export interface ApprovalAttestation {
  payload: ApprovalAttestationPayload;
  keyId: string;
  alg: string;
  signature: string;
}

export interface RelayCaller {
  kind: string;
  id: string;
  scopes: string[];
  authIat?: number;
}

export interface HarnessHealth {
  acpPoolReady: boolean;
  activeTasks: number;
  revertRate?: number;
  daemonVersion: string;
  contextUtilization?: number;
  cacheHitRatio?: number;
  channel?: Channel;
}

export type RelayFrame =
  | {
      type: "auth.challenge";
      nonce: string;
      ts: number;
      hubOrigin: string;
    }
  | {
      type: "auth.verify";
      harnessId: string;
      channel: Channel;
      keyId: string;
      ts: number;
      sig: string;
      agentCard: AgentCard;
    }
  | {
      type: "auth.ok";
      epoch: number;
      hubKeyId: string;
      hubPubKeyB64: string;
      serverTime: number;
      heartbeatMs: number;
    }
  | {
      type: "card.update";
      agentCard: AgentCard;
      health: HarnessHealth;
    }
  | {
      type: "a2a.request";
      streamId: string;
      traceparent?: string;
      caller: RelayCaller;
      a2aVersion: string;
      a2aExtensions: string[];
      method: string;
      params: Record<string, unknown>;
      streaming: boolean;
    }
  | {
      type: "a2a.response";
      streamId: string;
      activatedExtensions?: string[];
      result?: unknown;
      error?: A2aStructuredError;
    }
  | {
      type: "a2a.stream_event";
      streamId: string;
      seq: number;
      activatedExtensions?: string[];
      payload: StreamResponse;
    }
  | {
      type: "a2a.stream_end";
      streamId: string;
      finalSeq: number;
      error?: A2aStructuredError;
    }
  | {
      type: "a2a.cancel";
      streamId: string;
      taskId?: string;
      reason: string;
    };

export type RelayEnvelope = { v: 1 } & RelayFrame;

