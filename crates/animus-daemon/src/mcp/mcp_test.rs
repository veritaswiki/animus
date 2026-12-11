#[cfg(test)]
mod tests {
    use animus_protocol::config::MAX_CONTROL_PLANE_TOOLS;
    use animus_protocol::genui::CardSchema;
    use axum::http::{HeaderMap, HeaderValue};
    use serde_json::json;

    use super::super::tools::{arg_str, arg_str_or, summarize_card};
    use super::super::{
        control_plane_tools, estimate_schema_tokens, format_tool_result, session_header,
        MAX_CONTROL_PLANE_SCHEMA_TOKENS, MCP_PROTOCOL_VERSION, MCP_SESSION_HEADER,
    };

    #[test]
    fn control_plane_tools_satisfy_cap_and_token_budget() {
        let tools = control_plane_tools();
        assert!(tools.len() <= MAX_CONTROL_PLANE_TOOLS);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "animus_render_ui");
        assert_eq!(tools[1].name, "animus_control");

        let tokens = estimate_schema_tokens(&tools);
        assert!(tokens > 0);
        assert!(tokens < MAX_CONTROL_PLANE_SCHEMA_TOKENS);
        assert_eq!(estimate_schema_tokens(&[]), 0);
    }

    #[test]
    fn tool_descriptors_serialize_with_camel_case_wire_contract() {
        let tools = control_plane_tools();
        let encoded = serde_json::to_value(&tools).expect("serialize tools");
        let arr = encoded.as_array().expect("tools array");
        assert!(arr[0].get("inputSchema").is_some());
        assert!(arr[0].get("input_schema").is_none());
        assert_eq!(
            arr[0]["inputSchema"]["properties"]["widget"]["properties"]["template_uri"]["pattern"],
            "^ui://"
        );
        assert_eq!(
            arr[0]["inputSchema"]["properties"]["widget"]["properties"]["max_height_px"]["maximum"],
            1800
        );
        assert_eq!(arr[1]["inputSchema"]["required"], json!(["action"]));
        assert_eq!(MCP_PROTOCOL_VERSION, "2025-03-26");
        assert_eq!(MCP_SESSION_HEADER, "Mcp-Session-Id");
    }

    #[test]
    fn summarize_card_respects_title_headline_and_block_count_fallback() {
        let titled: CardSchema = serde_json::from_value(json!({
            "title": "Build Report",
            "blocks": []
        }))
        .expect("titled card");
        assert_eq!(summarize_card(&titled), "Build Report");

        let from_headline: CardSchema = serde_json::from_value(json!({
            "title": "   ",
            "blocks": [
                { "type": "summary", "headline": "All checks passed", "body": "ok" }
            ]
        }))
        .expect("headline fallback card");
        assert_eq!(summarize_card(&from_headline), "All checks passed");

        let blank_headline: CardSchema = serde_json::from_value(json!({
            "title": "",
            "blocks": [
                { "type": "summary", "headline": "  ", "body": "ok" }
            ]
        }))
        .expect("blank headline card");
        assert_eq!(summarize_card(&blank_headline), "CardSchema (1 block(s))");

        let empty: CardSchema = serde_json::from_value(json!({
            "blocks": []
        }))
        .expect("empty card");
        assert_eq!(summarize_card(&empty), "CardSchema (0 block(s))");
    }

    #[test]
    fn arg_extractors_and_headers_handle_malformed_and_missing_inputs() {
        let args = json!({
            "name": "animus_control",
            "num": 42,
            "nil": null
        });
        assert_eq!(arg_str(&args, "name"), Some("animus_control"));
        assert_eq!(arg_str(&args, "num"), None);
        assert_eq!(arg_str(&args, "nil"), None);
        assert_eq!(arg_str(&args, "missing"), None);
        assert_eq!(arg_str_or(&args, "num", "fallback"), "fallback");
        assert_eq!(arg_str_or(&json!(null), "name", "default"), "default");

        let mut headers = HeaderMap::new();
        assert_eq!(session_header(&headers), None);
        headers.insert(MCP_SESSION_HEADER, HeaderValue::from_static("mcp-abc123"));
        assert_eq!(session_header(&headers), Some("mcp-abc123"));

        let wrapped = format_tool_result(json!({"ui_artifact_id": "art-1"}));
        assert_eq!(wrapped["isError"], json!(false));
        assert_eq!(wrapped["structuredContent"]["ui_artifact_id"], "art-1");
        assert!(wrapped["content"][0]["text"]
            .as_str()
            .expect("text json")
            .contains("art-1"));
    }
}
