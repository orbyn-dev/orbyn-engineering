use serde_json::json;

use super::*;

#[test]
fn acp_inclusive_input_splits_cache_without_double_counting() {
    let raw = json!({
        "inputTokens": 1000,
        "outputTokens": 200,
        "cachedInputTokens": 600,
        "cacheCreationTokens": 150,
        "reasoningTokens": 40
    });
    let parsed = parse_usage(Provider::Acp, &raw).expect("acp usage");
    assert_eq!(parsed.tokens.input, Some(250));
    assert_eq!(parsed.tokens.cache_read, Some(600));
    assert_eq!(parsed.tokens.cache_write, Some(150));
    assert_eq!(parsed.tokens.prompt, Some(1000));
    assert_eq!(parsed.tokens.output, Some(200));
    assert_eq!(parsed.tokens.reasoning, Some(40));
    assert_eq!(parsed.tokens.total(), Some(1200));
    assert!((parsed.tokens.cache_hit().unwrap() - 0.6).abs() < 1e-9);
}

#[test]
fn opencode_inclusive_input_and_cost_usd_parsed_without_double_counting() {
    let raw = json!({
        "inputTokens": 9229,
        "outputTokens": 100,
        "tokens": 9329,
        "cacheReadTokens": 486,
        "cacheWriteTokens": 5,
        "reasoningTokens": 20,
        "costUsd": 0.0123
    });
    let parsed = parse_usage(Provider::from_harness("opencode"), &raw).expect("opencode usage");
    assert_eq!(parsed.tokens.input, Some(8738));
    assert_eq!(parsed.tokens.cache_read, Some(486));
    assert_eq!(parsed.tokens.cache_write, Some(5));
    assert_eq!(parsed.tokens.prompt, Some(9229));
    assert_eq!(parsed.tokens.total(), Some(9329));
    assert_eq!(parsed.reported_cost, Some(0.0123));
    assert_eq!(parsed.reported_currency.as_deref(), Some("USD"));
}

#[test]
fn reported_cost_reads_cost_usd_and_total_cost_usd() {
    let with_total_cost_usd = json!({
        "input_tokens": 100,
        "output_tokens": 20,
        "total_cost_usd": 0.045
    });
    let parsed = parse_usage(Provider::Anthropic, &with_total_cost_usd).expect("anthropic");
    assert_eq!(parsed.reported_cost, Some(0.045));
    assert_eq!(parsed.reported_currency.as_deref(), Some("USD"));

    let with_cost_usd = json!({
        "inputTokens": 100,
        "outputTokens": 20,
        "cost_usd": 0.02
    });
    let parsed = parse_usage(Provider::Acp, &with_cost_usd).expect("acp");
    assert_eq!(parsed.reported_cost, Some(0.02));
    assert_eq!(parsed.reported_currency.as_deref(), Some("USD"));
}

#[test]
fn pi_disjoint_usage_preserves_cache_and_cost() {
    let raw = json!({
        "inputTokens": 100,
        "outputTokens": 40,
        "cacheRead": 500,
        "cacheWrite": 50,
        "cost": { "total": 0.005 }
    });
    let parsed = parse_usage(Provider::Pi, &raw).expect("pi usage");
    assert_eq!(parsed.tokens.input, Some(100));
    assert_eq!(parsed.tokens.cache_read, Some(500));
    assert_eq!(parsed.tokens.cache_write, Some(50));
    assert_eq!(parsed.tokens.prompt, Some(650));
    assert_eq!(parsed.tokens.total(), Some(690));
    assert_eq!(parsed.reported_cost, Some(0.005));
}

#[test]
fn deepseek_supports_both_snake_case_api_and_camel_case_acp() {
    let direct = json!({
        "prompt_tokens": 1000,
        "completion_tokens": 200,
        "prompt_cache_hit_tokens": 750,
        "prompt_cache_miss_tokens": 250
    });
    let parsed_direct = parse_usage(Provider::DeepSeek, &direct).expect("direct");
    assert_eq!(parsed_direct.tokens.input, Some(250));
    assert_eq!(parsed_direct.tokens.cache_read, Some(750));
    assert_eq!(parsed_direct.tokens.cache_write, None);
    assert_eq!(parsed_direct.tokens.total(), Some(1200));

    let acp = json!({
        "inputTokens": 1000,
        "outputTokens": 200,
        "cachedInputTokens": 750,
        "cacheCreationTokens": 50,
        "reasoningTokens": 30
    });
    let parsed_acp = parse_usage(Provider::DeepSeek, &acp).expect("acp");
    assert_eq!(parsed_acp.tokens.input, Some(200));
    assert_eq!(parsed_acp.tokens.cache_read, Some(750));
    assert_eq!(parsed_acp.tokens.cache_write, Some(50));
    assert_eq!(parsed_acp.tokens.prompt, Some(1000));
    assert_eq!(parsed_acp.tokens.output, Some(200));
    assert_eq!(parsed_acp.tokens.reasoning, Some(30));
    assert_eq!(parsed_acp.tokens.total(), Some(1200));
}

