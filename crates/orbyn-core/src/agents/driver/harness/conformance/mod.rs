//! Versioned provider conformance suite and capability qualification matrix.
//!
//! Exercises real Orbyn transports (`OpenAiChatTransport`, `OpenAiResponsesTransport`,
//! `AnthropicMessagesTransport`), `StepReceiptCoordinator`, and `NormalizedUsage` /
//! `RunBudgetTracker` against deterministic in-process loopback SSE fixtures.
//! All generated records explicitly carry `provenance: "offline_fixture"` and never
//! claim live hosted verification.

mod fixture;
mod reconcile_usage;
mod runner;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use orbyn_harness::ProviderProtocol;
use serde::{Deserialize, Serialize};

/// Schema version for [`ConformanceMatrix`] serialization.
pub const CONFORMANCE_MATRIX_SCHEMA_VERSION: u32 = 1;

/// Provenance tag stamped on every qualification record produced by this suite.
pub const OFFLINE_FIXTURE_PROVENANCE: &str = "offline_fixture";

/// Direct provider and gateway profile classes covered by the conformance suite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConformanceProfileKind {
    OpenAiChatCompletions,
    OpenAiResponses,
    AnthropicMessages,
    DeepSeekChat,
    DeepSeekMessages,
    CustomOpenAiGateway,
    CustomAnthropicGateway,
}

impl ConformanceProfileKind {
    /// All 7 conformance profile kinds in deterministic order.
    pub const ALL: [Self; 7] = [
        Self::OpenAiChatCompletions,
        Self::OpenAiResponses,
        Self::AnthropicMessages,
        Self::DeepSeekChat,
        Self::DeepSeekMessages,
        Self::CustomOpenAiGateway,
        Self::CustomAnthropicGateway,
    ];

    /// Underlying wire protocol for this profile kind.
    pub const fn protocol(self) -> ProviderProtocol {
        match self {
            Self::OpenAiChatCompletions | Self::DeepSeekChat | Self::CustomOpenAiGateway => {
                ProviderProtocol::OpenAiChatCompletions
            }
            Self::OpenAiResponses => ProviderProtocol::OpenAiResponses,
            Self::AnthropicMessages | Self::DeepSeekMessages | Self::CustomAnthropicGateway => {
                ProviderProtocol::AnthropicMessages
            }
        }
    }

    /// `(profile_id, route_path, model_revision)`
    pub(crate) const fn meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::OpenAiChatCompletions => {
                ("openai-chat", "/v1/chat/completions", "gpt-4o-2024-11-20")
            }
            Self::OpenAiResponses => ("openai-responses", "/v1", "gpt-5-2025-08-07"),
            Self::AnthropicMessages => (
                "anthropic-messages",
                "/v1/messages",
                "claude-sonnet-4-5-20250929",
            ),
            Self::DeepSeekChat => (
                "deepseek-chat",
                "/chat/completions",
                "deepseek-reasoner-2025-05-28",
            ),
            Self::DeepSeekMessages => (
                "deepseek-messages",
                "/anthropic/v1/messages",
                "deepseek-reasoner-2025-05-28",
            ),
            Self::CustomOpenAiGateway => (
                "custom-openai-gw",
                "/gateway/v1/chat/completions",
                "gateway-chat-2025-06-01",
            ),
            Self::CustomAnthropicGateway => (
                "custom-anthropic-gw",
                "/gateway/v1/messages",
                "gateway-claude-2025-06-01",
            ),
        }
    }
}

/// Interoperability and safety operations exercised for every provider profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConformanceOperation {
    MixedTextAndToolCalls,
    InvalidToolArguments,
    Refusal,
    Truncation,
    MidStreamCancellation,
    CredentialRotationAndRevocation,
    RateLimit429,
    RestartReconciliation,
    UsageAccountingAndUnknownPrice,
    RedirectRejection,
}

impl ConformanceOperation {
    /// All 10 conformance operations in deterministic order.
    pub const ALL: [Self; 10] = [
        Self::MixedTextAndToolCalls,
        Self::InvalidToolArguments,
        Self::Refusal,
        Self::Truncation,
        Self::MidStreamCancellation,
        Self::CredentialRotationAndRevocation,
        Self::RateLimit429,
        Self::RestartReconciliation,
        Self::UsageAccountingAndUnknownPrice,
        Self::RedirectRejection,
    ];
}

