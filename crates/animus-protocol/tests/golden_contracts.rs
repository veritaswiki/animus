//! Cross-language Golden Contract generator and verifier for `contracts/golden/*.json`.
//!
//! Run normally via `cargo test -p animus-protocol --test golden_contracts` to verify that
//! committed JSON fixtures match `animus-protocol` byte-for-byte and pass all round-trip,
//! negative validation, and cryptographic Ed25519 + RFC 8785 JCS assertions.
//!
//! Run with `ANIMUS_UPDATE_GOLDEN=1 cargo test -p animus-protocol --test golden_contracts`
//! after intentional protocol contract changes to regenerate the fixtures deterministically.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use animus_protocol::a2a::{
    error_codes, extensions, methods, AgentCapabilities, AgentCard, AgentExtension, AgentInterface,
    AgentProvider, AgentSkill, ApprovalChallenge, Artifact, HttpAuthSecurityScheme,
    HubApprovalAttestation, HubApprovalAttestationPayload, Message, Part, Role,
    SecurityRequirement, SecurityScheme, SendMessageConfiguration, SendMessageRequest,
    SendMessageResponse, StreamResponse, StringList, Task, TaskArtifactUpdateEvent, TaskState,
    TaskStatus, TaskStatusUpdateEvent, A2A_HEADER_EXTENSIONS, A2A_HEADER_VERSION, A2A_MEDIA_TYPE,
    A2A_SPEC_RELEASE, A2A_WIRE_VERSION, AGENT_CARD_WELL_KNOWN_PATH, JSON_RPC_VERSION,
};
use animus_protocol::channel::{Channel, ChannelSpec, ENV_ANIMUS_CHANNEL, ENV_ANIMUS_PROFILE_DIR};
use animus_protocol::daemon_api::{
    ApprovalDecideRequest, HealthResponse, OpsStatusResponse, RolloverRequest, RolloverResponse,
    WidgetActionRequest, WidgetActionResponse,
};
use animus_protocol::genui::{
    validate_tier2_html, ActionButton, ActionStyle, CardBlock, CardSchema, DagNodeView,
    DiffFileSummary, GenUiMode, KpiItem, KpiTone, Severity, Tier2Widget, UiArtifactKind,
    UiArtifactRef, MAX_TIER2_HTML_BYTES, TIER2_FORBIDDEN_PATTERNS, TIER2_IFRAME_SANDBOX,
    TIER2_SRCDOC_CSP,
};
use animus_protocol::harness::{
    ApprovalLane, AttributionVerdict, ContextMeter, DaemonStreamEvent, DagNodeKind, DagNodeState,
    EvolutionProposal, GeneComponent, UnitReworkTicket,
};
use animus_protocol::security::{
    canonicalize_json_jcs, sha256_hex, ANIMUS_APPROVAL_ATTESTATION_DOMAIN,
};
use animus_protocol::ANIMUS_VERSION;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, TimeZone, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde_json::{json, Value};

const TEST_VECTOR_ED25519_SEED: [u8; 32] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10,
    0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20,
];

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("contracts/golden")
}

fn fixed_utc(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, day, hour, min, sec)
        .single()
        .expect("valid deterministic UTC timestamp")
}

fn assert_or_update_golden(filename: &str, expected: &Value) -> Value {
    let path = golden_dir().join(filename);
    let rendered = format!(
        "{}\n",
        serde_json::to_string_pretty(expected).expect("serialize golden JSON")
    );

    if std::env::var("ANIMUS_UPDATE_GOLDEN").as_deref() == Ok("1") {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create contracts/golden directory");
        }
        fs::write(&path, &rendered).expect("write golden fixture");
        return expected.clone();
    }

    let on_disk = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "missing golden fixture '{}' ({err}); run `ANIMUS_UPDATE_GOLDEN=1 cargo test -p animus-protocol --test golden_contracts`",
            path.display()
        )
    });
    assert_eq!(
        on_disk,
        rendered,
        "golden fixture '{}' drifted from animus-protocol SSOT; run `ANIMUS_UPDATE_GOLDEN=1 cargo test -p animus-protocol --test golden_contracts` if intentional",
        path.display()
    );
    serde_json::from_str(&on_disk).expect("parse golden fixture JSON")
}

