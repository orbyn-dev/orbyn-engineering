use super::*;

#[test]
fn a_github_remote_is_read_in_either_form_and_nothing_else_is() {
    for (url, repo) in [
        ("https://github.com/acme/app.git", Some("acme/app")),
        ("https://github.com/acme/app", Some("acme/app")),
        ("https://user@github.com/acme/app.git/", Some("acme/app")),
        ("git@github.com:acme/app.git", Some("acme/app")),
        ("ssh://git@github.com/acme/app.git", Some("acme/app")),
        ("https://gitlab.com/acme/app.git", None),
        ("https://github.com.evil.com/acme/app", None),
        ("https://github.com/acme", None),
        ("https://github.com/acme/app/extra", None),
        ("/local/path", None),
    ] {
        assert_eq!(github_repo_of_remote(url).as_deref(), repo, "{url}");
    }
}

#[test]
fn a_keychain_failure_never_carries_a_token() {
    for error in [
        CredentialError::InvalidKey,
        CredentialError::Unavailable,
        CredentialError::Blocked,
        CredentialError::Failed,
    ] {
        let message = credential_error(error).public_message();
        assert!(!message.to_lowercase().contains("glpat"), "{message}");
    }
}

/// One scope's pages are the only ones a write drops: a scope whose name merely starts with the written one is
/// another scope and keeps what it cached (docs/issues.md, "Cache").
#[test]
fn a_write_drops_only_the_scope_whose_name_it_names() {
    let query = IssueQuery::default();
    let written = IssueDesk::list_key(TrackerKind::AzureDevops, "org/Project", &query, true);
    let longer = IssueDesk::list_key(TrackerKind::AzureDevops, "org/Project Two", &query, true);
    let mut listings = Listings::default();
    let dropped = listings.dropped;
    for key in [&written, &longer] {
        listings.put_since(
            dropped,
            key.clone(),
            ScopeList {
                issues: Vec::new(),
                counts: None,
                next: None,
            },
        );
    }
    assert_eq!(listings.entries.len(), 2, "both scopes start cached");

    listings.drop_prefixed(&IssueDesk::scope_prefix(
        TrackerKind::AzureDevops,
        "org/Project",
    ));
    assert!(
        !listings.entries.contains_key(&written),
        "the written scope's page is dropped"
    );
    assert!(
        listings.entries.contains_key(&longer),
        "a scope whose name starts with the written one keeps its pages"
    );
}

struct SortFake {
    tracker: TrackerKind,
    rows: Vec<(&'static str, &'static str, &'static str)>,
}

impl SortFake {
    fn new(
        tracker: TrackerKind,
        rows: Vec<(&'static str, &'static str, &'static str)>,
    ) -> Arc<Self> {
        Arc::new(Self { tracker, rows })
    }
}

#[async_trait]
impl IssueSource for SortFake {
    async fn list(&self, scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        Ok(ScopeList {
            issues: self
                .rows
                .iter()
                .map(|(key, created_at, updated_at)| IssueSummary {
                    tracker: self.tracker,
                    scope: scope.to_owned(),
                    key: (*key).to_owned(),
                    display_key: format!("#{key}"),
                    title: format!("Issue {key}"),
                    url: format!("https://example.test/{key}"),
                    author: None,
                    state: orbyn_contracts::IssueState {
                        category: IssueStateCategory::Open,
                        name: "Open".into(),
                        close_reason: None,
                    },
                    created_at: (*created_at).to_owned(),
                    updated_at: (*updated_at).to_owned(),
                    closed_at: None,
                    assignees: Vec::new(),
                    labels: Vec::new(),
                    comment_count: 0,
                })
                .collect(),
            counts: None,
            next: None,
        })
    }

    async fn get(&self, _scope: &str, _key: &str) -> Result<IssueDetail> {
        Err(CoreError::NotFound("issue".into()))
    }
}

#[tokio::test]
async fn list_issues_sorts_combined_issues_descending_by_updated_or_created() {
    let dir = crate::testing::TempDir::new();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
    config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Arc::new(Core::open(config).expect("the test core opens"));
    core.issues.set_credentials(Credentials::new(
        Arc::new(crate::credentials::MemoryBackend::default()),
        "test",
    ));
    core.issues.set_source(
        TrackerKind::Gitlab,
        SortFake::new(
            TrackerKind::Gitlab,
            vec![
                ("gl-1", "2026-11-01T00:00:00Z", "2026-11-10T00:00:00Z"),
                ("gl-2", "2026-11-05T00:00:00Z", "2026-11-06T00:00:00Z"),
            ],
        ),
    );
    core.issues.set_source(
        TrackerKind::Forgejo,
        SortFake::new(
            TrackerKind::Forgejo,
            vec![
                ("fj-1", "2026-11-08T00:00:00Z", "2026-11-09T00:00:00Z"),
                ("fj-2", "2026-11-03T00:00:00Z", "2026-11-12T00:00:00Z"),
            ],
        ),
    );
    core.connect_issue_tracker(
        TrackerKind::Gitlab,
        ConnectTracker {
            host: None,
            scope: Some("grp/proj".into()),
            token: Some("glpat-test".into()),
        },
    )
    .await
    .unwrap();
    core.connect_issue_tracker(
        TrackerKind::Forgejo,
        ConnectTracker {
            host: Some("https://code.example.org".into()),
            scope: Some("org/repo".into()),
            token: Some("fj-test".into()),
        },
    )
    .await
    .unwrap();

    let updated = core
        .list_issues(&IssueQuery {
            sort: query::IssueSort::Updated,
            ..IssueQuery::default()
        })
        .await
        .unwrap();
    let updated_keys: Vec<&str> = updated.issues.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(updated_keys, ["fj-2", "gl-1", "fj-1", "gl-2"]);

    let created = core
        .list_issues(&IssueQuery {
            sort: query::IssueSort::Created,
            ..IssueQuery::default()
        })
        .await
        .unwrap();
    let created_keys: Vec<&str> = created.issues.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(created_keys, ["fj-1", "gl-2", "fj-2", "gl-1"]);
}
