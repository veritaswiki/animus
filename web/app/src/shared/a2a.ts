/**
 * Google A2A v1.0.1 (wire version "1.0", ProtoJSON ADR-001) & Animus Relay Frame contracts.
 *
 * Strictly aligned 1:1 with `crates/animus-protocol/src/a2a.rs` and `a2aproject/A2A` v1.0.1:
 * - Discovery URI: `/.well-known/agent-card.json`
 * - Wire version header: `A2A-Version: 1.0` (Major.Minor only, NEVER patch)
 * - PascalCase JSON-RPC methods (`SendMessage`, `SendStreamingMessage`, `GetTask`, `ListTasks`,
 *   `CancelTask`, `SubscribeToTask`, `CreateTaskPushNotificationConfig`, etc.)
 * - Unified flat `Part` (`text` | `raw` | `url` | `data`, ZERO `kind` field)
 * - `SCREAMING_SNAKE_CASE` enums (`TASK_STATE_*`, `ROLE_*`, American `CANCELED`)
 * - Outer-key discriminated `StreamResponse` (`task` | `message` | `statusUpdate` | `artifactUpdate`)
 */

export const AGENT_CARD_WELL_KNOWN_PATH = "/.well-known/agent-card.json";
export const ANIMUS_VERSION = "0.3.0";
export const A2A_WIRE_VERSION = "1.0";
export const A2A_SPEC_RELEASE = "1.0.1";
export const A2A_MEDIA_TYPE = "application/a2a+json";
export const A2A_HEADER_VERSION = "A2A-Version";
export const A2A_HEADER_EXTENSIONS = "A2A-Extensions";
export const JSON_RPC_VERSION = "2.0";
export const ERROR_INFO_TYPE_URL = "type.googleapis.com/google.rpc.ErrorInfo";

export const EXTENSIONS = {
  GENUI_V1: "https://animus.wiki/extensions/genui/v1",
  GUARDED_APPROVAL_V1: "https://animus.wiki/extensions/guarded-approval/v1",
  OPS_CONTROL_V1: "https://animus.wiki/extensions/ops-control/v1",
  BINDING_RELAY_WS_V1: "https://animus.wiki/bindings/relay-ws/v1",
  MEDIA_TYPE_CARD: "application/vnd.animus.card+json",
  MEDIA_TYPE_UI_TEMPLATE: "application/vnd.animus.ui-template+json",
  MEDIA_TYPE_HTML_WIDGET_REF: "application/vnd.animus.html-widget-ref+json",
  MEDIA_TYPE_APPROVAL_CHALLENGE: "application/vnd.animus.approval-challenge+json",
  MEDIA_TYPE_APPROVAL_DECISION: "application/vnd.animus.approval-decision+json",
} as const;

export const A2A_METHODS = {
  SEND_MESSAGE: "SendMessage",
  SEND_STREAMING_MESSAGE: "SendStreamingMessage",
  GET_TASK: "GetTask",
  LIST_TASKS: "ListTasks",
  CANCEL_TASK: "CancelTask",
  SUBSCRIBE_TO_TASK: "SubscribeToTask",
  CREATE_TASK_PUSH_NOTIFICATION_CONFIG: "CreateTaskPushNotificationConfig",
  GET_TASK_PUSH_NOTIFICATION_CONFIG: "GetTaskPushNotificationConfig",
  LIST_TASK_PUSH_NOTIFICATION_CONFIGS: "ListTaskPushNotificationConfigs",
  DELETE_TASK_PUSH_NOTIFICATION_CONFIG: "DeleteTaskPushNotificationConfig",
  GET_EXTENDED_AGENT_CARD: "GetExtendedAgentCard",
} as const;

export type A2aMethodName = (typeof A2A_METHODS)[keyof typeof A2A_METHODS];

export const ALL_A2A_METHODS: ReadonlySet<string> = new Set(Object.values(A2A_METHODS));

export const STREAMING_A2A_METHODS: ReadonlySet<string> = new Set([
  A2A_METHODS.SEND_STREAMING_MESSAGE,
  A2A_METHODS.SUBSCRIBE_TO_TASK,
]);

