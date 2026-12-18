use super::*;

/// The in-memory record ring is bounded at 512 entries; the baseline count helper is global.
#[tokio::test]
async fn observation_record_ring_is_bounded_and_baseline_count_is_global() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let edge = WakeEdge::ReviewNotice {
        subject: "subject-ring".into(),
        notice: "review:ring".into(),
    };
    // 1 baseline_unknown + 512 unchanged_idle candidates: the ring keeps only the latest 512.
    for _ in 0..(512 + 1) {
        let _ = record(&core, &project_id, &thread_id, edge.clone());
    }
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 513);
    assert_eq!(snapshot.records.len(), 512, "record ring evicts the oldest");
    assert_eq!(snapshot.records[0].class, "unchanged_idle");
    assert_eq!(snapshot.records.last().unwrap().class, "unchanged_idle");
    assert_eq!(snapshot.baselines, 1);
    assert_eq!(
        core.wake_observation_baseline_count(),
        1,
        "the global test-only helper counts the only baseline"
    );
    core.runs.shutdown().await;
}
