use orbyn_contracts::{ProviderInstance, ThreadUsage};
use serde_json::json;

use super::RunUsageTotal;
use super::tests::{insert_run_at, open, record_running_at, thread};

/// Stored run usage keeps the actual connection (account) apart from the driver family, never
/// borrows the thread's current model, and never counts an undivided `used` reading as input.
#[test]
fn run_usage_totals_preserve_accounts_and_models_and_keep_unknown_splits() {
    let (_dir, store, project_id) = open();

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
    // Turn 2 supersedes turn 1 in the same session: input=250-80=170, cache_read=80, output=50.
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
    // A provider instance maps to the `codex` family but keeps `codex-work` as its account.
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

    // 2. Claude snake_case + fast tier. The run's raw usage names no model, so the thread's
    //    current model is NOT borrowed: the model stays `unknown`.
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
    // Older Claude run with a model the request itself names.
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

    // 4. ACP: `used` is context occupancy and adds no billable evidence; a bare total stays
    //    unknown-split, never input; `_local_acp`/instance map to the `acp` family with separate
    //    accounts; a custom ACP id keeps its own family and account.
    let local_acp_t = thread(&store, &project_id, "_local_acp", Some("acp-m1"));
    insert_run_at(
        &store,
        &local_acp_t,
        "_local_acp",
        None,
        "2026-12-04T16:00:00Z",
        &ThreadUsage {
            total_tokens: None,
            context_window: Some(200_000),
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
    // `used` must NOT trigger the fallback when real counters exist.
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

    let row = |engine: &str,
               account: &str,
               day: &str,
               model: &str,
               tier: &str,
               input,
               output,
               cache_read,
               cache_write,
               unknown| {
        RunUsageTotal {
            engine: engine.into(),
            account: account.into(),
            day: day.into(),
            model: model.into(),
            tier: tier.into(),
            input,
            output,
            cache_read,
            cache_write,
            unknown,
        }
    };

    // Account rows stay apart: codex (two turns) and codex-work (instance) are separate.
    let expected_since_dec04 = vec![
        row(
            "acp",
            "local-acp-inst",
            "2026-12-04",
            "acp-m1",
            "standard",
            0,
            0,
            0,
            0,
            150,
        ),
        row(
            "antigravity",
            "antigravity",
            "2026-12-04",
            "antigravity-m1",
            "flex",
            10,
            5,
            3,
            2,
            0,
        ),
        row(
            "claude",
            "claude-fast",
            "2026-12-04",
            "unknown",
            "fast",
            100,
            30,
            40,
            10,
            0,
        ),
        // Codex usage records name no model: the thread's current model is not borrowed.
        row(
            "codex",
            "codex",
            "2026-12-04",
            "unknown",
            "standard",
            185,
            60,
            85,
            0,
            0,
        ),
        row(
            "codex",
            "codex-work",
            "2026-12-04",
            "unknown",
            "standard",
            40,
            10,
            10,
            0,
            0,
        ),
        row(
            "fx",
            "fx",
            "2026-12-04",
            "fx-m1",
            "standard",
            10,
            5,
            3,
            2,
            0,
        ),
        row(
            "grok",
            "grok",
            "2026-12-04",
            "grok-m1",
            "other",
            10,
            5,
            3,
            2,
            0,
        ),
        row(
            "kimi",
            "kimi",
            "2026-12-04",
            "unknown",
            "standard",
            0,
            0,
            0,
            0,
            90,
        ),
        row(
            "kiro",
            "kiro",
            "2026-12-04",
            "kiro-m1",
            "priority",
            10,
            5,
            3,
            2,
            0,
        ),
        row("pi", "pi", "2026-12-04", "pi-m1", "batch", 10, 5, 3, 2, 0),
        row(
            "pi",
            "pi",
            "2026-12-04",
            "unknown",
            "standard",
            20,
            4,
            0,
            0,
            0,
        ),
    ];

    let mut expected_all = expected_since_dec04.clone();
    expected_all.insert(
        2,
        row(
            "claude",
            "claude",
            "2026-12-01",
            "claude-opus-4",
            "standard",
            50,
            20,
            0,
            0,
            0,
        ),
    );

    assert_eq!(store.run_usage_totals(None).unwrap(), expected_all);
    assert_eq!(
        store.run_usage_totals(Some("2026-12-04")).unwrap(),
        expected_since_dec04
    );
    // A `since` timestamp with a time component still keeps same-day rows at or after that time.
    let since_midday = store
        .run_usage_totals(Some("2026-12-04T12:00:00Z"))
        .unwrap();
    assert!(
        since_midday
            .iter()
            .any(|row| row.account == "codex-work" && row.day == "2026-12-04"),
        "expected same-day codex-work row at 12:00Z, got {since_midday:?}"
    );
    assert!(
        !since_midday.iter().any(|row| row.account == "claude-fast"),
        "earlier same-day row at 09:00Z should stay filtered by SQL"
    );
    assert!(
        store
            .run_usage_totals(Some("2026-12-05"))
            .unwrap()
            .is_empty()
    );

    // Cumulative per-thread aggregation resolves provider instances to their base `codex` driver.
    insert_run_at(
        &store,
        &codex_inst_t,
        "codex-work",
        Some("sess-inst"),
        "2026-12-04T12:05:00Z",
        &ThreadUsage {
            total_tokens: Some(150),
            context_window: None,
            raw: json!({
                "total": { "inputTokens": 120, "cachedInputTokens": 30, "outputTokens": 30, "totalTokens": 150 }
            }),
        },
    );
    let expected_inst = super::CumulativeTokens {
        tokens_in: Some(120),
        tokens_out: Some(30),
        tokens_cached: Some(30),
        tokens_total: Some(150),
    };
    assert_eq!(
        store.thread_cumulative_tokens(&codex_inst_t).unwrap(),
        expected_inst
    );
    assert_eq!(
        store
            .threads_cumulative_tokens(std::slice::from_ref(&codex_inst_t))
            .unwrap()
            .get(&codex_inst_t),
        Some(&expected_inst)
    );
}
