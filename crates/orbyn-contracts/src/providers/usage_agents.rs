//! Per-agent (Crew bot) usage totals over effective local request rows.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::usage::CurrencyUsage;

wire! {
/// One agent's (Crew bot's) totals across effective local request rows. `agent` is the Crew
/// bot label/id from request rows or the worker's Crew run; `None` is the unattributed bucket
/// (no bot identity), which is never folded into a bot.
pub struct AgentUsage {
    #[serde(default)]
    pub agent: Option<String>,
    /// Engine families with counted rows, joined with `, `.
    pub engine: String,
    /// Connection or account aliases with counted rows, joined with `, `.
    pub account: String,
    /// Distinct threads with counted rows; `null` when any counted request has no thread
    /// attribution, so turns and threads read Unknown rather than a partial count.
    #[serde(default)]
    pub threads: Option<u32>,
    /// Distinct runs with counted rows; `null` when any counted request has no run attribution.
    #[serde(default)]
    pub turns: Option<u32>,
    /// Effective billable requests counted for this agent.
    pub steps: u32,
    /// Total tokens across counted rows: input + output + cache read/write + unknown.
    pub tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    #[serde(default)]
    pub reasoning_tokens: u64,
    #[serde(default)]
    pub unknown_tokens: u64,
    #[serde(default)]
    pub unpriced_tokens: u64,
    #[serde(default)]
    pub estimated_cost: Option<f64>,
    #[serde(default)]
    pub reported_cost: Option<f64>,
    #[serde(default)]
    pub cost_currency: Option<String>,
    #[serde(default)]
    pub reported_currency: Option<String>,
    /// Cost totals split by currency; currencies are never added to another.
    #[serde(default)]
    pub costs_by_currency: Vec<CurrencyUsage>,
    #[serde(default)]
    pub models: Vec<String>,
    /// Per-agent caveats (for example, counted requests without run/thread attribution).
    #[serde(default)]
    pub coverage: Vec<String>,
}
}

wire! {
/// `GET /api/usage/agents`: per-agent totals over effective local request rows, with the
/// scope and dedupe caveats that apply to the listed rows.
pub struct AgentUsagePage {
    pub agents: Vec<AgentUsage>,
    #[serde(default)]
    pub coverage: Vec<String>,
}
}
