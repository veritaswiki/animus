package protocol

import (
	"encoding/json"
	"time"

	"github.com/veritaswiki/animus/desktop/internal/channel"
)

// --- Google A2A v1.0.1 Wire Contracts (crates/animus-protocol/src/a2a.rs) ---

const (
	AgentCardWellKnownPath = "/.well-known/agent-card.json"
	A2AWireVersion         = "1.0"
	A2ASpecRelease         = "1.0.1"
	A2AMediaType           = "application/a2a+json"
	A2AHeaderVersion       = "A2A-Version"
	A2AHeaderExtensions    = "A2A-Extensions"
	JSONRPCVersion         = "2.0"

	ExtGenUIV1          = "https://animus.wiki/extensions/genui/v1"
	ExtGuardedApproval  = "https://animus.wiki/extensions/guarded-approval/v1"
	ExtOpsControlV1     = "https://animus.wiki/extensions/ops-control/v1"
	ExtBindingRelayWSV1 = "https://animus.wiki/bindings/relay-ws/v1"

	MediaTypeCard              = "application/vnd.animus.card+json"
	MediaTypeUiTemplate        = "application/vnd.animus.ui-template+json"
	MediaTypeHtmlWidgetRef     = "application/vnd.animus.html-widget-ref+json"
	MediaTypeApprovalChallenge = "application/vnd.animus.approval-challenge+json"
	MediaTypeApprovalDecision  = "application/vnd.animus.approval-decision+json"

	MethodSendMessage                     = "SendMessage"
	MethodSendStreamingMessage            = "SendStreamingMessage"
	MethodGetTask                         = "GetTask"
	MethodListTasks                       = "ListTasks"
	MethodCancelTask                      = "CancelTask"
	MethodSubscribeToTask                 = "SubscribeToTask"
	MethodCreateTaskPushNotificationCfg   = "CreateTaskPushNotificationConfig"
	MethodGetTaskPushNotificationCfg      = "GetTaskPushNotificationConfig"
	MethodListTaskPushNotificationCfgs    = "ListTaskPushNotificationConfigs"
	MethodDeleteTaskPushNotificationCfg   = "DeleteTaskPushNotificationConfig"
	MethodGetExtendedAgentCard            = "GetExtendedAgentCard"

	ErrCodeJSONParseError                 = -32700
	ErrCodeInvalidRequest                 = -32600
	ErrCodeMethodNotFound                 = -32601
	ErrCodeInvalidParams                  = -32602
	ErrCodeInternalError                  = -32603
	ErrCodeTaskNotFound                   = -32001
	ErrCodeTaskNotCancelable              = -32002
	ErrCodePushNotificationNotSupported   = -32003
	ErrCodeUnsupportedOperation           = -32004
	ErrCodeContentTypeNotSupported        = -32005
	ErrCodeInvalidAgentResponse           = -32006
	ErrCodeExtendedAgentCardNotConfigured = -32007
	ErrCodeExtensionSupportRequired       = -32008
	ErrCodeVersionNotSupported            = -32009
	ErrCodeHarnessOffline                 = -32010
	ErrCodeApprovalRequired               = -32011
)

type AgentInterface struct {
	URL             string  `json:"url"`
	ProtocolBinding string  `json:"protocolBinding"`
	ProtocolVersion string  `json:"protocolVersion"`
	Tenant          *string `json:"tenant,omitempty"`
}

type AgentProvider struct {
	Organization string `json:"organization"`
	URL          string `json:"url"`
}

type AgentExtension struct {
	URI         string         `json:"uri"`
	Description *string        `json:"description,omitempty"`
	Required    bool           `json:"required"`
	Params      map[string]any `json:"params,omitempty"`
}

type AgentCapabilities struct {
	Streaming         *bool            `json:"streaming,omitempty"`
	PushNotifications *bool            `json:"pushNotifications,omitempty"`
	ExtendedAgentCard *bool            `json:"extendedAgentCard,omitempty"`
	Extensions        []AgentExtension `json:"extensions,omitempty"`
}

type StringList struct {
	List []string `json:"list"`
}

type SecurityRequirement struct {
	Schemes map[string]StringList `json:"schemes"`
}

type ApiKeySecurityScheme struct {
	Description *string `json:"description,omitempty"`
	Location    string  `json:"location"`
	Name        string  `json:"name"`
}

type HttpAuthSecurityScheme struct {
	Description  *string `json:"description,omitempty"`
	Scheme       string  `json:"scheme"`
	BearerFormat *string `json:"bearerFormat,omitempty"`
}

type OAuth2SecurityScheme struct {
	Description       *string         `json:"description,omitempty"`
	Flows             json.RawMessage `json:"flows"`
	OAuth2MetadataURL *string         `json:"oauth2MetadataUrl,omitempty"`
}

type OpenIdConnectSecurityScheme struct {
	Description      *string `json:"description,omitempty"`
	OpenIdConnectURL string  `json:"openIdConnectUrl"`
}