#[test]
fn acp_disjoint_total_with_and_without_thought_tokens() {
    let with_thought = json!({
        "inputTokens": 1000,
        "outputTokens": 200,
        "cachedReadTokens": 600,
        "thoughtTokens": 50,
        "totalTokens": 1850
    });
    let parsed = parse_usage(Provider::Acp, &with_thought).expect("acp disjoint with thought");
    assert_eq!(parsed.tokens.input, Some(1000));
    assert_eq!(parsed.tokens.cache_read, Some(600));
    assert_eq!(parsed.tokens.prompt, Some(1600));
    assert_eq!(parsed.tokens.output, Some(200));
    assert_eq!(parsed.tokens.reasoning, Some(50));
    assert!(!parsed.tokens.reasoning_in_output);
    assert_eq!(parsed.tokens.total(), Some(1850));

    let without_thought = json!({
        "inputTokens": 1000,
        "outputTokens": 200,
        "cachedReadTokens": 600,
        "totalTokens": 1800
    });
    let parsed = parse_usage(Provider::Acp, &without_thought).expect("acp disjoint");
    assert_eq!(parsed.tokens.input, Some(1000));
    assert_eq!(parsed.tokens.cache_read, Some(600));
    assert_eq!(parsed.tokens.prompt, Some(1600));
    assert_eq!(parsed.tokens.output, Some(200));
    assert_eq!(parsed.tokens.total(), Some(1800));
}

#[test]
fn cursor_is_always_inclusive_even_when_total_tokens_equals_disjoint_sum() {
    // Recorded Cursor multi_turn.ndjson numbers: totalTokens == inputTokens + cachedInputTokens + outputTokens,
    // even though inputTokens already includes cachedInputTokens.
    let raw = json!({
        "inputTokens": 11667,
        "outputTokens": 21,
        "cachedInputTokens": 11616,
        "totalTokens": 23304
    });
    let parsed = parse_usage(Provider::Cursor, &raw).expect("cursor usage");
    assert_eq!(parsed.tokens.prompt, Some(11667));
    assert_eq!(parsed.tokens.input, Some(51));
    assert_eq!(parsed.tokens.cache_read, Some(11616));
    assert_eq!(parsed.tokens.output, Some(21));
    assert_eq!(parsed.tokens.total(), Some(11688));
}

#[test]
fn deepseek_explicit_disjoint_tag_works_with_and_without_total_tokens() {
    let with_total = json!({
        "inputTokens": 1000,
        "outputTokens": 200,
        "cacheReadTokens": 600,
        "cacheWriteTokens": 50,
        "totalTokens": 1850,
        "inputAccounting": "disjoint"
    });
    let parsed_with = parse_usage(Provider::DeepSeek, &with_total).expect("with totalTokens");
    assert_eq!(parsed_with.tokens.input, Some(1000));
    assert_eq!(parsed_with.tokens.cache_read, Some(600));
    assert_eq!(parsed_with.tokens.cache_write, Some(50));
    assert_eq!(parsed_with.tokens.prompt, Some(1650));
    assert_eq!(parsed_with.tokens.output, Some(200));
    assert_eq!(parsed_with.tokens.total(), Some(1850));

    let without_total = json!({
        "inputTokens": 1000,
        "outputTokens": 200,
        "cacheReadTokens": 600,
        "cacheWriteTokens": 50,
        "inputAccounting": "disjoint"
    });
    let parsed_without =
        parse_usage(Provider::DeepSeek, &without_total).expect("without totalTokens");
    assert_eq!(parsed_without.tokens.input, Some(1000));
    assert_eq!(parsed_without.tokens.cache_read, Some(600));
    assert_eq!(parsed_without.tokens.cache_write, Some(50));
    assert_eq!(parsed_without.tokens.prompt, Some(1650));
    assert_eq!(parsed_without.tokens.output, Some(200));
    assert_eq!(parsed_without.tokens.total(), Some(1850));
}
