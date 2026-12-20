use std::collections::BTreeMap;

use async_trait::async_trait;

use super::{
    DeduplicationState, FetchFailure, MonitorError, ObservedUpstream, REQUIRED_UPSTREAMS,
    SnapshotEntry, SnapshotSourceClient, UpstreamCheckStatus, UpstreamEntry, UpstreamSnapshot,
    UpstreamSourceClient, parse_upstream_register, render_review_record, run_monitor_pass,
};

const REAL_UPSTREAM_MD: &str = include_str!("../../UPSTREAM.md");

struct MapClient {
    responses: BTreeMap<String, Result<ObservedUpstream, FetchFailure>>,
}

impl MapClient {
    fn from_entries(entries: &[UpstreamEntry]) -> Self {
        let responses = entries
            .iter()
            .map(|e| {
                (
                    e.repo_slug.clone(),
                    Ok(obs(&e.reviewed_commit, Some(&e.pinned_license), 0)),
                )
            })
            .collect();
        Self { responses }
    }
}

fn obs(commit: &str, license: Option<&str>, ahead_by: u64) -> ObservedUpstream {
    ObservedUpstream {
        observed_commit: commit.to_owned(),
        default_branch: "main".to_owned(),
        observed_license: license.map(str::to_owned),
        latest_release_tag: None,
        ahead_by,
        changed_paths: Vec::new(),
        truncated_pagination: false,
    }
}

#[async_trait]
impl UpstreamSourceClient for MapClient {
    async fn fetch_head_and_compare(
        &self,
        entry: &UpstreamEntry,
    ) -> Result<ObservedUpstream, FetchFailure> {
        self.responses
            .get(&entry.repo_slug)
            .cloned()
            .unwrap_or_else(|| Err(FetchFailure::MissingRef(entry.repo_slug.clone())))
    }
}

#[test]
fn parses_real_upstream_md_register() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("UPSTREAM.md must parse");
    assert_eq!(entries.len(), REQUIRED_UPSTREAMS.len());
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, REQUIRED_UPSTREAMS);
    assert_eq!(entries[0].repo_slug, "earendil-works/pi");
    assert_eq!(entries[0].pinned_license, "MIT");
    assert_eq!(entries[0].reviewed_commit.len(), 40);
    assert_eq!(entries[1].repo_slug, "vastsa/PI-Desktop");
    assert_eq!(entries[1].pinned_license, "LGPL-3.0");
    assert_eq!(entries[2].repo_slug, "deepseek-ai/deepseek-harness");
    assert_eq!(entries[3].repo_slug, "anomalyco/opencode");
}

#[test]
fn fails_closed_when_required_upstream_missing() {
    let truncated: String = REAL_UPSTREAM_MD
        .lines()
        .filter(|line| !line.contains("OpenCode"))
        .collect::<Vec<_>>()
        .join("\n");
    let err = parse_upstream_register(&truncated).expect_err("must fail when OpenCode is missing");
    assert_eq!(
        err,
        MonitorError::MissingRequiredUpstream("OpenCode".to_owned())
    );
}

#[test]
fn fails_closed_on_invalid_commit_sha() {
    let bad_sha = REAL_UPSTREAM_MD.replace(
        "48ea5afad39f2386efe8381078c36debc27df697",
        "not-a-valid-sha",
    );
    let err = parse_upstream_register(&bad_sha).expect_err("must reject invalid commit SHA");
    assert_eq!(
        err,
        MonitorError::InvalidCommitSha {
            name: "Pi runtime".to_owned(),
            sha: "not-a-valid-sha".to_owned(),
        }
    );
}

#[tokio::test]
async fn unchanged_upstreams_require_no_alert() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let client = MapClient::from_entries(&entries);
    let report = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;

    assert!(!report.alert_required && !report.has_failures && !report.license_drift_detected);
    assert!(
        report
            .results
            .iter()
            .all(|r| matches!(r.status, UpstreamCheckStatus::Unchanged))
    );
    let rendered = render_review_record(&report);
    assert!(rendered.contains("0 changed, 4 unchanged, 0 failed"));
}

