//! Core helpers for operating-window worker, computer, token, and spend capacity reservations.

use super::{
    CapacityDecision, CapacityLedgerSnapshot, CapacityReservationRequest, CapacitySettlement,
    CapacitySettlementError, CapacitySettlementReceipt, OperatingWindowBudget, WindowOverride,
};
use crate::app::Core;

impl Core {
    /// Returns a point-in-time snapshot of the active operating window's capacity ledger.
    pub fn crew_window_capacity_snapshot(&self, now_ms: i64) -> CapacityLedgerSnapshot {
        self.crew.window_capacity.snapshot(now_ms)
    }
    /// Atomically reserves worker, computer, token, and spend capacity for the active window.
    pub fn crew_reserve_window_capacity(
        &self,
        request: CapacityReservationRequest,
        now_ms: i64,
    ) -> CapacityDecision {
        self.crew.window_capacity.reserve(request, now_ms)
    }
    /// Atomically settles an active reservation with actual usage without double-counting.
    pub fn crew_settle_window_capacity(
        &self,
        reservation_id: &str,
        actuals: CapacitySettlement,
    ) -> std::result::Result<CapacitySettlementReceipt, CapacitySettlementError> {
        self.crew.window_capacity.settle(reservation_id, actuals)
    }
    /// Immediately pauses the active operating window while allowing active runs to settle.
    pub fn crew_pause_window_capacity(&self, reason: Option<String>) {
        match reason {
            Some(reason) => self.crew.window_capacity.pause_window_with_reason(reason),
            None => self.crew.window_capacity.pause_window(),
        }
    }
    /// Resumes a previously paused operating window.
    pub fn crew_resume_window_capacity(&self) {
        self.crew.window_capacity.resume_window();
    }
    /// Configures or rolls over the active operating-window budget.
    pub fn crew_configure_window_capacity(&self, budget: OperatingWindowBudget) {
        self.crew.window_capacity.reset_window(budget);
    }
    /// Installs a time-bounded cap override on the active operating window.
    pub fn crew_set_window_capacity_override(&self, window_override: WindowOverride) {
        self.crew.window_capacity.set_override(window_override);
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
    fn core_window_capacity_helpers_reserve_settle_pause_and_snapshot() {
        let (core, _dir) = test_core();
        let now = 1_700_010_000_000;

        core.crew_configure_window_capacity(OperatingWindowBudget {
            window_id: "win-core-test".to_owned(),
            window_start_utc_ms: now - 10_000,
            window_end_utc_ms: now + 86_400_000,
            timezone: "UTC".to_owned(),
            max_concurrent_workers: 2,
            max_active_computers: 1,
            max_input_tokens: 5_000,
            max_output_tokens: 2_000,
            max_cost_micros: Some(250_000),
        });

        let reservation =
            match core.crew_reserve_window_capacity(req("core-worker-1", 1, Some(50_000)), now) {
                CapacityDecision::Admitted(res) => res,
                other => panic!("expected admitted, got {other:?}"),
            };

        // Second browser request hits the 1-computer ceiling.
        assert_eq!(
            core.crew_reserve_window_capacity(req("core-worker-2", 1, Some(10_000)), now),
            CapacityDecision::Exceeded {
                resource: CapacityResource::Computers,
                requested: 1,
                available: 0,
                limit: 1,
            }
        );

        // Pause blocks new starts while in-flight reservation still settles cleanly.
        core.crew_pause_window_capacity(Some("maintenance".to_owned()));
        assert!(matches!(
            core.crew_reserve_window_capacity(req("core-worker-3", 0, Some(1_000)), now),
            CapacityDecision::Paused { .. }
        ));

        let settlement = CapacitySettlement {
            actual_input_tokens: 1_200,
            actual_output_tokens: 300,
            actual_cost_micros: None,
        };
        let receipt = core
            .crew_settle_window_capacity(&reservation.reservation_id, settlement.clone())
            .expect("in-flight reservation settles while paused");
        assert_eq!(receipt.unknown_cost_runs, 1);
        assert_eq!(receipt.committed.input_tokens, 1_200);
        assert_eq!(receipt.committed.cost_micros, 0);

        // Duplicate settle rejected without double-counting.
        assert_eq!(
            core.crew_settle_window_capacity(&reservation.reservation_id, settlement),
            Err(CapacitySettlementError::AlreadySettled {
                reservation_id: reservation.reservation_id,
            })
        );

        let snap = core.crew_window_capacity_snapshot(now);
        assert!(snap.paused);
        assert_eq!(snap.pause_reason.as_deref(), Some("maintenance"));
        assert_eq!(snap.unknown_cost_runs, 1);
        assert_eq!(snap.committed.input_tokens, 1_200);
        assert_eq!(snap.committed.output_tokens, 300);
        assert_eq!(snap.committed.cost_micros, 0);
        assert_eq!(
            snap.reserved.active_workers + snap.reserved.active_computers,
            0
        );
    }
}