fn sample_card_all_7() -> CardSchema {
    CardSchema {
        schema_version: "1.0".to_string(),
        title: Some("Animus Architecture Governance".to_string()),
        subtitle: Some("Tier 1 Deterministic Card Schema (All 7 Blocks)".to_string()),
        blocks: vec![
            CardBlock::Summary {
                headline: "Protocol SSOT Synchronized".to_string(),
                body: "All cross-language wire schemas match contracts/golden/.".to_string(),
                severity: Some(Severity::Success),
                badges: vec!["dev".to_string(), "ssot".to_string()],
            },
            CardBlock::KpiRow {
                items: vec![
                    KpiItem {
                        label: "Contracts".to_string(),
                        value: "5/5".to_string(),
                        delta: Some("+5".to_string()),
                        tone: KpiTone::Positive,
                    },
                    KpiItem {
                        label: "Hook Cold Start".to_string(),
                        value: "1.4ms".to_string(),
                        delta: Some("-0.2ms".to_string()),
                        tone: KpiTone::Neutral,
                    },
                ],
            },
            CardBlock::CompareTable {
                columns: vec![
                    "Channel".to_string(),
                    "HTTP Bind".to_string(),
                    "Profile Dir".to_string(),
                ],
                rows: vec![
                    vec![
                        "dev".to_string(),
                        "127.0.0.1:17421".to_string(),
                        "~/.animus-dev".to_string(),
                    ],
                    vec![
                        "stable".to_string(),
                        "127.0.0.1:17420".to_string(),
                        "~/.animus".to_string(),
                    ],
                ],
                highlight_column: Some(1),
                caption: Some("Dual-channel physical isolation".to_string()),
            },
            CardBlock::DiffApproval {
                proposal_id: "prop-golden-001".to_string(),
                title: "Enforce Stop hook GenUI gate".to_string(),
                summary: "Require animus_render_ui before final NO_TOOL_CALL turns.".to_string(),
                lane: ApprovalLane::Guarded,
                files: vec![DiffFileSummary {
                    path: "hooks/stop.toml".to_string(),
                    additions: 1,
                    deletions: 1,
                    preview: Some("-enforce = false\n+enforce = true".to_string()),
                }],
                approve_action_id: "approve:prop-golden-001".to_string(),
                reject_action_id: "reject:prop-golden-001".to_string(),
            },
            CardBlock::DagStatus {
                dag_id: "dag-golden-001".to_string(),
                nodes: vec![
                    DagNodeView {
                        node_id: "n-code".to_string(),
                        label: "arch-check".to_string(),
                        kind: DagNodeKind::Code,
                        state: DagNodeState::Succeeded,
                        rework_round: 0,
                    },
                    DagNodeView {
                        node_id: "n-agent".to_string(),
                        label: "verifier".to_string(),
                        kind: DagNodeKind::Agent,
                        state: DagNodeState::Running,
                        rework_round: 1,
                    },
                ],
                active_rework_rounds: 1,
            },
            CardBlock::CodeBlock {
                language: Some("rust".to_string()),
                filename: Some("security.rs".to_string()),
                code: "pub fn ok() -> bool { true }".to_string(),
                max_lines: Some(20),
            },
            CardBlock::ActionBar {
                actions: vec![ActionButton {
                    id: "action:rerun-golden".to_string(),
                    label: "Verify Golden Suite".to_string(),
                    style: ActionStyle::Primary,
                    payload: Some(json!({ "scope": "contracts" })),
                    confirm: false,
                }],
            },
        ],
    }
}

fn sample_attestation() -> (SigningKey, String, HubApprovalAttestation) {
    let signing_key = SigningKey::from_bytes(&TEST_VECTOR_ED25519_SEED);
    let diff_content =
        "--- a/hooks/stop.toml\n+++ b/hooks/stop.toml\n@@ -1 +1 @@\n-enforce = false\n+enforce = true\n"
            .to_string();
    let payload = HubApprovalAttestationPayload {
        approval_id: "apr-golden-001".to_string(),
        task_id: "task-golden-001".to_string(),
        diff_sha256: sha256_hex(diff_content.as_bytes()),
        decision: "approve".to_string(),
        approver_sub: "operator@animus.wiki".to_string(),
        nonce: "nonce-golden-001".to_string(),
        issued_at: "2026-06-01T12:00:00.000Z".to_string(),
        expires_at: "2026-06-01T12:10:00.000Z".to_string(),
    };
    let signing_bytes = payload.canonical_signing_string().into_bytes();
    let signature = signing_key.sign(&signing_bytes);
    let attestation = HubApprovalAttestation {
        payload,
        key_id: "hub-test-vector-only-01".to_string(),
        alg: "EdDSA".to_string(),
        signature: URL_SAFE_NO_PAD.encode(signature.to_bytes()),
    };
    (signing_key, diff_content, attestation)
}

#[test]
fn golden_channel_specs() {
    let sample_home = Path::new("/tmp/animus-golden-home");
    let dev_spec = Channel::Dev.spec(sample_home);
    let stable_spec = Channel::Stable.spec(sample_home);

    let doc = json!({
        "schemaVersion": "1.0",
        "sourceOfTruth": "crates/animus-protocol/src/channel.rs",
        "sampleHomeDir": sample_home.display().to_string(),
        "envVars": {
            "channel": ENV_ANIMUS_CHANNEL,
            "profileDir": ENV_ANIMUS_PROFILE_DIR
        },
        "channels": {
            "dev": dev_spec,
            "stable": stable_spec
        },
        "crossChannelRejectCases": [
            {
                "channel": "dev",
                "candidateProfileDir": "/tmp/animus-golden-home/.animus"
            },
            {
                "channel": "stable",
                "candidateProfileDir": "/tmp/animus-golden-home/.animus-dev/sub"
            },
            {
                "channel": "dev",
                "candidateProfileDir": "/tmp/animus-golden-home/.animus-dev/../.animus"
            }
        ],
        "invalidChannelInputs": ["", "canary", "prod", "staging"]
    });

    let loaded = assert_or_update_golden("channel-specs.json", &doc);

    let parsed_dev: ChannelSpec =
        serde_json::from_value(loaded["channels"]["dev"].clone()).expect("decode dev ChannelSpec");
    let parsed_stable: ChannelSpec = serde_json::from_value(loaded["channels"]["stable"].clone())
        .expect("decode stable ChannelSpec");
    assert_eq!(parsed_dev, Channel::Dev.spec(sample_home));
    assert_eq!(parsed_stable, Channel::Stable.spec(sample_home));
    assert_ne!(parsed_dev.http_port, parsed_stable.http_port);
    assert_ne!(parsed_dev.macos_bundle_id, parsed_stable.macos_bundle_id);
    assert_ne!(parsed_dev.systemd_service, parsed_stable.systemd_service);
    assert_ne!(parsed_dev.launchd_plist, parsed_stable.launchd_plist);
    assert_ne!(
        parsed_dev.daemon_binary_name,
        parsed_stable.daemon_binary_name
    );

    for case in loaded["crossChannelRejectCases"].as_array().unwrap() {
        let ch = Channel::parse(case["channel"].as_str().unwrap()).unwrap();
        let candidate = case["candidateProfileDir"].as_str().unwrap();
        assert!(
            ChannelSpec::ensure_isolated(ch, sample_home, candidate).is_err(),
            "cross-channel case must be rejected: {case}"
        );
    }

    for invalid in loaded["invalidChannelInputs"].as_array().unwrap() {
        assert!(Channel::parse(invalid.as_str().unwrap()).is_err());
    }
}

