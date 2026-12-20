//! Provider, engine host, git, repository, governance, guard, and usage contracts.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

mod acp;
pub mod antigravity;
pub(crate) mod background;
pub mod billing;
mod classes;
mod code_mode;
mod engine_host;
mod gate_history;
mod git;
mod governance;
mod guard;
mod installs;
mod repos;
mod sem;
mod text_generators;
mod usage;

pub use acp::*;
pub use antigravity::*;
pub use background::*;
pub use billing::*;
pub use classes::*;
pub use code_mode::*;
pub use engine_host::*;
pub use gate_history::*;
pub use git::*;
pub use governance::*;
pub use guard::*;
pub use installs::*;
pub use repos::*;
pub use sem::*;
pub use text_generators::*;
pub use usage::*;

wire! {
/// The account-billing read behind an engine's `billed_cents` (Cursor: the account dashboard's
/// event read). The window is the read's own coverage, not the report's selected window.
pub struct EngineBilledRead {
    /// First instant the read covered, inclusive (RFC 3339, UTC).
    pub since: String,
    /// Last instant the read covered, inclusive (RFC 3339, UTC).
    pub until: String,
    /// When the core made the read (RFC 3339, UTC).
    pub fetched_at: String,
    /// True only when the read covers the report's selected window; false means the account
    /// statement is partial, so its events (including a zero) are not a complete total.
    pub complete: bool,
}
}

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
    pub costs_by_currency: Vec<usage::CurrencyUsage>,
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
wire! {
/// How far one engine's history scan has got.
pub struct EngineScanProgress {
    pub engine: String,
    /// Files counted so far, read or skipped.
    pub files_done: u32,
    /// Files found. 0 until the engine's files are listed, and for an engine with no history.
    pub files_total: u32,
}
}

wire! {
/// `GET /api/usage/scan`: the scan behind the usage read, while it runs.
pub struct UsageScanProgress {
    pub running: bool,
    /// Every scanned engine, in the report's order. After a scan, done equals total.
    pub engines: Vec<EngineScanProgress>,
}
}
