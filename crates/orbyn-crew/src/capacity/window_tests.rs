//! Deterministic tests for the operating-window capacity and spend ledger.
//! Zero sleeps: concurrency tests synchronize with `std::sync::Barrier`.

use std::sync::{Arc, Barrier};

use super::*;

const WINDOW_START: i64 = 1_700_000_000_000;
const WINDOW_END: i64 = 1_700_086_400_000;
const NOW: i64 = 1_700_010_000_000;

fn ledger(w: u32, c: u32, inp: u64, out: u64, cost: Option<u64>) -> Arc<OperatingWindowLedger> {
    Arc::new(OperatingWindowLedger::new(OperatingWindowBudget {
        window_id: "win-2026-12-21".to_owned(),
        window_start_utc_ms: WINDOW_START,
        window_end_utc_ms: WINDOW_END,
        timezone: "America/Los_Angeles".to_owned(),
        max_concurrent_workers: w,
        max_active_computers: c,
        max_input_tokens: inp,
        max_output_tokens: out,
        max_cost_micros: cost,
    }))
}

fn req_with(
    w: &str,
    computers: u32,
    inp: u64,
    cost: Option<u64>,
    sensitive: bool,
) -> CapacityReservationRequest {
    CapacityReservationRequest {
        worker_id: w.to_owned(),
        workers: 1,
        computers,
        estimated_input_tokens: inp,
        estimated_output_tokens: 500,
        estimated_cost_micros: cost,
        spend_sensitive: sensitive,
    }
}

fn req(worker: &str) -> CapacityReservationRequest {
    req_with(worker, 0, 1_000, Some(50_000), false)
}

fn actuals(input: u64, output: u64, cost: Option<u64>) -> CapacitySettlement {
    CapacitySettlement {
        actual_input_tokens: input,
        actual_output_tokens: output,
        actual_cost_micros: cost,
    }
}

fn exceeded(
    resource: CapacityResource,
    requested: u64,
    available: u64,
    limit: u64,
) -> CapacityDecision {
    CapacityDecision::Exceeded {
        resource,
        requested,
        available,
        limit,
    }
}

fn admit(
    ledger: &OperatingWindowLedger,
    r: CapacityReservationRequest,
    now: i64,
) -> CapacityReservation {
    match ledger.reserve(r, now) {
        CapacityDecision::Admitted(res) => res,
        other => panic!("expected admitted, got {other:?}"),
    }
}

fn race_admitted(
    ledger: &Arc<OperatingWindowLedger>,
    threads: usize,
    make_req: impl Fn(usize) -> CapacityReservationRequest + Sync,
) -> usize {
    let barrier = Arc::new(Barrier::new(threads));
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|i| {
                let ledger = Arc::clone(ledger);
                let barrier = Arc::clone(&barrier);
                let r = make_req(i);
                scope.spawn(move || {
                    barrier.wait();
                    matches!(ledger.reserve(r, NOW), CapacityDecision::Admitted(_))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|&ok| ok)
            .count()
    })
}

#[test]
fn concurrent_race_enforces_worker_computer_token_and_cost_ceilings_without_oversubscription() {
    let w_ledger = ledger(4, 16, 1_000_000, 1_000_000, Some(10_000_000));
    assert_eq!(race_admitted(&w_ledger, 16, |i| req(&format!("w-{i}"))), 4);
    let s = w_ledger.snapshot(NOW);
    assert_eq!(s.reserved.active_workers, 4);
    assert_eq!(s.reserved.active_reservations, 4);
    assert_eq!(s.committed.settled_runs, 0);

    let c_ledger = ledger(12, 2, 1_000_000, 1_000_000, Some(10_000_000));
    assert_eq!(
        race_admitted(&c_ledger, 12, |i| req_with(
            &format!("c-{i}"),
            1,
            1_000,
            Some(50_000),
            false
        )),
        2
    );
    assert_eq!(c_ledger.snapshot(NOW).reserved.active_computers, 2);

    // 10 threads each need 3_000 input tokens & 150_000 micros; cap allows at most 3.
    let s_ledger = ledger(10, 10, 10_000, 10_000, Some(500_000));
    assert_eq!(
        race_admitted(&s_ledger, 10, |i| req_with(
            &format!("s-{i}"),
            0,
            3_000,
            Some(150_000),
            false
        )),
        3
    );
    let ss = s_ledger.snapshot(NOW);
    assert_eq!(
        (ss.reserved.input_tokens, ss.reserved.cost_micros),
        (9_000, 450_000)
    );
}

