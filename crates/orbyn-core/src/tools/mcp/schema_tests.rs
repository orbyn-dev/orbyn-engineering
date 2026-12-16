//! Schema checks for Gemini / strict JSON Schema MCP consumers.

use serde_json::Value;

fn assert_gemini_safe_schema(tool: &str, value: &Value, path: &str) {
    match value {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("array") {
                assert!(
                    map.get("items").is_some_and(Value::is_object),
                    "{tool} at {path}: array schema must declare an object `items`"
                );
            }
            if let Some(variants) = map.get("enum").and_then(Value::as_array) {
                assert!(
                    !variants.iter().any(|item| item.as_str() == Some("")),
                    "{tool} at {path}: enum must not contain an empty string"
                );
            }
            for (key, child) in map {
                let next = format!("{path}.{key}");
                assert_gemini_safe_schema(tool, child, &next);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                let next = format!("{path}[{index}]");
                assert_gemini_safe_schema(tool, child, &next);
            }
        }
        _ => {}
    }
}

#[test]
fn all_mcp_tool_schemas_declare_array_items_and_non_empty_enums() {
    let controlled = orbyn_contracts::ComputerUseConfig {
        enabled: true,
        mode: orbyn_contracts::ComputerMode::Controlled,
        ..Default::default()
    };
    let tools = super::tool_list(true, true)
        .into_iter()
        .chain(super::code::specs())
        .chain(super::computer::computer_tool_specs(&controlled));
    for spec in tools {
        let name = spec["name"].as_str().unwrap_or("<unnamed>");
        let schema = &spec["inputSchema"];
        assert_gemini_safe_schema(name, schema, "inputSchema");
    }

    let find_prop = |tool_name: &str, prop: &str| -> Value {
        super::tool_list(true, true)
            .into_iter()
            .find(|spec| spec["name"] == tool_name)
            .unwrap()["inputSchema"]["properties"][prop]
            .clone()
    };
    assert_eq!(
        find_prop("orbyn_threads_create", "threads")["items"]["type"],
        "object"
    );
    assert_eq!(
        find_prop("orbyn_pull_guide_write", "stops")["items"]["type"],
        "object"
    );
    for (tool_name, prop) in [
        ("orbyn_track_files", "paths"),
        ("orbyn_thread_send", "attachment_ids"),
        ("orbyn_issue_create", "labels"),
        ("orbyn_issue_create", "assignees"),
    ] {
        assert_eq!(
            find_prop(tool_name, prop)["items"]["type"],
            "string",
            "{tool_name}.{prop}"
        );
    }
}
