//! Pure pagination, limits, validation, and wire conversion helpers for merge/autopilot views.

use orbyn_contracts as wire;
use orbyn_util::error::{CoreError, Result};
use serde_json::Value;

use super::Mode;
use super::risk::{MIN_SAMPLE, Rate, Risk};

/// The most a page holds, and what it holds when the caller says nothing.
pub const PAGE_MAX: u32 = 200;
pub const PAGE_DEFAULT: u32 = 50;
/// How far into a list a caller may page.
pub const OFFSET_MAX: u32 = 100_000;
/// The longest comment on a merge, in characters.
pub const COMMENT_MAX: usize = 2000;
/// The longest reason on a revert, in characters.
pub const REVERT_REASON_MAX: usize = 2000;
/// The widest window of the digest, in hours.
pub const DIGEST_HOURS_MAX: u32 = 720;
pub const MODES_MAX: u32 = 500;
pub const ROWS_MAX: usize = 100;
pub const RECENT: u32 = 20;
/// The most a failed check's command and output keep on the read.
pub const FAILING_COMMAND_MAX: usize = 300;
pub const FAILING_OUTPUT_MAX: usize = 600;
/// How many queued candidates one queue read dry-runs. Each is one `git merge-tree`, so the bound keeps a page cheap and a
/// very long queue from turning a read into a many-second call.
pub const FORECAST_MAX: u32 = 8;
pub const ACTIVE_MAX: u32 = 1000;
pub const LATER_MAX: usize = 50;
pub const ACTIVE: [&str; 4] = ["queued", "blocked", "waiting", "merging"];

/// One page of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub limit: u32,
    pub offset: u32,
}

impl Page {
    /// A limit of 1 to 200 (50 when absent) and an offset up to 100 000; anything else is refused.
    pub fn new(limit: Option<u32>, offset: Option<u32>) -> Result<Self> {
        let limit = limit.unwrap_or(PAGE_DEFAULT);
        let offset = offset.unwrap_or(0);
        if !(1..=PAGE_MAX).contains(&limit) {
            return Err(CoreError::Invalid(format!("limit is 1 to {PAGE_MAX} rows")));
        }
        if offset > OFFSET_MAX {
            return Err(CoreError::Invalid("offset is too far".into()));
        }
        Ok(Self { limit, offset })
    }

    pub fn next(self, total: usize) -> Option<u32> {
        let next = u64::from(self.offset) + u64::from(self.limit);
        u32::try_from(next)
            .ok()
            .filter(|n| usize::try_from(*n).is_ok_and(|n| n < total))
    }
}

pub use orbyn_util::util::primitives::valid_crew_id as valid_id;

/// A commit as a client names it: the whole object id, 40 or 64 hex digits, never a prefix.
pub fn valid_commit(commit: &str) -> Result<()> {
    if matches!(commit.len(), 40 | 64) && commit.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(CoreError::Invalid("that commit is not valid".into()))
    }
}

pub fn mode_wire(mode: Mode) -> wire::AutopilotMode {
    match mode {
        Mode::Off => wire::AutopilotMode::Off,
        Mode::On => wire::AutopilotMode::On,
        Mode::Full => wire::AutopilotMode::Full,
    }
}

pub fn mode_core(mode: wire::AutopilotMode) -> Mode {
    match mode {
        wire::AutopilotMode::Off => Mode::Off,
        wire::AutopilotMode::On => Mode::On,
        wire::AutopilotMode::Full => Mode::Full,
    }
}

pub fn risk_wire(text: &str) -> wire::AutopilotRisk {
    match Risk::parse(text).unwrap_or(Risk::High) {
        Risk::Low => wire::AutopilotRisk::Low,
        Risk::Medium => wire::AutopilotRisk::Medium,
        Risk::High => wire::AutopilotRisk::High,
    }
}

pub fn permille(num: u32, den: u32) -> u32 {
    if den == 0 {
        0
    } else {
        u32::try_from(u64::from(num) * 1000 / u64::from(den)).unwrap_or(u32::MAX)
    }
}

pub fn rate_wire(rate: Rate) -> wire::AutopilotRate {
    wire::AutopilotRate {
        merges: rate.merges,
        reverts: rate.reverts,
        revert_permille: permille(rate.reverts, rate.merges),
        counts: rate.merges >= MIN_SAMPLE,
    }
}

pub fn cap<T>(mut rows: Vec<T>, max: usize) -> (Vec<T>, bool) {
    let over = rows.len() > max;
    rows.truncate(max);
    (rows, over)
}

pub fn slice<T: Clone>(rows: &[T], page: Page) -> Vec<T> {
    rows.iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .cloned()
        .collect()
}

pub fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answering {
    LooksGood,
    Comment,
    Revert,
}
