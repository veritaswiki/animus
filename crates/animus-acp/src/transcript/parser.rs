use serde_json::{Map, Value};

use super::{TranscriptEntry, TranscriptToolCall};

type JsonMap = Map<String, Value>;

pub(super) fn parse_record(line_number: usize, val: &Value) -> Option<TranscriptEntry> {
    let obj = val.as_object()?;
    let entry_type = first_str(&[obj], &["type", "stepType", "step_type"]);

    let scope = ["plannerResponse", "planner_response"]
        .into_iter()
        .find_map(|key| obj.get(key).and_then(Value::as_object))
        .unwrap_or(obj);

    let usage = ["usage", "usageMetadata"].into_iter().find_map(|key| {
        [scope, obj]
            .into_iter()
            .find_map(|map| map.get(key).and_then(Value::as_object))
    });

    let input_tokens = extract_u64(
        scope,
        usage,
        &["input_tokens", "inputTokens", "promptTokenCount"],
    );
    let cache_read_tokens = extract_u64(
        scope,
        usage,
        &[
            "cache_read_tokens",
            "cacheReadTokens",
            "cachedContentTokenCount",
        ],
    );
    let output_tokens = extract_u64(
        scope,
        usage,
        &["output_tokens", "outputTokens", "candidatesTokenCount"],
    );

    let model = first_str(&[scope, obj], &["model", "modelName"]);
    let thinking = first_str(&[scope, obj], &["thinking"]);
    let tool_calls = extract_tool_calls(scope, obj);

    if entry_type.is_none()
        && input_tokens == 0
        && cache_read_tokens == 0
        && output_tokens == 0
        && thinking.is_none()
        && tool_calls.is_empty()
    {
        return None;
    }

    Some(TranscriptEntry {
        line_number,
        entry_type,
        model,
        input_tokens,
        cache_read_tokens,
        output_tokens,
        thinking,
        tool_calls,
    })
}

fn first_str(maps: &[&JsonMap], keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| {
            maps.iter()
                .find_map(|map| map.get(*key).and_then(Value::as_str))
        })
        .map(ToString::to_string)
}

fn extract_u64(scope: &JsonMap, usage: Option<&JsonMap>, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|key| {
            scope
                .get(*key)
                .and_then(Value::as_u64)
                .or_else(|| usage.and_then(|u| u.get(*key)).and_then(Value::as_u64))
        })
        .unwrap_or(0)
}

fn extract_tool_calls(scope: &JsonMap, root: &JsonMap) -> Vec<TranscriptToolCall> {
    let raw_arr = [scope, root].into_iter().find_map(|map| {
        ["tool_calls", "toolCalls"]
            .into_iter()
            .find_map(|key| map.get(key).and_then(Value::as_array))
    });

    let Some(arr) = raw_arr else {
        return Vec::new();
    };

    arr.iter()
        .filter_map(|item| {
            let map = item.as_object()?;
            let id = first_str(&[map], &["id", "toolCallId"]).unwrap_or_default();
            let name = first_str(&[map], &["name", "toolName"]).unwrap_or_default();
            let args = ["args", "arguments", "argumentsJson"]
                .into_iter()
                .find_map(|key| map.get(key))
                .cloned()
                .unwrap_or(Value::Null);
            Some(TranscriptToolCall { id, name, args })
        })
        .collect()
}