#[test]
fn golden_genui_cards() {
    let card = sample_card_all_7();
    let artifact_html = "<svg viewBox=\"0 0 120 32\"><path d=\"M0 24 L60 12 L120 4\"/></svg>";
    let artifact_ref = UiArtifactRef {
        ui_artifact_id: "ui-golden-001".to_string(),
        summary: "Latency sparkline (p99 < 2ms)".to_string(),
        kind: Some(UiArtifactKind::HtmlWidget),
        content_sha256: Some(sha256_hex(artifact_html.as_bytes())),
    };

    let valid_widgets = vec![
        Tier2Widget::UiTemplate {
            template_uri: "ui://animus/dag-topology".to_string(),
            title: "DAG Topology".to_string(),
            structured_content: json!({ "nodes": 2, "reworkRounds": 1 }),
            max_height_px: Some(420),
        },
        Tier2Widget::HtmlWidget {
            title: "Latency Sparkline".to_string(),
            html: artifact_html.to_string(),
            max_height_px: Some(240),
            summary: "Latency sparkline (p99 < 2ms)".to_string(),
        },
    ];

    let invalid_html_cases = json!([
        {
            "id": "viewport-100vh",
            "html": "<div style=\"height:100vh\">bad</div>",
            "expectedToken": "100vh"
        },
        {
            "id": "viewport-h-screen",
            "html": "<section class=\"h-screen\">bad</section>",
            "expectedToken": "h-screen"
        },
        {
            "id": "sandbox-allow-same-origin",
            "html": "<iframe sandbox=\"allow-scripts allow-same-origin\"></iframe>",
            "expectedToken": "allow-same-origin"
        },
        {
            "id": "external-http",
            "html": "<script src=\"http://cdn.example.invalid/app.js\"></script>",
            "expectedToken": "http://"
        },
        {
            "id": "external-https-upper",
            "html": "<link rel=\"stylesheet\" href=\"HTTPS://cdn.example.invalid/a.css\" />",
            "expectedToken": "https://"
        }
    ]);

    let invalid_widgets = vec![
        Tier2Widget::UiTemplate {
            template_uri: "https://example.com/bad-template".to_string(),
            title: "Invalid URI".to_string(),
            structured_content: json!({}),
            max_height_px: Some(300),
        },
        Tier2Widget::HtmlWidget {
            title: "Missing Summary".to_string(),
            html: "<p>offline ok</p>".to_string(),
            max_height_px: Some(200),
            summary: "   ".to_string(),
        },
        Tier2Widget::HtmlWidget {
            title: "Height Zero".to_string(),
            html: "<p>offline ok</p>".to_string(),
            max_height_px: Some(0),
            summary: "Zero height".to_string(),
        },
        Tier2Widget::HtmlWidget {
            title: "Height Overflow".to_string(),
            html: "<p>offline ok</p>".to_string(),
            max_height_px: Some(4000),
            summary: "Too tall".to_string(),
        },
    ];

    let forbidden_patterns: Vec<Value> = TIER2_FORBIDDEN_PATTERNS
        .iter()
        .map(|(token, reason)| json!({ "token": token, "reason": reason }))
        .collect();

    let doc = json!({
        "schemaVersion": "1.0",
        "sourceOfTruth": "crates/animus-protocol/src/genui.rs",
        "genUiModes": [GenUiMode::StrictGenUi, GenUiMode::Compact, GenUiMode::Plain],
        "cardSchemaAll7": card,
        "uiArtifactRef": artifact_ref,
        "tier2Constraints": {
            "maxHtmlBytes": MAX_TIER2_HTML_BYTES,
            "defaultMaxInlineHeightPx": 450,
            "iframeSandbox": TIER2_IFRAME_SANDBOX,
            "srcdocCsp": TIER2_SRCDOC_CSP,
            "forbiddenPatterns": forbidden_patterns
        },
        "tier2ValidWidgets": valid_widgets,
        "tier2InvalidHtmlCases": invalid_html_cases,
        "tier2InvalidWidgets": invalid_widgets
    });

    let loaded = assert_or_update_golden("genui-cards.json", &doc);

    let modes: Vec<GenUiMode> =
        serde_json::from_value(loaded["genUiModes"].clone()).expect("decode GenUiMode list");
    assert_eq!(
        modes,
        vec![GenUiMode::StrictGenUi, GenUiMode::Compact, GenUiMode::Plain]
    );

    let decoded_card: CardSchema =
        serde_json::from_value(loaded["cardSchemaAll7"].clone()).expect("decode CardSchema");
    assert_eq!(decoded_card.blocks.len(), 7);
    assert_eq!(decoded_card, sample_card_all_7());

    let decoded_ref: UiArtifactRef =
        serde_json::from_value(loaded["uiArtifactRef"].clone()).expect("decode UiArtifactRef");
    let ref_serialized = serde_json::to_string(&decoded_ref).unwrap();
    assert!(!ref_serialized.contains("<svg"));

    let valid: Vec<Tier2Widget> =
        serde_json::from_value(loaded["tier2ValidWidgets"].clone()).expect("decode valid widgets");
    for widget in &valid {
        assert!(
            widget.validate(450).is_ok(),
            "valid widget failed: {widget:?}"
        );
    }

    for case in loaded["tier2InvalidHtmlCases"].as_array().unwrap() {
        let html = case["html"].as_str().unwrap();
        assert!(
            validate_tier2_html(html).is_err(),
            "invalid HTML case must be rejected: {case}"
        );
    }

    assert!(validate_tier2_html(&"a".repeat(MAX_TIER2_HTML_BYTES + 1)).is_err());

    let invalid: Vec<Tier2Widget> = serde_json::from_value(loaded["tier2InvalidWidgets"].clone())
        .expect("decode invalid widgets");
    for widget in &invalid {
        assert!(
            widget.validate(450).is_err(),
            "invalid widget must be rejected: {widget:?}"
        );
    }
}

