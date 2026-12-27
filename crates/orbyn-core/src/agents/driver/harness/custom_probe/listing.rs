//! Normalize only documented model fields. Discovery does not grant tool access.
use std::collections::BTreeSet;

use orbyn_harness::HarnessModelDetails;
use serde_json::Value;

use crate::agents::driver::harness::credentials::RedactedSecret;

fn capacity(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|n| (1..=u64::from(u32::MAX)).contains(n))
}

fn label<'a>(value: &'a Value, secret: Option<&str>) -> Option<&'a str> {
    let text = value.as_str()?.trim();
    (!text.is_empty()
        && text.len() <= 512
        && !text.chars().any(char::is_control)
        && !secret.is_some_and(|key| text.contains(key)))
    .then_some(text)
}

fn tags(value: &Value, secret: Option<&str>) -> Option<Vec<String>> {
    let items = value.as_array()?;
    if items.len() > 32 {
        return None;
    }
    let mut values = Vec::new();
    for item in items {
        let tag = label(item, secret)?;
        if tag.len() > 64
            || !tag
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return None;
        }
        if !values.iter().any(|v| v == tag) {
            values.push(tag.to_owned());
        }
    }
    Some(values)
}

fn details(row: &Value, id: &str, secret: Option<&str>) -> HarnessModelDetails {
    let messages = &row["api_capabilities"]["anthropic_messages"];
    let effort = &row["effort"];
    let effort_levels = tags(&effort["supported_levels"], secret);
    let default_effort = label(&effort["default_level"], secret)
        .filter(|v| {
            effort_levels
                .as_ref()
                .is_some_and(|levels| levels.iter().any(|s| s == *v))
        })
        .map(str::to_owned);
    let architecture = &row["architecture"];
    let params = tags(&row["supported_parameters"], secret);
    let supports = |name: &str, param: &str| {
        row[name]
            .as_bool()
            .or_else(|| params.as_ref()?.iter().any(|v| v == param).then_some(true))
    };
    HarnessModelDetails {
        id: id.to_owned(),
        name: label(&row["name"], secret).map(str::to_owned),
        context_window: capacity(&row["context_window"])
            .or_else(|| capacity(&row["context_length"])),
        max_input_tokens: capacity(&row["max_input_tokens"]),
        max_output_tokens: capacity(&row["max_output_tokens"])
            .or_else(|| capacity(&row["top_provider"]["max_completion_tokens"])),
        input_modalities: tags(&row["input_modalities"], secret)
            .or_else(|| tags(&architecture["input_modalities"], secret)),
        output_modalities: tags(&row["output_modalities"], secret)
            .or_else(|| tags(&architecture["output_modalities"], secret)),
        effort_levels,
        default_effort,
        supports_tools: supports("supports_tools", "tools"),
        supports_parallel_tools: supports("supports_parallel_tools", "parallel_tool_calls"),
        supports_streaming: row["supports_streaming"].as_bool(),
        supports_structured_output: supports("supports_structured_output", "structured_outputs"),
        supports_thinking: row["supports_thinking"].as_bool(),
        messages_system_prompt_update: label(&messages["system_prompt_update"], secret)
            .filter(|s| matches!(*s, "in-history" | "leading-only"))
            .map(str::to_owned),
        messages_tool_update: label(&messages["tool_update"], secret)
            .filter(|s| matches!(*s, "addition-only" | "leading-only"))
            .map(str::to_owned),
    }
}

pub(super) fn parse_discovered_models(
    body: &str,
    secret: Option<&RedactedSecret>,
) -> Result<Vec<HarnessModelDetails>, String> {
    let val = serde_json::from_str::<Value>(body)
        .map_err(|_| "models endpoint returned invalid JSON".to_owned())?;
    let secret = secret.map(RedactedSecret::expose).filter(|s| !s.is_empty());
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for row in val["data"].as_array().into_iter().flatten() {
        let Some(id) = label(&row["id"], secret) else {
            continue;
        };
        if seen.insert(id) {
            if models.len() == 8192 {
                return Err("Model listing exceeds 8192 unique models.".into());
            }
            models.push(details(row, id, secret));
        }
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retains_distinct_models_and_effort_without_certifying_tools() {
        let body = json!({"data":[
            {"id":"Vendor/A:fast","context_window":1048576,"max_output_tokens":393216,
             "input_modalities":["text","image"],"output_modalities":["text"],
             "effort":{"supported_levels":["low","high","max"],"default_level":"high"},
             "api_capabilities":{"anthropic_messages":{"tool_update":"addition-only","system_prompt_update":"in-history"}}},
            {"id":"Vendor/A:fast","context_window":1},
            {"id":"Vendor/A:slow","input_modalities":["text"],"supports_tools":false},
            {"id":"unknown"}
        ]});
        let rows = parse_discovered_models(&body.to_string(), None).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, "Vendor/A:fast");
        assert_eq!(rows[0].context_window, Some(1048576));
        assert_eq!(rows[0].max_output_tokens, Some(393216));
        assert_eq!(
            rows[0].input_modalities.as_ref().unwrap(),
            &["text", "image"]
        );
        assert_eq!(
            rows[0].effort_levels.as_ref().unwrap(),
            &["low", "high", "max"]
        );
        assert_eq!(rows[0].default_effort.as_deref(), Some("high"));
        assert_eq!(
            rows[0].messages_tool_update.as_deref(),
            Some("addition-only")
        );
        assert_eq!(rows[0].supports_tools, None);
        assert_eq!(rows[1].supports_tools, Some(false));
        assert_eq!(rows[1].effort_levels, None);
        assert_eq!(
            serde_json::to_value(&rows[2]).unwrap(),
            json!({"id":"unknown"})
        );
    }

    #[test]
    fn invalid_and_reflected_metadata_cannot_become_capabilities() {
        let secret = RedactedSecret::new("key-123");
        let body = json!({"data":[
            {"id":"echo-key-123"},
            {"id":"A","name":"key-123","input_modalities":["key-123"],
            "context_window":-5,"max_output_tokens":0,"supports_tools":"yes",
            "effort":{"supported_levels":["high"],"default_level":"max"}},
            {"id":"gateway","architecture":{"input_modalities":["text","image"]},
            "context_length":8192,"supported_parameters":["tools"]}
        ]});
        let rows = parse_discovered_models(&body.to_string(), Some(&secret)).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            serde_json::to_value(&rows[0]).unwrap(),
            json!({"id":"A","effort_levels":["high"]})
        );
        assert_eq!(rows[1].supports_tools, Some(true));
        assert_eq!(rows[1].context_window, Some(8192));
        assert_eq!(
            rows[1].input_modalities.as_ref().unwrap(),
            &["text", "image"]
        );
    }
}
