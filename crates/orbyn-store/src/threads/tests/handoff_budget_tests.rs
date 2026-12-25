//! Unit tests for token-aware handoff budget calculation.

use crate::threads::checkpoints::budget::{
    DEFAULT_HANDOFF_TOKEN_CAP, FALLBACK_MODEL_WINDOW_TOKENS, FILE_ATTACHMENT_TOKENS, HandoffBudget,
    HandoffBudgetInput, HandoffBudgetOutcome, IMAGE_ATTACHMENT_TOKENS, MAX_HANDOFF_BYTES,
    MAX_HANDOFF_TOKEN_CAP, MIN_HANDOFF_TOKEN_CAP, MIN_WORK_RESERVE_TOKENS, estimate_tokens,
    handoff_budget, resolve_handoff_token_cap_with_env,
};

#[test]
fn handoff_budget_cap_resolution_clamping_and_estimate_tokens() {
    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens("a"), 1);
    assert_eq!(estimate_tokens("abcd"), 1);
    assert_eq!(estimate_tokens("abcde"), 2);
    assert_eq!(estimate_tokens("🦀"), 1);
    assert_eq!(estimate_tokens("🦀a"), 2);

    assert_eq!(
        resolve_handoff_token_cap_with_env(None, None),
        DEFAULT_HANDOFF_TOKEN_CAP
    );
    assert_eq!(
        resolve_handoff_token_cap_with_env(Some(500), None),
        MIN_HANDOFF_TOKEN_CAP
    );
    assert_eq!(
        resolve_handoff_token_cap_with_env(Some(100_000), None),
        MAX_HANDOFF_TOKEN_CAP
    );
    assert_eq!(
        resolve_handoff_token_cap_with_env(Some(24_000), Some("4000")),
        24_000
    );
    assert_eq!(
        resolve_handoff_token_cap_with_env(None, Some(" 12000 ")),
        12_000
    );
    assert_eq!(
        resolve_handoff_token_cap_with_env(None, Some("100")),
        MIN_HANDOFF_TOKEN_CAP
    );
    assert_eq!(
        resolve_handoff_token_cap_with_env(None, Some("999999")),
        MAX_HANDOFF_TOKEN_CAP
    );
    assert_eq!(
        resolve_handoff_token_cap_with_env(None, Some("bad")),
        DEFAULT_HANDOFF_TOKEN_CAP
    );
}

#[test]
fn handoff_budget_calculates_window_attachments_work_reserve_and_error_outcomes() {
    let prompt = "Continue working on phase 2.";
    let prompt_tokens = estimate_tokens(prompt);
    let expected_attachments = 2 * IMAGE_ATTACHMENT_TOKENS + 3 * FILE_ATTACHMENT_TOKENS;
    assert_eq!(
        handoff_budget(&HandoffBudgetInput {
            model_window_tokens: None,
            native_used_tokens: None,
            prompt_text: prompt,
            image_attachments: 2,
            other_attachments: 3,
            token_cap_override: None,
        }),
        HandoffBudgetOutcome::Fits(HandoffBudget {
            available_tokens: DEFAULT_HANDOFF_TOKEN_CAP,
            available_bytes: (DEFAULT_HANDOFF_TOKEN_CAP as usize) * 4,
            model_window_tokens: FALLBACK_MODEL_WINDOW_TOKENS,
            prompt_tokens,
            attachment_tokens: expected_attachments,
            work_reserve_tokens: 32_000,
            native_used_tokens: 0,
            token_cap: DEFAULT_HANDOFF_TOKEN_CAP,
        })
    );

    assert_eq!(
        handoff_budget(&HandoffBudgetInput {
            model_window_tokens: Some(64_000),
            native_used_tokens: Some(40_000),
            prompt_text: "abcd",
            image_attachments: 0,
            other_attachments: 0,
            token_cap_override: Some(32_000),
        }),
        HandoffBudgetOutcome::Fits(HandoffBudget {
            available_tokens: 7_999,
            available_bytes: 7_999 * 4,
            model_window_tokens: 64_000,
            prompt_tokens: 1,
            attachment_tokens: 0,
            work_reserve_tokens: MIN_WORK_RESERVE_TOKENS,
            native_used_tokens: 40_000,
            token_cap: 32_000,
        })
    );

    assert_eq!(
        handoff_budget(&HandoffBudgetInput {
            model_window_tokens: Some(20_000),
            native_used_tokens: None,
            prompt_text: "abcd",
            image_attachments: 0,
            other_attachments: 0,
            token_cap_override: Some(64_000),
        }),
        HandoffBudgetOutcome::Fits(HandoffBudget {
            available_tokens: 9_999,
            available_bytes: 9_999 * 4,
            model_window_tokens: 20_000,
            prompt_tokens: 1,
            attachment_tokens: 0,
            work_reserve_tokens: 10_000,
            native_used_tokens: 0,
            token_cap: 64_000,
        })
    );

    let overflow = handoff_budget(&HandoffBudgetInput {
        model_window_tokens: Some(100_000),
        native_used_tokens: Some(85_000),
        prompt_text: &"x".repeat(4_000),
        image_attachments: 0,
        other_attachments: 0,
        token_cap_override: Some(32_000),
    });
    match overflow {
        HandoffBudgetOutcome::InsufficientRoomInCurrentSession {
            model_window_tokens,
            native_used_tokens,
            prompt_tokens,
            attachment_tokens,
            work_reserve_tokens,
            fresh_session_budget,
        } => {
            assert_eq!(model_window_tokens, 100_000);
            assert_eq!(native_used_tokens, 85_000);
            assert_eq!(prompt_tokens, 1_000);
            assert_eq!(attachment_tokens, 0);
            assert_eq!(work_reserve_tokens, 16_000);
            assert_eq!(fresh_session_budget.native_used_tokens, 0);
            assert_eq!(fresh_session_budget.work_reserve_tokens, 25_000);
            assert_eq!(fresh_session_budget.available_tokens, 32_000);
            assert_eq!(fresh_session_budget.available_bytes, 32_000 * 4);
        }
        other => panic!("expected InsufficientRoomInCurrentSession, got {other:?}"),
    }

    let oversized_prompt = "z".repeat(40_000);
    assert_eq!(
        handoff_budget(&HandoffBudgetInput {
            model_window_tokens: Some(16_000),
            native_used_tokens: Some(1_000),
            prompt_text: &oversized_prompt,
            image_attachments: 1,
            other_attachments: 0,
            token_cap_override: None,
        }),
        HandoffBudgetOutcome::PromptExceedsWindow {
            model_window_tokens: 16_000,
            prompt_tokens: 10_000,
            attachment_tokens: IMAGE_ATTACHMENT_TOKENS,
            required_tokens: 18_192,
        }
    );
    assert_eq!(oversized_prompt.len(), 40_000);

    // Token caps above 16K scale available_bytes up to MAX_HANDOFF_BYTES (256_000).
    assert_eq!(
        handoff_budget(&HandoffBudgetInput {
            model_window_tokens: Some(200_000),
            native_used_tokens: None,
            prompt_text: "abcd",
            image_attachments: 0,
            other_attachments: 0,
            token_cap_override: Some(64_000),
        }),
        HandoffBudgetOutcome::Fits(HandoffBudget {
            available_tokens: MAX_HANDOFF_TOKEN_CAP,
            available_bytes: MAX_HANDOFF_BYTES,
            model_window_tokens: 200_000,
            prompt_tokens: 1,
            attachment_tokens: 0,
            work_reserve_tokens: 50_000,
            native_used_tokens: 0,
            token_cap: MAX_HANDOFF_TOKEN_CAP,
        })
    );
}