export const PUSH_A2A_METHODS: ReadonlySet<string> = new Set([
  A2A_METHODS.CREATE_TASK_PUSH_NOTIFICATION_CONFIG,
  A2A_METHODS.GET_TASK_PUSH_NOTIFICATION_CONFIG,
  A2A_METHODS.LIST_TASK_PUSH_NOTIFICATION_CONFIGS,
  A2A_METHODS.DELETE_TASK_PUSH_NOTIFICATION_CONFIG,
]);

export const A2A_ERROR_CODES = {
  JSON_PARSE_ERROR: -32700,
  INVALID_REQUEST: -32600,
  METHOD_NOT_FOUND: -32601,
  INVALID_PARAMS: -32602,
  INTERNAL_ERROR: -32603,

  TASK_NOT_FOUND: -32001,
  TASK_NOT_CANCELABLE: -32002,
  PUSH_NOTIFICATION_NOT_SUPPORTED: -32003,
  UNSUPPORTED_OPERATION: -32004,
  CONTENT_TYPE_NOT_SUPPORTED: -32005,
  INVALID_AGENT_RESPONSE: -32006,
  EXTENDED_AGENT_CARD_NOT_CONFIGURED: -32007,
  EXTENSION_SUPPORT_REQUIRED: -32008,
  VERSION_NOT_SUPPORTED: -32009,

  // Animus Relay extensions
  HARNESS_OFFLINE: -32010,
  APPROVAL_REQUIRED: -32011,
} as const;

export type Channel = "dev" | "stable";
export type ApprovalLane = "open" | "guarded" | "closed";

export type TaskState =
  | "TASK_STATE_UNSPECIFIED"
  | "TASK_STATE_SUBMITTED"
  | "TASK_STATE_WORKING"
  | "TASK_STATE_COMPLETED"
  | "TASK_STATE_FAILED"
  | "TASK_STATE_CANCELED"
  | "TASK_STATE_INPUT_REQUIRED"
  | "TASK_STATE_REJECTED"
  | "TASK_STATE_AUTH_REQUIRED";

export type Role = "ROLE_UNSPECIFIED" | "ROLE_USER" | "ROLE_AGENT";

export function isTerminalTaskState(state: TaskState): boolean {
  return (
    state === "TASK_STATE_COMPLETED" ||
    state === "TASK_STATE_FAILED" ||
    state === "TASK_STATE_CANCELED" ||
    state === "TASK_STATE_REJECTED"
  );
}

export function isInterruptedTaskState(state: TaskState): boolean {
  return state === "TASK_STATE_INPUT_REQUIRED" || state === "TASK_STATE_AUTH_REQUIRED";
}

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

export function createErrorInfo(
  reason: string,
  domain = "a2a-protocol.org",
  metadata?: Record<string, string>,
): A2aErrorInfo {
  const info: A2aErrorInfo = {
    "@type": ERROR_INFO_TYPE_URL,
    reason,
    domain,
  };
  if (metadata && Object.keys(metadata).length > 0) {
    info.metadata = metadata;
  }
  return info;
}

export function makeA2aError(params: {
  code: number;
  httpStatus: number;
  status: string;
  reason: string;
  message: string;
  domain?: string;
  metadata?: Record<string, string>;
}): A2aStructuredError {
  return {
    code: params.code,
    httpStatus: params.httpStatus,
    status: params.status,
    message: params.message,
    details: [createErrorInfo(params.reason, params.domain ?? "a2a-protocol.org", params.metadata)],
  };
}