#[test]
fn golden_a2a_v1() {
    let ts = fixed_utc(2026, 6, 1, 12, 0, 0);
    let expires = fixed_utc(2026, 6, 1, 12, 10, 0);

    let agent_card = AgentCard {
        name: "Animus Harness (dev)".to_string(),
        description: "Self-evolving ACP + Generative UI harness".to_string(),
        supported_interfaces: vec![
            AgentInterface {
                url: "https://app.animus.wiki/a2a/dev-golden".to_string(),
                protocol_binding: "JSONRPC".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some("dev-golden".to_string()),
            },
            AgentInterface {
                url: "https://app.animus.wiki/a2a/dev-golden".to_string(),
                protocol_binding: "HTTP+JSON".to_string(),
                protocol_version: A2A_WIRE_VERSION.to_string(),
                tenant: Some("dev-golden".to_string()),
            },
        ],
        provider: Some(AgentProvider {
            organization: "Animus Open Source".to_string(),
            url: "https://animus.wiki".to_string(),
        }),
        version: ANIMUS_VERSION.to_string(),
        documentation_url: Some("https://animus.wiki/docs/a2a".to_string()),
        icon_url: Some("https://animus.wiki/favicon.svg".to_string()),
        capabilities: AgentCapabilities {
            streaming: Some(true),
            push_notifications: Some(false),
            extended_agent_card: Some(true),
            extensions: vec![
                AgentExtension {
                    uri: extensions::GENUI_V1.to_string(),
                    description: Some("Tier 1/2 Always-On Generative UI".to_string()),
                    required: false,
                    params: BTreeMap::new(),
                },
                AgentExtension {
                    uri: extensions::GUARDED_APPROVAL_V1.to_string(),
                    description: Some("Guarded HITL Approval Attestations".to_string()),
                    required: false,
                    params: BTreeMap::new(),
                },
                AgentExtension {
                    uri: extensions::OPS_CONTROL_V1.to_string(),
                    description: Some("Channel-Isolated Ops Lifecycle Control".to_string()),
                    required: false,
                    params: BTreeMap::new(),
                },
            ],
        },
        security_schemes: BTreeMap::from([(
            "animusBearer".to_string(),
            SecurityScheme::HttpAuth(HttpAuthSecurityScheme {
                description: Some("Ed25519 JWT or Cloudflare Access".to_string()),
                scheme: "Bearer".to_string(),
                bearer_format: Some("JWT".to_string()),
            }),
        )]),
        security_requirements: vec![SecurityRequirement {
            schemes: BTreeMap::from([(
                "animusBearer".to_string(),
                StringList {
                    list: vec!["a2a:invoke".to_string()],
                },
            )]),
        }],
        default_input_modes: vec!["text/plain".to_string(), "application/json".to_string()],
        default_output_modes: vec![
            "text/plain".to_string(),
            extensions::MEDIA_TYPE_CARD.to_string(),
            extensions::MEDIA_TYPE_APPROVAL_DECISION.to_string(),
        ],
        skills: vec![AgentSkill {
            id: "coding-session".to_string(),
            name: "ACP Coding Session".to_string(),
            description: "Executes tasks via isolated ACP".to_string(),
            tags: vec!["acp".to_string(), "genui".to_string()],
            examples: vec!["Audit dependency DAG".to_string()],
            input_modes: vec!["text/plain".to_string()],
            output_modes: vec![extensions::MEDIA_TYPE_CARD.to_string()],
            security_requirements: Vec::new(),
        }],
        signatures: Vec::new(),
    };

    let parts = vec![
        Part::text("Approve guarded patch?"),
        Part::raw(
            "YW5pbXVz",
            Some("patch.bin".to_string()),
            Some("application/octet-stream".to_string()),
        ),
        Part::url(
            "https://app.animus.wiki/api/v1/artifacts/ui-golden-001",
            Some("widget.html".to_string()),
            Some("text/html".to_string()),
        ),
        Part::data(
            json!({ "approvalId": "apr-golden-001", "decision": "approve" }),
            extensions::MEDIA_TYPE_APPROVAL_DECISION,
        ),
    ];

    let user_msg = Message {
        message_id: "msg-user-001".to_string(),
        context_id: Some("ctx-golden-001".to_string()),
        task_id: None,
        role: Role::User,
        parts: vec![Part::text("Run architecture audit")],
        metadata: None,
        extensions: vec![extensions::GENUI_V1.to_string()],
        reference_task_ids: Vec::new(),
    };

    let send_req = SendMessageRequest {
        tenant: Some("dev-golden".to_string()),
        message: user_msg.clone(),
        configuration: Some(SendMessageConfiguration {
            accepted_output_modes: vec![
                "text/plain".to_string(),
                extensions::MEDIA_TYPE_CARD.to_string(),
            ],
            task_push_notification_config: None,
            history_length: Some(10),
            return_immediately: Some(false),
        }),
        metadata: None,
    };

    let agent_msg = Message {
        message_id: "msg-agent-001".to_string(),
        context_id: Some("ctx-golden-001".to_string()),
        task_id: Some("task-golden-001".to_string()),
        role: Role::Agent,
        parts: parts.clone(),
        metadata: None,
        extensions: vec![extensions::GUARDED_APPROVAL_V1.to_string()],
        reference_task_ids: Vec::new(),
    };

    let artifact = Artifact {
        artifact_id: "art-golden-001".to_string(),
        name: Some("summary-card".to_string()),
        description: Some("Declarative Tier 1 card".to_string()),
        parts: vec![Part::data(
            json!({ "schema_version": "1.0", "blocks": [] }),
            extensions::MEDIA_TYPE_CARD,
        )],
        metadata: None,
        extensions: vec![extensions::GENUI_V1.to_string()],
    };

    let task = Task {
        id: "task-golden-001".to_string(),
        context_id: Some("ctx-golden-001".to_string()),
        status: TaskStatus {
            state: TaskState::InputRequired,
            message: Some(agent_msg.clone()),
            timestamp: Some(ts),
        },
        artifacts: vec![artifact.clone()],
        history: vec![user_msg],
        metadata: None,
    };

    let stream_responses = vec![
        StreamResponse::Task(task.clone()),
        StreamResponse::Message(agent_msg.clone()),
        StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: "task-golden-001".to_string(),
            context_id: "ctx-golden-001".to_string(),
            status: TaskStatus {
                state: TaskState::Working,
                message: None,
                timestamp: Some(ts),
            },
            metadata: None,
        }),
        StreamResponse::ArtifactUpdate(TaskArtifactUpdateEvent {
            task_id: "task-golden-001".to_string(),
            context_id: "ctx-golden-001".to_string(),
            artifact,
            append: Some(false),
            last_chunk: Some(true),
            metadata: None,
        }),
    ];

    let approval_challenge = ApprovalChallenge {
        approval_id: "apr-golden-001".to_string(),
        task_id: "task-golden-001".to_string(),
        lane: ApprovalLane::Guarded,
        channel: Channel::Dev,
        action: "evolution.apply".to_string(),
        summary: "Enforce Stop hook GenUI gate".to_string(),
        diff_sha256: sha256_hex(b"-enforce = false\n+enforce = true\n"),
        diff_preview: Some("-enforce = false\n+enforce = true".to_string()),
        expires_at: expires,
        nonce: "nonce-golden-001".to_string(),
    };

    let task_states = vec![
        TaskState::Unspecified,
        TaskState::Submitted,
        TaskState::Working,
        TaskState::Completed,
        TaskState::Failed,
        TaskState::Canceled,
        TaskState::InputRequired,
        TaskState::Rejected,
        TaskState::AuthRequired,
    ];

    let roles = vec![Role::Unspecified, Role::User, Role::Agent];

    let doc = json!({
        "schemaVersion": "1.0",
        "sourceOfTruth": "crates/animus-protocol/src/a2a.rs",
        "constants": {
            "agentCardWellKnownPath": AGENT_CARD_WELL_KNOWN_PATH,
            "wireVersion": A2A_WIRE_VERSION,
            "specRelease": A2A_SPEC_RELEASE,
            "mediaType": A2A_MEDIA_TYPE,
            "headerVersion": A2A_HEADER_VERSION,
            "headerExtensions": A2A_HEADER_EXTENSIONS,
            "jsonRpcVersion": JSON_RPC_VERSION,
            "extensions": {
                "genuiV1": extensions::GENUI_V1,
                "guardedApprovalV1": extensions::GUARDED_APPROVAL_V1,
                "opsControlV1": extensions::OPS_CONTROL_V1,
                "bindingRelayWsV1": extensions::BINDING_RELAY_WS_V1
            },
            "mediaTypes": {
                "card": extensions::MEDIA_TYPE_CARD,
                "uiTemplate": extensions::MEDIA_TYPE_UI_TEMPLATE,
                "htmlWidgetRef": extensions::MEDIA_TYPE_HTML_WIDGET_REF,
                "approvalChallenge": extensions::MEDIA_TYPE_APPROVAL_CHALLENGE,
                "approvalDecision": extensions::MEDIA_TYPE_APPROVAL_DECISION
            },
            "methods": {
                "sendMessage": methods::SEND_MESSAGE,
                "sendStreamingMessage": methods::SEND_STREAMING_MESSAGE,
                "getTask": methods::GET_TASK,
                "listTasks": methods::LIST_TASKS,
                "cancelTask": methods::CANCEL_TASK,
                "subscribeToTask": methods::SUBSCRIBE_TO_TASK,
                "createTaskPushNotificationConfig": methods::CREATE_TASK_PUSH_NOTIFICATION_CONFIG,
                "getTaskPushNotificationConfig": methods::GET_TASK_PUSH_NOTIFICATION_CONFIG,
                "listTaskPushNotificationConfigs": methods::LIST_TASK_PUSH_NOTIFICATION_CONFIGS,
                "deleteTaskPushNotificationConfig": methods::DELETE_TASK_PUSH_NOTIFICATION_CONFIG,
                "getExtendedAgentCard": methods::GET_EXTENDED_AGENT_CARD
            },
            "errorCodes": {
                "jsonParseError": error_codes::JSON_PARSE_ERROR,
                "invalidRequest": error_codes::INVALID_REQUEST,
                "methodNotFound": error_codes::METHOD_NOT_FOUND,
                "invalidParams": error_codes::INVALID_PARAMS,
                "internalError": error_codes::INTERNAL_ERROR,
                "taskNotFound": error_codes::TASK_NOT_FOUND,
                "taskNotCancelable": error_codes::TASK_NOT_CANCELABLE,
                "pushNotificationNotSupported": error_codes::PUSH_NOTIFICATION_NOT_SUPPORTED,
                "unsupportedOperation": error_codes::UNSUPPORTED_OPERATION,
                "contentTypeNotSupported": error_codes::CONTENT_TYPE_NOT_SUPPORTED,
                "invalidAgentResponse": error_codes::INVALID_AGENT_RESPONSE,
                "extendedAgentCardNotConfigured": error_codes::EXTENDED_AGENT_CARD_NOT_CONFIGURED,
                "extensionSupportRequired": error_codes::EXTENSION_SUPPORT_REQUIRED,
                "versionNotSupported": error_codes::VERSION_NOT_SUPPORTED,
                "harnessOffline": error_codes::HARNESS_OFFLINE,
                "approvalRequired": error_codes::APPROVAL_REQUIRED
            }
        },
        "taskStates": task_states,
        "roles": roles,
        "agentCard": agent_card,
        "parts": parts,
        "sendMessageRequest": send_req,
        "sendMessageResponses": {
            "task": SendMessageResponse::Task(task),
            "message": SendMessageResponse::Message(agent_msg)
        },
        "streamResponses": stream_responses,
        "approvalChallenge": approval_challenge
    });

    let loaded = assert_or_update_golden("a2a-v1.json", &doc);

    let decoded_card: AgentCard =
        serde_json::from_value(loaded["agentCard"].clone()).expect("decode AgentCard");
    assert_eq!(decoded_card.capabilities.extensions.len(), 3);
    assert_eq!(
        loaded["constants"]["mediaTypes"]["approvalDecision"],
        extensions::MEDIA_TYPE_APPROVAL_DECISION
    );

    let decoded_parts: Vec<Part> =
        serde_json::from_value(loaded["parts"].clone()).expect("decode flat Parts");
    assert_eq!(decoded_parts.len(), 4);
    for raw_part in loaded["parts"].as_array().unwrap() {
        assert!(
            raw_part.get("kind").is_none(),
            "A2A v1.0.1 flat Part must never contain 'kind': {raw_part}"
        );
    }

    let decoded_req: SendMessageRequest =
        serde_json::from_value(loaded["sendMessageRequest"].clone())
            .expect("decode SendMessageRequest");
    assert_eq!(decoded_req.tenant.as_deref(), Some("dev-golden"));

    let _: SendMessageResponse =
        serde_json::from_value(loaded["sendMessageResponses"]["task"].clone())
            .expect("decode Task response");
    let _: SendMessageResponse =
        serde_json::from_value(loaded["sendMessageResponses"]["message"].clone())
            .expect("decode Message response");

    let decoded_streams: Vec<StreamResponse> =
        serde_json::from_value(loaded["streamResponses"].clone()).expect("decode StreamResponses");
    assert_eq!(decoded_streams.len(), 4);
    for raw_stream in loaded["streamResponses"].as_array().unwrap() {
        assert!(raw_stream.get("kind").is_none());
        if let Some(su) = raw_stream.get("statusUpdate") {
            assert!(su.get("final").is_none());
        }
        if let Some(au) = raw_stream.get("artifactUpdate") {
            assert!(au.get("index").is_none());
        }
    }

    let decoded_states: Vec<TaskState> =
        serde_json::from_value(loaded["taskStates"].clone()).expect("decode TaskState list");
    assert_eq!(decoded_states.len(), 9);
    assert!(decoded_states.contains(&TaskState::Canceled));

    let _: ApprovalChallenge =
        serde_json::from_value(loaded["approvalChallenge"].clone()).expect("decode challenge");
}