/// Outcome of a single conformance operation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
pub enum OperationResult {
    Passed,
    Failed(String),
    Unsupported(String),
}

impl OperationResult {
    pub const fn is_passed(&self) -> bool {
        matches!(self, Self::Passed)
    }
}

/// Qualification record for a single provider profile against offline fixtures.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileQualificationRecord {
    pub profile_kind: ConformanceProfileKind,
    pub protocol: ProviderProtocol,
    pub server_version: String,
    pub model_revision: String,
    pub provenance: String,
    pub operations: BTreeMap<ConformanceOperation, OperationResult>,
    pub usage_verified: bool,
    pub silent_feature_loss_detected: bool,
    pub qualified_for_tools: bool,
}

impl ProfileQualificationRecord {
    /// Returns `true` when all 10 required operations passed.
    pub fn all_operations_passed(&self) -> bool {
        ConformanceOperation::ALL
            .iter()
            .all(|op| matches!(self.operations.get(op), Some(OperationResult::Passed)))
    }
}

/// Versioned conformance matrix across provider profiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConformanceMatrix {
    pub schema_version: u32,
    pub records: BTreeMap<ConformanceProfileKind, ProfileQualificationRecord>,
}

impl Default for ConformanceMatrix {
    fn default() -> Self {
        Self::new()
    }
}

impl ConformanceMatrix {
    pub fn new() -> Self {
        Self {
            schema_version: CONFORMANCE_MATRIX_SCHEMA_VERSION,
            records: BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, record: ProfileQualificationRecord) {
        self.records.insert(record.profile_kind, record);
    }

    /// Fails visibly if any previously `Passed` operation regresses to `Unsupported`,
    /// `Failed`, or missing, or if `usage_verified`/`qualified_for_tools` drops to `false`.
    pub fn assert_no_silent_feature_loss(
        &self,
        prior: &ConformanceMatrix,
    ) -> Result<(), Vec<String>> {
        let mut errs = Vec::new();
        for (profile, prior_rec) in &prior.records {
            let Some(curr) = self.records.get(profile) else {
                errs.push(format!("profile {profile:?} missing from current matrix"));
                continue;
            };
            for (op, prev) in prior_rec.operations.iter().filter(|(_, r)| r.is_passed()) {
                match curr.operations.get(op) {
                    Some(OperationResult::Passed) => {}
                    other => errs.push(format!(
                        "{profile:?}.{op:?} regressed from {prev:?} to {other:?}"
                    )),
                }
            }
            if curr.silent_feature_loss_detected {
                errs.push(format!("{profile:?}.silent_feature_loss_detected is true"));
            }
            if prior_rec.usage_verified && !curr.usage_verified {
                errs.push(format!("{profile:?}.usage_verified regressed to false"));
            }
            if prior_rec.qualified_for_tools && !curr.qualified_for_tools {
                errs.push(format!(
                    "{profile:?}.qualified_for_tools regressed to false"
                ));
            }
        }
        for (profile, curr) in &self.records {
            if !prior.records.contains_key(profile) && curr.silent_feature_loss_detected {
                errs.push(format!("{profile:?}.silent_feature_loss_detected is true"));
            }
        }
        if errs.is_empty() { Ok(()) } else { Err(errs) }
    }
}

/// Runs the real Orbyn transport, `StepReceiptCoordinator`, and usage/budget tracker
/// against a deterministic in-process loopback SSE fixture server for every
/// [`ConformanceOperation`] on `kind`.
pub async fn run_profile_conformance(kind: ConformanceProfileKind) -> ProfileQualificationRecord {
    runner::run_profile(kind).await
}

/// Runs [`run_profile_conformance`] across all 7 [`ConformanceProfileKind`] profiles.
pub async fn run_full_conformance_matrix() -> ConformanceMatrix {
    let mut matrix = ConformanceMatrix::new();
    for kind in ConformanceProfileKind::ALL {
        matrix.insert(run_profile_conformance(kind).await);
    }
    matrix
}
