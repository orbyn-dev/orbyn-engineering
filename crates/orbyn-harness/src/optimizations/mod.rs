//! Controlled performance optimizations and one-variable-at-a-time ablation
//! evaluation for the first-party harness.
//! Pure Rust with zero network, OS, or storage dependencies.

pub mod ablation;
pub mod barrier;

#[cfg(test)]
mod barrier_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::context::ContextItem;
use crate::protocol::ToolDefinition;

pub use ablation::{
    AblationDecision, AblationMetric, AblationReport, MAX_CALL_AMPLIFICATION_BPS, RollbackReason,
    compare_ablation_candidate, compare_ablation_candidate_from_baseline,
};
pub use barrier::{execute_step_proposals_with_barrier, is_read_only_tool};

/// Default concurrency bound for independent read-only tool proposals.
pub const DEFAULT_MAX_PARALLEL_READS: usize = 4;

/// Independently toggleable optimization switches for one-variable-at-a-time
/// measurement and immediate rollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptimizationFlags {
    pub stable_prefix_ordering: bool,
    pub selective_context_pruning: bool,
    pub parallel_independent_reads: bool,
    pub max_parallel_reads: usize,
}

impl Default for OptimizationFlags {
    fn default() -> Self {
        Self::baseline()
    }
}

const fn clamp_min_one(n: usize) -> usize {
    if n == 0 { 1 } else { n }
}

impl OptimizationFlags {
    /// Baseline configuration with every optimization disabled.
    pub const fn baseline() -> Self {
        Self {
            stable_prefix_ordering: false,
            selective_context_pruning: false,
            parallel_independent_reads: false,
            max_parallel_reads: DEFAULT_MAX_PARALLEL_READS,
        }
    }

    /// Combined configuration with all optimizations enabled.
    pub const fn all_enabled(max_parallel_reads: usize) -> Self {
        Self {
            stable_prefix_ordering: true,
            selective_context_pruning: true,
            parallel_independent_reads: true,
            max_parallel_reads: clamp_min_one(max_parallel_reads),
        }
    }

    pub const fn with_stable_prefix_ordering(mut self, enabled: bool) -> Self {
        self.stable_prefix_ordering = enabled;
        self
    }

    pub const fn with_selective_context_pruning(mut self, enabled: bool) -> Self {
        self.selective_context_pruning = enabled;
        self
    }

    pub const fn with_parallel_independent_reads(
        mut self,
        enabled: bool,
        max_parallel_reads: usize,
    ) -> Self {
        self.parallel_independent_reads = enabled;
        self.max_parallel_reads = clamp_min_one(max_parallel_reads);
        self
    }

    /// Effective parallel read concurrency (`1` when parallel reads are disabled).
    pub const fn effective_max_parallel_reads(self) -> usize {
        if !self.parallel_independent_reads {
            1
        } else {
            clamp_min_one(self.max_parallel_reads)
        }
    }
}

/// Scope and canonical inputs used to compute a deterministic prefix cache key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StablePrefixInput {
    pub account_id: String,
    pub model_id: String,
    pub repository_id: String,
    pub policy_version: String,
    pub tool_catalog_version: String,
    pub reusable_instructions: Vec<String>,
    pub tools: Vec<ToolDefinition>,
}

/// Deterministic prefix cache key partitioned by account, model, repository,
/// policy version, and tool catalog version.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StablePrefixKey {
    pub account_id: String,
    pub model_id: String,
    pub repository_id: String,
    pub policy_version: String,
    pub tool_catalog_version: String,
    pub fingerprint: String,
}

impl StablePrefixKey {
    /// Returns `true` only when every partition scope field and the canonical
    /// fingerprint match. Never reuses provider state across accounts.
    pub fn can_reuse(&self, other: &Self) -> bool {
        self.account_id == other.account_id
            && self.model_id == other.model_id
            && self.repository_id == other.repository_id
            && self.policy_version == other.policy_version
            && self.tool_catalog_version == other.tool_catalog_version
            && self.fingerprint == other.fingerprint
    }
}