export function formatHttpA2aErrorResponse(err: A2aStructuredError): Response {
  const body = {
    error: {
      code: err.httpStatus,
      status: err.status,
      message: err.message,
      details: err.details ?? [],
    },
  };
  return new Response(JSON.stringify(body), {
    status: err.httpStatus,
    headers: {
      "content-type": `${A2A_MEDIA_TYPE}; charset=utf-8`,
      [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
      "cache-control": "no-store",
    },
  });
}

export function formatJsonRpcErrorResponse(id: JsonRpcId, err: A2aStructuredError): Response {
  const payload: JsonRpcResponse = {
    jsonrpc: JSON_RPC_VERSION,
    id,
    error: {
      code: err.code,
      message: err.message,
      data: err.details ?? [],
    },
  };
  return new Response(JSON.stringify(payload), {
    status: 200,
    headers: {
      "content-type": "application/json; charset=utf-8",
      [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
      "cache-control": "no-store",
    },
  });
}

export function formatJsonRpcResultResponse(
  id: JsonRpcId,
  result: unknown,
  activatedExtensions?: string[],
): Response {
  const payload: JsonRpcResponse = {
    jsonrpc: JSON_RPC_VERSION,
    id,
    result,
  };
  const headers: Record<string, string> = {
    "content-type": "application/json; charset=utf-8",
    [A2A_HEADER_VERSION]: A2A_WIRE_VERSION,
    "cache-control": "no-store",
  };
  if (activatedExtensions && activatedExtensions.length > 0) {
    headers[A2A_HEADER_EXTENSIONS] = activatedExtensions.join(",");
  }
  return new Response(JSON.stringify(payload), { status: 200, headers });
}

/**
 * Validates the `A2A-Version` service parameter per A2A v1.0.1 Section 3.6.
 * Empty header defaults to "0.3" per spec and MUST fail with VersionNotSupportedError (-32009).
 * Patch versions (e.g. "1.0.1") MUST be rejected; only Major.Minor "1.0" is valid on wire.
 */
export function validateA2aVersionHeader(request: Request): A2aStructuredError | null {
  const url = new URL(request.url);
  const raw =
    request.headers.get(A2A_HEADER_VERSION) ??
    url.searchParams.get(A2A_HEADER_VERSION) ??
    url.searchParams.get("a2a-version");
  const version = raw?.trim() || "0.3";
  if (version !== A2A_WIRE_VERSION) {
    return makeA2aError({
      code: A2A_ERROR_CODES.VERSION_NOT_SUPPORTED,
      httpStatus: 400,
      status: "FAILED_PRECONDITION",
      reason: "VERSION_NOT_SUPPORTED",
      message: `Unsupported A2A-Version '${version}'. Expected '${A2A_WIRE_VERSION}' (Major.Minor).`,
      metadata: { requestedVersion: version, supportedVersion: A2A_WIRE_VERSION },
    });
  }
  return null;
}

export function parseA2aExtensionsHeader(request: Request): string[] {
  const raw = request.headers.get(A2A_HEADER_EXTENSIONS);
  if (!raw) return [];
  return raw
    .split(",")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

/**
 * Validates an A2A v1.0.1 unified flat Part (rejects deprecated v0.3 `kind` discriminator).
 */
export function validatePart(raw: unknown): string | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return "Part must be a JSON object";
  }
  const obj = raw as Record<string, unknown>;
  if ("kind" in obj) {
    return "Legacy v0.3 Part.kind field is forbidden in A2A v1.0.1; use flat {text|raw|url|data}";
  }
  const present = ["text", "raw", "url", "data"].filter((k) => obj[k] !== undefined);
  if (present.length !== 1) {
    return `Part must contain exactly one of 'text', 'raw', 'url', 'data' (found ${present.length})`;
  }
  if ("text" in obj && typeof obj.text !== "string") return "Part.text must be a string";
  if ("raw" in obj && typeof obj.raw !== "string") return "Part.raw must be a base64 string";
  if ("url" in obj && typeof obj.url !== "string") return "Part.url must be a URI string";
  return null;
}

/**
 * Validates an A2A v1.0.1 Message object.
 */
export function validateMessage(raw: unknown): string | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return "message must be an object";
  }
  const obj = raw as Record<string, unknown>;
  if (typeof obj.messageId !== "string" || obj.messageId.trim().length === 0) {
    return "message.messageId is required";
  }
  if (obj.role !== "ROLE_USER" && obj.role !== "ROLE_AGENT") {
    return `message.role must be 'ROLE_USER' or 'ROLE_AGENT' (got '${String(obj.role)}')`;
  }
  if (!Array.isArray(obj.parts) || obj.parts.length === 0) {
    return "message.parts must be a non-empty array";
  }
  for (let i = 0; i < obj.parts.length; i++) {
    const err = validatePart(obj.parts[i]);
    if (err) return `message.parts[${i}]: ${err}`;
  }
  return null;
}

/**
 * Validates a StreamResponse frame conforms to A2A v1.0.1 (no `kind`, no `final`, no `index`).
 */
