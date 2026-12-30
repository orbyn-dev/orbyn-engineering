use super::*;

const SCOPE: &str = "acme/app";

fn issue(id: usize) -> IssueDetail {
    make_detail(
        make_summary(
            SCOPE,
            &id.to_string(),
            "SQLITE_BUSY on startup",
            &[],
            "2026-12-01T00:00:00Z",
        ),
        "Fails with SQLITE_BUSY in crates/orbyn-store/src/db/mod.rs",
    )
}

#[tokio::test]
async fn coverage_accounts_for_pagination_and_detail_limits() {
    for (count, next) in [(2, Some("more")), (22, None), (52, None)] {
        let (_dir, core, source, _) = setup_core(&[SCOPE], true).await;
        source.seed(SCOPE, (1..=count).map(issue).collect());
        *source.next.lock().unwrap() = next.map(String::from);
        let result = core.match_issues(&key_of(SCOPE, "1")).await.unwrap();
        assert_eq!(result.coverage.status, IssueMatchCoverageStatus::Partial);
        assert!(result.coverage.note.is_some());
        assert!(result.coverage.failed.is_empty());
        assert_eq!(
            result.coverage.candidates_examined,
            (count - 1).min(20) as u32
        );
    }
}

#[tokio::test]
async fn unreadable_or_mismatched_details_cannot_surface_cached_matches() {
    let (_dir, core, source, _) = setup_core(&[SCOPE], true).await;
    source.seed(SCOPE, (1..=5).map(issue).collect());
    source.fail_detail(SCOPE, "2", CoreError::TrackerForbidden("revoked".into()));
    source.fail_detail(SCOPE, "3", CoreError::NotFound("issue".into()));
    let mut fresh = issue(5);
    fresh.summary.title = "Current headline".into();
    fresh.summary.updated_at = "2026-12-02T00:00:00Z".into();
    {
        let mut details = source.details.lock().unwrap();
        details.insert((SCOPE.into(), "4".into()), Ok(issue(99)));
        details.insert((SCOPE.into(), "5".into()), Ok(fresh));
    }
    let result = core.match_issues(&key_of(SCOPE, "1")).await.unwrap();
    assert_eq!(result.coverage.status, IssueMatchCoverageStatus::Partial);
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(result.candidates[0].issue.title, "Current headline");
    assert_eq!(
        result.candidates[0].issue.updated_at,
        "2026-12-02T00:00:00Z"
    );
}

#[tokio::test]
async fn a_changed_or_revoked_target_invalidates_the_whole_check() {
    for revoked in [false, true] {
        let (_dir, core, source, _) = setup_core(&[SCOPE], true).await;
        source.seed(SCOPE, vec![issue(1), issue(2)]);
        let copy = source.clone();
        *source.after_list.lock().unwrap() = Some(Box::new(move || {
            if revoked {
                copy.fail_detail(SCOPE, "1", CoreError::TrackerForbidden("revoked".into()));
            } else {
                let mut changed = issue(1);
                changed.summary.updated_at = "2026-12-02T00:00:00Z".into();
                copy.seed(SCOPE, vec![changed]);
            }
        }));
        let error = core.match_issues(&key_of(SCOPE, "1")).await.unwrap_err();
        if revoked {
            assert!(matches!(error, CoreError::TrackerForbidden(_)));
        } else {
            assert!(matches!(error, CoreError::TrackerUnavailable(_)));
        }
    }
}

#[tokio::test]
async fn invalid_dismissals_are_rejected_without_writing() {
    let (_dir, core, _source, _) = setup_core(&[SCOPE], true).await;
    for candidate in [
        key_of(SCOPE, "1"),
        key_of("other/repo", "2"),
        key_of(SCOPE, "  "),
    ] {
        let pair = DismissIssueMatch {
            source: key_of(SCOPE, "1"),
            candidate,
        };
        assert!(matches!(
            core.dismiss_issue_match(&pair),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            core.undismiss_issue_match(&pair),
            Err(CoreError::Invalid(_))
        ));
        assert!(
            core.store
                .dismissed_issue_matches(&pair.source)
                .unwrap()
                .is_empty()
        );
    }
}
