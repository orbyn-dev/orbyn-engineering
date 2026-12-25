//! Core helpers for per-project operating-window worker, computer, token, and spend
//! capacity reservations. In memory only (not persisted across restarts).

use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    CapacityDecision, CapacityLedgerSnapshot, CapacityReservationRequest, CapacitySettlement,
    CapacitySettlementError, CapacitySettlementReceipt, OperatingWindowBudget, WindowOverride,
};
use crate::app::Core;
use crate::crew::rollback_rehearsal::PlatformQualificationMatrix;
use crate::error::{CoreError, Result};

const PAUSE_REASON_MAX_BYTES: usize = 240;

fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn normalize_pause_reason(reason: Option<String>) -> Result<Option<String>> {
    let Some(raw) = reason else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > PAUSE_REASON_MAX_BYTES || trimmed.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "pause reason must be a single line of at most 240 bytes".into(),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

impl Core {
    /// Returns the operating-window capacity snapshot for an existing project behind Crew Preview.
    pub fn crew_project_window_capacity(&self, project_id: &str) -> Result<CapacityLedgerSnapshot> {
        self.crew_preview_only()?;
        self.store.project(project_id)?;
        Ok(self.crew_window_capacity_snapshot(project_id, unix_now_ms()))
    }

    /// Pauses or resumes operating-window admission for an existing project behind Crew Preview,
    /// returning the updated snapshot. In-flight reservations continue to settle cleanly.
    pub fn crew_set_project_window_capacity_paused(
        &self,
        project_id: &str,
        paused: bool,
        reason: Option<String>,
    ) -> Result<CapacityLedgerSnapshot> {
        self.crew_preview_only()?;
        self.store.project(project_id)?;
        if paused {
            let clean_reason = normalize_pause_reason(reason)?;
            self.crew_pause_window_capacity(project_id, clean_reason);
        } else {
            self.crew_resume_window_capacity(project_id);
        }
        Ok(self.crew_window_capacity_snapshot(project_id, unix_now_ms()))
    }

    /// Returns the honest pilot platform qualification matrix behind Crew Preview.
    pub fn crew_platform_qualification(&self) -> Result<PlatformQualificationMatrix> {
        self.crew_preview_only()?;
        Ok(PlatformQualificationMatrix::pilot_default())
    }

    /// Returns a point-in-time snapshot of `project_id`'s operating-window capacity ledger.
    /// In memory only (not persisted across restarts).
    pub fn crew_window_capacity_snapshot(
        &self,
        project_id: &str,
        now_ms: i64,
    ) -> CapacityLedgerSnapshot {
        self.crew
            .window_capacity_ledger(project_id)
            .snapshot(now_ms)
    }

    /// Atomically reserves worker, computer, token, and spend capacity for `project_id`.
    /// In memory only (not persisted across restarts).
    pub fn crew_reserve_window_capacity(
        &self,
        project_id: &str,
        request: CapacityReservationRequest,
        now_ms: i64,
    ) -> CapacityDecision {
        self.crew
            .window_capacity_ledger(project_id)
            .reserve(request, now_ms)
    }

    /// Atomically settles an active reservation for `project_id` without double-counting.
    /// In memory only (not persisted across restarts).
    pub fn crew_settle_window_capacity(
        &self,
        project_id: &str,
        reservation_id: &str,
        actuals: CapacitySettlement,
    ) -> std::result::Result<CapacitySettlementReceipt, CapacitySettlementError> {
        self.crew
            .window_capacity_ledger(project_id)
            .settle(reservation_id, actuals)
    }

    /// Immediately pauses `project_id`'s operating window while allowing active runs to settle.
    /// In memory only (not persisted across restarts).
    pub fn crew_pause_window_capacity(&self, project_id: &str, reason: Option<String>) {
        let ledger = self.crew.window_capacity_ledger(project_id);
        match reason {
            Some(reason) => ledger.pause_window_with_reason(reason),
            None => ledger.pause_window(),
        }
    }

    /// Resumes `project_id`'s previously paused operating window.
    /// In memory only (not persisted across restarts).
    pub fn crew_resume_window_capacity(&self, project_id: &str) {
        self.crew.window_capacity_ledger(project_id).resume_window();
    }

    /// Configures or rolls over `project_id`'s operating-window budget.
    /// In memory only (not persisted across restarts).
    pub fn crew_configure_window_capacity(&self, project_id: &str, budget: OperatingWindowBudget) {
        self.crew
            .window_capacity_ledger(project_id)
            .reset_window(budget);
    }

    /// Installs a time-bounded cap override on `project_id`'s operating window.
    /// In memory only (not persisted across restarts).
    pub fn crew_set_window_capacity_override(
        &self,
        project_id: &str,
        window_override: WindowOverride,
    ) {
        self.crew
            .window_capacity_ledger(project_id)
            .set_override(window_override);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::crew::capacity::CapacityResource;

    fn test_core() -> (Core, crate::testing::TempDir) {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_preview = true;
        cfg.crew_confine_workers = false;
        (Core::open(cfg).unwrap(), dir)
    }

    fn req(worker: &str, computers: u32, cost: Option<u64>) -> CapacityReservationRequest {
        CapacityReservationRequest {
            worker_id: worker.to_owned(),
            workers: 1,
            computers,
            estimated_input_tokens: 1_500,
            estimated_output_tokens: 500,
            estimated_cost_micros: cost,
            spend_sensitive: true,
        }
    }

    #[test]
    fn core_window_capacity_helpers_are_scoped_per_project_and_settle_cleanly() {
        let (core, _dir) = test_core();
        let now = 1_700_010_000_000;
        let (proj_a, proj_b) = ("proj-a", "proj-b");

        core.crew_configure_window_capacity(
            proj_a,
            OperatingWindowBudget {
                window_id: "win-proj-a".to_owned(),
                window_start_utc_ms: now - 10_000,
                window_end_utc_ms: now + 86_400_000,
                timezone: "UTC".to_owned(),
                max_concurrent_workers: 2,
                max_active_computers: 1,
                max_input_tokens: 5_000,
                max_output_tokens: 2_000,
                max_cost_micros: Some(250_000),
            },
        );

        let res_a =
            match core.crew_reserve_window_capacity(proj_a, req("worker-a1", 1, Some(50_000)), now)
            {
                CapacityDecision::Admitted(res) => res,
                other => panic!("expected admitted, got {other:?}"),
            };

        // Second browser request on proj_a hits its 1-computer ceiling.
        assert_eq!(
            core.crew_reserve_window_capacity(proj_a, req("worker-a2", 1, Some(10_000)), now),
            CapacityDecision::Exceeded {
                resource: CapacityResource::Computers,
                requested: 1,
                available: 0,
                limit: 1,
            }
        );

        // Pausing proj_a blocks new starts on proj_a without affecting proj_b.
        core.crew_pause_window_capacity(proj_a, Some("maintenance".to_owned()));
        assert!(matches!(
            core.crew_reserve_window_capacity(proj_a, req("worker-a3", 0, Some(1_000)), now),
            CapacityDecision::Paused { .. }
        ));
        assert!(matches!(
            core.crew_reserve_window_capacity(proj_b, req("worker-b1", 1, Some(10_000)), now),
            CapacityDecision::Admitted(_)
        ));
        let snap_b = core.crew_window_capacity_snapshot(proj_b, now);
        assert!(!snap_b.paused);
        assert_eq!(snap_b.reserved.active_workers, 1);

        // In-flight reservation on proj_a still settles cleanly; duplicate settle rejected.
        let settlement = CapacitySettlement {
            actual_input_tokens: 1_200,
            actual_output_tokens: 300,
            actual_cost_micros: None,
        };
        let receipt = core
            .crew_settle_window_capacity(proj_a, &res_a.reservation_id, settlement.clone())
            .expect("in-flight reservation settles while paused");
        assert_eq!(receipt.unknown_cost_runs, 1);
        assert_eq!(receipt.committed.input_tokens, 1_200);
        assert_eq!(
            core.crew_settle_window_capacity(proj_a, &res_a.reservation_id, settlement),
            Err(CapacitySettlementError::AlreadySettled {
                reservation_id: res_a.reservation_id,
            })
        );

        let snap_a = core.crew_window_capacity_snapshot(proj_a, now);
        assert!(snap_a.paused);
        assert_eq!(snap_a.pause_reason.as_deref(), Some("maintenance"));
        assert_eq!(snap_a.unknown_cost_runs, 1);
        assert_eq!(snap_a.committed.input_tokens, 1_200);
        assert_eq!(snap_a.committed.output_tokens, 300);
        assert_eq!(snap_a.committed.cost_micros, 0);
        assert_eq!(
            snap_a.reserved.active_workers + snap_a.reserved.active_computers,
            0
        );
    }
}