/// Ordered prompt layout placing sanitized reusable instructions before volatile turn content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StablePromptLayout {
    pub reusable_prefix: Vec<String>,
    pub volatile_suffix: Vec<String>,
}

/// Recursively canonicalizes a JSON value so object keys are deterministically sorted.
pub fn canonicalize_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sorted: BTreeMap<&str, serde_json::Value> = BTreeMap::new();
            for (key, val) in map {
                sorted.insert(key.as_str(), canonicalize_json_value(val));
            }
            let mut out = serde_json::Map::with_capacity(sorted.len());
            for (key, val) in sorted {
                out.insert(key.to_owned(), val);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(canonicalize_json_value).collect())
        }
        other => other.clone(),
    }
}

/// Sorts tool definitions deterministically by `name` and canonicalizes their JSON parameters.
pub fn canonicalize_tool_definitions(tools: &[ToolDefinition]) -> Vec<ToolDefinition> {
    let mut canonical: Vec<(ToolDefinition, String)> = tools
        .iter()
        .map(|tool| {
            let canonical_params = canonicalize_json_value(&tool.parameters);
            let params_json =
                serde_json::to_string(&canonical_params).unwrap_or_else(|_| "null".to_owned());
            (
                ToolDefinition {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    parameters: canonical_params,
                },
                params_json,
            )
        })
        .collect();

    canonical.sort_by(|(a, a_json), (b, b_json)| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.description.cmp(&b.description))
            .then_with(|| a_json.cmp(b_json))
    });

    canonical.into_iter().map(|(tool, _)| tool).collect()
}

