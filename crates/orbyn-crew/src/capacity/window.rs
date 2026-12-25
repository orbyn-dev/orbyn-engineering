//! Operating-window capacity and spend reservation ledger.
//!
//! Enforces concurrent worker, active computer (browser/guest desktop), token,
//! and spend ceilings atomically per operating window, separating committed
//! actuals, in-flight reservations, and unknown-cost runs.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

/// Resource ceilings and time bounds for a single Crew operating window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatingWindowBudget {
    pub window_id: String,
    pub window_start_utc_ms: i64,
    pub window_end_utc_ms: i64,
    pub timezone: String,
    pub max_concurrent_workers: u32,
    pub max_active_computers: u32,
    pub max_input_tokens: u64,
    pub max_output_tokens: u64,
    pub max_cost_micros: Option<u64>,
}

impl Default for OperatingWindowBudget {
    fn default() -> Self {
        Self {
            window_id: "default".to_owned(),
            window_start_utc_ms: 0,
            window_end_utc_ms: i64::MAX,
            timezone: "UTC".to_owned(),
            max_concurrent_workers: 4,
            max_active_computers: 2,
            max_input_tokens: 2_000_000,
            max_output_tokens: 500_000,
            max_cost_micros: None,
        }
    }
}

/// Time-bounded cap override for an operating window.
///
/// An expired override (`now_ms >= expires_at_utc_ms`) is ignored and can never
/// raise caps or grant additional authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowOverride {
    pub override_id: String,
    pub expires_at_utc_ms: i64,
    pub max_concurrent_workers: Option<u32>,
    pub max_active_computers: Option<u32>,
    pub max_input_tokens: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub max_cost_micros: Option<u64>,
    pub reason: String,
}

impl WindowOverride {
    /// Returns `true` strictly before `expires_at_utc_ms`.
    pub fn is_active(&self, now_ms: i64) -> bool {
        now_ms < self.expires_at_utc_ms
    }

    /// Applies this override to `base` only when active at `now_ms`.
    pub fn apply_to(&self, base: &OperatingWindowBudget, now_ms: i64) -> OperatingWindowBudget {
        if !self.is_active(now_ms) {
            return base.clone();
        }
        OperatingWindowBudget {
            max_concurrent_workers: self
                .max_concurrent_workers
                .unwrap_or(base.max_concurrent_workers),
            max_active_computers: self
                .max_active_computers
                .unwrap_or(base.max_active_computers),
            max_input_tokens: self.max_input_tokens.unwrap_or(base.max_input_tokens),
            max_output_tokens: self.max_output_tokens.unwrap_or(base.max_output_tokens),
            max_cost_micros: self.max_cost_micros.or(base.max_cost_micros),
            ..base.clone()
        }
    }
}

/// Requested resources for starting a worker run inside the operating window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacityReservationRequest {
    pub worker_id: String,
    pub workers: u32,
    pub computers: u32,
    pub estimated_input_tokens: u64,
    pub estimated_output_tokens: u64,
    pub estimated_cost_micros: Option<u64>,
    pub spend_sensitive: bool,
}

/// Token proving capacity was atomically reserved for an in-flight worker run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacityReservation {
    pub reservation_id: String,
    pub window_id: String,
    pub worker_id: String,
    pub workers: u32,
    pub computers: u32,
    pub reserved_input_tokens: u64,
    pub reserved_output_tokens: u64,
    pub reserved_cost_micros: Option<u64>,
    pub created_at_utc_ms: i64,
}

/// Actual resource usage reported when an in-flight reservation finishes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacitySettlement {
    pub actual_input_tokens: u64,
    pub actual_output_tokens: u64,
    pub actual_cost_micros: Option<u64>,
}

/// Which resource ceiling blocked a reservation request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapacityResource {
    Workers,
    Computers,
    InputTokens,
    OutputTokens,
    CostMicros,
}

/// Outcome of an atomic [`OperatingWindowLedger::reserve`] call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapacityDecision {
    Admitted(CapacityReservation),
    Paused {
        reason: String,
    },
    OutsideWindow {
        now_utc_ms: i64,
        window_start_utc_ms: i64,
        window_end_utc_ms: i64,
    },
    HoldUnknownCost {
        reason: String,
    },
    Exceeded {
        resource: CapacityResource,
        requested: u64,
        available: u64,
        limit: u64,
    },
}

