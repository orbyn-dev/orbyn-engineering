//! Autonomy by area (slice 4j). A circuit breaker per area.

mod breaker;
pub(super) use orbyn_crew::autopilot::areas_decide as decide;
mod effective;
mod person;
mod retry;
mod view;

pub(crate) use effective::AreaCache;
pub use orbyn_crew::autopilot::areas_decide::{
    MIN_MERGES, PROMOTE_MERGES, PROMOTE_WINDOW_DAYS, RECOVERY_DAYS, RECOVERY_MERGES, TRIP_REVERTS,
    WINDOW_DAYS,
};
pub(crate) use view::event_record;
pub(in crate::crew) use view::valid_area;