#[tokio::test]
async fn detects_commit_drift_release_change_and_affected_paths() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let mut client = MapClient::from_entries(&entries);
    let mut drifted = obs("1111111111111111111111111111111111111111", Some("MIT"), 5);
    drifted.latest_release_tag = Some("v0.9.0".to_owned());
    drifted.changed_paths = vec![
        "packages/coding-agent/src/loop.ts".to_owned(),
        "packages/coding-agent/src/tools.ts".to_owned(),
    ];
    client
        .responses
        .insert("earendil-works/pi".to_owned(), Ok(drifted));

    let report = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;
    assert!(report.alert_required && !report.has_failures && !report.license_drift_detected);
    assert_eq!(
        report.results[0].status,
        UpstreamCheckStatus::Changed {
            commits_ahead: 5,
            changed_paths: vec![
                "packages/coding-agent/src/loop.ts".to_owned(),
                "packages/coding-agent/src/tools.ts".to_owned(),
            ],
            release_changed: true,
            license_changed: false,
        }
    );
    let rendered = render_review_record(&report);
    assert!(rendered.contains("https://github.com/earendil-works/pi/compare/"));
    assert!(rendered.contains("packages/coding-agent/src/loop.ts"));
    assert!(rendered.contains("`v0.9.0` (changed)"));
}

#[tokio::test]
async fn flags_license_drift_prominently() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let mut client = MapClient::from_entries(&entries);
    client.responses.insert(
        "earendil-works/pi".to_owned(),
        Ok(obs(&entries[0].reviewed_commit, Some("Apache-2.0"), 0)),
    );
    let mut desktop = obs(
        "2222222222222222222222222222222222222222",
        Some("GPL-3.0"),
        2,
    );
    desktop.changed_paths = vec!["LICENSE".to_owned()];
    client
        .responses
        .insert("vastsa/PI-Desktop".to_owned(), Ok(desktop));

    let report = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;
    assert!(report.license_drift_detected && report.alert_required);
    let rendered = render_review_record(&report);
    assert!(rendered.contains("WARNING — LICENSE DRIFT DETECTED"));
    assert!(rendered.contains("pinned `MIT` -> observed `Apache-2.0`"));
    assert!(rendered.contains("pinned `LGPL-3.0` -> observed `GPL-3.0`"));
}

#[tokio::test]
async fn deduplicates_repeated_runs_for_same_revision() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let mut client = MapClient::from_entries(&entries);
    let first_drift = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut drifted = obs(first_drift, Some("MIT"), 3);
    drifted.default_branch = "dev".to_owned();
    drifted.latest_release_tag = Some("v1.2.0".to_owned());
    drifted.changed_paths = vec!["packages/opencode/src/session.ts".to_owned()];
    client
        .responses
        .insert("anomalyco/opencode".to_owned(), Ok(drifted.clone()));

    let first = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;
    assert!(first.alert_required);
    assert_eq!(
        first.next_state.last_alerted_commit("anomalyco/opencode"),
        Some(first_drift)
    );

    let second = run_monitor_pass(&entries, &client, &first.next_state).await;
    assert!(!second.alert_required);
    let oc = second
        .results
        .iter()
        .find(|r| r.entry.repo_slug == "anomalyco/opencode")
        .expect("oc");
    assert!(oc.already_alerted && !oc.alert_required);
    assert!(render_review_record(&second).contains("deduplicated"));

    drifted.observed_commit = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned();
    drifted.ahead_by = 4;
    client
        .responses
        .insert("anomalyco/opencode".to_owned(), Ok(drifted));
    let third = run_monitor_pass(&entries, &client, &second.next_state).await;
    assert!(third.alert_required);
}

#[tokio::test]
async fn warns_on_truncated_pagination() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let mut client = MapClient::from_entries(&entries);
    let mut drifted = obs("cccccccccccccccccccccccccccccccccccccccc", Some("MIT"), 350);
    drifted.changed_paths = vec!["src/runner.rs".to_owned()];
    drifted.truncated_pagination = true;
    client
        .responses
        .insert("deepseek-ai/deepseek-harness".to_owned(), Ok(drifted));

    let report = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;
    let rendered = render_review_record(&report);
    assert!(rendered.contains("Pagination warning") && rendered.contains("truncated"));
}