/// Strips volatile ISO-8601/RFC-3339 timestamps from reusable prefix text so
/// per-turn clock values do not invalidate prompt prefix caching.
pub fn strip_volatile_timestamps(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut idx = 0;

    while idx < len {
        if let Some(ts_len) = match_iso_timestamp(&bytes[idx..]) {
            out.push_str("<timestamp>");
            idx += ts_len;
        } else {
            let rest = &input[idx..];
            if let Some(ch) = rest.chars().next() {
                out.push(ch);
                idx += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    out
}

fn match_iso_timestamp(slice: &[u8]) -> Option<usize> {
    if slice.len() < 19 {
        return None;
    }
    let is_digits = |range: std::ops::Range<usize>| slice[range].iter().all(u8::is_ascii_digit);
    if !is_digits(0..4)
        || slice[4] != b'-'
        || !is_digits(5..7)
        || slice[7] != b'-'
        || !is_digits(8..10)
        || !matches!(slice[10], b'T' | b't' | b' ')
        || !is_digits(11..13)
        || slice[13] != b':'
        || !is_digits(14..16)
        || slice[16] != b':'
        || !is_digits(17..19)
    {
        return None;
    }

    let mut pos = 19;
    if pos < slice.len() && slice[pos] == b'.' {
        let frac_start = pos + 1;
        let mut frac_end = frac_start;
        while frac_end < slice.len() && slice[frac_end].is_ascii_digit() {
            frac_end += 1;
        }
        if frac_end > frac_start {
            pos = frac_end;
        }
    }
    if pos < slice.len() {
        if matches!(slice[pos], b'Z' | b'z') {
            pos += 1;
        } else if matches!(slice[pos], b'+' | b'-')
            && pos + 6 <= slice.len()
            && slice[pos + 1].is_ascii_digit()
            && slice[pos + 2].is_ascii_digit()
            && slice[pos + 3] == b':'
            && slice[pos + 4].is_ascii_digit()
            && slice[pos + 5].is_ascii_digit()
        {
            pos += 6;
        }
    }
    Some(pos)
}

/// Orders reusable instructions before volatile turn content.
/// When `flags.stable_prefix_ordering` is enabled, strips volatile timestamps
/// from the reusable prefix so the prefix stays byte-stable across turns.
pub fn assemble_stable_prompt_layout(
    reusable_instructions: &[String],
    volatile_turn_content: &[String],
    flags: OptimizationFlags,
) -> StablePromptLayout {
    let reusable_prefix = if flags.stable_prefix_ordering {
        reusable_instructions
            .iter()
            .map(|segment| strip_volatile_timestamps(segment))
            .collect()
    } else {
        reusable_instructions.to_vec()
    };
    StablePromptLayout {
        reusable_prefix,
        volatile_suffix: volatile_turn_content.to_vec(),
    }
}

/// Computes a deterministic prefix cache key partitioned by
/// `(account_id, model_id, repository_id, policy_version, tool_catalog_version)`
/// plus sanitized reusable instructions and canonicalized tool definitions.
pub fn build_stable_prefix_key(input: &StablePrefixInput) -> StablePrefixKey {
    let canonical_tools = canonicalize_tool_definitions(&input.tools);
    let mut hasher = Fnv1a128::new();

    hasher.update_field("account_id", input.account_id.as_bytes());
    hasher.update_field("model_id", input.model_id.as_bytes());
    hasher.update_field("repository_id", input.repository_id.as_bytes());
    hasher.update_field("policy_version", input.policy_version.as_bytes());
    hasher.update_field(
        "tool_catalog_version",
        input.tool_catalog_version.as_bytes(),
    );

    hasher.update_len("reusable_count", input.reusable_instructions.len());
    for instruction in &input.reusable_instructions {
        let normalized = strip_volatile_timestamps(instruction);
        hasher.update_field("instruction", normalized.as_bytes());
    }

    hasher.update_len("tool_count", canonical_tools.len());
    for tool in &canonical_tools {
        hasher.update_field("tool_name", tool.name.as_bytes());
        hasher.update_field("tool_description", tool.description.as_bytes());
        let params_json =
            serde_json::to_string(&tool.parameters).unwrap_or_else(|_| "null".to_owned());
        hasher.update_field("tool_params", params_json.as_bytes());
    }

    StablePrefixKey {
        account_id: input.account_id.clone(),
        model_id: input.model_id.clone(),
        repository_id: input.repository_id.clone(),
        policy_version: input.policy_version.clone(),
        tool_catalog_version: input.tool_catalog_version.clone(),
        fingerprint: hasher.finish_hex(),
    }
}

/// Standard 128-bit FNV-1a hasher with length-prefixed field framing.
struct Fnv1a128 {
    state: u128,
}

impl Fnv1a128 {
    const OFFSET_BASIS: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

    const fn new() -> Self {
        Self {
            state: Self::OFFSET_BASIS,
        }
    }

    fn update_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.state ^= u128::from(byte);
            self.state = self.state.wrapping_mul(Self::PRIME);
        }
    }

    fn update_len(&mut self, tag: &str, count: usize) {
        self.update_bytes(tag.as_bytes());
        self.update_bytes(&[0x1f]);
        self.update_bytes(&(count as u64).to_le_bytes());
        self.update_bytes(&[0x1e]);
    }

    fn update_field(&mut self, tag: &str, value: &[u8]) {
        self.update_len(tag, value.len());
        self.update_bytes(value);
        self.update_bytes(&[0x1d]);
    }

    fn finish_hex(self) -> String {
        format!("{:032x}", self.state)
    }
}

/// Selectively prunes non-protected context items while preserving every
/// protected or pinned item (`ActiveGoal`, `Constraint`, `UnresolvedQuestion`,
/// `GrantRef`, `FileRevision`, `ToolPair`) in original order.
pub fn prune_non_protected_context(
    items: &[ContextItem],
    max_unprotected_items: usize,
    flags: OptimizationFlags,
) -> Vec<ContextItem> {
    if !flags.selective_context_pruning {
        return items.to_vec();
    }
    let unprotected_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| !(item.pinned || item.kind.is_protected()))
        .map(|(idx, _)| idx)
        .collect();

    let drop_count = unprotected_indices
        .len()
        .saturating_sub(max_unprotected_items);
    let mut keep_mask = vec![true; items.len()];
    for &idx in unprotected_indices.iter().take(drop_count) {
        if let Some(slot) = keep_mask.get_mut(idx) {
            *slot = false;
        }
    }

    items
        .iter()
        .enumerate()
        .filter(|(idx, _)| keep_mask.get(*idx).copied().unwrap_or(false))
        .map(|(_, item)| item.clone())
        .collect()
}