type MutualTlsSecurityScheme struct {
	Description *string `json:"description,omitempty"`
}

type SecurityScheme struct {
	ApiKey        *ApiKeySecurityScheme        `json:"apiKeySecurityScheme,omitempty"`
	HttpAuth      *HttpAuthSecurityScheme      `json:"httpAuthSecurityScheme,omitempty"`
	OAuth2        *OAuth2SecurityScheme        `json:"oauth2SecurityScheme,omitempty"`
	OpenIdConnect *OpenIdConnectSecurityScheme `json:"openIdConnectSecurityScheme,omitempty"`
	Mtls          *MutualTlsSecurityScheme     `json:"mtlsSecurityScheme,omitempty"`
}

type AgentCardSignature struct {
	Protected string         `json:"protected"`
	Signature string         `json:"signature"`
	Header    map[string]any `json:"header,omitempty"`
}

type AgentSkill struct {
	ID                   string                `json:"id"`
	Name                 string                `json:"name"`
	Description          string                `json:"description"`
	Tags                 []string              `json:"tags"`
	Examples             []string              `json:"examples,omitempty"`
	InputModes           []string              `json:"inputModes,omitempty"`
	OutputModes          []string              `json:"outputModes,omitempty"`
	SecurityRequirements []SecurityRequirement `json:"securityRequirements,omitempty"`
}

type AgentCard struct {
	Name                 string                    `json:"name"`
	Description          string                    `json:"description"`
	SupportedInterfaces  []AgentInterface          `json:"supportedInterfaces"`
	Provider             *AgentProvider            `json:"provider,omitempty"`
	Version              string                    `json:"version"`
	DocumentationURL     *string                   `json:"documentationUrl,omitempty"`
	IconURL              *string                   `json:"iconUrl,omitempty"`
	Capabilities         AgentCapabilities         `json:"capabilities"`
	SecuritySchemes      map[string]SecurityScheme `json:"securitySchemes,omitempty"`
	SecurityRequirements []SecurityRequirement     `json:"securityRequirements,omitempty"`
	DefaultInputModes    []string                  `json:"defaultInputModes"`
	DefaultOutputModes   []string                  `json:"defaultOutputModes"`
	Skills               []AgentSkill              `json:"skills"`
	Signatures           []AgentCardSignature      `json:"signatures,omitempty"`
}

type TaskState string

const (
	TaskStateUnspecified   TaskState = "TASK_STATE_UNSPECIFIED"
	TaskStateSubmitted     TaskState = "TASK_STATE_SUBMITTED"
	TaskStateWorking       TaskState = "TASK_STATE_WORKING"
	TaskStateCompleted     TaskState = "TASK_STATE_COMPLETED"
	TaskStateFailed        TaskState = "TASK_STATE_FAILED"
	TaskStateCanceled      TaskState = "TASK_STATE_CANCELED"
	TaskStateInputRequired TaskState = "TASK_STATE_INPUT_REQUIRED"
	TaskStateRejected      TaskState = "TASK_STATE_REJECTED"
	TaskStateAuthRequired  TaskState = "TASK_STATE_AUTH_REQUIRED"
)

type Role string

const (
	RoleUnspecified Role = "ROLE_UNSPECIFIED"
	RoleUser        Role = "ROLE_USER"
	RoleAgent       Role = "ROLE_AGENT"
)

// Part is the unified flat A2A v1.0.1 Part (oneof text|raw|url|data, ZERO kind field).
type Part struct {
	Text      *string         `json:"text,omitempty"`
	Raw       *string         `json:"raw,omitempty"`
	URL       *string         `json:"url,omitempty"`
	Data      json.RawMessage `json:"data,omitempty"`
	Metadata  map[string]any  `json:"metadata,omitempty"`
	Filename  *string         `json:"filename,omitempty"`
	MediaType *string         `json:"mediaType,omitempty"`
}

func TextPart(text string) Part {
	mt := "text/plain"
	return Part{Text: &text, MediaType: &mt}
}

type Message struct {
	MessageID        string         `json:"messageId"`
	ContextID        *string        `json:"contextId,omitempty"`
	TaskID           *string        `json:"taskId,omitempty"`
	Role             Role           `json:"role"`
	Parts            []Part         `json:"parts"`
	Metadata         map[string]any `json:"metadata,omitempty"`
	Extensions       []string       `json:"extensions,omitempty"`
	ReferenceTaskIDs []string       `json:"referenceTaskIds,omitempty"`
}

type TaskStatus struct {
	State     TaskState  `json:"state"`
	Message   *Message   `json:"message,omitempty"`
	Timestamp *time.Time `json:"timestamp,omitempty"`
}

type Artifact struct {
	ArtifactID  string         `json:"artifactId"`
	Name        *string        `json:"name,omitempty"`
	Description *string        `json:"description,omitempty"`
	Parts       []Part         `json:"parts"`
	Metadata    map[string]any `json:"metadata,omitempty"`
	Extensions  []string       `json:"extensions,omitempty"`
}