export function validateStreamResponse(raw: unknown): string | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return "StreamResponse must be an object";
  }
  const obj = raw as Record<string, unknown>;
  if ("kind" in obj) {
    return "Legacy v0.3 StreamResponse.kind is forbidden in A2A v1.0.1";
  }
  const keys = ["task", "message", "statusUpdate", "artifactUpdate"].filter(
    (k) => obj[k] !== undefined,
  );
  if (keys.length !== 1) {
    return "StreamResponse must contain exactly one of task|message|statusUpdate|artifactUpdate";
  }
  if (obj.statusUpdate && typeof obj.statusUpdate === "object") {
    const su = obj.statusUpdate as Record<string, unknown>;
    if ("final" in su) {
      return "TaskStatusUpdateEvent must not include deprecated 'final' boolean in A2A v1.0.1";
    }
  }
  if (obj.artifactUpdate && typeof obj.artifactUpdate === "object") {
    const au = obj.artifactUpdate as Record<string, unknown>;
    if ("index" in au) {
      return "TaskArtifactUpdateEvent must not include 'index' field per a2a.proto v1.0.1";
    }
  }
  return null;
}

/**
 * Builds the Hub-level aggregated A2A v1.0.1 AgentCard served at `/.well-known/agent-card.json`.
 */
export function buildHubAgentCard(
  origin: string,
  onlineHarnesses: Array<{ harnessId: string; displayName: string; channel: Channel }> = [],
): AgentCard {
  const skills: AgentSkill[] = [
    {
      id: "harness-relay",
      name: "Multi-Harness A2A v1.0 Relay",
      description:
        "Routes authenticated Google A2A v1.0.1 JSON-RPC and HTTP+JSON+SSE requests to NAT-private Animus harnesses.",
      tags: ["a2a", "relay", "federation", "genui"],
      inputModes: ["text/plain", "application/json"],
      outputModes: ["text/plain", "application/json", EXTENSIONS.MEDIA_TYPE_CARD],
    },
    ...onlineHarnesses.map((h) => ({
      id: `harness:${h.harnessId}`,
      name: `${h.displayName} (${h.channel})`,
      description: `Reachable online harness via ${origin}/a2a/${h.harnessId}`,
      tags: ["harness", h.channel, "online"],
    })),
  ];

  return {
    name: "Animus Relay Hub",
    description:
      "Authenticated Google A2A v1.0.1 multi-harness relay, Guarded HITL approval gateway, and Generative UI control plane.",
    supportedInterfaces: [
      {
        url: origin,
        protocolBinding: "JSONRPC",
        protocolVersion: A2A_WIRE_VERSION,
      },
      {
        url: origin,
        protocolBinding: "HTTP+JSON",
        protocolVersion: A2A_WIRE_VERSION,
      },
    ],
    provider: {
      organization: "Animus Open Source",
      url: "https://animus.wiki",
    },
    version: ANIMUS_VERSION,
    documentationUrl: "https://animus.wiki/docs/a2a",
    capabilities: {
      streaming: true,
      pushNotifications: false,
      extendedAgentCard: true,
      extensions: [
        {
          uri: EXTENSIONS.GENUI_V1,
          description: "Tier 1 CardSchema & Tier 2 sandboxed UiArtifactRef rendering",
          required: false,
          params: {
            tiers: ["card_schema", "ui_template", "html_widget"],
            maxInlineBytes: 65536,
          },
        },
        {
          uri: EXTENSIONS.GUARDED_APPROVAL_V1,
          description: "Cryptographically bound HITL approval over TASK_STATE_INPUT_REQUIRED",
          required: false,
        },
        {
          uri: EXTENSIONS.OPS_CONTROL_V1,
          description: "Channel-isolated deploy, restart, and rollback lifecycle controls",
          required: false,
        },
      ],
    },
    securitySchemes: {
      animusBearer: {
        httpAuthSecurityScheme: {
          description: "Short-lived Ed25519-signed Harness JWT or Cloudflare Zero Trust Access session",
          scheme: "Bearer",
          bearerFormat: "JWT",
        },
      },
    },
    securityRequirements: [{ schemes: { animusBearer: { list: ["a2a:invoke"] } } }],
    defaultInputModes: ["text/plain", "application/json"],
    defaultOutputModes: ["text/plain", "application/json", EXTENSIONS.MEDIA_TYPE_CARD],
    skills,
  };
}