#[test]
fn golden_daemon_api() {
    let ts = fixed_utc(2026, 6, 1, 12, 0, 0);
    let kill_date = fixed_utc(2026, 6, 22, 12, 0, 0);
    let (_, _, attestation) = sample_attestation();

    let health = HealthResponse {
        status: "ok".to_string(),
        channel: Channel::Dev,
        version: ANIMUS_VERSION.to_string(),
        harness_id: "dev-golden-harness".to_string(),
        bind_addr: "127.0.0.1:17421".to_string(),
        uds_socket_path: "/tmp/animus-golden-home/.animus-dev/run/animus-daemon.sock".to_string(),
        acp_pool_ready: 1,
        active_sessions: 2,
        active_tasks: 1,
        pending_approvals: 1,
        relay_connected: true,
        relay_epoch: 4,
        uptime_secs: 3600,
    };

    let ops_status = OpsStatusResponse {
        channel: Channel::Dev,
        daemon_version: ANIMUS_VERSION.to_string(),
        harness_id: "dev-golden-harness".to_string(),
        bind_addr: "127.0.0.1:17421".to_string(),
        uds_socket_path: "/tmp/animus-golden-home/.animus-dev/run/animus-daemon.sock".to_string(),
        systemd_service: "animus-daemon-dev.service".to_string(),
        launchd_plist: "wiki.veritas.animus.dev.daemon.plist".to_string(),
        daemon_binary_name: "animus-daemon-dev".to_string(),
        acp_pool_ready: 1,
        active_sessions: 2,
        active_tasks: 1,
        pending_approvals: 1,
        relay_connected: true,
        relay_epoch: 4,
        rollback_backups: vec!["config-20260601T110000Z.toml".to_string()],
        uptime_secs: 3600,
    };

    let rollover_req = RolloverRequest {
        handoff_summary: Some("Completed Wave 0 protocol SSOT.".to_string()),
    };
    let rollover_resp = RolloverResponse {
        old_session_id: "sess-golden-001".to_string(),
        new_session_id: "sess-golden-002".to_string(),
        handoff_summary: "Completed Wave 0 protocol SSOT.".to_string(),
        session: None,
    };

    let approval_decide_req = ApprovalDecideRequest {
        decision: "approve".to_string(),
        diff_sha256: attestation.payload.diff_sha256.clone(),
        nonce: Some(attestation.payload.nonce.clone()),
        approver: Some("operator@animus.wiki".to_string()),
        reason: Some("Verified diff hash and tests".to_string()),
        attestation: Some(attestation),
    };

    let widget_action_req = WidgetActionRequest {
        action_id: Some("approve:prop-golden-001".to_string()),
        payload: Some(json!({ "proposalId": "prop-golden-001", "confirm": true })),
    };
    let widget_action_resp = WidgetActionResponse {
        accepted: true,
        artifact_id: "ui-golden-001".to_string(),
    };

    let artifact_ref = UiArtifactRef {
        ui_artifact_id: "ui-golden-001".to_string(),
        summary: "Protocol governance summary card".to_string(),
        kind: Some(UiArtifactKind::CardSchema),
        content_sha256: Some(sha256_hex(b"golden-card")),
    };

    let stream_events = vec![
        DaemonStreamEvent::SessionStarted {
            session_id: "sess-golden-001".to_string(),
            channel: Channel::Dev,
            genui_mode: GenUiMode::StrictGenUi,
        },
        DaemonStreamEvent::TextDelta {
            session_id: "sess-golden-001".to_string(),
            turn: 1,
            delta: "Verifying golden contracts...".to_string(),
        },
        DaemonStreamEvent::ToolCallStarted {
            session_id: "sess-golden-001".to_string(),
            turn: 1,
            tool_call_id: "tc-001".to_string(),
            tool_name: "animus_render_ui".to_string(),
        },
        DaemonStreamEvent::ToolCallCompleted {
            session_id: "sess-golden-001".to_string(),
            turn: 1,
            tool_call_id: "tc-001".to_string(),
            ok: true,
            summary: Some("Rendered Tier 1 summary card".to_string()),
        },
        DaemonStreamEvent::GenUiCard {
            session_id: "sess-golden-001".to_string(),
            turn: 1,
            artifact_ref: artifact_ref.clone(),
            card: sample_card_all_7(),
        },
        DaemonStreamEvent::GenUiWidget {
            session_id: "sess-golden-001".to_string(),
            turn: 1,
            artifact_ref: UiArtifactRef {
                ui_artifact_id: "ui-golden-002".to_string(),
                summary: "Sparkline widget".to_string(),
                kind: Some(UiArtifactKind::HtmlWidget),
                content_sha256: Some(sha256_hex(b"<svg/>")),
            },
            widget: Tier2Widget::HtmlWidget {
                title: "Sparkline".to_string(),
                html: "<svg viewBox=\"0 0 100 30\"></svg>".to_string(),
                max_height_px: Some(200),
                summary: "Sparkline widget".to_string(),
            },
        },
        DaemonStreamEvent::ContextMeterUpdated {
            meter: ContextMeter {
                session_id: "sess-golden-001".to_string(),
                turn: 4,
                input_tokens: 120_000,
                output_tokens: 4_500,
                cache_read_tokens: 96_000,
                context_window_tokens: 1_000_000,
                rollover_recommended: false,
            },
        },
        DaemonStreamEvent::ApprovalRequested {
            proposal: Box::new(EvolutionProposal {
                proposal_id: "prop-golden-001".to_string(),
                component: GeneComponent::C8,
                title: "Enforce Stop hook GenUI gate".to_string(),
                rationale: "Ensure deterministic card rendering on NO_TOOL_CALL turns.".to_string(),
                target_path: "hooks/stop.toml".to_string(),
                unified_diff: "-enforce = false\n+enforce = true\n".to_string(),
                lane: ApprovalLane::Guarded,
                verdict: AttributionVerdict::Attributed,
                experimental: true,
                quantified_goal: "0 missed GenUI turns across 50 sessions".to_string(),
                kill_date,
                revert_rate: 0.02,
                parent_cas_hash: sha256_hex(b"parent-gene"),
                candidate_cas_hash: Some(sha256_hex(b"candidate-gene")),
                created_at: ts,
            }),
        },
        DaemonStreamEvent::UnitReworkIssued {
            ticket: UnitReworkTicket {
                unit_id: "unit-protocol".to_string(),
                failed_gate: "clippy".to_string(),
                evidence: "unused import in lib.rs".to_string(),
                fix_instruction: "Remove unused import and re-run clippy".to_string(),
                round: 1,
            },
        },
        DaemonStreamEvent::DagNodeUpdated {
            dag_id: "dag-golden-001".to_string(),
            node_id: "n-code".to_string(),
            state: DagNodeState::Succeeded,
        },
        DaemonStreamEvent::SessionRollover {
            old_session_id: "sess-golden-001".to_string(),
            new_session_id: "sess-golden-002".to_string(),
            handoff_summary: "Completed Wave 0 protocol SSOT.".to_string(),
        },
        DaemonStreamEvent::Error {
            session_id: Some("sess-golden-001".to_string()),
            code: "TRANSIENT_UPSTREAM".to_string(),
            message: "Upstream relay reconnecting".to_string(),
        },
    ];

    let doc = json!({
        "schemaVersion": "1.0",
        "sourceOfTruth": "crates/animus-protocol/src/daemon_api.rs",
        "healthResponse": health,
        "opsStatusResponse": ops_status,
        "rolloverRequest": rollover_req,
        "rolloverResponse": rollover_resp,
        "approvalDecideRequest": approval_decide_req,
        "widgetActionRequest": widget_action_req,
        "widgetActionResponse": widget_action_resp,
        "streamEvents": stream_events
    });

    let loaded = assert_or_update_golden("daemon-api.json", &doc);

    let decoded_health: HealthResponse =
        serde_json::from_value(loaded["healthResponse"].clone()).expect("decode HealthResponse");
    assert_eq!(decoded_health, health);

    let decoded_ops: OpsStatusResponse =
        serde_json::from_value(loaded["opsStatusResponse"].clone())
            .expect("decode OpsStatusResponse");
    assert_eq!(decoded_ops, ops_status);

    let decoded_rollover: RolloverResponse =
        serde_json::from_value(loaded["rolloverResponse"].clone())
            .expect("decode RolloverResponse");
    assert_eq!(decoded_rollover, rollover_resp);

    let decoded_decide: ApprovalDecideRequest =
        serde_json::from_value(loaded["approvalDecideRequest"].clone())
            .expect("decode ApprovalDecideRequest");
    assert_eq!(decoded_decide, approval_decide_req);

    let decoded_widget_req: WidgetActionRequest =
        serde_json::from_value(loaded["widgetActionRequest"].clone())
            .expect("decode WidgetActionRequest");
    assert_eq!(decoded_widget_req, widget_action_req);
    assert!(loaded["widgetActionRequest"].get("actionId").is_some());
    assert!(loaded["widgetActionRequest"].get("artifact_id").is_none());

    let decoded_widget_resp: WidgetActionResponse =
        serde_json::from_value(loaded["widgetActionResponse"].clone())
            .expect("decode WidgetActionResponse");
    assert_eq!(decoded_widget_resp, widget_action_resp);

    let decoded_events: Vec<DaemonStreamEvent> =
        serde_json::from_value(loaded["streamEvents"].clone()).expect("decode DaemonStreamEvents");
    assert_eq!(decoded_events.len(), 12);
    assert_eq!(decoded_events, stream_events);
}

