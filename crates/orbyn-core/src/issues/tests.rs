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
        CredentialError::AccessDenied,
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

struct CreateBodyFake {
    bodies: Mutex<Vec<String>>,
}

impl CreateBodyFake {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            bodies: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl IssueSource for CreateBodyFake {
    async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        Ok(ScopeList {
            issues: Vec::new(),
            counts: None,
            next: None,
        })
    }

    async fn get(&self, _scope: &str, _key: &str) -> Result<IssueDetail> {
        Err(CoreError::NotFound("issue".into()))
    }

    fn can_write(&self) -> bool {
        true
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        self.bodies.lock().unwrap().push(new.body.to_owned());
        Ok(IssueDetail {
            summary: IssueSummary {
                tracker: TrackerKind::Gitlab,
                scope: scope.to_owned(),
                key: "1".into(),
                display_key: "#1".into(),
                title: new.title.to_owned(),
                url: "https://example.test/1".into(),
                author: None,
                state: orbyn_contracts::IssueState {
                    category: IssueStateCategory::Open,
                    name: "Open".into(),
                    close_reason: None,
                },
                created_at: "2026-11-01T00:00:00Z".into(),
                updated_at: "2026-11-01T00:00:00Z".into(),
                closed_at: None,
                assignees: Vec::new(),
                labels: Vec::new(),
                comment_count: 0,
            },
            body: new.body.to_owned(),
            comments: Vec::new(),
            activity: Vec::new(),
            linked_pull_requests: Vec::new(),
            linked_threads: Vec::new(),
            reactions: None,
            states: None,
        })
    }
}

