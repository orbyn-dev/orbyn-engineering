//! Token-aware budget calculator for context handoffs.

/// Default token cap applied to rendered context handoff summaries.
pub const DEFAULT_HANDOFF_TOKEN_CAP: u64 = 16_000;
/// Lower bound for configured or environment-overridden handoff token caps.
pub const MIN_HANDOFF_TOKEN_CAP: u64 = 1_024;
/// Upper bound for configured or environment-overridden handoff token caps.
pub const MAX_HANDOFF_TOKEN_CAP: u64 = 64_000;
/// Hard upper bound in UTF-8 bytes for any rendered context handoff summary.
pub const MAX_HANDOFF_BYTES: usize = (MAX_HANDOFF_TOKEN_CAP as usize) * 4;
/// Fallback model context window when the provider has not reported one.
pub const FALLBACK_MODEL_WINDOW_TOKENS: u64 = 128_000;
/// Conservative token allowance reserved per attached image.
pub const IMAGE_ATTACHMENT_TOKENS: u64 = 8_192;
/// Conservative token allowance reserved per non-image attachment.
pub const FILE_ATTACHMENT_TOKENS: u64 = 4_096;
/// Minimum headroom reserved for the model's working output and tool calls.
pub const MIN_WORK_RESERVE_TOKENS: u64 = 16_000;

const TOKEN_CAP_ENV: &str = "ORBYN_CONTEXT_HANDOFF_TOKEN_CAP";

/// Resolves the handoff token cap from an explicit override or `ORBYN_CONTEXT_HANDOFF_TOKEN_CAP`,
/// falling back to `DEFAULT_HANDOFF_TOKEN_CAP` and clamping to `MIN_HANDOFF_TOKEN_CAP..=MAX_HANDOFF_TOKEN_CAP`.
pub fn resolve_handoff_token_cap(configured: Option<u64>) -> u64 {
    let env_raw = if configured.is_none() {
        std::env::var(TOKEN_CAP_ENV).ok()
    } else {
        None
    };
    resolve_handoff_token_cap_with_env(configured, env_raw.as_deref())
}

pub(crate) fn resolve_handoff_token_cap_with_env(
    configured: Option<u64>,
    env_raw: Option<&str>,
) -> u64 {
    let raw = configured
        .or_else(|| env_raw.and_then(|value| value.trim().parse::<u64>().ok()))
        .unwrap_or(DEFAULT_HANDOFF_TOKEN_CAP);
    raw.clamp(MIN_HANDOFF_TOKEN_CAP, MAX_HANDOFF_TOKEN_CAP)
}

/// Estimates token count using the conservative ceiling of 4 UTF-8 bytes per token.
pub fn estimate_tokens(text: &str) -> u64 {
    (text.len() as u64).div_ceil(4)
}

/// Inputs used to calculate how much budget remains for historical handoff context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandoffBudgetInput<'a> {
    pub model_window_tokens: Option<u64>,
    pub native_used_tokens: Option<u64>,
    pub prompt_text: &'a str,
    pub image_attachments: usize,
    pub other_attachments: usize,
    pub token_cap_override: Option<u64>,
}

/// Concrete byte and token budget allocated for rendering a handoff summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandoffBudget {
    pub available_tokens: u64,
    pub available_bytes: usize,
    pub model_window_tokens: u64,
    pub prompt_tokens: u64,
    pub attachment_tokens: u64,
    pub work_reserve_tokens: u64,
    pub native_used_tokens: u64,
    pub token_cap: u64,
}

/// Outcome of evaluating whether a handoff fits in the target session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoffBudgetOutcome {
    Fits(HandoffBudget),
    InsufficientRoomInCurrentSession {
        model_window_tokens: u64,
        native_used_tokens: u64,
        prompt_tokens: u64,
        attachment_tokens: u64,
        work_reserve_tokens: u64,
        fresh_session_budget: HandoffBudget,
    },
    PromptExceedsWindow {
        model_window_tokens: u64,
        prompt_tokens: u64,
        attachment_tokens: u64,
        required_tokens: u64,
    },
}

fn work_reserve(window: u64, measured_native: bool) -> u64 {
    let quarter = if measured_native {
        0
    } else {
        window.div_ceil(4)
    };
    MIN_WORK_RESERVE_TOKENS.max(quarter).min(window.div_ceil(2))
}

fn bytes_for_tokens(tokens: u64) -> usize {
    usize::try_from(tokens.saturating_mul(4))
        .unwrap_or(usize::MAX)
        .min(MAX_HANDOFF_BYTES)
}

fn build_fresh_budget(
    window: u64,
    prompt_tokens: u64,
    attachment_tokens: u64,
    token_cap: u64,
) -> HandoffBudget {
    let reserve = work_reserve(window, false);
    let committed = prompt_tokens
        .saturating_add(attachment_tokens)
        .saturating_add(reserve);
    let available_tokens = window.saturating_sub(committed).min(token_cap);
    HandoffBudget {
        available_tokens,
        available_bytes: bytes_for_tokens(available_tokens),
        model_window_tokens: window,
        prompt_tokens,
        attachment_tokens,
        work_reserve_tokens: reserve,
        native_used_tokens: 0,
        token_cap,
    }
}

/// Computes the handoff token and byte budget while never truncating `prompt_text`.
pub fn handoff_budget(input: &HandoffBudgetInput<'_>) -> HandoffBudgetOutcome {
    let window = input
        .model_window_tokens
        .unwrap_or(FALLBACK_MODEL_WINDOW_TOKENS);
    let prompt_tokens = estimate_tokens(input.prompt_text);
    let image_tokens = (input.image_attachments as u64).saturating_mul(IMAGE_ATTACHMENT_TOKENS);
    let file_tokens = (input.other_attachments as u64).saturating_mul(FILE_ATTACHMENT_TOKENS);
    let attachment_tokens = image_tokens.saturating_add(file_tokens);
    let required_tokens = prompt_tokens.saturating_add(attachment_tokens);

    if required_tokens > window {
        return HandoffBudgetOutcome::PromptExceedsWindow {
            model_window_tokens: window,
            prompt_tokens,
            attachment_tokens,
            required_tokens,
        };
    }

    let token_cap = resolve_handoff_token_cap(input.token_cap_override);
    match input.native_used_tokens {
        Some(used) => {
            let reserve = work_reserve(window, true);
            let committed = used.saturating_add(required_tokens).saturating_add(reserve);
            if committed > window {
                let fresh_session_budget =
                    build_fresh_budget(window, prompt_tokens, attachment_tokens, token_cap);
                return HandoffBudgetOutcome::InsufficientRoomInCurrentSession {
                    model_window_tokens: window,
                    native_used_tokens: used,
                    prompt_tokens,
                    attachment_tokens,
                    work_reserve_tokens: reserve,
                    fresh_session_budget,
                };
            }
            let available_tokens = window.saturating_sub(committed).min(token_cap);
            HandoffBudgetOutcome::Fits(HandoffBudget {
                available_tokens,
                available_bytes: bytes_for_tokens(available_tokens),
                model_window_tokens: window,
                prompt_tokens,
                attachment_tokens,
                work_reserve_tokens: reserve,
                native_used_tokens: used,
                token_cap,
            })
        }
        None => HandoffBudgetOutcome::Fits(build_fresh_budget(
            window,
            prompt_tokens,
            attachment_tokens,
            token_cap,
        )),
    }
}