#[test]
fn settlement_replaces_reservation_with_actuals_without_double_counting() {
    let ledger = ledger(4, 2, 10_000, 4_000, Some(500_000));
    let r = CapacityReservationRequest {
        computers: 1,
        estimated_input_tokens: 2_000,
        estimated_output_tokens: 800,
        estimated_cost_micros: Some(100_000),
        ..req("worker-1")
    };

    let reservation = admit(&ledger, r, NOW);
    let mid = ledger.snapshot(NOW);
    let r = &mid.reserved;
    assert_eq!(
        (
            r.active_workers,
            r.active_computers,
            r.input_tokens,
            r.output_tokens,
            r.cost_micros
        ),
        (1, 1, 2_000, 800, 100_000)
    );
    assert_eq!(mid.committed, CommittedUsage::default());

    let settled = actuals(1_250, 420, Some(62_500));
    let receipt = ledger
        .settle(&reservation.reservation_id, settled.clone())
        .expect("first settle succeeds");
    assert_eq!(receipt.reserved, ReservedUsage::default());
    assert_eq!(receipt.unknown_cost_runs, 0);
    let c = &receipt.committed;
    assert_eq!(
        (
            c.input_tokens,
            c.output_tokens,
            c.cost_micros,
            c.settled_runs
        ),
        (1_250, 420, 62_500, 1)
    );

    // Duplicate settle is rejected without double-counting; unknown id is rejected cleanly.
    assert_eq!(
        ledger.settle(&reservation.reservation_id, settled),
        Err(CapacitySettlementError::AlreadySettled {
            reservation_id: reservation.reservation_id.clone()
        })
    );
    assert_eq!(
        ledger.settle("res-9999", actuals(100, 50, Some(1_000))),
        Err(CapacitySettlementError::UnknownReservation {
            reservation_id: "res-9999".to_owned()
        })
    );

    let after = ledger.snapshot(NOW);
    assert_eq!(after.committed, receipt.committed);
    assert_eq!(after.reserved, ReservedUsage::default());
}

#[test]
fn unknown_cost_enforces_known_caps_holds_spend_sensitive_and_separates_snapshot_counters() {
    let ledger = ledger(2, 1, 3_000, 1_500, Some(200_000));

    // 1. Spend-sensitive operation with unknown cost is held even when known caps have room.
    let held = ledger.reserve(req_with("spend-sensitive", 0, 1_000, None, true), NOW);
    assert!(matches!(held, CapacityDecision::HoldUnknownCost { .. }));

    // 2. Non-spend-sensitive unknown-cost request is still bounded by known caps (input tokens).
    assert_eq!(
        ledger.reserve(req_with("too-many-tokens", 0, 3_001, None, false), NOW),
        exceeded(CapacityResource::InputTokens, 3_001, 3_000, 3_000)
    );

    // 3. Admit one unknown-cost non-spend-sensitive reservation and one known-cost reservation.
    let unknown_res = admit(
        &ledger,
        req_with("unknown-cost", 1, 1_000, None, false),
        NOW,
    );
    assert_eq!(
        ledger.reserve(req_with("second-browser", 1, 1_000, None, false), NOW),
        exceeded(CapacityResource::Computers, 1, 0, 1)
    );
    let known_res = admit(
        &ledger,
        req_with("known-cost", 0, 1_000, Some(75_000), true),
        NOW,
    );

    let mid = ledger.snapshot(NOW);
    assert_eq!(mid.reserved.active_workers, 2);
    assert_eq!(mid.reserved.active_computers, 1);
    assert_eq!(mid.reserved.cost_micros, 75_000);
    assert_eq!(mid.reserved.unknown_cost_reservations, 1);
    assert_eq!(mid.committed.cost_micros, 0);
    assert_eq!(mid.unknown_cost_runs, 0);

    // Settle unknown-cost reservation with actual_cost_micros: None -> increments unknown_cost_runs.
    ledger
        .settle(&unknown_res.reservation_id, actuals(900, 400, None))
        .unwrap();
    let s1 = ledger.snapshot(NOW);
    assert_eq!(
        (
            s1.unknown_cost_runs,
            s1.committed.cost_micros,
            s1.committed.input_tokens
        ),
        (1, 0, 900)
    );
    assert_eq!(
        (
            s1.reserved.cost_micros,
            s1.reserved.unknown_cost_reservations
        ),
        (75_000, 0)
    );

    // Settle known-cost reservation with explicit Some(0) -> does NOT increment unknown_cost_runs.
    ledger
        .settle(&known_res.reservation_id, actuals(800, 300, Some(0)))
        .unwrap();
    let s2 = ledger.snapshot(NOW);
    assert_eq!(
        (
            s2.unknown_cost_runs,
            s2.committed.settled_runs,
            s2.committed.cost_micros
        ),
        (1, 2, 0)
    );
    assert_eq!(
        (s2.committed.input_tokens, s2.committed.output_tokens),
        (1_700, 700)
    );
    assert_eq!(s2.reserved, ReservedUsage::default());
}