#[tokio::test]
async fn create_issue_attribution_respects_explicit_bound_and_remote_project_preferences() {
    use crate::source_control::attribution::{BODY_ATTRIBUTION, PREF_ORBYN_COAUTHOR_ATTRIBUTION};
    use crate::store::NewProject;
    use crate::testing::run_git;
    use serde_json::json;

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
    let fake = CreateBodyFake::new();
    core.issues.set_source(TrackerKind::Gitlab, fake.clone());
    core.connect_issue_tracker(
        TrackerKind::Gitlab,
        ConnectTracker {
            host: Some("https://gitlab.example.test".into()),
            scope: Some("grp/proj".into()),
            token: Some("glpat-test".into()),
        },
    )
    .await
    .unwrap();

    let repo_a = dir.path().join("repo-a");
    std::fs::create_dir_all(&repo_a).unwrap();
    run_git(&repo_a, &["init", "-q", "-b", "main"]);
    run_git(
        &repo_a,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.test/grp/proj.git",
        ],
    );
    let proj_a = core
        .store
        .add_project(NewProject {
            path: repo_a.to_str().unwrap(),
            name: "repo-a",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();

    // Global default is enabled -> attribution appended.
    let created = core
        .create_issue(CreateIssue {
            tracker: TrackerKind::Gitlab,
            scope: "grp/proj".into(),
            title: "Default on".into(),
            body: Some("Details".into()),
            labels: Vec::new(),
            assignees: Vec::new(),
            template: None,
            project_id: None,
        })
        .await
        .unwrap();
    assert_eq!(created.body, format!("Details\n\n{BODY_ATTRIBUTION}"));

    // Disable on proj_a: matched by git remote when project_id is None.
    core.set_preferences(
        Some(&proj_a.id),
        &BTreeMap::from([(PREF_ORBYN_COAUTHOR_ATTRIBUTION.into(), json!(false))]),
    )
    .unwrap();
    let remote_off = core
        .create_issue(CreateIssue {
            tracker: TrackerKind::Gitlab,
            scope: "grp/proj".into(),
            title: "Remote off".into(),
            body: Some("Details".into()),
            labels: Vec::new(),
            assignees: Vec::new(),
            template: None,
            project_id: None,
        })
        .await
        .unwrap();
    assert_eq!(remote_off.body, "Details");

    // Second project with the same remote makes remote lookup ambiguous -> falls back to global (true).
    let repo_b = dir.path().join("repo-b");
    std::fs::create_dir_all(&repo_b).unwrap();
    run_git(&repo_b, &["init", "-q", "-b", "main"]);
    run_git(
        &repo_b,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.test/grp/proj.git",
        ],
    );
    let _proj_b = core
        .store
        .add_project(NewProject {
            path: repo_b.to_str().unwrap(),
            name: "repo-b",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let ambiguous = core
        .create_issue(CreateIssue {
            tracker: TrackerKind::Gitlab,
            scope: "grp/proj".into(),
            title: "Ambiguous remote".into(),
            body: Some("Details".into()),
            labels: Vec::new(),
            assignees: Vec::new(),
            template: None,
            project_id: None,
        })
        .await
        .unwrap();
    assert_eq!(ambiguous.body, format!("Details\n\n{BODY_ATTRIBUTION}"));

    // Explicit project_id still selects proj_a (false).
    let explicit_off = core
        .create_issue(CreateIssue {
            tracker: TrackerKind::Gitlab,
            scope: "grp/proj".into(),
            title: "Explicit off".into(),
            body: Some("Details".into()),
            labels: Vec::new(),
            assignees: Vec::new(),
            template: None,
            project_id: Some(proj_a.id.clone()),
        })
        .await
        .unwrap();
    assert_eq!(explicit_off.body, "Details");

    // Binding proj_a resolves ambiguity in favor of the bound project.
    core.store
        .set_project_issue_tracker(&proj_a.id, "gitlab", "grp/proj", "2026-11-01T00:00:00Z")
        .unwrap();
    let bound_off = core
        .create_issue(CreateIssue {
            tracker: TrackerKind::Gitlab,
            scope: "grp/proj".into(),
            title: "Bound off".into(),
            body: Some("Details".into()),
            labels: Vec::new(),
            assignees: Vec::new(),
            template: None,
            project_id: None,
        })
        .await
        .unwrap();
    assert_eq!(bound_off.body, "Details");
}

#[tokio::test]
async fn connect_and_disconnect_refuse_before_mutating_state_when_issues_disabled() {
    use crate::store::{TrackerConnection, tracker_name};

    let dir = crate::testing::TempDir::new();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.issues = false;
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Core::open(config).expect("test core opens");
    let creds = Credentials::new(
        Arc::new(crate::credentials::MemoryBackend::default()),
        "test",
    );
    core.issues.set_credentials(creds);

    // 1. connect_issue_tracker must fail before saving keychain token or DB row.
    let connect_err = core
        .connect_issue_tracker(
            TrackerKind::Linear,
            ConnectTracker {
                host: None,
                scope: Some("ENG".into()),
                token: Some("lin-secret".into()),
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(connect_err, CoreError::NotFound(_)),
        "{connect_err:?}"
    );
    assert!(core.store.tracker_connections().unwrap().is_empty());
    assert!(
        core.issues
            .creds()
            .tracker_token(tracker_name(TrackerKind::Linear))
            .unwrap()
            .is_none(),
        "disabled connect_issue_tracker must not persist keychain token"
    );

    // 2. Seed an existing token and DB row; disconnect_issue_tracker must fail before deleting them.
    core.issues
        .creds()
        .tracker_save(tracker_name(TrackerKind::Linear), "existing-secret")
        .unwrap();
    core.store
        .put_tracker(
            &TrackerConnection {
                tracker: TrackerKind::Linear,
                host: Some("https://api.linear.app".into()),
                scopes: vec!["ENG".into()],
            },
            "2026-11-01T00:00:00Z",
        )
        .unwrap();

    let disconnect_err = core
        .disconnect_issue_tracker(TrackerKind::Linear)
        .await
        .unwrap_err();
    assert!(
        matches!(disconnect_err, CoreError::NotFound(_)),
        "{disconnect_err:?}"
    );
    assert_eq!(core.store.tracker_connections().unwrap().len(), 1);
    assert_eq!(
        core.issues
            .creds()
            .tracker_token(tracker_name(TrackerKind::Linear))
            .unwrap()
            .as_ref()
            .map(|t| t.as_str()),
        Some("existing-secret"),
        "disabled disconnect_issue_tracker must not remove keychain token"
    );
}