/// Committed actual usage from settled runs in the active window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommittedUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_micros: u64,
    pub settled_runs: u64,
}

/// In-flight reserved capacity from active, unsettled reservations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReservedUsage {
    pub active_workers: u32,
    pub active_computers: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_micros: u64,
    pub active_reservations: u32,
    pub unknown_cost_reservations: u32,
}

/// Point-in-time snapshot of the ledger with committed, reserved, and unknown-cost
/// counts reported independently.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacityLedgerSnapshot {
    pub window_id: String,
    pub window_start_utc_ms: i64,
    pub window_end_utc_ms: i64,
    pub timezone: String,
    pub paused: bool,
    pub pause_reason: Option<String>,
    pub effective_budget: OperatingWindowBudget,
    pub active_override: Option<WindowOverride>,
    pub committed: CommittedUsage,
    pub reserved: ReservedUsage,
    pub unknown_cost_runs: u64,
}

/// Confirmation returned after settling a reservation without double-counting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacitySettlementReceipt {
    pub reservation_id: String,
    pub committed: CommittedUsage,
    pub reserved: ReservedUsage,
    pub unknown_cost_runs: u64,
}

/// Errors returned when settling a reservation that is already settled or unknown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapacitySettlementError {
    AlreadySettled { reservation_id: String },
    UnknownReservation { reservation_id: String },
}

impl fmt::Display for CapacitySettlementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadySettled { reservation_id } => {
                write!(f, "reservation {reservation_id} was already settled")
            }
            Self::UnknownReservation { reservation_id } => {
                write!(f, "unknown reservation {reservation_id}")
            }
        }
    }
}
impl std::error::Error for CapacitySettlementError {}

#[derive(Default)]
struct LedgerState {
    budget: OperatingWindowBudget,
    active_override: Option<WindowOverride>,
    paused: bool,
    pause_reason: Option<String>,
    window_epoch: u64,
    next_seq: u64,
    active: HashMap<String, CapacityReservation>,
    settled_ids: HashSet<String>,
    committed: CommittedUsage,
    reserved: ReservedUsage,
    unknown_cost_runs: u64,
}

impl LedgerState {
    fn new(budget: OperatingWindowBudget) -> Self {
        Self::new_with_counters(budget, 1, 1)
    }

    fn new_with_counters(budget: OperatingWindowBudget, window_epoch: u64, next_seq: u64) -> Self {
        Self {
            budget,
            window_epoch,
            next_seq,
            ..Self::default()
        }
    }

    fn effective_budget_and_override(
        &self,
        now_ms: i64,
    ) -> (OperatingWindowBudget, Option<WindowOverride>) {
        match &self.active_override {
            Some(ov) if ov.is_active(now_ms) => {
                (ov.apply_to(&self.budget, now_ms), Some(ov.clone()))
            }
            _ => (self.budget.clone(), None),
        }
    }
}

/// Thread-safe, in-memory operating-window capacity and spend reservation ledger.
pub struct OperatingWindowLedger {
    state: Mutex<LedgerState>,
}

impl OperatingWindowLedger {
    /// Creates a new ledger for `budget`.
    pub fn new(budget: OperatingWindowBudget) -> Self {
        Self {
            state: Mutex::new(LedgerState::new(budget)),
        }
    }

