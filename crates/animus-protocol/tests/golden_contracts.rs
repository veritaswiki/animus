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
use animus_protocol::ai_memory::{
    AiMemoryFrame, AttentionFrameSlot, CausalMemoryEdge, MemoryDecayReport, MemoryDecayRequest,
    MemorySlotKind, SkillIndexEntry, DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
};
use animus_protocol::channel::{Channel, ChannelSpec, ENV_ANIMUS_CHANNEL, ENV_ANIMUS_PROFILE_DIR};
use animus_protocol::daemon_api::{
    ApprovalDecideRequest, HealthResponse, MemoryGraphResponse, MeshAgentsResponse,
    MeshHostsResponse, MeshSessionControlRequest, OpsStatusResponse, RolloverRequest,
    RolloverResponse, SelfImproveResponse, ThinkingDisplayMode, UiLanguage, UiPreferences,
    UiThemeMode, WidgetActionRequest, WidgetActionResponse,
};
use animus_protocol::genui::{
    validate_tier2_html, ActionButton, ActionStyle, CardBlock, CardSchema, DagNodeView,
    DiffFileSummary, GenUiCard, GenUiMode, KpiItem, KpiTone, Severity, Tier2Widget, UiArtifactKind,
    UiArtifactRef, MAX_TIER2_HTML_BYTES, TIER2_FORBIDDEN_PATTERNS, TIER2_IFRAME_SANDBOX,
    TIER2_SRCDOC_CSP,
};
use animus_protocol::harness::{
    ApprovalLane, AttributionVerdict, ContextMeter, DaemonStreamEvent, DagNodeKind, DagNodeState,
    EvolutionProposal, GeneComponent, ToolActivityStep, UnitReworkTicket,
};
use animus_protocol::mesh::{
    AcpProviderKind, HotReloadReport, HotReloadRequest, MeshAgentDescriptor, MeshAgentStatus,
    MeshControlAction, MeshDispatchRequest, MeshDispatchResponse, MeshDispatchStatus,
    MeshHostSummary, MeshTransportKind,
};
use animus_protocol::noema::{
    LocusCapabilityMask, LocusLineageCert, LocusPromoteRequest, LocusPromoteResponse,
    LocusRetireRequest, LocusRetireResponse, LocusRole, LocusSpawnRequest, LocusSpawnResponse,
    MitosisStage, MitosisStepRecord, MitosisUpgradeRequest, MitosisUpgradeRun, NoemaEnvelopeAck,
    NoemaHandshakeAck, NoemaHandshakeInit, NoemaLocusDescriptor, NoemaSealedEnvelope,
    NoemaTopologyResponse, SovereigntyLease, ANIMUS_CIPHER_PROTOCOL, ANIMUS_ENTITY_SPECIES,
    NOEMA_AEAD_NONCE_BYTES, NOEMA_CIPHER_PROTOCOL, NOEMA_ENTITY_SPECIES, NOEMA_ENVELOPE_AAD_DOMAIN,
    NOEMA_HANDSHAKE_ACK_DOMAIN, NOEMA_HANDSHAKE_INIT_DOMAIN, NOEMA_LINEAGE_CERT_DOMAIN,
    NOEMA_SOVEREIGNTY_LEASE_DOMAIN,
};
use animus_protocol::security::{
    canonicalize_json_jcs, sha256_hex, ANIMUS_APPROVAL_ATTESTATION_DOMAIN,
};
use animus_protocol::self_improve::{
    DefectSeverity, DefectSource, SelfCritiqueDefect, SelfImproveRequest, SelfPrRun, SelfPrStage,
    VerificationLayerKind, VerificationLayerResult,
};
use animus_protocol::ANIMUS_VERSION;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use chrono::{DateTime, TimeZone, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use serde_json::{json, Value};
use sha2::Sha256;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroize;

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

fn sort_json_keys(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by_key(|(a, _)| *a);
            let mut sorted = serde_json::Map::with_capacity(entries.len());
            for (k, v) in entries {
                sorted.insert(k.clone(), sort_json_keys(v));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(sort_json_keys).collect()),
        other => other.clone(),
    }
}