#[tokio::test]
async fn handles_missing_ref_and_rate_limit_with_partial_failure_isolation() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let mut client = MapClient::from_entries(&entries);
    client.responses.insert(
        "earendil-works/pi".to_owned(),
        Err(FetchFailure::MissingRef(
            "pinned commit not found on remote".to_owned(),
        )),
    );
    client.responses.insert(
        "vastsa/PI-Desktop".to_owned(),
        Err(FetchFailure::RateLimited {
            retry_after_secs: Some(120),
        }),
    );
    let mut ds = obs("dddddddddddddddddddddddddddddddddddddddd", Some("MIT"), 1);
    ds.changed_paths = vec!["src/recovery.rs".to_owned()];
    client
        .responses
        .insert("deepseek-ai/deepseek-harness".to_owned(), Ok(ds));

    let report = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;
    assert_eq!(report.results.len(), 4);
    assert!(report.has_failures && report.alert_required);
    assert!(matches!(
        report.results[0].status,
        UpstreamCheckStatus::Failed(FetchFailure::MissingRef(_))
    ));
    assert!(matches!(
        report.results[1].status,
        UpstreamCheckStatus::Failed(FetchFailure::RateLimited {
            retry_after_secs: Some(120)
        })
    ));
    assert!(matches!(
        report.results[2].status,
        UpstreamCheckStatus::Changed {
            commits_ahead: 1,
            ..
        }
    ));
    assert!(matches!(
        report.results[3].status,
        UpstreamCheckStatus::Unchanged
    ));

    let rendered = render_review_record(&report);
    assert!(rendered.contains("1 changed, 1 unchanged, 2 failed"));
    assert!(rendered.contains("retry after 120s"));
    assert!(rendered.contains("pinned commit not found on remote"));
}

#[tokio::test]
async fn snapshot_source_client_roundtrip() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let map = entries
        .iter()
        .map(|e| {
            (
                e.repo_slug.clone(),
                SnapshotEntry::Ok {
                    observed: obs(&e.reviewed_commit, Some(&e.pinned_license), 0),
                },
            )
        })
        .collect();
    let snapshot = UpstreamSnapshot {
        generated_at: Some("2026-12-20T00:00:00Z".to_owned()),
        entries: map,
    };
    let parsed: UpstreamSnapshot =
        serde_json::from_str(&serde_json::to_string(&snapshot).expect("ser")).expect("de");
    let report = run_monitor_pass(
        &entries,
        &SnapshotSourceClient::new(parsed),
        &DeduplicationState::default(),
    )
    .await;
    assert!(!report.alert_required && !report.has_failures);
}

#[tokio::test]
async fn license_drift_on_already_alerted_commit_and_noassertion_re_alerts() {
    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let mut client = MapClient::from_entries(&entries);
    let drifted_sha = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    client.responses.insert(
        "earendil-works/pi".to_owned(),
        Ok(obs(drifted_sha, Some("MIT"), 2)),
    );

    let first = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;
    assert!(first.alert_required && !first.license_drift_detected);

    // Same commit now reports NOASSERTION license -> must re-alert!
    client.responses.insert(
        "earendil-works/pi".to_owned(),
        Ok(obs(drifted_sha, Some("NOASSERTION"), 2)),
    );
    let second = run_monitor_pass(&entries, &client, &first.next_state).await;
    assert!(second.alert_required && second.license_drift_detected);
    assert!(!second.results[0].already_alerted);

    // Subsequent run with the same commit + same NOASSERTION license deduplicates cleanly.
    let third = run_monitor_pass(&entries, &client, &second.next_state).await;
    assert!(!third.alert_required && third.license_drift_detected);
    assert!(third.results[0].already_alerted);
}

#[tokio::test]
async fn rejects_dot_repo_segments_and_sanitizes_rendered_upstream_strings() {
    let dot_url = REAL_UPSTREAM_MD.replace(
        "https://github.com/earendil-works/pi",
        "https://github.com/../pi",
    );
    assert!(matches!(
        parse_upstream_register(&dot_url),
        Err(MonitorError::InvalidRepoUrl { .. })
    ));

    let entries = parse_upstream_register(REAL_UPSTREAM_MD).expect("valid register");
    let mut client = MapClient::from_entries(&entries);
    let mut dirty = obs(
        "ffffffffffffffffffffffffffffffffffffffff",
        Some("MIT`|\n"),
        1,
    );
    dirty.default_branch = "main`\ninjected".to_owned();
    dirty.latest_release_tag = Some("v1.0`\n-->".to_owned());
    dirty.changed_paths = vec!["src/`bad`\npath.rs".to_owned()];
    client
        .responses
        .insert("earendil-works/pi".to_owned(), Ok(dirty));

    let report = run_monitor_pass(&entries, &client, &DeduplicationState::default()).await;
    let rendered = render_review_record(&report);
    assert!(rendered.contains("`main' injected`"));
    assert!(rendered.contains("`src/'bad' path.rs`"));
    assert!(!rendered.contains("main`\ninjected"));
}