#[test]
fn golden_approval_attestation_vector() {
    let (signing_key, diff_content, attestation) = sample_attestation();
    let pub_key_b64url = URL_SAFE_NO_PAD.encode(signing_key.verifying_key().to_bytes());
    let seed_b64url = URL_SAFE_NO_PAD.encode(TEST_VECTOR_ED25519_SEED);
    let canonical_jcs = attestation.canonical_jcs_payload();
    let signing_input_utf8 = attestation.canonical_signing_string();
    let signing_input_sha256 = sha256_hex(signing_input_utf8.as_bytes());

    let jcs_edge_cases = [
        (
            "nested-key-sort",
            json!({ "z": 1, "a": { "d": true, "b": [3, 2, 1], "c": null }, "m": "hello" }),
            r#"{"a":{"b":[3,2,1],"c":null,"d":true},"m":"hello","z":1}"#,
        ),
        ("negative-zero", json!({ "n": -0.0 }), r#"{"n":0}"#),
        (
            "unicode-utf16-order",
            json!({ "\u{e000}": 1, "\u{1f600}": 2 }),
            "{\"\u{1f600}\":2,\"\u{e000}\":1}",
        ),
    ];

    let jcs_vectors: Vec<Value> = jcs_edge_cases
        .iter()
        .map(|(id, input, expected)| {
            assert_eq!(canonicalize_json_jcs(input), *expected);
            json!({
                "id": id,
                "input": input,
                "expectedJcs": expected
            })
        })
        .collect();

    let doc = json!({
        "schemaVersion": "1.0",
        "sourceOfTruth": "crates/animus-protocol/src/security.rs",
        "warning": "TEST_VECTOR_ONLY — deterministic Ed25519 test vector for cross-language verification; NEVER use in production",
        "domain": ANIMUS_APPROVAL_ATTESTATION_DOMAIN,
        "alg": "EdDSA",
        "keyId": attestation.key_id,
        "testSeedB64Url": seed_b64url,
        "publicKeyB64Url": pub_key_b64url,
        "diffContent": diff_content,
        "diffSha256": attestation.payload.diff_sha256,
        "attestation": attestation,
        "canonicalJcsPayload": canonical_jcs,
        "signingInputUtf8": signing_input_utf8,
        "signingInputSha256Hex": signing_input_sha256,
        "signatureB64Url": attestation.signature,
        "jcsEdgeCases": jcs_vectors
    });

    let loaded = assert_or_update_golden("approval-attestation-vector.json", &doc);

    assert!(loaded["warning"]
        .as_str()
        .unwrap()
        .contains("TEST_VECTOR_ONLY"));
    assert_eq!(
        loaded["domain"].as_str().unwrap(),
        ANIMUS_APPROVAL_ATTESTATION_DOMAIN
    );

    let decoded_att: HubApprovalAttestation = serde_json::from_value(loaded["attestation"].clone())
        .expect("decode HubApprovalAttestation");
    assert_eq!(decoded_att.alg, "EdDSA");
    assert!(decoded_att.payload.issued_at.ends_with(".000Z"));
    assert!(decoded_att.payload.expires_at.ends_with(".000Z"));
    assert_eq!(
        decoded_att.payload.diff_sha256,
        sha256_hex(loaded["diffContent"].as_str().unwrap().as_bytes())
    );
    assert_eq!(
        decoded_att.canonical_jcs_payload(),
        loaded["canonicalJcsPayload"].as_str().unwrap()
    );
    assert_eq!(
        decoded_att.canonical_signing_string(),
        loaded["signingInputUtf8"].as_str().unwrap()
    );
    assert_eq!(
        sha256_hex(&decoded_att.canonical_signing_bytes()),
        loaded["signingInputSha256Hex"].as_str().unwrap()
    );

    let pub_bytes: [u8; 32] = URL_SAFE_NO_PAD
        .decode(loaded["publicKeyB64Url"].as_str().unwrap())
        .expect("decode pubkey")
        .try_into()
        .expect("32-byte Ed25519 pubkey");
    let verifying_key = VerifyingKey::from_bytes(&pub_bytes).expect("valid Ed25519 pubkey");

    let sig_bytes: [u8; 64] = URL_SAFE_NO_PAD
        .decode(&decoded_att.signature)
        .expect("decode sig")
        .try_into()
        .expect("64-byte Ed25519 sig");
    let sig = Signature::from_bytes(&sig_bytes);

    assert!(
        verifying_key
            .verify(&decoded_att.canonical_signing_bytes(), &sig)
            .is_ok(),
        "Ed25519 golden attestation vector signature must verify"
    );

    let mut tampered = decoded_att.clone();
    tampered.payload.decision = "reject".to_string();
    assert!(
        verifying_key
            .verify(&tampered.canonical_signing_bytes(), &sig)
            .is_err(),
        "tampered attestation payload must fail Ed25519 verification"
    );

    for case in loaded["jcsEdgeCases"].as_array().unwrap() {
        assert_eq!(
            canonicalize_json_jcs(&case["input"]),
            case["expectedJcs"].as_str().unwrap()
        );
    }
}
