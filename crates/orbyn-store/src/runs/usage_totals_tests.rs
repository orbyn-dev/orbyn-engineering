use orbyn_contracts::{ProviderInstance, ThreadUsage};
use serde_json::json;

use super::RunUsageTotal;
use super::tests::{insert_run_at, open, record_running_at, thread};

#[test]
fn run_usage_totals_handles_codex_dedup_claude_camel_acp_instances_and_since() {
    let (_dir, store, project_id) = open();

    // Configure provider instances:
    // - `codex-work` -> `codex`
    // - `claude-fast` -> `claude`
    // - `local-acp-inst` -> `_local_acp` (mapped to `acp`)
    let instances = vec![
        ProviderInstance {
            id: "codex-work".into(),
            driver: "codex".into(),
            name: Some("Codex Work".into()),
            accent: None,
            enabled: true,
            program: None,
            args: vec![],
            auto_compact_window: None,
            ..Default::default()
        },
        ProviderInstance {
            id: "claude-fast".into(),
            driver: "claude".into(),
            name: Some("Claude Fast".into()),
            accent: None,
            enabled: true,
            program: None,
            args: vec![],
            auto_compact_window: None,
            ..Default::default()
        },
        ProviderInstance {
            id: "local-acp-inst".into(),
            driver: "_local_acp".into(),
            name: Some("Local ACP".into()),
            accent: None,
            enabled: true,
            program: Some("my-acp".into()),
            args: vec![],
            auto_compact_window: None,
            ..Default::default()
        },
    ];
    store
        .set_setting(
            "pref:provider_instances",
            &serde_json::to_string(&instances).unwrap(),
        )
        .unwrap();

    // 1. Codex cumulative session dedup + cachedInputTokens separation + `/last` fallback.
    let codex_t = thread(&store, &project_id, "codex", Some("gpt-5"));
    // Turn 1 in sess-1 (cumulative 120): should be superseded by Turn 2.
    insert_run_at(
        &store,
        &codex_t,
        "codex",
        Some("sess-1"),
        "2026-12-03T10:00:00Z",
        &ThreadUsage {
            total_tokens: Some(120),
            context_window: None,
            raw: json!({
                "total": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 },
                "last": { "inputTokens": 100, "cachedInputTokens": 40, "outputTokens": 20, "totalTokens": 120 }
            }),
        },
    );
    // Turn 2 in sess-1 (cumulative 300): input=250-80=170, cache_read=80, output=50.
    insert_run_at(
        &store,
        &codex_t,
        "codex",
        Some("sess-1"),
        "2026-12-04T10:00:00Z",
        &ThreadUsage {
            total_tokens: Some(300),
            context_window: None,
            raw: json!({
                "total": { "inputTokens": 250, "cachedInputTokens": 80, "outputTokens": 50, "totalTokens": 300 },
                "last": { "inputTokens": 150, "cachedInputTokens": 40, "outputTokens": 30, "totalTokens": 180 }
            }),
        },
    );
    // Sessionless `/last` turns sum directly.
    insert_run_at(
        &store,
        &codex_t,
        "codex",
        None,
        "2026-12-04T11:00:00Z",
        &ThreadUsage {
            total_tokens: Some(30),
            context_window: None,
            raw: json!({
                "total": { "inputTokens": 999, "outputTokens": 999 },
                "last": { "inputTokens": 20, "cachedInputTokens": 5, "outputTokens": 10 }
            }),
        },
    );
    // Codex provider instance maps to `codex` and also deduplicates by session.
    let codex_inst_t = thread(&store, &project_id, "codex-work", Some("gpt-5"));
    insert_run_at(
        &store,
        &codex_inst_t,
        "codex-work",
        Some("sess-inst"),
        "2026-12-04T12:00:00Z",
        &ThreadUsage {
            total_tokens: Some(60),
            context_window: None,
            raw: json!({
                "total": { "inputTokens": 50, "cachedInputTokens": 10, "outputTokens": 10 }
            }),
        },
    );

    // 2. Claude snake_case + fast tier + provider instance mapping.
    let claude_t = thread(&store, &project_id, "claude-fast", Some("claude-sonnet-4"));
    insert_run_at(
        &store,
        &claude_t,
        "claude-fast",
        None,
        "2026-12-04T09:00:00Z",
        &ThreadUsage {
            total_tokens: Some(180),
            context_window: None,
            raw: json!({
                "input_tokens": 100,
                "output_tokens": 30,
                "cache_read_input_tokens": 40,
                "cache_creation_input_tokens": 10,
                "speed": "fast",
                "service_tier": "standard"
            }),
        },
    );
    // Older Claude run (for `since` filtering test) with `"default"` tier -> `"standard"`.
    insert_run_at(
        &store,
        &claude_t,
        "claude",
        None,
        "2026-12-01T08:00:00Z",
        &ThreadUsage {
            total_tokens: Some(70),
            context_window: None,
            raw: json!({
                "input_tokens": 50,
                "output_tokens": 20,
                "service_tier": "default",
                "model": "claude-opus-4"
            }),
        },
    );

    // 3. camelCase engines (kiro, fx, pi, antigravity, grok).
    for (engine, model_key, tier_val) in [
        ("kiro", "modelId", "priority"),
        ("fx", "model_id", "auto"),
        ("pi", "model", "batch"),
        ("antigravity", "modelId", "flex"),
        ("grok", "model", "turbo"),
    ] {
        let t = thread(&store, &project_id, engine, None);
        let mut raw = json!({
            "inputTokens": 10,
            "outputTokens": 5,
            "cacheReadTokens": 3,
            "cacheWriteTokens": 2,
            "serviceTier": tier_val
        });
        raw[model_key] = json!(format!("{engine}-m1"));
        insert_run_at(
            &store,
            &t,
            engine,
            None,
            "2026-12-04T15:00:00Z",
            &ThreadUsage {
                total_tokens: Some(20),
                context_window: None,
                raw,
            },
        );
    }

    // 4. ACP fallback (`used` or `usage.total_tokens` -> `input` only when all 4 counters == 0)
    //    plus `_local_acp` -> `"acp"`, `local-acp-inst` -> `"acp"`, and custom ACP ID preservation.
    let local_acp_t = thread(&store, &project_id, "_local_acp", Some("acp-m1"));
    insert_run_at(
        &store,
        &local_acp_t,
        "_local_acp",
        None,
        "2026-12-04T16:00:00Z",
        &ThreadUsage {
            total_tokens: None,
            context_window: None,
            raw: json!({ "used": 250 }),
        },
    );
    let inst_acp_t = thread(&store, &project_id, "local-acp-inst", None);
    insert_run_at(
        &store,
        &inst_acp_t,
        "local-acp-inst",
        None,
        "2026-12-04T16:30:00Z",
        &ThreadUsage {
            total_tokens: Some(150),
            context_window: None,
            raw: json!({ "model": { "id": "acp-m1" } }),
        },
    );
    let custom_acp_t = thread(&store, &project_id, "kimi", None);
    insert_run_at(
        &store,
        &custom_acp_t,
        "kimi",
        None,
        "2026-12-04T17:00:00Z",
        &ThreadUsage {
            total_tokens: Some(90),
            context_window: None,
            raw: json!({ "tokens": 90 }),
        },
    );
    // Zero-token run should be skipped completely.
    insert_run_at(
        &store,
        &custom_acp_t,
        "kimi",
        None,
        "2026-12-04T17:30:00Z",
        &ThreadUsage {
            total_tokens: Some(0),
            context_window: None,
            raw: json!({}),
        },
    );
    // Running run without ended_at uses started_at.
    let running_t = thread(&store, &project_id, "pi", Some("pi-live"));
    record_running_at(
        &store,
        &running_t,
        "2026-12-04T18:00:00Z",
        &ThreadUsage {
            total_tokens: Some(12),
            context_window: None,
            raw: json!({ "inputTokens": 8, "outputTokens": 4 }),
        },
    );
    // ACP `used` / `total_tokens` fallback must NOT trigger when any of the 4 counters > 0.
    let non_fallback_t = thread(&store, &project_id, "pi", Some("pi-counted"));
    insert_run_at(
        &store,
        &non_fallback_t,
        "pi",
        None,
        "2026-12-04T18:30:00Z",
        &ThreadUsage {
            total_tokens: Some(999),
            context_window: None,
            raw: json!({ "inputTokens": 12, "used": 999 }),
        },
    );

    let expected_since_dec04 = vec![
        RunUsageTotal {
            engine: "acp".into(),
            day: "2026-12-04".into(),
            model: "acp-m1".into(),
            tier: "standard".into(),
            input: 400,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        },
        RunUsageTotal {
            engine: "antigravity".into(),
            day: "2026-12-04".into(),
            model: "antigravity-m1".into(),
            tier: "flex".into(),
            input: 10,
            output: 5,
            cache_read: 3,
            cache_write: 2,
        },
        RunUsageTotal {
            engine: "claude".into(),
            day: "2026-12-04".into(),
            model: "claude-sonnet-4".into(),
            tier: "fast".into(),
            input: 100,
            output: 30,
            cache_read: 40,
            cache_write: 10,
        },
        RunUsageTotal {
            engine: "codex".into(),
            day: "2026-12-04".into(),
            model: "gpt-5".into(),
            tier: "standard".into(),
            // sess-1: (250-80, 50, 80, 0) + last: (20-5, 10, 5, 0) + sess-inst: (50-10, 10, 10, 0)
            input: 170 + 15 + 40,
            output: 50 + 10 + 10,
            cache_read: 80 + 5 + 10,
            cache_write: 0,
        },
        RunUsageTotal {
            engine: "fx".into(),
            day: "2026-12-04".into(),
            model: "fx-m1".into(),
            tier: "standard".into(),
            input: 10,
            output: 5,
            cache_read: 3,
            cache_write: 2,
        },
        RunUsageTotal {
            engine: "grok".into(),
            day: "2026-12-04".into(),
            model: "grok-m1".into(),
            tier: "other".into(),
            input: 10,
            output: 5,
            cache_read: 3,
            cache_write: 2,
        },
        RunUsageTotal {
            engine: "kimi".into(),
            day: "2026-12-04".into(),
            model: "unknown".into(),
            tier: "standard".into(),
            input: 90,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        },
        RunUsageTotal {
            engine: "kiro".into(),
            day: "2026-12-04".into(),
            model: "kiro-m1".into(),
            tier: "priority".into(),
            input: 10,
            output: 5,
            cache_read: 3,
            cache_write: 2,
        },
        RunUsageTotal {
            engine: "pi".into(),
            day: "2026-12-04".into(),
            model: "pi-counted".into(),
            tier: "standard".into(),
            input: 12,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        },
        RunUsageTotal {
            engine: "pi".into(),
            day: "2026-12-04".into(),
            model: "pi-live".into(),
            tier: "standard".into(),
            input: 8,
            output: 4,
            cache_read: 0,
            cache_write: 0,
        },
        RunUsageTotal {
            engine: "pi".into(),
            day: "2026-12-04".into(),
            model: "pi-m1".into(),
            tier: "batch".into(),
            input: 10,
            output: 5,
            cache_read: 3,
            cache_write: 2,
        },
    ];

    let mut expected_all = expected_since_dec04.clone();
    expected_all.insert(
        2,
        RunUsageTotal {
            engine: "claude".into(),
            day: "2026-12-01".into(),
            model: "claude-opus-4".into(),
            tier: "standard".into(),
            input: 50,
            output: 20,
            cache_read: 0,
            cache_write: 0,
        },
    );

    assert_eq!(store.run_usage_totals(None).unwrap(), expected_all);
    assert_eq!(
        store.run_usage_totals(Some("2026-12-04")).unwrap(),
        expected_since_dec04
    );
    assert!(
        store
            .run_usage_totals(Some("2026-12-05"))
            .unwrap()
            .is_empty()
    );
}