type Task struct {
	ID        string         `json:"id"`
	ContextID *string        `json:"contextId,omitempty"`
	Status    TaskStatus     `json:"status"`
	Artifacts []Artifact     `json:"artifacts,omitempty"`
	History   []Message      `json:"history,omitempty"`
	Metadata  map[string]any `json:"metadata,omitempty"`
}

type PushAuthenticationInfo struct {
	Scheme      string  `json:"scheme"`
	Credentials *string `json:"credentials,omitempty"`
}

type TaskPushNotificationConfig struct {
	Tenant         *string                 `json:"tenant,omitempty"`
	ID             *string                 `json:"id,omitempty"`
	TaskID         *string                 `json:"taskId,omitempty"`
	URL            string                  `json:"url"`
	Token          *string                 `json:"token,omitempty"`
	Authentication *PushAuthenticationInfo `json:"authentication,omitempty"`
}

type SendMessageConfiguration struct {
	AcceptedOutputModes        []string                    `json:"acceptedOutputModes,omitempty"`
	TaskPushNotificationConfig *TaskPushNotificationConfig `json:"taskPushNotificationConfig,omitempty"`
	HistoryLength              *int32                      `json:"historyLength,omitempty"`
	ReturnImmediately          *bool                       `json:"returnImmediately,omitempty"`
}

type SendMessageRequest struct {
	Tenant        *string                   `json:"tenant,omitempty"`
	Message       Message                   `json:"message"`
	Configuration *SendMessageConfiguration `json:"configuration,omitempty"`
	Metadata      map[string]any            `json:"metadata,omitempty"`
}

// SendMessageResponse represents A2A v1.0.1 oneof {"task": ...} | {"message": ...}.
type SendMessageResponse struct {
	Task    *Task    `json:"task,omitempty"`
	Message *Message `json:"message,omitempty"`
}

type TaskStatusUpdateEvent struct {
	TaskID    string         `json:"taskId"`
	ContextID string         `json:"contextId"`
	Status    TaskStatus     `json:"status"`
	Metadata  map[string]any `json:"metadata,omitempty"`
}

type TaskArtifactUpdateEvent struct {
	TaskID    string         `json:"taskId"`
	ContextID string         `json:"contextId"`
	Artifact  Artifact       `json:"artifact"`
	Append    *bool          `json:"append,omitempty"`
	LastChunk *bool          `json:"lastChunk,omitempty"`
	Metadata  map[string]any `json:"metadata,omitempty"`
}

// StreamResponse represents A2A v1.0.1 outer-key discriminated streaming frames.
type StreamResponse struct {
	Task           *Task                    `json:"task,omitempty"`
	Message        *Message                 `json:"message,omitempty"`
	StatusUpdate   *TaskStatusUpdateEvent   `json:"statusUpdate,omitempty"`
	ArtifactUpdate *TaskArtifactUpdateEvent `json:"artifactUpdate,omitempty"`
}

type JSONRPCRequest struct {
	JSONRPC string `json:"jsonrpc"`
	ID      any    `json:"id,omitempty"`
	Method  string `json:"method"`
	Params  any    `json:"params,omitempty"`
}

type JSONRPCError struct {
	Code    int             `json:"code"`
	Message string          `json:"message"`
	Data    json.RawMessage `json:"data,omitempty"`
}

type JSONRPCResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      any             `json:"id"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *JSONRPCError   `json:"error,omitempty"`
}

type ApprovalChallenge struct {
	ApprovalID  string          `json:"approvalId"`
	TaskID      string          `json:"taskId"`
	Lane        ApprovalLane    `json:"lane"`
	Channel     channel.Channel `json:"channel"`
	Action      string          `json:"action"`
	Summary     string          `json:"summary"`
	DiffSHA256  string          `json:"diffSha256"`
	DiffPreview *string         `json:"diffPreview,omitempty"`
	ExpiresAt   time.Time       `json:"expiresAt"`
	Nonce       string          `json:"nonce"`
}

// HubApprovalAttestationPayload preserves exact RFC 3339 strings (e.g. ".000Z")
// so RFC 8785 JCS canonicalization is byte-for-byte identical across Rust, Go, and TypeScript.
type HubApprovalAttestationPayload struct {
	ApprovalID  string `json:"approvalId"`
	TaskID      string `json:"taskId"`
	DiffSHA256  string `json:"diffSha256"`
	Decision    string `json:"decision"`
	ApproverSub string `json:"approverSub"`
	Nonce       string `json:"nonce"`
	IssuedAt    string `json:"issuedAt"`
	ExpiresAt   string `json:"expiresAt"`
}

// HubApprovalAttestation is the Ed25519 (alg: "EdDSA") approval attestation envelope.
type HubApprovalAttestation struct {
	Payload   HubApprovalAttestationPayload `json:"payload"`
	KeyID     string                        `json:"keyId"`
	Alg       string                        `json:"alg"`
	Signature string                        `json:"signature"`
}
