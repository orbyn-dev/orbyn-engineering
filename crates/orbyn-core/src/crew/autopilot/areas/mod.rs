//! Autonomy by area (slice 4j). A circuit breaker per area: an area (the first two folders of the paths merges touched,
//! [`area_of`](super::area_of)) starts on `On` (`earning`) and earns `Full` after 10 consecutive clean merges in 30 days. Once
//! promoted (`follows`), any revert, confirmed escape, or requested change lowers it to `On` (`demoted`), and it returns when it
//! has 10 consecutive clean merges in 30 days since `recovery_since`. **Enforced at the merge gate** (`effective`): an area that is
//! `earning` or `demoted` holds a Full crew to `On` for the diffs that touch it, and a person can keep the ceiling or set the area
//! to `Off` (`person`). The approval chain and the risk tier do not read an area.
//!
//! The thresholds below are Engineering's proposal and are served as such (`proposed: true`). The 60-day revert rate in
//! `merge/risk` is separate and keeps raising the risk tier. A demotion lowers an area from `Full` to `On` only; a ceiling of `On` or
//! `Off` is never changed, and the record is still shown.
//!
//! The record is counted from `crew_merges` and `crew_escapes` each time, never stored. Each breaker write adds its
//! `crew_area_events` row and then changes `crew_area_modes`, in one transaction.

mod breaker;
mod decide;
mod effective;
mod person;
mod retry;
mod view;

pub(crate) use effective::AreaCache;
pub(crate) use view::event_record;

/// The window the breaker reads, in days. Proposed.
pub const WINDOW_DAYS: i64 = 30;
/// Rolling window for earning Full from On, in days. Proposed.
pub const PROMOTE_WINDOW_DAYS: i64 = 30;
/// Consecutive clean merges in the promote window needed to earn Full. Proposed.
pub const PROMOTE_MERGES: u32 = 10;
/// Merges the window needs before the breaker decides anything. Proposed.
pub const MIN_MERGES: u32 = 10;
/// Reverted merges in the window that lower an area. Proposed.
pub const TRIP_REVERTS: u32 = 1;
/// Days in the recovery window for a lowered area to return. Proposed.
pub const RECOVERY_DAYS: i64 = 30;
/// Consecutive clean merges since `recovery_since` (within 30 days) before a lowered area can return. Proposed.
pub const RECOVERY_MERGES: u32 = 10;