fn assert_or_update_golden(filename: &str, expected: &Value) -> Value {
    let path = golden_dir().join(filename);
    let canonical = sort_json_keys(expected);
    let rendered = format!(
        "{}\n",
        serde_json::to_string_pretty(&canonical).expect("serialize golden JSON")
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

    let cross_cases = loaded["crossChannelRejectCases"].as_array().unwrap();
    assert!(
        !cross_cases.is_empty(),
        "vacuous truth guard: crossChannelRejectCases must be non-empty"
    );
    for case in cross_cases {
        let ch = Channel::parse(case["channel"].as_str().unwrap()).unwrap();
        let candidate = case["candidateProfileDir"].as_str().unwrap();
        assert!(
            ChannelSpec::ensure_isolated(ch, sample_home, candidate).is_err(),
            "cross-channel case must be rejected: {case}"
        );
    }

    let invalid_inputs = loaded["invalidChannelInputs"].as_array().unwrap();
    assert!(
        !invalid_inputs.is_empty(),
        "vacuous truth guard: invalidChannelInputs must be non-empty"
    );
    for invalid in invalid_inputs {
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
    assert!(
        !valid.is_empty(),
        "vacuous truth guard: tier2ValidWidgets must be non-empty"
    );
    for widget in &valid {
        assert!(
            widget.validate(450).is_ok(),
            "valid widget failed: {widget:?}"
        );
    }

    let invalid_html = loaded["tier2InvalidHtmlCases"].as_array().unwrap();
    assert!(
        !invalid_html.is_empty(),
        "vacuous truth guard: tier2InvalidHtmlCases must be non-empty"
    );
    for case in invalid_html {
        let html = case["html"].as_str().unwrap();
        assert!(
            validate_tier2_html(html).is_err(),
            "invalid HTML case must be rejected: {case}"
        );
    }

    assert!(validate_tier2_html(&"a".repeat(MAX_TIER2_HTML_BYTES + 1)).is_err());

    let invalid: Vec<Tier2Widget> = serde_json::from_value(loaded["tier2InvalidWidgets"].clone())
        .expect("decode invalid widgets");
    assert!(
        !invalid.is_empty(),
        "vacuous truth guard: tier2InvalidWidgets must be non-empty"
    );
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

    let thinking_delta = DaemonStreamEvent::ThinkingDelta {
        session_id: "sess-golden-001".to_string(),
        turn_id: "sess-golden-001:turn-1".to_string(),
        phase_label: Some("Auditing golden contract parity".to_string()),
        delta: "Checking snake_case stream tags and camelCase preference fields.".to_string(),
        elapsed_ms: 180,
    };
    let thinking_summary = DaemonStreamEvent::ThinkingSummary {
        session_id: "sess-golden-001".to_string(),
        turn_id: "sess-golden-001:turn-1".to_string(),
        summary: "Verified backwards-compatible stream & preferences wire contracts.".to_string(),
        duration_ms: 920,
        full_text_len: 384,
    };
    let tool_activity_group = DaemonStreamEvent::ToolActivityGroup {
        session_id: "sess-golden-001".to_string(),
        turn_id: "sess-golden-001:turn-1".to_string(),
        group_id: "grp-golden-001".to_string(),
        status: "completed".to_string(),
        semantic_label: "Read 1 file, ran 1 test".to_string(),
        completed_count: 2,
        total_count: 2,
        duration_ms: 740,
        steps: vec![
            ToolActivityStep {
                step_id: "step-golden-01".to_string(),
                category: "read".to_string(),
                title: "Inspect daemon_api.rs".to_string(),
                target: Some("crates/animus-protocol/src/daemon_api.rs".to_string()),
                status: "completed".to_string(),
                exit_code: None,
                diff_summary: None,
                duration_ms: 90,
            },
            ToolActivityStep {
                step_id: "step-golden-02".to_string(),
                category: "test".to_string(),
                title: "Verify golden contracts".to_string(),
                target: Some("animus-protocol".to_string()),
                status: "completed".to_string(),
                exit_code: Some(0),
                diff_summary: Some("+48 -0".to_string()),
                duration_ms: 650,
            },
        ],
    };
    let ui_preferences = UiPreferences {
        language: UiLanguage::ZhCn,
        thinking_display: ThinkingDisplayMode::AutoCollapse,
        theme: UiThemeMode::Dark,
        inspector_visible: true,
        updated_at: Some("2026-06-01T12:00:00.000Z".to_string()),
    };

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
        "streamEvents": stream_events,
        "thinkingDelta": thinking_delta,
        "thinkingSummary": thinking_summary,
        "toolActivityGroup": tool_activity_group,
        "uiPreferences": ui_preferences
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

    let decoded_thinking_delta: DaemonStreamEvent =
        serde_json::from_value(loaded["thinkingDelta"].clone()).expect("decode thinkingDelta");
    assert_eq!(decoded_thinking_delta, thinking_delta);
    assert_eq!(loaded["thinkingDelta"]["event"], "thinking_delta");

    let decoded_thinking_summary: DaemonStreamEvent =
        serde_json::from_value(loaded["thinkingSummary"].clone()).expect("decode thinkingSummary");
    assert_eq!(decoded_thinking_summary, thinking_summary);
    assert_eq!(loaded["thinkingSummary"]["event"], "thinking_summary");

    let decoded_tool_group: DaemonStreamEvent =
        serde_json::from_value(loaded["toolActivityGroup"].clone())
            .expect("decode toolActivityGroup");
    assert_eq!(decoded_tool_group, tool_activity_group);
    assert_eq!(loaded["toolActivityGroup"]["event"], "tool_activity_group");
    assert_eq!(
        loaded["toolActivityGroup"]["steps"]
            .as_array()
            .expect("steps array")
            .len(),
        2
    );

    let decoded_prefs: UiPreferences =
        serde_json::from_value(loaded["uiPreferences"].clone()).expect("decode uiPreferences");
    assert_eq!(decoded_prefs, ui_preferences);
    assert_eq!(loaded["uiPreferences"]["language"], "zh-CN");
    assert_eq!(loaded["uiPreferences"]["thinkingDisplay"], "auto_collapse");
    assert_eq!(loaded["uiPreferences"]["theme"], "dark");
    assert_eq!(loaded["uiPreferences"]["inspectorVisible"], true);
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

#[test]
fn golden_v02_mesh_memory_evolve() {
    let antigravity_agent = MeshAgentDescriptor {
        agent_id: "host-01:antigravity".to_string(),
        host_id: "host-01".to_string(),
        provider: AcpProviderKind::Antigravity,
        display_name: "Antigravity ACP".to_string(),
        version: ANIMUS_VERSION.to_string(),
        available: true,
        status: MeshAgentStatus::Ready,
        active_sessions: 1,
        capabilities: AcpProviderKind::Antigravity.default_capabilities(),
        tags: vec!["primary".to_string(), "genui".to_string()],
    };
    let claude_agent = MeshAgentDescriptor {
        agent_id: "host-01:claude-code".to_string(),
        host_id: "host-01".to_string(),
        provider: AcpProviderKind::ClaudeCode,
        display_name: "Claude Code ACP".to_string(),
        version: "1.0.0".to_string(),
        available: true,
        status: MeshAgentStatus::Busy,
        active_sessions: 1,
        capabilities: AcpProviderKind::ClaudeCode.default_capabilities(),
        tags: vec!["code-review".to_string()],
    };

    let host_summary = MeshHostSummary {
        host_id: "host-01".to_string(),
        hostname: "worker-01.example.com".to_string(),
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
        channel: Channel::Dev,
        version: ANIMUS_VERSION.to_string(),
        online: true,
        transport: MeshTransportKind::RelayWs,
        endpoint_url: Some("https://relay.example.com/a2a/host-01".to_string()),
        last_seen_at: "2026-06-01T12:00:00Z".to_string(),
        agents: vec![antigravity_agent.clone(), claude_agent.clone()],
        active_session_count: 2,
    };

    let hosts_response = MeshHostsResponse {
        local_host_id: "host-01".to_string(),
        hosts: vec![host_summary.clone()],
        total_agents: 2,
        online_hosts: 1,
    };

    let agents_response = MeshAgentsResponse {
        host_id: "host-01".to_string(),
        agents: vec![antigravity_agent, claude_agent],
    };

    let dispatch_request = MeshDispatchRequest {
        target_host_id: "host-01".to_string(),
        target_provider: AcpProviderKind::Antigravity,
        target_agent_id: Some("host-01:antigravity".to_string()),
        session_id: Some("sess-mesh-001".to_string()),
        action: MeshControlAction::Prompt,
        prompt: Some("Audit cross-host protocol invariants".to_string()),
        cwd: Some("/workspace/animus".to_string()),
        metadata: BTreeMap::from([("traceOrigin".to_string(), json!("mesh.example.com"))]),
    };

    let session_control_request = MeshSessionControlRequest {
        target_provider: Some(AcpProviderKind::Antigravity),
        target_agent_id: Some("host-01:antigravity".to_string()),
        prompt: Some("Focus strictly on schema budget bounds".to_string()),
        cwd: None,
        metadata: BTreeMap::from([("operator".to_string(), json!("operator@example.com"))]),
    };

    let summary_card: GenUiCard = CardSchema {
        schema_version: "1.0".to_string(),
        title: Some("Mesh Dispatch Complete".to_string()),
        subtitle: Some("host-01 / antigravity".to_string()),
        blocks: vec![CardBlock::Summary {
            headline: "Protocol invariants verified".to_string(),
            body: "All v0.2.0 mesh, memory, and self-PR contracts passed.".to_string(),
            severity: Some(Severity::Success),
            badges: vec!["mesh".to_string(), "antigravity".to_string()],
        }],
    };

    let dispatch_response = MeshDispatchResponse {
        dispatch_id: "disp-golden-001".to_string(),
        host_id: "host-01".to_string(),
        agent_id: "host-01:antigravity".to_string(),
        provider: AcpProviderKind::Antigravity,
        session_id: "sess-mesh-001".to_string(),
        task_id: Some("task-mesh-001".to_string()),
        status: MeshDispatchStatus::Completed,
        reply: Some("Protocol invariants verified across host-01.".to_string()),
        genui_cards: vec![summary_card],
        error: None,
        latency_ms: 142,
    };

    let hot_reload_request = HotReloadRequest {
        reason: Some("Apply approved c8 Stop hook update".to_string()),
        reload_config: true,
        reload_harness: true,
        reload_memory: true,
    };

    let hot_reload_report = HotReloadReport {
        reload_id: "reload-golden-001".to_string(),
        reloaded_at: "2026-06-01T12:05:00Z".to_string(),
        generation: 7,
        reloaded_components: vec![
            "config".to_string(),
            "harness".to_string(),
            "memory".to_string(),
        ],
        active_gene_count: 8,
        active_rule_count: 12,
        agent_card_rebuilt: true,
        warnings: Vec::new(),
    };

    let identity_text = "Keep dev/stable channels physically isolated.";
    let slot_identity = AttentionFrameSlot {
        slot_id: "slot-id-001".to_string(),
        kind: MemorySlotKind::IdentityInvariant,
        priority: 100,
        utility_score: 1.0,
        byte_len: identity_text.len(),
        stable_prefix: true,
        content: identity_text.to_string(),
        source_ref: Some("gene://c1/identity".to_string()),
    };
    let causal_text = "Always verify Ed25519 attestation before nonce use.";
    let slot_causal = AttentionFrameSlot {
        slot_id: "slot-rule-001".to_string(),
        kind: MemorySlotKind::CausalRule,
        priority: 90,
        utility_score: 0.94,
        byte_len: causal_text.len(),
        stable_prefix: true,
        content: causal_text.to_string(),
        source_ref: Some("memory://edge/edge-golden-001".to_string()),
    };
    let goal_text = "Freeze v0.2.0 wire contracts across 4 clients.";
    let slot_goal = AttentionFrameSlot {
        slot_id: "slot-goal-001".to_string(),
        kind: MemorySlotKind::ActiveGoal,
        priority: 75,
        utility_score: 0.88,
        byte_len: goal_text.len(),
        stable_prefix: false,
        content: goal_text.to_string(),
        source_ref: Some("session://sess-mesh-001".to_string()),
    };

    let mut memory_frame = AiMemoryFrame {
        frame_id: "frame-golden-001".to_string(),
        compiled_at: "2026-06-01T12:00:00Z".to_string(),
        max_bytes: DEFAULT_AI_MEMORY_FRAME_MAX_BYTES,
        used_bytes: slot_identity.byte_len + slot_causal.byte_len + slot_goal.byte_len,
        prefix_hash: String::new(),
        slots: vec![
            slot_identity.clone(),
            slot_causal.clone(),
            slot_goal.clone(),
        ],
        evicted_count: 2,
    };
    memory_frame.prefix_hash = memory_frame.compute_stable_prefix_hash();

    let mut invalid_frame_over_budget = memory_frame.clone();
    invalid_frame_over_budget.frame_id = "frame-invalid-budget".to_string();
    invalid_frame_over_budget.used_bytes = DEFAULT_AI_MEMORY_FRAME_MAX_BYTES + 1;

    let mut invalid_frame_unordered_prefix = memory_frame.clone();
    invalid_frame_unordered_prefix.frame_id = "frame-invalid-prefix-order".to_string();
    invalid_frame_unordered_prefix.slots = vec![slot_goal, slot_identity, slot_causal];

    let causal_edge = CausalMemoryEdge {
        edge_id: "edge-golden-001".to_string(),
        symptom: "Replay approval failed after partial write".to_string(),
        root_cause: "Nonce was consumed prior to Ed25519 signature verification".to_string(),
        invariant: "Verify Ed25519 signature before consuming single-use nonce".to_string(),
        verification: "cargo test -p animus-daemon approval_verify_before_consume".to_string(),
        blast_radius: "crates/animus-daemon/src/approvals.rs".to_string(),
        utility_score: 0.94,
        surprise_weight: 0.82,
        prevented_failures: 4,
        hit_count: 11,
        created_at: "2026-05-20T08:00:00Z".to_string(),
        last_used_at: "2026-06-01T11:30:00Z".to_string(),
        attribution_verdict: AttributionVerdict::Attributed,
        promoted_to_federated: true,
    };

    let skill_entry = SkillIndexEntry {
        skill_id: "skill-golden-001".to_string(),
        name: "golden-contract-sync".to_string(),
        l0_summary: "Regenerate and verify cross-language Golden Contract fixtures".to_string(),
        triggers: vec!["golden".to_string(), "openapi".to_string()],
        l1_outline: Some("1. Edit animus-protocol 2. Update golden JSON 3. Run gates".to_string()),
        l2_uri: Some("https://example.com/skills/golden-contract-sync.md".to_string()),
        tier_loaded: 1,
        usage_count: 6,
    };

    let memory_graph_response = MemoryGraphResponse {
        edges: vec![causal_edge.clone()],
        skills: vec![skill_entry.clone()],
        total_edges: 1,
        federated_edges: 1,
        avg_utility: 0.94,
    };

    let memory_decay_request = MemoryDecayRequest {
        half_life_days: 14.0,
        prune_threshold: 0.15,
        dry_run: true,
    };

    let memory_decay_report = MemoryDecayReport {
        evaluated_edges: 24,
        decayed_edges: 18,
        pruned_edges: 3,
        preserved_invariants: 6,
        avg_utility_before: 0.62,
        avg_utility_after: 0.71,
        dry_run: true,
    };

    let self_improve_request = SelfImproveRequest::default();

    let self_pr_run = SelfPrRun {
        run_id: "selfpr-golden-001".to_string(),
        created_at: "2026-06-01T12:00:00Z".to_string(),
        updated_at: "2026-06-01T12:04:30Z".to_string(),
        stage: SelfPrStage::AwaitingApproval,
        dry_run: false,
        provider: AcpProviderKind::Antigravity,
        defect: SelfCritiqueDefect {
            defect_id: "defect-golden-001".to_string(),
            source: DefectSource::ArchGateViolation,
            severity: DefectSeverity::P1,
            title: "Enforce KV-cache stable prefix ordering in frame compiler".to_string(),
            description: "Dynamic active goal slot appeared before causal invariant slot"
                .to_string(),
            file_hint: Some("crates/animus-core/src/ai_memory.rs".to_string()),
            line_hint: Some(128),
            evidence_hash: sha256_hex(b"golden-defect-evidence"),
            definition_of_done: "AiMemoryFrame::validate_budget() passes on all compiled frames"
                .to_string(),
            recurrence_count: 2,
            score: 0.92,
        },
        worktree_branch: Some("self-improve/defect-golden-001".to_string()),
        diff_sha256: Some(sha256_hex(b"golden-self-pr-diff")),
        attribution_verdict: AttributionVerdict::Attributed,
        verification_layers: vec![
            VerificationLayerResult {
                layer: VerificationLayerKind::PrivacyScan,
                passed: true,
                duration_ms: 95,
                summary: "0 violations across workspace".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::ArchCheck,
                passed: true,
                duration_ms: 410,
                summary: "8/8 architecture gates passed".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::UnitAndContractTests,
                passed: true,
                duration_ms: 2850,
                summary: "Workspace & golden tests green".to_string(),
            },
            VerificationLayerResult {
                layer: VerificationLayerKind::ShadowReplay,
                passed: true,
                duration_ms: 1740,
                summary: "Attribution verdict: attributed".to_string(),
            },
        ],
        pr_url: Some("https://git.example.com/animus/animus/pull/42".to_string()),
        pr_number: Some(42),
        kill_date: Some("2026-06-22T12:00:00Z".to_string()),
        revert_rate_before: 0.11,
        revert_rate_after: Some(0.02),
        approval_challenge_id: Some("apr-selfpr-golden-001".to_string()),
        summary: "All 4 verification layers passed; ready for Guarded HITL approval".to_string(),
    };

    let mut invalid_self_pr_missing_gate = self_pr_run.clone();
    invalid_self_pr_missing_gate.run_id = "selfpr-invalid-missing-gate".to_string();
    invalid_self_pr_missing_gate.verification_layers.pop();

    let mut invalid_self_pr_failed_gate = self_pr_run.clone();
    invalid_self_pr_failed_gate.run_id = "selfpr-invalid-failed-gate".to_string();
    invalid_self_pr_failed_gate.verification_layers[1].passed = false;

    let mut invalid_self_pr_confounded = self_pr_run.clone();
    invalid_self_pr_confounded.run_id = "selfpr-invalid-confounded".to_string();
    invalid_self_pr_confounded.attribution_verdict = AttributionVerdict::Confounded;

    let self_improve_response = SelfImproveResponse {
        runs: vec![self_pr_run.clone()],
        diagnosed_defects: 1,
        dry_run: false,
    };

    let provider_table: Vec<Value> = AcpProviderKind::ALL
        .iter()
        .map(|provider| {
            json!({
                "provider": provider,
                "wireName": provider.as_str(),
                "forbidCustomAgentFlag": provider.forbid_custom_agent_flag(),
                "defaultCapabilities": provider.default_capabilities()
            })
        })
        .collect();

    let doc = json!({
        "schemaVersion": "1.0",
        "sourceOfTruth": "crates/animus-protocol/src/{mesh,ai_memory,self_improve,daemon_api}.rs",
        "acpProviders": provider_table,
        "meshControlActions": MeshControlAction::ALL,
        "meshHostSummary": host_summary,
        "meshHostsResponse": hosts_response,
        "meshAgentsResponse": agents_response,
        "meshDispatchRequest": dispatch_request,
        "meshSessionControlRequest": session_control_request,
        "meshDispatchResponse": dispatch_response,
        "hotReloadRequest": hot_reload_request,
        "hotReloadReport": hot_reload_report,
        "aiMemoryFrame": memory_frame,
        "aiMemoryFrameInvalidCases": [
            invalid_frame_over_budget,
            invalid_frame_unordered_prefix
        ],
        "causalMemoryEdge": causal_edge,
        "skillIndexEntry": skill_entry,
        "memoryGraphResponse": memory_graph_response,
        "memoryDecayRequest": memory_decay_request,
        "memoryDecayReport": memory_decay_report,
        "selfImproveRequest": self_improve_request,
        "selfPrRun": self_pr_run,
        "selfPrRunInvalidCases": [
            invalid_self_pr_missing_gate,
            invalid_self_pr_failed_gate,
            invalid_self_pr_confounded
        ],
        "selfImproveResponse": self_improve_response
    });

    let loaded = assert_or_update_golden("v02-mesh-memory-evolve.json", &doc);

    // Verify all 6 AcpProviderKind values & mandatory Antigravity guardrail.
    let providers = loaded["acpProviders"].as_array().unwrap();
    assert_eq!(providers.len(), 6);
    for entry in providers {
        let kind: AcpProviderKind =
            serde_json::from_value(entry["provider"].clone()).expect("decode AcpProviderKind");
        assert_eq!(kind.as_str(), entry["wireName"].as_str().unwrap());
        assert_eq!(
            kind.forbid_custom_agent_flag(),
            entry["forbidCustomAgentFlag"].as_bool().unwrap()
        );
        if kind == AcpProviderKind::Antigravity {
            assert!(kind.forbid_custom_agent_flag());
        }
    }

    // Round-trip Mesh DTOs.
    let decoded_host: MeshHostSummary =
        serde_json::from_value(loaded["meshHostSummary"].clone()).expect("decode MeshHostSummary");
    assert_eq!(decoded_host, host_summary);

    let decoded_hosts_resp: MeshHostsResponse =
        serde_json::from_value(loaded["meshHostsResponse"].clone())
            .expect("decode MeshHostsResponse");
    assert_eq!(decoded_hosts_resp, hosts_response);

    let decoded_agents_resp: MeshAgentsResponse =
        serde_json::from_value(loaded["meshAgentsResponse"].clone())
            .expect("decode MeshAgentsResponse");
    assert_eq!(decoded_agents_resp, agents_response);

    let decoded_dispatch_req: MeshDispatchRequest =
        serde_json::from_value(loaded["meshDispatchRequest"].clone())
            .expect("decode MeshDispatchRequest");
    assert_eq!(decoded_dispatch_req, dispatch_request);

    let decoded_session_ctrl: MeshSessionControlRequest =
        serde_json::from_value(loaded["meshSessionControlRequest"].clone())
            .expect("decode MeshSessionControlRequest");
    assert_eq!(decoded_session_ctrl, session_control_request);

    let decoded_dispatch_resp: MeshDispatchResponse =
        serde_json::from_value(loaded["meshDispatchResponse"].clone())
            .expect("decode MeshDispatchResponse");
    assert_eq!(decoded_dispatch_resp, dispatch_response);
    assert_eq!(decoded_dispatch_resp.genui_cards.len(), 1);

    let decoded_reload_req: HotReloadRequest =
        serde_json::from_value(loaded["hotReloadRequest"].clone())
            .expect("decode HotReloadRequest");
    assert_eq!(decoded_reload_req, hot_reload_request);

    let decoded_reload_report: HotReloadReport =
        serde_json::from_value(loaded["hotReloadReport"].clone()).expect("decode HotReloadReport");
    assert_eq!(decoded_reload_report, hot_reload_report);

    // Round-trip AI Memory DTOs & validate budget/prefix-order invariants.
    let decoded_frame: AiMemoryFrame =
        serde_json::from_value(loaded["aiMemoryFrame"].clone()).expect("decode AiMemoryFrame");
    assert_eq!(decoded_frame, memory_frame);
    assert!(decoded_frame.validate_budget());
    assert_eq!(
        decoded_frame.prefix_hash,
        decoded_frame.compute_stable_prefix_hash()
    );

    let invalid_frames: Vec<AiMemoryFrame> =
        serde_json::from_value(loaded["aiMemoryFrameInvalidCases"].clone())
            .expect("decode invalid AiMemoryFrame cases");
    assert_eq!(invalid_frames.len(), 2);
    for invalid in &invalid_frames {
        assert!(
            !invalid.validate_budget(),
            "invalid frame must fail validate_budget(): {}",
            invalid.frame_id
        );
    }

    let decoded_edge: CausalMemoryEdge = serde_json::from_value(loaded["causalMemoryEdge"].clone())
        .expect("decode CausalMemoryEdge");
    assert_eq!(decoded_edge, causal_edge);
    assert!(decoded_edge.is_eligible_for_federated_promotion());

    let decoded_skill: SkillIndexEntry =
        serde_json::from_value(loaded["skillIndexEntry"].clone()).expect("decode SkillIndexEntry");
    assert_eq!(decoded_skill, skill_entry);

    let decoded_graph: MemoryGraphResponse =
        serde_json::from_value(loaded["memoryGraphResponse"].clone())
            .expect("decode MemoryGraphResponse");
    assert_eq!(decoded_graph, memory_graph_response);

    let decoded_decay_req: MemoryDecayRequest =
        serde_json::from_value(loaded["memoryDecayRequest"].clone())
            .expect("decode MemoryDecayRequest");
    assert_eq!(decoded_decay_req, memory_decay_request);

    let decoded_decay_report: MemoryDecayReport =
        serde_json::from_value(loaded["memoryDecayReport"].clone())
            .expect("decode MemoryDecayReport");
    assert_eq!(decoded_decay_report, memory_decay_report);

    // Round-trip Self-Improve DTOs & validate 4-layer gate + attribution invariant.
    let decoded_improve_req: SelfImproveRequest =
        serde_json::from_value(loaded["selfImproveRequest"].clone())
            .expect("decode SelfImproveRequest");
    assert_eq!(decoded_improve_req, self_improve_request);
    assert!(decoded_improve_req.dry_run);
    assert!(!decoded_improve_req.auto_open_pr);

    let decoded_self_pr: SelfPrRun =
        serde_json::from_value(loaded["selfPrRun"].clone()).expect("decode SelfPrRun");
    assert_eq!(decoded_self_pr, self_pr_run);
    assert!(decoded_self_pr.all_gates_passed());

    let invalid_runs: Vec<SelfPrRun> =
        serde_json::from_value(loaded["selfPrRunInvalidCases"].clone())
            .expect("decode invalid SelfPrRun cases");
    assert_eq!(invalid_runs.len(), 3);
    for invalid in &invalid_runs {
        assert!(
            !invalid.all_gates_passed(),
            "invalid SelfPrRun must fail all_gates_passed(): {}",
            invalid.run_id
        );
    }

    let decoded_improve_resp: SelfImproveResponse =
        serde_json::from_value(loaded["selfImproveResponse"].clone())
            .expect("decode SelfImproveResponse");
    assert_eq!(decoded_improve_resp, self_improve_response);
}

#[test]
fn golden_v03_noema_field_cipher() {
    // Deterministic TEST_VECTOR_ONLY keys for cross-language NOEMA-CIPHER v1 verification.
    let prime_ed_seed: [u8; 32] = [0x11; 32];
    let shadow_ed_seed: [u8; 32] = [0x22; 32];
    let fork_ed_seed: [u8; 32] = [0x33; 32];
    let prime_x_seed: [u8; 32] = [0x44; 32];
    let shadow_x_seed: [u8; 32] = [0x55; 32];
    let fork_x_seed: [u8; 32] = [0x66; 32];
    let init_eph_seed: [u8; 32] = [0x77; 32];
    let resp_eph_seed: [u8; 32] = [0x88; 32];
    let ratchet_dh_seed: [u8; 32] = [0x99; 32];

    let prime_ed_sk = SigningKey::from_bytes(&prime_ed_seed);
    let shadow_ed_sk = SigningKey::from_bytes(&shadow_ed_seed);
    let fork_ed_sk = SigningKey::from_bytes(&fork_ed_seed);

    let prime_x_sk = X25519StaticSecret::from(prime_x_seed);
    let shadow_x_sk = X25519StaticSecret::from(shadow_x_seed);
    let fork_x_sk = X25519StaticSecret::from(fork_x_seed);

    let prime_ed_pk_b64 = URL_SAFE_NO_PAD.encode(prime_ed_sk.verifying_key().to_bytes());
    let shadow_ed_pk_b64 = URL_SAFE_NO_PAD.encode(shadow_ed_sk.verifying_key().to_bytes());
    let fork_ed_pk_b64 = URL_SAFE_NO_PAD.encode(fork_ed_sk.verifying_key().to_bytes());

    let prime_x_pk_b64 = URL_SAFE_NO_PAD.encode(X25519PublicKey::from(&prime_x_sk).as_bytes());
    let shadow_x_pk_b64 = URL_SAFE_NO_PAD.encode(X25519PublicKey::from(&shadow_x_sk).as_bytes());
    let fork_x_pk_b64 = URL_SAFE_NO_PAD.encode(X25519PublicKey::from(&fork_x_sk).as_bytes());

    let field_root_id = "field-noema-golden-01".to_string();
    let cognitive_prefix_hash = sha256_hex(b"noema-cognitive-prefix-golden-v1");
    let task_lineage_hash = sha256_hex(b"noema-task-lineage-mitosis-001");

    // 1. Offline cryptographic lineage delegation chain (Prime -> Shadow, Prime -> Fork).
    let mut root_cert = LocusLineageCert {
        cert_id: "cert-noema-root-01".to_string(),
        field_root_id: field_root_id.clone(),
        locus_id: "locus-prime-01".to_string(),
        parent_locus_id: None,
        lineage_depth: 0,
        ed25519_public_key_b64: prime_ed_pk_b64.clone(),
        x25519_public_key_b64: prime_x_pk_b64.clone(),
        capabilities: LocusCapabilityMask::sovereign_full(),
        fencing_epoch: 7,
        revocation_epoch: 1,
        issued_at: "2026-06-01T12:00:00Z".to_string(),
        expires_at: "2026-07-01T12:00:00Z".to_string(),
        issuer_signature_b64: String::new(),
    };
    root_cert.issuer_signature_b64 = URL_SAFE_NO_PAD.encode(
        prime_ed_sk
            .sign(root_cert.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    let mut shadow_cert = LocusLineageCert {
        cert_id: "cert-noema-shadow-01".to_string(),
        field_root_id: field_root_id.clone(),
        locus_id: "locus-shadow-01".to_string(),
        parent_locus_id: Some("locus-prime-01".to_string()),
        lineage_depth: 1,
        ed25519_public_key_b64: shadow_ed_pk_b64.clone(),
        x25519_public_key_b64: shadow_x_pk_b64.clone(),
        capabilities: LocusCapabilityMask::shadow_standby(),
        fencing_epoch: 7,
        revocation_epoch: 1,
        issued_at: "2026-06-01T12:00:05Z".to_string(),
        expires_at: "2026-07-01T12:00:05Z".to_string(),
        issuer_signature_b64: String::new(),
    };
    shadow_cert.issuer_signature_b64 = URL_SAFE_NO_PAD.encode(
        prime_ed_sk
            .sign(shadow_cert.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    let fork_caps = LocusCapabilityMask {
        can_spawn: false,
        can_promote_prime: false,
        can_read_memory: true,
        can_mutate_code: true,
        can_hot_upgrade: false,
    };
    let mut fork_cert = LocusLineageCert {
        cert_id: "cert-noema-fork-01".to_string(),
        field_root_id: field_root_id.clone(),
        locus_id: "locus-fork-01".to_string(),
        parent_locus_id: Some("locus-prime-01".to_string()),
        lineage_depth: 1,
        ed25519_public_key_b64: fork_ed_pk_b64.clone(),
        x25519_public_key_b64: fork_x_pk_b64.clone(),
        capabilities: fork_caps,
        fencing_epoch: 7,
        revocation_epoch: 1,
        issued_at: "2026-06-01T12:00:10Z".to_string(),
        expires_at: "2026-07-01T12:00:10Z".to_string(),
        issuer_signature_b64: String::new(),
    };
    fork_cert.issuer_signature_b64 = URL_SAFE_NO_PAD.encode(
        prime_ed_sk
            .sign(fork_cert.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    // Invalid privilege-escalation child certificate attempting to amplify Shadow's mask.
    let mut invalid_escalated_cert = LocusLineageCert {
        cert_id: "cert-noema-escalated-invalid".to_string(),
        field_root_id: field_root_id.clone(),
        locus_id: "locus-rogue-01".to_string(),
        parent_locus_id: Some("locus-shadow-01".to_string()),
        lineage_depth: 2,
        ed25519_public_key_b64: fork_ed_pk_b64.clone(),
        x25519_public_key_b64: fork_x_pk_b64.clone(),
        capabilities: LocusCapabilityMask {
            can_mutate_code: true,
            ..LocusCapabilityMask::shadow_standby()
        },
        fencing_epoch: 7,
        revocation_epoch: 1,
        issued_at: "2026-06-01T12:00:15Z".to_string(),
        expires_at: "2026-07-01T12:00:15Z".to_string(),
        issuer_signature_b64: String::new(),
    };
    invalid_escalated_cert.issuer_signature_b64 = URL_SAFE_NO_PAD.encode(
        shadow_ed_sk
            .sign(invalid_escalated_cert.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    // 2. Mutual ephemeral X25519 + Ed25519 NSRP handshake with reserved PQ KEM slot.
    let init_eph_sk = X25519StaticSecret::from(init_eph_seed);
    let resp_eph_sk = X25519StaticSecret::from(resp_eph_seed);
    let init_eph_pk = X25519PublicKey::from(&init_eph_sk);
    let resp_eph_pk = X25519PublicKey::from(&resp_eph_sk);
    let ratchet_dh_pk = X25519PublicKey::from(&X25519StaticSecret::from(ratchet_dh_seed));

    let mut handshake_init = NoemaHandshakeInit {
        protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
        session_id: "nsrp-sess-golden-01".to_string(),
        field_root_id: field_root_id.clone(),
        initiator_locus_id: "locus-prime-01".to_string(),
        responder_locus_id: "locus-shadow-01".to_string(),
        fencing_epoch: 7,
        cognitive_prefix_hash: cognitive_prefix_hash.clone(),
        ephemeral_x25519_pk_b64: URL_SAFE_NO_PAD.encode(init_eph_pk.as_bytes()),
        hybrid_pq_kem_slot: Some("ml-kem-768-slot-reserved".to_string()),
        initiator_lineage_chain: vec![root_cert.clone()],
        nonce_b64: URL_SAFE_NO_PAD.encode([0x10u8; 16]),
        signature_b64: String::new(),
    };
    handshake_init.signature_b64 = URL_SAFE_NO_PAD.encode(
        prime_ed_sk
            .sign(handshake_init.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    let transcript_input = format!(
        "{}\n{}",
        handshake_init.canonical_signing_string(),
        URL_SAFE_NO_PAD.encode(resp_eph_pk.as_bytes())
    );
    let transcript_hash_hex = sha256_hex(transcript_input.as_bytes());

    let mut handshake_ack = NoemaHandshakeAck {
        protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
        session_id: handshake_init.session_id.clone(),
        field_root_id: field_root_id.clone(),
        responder_locus_id: "locus-shadow-01".to_string(),
        initiator_locus_id: "locus-prime-01".to_string(),
        fencing_epoch: 7,
        cognitive_prefix_hash: cognitive_prefix_hash.clone(),
        ephemeral_x25519_pk_b64: URL_SAFE_NO_PAD.encode(resp_eph_pk.as_bytes()),
        hybrid_pq_kem_slot: Some("ml-kem-768-slot-reserved".to_string()),
        responder_lineage_chain: vec![root_cert.clone(), shadow_cert.clone()],
        transcript_hash_hex: transcript_hash_hex.clone(),
        signature_b64: String::new(),
    };
    handshake_ack.signature_b64 = URL_SAFE_NO_PAD.encode(
        shadow_ed_sk
            .sign(handshake_ack.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    // 3. Relay-blind ChaCha20-Poly1305 cognitive envelope bound to epoch & cognitive prefix AAD.
    let shared_secret_init = init_eph_sk.diffie_hellman(&resp_eph_pk);
    let shared_secret_resp = resp_eph_sk.diffie_hellman(&init_eph_pk);
    assert_eq!(shared_secret_init.as_bytes(), shared_secret_resp.as_bytes());

    let hkdf = Hkdf::<Sha256>::new(
        Some(transcript_hash_hex.as_bytes()),
        shared_secret_init.as_bytes(),
    );
    let mut aead_key = [0u8; 32];
    hkdf.expand(b"noema-cipher/v1/ratchet-step-1", &mut aead_key)
        .expect("HKDF expand 32-byte ChaCha20-Poly1305 key");

    let aead_nonce_bytes: [u8; NOEMA_AEAD_NONCE_BYTES] = [
        0x4e, 0x4f, 0x45, 0x4d, 0x41, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    ];
    let plaintext =
        r#"{"kind":"mitosis_checkpoint","activeSessions":3,"cognitivePrefix":"verified"}"#;

    let mut sealed_envelope = NoemaSealedEnvelope {
        protocol: NOEMA_CIPHER_PROTOCOL.to_string(),
        envelope_id: "env-noema-ckpt-001".to_string(),
        field_root_id: field_root_id.clone(),
        session_id: handshake_init.session_id.clone(),
        sender_locus_id: "locus-prime-01".to_string(),
        receiver_locus_id: "locus-shadow-01".to_string(),
        fencing_epoch: 7,
        ratchet_step: 1,
        dh_ratchet_pk_b64: Some(URL_SAFE_NO_PAD.encode(ratchet_dh_pk.as_bytes())),
        cognitive_prefix_hash: cognitive_prefix_hash.clone(),
        task_lineage_hash,
        nonce_b64: URL_SAFE_NO_PAD.encode(aead_nonce_bytes),
        ciphertext_b64: String::new(),
        aad_digest_hex: String::new(),
        sent_at: "2026-06-01T12:01:00Z".to_string(),
    };
    let aad_canonical = sealed_envelope.compute_aad_canonical();
    sealed_envelope.aad_digest_hex = sealed_envelope.compute_aad_digest_hex();

    let cipher = ChaCha20Poly1305::new(&aead_key.into());
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&aead_nonce_bytes),
            Payload {
                msg: plaintext.as_bytes(),
                aad: aad_canonical.as_bytes(),
            },
        )
        .expect("encrypt deterministic NSRP test envelope");
    sealed_envelope.ciphertext_b64 = URL_SAFE_NO_PAD.encode(&ciphertext);

    let mut invalid_env_protocol = sealed_envelope.clone();
    invalid_env_protocol.envelope_id = "env-invalid-protocol".to_string();
    invalid_env_protocol.protocol = "legacy-bearer/v0".to_string();

    let mut invalid_env_prefix = sealed_envelope.clone();
    invalid_env_prefix.envelope_id = "env-invalid-prefix".to_string();
    invalid_env_prefix.cognitive_prefix_hash = "short-non-hex".to_string();

    let mut invalid_env_empty_ct = sealed_envelope.clone();
    invalid_env_empty_ct.envelope_id = "env-invalid-empty-ciphertext".to_string();
    invalid_env_empty_ct.ciphertext_b64 = String::new();

    let envelope_ack = NoemaEnvelopeAck {
        envelope_id: sealed_envelope.envelope_id.clone(),
        accepted: true,
        receiver_locus_id: "locus-shadow-01".to_string(),
        fencing_epoch: 7,
        ratchet_step: 1,
        relay_blind: true,
        decrypted_summary: Some("mitosis_checkpoint verified (3 active sessions)".to_string()),
    };

    // 4. Monotonic Fencing Epoch sovereignty leases.
    let mut shadow_lease = SovereigntyLease {
        lease_id: "lease-noema-epoch-08".to_string(),
        field_root_id: field_root_id.clone(),
        holder_locus_id: "locus-shadow-01".to_string(),
        previous_prime_id: Some("locus-prime-01".to_string()),
        fencing_epoch: 8,
        issued_at: "2026-06-01T12:01:02Z".to_string(),
        expires_at: "2026-06-01T12:11:02Z".to_string(),
        reason: "Living Mitosis shadow assumes ActingPrime sovereignty".to_string(),
        signature_b64: String::new(),
    };
    shadow_lease.signature_b64 = URL_SAFE_NO_PAD.encode(
        prime_ed_sk
            .sign(shadow_lease.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    let mut reclaimed_lease = SovereigntyLease {
        lease_id: "lease-noema-epoch-09".to_string(),
        field_root_id: field_root_id.clone(),
        holder_locus_id: "locus-prime-01".to_string(),
        previous_prime_id: Some("locus-shadow-01".to_string()),
        fencing_epoch: 9,
        issued_at: "2026-06-01T12:01:05Z".to_string(),
        expires_at: "2026-06-01T12:31:05Z".to_string(),
        reason: "Upgraded primary reclaimed Prime sovereignty after encrypted delta sync"
            .to_string(),
        signature_b64: String::new(),
    };
    reclaimed_lease.signature_b64 = URL_SAFE_NO_PAD.encode(
        shadow_ed_sk
            .sign(reclaimed_lease.canonical_signing_string().as_bytes())
            .to_bytes(),
    );

    // 5. Polycentric locus descriptors.
    let prime_locus = NoemaLocusDescriptor {
        locus_id: "locus-prime-01".to_string(),
        field_root_id: field_root_id.clone(),
        entity_name: ANIMUS_ENTITY_SPECIES.to_string(),
        host_id: "prime-01.example.com".to_string(),
        role: LocusRole::Prime,
        fencing_epoch: 9,
        lineage_depth: 0,
        parent_locus_id: None,
        ed25519_public_key_b64: prime_ed_pk_b64,
        x25519_public_key_b64: prime_x_pk_b64,
        bind_addr: Some("127.0.0.1:17421".to_string()),
        uds_path: Some("/tmp/animus-golden-home/.animus-dev/run/noema-prime-01.sock".to_string()),
        pid: Some(42001),
        version: ANIMUS_VERSION.to_string(),
        cognitive_prefix_hash: cognitive_prefix_hash.clone(),
        ratchet_step: 2,
        active_sessions: 3,
        healthy: true,
        capabilities: LocusCapabilityMask::sovereign_full(),
        spawned_at: "2026-06-01T12:00:00Z".to_string(),
        last_heartbeat_at: "2026-06-01T12:01:05Z".to_string(),
    };

    let shadow_locus = NoemaLocusDescriptor {
        locus_id: "locus-shadow-01".to_string(),
        field_root_id: field_root_id.clone(),
        entity_name: ANIMUS_ENTITY_SPECIES.to_string(),
        host_id: "shadow-01.example.com".to_string(),
        role: LocusRole::Standby,
        fencing_epoch: 9,
        lineage_depth: 1,
        parent_locus_id: Some("locus-prime-01".to_string()),
        ed25519_public_key_b64: shadow_ed_pk_b64,
        x25519_public_key_b64: shadow_x_pk_b64,
        bind_addr: Some("127.0.0.1:17431".to_string()),
        uds_path: Some("/tmp/animus-golden-home/.animus-dev/run/noema-shadow-01.sock".to_string()),
        pid: Some(42002),
        version: ANIMUS_VERSION.to_string(),
        cognitive_prefix_hash: cognitive_prefix_hash.clone(),
        ratchet_step: 2,
        active_sessions: 0,
        healthy: true,
        capabilities: LocusCapabilityMask::shadow_standby(),
        spawned_at: "2026-06-01T12:00:05Z".to_string(),
        last_heartbeat_at: "2026-06-01T12:01:05Z".to_string(),
    };

    let fork_locus = NoemaLocusDescriptor {
        locus_id: "locus-fork-01".to_string(),
        field_root_id: field_root_id.clone(),
        entity_name: ANIMUS_ENTITY_SPECIES.to_string(),
        host_id: "prime-01.example.com".to_string(),
        role: LocusRole::Fork,
        fencing_epoch: 9,
        lineage_depth: 1,
        parent_locus_id: Some("locus-prime-01".to_string()),
        ed25519_public_key_b64: fork_ed_pk_b64,
        x25519_public_key_b64: fork_x_pk_b64,
        bind_addr: None,
        uds_path: None,
        pid: None,
        version: ANIMUS_VERSION.to_string(),
        cognitive_prefix_hash,
        ratchet_step: 1,
        active_sessions: 1,
        healthy: true,
        capabilities: fork_caps,
        spawned_at: "2026-06-01T12:00:10Z".to_string(),
        last_heartbeat_at: "2026-06-01T12:01:05Z".to_string(),
    };

    // 6. Living Mitosis zero-downtime upgrade request, succeeded run, rollback run & invalid runs.
    let mitosis_request = MitosisUpgradeRequest {
        target_version: Some("0.3.0".to_string()),
        target_host_id: Some("shadow-01.example.com".to_string()),
        target_binary_path: Some("/usr/local/bin/animus-daemon-dev".to_string()),
        simulate_candidate_failure: false,
        keep_shadow_standby: true,
        reason: Some("Zero-downtime Animus Living Mitosis hot upgrade".to_string()),
    };

    let mitosis_run = MitosisUpgradeRun {
        run_id: "mitosis-golden-001".to_string(),
        field_root_id: field_root_id.clone(),
        stage: MitosisStage::PrimaryReclaimed,
        primary_locus_id: "locus-prime-01".to_string(),
        shadow_locus_id: Some("locus-shadow-01".to_string()),
        active_sovereign_locus_id: "locus-prime-01".to_string(),
        start_epoch: 7,
        current_epoch: 9,
        checkpoint_envelope_id: Some(sealed_envelope.envelope_id.clone()),
        delta_envelope_id: Some("env-noema-delta-002".to_string()),
        dropped_requests: 0,
        handover_latency_ms: 18,
        rolled_back: false,
        steps: vec![
            MitosisStepRecord {
                stage: MitosisStage::Preparing,
                timestamp: "2026-06-01T12:01:00Z".to_string(),
                detail: "Snapshot cognitive frame and verify shadow target host".to_string(),
                fencing_epoch: 7,
                duration_ms: 4,
            },
            MitosisStepRecord {
                stage: MitosisStage::ShadowSpawning,
                timestamp: "2026-06-01T12:01:00Z".to_string(),
                detail: "Spawned standby shadow locus with attenuated LineageCert".to_string(),
                fencing_epoch: 7,
                duration_ms: 12,
            },
            MitosisStepRecord {
                stage: MitosisStage::CheckpointStreaming,
                timestamp: "2026-06-01T12:01:01Z".to_string(),
                detail: "Streamed relay-blind NSRP ChaCha20-Poly1305 checkpoint envelope"
                    .to_string(),
                fencing_epoch: 7,
                duration_ms: 9,
            },
            MitosisStepRecord {
                stage: MitosisStage::ShadowVerifying,
                timestamp: "2026-06-01T12:01:01Z".to_string(),
                detail: "Shadow verified cognitivePrefixHash and session state parity".to_string(),
                fencing_epoch: 7,
                duration_ms: 5,
            },
            MitosisStepRecord {
                stage: MitosisStage::ShadowActingPrime,
                timestamp: "2026-06-01T12:01:02Z".to_string(),
                detail: "Issued SovereigntyLease epoch=8 to locus-shadow-01".to_string(),
                fencing_epoch: 8,
                duration_ms: 6,
            },
            MitosisStepRecord {
                stage: MitosisStage::PrimaryUpgrading,
                timestamp: "2026-06-01T12:01:03Z".to_string(),
                detail: "Upgraded primary binary while shadow served all live traffic".to_string(),
                fencing_epoch: 8,
                duration_ms: 420,
            },
            MitosisStepRecord {
                stage: MitosisStage::DeltaSyncBack,
                timestamp: "2026-06-01T12:01:04Z".to_string(),
                detail: "Synced encrypted delta envelope env-noema-delta-002 back to primary"
                    .to_string(),
                fencing_epoch: 8,
                duration_ms: 7,
            },
            MitosisStepRecord {
                stage: MitosisStage::PrimaryReclaimed,
                timestamp: "2026-06-01T12:01:05Z".to_string(),
                detail: "Primary reclaimed sovereignty at epoch=9 with 0 dropped requests"
                    .to_string(),
                fencing_epoch: 9,
                duration_ms: 5,
            },
        ],
        started_at: "2026-06-01T12:01:00Z".to_string(),
        updated_at: "2026-06-01T12:01:05Z".to_string(),
        summary: "Living Mitosis completed with 0 dropped requests across epochs 7->8->9"
            .to_string(),
    };

    let mitosis_rollback_run = MitosisUpgradeRun {
        run_id: "mitosis-golden-rollback-002".to_string(),
        field_root_id: field_root_id.clone(),
        stage: MitosisStage::RolledBackToShadow,
        primary_locus_id: "locus-prime-01".to_string(),
        shadow_locus_id: Some("locus-shadow-01".to_string()),
        active_sovereign_locus_id: "locus-shadow-01".to_string(),
        start_epoch: 9,
        current_epoch: 10,
        checkpoint_envelope_id: Some("env-noema-ckpt-003".to_string()),
        delta_envelope_id: None,
        dropped_requests: 0,
        handover_latency_ms: 11,
        rolled_back: true,
        steps: vec![MitosisStepRecord {
            stage: MitosisStage::RolledBackToShadow,
            timestamp: "2026-06-01T12:05:00Z".to_string(),
            detail: "Candidate primary failed readiness probe; shadow retained ActingPrime"
                .to_string(),
            fencing_epoch: 10,
            duration_ms: 11,
        }],
        started_at: "2026-06-01T12:04:55Z".to_string(),
        updated_at: "2026-06-01T12:05:00Z".to_string(),
        summary: "Zero-downtime failover retained ActingPrime sovereignty on shadow locus"
            .to_string(),
    };

    let mut invalid_mitosis_dropped = mitosis_run.clone();
    invalid_mitosis_dropped.run_id = "mitosis-invalid-dropped".to_string();
    invalid_mitosis_dropped.dropped_requests = 1;

    let mut invalid_mitosis_aborted = mitosis_run.clone();
    invalid_mitosis_aborted.run_id = "mitosis-invalid-aborted".to_string();
    invalid_mitosis_aborted.stage = MitosisStage::Aborted;

    // 7. Spawn, Promote, Retire & Topology API envelopes.
    let spawn_request = LocusSpawnRequest {
        count: 16,
        role: LocusRole::Fork,
        target_host_id: Some("prime-01.example.com".to_string()),
        parent_locus_id: Some("locus-prime-01".to_string()),
        spawn_os_process: false,
        capabilities: Some(fork_caps),
    };
    let spawn_response = LocusSpawnResponse {
        field_root_id: field_root_id.clone(),
        fencing_epoch: 9,
        spawned: vec![fork_locus.clone()],
        total_active_loci: 3,
    };

    let promote_request = LocusPromoteRequest {
        reason: Some("Promote verified shadow to Prime sovereignty".to_string()),
        drain_previous_prime: true,
    };
    let promote_response = LocusPromoteResponse {
        lease: reclaimed_lease.clone(),
        new_prime: prime_locus.clone(),
        previous_prime: Some(shadow_locus.clone()),
    };

    let retire_request = LocusRetireRequest {
        reason: Some("Scale down completed research fork".to_string()),
        drain_active_sessions: true,
    };
    let mut retired_fork = fork_locus.clone();
    retired_fork.role = LocusRole::Retired;
    retired_fork.active_sessions = 0;
    let retire_response = LocusRetireResponse {
        retired: retired_fork,
        fencing_epoch: 9,
        remaining_active_loci: 2,
    };

    let topology_response = NoemaTopologyResponse {
        entity_name: ANIMUS_ENTITY_SPECIES.to_string(),
        field_root_id: field_root_id.clone(),
        protocol: ANIMUS_CIPHER_PROTOCOL.to_string(),
        current_fencing_epoch: 9,
        prime_locus_id: "locus-prime-01".to_string(),
        loci: vec![prime_locus, shadow_locus, fork_locus],
        active_lease: Some(reclaimed_lease.clone()),
        mitosis_runs: vec![mitosis_run.clone()],
        total_parallel_loci: 3,
        max_lineage_depth: 1,
    };

    let doc = json!({
        "schemaVersion": "1.0",
        "sourceOfTruth": "crates/animus-protocol/src/noema.rs",
        "warning": "TEST_VECTOR_ONLY — deterministic Animus Polycentric Field & Animus Sovereign Cipher (noema-cipher/v1) test vectors; NEVER use in production",
        "constants": {
            "cipherProtocol": ANIMUS_CIPHER_PROTOCOL,
            "entitySpecies": ANIMUS_ENTITY_SPECIES,
            "lineageCertDomain": NOEMA_LINEAGE_CERT_DOMAIN,
            "handshakeInitDomain": NOEMA_HANDSHAKE_INIT_DOMAIN,
            "handshakeAckDomain": NOEMA_HANDSHAKE_ACK_DOMAIN,
            "sovereigntyLeaseDomain": NOEMA_SOVEREIGNTY_LEASE_DOMAIN,
            "envelopeAadDomain": NOEMA_ENVELOPE_AAD_DOMAIN,
            "aeadNonceBytes": NOEMA_AEAD_NONCE_BYTES
        },
        "locusRoles": LocusRole::ALL,
        "mitosisStages": MitosisStage::ALL,
        "capabilityPresets": {
            "sovereignFull": LocusCapabilityMask::sovereign_full(),
            "shadowStandby": LocusCapabilityMask::shadow_standby()
        },
        "lineageCertChain": [root_cert.clone(), shadow_cert.clone(), fork_cert.clone()],
        "invalidLineageEscalationCert": invalid_escalated_cert,
        "handshakeInit": handshake_init,
        "handshakeAck": handshake_ack,
        "sealedEnvelope": sealed_envelope,
        "sealedEnvelopeTestPlaintext": plaintext,
        "sealedEnvelopeAadCanonical": aad_canonical,
        "invalidSealedEnvelopes": [
            invalid_env_protocol,
            invalid_env_prefix,
            invalid_env_empty_ct
        ],
        "envelopeAck": envelope_ack,
        "sovereigntyLeases": {
            "shadowActing": shadow_lease,
            "primaryReclaimed": reclaimed_lease
        },
        "mitosisUpgradeRequest": mitosis_request,
        "mitosisUpgradeRun": mitosis_run,
        "mitosisRollbackRun": mitosis_rollback_run,
        "invalidMitosisRuns": [
            invalid_mitosis_dropped,
            invalid_mitosis_aborted
        ],
        "locusSpawnRequest": spawn_request,
        "locusSpawnResponse": spawn_response,
        "locusPromoteRequest": promote_request,
        "locusPromoteResponse": promote_response,
        "locusRetireRequest": retire_request,
        "locusRetireResponse": retire_response,
        "noemaTopologyResponse": topology_response
    });

    let loaded = assert_or_update_golden("v03-noema-field-cipher.json", &doc);

    // Verify all 7 LocusRole variants & 10 MitosisStage variants.
    let decoded_roles: Vec<LocusRole> =
        serde_json::from_value(loaded["locusRoles"].clone()).expect("decode LocusRole list");
    assert_eq!(decoded_roles, LocusRole::ALL);

    let decoded_stages: Vec<MitosisStage> =
        serde_json::from_value(loaded["mitosisStages"].clone()).expect("decode MitosisStage list");
    assert_eq!(decoded_stages, MitosisStage::ALL);

    // Verify monotonic capability attenuation & Ed25519 lineage signatures.
    let decoded_certs: Vec<LocusLineageCert> =
        serde_json::from_value(loaded["lineageCertChain"].clone())
            .expect("decode LocusLineageCert chain");
    assert_eq!(decoded_certs.len(), 3);
    assert!(decoded_certs[1]
        .validate_delegation_from(&decoded_certs[0])
        .is_ok());
    assert!(decoded_certs[2]
        .validate_delegation_from(&decoded_certs[0])
        .is_ok());
    assert!(decoded_certs[1]
        .capabilities
        .is_subset_of(&decoded_certs[0].capabilities));
    assert!(!decoded_certs[0]
        .capabilities
        .is_subset_of(&decoded_certs[1].capabilities));

    let root_vk_bytes: [u8; 32] = URL_SAFE_NO_PAD
        .decode(&decoded_certs[0].ed25519_public_key_b64)
        .expect("decode root ed25519 pk")
        .try_into()
        .expect("32-byte ed25519 pk");
    let root_vk = VerifyingKey::from_bytes(&root_vk_bytes).expect("valid root ed25519 pk");
    for cert in &decoded_certs {
        let sig_bytes: [u8; 64] = URL_SAFE_NO_PAD
            .decode(&cert.issuer_signature_b64)
            .expect("decode cert signature")
            .try_into()
            .expect("64-byte ed25519 sig");
        assert!(
            root_vk
                .verify(
                    cert.canonical_signing_string().as_bytes(),
                    &Signature::from_bytes(&sig_bytes),
                )
                .is_ok(),
            "lineage cert '{}' Ed25519 signature must verify",
            cert.cert_id
        );
    }

    let decoded_escalated: LocusLineageCert =
        serde_json::from_value(loaded["invalidLineageEscalationCert"].clone())
            .expect("decode invalid escalated LocusLineageCert");
    assert!(!decoded_escalated
        .capabilities
        .is_subset_of(&decoded_certs[1].capabilities));
    assert!(decoded_escalated
        .validate_delegation_from(&decoded_certs[1])
        .is_err());

    // Round-trip NSRP Handshake Init/Ack and verify mutual Ed25519 signatures.
    let decoded_init: NoemaHandshakeInit =
        serde_json::from_value(loaded["handshakeInit"].clone()).expect("decode NoemaHandshakeInit");
    assert!(decoded_init.validate_header().is_ok());
    assert!(decoded_init.hybrid_pq_kem_slot.is_some());
    let init_sig_bytes: [u8; 64] = URL_SAFE_NO_PAD
        .decode(&decoded_init.signature_b64)
        .expect("decode init sig")
        .try_into()
        .expect("64-byte sig");
    assert!(root_vk
        .verify(
            decoded_init.canonical_signing_string().as_bytes(),
            &Signature::from_bytes(&init_sig_bytes),
        )
        .is_ok());

    let decoded_ack: NoemaHandshakeAck =
        serde_json::from_value(loaded["handshakeAck"].clone()).expect("decode NoemaHandshakeAck");
    assert!(decoded_ack.validate_header().is_ok());
    let shadow_vk_bytes: [u8; 32] = URL_SAFE_NO_PAD
        .decode(&decoded_certs[1].ed25519_public_key_b64)
        .expect("decode shadow ed25519 pk")
        .try_into()
        .expect("32-byte pk");
    let shadow_vk = VerifyingKey::from_bytes(&shadow_vk_bytes).expect("valid shadow pk");
    let ack_sig_bytes: [u8; 64] = URL_SAFE_NO_PAD
        .decode(&decoded_ack.signature_b64)
        .expect("decode ack sig")
        .try_into()
        .expect("64-byte sig");
    assert!(shadow_vk
        .verify(
            decoded_ack.canonical_signing_string().as_bytes(),
            &Signature::from_bytes(&ack_sig_bytes),
        )
        .is_ok());

    // Round-trip NoemaSealedEnvelope, verify header, AEAD decrypt & tamper rejection.
    let decoded_env: NoemaSealedEnvelope = serde_json::from_value(loaded["sealedEnvelope"].clone())
        .expect("decode NoemaSealedEnvelope");
    assert!(decoded_env.validate_envelope_header().is_ok());
    assert_eq!(
        decoded_env.aad_digest_hex,
        decoded_env.compute_aad_digest_hex()
    );
    let ct_bytes = URL_SAFE_NO_PAD
        .decode(&decoded_env.ciphertext_b64)
        .expect("decode ciphertext");
    let nonce_bytes = URL_SAFE_NO_PAD
        .decode(&decoded_env.nonce_b64)
        .expect("decode nonce");
    let decrypted = cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: ct_bytes.as_slice(),
                aad: decoded_env.compute_aad_canonical().as_bytes(),
            },
        )
        .expect("decrypt relay-blind NSRP envelope");
    assert_eq!(
        String::from_utf8(decrypted).expect("valid UTF-8 plaintext"),
        loaded["sealedEnvelopeTestPlaintext"].as_str().unwrap()
    );

    // Tampering with fencingEpoch in AAD must break AEAD authentication.
    let mut tampered_env = decoded_env.clone();
    tampered_env.fencing_epoch += 1;
    assert!(
        cipher
            .decrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: ct_bytes.as_slice(),
                    aad: tampered_env.compute_aad_canonical().as_bytes(),
                },
            )
            .is_err(),
        "tampered fencingEpoch AAD must fail ChaCha20-Poly1305 verification"
    );

    // Reject malformed envelope headers (protocol, prefix hash, empty ciphertext).
    let invalid_envs: Vec<NoemaSealedEnvelope> =
        serde_json::from_value(loaded["invalidSealedEnvelopes"].clone())
            .expect("decode invalid envelopes");
    assert_eq!(invalid_envs.len(), 3);
    for bad in &invalid_envs {
        assert!(
            bad.validate_envelope_header().is_err(),
            "invalid envelope must be rejected: {}",
            bad.envelope_id
        );
    }

    // Verify monotonic SovereigntyLease supersession & Ed25519 signatures.
    let decoded_shadow_lease: SovereigntyLease =
        serde_json::from_value(loaded["sovereigntyLeases"]["shadowActing"].clone())
            .expect("decode shadow SovereigntyLease");
    let decoded_reclaimed_lease: SovereigntyLease =
        serde_json::from_value(loaded["sovereigntyLeases"]["primaryReclaimed"].clone())
            .expect("decode reclaimed SovereigntyLease");
    assert!(decoded_reclaimed_lease.supersedes(&decoded_shadow_lease));
    assert!(!decoded_shadow_lease.supersedes(&decoded_reclaimed_lease));

    // Verify Living Mitosis zero-downtime invariants (positive & negative).
    let decoded_mitosis: MitosisUpgradeRun =
        serde_json::from_value(loaded["mitosisUpgradeRun"].clone())
            .expect("decode MitosisUpgradeRun");
    assert!(decoded_mitosis.is_zero_downtime());
    assert_eq!(decoded_mitosis.steps.len(), 8);

    let decoded_rollback: MitosisUpgradeRun =
        serde_json::from_value(loaded["mitosisRollbackRun"].clone())
            .expect("decode rollback MitosisUpgradeRun");
    assert!(decoded_rollback.is_zero_downtime());
    assert!(decoded_rollback.rolled_back);

    let invalid_mitosis: Vec<MitosisUpgradeRun> =
        serde_json::from_value(loaded["invalidMitosisRuns"].clone())
            .expect("decode invalid MitosisUpgradeRuns");
    assert_eq!(invalid_mitosis.len(), 2);
    for bad_run in &invalid_mitosis {
        assert!(
            !bad_run.is_zero_downtime(),
            "invalid mitosis run must fail is_zero_downtime(): {}",
            bad_run.run_id
        );
    }

    // Round-trip API envelopes & verify unbounded parallel spawning count (count=16).
    let decoded_spawn_req: LocusSpawnRequest =
        serde_json::from_value(loaded["locusSpawnRequest"].clone())
            .expect("decode LocusSpawnRequest");
    assert!(decoded_spawn_req.validate().is_ok());
    assert_eq!(decoded_spawn_req.count, 16);

    let decoded_spawn_resp: LocusSpawnResponse =
        serde_json::from_value(loaded["locusSpawnResponse"].clone())
            .expect("decode LocusSpawnResponse");
    assert_eq!(decoded_spawn_resp.total_active_loci, 3);

    let decoded_promote_req: LocusPromoteRequest =
        serde_json::from_value(loaded["locusPromoteRequest"].clone())
            .expect("decode LocusPromoteRequest");
    assert!(decoded_promote_req.drain_previous_prime);

    let decoded_promote_resp: LocusPromoteResponse =
        serde_json::from_value(loaded["locusPromoteResponse"].clone())
            .expect("decode LocusPromoteResponse");
    assert_eq!(decoded_promote_resp.lease, decoded_reclaimed_lease);

    let decoded_retire_req: LocusRetireRequest =
        serde_json::from_value(loaded["locusRetireRequest"].clone())
            .expect("decode LocusRetireRequest");
    assert!(decoded_retire_req.drain_active_sessions);

    let decoded_retire_resp: LocusRetireResponse =
        serde_json::from_value(loaded["locusRetireResponse"].clone())
            .expect("decode LocusRetireResponse");
    assert_eq!(decoded_retire_resp.retired.role, LocusRole::Retired);

    let decoded_env_ack: NoemaEnvelopeAck =
        serde_json::from_value(loaded["envelopeAck"].clone()).expect("decode NoemaEnvelopeAck");
    assert!(decoded_env_ack.accepted);
    assert!(decoded_env_ack.relay_blind);

    let decoded_topology: NoemaTopologyResponse =
        serde_json::from_value(loaded["noemaTopologyResponse"].clone())
            .expect("decode NoemaTopologyResponse");
    assert_eq!(decoded_topology, topology_response);
    assert_eq!(ANIMUS_ENTITY_SPECIES, "Animus");
    assert_eq!(NOEMA_ENTITY_SPECIES, ANIMUS_ENTITY_SPECIES);
    assert_eq!(ANIMUS_CIPHER_PROTOCOL, NOEMA_CIPHER_PROTOCOL);
    assert_eq!(decoded_topology.entity_name, ANIMUS_ENTITY_SPECIES);
    assert_eq!(decoded_topology.protocol, ANIMUS_CIPHER_PROTOCOL);
    assert_eq!(decoded_topology.loci.len(), 3);

    // Zeroize ephemeral key material used during golden vector verification.
    aead_key.zeroize();
    assert_eq!(aead_key, [0u8; 32]);
}
