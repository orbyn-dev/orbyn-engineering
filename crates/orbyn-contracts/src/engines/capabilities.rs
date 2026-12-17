//! Per-engine control declarations: what each engine truthfully supports for model,
//! reasoning and billing, and what it does not. Unknown adapters claim no support.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::ModelOptionValue;

wire_enum! {
/// The shape of a reasoning control. Each shape stays distinct: a toggle is not an
/// enumeration, and a numeric budget is not a named variant.
pub enum ReasoningControlKind {
    /// The engine offers no reasoning control (fixed reasoning, or none).
    None,
    /// On or off.
    Toggle,
    /// A fixed list of levels, such as low, medium and high.
    Enumeration,
    /// Named variants a provider or model defines, such as OpenCode variants.
    NamedVariant,
    /// A numeric token budget.
    NumericBudget,
}
}

wire! {
/// One reasoning control as the engine offers it. A `none` control carries no option id,
/// values or bounds; a `numeric_budget` carries its bounds. Service tier is never folded
/// into this shape: it is a separate field on the matrix entry.
pub struct ReasoningControl {
    pub kind: ReasoningControlKind,
    /// The model-option or ACP config id that carries the control, such as `effort`,
    /// `config:reasoning_effort` or a variant option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub option_id: Option<String>,
    pub label: String,
    /// Values for `enumeration` and `named_variant`; empty for every other kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ModelOptionValue>>")]
    pub values: Vec<ModelOptionValue>,
    /// The advertised default value. Absent means omit the control or send its sentinel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default: Option<String>,
    /// Inclusive bounds for `numeric_budget`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub minimum: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub maximum: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub step: Option<u32>,
}
}

impl ReasoningControl {
    /// The declaration for a control the engine does not offer.
    pub fn none() -> Self {
        Self {
            kind: ReasoningControlKind::None,
            option_id: None,
            label: String::new(),
            values: Vec::new(),
            default: None,
            minimum: None,
            maximum: None,
            step: None,
        }
    }
}

wire_enum! {
/// Whether a selection can be confirmed from the engine after it is sent.
pub enum ReadbackSupport {
    /// The engine reports the resulting model and options, so a change can be confirmed.
    Confirmed,
    /// The engine accepts a change without reporting the resulting value: show Unconfirmed.
    Unconfirmed,
    /// No such control or readback exists.
    None,
}
}

wire_enum! {
/// How traffic on the current connection is billed. Unknown is shown as unknown, never
/// guessed from the model or the provider name.
pub enum BillingMode {
    /// A subscription or plan.
    Subscription,
    /// A provider API key.
    ApiKey,
    /// A cloud account or cloud project.
    CloudAccount,
    /// A free tier or a local runtime.
    FreeTier,
    /// Unknown from the connection; the UI says so.
    Unknown,
}
}

wire! {
/// What one engine (or one tested runtime version) truthfully supports for model,
/// reasoning and billing. Missing controls are named; without version evidence
/// `unverified` is true and no full support is claimed.
pub struct EngineControlMatrixEntry {
    pub engine: String,
    /// The runtime version these claims were tested against; absent means no evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tested_version: Option<String>,
    pub reasoning: ReasoningControl,
    /// Service tier is a separate control, never folded into reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub service_tier: Option<ReasoningControl>,
    pub readback: ReadbackSupport,
    pub billing: BillingMode,
    /// Controls this engine does not offer, named so the UI can say so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub missing: Vec<String>,
    /// True when the row is an inference without recorded version evidence.
    pub unverified: bool,
}
}

wire! {
/// The capability matrix generated from the live registry and the known engine catalog.
pub struct EngineControlMatrix {
    pub entries: Vec<EngineControlMatrixEntry>,
}
}
