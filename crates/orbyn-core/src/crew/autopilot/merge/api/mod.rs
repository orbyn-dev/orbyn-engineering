//! What the HTTP routes read and the answers they relay (docs/crew.md, "Autopilot").

mod modes;
mod queue_view;
mod review;
mod scrub;
mod trust;

pub(super) use orbyn_crew::autopilot::page::{
    ACTIVE, ACTIVE_MAX, FAILING_COMMAND_MAX, FAILING_OUTPUT_MAX, FORECAST_MAX, LATER_MAX,
    MODES_MAX, RECENT, ROWS_MAX, cap, mode_core, mode_wire, permille, rate_wire, risk_wire, slice,
    strings, to_u32, valid_commit,
};
pub use orbyn_crew::autopilot::page::{
    Answering, COMMENT_MAX, DIGEST_HOURS_MAX, OFFSET_MAX, PAGE_DEFAULT, PAGE_MAX, Page,
    REVERT_REASON_MAX, valid_id,
};

#[cfg(test)]
mod tests;
