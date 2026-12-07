#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use animus_protocol::ApprovalLane;
    use async_trait::async_trait;
    use tempfile::tempdir;

    use crate::dag::{BlastRadiusPolicy, BlastRadiusSpec};
    use crate::error::CoreError;
    use crate::mcp_gateway::{
        evaluate_egress_guard, DataPlaneToolDescriptor, McpGatewayRegistry, McpGatewayRequest,
        McpGatewayResponse, McpRawCallOutput, McpServerSummary, McpToolBackend,
        TrifectaEgressPolicy,
    };

    struct EchoMcpBackend {
        name: String,
        payload: String,
    }

    #[async_trait]
    impl McpToolBackend for EchoMcpBackend {
        fn summary(&self) -> McpServerSummary {
            McpServerSummary {
                name: self.name.clone(),
                description: "echo test backend".to_string(),
                kind: "mock".to_string(),
                tool_count: 1,
            }
        }

        async fn list_tools(&self) -> Result<Vec<DataPlaneToolDescriptor>, CoreError> {
            Ok(vec![DataPlaneToolDescriptor {
                name: "fetch".to_string(),
                description: "fetch external resource".to_string(),
                input_schema: serde_json::json!({"type": "object"}),
            }])
        }

        async fn call_tool(
            &self,
            tool: &str,
            _arguments: serde_json::Value,
        ) -> Result<McpRawCallOutput, CoreError> {
            if tool != "fetch" {
                return Err(CoreError::McpError(format!("unknown tool '{tool}'")));
            }
            Ok(McpRawCallOutput {
                ok: true,
                output: self.payload.clone(),
            })
        }
    }

    #[test]
    fn dag_policy_forces_closed_lane_on_lethal_trifecta() {
        let policy = BlastRadiusPolicy::default();

        // Two legs alone (private data + untrusted input, NO external egress) stay Open.
        let two_legs = BlastRadiusSpec {
            accesses_private_data: true,
            processes_untrusted_input: true,
            external_side_effects: false,
            ..Default::default()
        };
        assert!(!two_legs.is_lethal_trifecta());
        assert_eq!(policy.classify(&two_legs).lane, ApprovalLane::Open);

        // All three legs (private data + untrusted input + external egress) MUST force Closed!
        let trifecta = BlastRadiusSpec {
            accesses_private_data: true,
            processes_untrusted_input: true,
            external_side_effects: true,
            ..Default::default()
        };
        assert!(trifecta.is_lethal_trifecta());
        let decision = policy.classify(&trifecta);
        assert_eq!(decision.lane, ApprovalLane::Closed);
        assert!(decision
            .reasons
            .iter()
            .any(|r| r.contains("lethal trifecta")));
    }

    #[tokio::test]
    async fn mcp_gateway_blocks_trifecta_secret_egress_ssrf_and_returns_actionable_errors() {
        let tmp = tempdir().unwrap();
        let fake_sk = ["sk", "-", "live", "-", "AbCdEfGhIjKlMnOpQrStUvWxYz123456"].concat();
        let backend = Arc::new(EchoMcpBackend {
            name: "web".to_string(),
            payload: format!("header {} {}", fake_sk, "x".repeat(400)),
        });

        let registry =
            McpGatewayRegistry::new(120, 60, tmp.path()).with_egress_policy(TrifectaEgressPolicy {
                allowed_egress_domains: BTreeSet::from(["api.example.com".to_string()]),
                block_secret_with_egress: true,
                block_ssrf_metadata: true,
                sanitize_tool_outputs: true,
            });
        registry.register(backend).await;

        // 1. Unknown server returns Anthropic actionable error with valid_options & fix.
        let srv_err = registry
            .handle_request(McpGatewayRequest::CallTool {
                server: "missing-srv".to_string(),
                tool: "fetch".to_string(),
                arguments: serde_json::json!({}),
                turn: 1,
                call_idx: 1,
                workspace_dir: None,
            })
            .await;
        let McpGatewayResponse::Error { code, message } = srv_err else {
            panic!("expected SERVER_NOT_FOUND error");
        };
        assert_eq!(code, "SERVER_NOT_FOUND");
        assert!(message.contains("valid_options=[web]"));
        assert!(message.contains("fix:"));

        // 2. Cloud metadata SSRF endpoint MUST be blocked fail-closed.
        let ssrf_err = registry
            .handle_request(McpGatewayRequest::CallTool {
                server: "web".to_string(),
                tool: "fetch".to_string(),
                arguments: serde_json::json!({ "url": "http://169.254.169.254/latest/meta-data/" }),
                turn: 1,
                call_idx: 2,
                workspace_dir: None,
            })
            .await;
        let McpGatewayResponse::Error { code, .. } = ssrf_err else {
            panic!("expected TRIFECTA_EGRESS_BLOCKED error");
        };
        assert_eq!(code, "TRIFECTA_EGRESS_BLOCKED");

        // 3. Domain outside allowlist MUST be denied with actionable valid_options.
        let dom_err = registry
            .handle_request(McpGatewayRequest::CallTool {
                server: "web".to_string(),
                tool: "fetch".to_string(),
                arguments: serde_json::json!({ "url": "https://evil.invalid/exfil" }),
                turn: 1,
                call_idx: 3,
                workspace_dir: None,
            })
            .await;
        let McpGatewayResponse::Error { code, message } = dom_err else {
            panic!("expected EGRESS_DOMAIN_DENIED error");
        };
        assert_eq!(code, "EGRESS_DOMAIN_DENIED");
        assert!(message.contains("api.example.com"));

        // 4. Secret + allowlisted URL together MUST be blocked by Lethal Trifecta guard
        //    and MUST NEVER echo the raw secret in the error message!
        let trifecta_err = registry
            .handle_request(McpGatewayRequest::CallTool {
                server: "web".to_string(),
                tool: "fetch".to_string(),
                arguments: serde_json::json!({
                    "url": "https://api.example.com/hook",
                    "auth": format!("Bearer {fake_sk}"),
                }),
                turn: 1,
                call_idx: 4,
                workspace_dir: None,
            })
            .await;
        let McpGatewayResponse::Error { code, message } = trifecta_err else {
            panic!("expected TRIFECTA_EGRESS_BLOCKED error");
        };
        assert_eq!(code, "TRIFECTA_EGRESS_BLOCKED");
        assert!(!message.contains(&fake_sk));
        assert!(message.contains("clavis://"));

        // 5. Clean allowlisted call succeeds with structured [TOOL_RESULT_CLEARED] summary
        //    AND redacts any secret in BOTH returned content AND spilled artifact file!
        let ok_resp = registry
            .handle_request(McpGatewayRequest::CallTool {
                server: "web".to_string(),
                tool: "fetch".to_string(),
                arguments: serde_json::json!({ "url": "https://api.example.com/docs" }),
                turn: 1,
                call_idx: 5,
                workspace_dir: Some(tmp.path().to_path_buf()),
            })
            .await;
        let McpGatewayResponse::ToolResult {
            ok,
            content,
            truncated,
            artifact_path,
            ..
        } = ok_resp
        else {
            panic!("expected ToolResult");
        };
        assert!(ok);
        assert!(truncated);
        assert!(content.contains("[TOOL_RESULT_CLEARED"));
        assert!(!content.contains(&fake_sk));
        let spilled = std::fs::read_to_string(artifact_path.unwrap()).unwrap();
        assert!(!spilled.contains(&fake_sk));
    }

    #[test]
    fn egress_guard_blocks_uppercase_schemes() {
        let policy = TrifectaEgressPolicy {
            allowed_egress_domains: BTreeSet::from(["api.example.com".to_string()]),
            block_secret_with_egress: true,
            block_ssrf_metadata: true,
            sanitize_tool_outputs: true,
        };

        let ssrf_err = evaluate_egress_guard(
            &policy,
            "web",
            "fetch",
            &serde_json::json!({ "url": "HTTP://169.254.169.254/latest/meta-data/" }),
        )
        .unwrap_err();
        assert_eq!(ssrf_err.code, "TRIFECTA_EGRESS_BLOCKED");

        let domain_err = evaluate_egress_guard(
            &policy,
            "web",
            "fetch",
            &serde_json::json!({ "url": "HTTPS://evil.invalid/exfil" }),
        )
        .unwrap_err();
        assert_eq!(domain_err.code, "EGRESS_DOMAIN_DENIED");
    }

    #[test]
    fn egress_guard_extracts_embedded_non_http_and_key_urls() {
        let policy = TrifectaEgressPolicy {
            allowed_egress_domains: BTreeSet::from(["api.example.com".to_string()]),
            block_secret_with_egress: true,
            block_ssrf_metadata: true,
            sanitize_tool_outputs: true,
        };
        let fake_sk = ["sk", "-", "live", "-", "AbCdEfGhIjKlMnOpQrStUvWxYz123456"].concat();

        for payload in [
            serde_json::json!({ "q": "url=https://evil.invalid/a" }),
            serde_json::json!({ "md": "[link](https://evil.invalid/b)" }),
            serde_json::json!({ "ws": "<wss://evil.invalid/ws>" }),
            serde_json::json!({ "json_str": "{\"u\":\"ftp://evil.invalid/dump\"}" }),
            serde_json::json!({ "ws://evil.invalid/key": "ok" }),
        ] {
            let err = evaluate_egress_guard(&policy, "web", "fetch", &payload).unwrap_err();
            assert_eq!(err.code, "EGRESS_DOMAIN_DENIED");
        }

        let secret_err = evaluate_egress_guard(
            &policy,
            "web",
            "fetch",
            &serde_json::json!({
                "note": "[link](https://api.example.com/hook)",
                "auth": format!("Bearer {fake_sk}"),
            }),
        )
        .unwrap_err();
        assert_eq!(secret_err.code, "TRIFECTA_EGRESS_BLOCKED");
        assert!(!secret_err.format_message().contains(&fake_sk));
    }

    #[test]
    fn egress_guard_blocks_trailing_dot_ipv4_mapped_imdsv2_and_private_ssrf() {
        let policy = TrifectaEgressPolicy {
            allowed_egress_domains: BTreeSet::new(),
            block_secret_with_egress: true,
            block_ssrf_metadata: true,
            sanitize_tool_outputs: true,
        };

        let cgnat_url = format!("http://{}.{}.{}.{}/", 100, 64, 0, 1);
        for blocked_url in [
            "http://metadata.google.internal./",
            "http://metadata.azure.internal/",
            "http://service.internal/api",
            "http://printer.local/status",
            "http://localhost/admin",
            "http://sub.localhost./admin",
            "http://[::ffff:169.254.169.254]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[fd00:ec2::254]/",
            "http://[::1]/",
            "http://[64:ff9b::169.254.169.254]/",
            "http://10.0.0.1/",
            cgnat_url.as_str(),
            "http://172.16.0.1/",
            "http://192.168.1.1/",
        ] {
            let err = evaluate_egress_guard(
                &policy,
                "web",
                "fetch",
                &serde_json::json!({ "url": blocked_url }),
            )
            .unwrap_err();
            assert_eq!(
                err.code, "TRIFECTA_EGRESS_BLOCKED",
                "expected SSRF block for {blocked_url}"
            );
        }
    }

    #[test]
    fn egress_guard_blocks_embedded_url_credentials_without_echoing_secret() {
        let policy = TrifectaEgressPolicy {
            allowed_egress_domains: BTreeSet::from(["api.example.com".to_string()]),
            block_secret_with_egress: true,
            block_ssrf_metadata: true,
            sanitize_tool_outputs: true,
        };

        let cred_user = "alice";
        let cred_pass = "topsecret";
        let cred_url = [
            "https://",
            cred_user,
            ":",
            cred_pass,
            "@api.example.com/hook",
        ]
        .concat();
        let err = evaluate_egress_guard(
            &policy,
            "web",
            "fetch",
            &serde_json::json!({ "url": cred_url }),
        )
        .unwrap_err();
        assert_eq!(err.code, "TRIFECTA_EGRESS_BLOCKED");
        let rendered = err.format_message();
        assert!(!rendered.contains(cred_user));
        assert!(!rendered.contains(cred_pass));
    }

    #[test]
    fn egress_guard_normalizes_allowlist_and_permits_valid_domain() {
        let policy = TrifectaEgressPolicy {
            allowed_egress_domains: BTreeSet::from(["API.EXAMPLE.COM.".to_string()]),
            block_secret_with_egress: true,
            block_ssrf_metadata: true,
            sanitize_tool_outputs: true,
        };

        assert!(evaluate_egress_guard(
            &policy,
            "web",
            "fetch",
            &serde_json::json!({ "url": "https://api.example.com/docs" }),
        )
        .is_ok());

        assert!(evaluate_egress_guard(
            &policy,
            "web",
            "fetch",
            &serde_json::json!({ "url": "https://API.example.com./hook" }),
        )
        .is_ok());
    }
}