#[test]
fn expired_override_never_raises_caps_or_grants_authority() {
    let ledger = ledger(1, 1, 2_000, 1_000, Some(100_000));
    let expires_at = NOW + 1_000;
    ledger.set_override(WindowOverride {
        override_id: "ovr-1".to_owned(),
        expires_at_utc_ms: expires_at,
        max_concurrent_workers: Some(3),
        max_active_computers: Some(3),
        max_input_tokens: Some(10_000),
        max_output_tokens: Some(5_000),
        max_cost_micros: Some(500_000),
        reason: "incident burst".to_owned(),
    });

    assert!(ledger.snapshot(NOW).active_override.is_some());
    let first = admit(&ledger, req("w-1"), NOW);
    let second = admit(&ledger, req("w-2"), NOW + 999);

    for expired_ts in [expires_at, expires_at + 1] {
        let snap = ledger.snapshot(expired_ts);
        assert!(snap.active_override.is_none());
        assert_eq!(
            (
                snap.effective_budget.max_concurrent_workers,
                snap.effective_budget.max_cost_micros
            ),
            (1, Some(100_000))
        );
        assert_eq!(
            ledger.reserve(req("w-3"), expired_ts),
            exceeded(CapacityResource::Workers, 1, 0, 1)
        );
    }

    ledger
        .settle(&first.reservation_id, actuals(0, 0, Some(0)))
        .unwrap();
    ledger
        .settle(&second.reservation_id, actuals(0, 0, Some(0)))
        .unwrap();
    assert_eq!(
        ledger.reserve(req_with("w-big", 0, 2_500, Some(50_000), false), expires_at),
        exceeded(CapacityResource::InputTokens, 2_500, 2_000, 2_000)
    );
}

#[test]
fn pause_while_workers_race_blocks_new_starts_and_allows_inflight_settlement() {
    let ledger = ledger(16, 16, 1_000_000, 1_000_000, Some(10_000_000));
    let inflight = admit(&ledger, req("pre-pause-worker"), NOW);

    let worker_threads = 8;
    let barrier = Arc::new(Barrier::new(worker_threads + 1));
    let race_results: Vec<CapacityDecision> = std::thread::scope(|scope| {
        let (pause_ledger, pause_barrier) = (Arc::clone(&ledger), Arc::clone(&barrier));
        let pauser = scope.spawn(move || {
            pause_barrier.wait();
            pause_ledger.pause_window_with_reason("operator emergency pause");
        });
        let workers: Vec<_> = (0..worker_threads)
            .map(|i| {
                let (ledger, barrier) = (Arc::clone(&ledger), Arc::clone(&barrier));
                scope.spawn(move || {
                    barrier.wait();
                    ledger.reserve(req(&format!("racer-{i}")), NOW)
                })
            })
            .collect();
        pauser.join().unwrap();
        workers.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut admitted_in_race = Vec::new();
    for decision in race_results {
        match decision {
            CapacityDecision::Admitted(res) => admitted_in_race.push(res),
            CapacityDecision::Paused { .. } => {}
            other => panic!("unexpected decision during pause race: {other:?}"),
        }
    }

    for i in 0..4 {
        assert!(matches!(
            ledger.reserve(req(&format!("post-pause-{i}")), NOW),
            CapacityDecision::Paused { .. }
        ));
    }

    ledger
        .settle(&inflight.reservation_id, actuals(500, 200, Some(10_000)))
        .unwrap();
    for res in &admitted_in_race {
        ledger
            .settle(&res.reservation_id, actuals(100, 50, Some(5_000)))
            .unwrap();
    }

    let snap = ledger.snapshot(NOW);
    assert!(snap.paused);
    assert_eq!(snap.reserved, ReservedUsage::default());
    assert_eq!(
        snap.committed.settled_runs,
        1 + admitted_in_race.len() as u64
    );

    ledger.resume_window();
    assert!(matches!(
        ledger.reserve(req("after-resume"), NOW),
        CapacityDecision::Admitted(_)
    ));
}

#[test]
fn outside_window_and_overflow_requests_are_rejected() {
    let ledger = ledger(4, 2, 10_000, 4_000, Some(500_000));
    for ts in [WINDOW_START - 1, WINDOW_END] {
        assert_eq!(
            ledger.reserve(req("out-of-bounds"), ts),
            CapacityDecision::OutsideWindow {
                now_utc_ms: ts,
                window_start_utc_ms: WINDOW_START,
                window_end_utc_ms: WINDOW_END,
            }
        );
    }

    assert_eq!(
        ledger.reserve(req_with("overflow", 0, u64::MAX, Some(50_000), false), NOW),
        exceeded(CapacityResource::InputTokens, u64::MAX, 10_000, 10_000)
    );
}
