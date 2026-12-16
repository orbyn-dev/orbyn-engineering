//! The runner protocol: capabilities, one bounded schedule, one observation response.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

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
}
}
