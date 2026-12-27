//! Pure, acyclic first-party model turn loop behind `orbyn-core`'s `EngineDriver`.

pub mod benchmark;
mod benchmark_eval;
pub mod context;
pub mod custom_endpoint;
pub mod event;
pub mod loop_runner;
pub mod model;
mod model_details;
pub mod optimizations;
pub mod protocol;
pub mod provider;
pub mod receipt;
pub mod responses;
pub mod scripted;
pub mod tools;
pub mod upstream_monitor;

pub use benchmark::{
    BenchmarkCorpus, BenchmarkSplit, BenchmarkTask, BenchmarkValidationError, ComparisonVerdict,
    ConfidenceInterval, DecisionThresholds, FailureCategory, GraderVerdict, PairedComparisonReport,
    RawTrialMetadata, RecordedTrial, RunComparisonMode, RuntimeKind, RuntimeProfile,
    SanitizedTrialRecord, TaskStratum, TrialObservation, TrialProvenance,
    evaluate_paired_comparison, grade_trial, is_pinned_model_revision, sanitize_trial_record,
};
pub use context::{
    AssembledContext, BudgetStopReason, CacheInputAccounting, CompactionOutcome, ContextBudget,
    ContextItem, ContextItemKind, NormalizedUsage, OmissionRecord, PriceCard, RunBudgetLimits,
    RunBudgetTracker, SummaryError, assemble_context, assemble_turn_context, compact_with_retry,
    invalidate_on_account_switch,
};
pub use custom_endpoint::{
    CapabilitySupport, CustomEndpointCapabilities, CustomEndpointError, CustomEndpointSpec,
    EndpointUrlMode, ResolvedDestinationPreview, is_forbidden_header_name, resolve_custom_endpoint,
    sanitize_extra_headers, validate_extra_headers,
};
pub use event::{HarnessError, HarnessEvent, TurnImage, TurnInput, TurnLimits, TurnOutcome};
pub use loop_runner::{run_turn, run_turn_with_host};
pub use model::{ModelChunk, ModelTransport};
pub use model_details::HarnessModelDetails;
pub use optimizations::{
    AblationDecision, AblationMetric, AblationReport, DEFAULT_MAX_PARALLEL_READS,
    MAX_CALL_AMPLIFICATION_BPS, OptimizationFlags, RollbackReason, StablePrefixInput,
    StablePrefixKey, StablePromptLayout, assemble_stable_prompt_layout, build_stable_prefix_key,
    canonicalize_json_value, canonicalize_tool_definitions, compare_ablation_candidate,
    compare_ablation_candidate_from_baseline, execute_step_proposals_with_barrier,
    is_read_only_tool, prune_non_protected_context, strip_volatile_timestamps,
};
pub use protocol::anthropic_messages::{
    AnthropicMessagesStreamParser, AnthropicRequestOptions, AnthropicSignedBlock,
    DEFAULT_ANTHROPIC_VERSION, build_anthropic_request, parse_anthropic_usage,
};
pub use protocol::deepseek::{
    DEEPSEEK_CHAT_ROUTE, DEEPSEEK_MESSAGES_BASE, DEEPSEEK_MESSAGES_ROUTE, DeepSeekChatOptions,
    DeepSeekError, DeepSeekFeatureMatrix, DeepSeekMessagesOptions, DeepSeekReasoningContinuation,
    DeepSeekRouteKind, DeepSeekToolChoice, build_deepseek_chat_request,
    build_deepseek_messages_request, compare_deepseek_routes, is_deepseek_thinking_model,
    reconcile_deepseek_cache_usage,
};
pub use protocol::openai_chat::{
    ChatCompletionsStreamParser, ChatRequestOptions, build_chat_request,
    build_chat_request_with_options, parse_openai_usage,
};
pub use protocol::{ProtocolError, SseLineDecoder, StreamUsage, ToolDefinition, UsageDelta};
pub use provider::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ProviderProfile, ProviderProtocol,
    ProviderValidationError, VerificationState, is_loopback_route, normalize_and_validate_route,
    validate_redirect_target,
};
pub use receipt::{
    MAX_REDACTED_RESULT_BYTES, ReconciliationAction, StepReceiptIntent, StepReceiptKey,
    StepReceiptRecord, StepReceiptState, bound_redacted_result, reconcile_receipt,
};
pub use responses::{
    OpaqueContinuationItem, ResponsesError, ResponsesRequestOptions, ResponsesStreamParser,
    ResponsesToolDef, ResponsesUsage, build_responses_request, is_remote_hosted_tool_type,
};
pub use scripted::{ScriptStep, ScriptedModel};
pub use tools::{HostPort, NoToolsHost, ToolOutcome, ToolProposal, ToolResult};
pub use upstream_monitor::{
    DeduplicationState, FetchFailure, MonitorError, MonitorReport, ObservedUpstream,
    REQUIRED_UPSTREAMS, SnapshotEntry, SnapshotSourceClient, UpstreamCheckResult,
    UpstreamCheckStatus, UpstreamEntry, UpstreamSnapshot, UpstreamSourceClient,
    parse_upstream_register, render_review_record, run_monitor_pass,
};

#[cfg(test)]
mod benchmark_tests;
#[cfg(test)]
mod provider_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tool_tests;
