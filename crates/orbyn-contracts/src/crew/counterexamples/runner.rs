//! The runner protocol: capabilities, one bounded schedule, one observation response.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::comparison::ComparisonVariant;
use super::run::CounterexampleSample;
use super::scenario::{
    CounterexampleFixture, ScenarioCache, ScenarioItem, ScenarioRule, ScenarioStep,
};

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerIdentity {
    pub name: String,
    pub version: String,
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerFixture {
    pub fixture: CounterexampleFixture,
    pub version: String,
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerCapabilities {
    pub name: String,
    pub version: String,
    pub digest: String,
    pub fixtures: Vec<RunnerFixture>,
    pub max_schedules: u32,
    #[ts(type = "number")]
    pub budget_ms: u64,
    /// True only when the runner can observe each variant of a four-version comparison
    /// (base, A, B and A + B) separately. A runner that omits this never starts a comparison.
    #[serde(default)]
    pub supports_variants: bool,
}
}

wire! {
/// One candidate change's identity in a variant-aware comparison request. Data only; the runner
/// never executes these values, it uses them to pick a disposable build variant.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerCandidate {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revision: Option<String>,
}
}

wire! {
/// Which tree a variant-aware runner must observe for one four-version comparison request.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerVariant {
    pub slot: ComparisonVariant,
    /// The frozen shared base revision the comparison was admitted for.
    pub base_revision: String,
    pub a: RunnerCandidate,
    pub b: RunnerCandidate,
}
}

wire! {
/// One controlled reply the runner applies to an item's read.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerReply {
    pub item: String,
    #[ts(type = "number")]
    pub hold_ms: u64,
}
}

wire! {
/// One schedule the engine generated. The runner executes it; it never chooses steps or judges a rule.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerSchedule {
    pub id: u32,
    pub label: String,
    pub steps: Vec<ScenarioStep>,
    pub cache: ScenarioCache,
    pub replies: Vec<RunnerReply>,
    #[ts(type = "number")]
    pub seed: u64,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerRequest {
    pub fixture: CounterexampleFixture,
    pub items: Vec<ScenarioItem>,
    pub rule: ScenarioRule,
    pub schedule: RunnerSchedule,
    #[ts(type = "number")]
    pub timeout_ms: u64,
    /// Present only for a variant-aware four-version comparison request. A runner that did not
    /// advertise `supportsVariants` is never sent one, and the core never starts such a
    /// comparison without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub variant: Option<RunnerVariant>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// The original `.counterexample-build.json` stamp that attested a variant's built UI. The
/// comparison evidence keeps it with the observed tree so each variant records its builder and
/// stamp, not only a digest.
pub struct RunnerBuildStamp {
    /// Builder label the stamp recorded (for example `variants.mjs` or a build command label).
    pub builder: String,
    /// SHA-256 tree digest the stamp was written for; it must equal the observed tree digest.
    pub tree_digest: String,
    /// Git tree object id recorded in the stamp; it must equal the observed tree object id.
    pub tree: String,
    /// Commit recorded in the stamp; it must equal the observed commit.
    pub commit: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// The frozen candidate tree a variant-aware runner actually observed. Returned by a runner for
/// every four-version comparison request; the core refuses a comparison without it, checks it
/// against the frozen base/candidate revisions, requires a clean tree and keeps it across repeats.
pub struct RunnerTree {
    /// Full commit hash of the observed variant checkout.
    pub commit: String,
    /// Git tree object id (`git rev-parse HEAD^{tree}`) of the observed checkout. The custom
    /// `tree_digest` below hashes this tree plus uncommitted state; Reality's trusted importer
    /// checks the git object id against the candidate commit, so both are recorded.
    #[serde(default)]
    pub tree: String,
    /// SHA-256 of the tracked tree plus any uncommitted state; clean trees hash the commit tree.
    pub tree_digest: String,
    /// False when the checkout had uncommitted changes; variant runs must be clean.
    pub clean: bool,
    /// Canonical real path of the physical variant checkout this observation ran in. This is
    /// the isolation receipt: four distinct clean checkouts on disk, not a display label.
    #[serde(default)]
    pub workspace: String,
    /// SHA-256 of the service binary used to execute this variant.
    pub binary_digest: String,
    /// SHA-256 of the built UI artifacts used to execute this variant.
    pub ui_digest: String,
    /// The original build stamp and builder that attested the built UI, retained with the
    /// observed tree. Required for variant observations; optional on the wire so older stored
    /// comparisons still read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub build_stamp: Option<RunnerBuildStamp>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerResponse {
    pub ok: bool,
    pub runner: RunnerIdentity,
    pub fixture: CounterexampleFixture,
    pub fixture_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    pub completed: bool,
    #[serde(default)]
    pub samples: Vec<CounterexampleSample>,
    #[ts(type = "number")]
    pub duration_ms: u64,
    /// Present when the request named a variant; the runner identifies the tree it executed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub observed_tree: Option<RunnerTree>,
}
}
