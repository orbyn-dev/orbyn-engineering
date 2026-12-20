use crate::crew::tests::background::issue_listeners::{Issues, add_tracker_origin, connect_reader};
use crate::crew::tests::background::listeners::{NOW, crew_with, good, project};
use crate::crew::tests::support::harness::{World, world};
use serde_json::json;

async fn dependency_crew(w: &World, name: &str, ecosystem: Option<&str>, on: bool) -> String {
    let trigger = match ecosystem {
        Some(ecosystem) => json!({ "kind": "dependency_update", "ecosystem": ecosystem }),
        None => json!({ "kind": "dependency_update" }),
    };
    crew_with(w, name, trigger, on).await
}
use crate::issues::{DependencyFeed, DependencyUpdate};

#[tokio::test]
async fn dependency_updates_mark_matching_watched_features_at_risk() {
    let w = world(true, good()).await;
    add_tracker_origin(&w).await;
    let reader = Issues::new(Vec::new());
    *reader.dependency.lock().unwrap() = DependencyFeed::Updates(vec![DependencyUpdate {
        key: "alert-1".into(),
        ecosystem: Some("cargo".into()),
    }]);
    connect_reader(&w, reader.clone()).await;
    let _id = dependency_crew(&w, "Deps", Some("cargo"), true).await;

    let project_id = project(&w);
    let bound_paths = vec!["Cargo.lock".to_owned()];
    let ts = crate::util::now();
    w.core
        .store
        .upsert_crew_feature_health(crate::store::crew_maintenance::RegisterFeatureParams {
            id: "feat-dependency-wiring",
            project_id: &project_id,
            feature_key: "dependency-wiring",
            title: "Dependency wiring",
            health_state: orbyn_contracts::FeatureHealthState::Verified,
            bound_decision_ids: &[],
            bound_check_ids: &[],
            bound_paths: &bound_paths,
            bound_design_frames: &[],
            verified_revision: Some("rev-before"),
            watcher_enabled: true,
            evidence_uri: Some("artifact://dependency-before"),
            now_ts: &ts,
        })
        .unwrap();

    // The first feed is a baseline: it records no dependency drift.
    w.core.crew_background_listeners_tick(NOW).await.unwrap();
    assert_eq!(
        w.core
            .store
            .get_crew_feature_health(&project_id, "feat-dependency-wiring")
            .unwrap()
            .health_state,
        orbyn_contracts::FeatureHealthState::Verified
    );

    // A later update fires the listener's real producer, which writes the
    // DependencyCompat observation and marks the bound feature AtRisk.
    *reader.dependency.lock().unwrap() = DependencyFeed::Updates(vec![
        DependencyUpdate {
            key: "alert-1".into(),
            ecosystem: Some("cargo".into()),
        },
        DependencyUpdate {
            key: "alert-2".into(),
            ecosystem: Some("cargo".into()),
        },
    ]);
    w.core
        .crew_background_listeners_tick(NOW + 60)
        .await
        .unwrap();
    assert_eq!(
        w.core
            .store
            .get_crew_feature_health(&project_id, "feat-dependency-wiring")
            .unwrap()
            .health_state,
        orbyn_contracts::FeatureHealthState::AtRisk
    );
    assert!(
        w.core
            .store
            .list_always_on_observations(&project_id)
            .unwrap()
            .iter()
            .any(|observation| {
                observation.kind == orbyn_contracts::AlwaysOnObservationKind::DependencyCompat
                    && observation.source_key == "alert-2"
            }),
        "the dependency producer records its observation"
    );
}
