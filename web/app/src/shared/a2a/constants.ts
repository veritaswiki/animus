/**
 * Google A2A v1.0.1 wire constants, method registries, error codes, and state enums.
 */

export const AGENT_CARD_WELL_KNOWN_PATH = "/.well-known/agent-card.json";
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

