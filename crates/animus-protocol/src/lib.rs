#![forbid(unsafe_code)]

pub const ANIMUS_VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod a2a;
pub mod ai_memory;
pub mod channel;
pub mod config;
mod config_openai;
mod config_security;
pub mod daemon_api;
mod daemon_api_sensitive;
pub mod error;
pub mod genui;
pub mod harness;
pub mod hook;
pub mod kguard;
pub mod mesh;
pub mod noema;
pub mod security;
pub mod self_improve;
pub mod sidecar;

pub use a2a::extensions::MEDIA_TYPE_APPROVAL_DECISION;
pub use a2a::{
    A2aErrorInfo, A2aStructuredError, AgentCapabilities, AgentCard, AgentCardSignature,
    AgentExtension, AgentInterface, AgentProvider, AgentSkill, ApiKeySecurityScheme,
    ApprovalChallenge, Artifact, HarnessHealth, HttpAuthSecurityScheme, HubApprovalAttestation,
    HubApprovalAttestationPayload, JsonRpcError, JsonRpcId, JsonRpcRequest, JsonRpcResponse,
    Message, MessageRole, MutualTlsSecurityScheme, OAuth2SecurityScheme,
    OpenIdConnectSecurityScheme, Part, PartContent, PushAuthenticationInfo, RelayCaller,
    RelayEnvelope, RelayFrame, Role, SecurityRequirement, SecurityScheme, SendMessageConfiguration,
    SendMessageRequest, SendMessageResponse, StreamResponse, StringList, Task,
    TaskArtifactUpdateEvent, TaskPushNotificationConfig, TaskState, TaskStatus,
    TaskStatusUpdateEvent, A2A_HEADER_EXTENSIONS, A2A_HEADER_VERSION, A2A_MEDIA_TYPE,
    A2A_SPEC_RELEASE, A2A_WIRE_VERSION, AGENT_CARD_WELL_KNOWN_PATH,
};
pub use ai_memory::{
    AiMemoryFrame, AttentionFrameSlot, CausalMemoryEdge, MemoryDecayReport, MemoryDecayRequest,
    MemorySlotKind, SkillIndexEntry, DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
    DEFAULT_MEMORY_DECAY_HALF_LIFE_DAYS, DEFAULT_MEMORY_DECAY_PRUNE_THRESHOLD,
};
pub use channel::{
    canonicalize_existing_ancestor, ensure_path_outside_repo, expand_tilde, normalize_lexical_path,
    Channel, ChannelSpec, ENV_ANIMUS_CHANNEL, ENV_ANIMUS_PROFILE_DIR,
};
pub use config::{
    is_valid_http_base_url, validate_reasoning_effort, A2aRelayConfig, AcpConfig,
    AcpPermissionPolicy, ChannelConfig, DaemonConfig, EvolutionConfig, GenUiConfig, McpPlaneConfig,
    MemoryConfig, MemoryProviderConfig, MemoryProviderKind, OpenAiCompatConfig,
    OpenAiCompatModelProfile, OpenAiCompatRouteTarget, ProfileConfig, SecurityConfig,
    VarlockProxyConfig, VarlockRoute, DEFAULT_ACP_PROMPT_IDLE_TIMEOUT_MS,
    DEFAULT_ACP_PROMPT_MAX_TIMEOUT_MS, DEFAULT_OPENAI_COMPAT_MAX_RESPONSE_BYTES,
    DEFAULT_OPENAI_COMPAT_MAX_TOOL_STEPS, DEFAULT_OPENAI_COMPAT_TIMEOUT_MS,
    ENV_ANIMUS_OPENAI_API_KEY, ENV_ANIMUS_OPENAI_BASE_URL, ENV_ANIMUS_OPENAI_ENABLED,
    ENV_ANIMUS_OPENAI_MODEL, ENV_ANIMUS_OPENAI_REASONING_EFFORT, ENV_ANIMUS_OPENAI_ROUTE,
    MAX_OPENAI_COMPAT_TOOL_STEPS, MIN_OPENAI_COMPAT_RESPONSE_BYTES,
};
pub use daemon_api::{
    ApprovalDecideRequest, GoalRunRequest, GoalRunResult, GoalTurnLog, HealthResponse,
    MemoryGraphResponse, MeshAgentsResponse, MeshHostsResponse, MeshSessionControlRequest,
    OpsActionRequest, OpsActionResponse, OpsStatusResponse, RolloverRequest, RolloverResponse,
    SelfImproveResponse, ThinkingDisplayMode, UiLanguage, UiPreferences, UiPreferencesPatch,
    UiThemeMode, WidgetActionRequest, WidgetActionResponse, DEFAULT_GOAL_MAX_TURNS,
};
pub use error::ProtocolError;
pub use genui::{
    validate_tier2_html, ActionButton, ActionStyle, CardBlock, CardSchema, DagNodeView,
    DiffFileSummary, GenUiCard, GenUiMode, KpiItem, KpiTone, RenderUiPayload, Severity,
    Tier2Widget, UiArtifactKind, UiArtifactRef, MAX_TIER2_HTML_BYTES, TIER2_FORBIDDEN_PATTERNS,
    TIER2_IFRAME_SANDBOX, TIER2_SRCDOC_CSP,
};
pub use harness::{
    ApprovalLane, AttributionVerdict, ContextMeter, DaemonStreamEvent, DagNodeKind, DagNodeState,
    EvolutionProposal, GeneComponent, LearningEdge, RolloverReason, ToolActivityStep,
    UnitReworkTicket, DEFAULT_LOW_CACHE_CONSECUTIVE_TURNS, DEFAULT_LOW_CACHE_HIT_THRESHOLD,
    DEFAULT_ROLLOVER_UTILIZATION_THRESHOLD, MAX_UNIT_REWORK_ROUNDS, SHORT_TASK_TURN_PROTECTION,
};
pub use hook::{
    args_target_sensitive_secret_file, detect_leaked_secret_in_str, detect_leaked_secret_in_value,
    evaluate_post_tool_use, evaluate_pre_tool_use, evaluate_stop, fail_safe_local_response,
    generate_antigravity_hooks_json, is_render_ui_tool, HookDecision, HookEvent, HookInput,
    HookOutput, HookPayload, HookToolCall, SENSITIVE_SECRET_FILE_PATTERNS,
};
pub use kguard::{
    canonical_receipt_body, compute_receipt_digest_hex, contains_inline_bypass_token,
    evaluate_policy_envelope_v2, hmac_sha256, hmac_sha256_hex, sign_gate_receipt_hmac,
    verify_gate_receipt_hmac, BuildFileLockPolicy, GateReceipt, GateVerdict, PolicyEnvelopeV2,
    PolicyEvaluationRequest, ReceiptAlgorithm, RepoVisibility, DEFAULT_INLINE_BYPASS_MARKERS,
    DEFAULT_LOCKED_BUILD_FILES, DENY_ENVELOPE_EXPIRED, DENY_INLINE_BYPASS_TOKEN,
    DENY_INVALID_RECEIPT_SIGNATURE, DENY_MALFORMED_INPUT, DENY_MALFORMED_STOP_INPUT,
    DENY_MISSING_RECEIPT, DENY_MISSING_TOOL_CALL, DENY_OVERSIZED_INPUT,
    DENY_PUBLIC_EGRESS_UNRECOGNIZED_REPO, DENY_RECEIPT_DIGEST_MISMATCH,
    DENY_RECEIPT_FAILED_PRESETS, DENY_RECEIPT_MISSING_FIELDS, DENY_RECEIPT_NO_PASSED_PRESETS,
    DENY_RECEIPT_TASK_MISMATCH, DENY_RECEIPT_UNSUPPORTED_ALGORITHM, DENY_SENSITIVE_SECRET_FILE,
    DENY_UNAUTHORIZED_BUILD_FILE_DIFF, KGUARD_RECEIPT_DOMAIN,
};
pub use mesh::{
    AcpProviderCapabilities, AcpProviderKind, HotReloadReport, HotReloadRequest,
    MeshAgentDescriptor, MeshAgentStatus, MeshControlAction, MeshDispatchRequest,
    MeshDispatchResponse, MeshDispatchStatus, MeshHostSummary, MeshTransportKind,
};
pub use noema::{
    is_hex_64, LocusCapabilityMask, LocusLineageCert, LocusPromoteRequest, LocusPromoteResponse,
    LocusRetireRequest, LocusRetireResponse, LocusRole, LocusSpawnRequest, LocusSpawnResponse,
    MitosisStage, MitosisStepRecord, MitosisUpgradeRequest, MitosisUpgradeRun, NoemaEnvelopeAck,
    NoemaHandshakeAck, NoemaHandshakeInit, NoemaLocusDescriptor, NoemaSealedEnvelope,
    NoemaTopologyResponse, SovereigntyLease, ANIMUS_CIPHER_PROTOCOL, ANIMUS_ENTITY_SPECIES,
    NOEMA_AEAD_NONCE_BYTES, NOEMA_CIPHER_PROTOCOL, NOEMA_ENTITY_SPECIES, NOEMA_ENVELOPE_AAD_DOMAIN,
    NOEMA_HANDSHAKE_ACK_DOMAIN, NOEMA_HANDSHAKE_INIT_DOMAIN, NOEMA_LINEAGE_CERT_DOMAIN,
    NOEMA_SOVEREIGNTY_LEASE_DOMAIN,
};
pub use security::{
    canonicalize_json_jcs, constant_time_eq, contains_forbidden_agent_flag_in_text,
    format_enroll_pop_transcript, format_relay_auth_transcript, is_sensitive_env_key, scrub_env,
    sha256_hex, sha384_hex, truncate_utf8_bytes, validate_no_custom_agent_flag, RedactionPipeline,
    ANIMUS_APPROVAL_ATTESTATION_DOMAIN, ANIMUS_ENROLL_DOMAIN, ANIMUS_RELAY_AUTH_DOMAIN,
    DEFAULT_VARLOCK_PLACEHOLDER_PREFIX, ENV_SECRET_PREFIX, SCRUB_ENV_ALLOWLIST,
    SCRUB_ENV_ALLOW_PREFIXES, SCRUB_ENV_FORBIDDEN_SUBSTRINGS,
};
pub use self_improve::{
    DefectSeverity, DefectSource, SelfCritiqueDefect, SelfImproveRequest, SelfPrRun, SelfPrStage,
    VerificationLayerKind, VerificationLayerResult, DEFAULT_SELF_IMPROVE_MAX_DEFECTS,
    REQUIRED_VERIFICATION_LAYERS,
};
pub use sidecar::{
    is_valid_secret_alias, normalize_write_path, write_paths_overlap, AnimusCockpitProjection,
    CockpitExtensionManifest, ControlPlaneOp, DraftKind, DraftStatus, DualMemorySpi,
    EvolutionDraft, EvolutionDraftQueueView, FlywheelHealth, FlywheelStatus, FrictionEvent,
    FrictionEvolutionEngine, FrictionKind, FrictionRecordResult, GuardrailReceiptEntry,
    InMemoryDualMemory, InMemorySecretProvider, KillDateSweepReport, LockArbitrationResult,
    LockConflict, LockLease, MemoryFactEntry, MemoryPlane, MemorySpiRequest, MemorySpiResponse,
    MemoryStateEntry, PrefixCacheGauge, PrefixDriftKind, PrefixFingerprint, PrefixGaugeState,
    PrefixGuardStatus, PrefixStabilityGuard, SecretProviderSpi, SecretSpiRequest,
    SecretSpiResponse, SidecarPolicyConfig, SidecarRequest, SidecarResponse, WriteDomainArbiter,
    WriteDomainLock, WriteDomainLockStatus, COCKPIT_EXTENSION_ID, COCKPIT_SCHEMA_VERSION,
    DEFAULT_DRAFT_KILL_DATE_TTL_MS, DEFAULT_FRICTION_PROMOTION_THRESHOLD, DEFAULT_LOCK_TTL_MS,
    DEFAULT_MIN_PREFIX_CACHE_RATIO, DENY_BANNED_MODEL, DENY_CACHE_PREFIX_DRIFT, DENY_DRAFT_EXPIRED,
    DENY_DRAFT_NOT_FOUND, DENY_EFFORT_DRIFT, DENY_INVALID_PATH, DENY_LOCK_NOT_HELD,
    DENY_MALFORMED_REQUEST, DENY_MEMORY_BUDGET_EXCEEDED, DENY_MODEL_DRIFT,
    DENY_PREFIX_RATIO_BREACH, DENY_PROSE_COMMENT, DENY_SECRET_NOT_FOUND, DENY_TOOL_DRIFT,
    DENY_WRITE_DOMAIN_CONFLICT, MAX_COCKPIT_RECEIPTS, MAX_EVIDENCE_HASHES_PER_DRAFT,
    MAX_EVOLUTION_DRAFTS, MAX_FACT_ENTRIES, MAX_FRICTION_BUCKETS, MAX_SECRET_ALIASES,
    MAX_STATE_ENTRIES, MAX_TRACKED_PREFIX_SESSIONS,
};