    /// Creates a new ledger using [`OperatingWindowBudget::default`].
    pub fn with_default_budget() -> Self {
        Self::new(OperatingWindowBudget::default())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LedgerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Atomically checks pause state, window bounds, active overrides, unknown-cost
    /// policy, and all resource ceilings under one lock before issuing a reservation.
    pub fn reserve(&self, req: CapacityReservationRequest, now_ms: i64) -> CapacityDecision {
        let mut state = self.lock();

        if state.paused {
            return CapacityDecision::Paused {
                reason: state
                    .pause_reason
                    .clone()
                    .unwrap_or_else(|| "operating window is paused".to_owned()),
            };
        }
        if now_ms < state.budget.window_start_utc_ms || now_ms >= state.budget.window_end_utc_ms {
            return CapacityDecision::OutsideWindow {
                now_utc_ms: now_ms,
                window_start_utc_ms: state.budget.window_start_utc_ms,
                window_end_utc_ms: state.budget.window_end_utc_ms,
            };
        }
        if state
            .active_override
            .as_ref()
            .is_some_and(|ov| !ov.is_active(now_ms))
        {
            state.active_override = None;
        }
        let (effective, _) = state.effective_budget_and_override(now_ms);
        let (c, r) = (&state.committed, &state.reserved);
        for (res, used, want, lim) in [
            (
                CapacityResource::Workers,
                u64::from(r.active_workers),
                u64::from(req.workers),
                u64::from(effective.max_concurrent_workers),
            ),
            (
                CapacityResource::Computers,
                u64::from(r.active_computers),
                u64::from(req.computers),
                u64::from(effective.max_active_computers),
            ),
            (
                CapacityResource::InputTokens,
                c.input_tokens.saturating_add(r.input_tokens),
                req.estimated_input_tokens,
                effective.max_input_tokens,
            ),
            (
                CapacityResource::OutputTokens,
                c.output_tokens.saturating_add(r.output_tokens),
                req.estimated_output_tokens,
                effective.max_output_tokens,
            ),
        ] {
            if let Err(decision) = check_u64_cap(res, used, want, lim) {
                return decision;
            }
        }
        match req.estimated_cost_micros {
            Some(est_cost) => {
                let limit = effective.max_cost_micros.unwrap_or(u64::MAX);
                let Some(used_cost) = c.cost_micros.checked_add(r.cost_micros) else {
                    return CapacityDecision::Exceeded {
                        resource: CapacityResource::CostMicros,
                        requested: est_cost,
                        available: 0,
                        limit,
                    };
                };
                if let Err(decision) =
                    check_u64_cap(CapacityResource::CostMicros, used_cost, est_cost, limit)
                {
                    return decision;
                }
            }
            None if req.spend_sensitive => {
                return CapacityDecision::HoldUnknownCost {
                    reason: "estimated cost is unknown for a spend-sensitive operation".to_owned(),
                };
            }
            None => {}
        }
        let seq = state.next_seq;
        state.next_seq = state.next_seq.saturating_add(1);
        let reservation_id = format!("res-w{}-{seq}", state.window_epoch);
        let reservation = CapacityReservation {
            reservation_id: reservation_id.clone(),
            window_id: state.budget.window_id.clone(),
            worker_id: req.worker_id,
            workers: req.workers,
            computers: req.computers,
            reserved_input_tokens: req.estimated_input_tokens,
            reserved_output_tokens: req.estimated_output_tokens,
            reserved_cost_micros: req.estimated_cost_micros,
            created_at_utc_ms: now_ms,
        };
        let r = &mut state.reserved;
        r.active_workers = r.active_workers.saturating_add(reservation.workers);
        r.active_computers = r.active_computers.saturating_add(reservation.computers);
        r.input_tokens = r
            .input_tokens
            .saturating_add(reservation.reserved_input_tokens);
        r.output_tokens = r
            .output_tokens
            .saturating_add(reservation.reserved_output_tokens);
        match reservation.reserved_cost_micros {
            Some(est_cost) => r.cost_micros = r.cost_micros.saturating_add(est_cost),
            None => r.unknown_cost_reservations = r.unknown_cost_reservations.saturating_add(1),
        }
        r.active_reservations = r.active_reservations.saturating_add(1);
        state.active.insert(reservation_id, reservation.clone());
        CapacityDecision::Admitted(reservation)
    }

    /// Atomically releases an active reservation and commits actual usage.
    ///
    /// Re-settling the same `reservation_id` is rejected with
    /// [`CapacitySettlementError::AlreadySettled`] without modifying counters.
    pub fn settle(
        &self,
        reservation_id: &str,
        actuals: CapacitySettlement,
    ) -> Result<CapacitySettlementReceipt, CapacitySettlementError> {
        let mut state = self.lock();

        if state.settled_ids.contains(reservation_id) {
            return Err(CapacitySettlementError::AlreadySettled {
                reservation_id: reservation_id.to_owned(),
            });
        }
        let Some(reservation) = state.active.remove(reservation_id) else {
            return Err(CapacitySettlementError::UnknownReservation {
                reservation_id: reservation_id.to_owned(),
            });
        };

        let r = &mut state.reserved;
        r.active_workers = r.active_workers.saturating_sub(reservation.workers);
        r.active_computers = r.active_computers.saturating_sub(reservation.computers);
        r.input_tokens = r
            .input_tokens
            .saturating_sub(reservation.reserved_input_tokens);
        r.output_tokens = r
            .output_tokens
            .saturating_sub(reservation.reserved_output_tokens);
        match reservation.reserved_cost_micros {
            Some(est_cost) => r.cost_micros = r.cost_micros.saturating_sub(est_cost),
            None => r.unknown_cost_reservations = r.unknown_cost_reservations.saturating_sub(1),
        }
        r.active_reservations = r.active_reservations.saturating_sub(1);

        let c = &mut state.committed;
        c.input_tokens = c.input_tokens.saturating_add(actuals.actual_input_tokens);
        c.output_tokens = c.output_tokens.saturating_add(actuals.actual_output_tokens);
        c.settled_runs = c.settled_runs.saturating_add(1);
        match actuals.actual_cost_micros {
            Some(actual_cost) => c.cost_micros = c.cost_micros.saturating_add(actual_cost),
            None => state.unknown_cost_runs = state.unknown_cost_runs.saturating_add(1),
        }

        state.settled_ids.insert(reservation_id.to_owned());

        Ok(CapacitySettlementReceipt {
            reservation_id: reservation_id.to_owned(),
            committed: state.committed.clone(),
            reserved: state.reserved.clone(),
            unknown_cost_runs: state.unknown_cost_runs,
        })
    }

    /// Immediately pauses the operating window so new starts are blocked while active runs settle.
    pub fn pause_window(&self) {
        self.pause_window_with_reason("operating window paused");
    }
    /// Immediately pauses the operating window with an explicit operator reason.
    pub fn pause_window_with_reason(&self, reason: impl Into<String>) {
        let mut state = self.lock();
        state.paused = true;
        state.pause_reason = Some(reason.into());
    }
    /// Resumes a paused operating window.
    pub fn resume_window(&self) {
        let mut state = self.lock();
        state.paused = false;
        state.pause_reason = None;
    }
    /// Installs a time-bounded cap override. Expired overrides are ignored at evaluation time.
    pub fn set_override(&self, window_override: WindowOverride) {
        self.lock().active_override = Some(window_override);
    }
    /// Removes any configured cap override.
    pub fn clear_override(&self) {
        self.lock().active_override = None;
    }
    /// Resets the ledger for a fresh operating window while preserving monotonic
    /// `window_epoch` and `next_seq` so prior-window reservation IDs can never collide.
    pub fn reset_window(&self, budget: OperatingWindowBudget) {
        let mut state = self.lock();
        let next_epoch = state.window_epoch.saturating_add(1);
        let next_seq = state.next_seq;
        *state = LedgerState::new_with_counters(budget, next_epoch, next_seq);
    }

    /// Returns an atomic snapshot separating `committed`, `reserved`, and `unknown_cost_runs`.
    pub fn snapshot(&self, now_ms: i64) -> CapacityLedgerSnapshot {
        let state = self.lock();
        let (effective_budget, active_override) = state.effective_budget_and_override(now_ms);
        CapacityLedgerSnapshot {
            window_id: state.budget.window_id.clone(),
            window_start_utc_ms: state.budget.window_start_utc_ms,
            window_end_utc_ms: state.budget.window_end_utc_ms,
            timezone: state.budget.timezone.clone(),
            paused: state.paused,
            pause_reason: state.pause_reason.clone(),
            effective_budget,
            active_override,
            committed: state.committed.clone(),
            reserved: state.reserved.clone(),
            unknown_cost_runs: state.unknown_cost_runs,
        }
    }
}

fn check_u64_cap(
    resource: CapacityResource,
    used: u64,
    requested: u64,
    limit: u64,
) -> Result<(), CapacityDecision> {
    let available = limit.saturating_sub(used);
    if requested > available {
        return Err(CapacityDecision::Exceeded {
            resource,
            requested,
            available,
            limit,
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
