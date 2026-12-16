use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{
    CommentIssue, ConnectTracker, CreateIssue, IssueAssigneeCandidate, IssueCandidateLabel,
    IssueCandidates, IssueCloseReason, IssueComment, IssueDetail, IssueReaction,
    IssueSetStateInput, IssueState, IssueStateCategory, IssueTemplate, IssueUpdateInput,
    ReactIssue, TrackerKind,
};

use super::support::{Memory, issue};
use crate::credentials::Credentials;
use crate::crew::tests::support::harness::{Turn, World, world};
use crate::error::{CoreError, Result};
use crate::issues::{IssueEdit, IssueQuery, IssueSource, NewIssue, ScopeList, display_name};

/// A source whose write may or may not be built. Every write it receives is counted; a read answers nothing.
struct Writes {
    can_write: bool,
    creates: AtomicUsize,
    comments: AtomicUsize,
    reactions: AtomicUsize,
    edits: AtomicUsize,
    /// The states `get` declares; absent means the issue is not found.
    states: Option<Vec<IssueState>>,
    templates: Vec<IssueTemplate>,
    /// The labels each create sent, in order: a template's labels must never appear here unrequested.
    sent_labels: Mutex<Vec<Vec<String>>>,
}

impl Writes {
    fn new(can_write: bool) -> Arc<Self> {
        Self::with_templates(can_write, Vec::new())
    }

    fn with_templates(can_write: bool, templates: Vec<IssueTemplate>) -> Arc<Self> {
        Arc::new(Self {
            can_write,
            creates: AtomicUsize::new(0),
            comments: AtomicUsize::new(0),
            reactions: AtomicUsize::new(0),
            edits: AtomicUsize::new(0),
            states: None,
            templates,
            sent_labels: Mutex::new(Vec::new()),
        })
    }

    /// A source whose edits are built, whose issue `7` declares an open and a closed state.
    fn editing() -> Arc<Self> {
        let mut source = Self {
            can_write: true,
            creates: AtomicUsize::new(0),
            comments: AtomicUsize::new(0),
            reactions: AtomicUsize::new(0),
            edits: AtomicUsize::new(0),
            states: None,
            templates: Vec::new(),
            sent_labels: Mutex::new(Vec::new()),
        };
        source.states = Some(vec![
            IssueState {
                category: IssueStateCategory::Open,
                name: "Open".into(),
                close_reason: None,
            },
            IssueState {
                category: IssueStateCategory::Closed,
                name: "Closed".into(),
                close_reason: Some(IssueCloseReason::Completed),
            },
        ]);
        Arc::new(source)
    }

    fn writes(&self) -> usize {
        self.creates.load(Ordering::SeqCst)
            + self.comments.load(Ordering::SeqCst)
            + self.reactions.load(Ordering::SeqCst)
            + self.edits.load(Ordering::SeqCst)
    }

    fn detail(&self, scope: &str, key: &str) -> IssueDetail {
        let mut summary = issue(TrackerKind::Github, key, "2026-11-24T00:00:00Z");
        summary.scope = scope.to_owned();
        IssueDetail {
            summary,
            body: String::new(),
            comments: vec![],
            linked_pull_requests: vec![],
            linked_threads: vec![],
            activity: vec![],
            reactions: None,
            states: self.states.clone(),
        }
    }
}

#[async_trait]
impl IssueSource for Writes {
    async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        Ok(ScopeList {
            issues: vec![],
            counts: None,
            next: None,
        })
    }

    async fn get(&self, scope: &str, key: &str) -> Result<IssueDetail> {
        if self.states.is_some() {
            return Ok(self.detail(scope, key));
        }
        Err(CoreError::NotFound(format!("issue {key}")))
    }

    fn can_write(&self) -> bool {
        self.can_write
    }

    fn can_edit(&self) -> bool {
        self.states.is_some()
    }

    async fn update(&self, scope: &str, key: &str, _edit: &IssueEdit<'_>) -> Result<IssueDetail> {
        self.edits.fetch_add(1, Ordering::SeqCst);
        Ok(self.detail(scope, key))
    }

    async fn set_state(
        &self,
        scope: &str,
        key: &str,
        _state: &str,
        _close_reason: Option<IssueCloseReason>,
    ) -> Result<IssueDetail> {
        self.edits.fetch_add(1, Ordering::SeqCst);
        Ok(self.detail(scope, key))
    }

    /// More labels and people than the 200 the route keeps, with no `truncated` of its own.
    async fn candidates(&self, _scope: &str) -> Result<IssueCandidates> {
        Ok(IssueCandidates {
            labels: (0..201)
                .map(|n| IssueCandidateLabel {
                    name: format!("label-{n}"),
                    color: None,
                })
                .collect(),
            assignees: (0..201)
                .map(|n| IssueAssigneeCandidate {
                    login: format!("user-{n}"),
                    name: None,
                    id: format!("user-{n}"),
                })
                .collect(),
            truncated: false,
        })
    }

    async fn create(&self, scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        self.creates.fetch_add(1, Ordering::SeqCst);
        self.sent_labels
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(new.labels.to_vec());
        let mut summary = issue(TrackerKind::Github, "7", "2026-11-24T00:00:00Z");
        summary.scope = scope.to_owned();
        summary.title = new.title.to_owned();
        Ok(IssueDetail {
            summary,
            body: new.body.to_owned(),
            comments: vec![],
            linked_pull_requests: vec![],
            linked_threads: vec![],
            activity: vec![],
            reactions: None,
            states: None,
        })
    }

    async fn comment(&self, scope: &str, key: &str, body: &str) -> Result<IssueComment> {
        self.comments.fetch_add(1, Ordering::SeqCst);
        Ok(IssueComment {
            id: format!("{scope} {key}"),
            author: None,
            body: body.to_owned(),
            created_at: "2026-11-24T00:00:00Z".into(),
        })
    }

    async fn templates(&self, _scope: &str) -> Result<Vec<IssueTemplate>> {
        Ok(self.templates.clone())
    }

    async fn react(
        &self,
        scope: &str,
        key: &str,
        _comment: Option<&str>,
        reaction: IssueReaction,
        on: bool,
    ) -> Result<IssueDetail> {
        self.reactions.fetch_add(1, Ordering::SeqCst);
        let mut summary = issue(TrackerKind::Github, key, "2026-11-24T00:00:00Z");
        summary.scope = scope.to_owned();
        Ok(IssueDetail {
            summary,
            body: String::new(),
            comments: vec![],
            linked_pull_requests: vec![],
            linked_threads: vec![],
            activity: vec![],
            reactions: Some(vec![orbyn_contracts::IssueReactionCount {
                content: format!("{reaction:?}"),
                count: u32::from(on),
            }]),
            states: None,
        })
    }
}

/// A world with one connected tracker and a source that counts writes. The host, scope and token are the ones
/// each tracker's `connect` accepts (docs/issues.md, "Trackers and credentials").
async fn connected(kind: TrackerKind, scope: &str, can_write: bool) -> (World, Arc<Writes>) {
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    w.core
        .issues
        .set_credentials(Credentials::new(Arc::new(Memory::default()), "test"));
    let (host, token) = match kind {
        TrackerKind::Gitlab => (Some("https://gitlab.example.test"), Some("glpat-test")),
        TrackerKind::Forgejo => (Some("https://forgejo.example.test"), Some("fj-test")),
        TrackerKind::AzureDevops => (Some("https://dev.azure.com/acme"), Some("az-test")),
        TrackerKind::Linear => (None, Some("lin-test")),
        TrackerKind::Github => (None, None),
    };
    w.core
        .connect_issue_tracker(
            kind,
            ConnectTracker {
                host: host.map(str::to_owned),
                scope: Some(scope.to_owned()),
                token: token.map(str::to_owned),
            },
        )
        .await
        .unwrap();
    let source = Writes::new(can_write);
    w.core.issues.set_source(kind, source.clone());
    (w, source)
}

fn create(kind: TrackerKind, scope: &str) -> CreateIssue {
    CreateIssue {
        tracker: kind,
        scope: scope.to_owned(),
        title: "Crash on start".into(),
        body: Some("It breaks.".into()),
        labels: vec!["bug".into()],
        assignees: vec!["12".into()],
        template: None,
        project_id: None,
    }
}

fn comment(kind: TrackerKind, scope: &str) -> CommentIssue {
    CommentIssue {
        tracker: kind,
        scope: scope.to_owned(),
        key: "7".into(),
        body: "Looks good.".into(),
    }
}

fn react(kind: TrackerKind, scope: &str) -> ReactIssue {
    ReactIssue {
        tracker: kind,
        scope: scope.to_owned(),
        key: "7".into(),
        comment_id: None,
        reaction: IssueReaction::Heart,
        on: true,
    }
}

#[tokio::test]
async fn a_tracker_without_its_own_write_answers_422_unsupported_and_sends_nothing() {
    for (kind, scope) in [
        (TrackerKind::Gitlab, "team/app"),
        (TrackerKind::Forgejo, "team/app"),
        (TrackerKind::AzureDevops, "acme/app"),
        (TrackerKind::Linear, "ENG"),
    ] {
        let (w, source) = connected(kind, scope, false).await;
        let wanted = format!(
            "{} issue writes arrive in a later update.",
            display_name(kind)
        );
        let create = w.core.create_issue(create(kind, scope)).await.map(|_| ());
        let comment = w.core.comment_issue(comment(kind, scope)).await.map(|_| ());
        let react = w.core.react_issue(react(kind, scope)).await.map(|_| ());
        for (what, refused) in [("create", create), ("comment", comment), ("react", react)] {
            let Err(error) = refused else {
                panic!("{kind:?} {what} answered a success");
            };
            assert_eq!(error.status(), 422, "{kind:?} {what}: {error:?}");
            assert_eq!(error.code(), "unsupported", "{kind:?} {what}");
            assert_eq!(error.public_message(), wanted, "{kind:?} {what}");
        }
        assert_eq!(source.writes(), 0, "{kind:?}: nothing reached the tracker");
    }
}

#[tokio::test]
async fn a_create_checks_every_field_and_writes_one_issue() {
    let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
    let valid = create(TrackerKind::Gitlab, "team/app");
    let detail = w.core.create_issue(valid.clone()).await.unwrap();
    assert_eq!(
        (detail.summary.title.as_str(), detail.summary.scope.as_str()),
        ("Crash on start", "team/app")
    );
    assert_eq!(source.writes(), 1);
    for (what, input) in [
        (
            "an empty title",
            CreateIssue {
                title: "   ".into(),
                ..valid.clone()
            },
        ),
        (
            "a title with a line break",
            CreateIssue {
                title: "one\ntwo".into(),
                ..valid.clone()
            },
        ),
        (
            "a title over 256 characters",
            CreateIssue {
                title: "x".repeat(257),
                ..valid.clone()
            },
        ),
        (
            "a body over 64 KiB",
            CreateIssue {
                body: Some("x".repeat(64 * 1024 + 1)),
                ..valid.clone()
            },
        ),
        (
            "more than 50 labels",
            CreateIssue {
                labels: (0..51).map(|n| format!("label-{n}")).collect(),
                ..valid.clone()
            },
        ),
        (
            "an empty label name",
            CreateIssue {
                labels: vec![String::new()],
                ..valid.clone()
            },
        ),
        (
            "more than 25 assignees",
            CreateIssue {
                assignees: (0..26).map(|n| n.to_string()).collect(),
                ..valid.clone()
            },
        ),
        (
            "a template id",
            CreateIssue {
                template: Some("bug".into()),
                ..valid.clone()
            },
        ),
    ] {
        let refused = w.core.create_issue(input).await.map(|_| ());
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{what}: {refused:?}"
        );
        assert_eq!(source.writes(), 1, "{what}: nothing was written");
    }
    let template = CreateIssue {
        template: Some("bug".into()),
        ..valid.clone()
    };
    let error = w.core.create_issue(template).await.unwrap_err();
    assert_eq!(error.public_message(), "Unknown issue template.");
}

#[tokio::test]
async fn a_comment_is_one_to_64_kib_and_not_blank() {
    let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
    let stored = w
        .core
        .comment_issue(comment(TrackerKind::Gitlab, "team/app"))
        .await
        .unwrap();
    assert_eq!(stored.body, "Looks good.");
    assert_eq!(source.writes(), 1);
    for (what, body) in [
        ("a blank comment", " \n\t ".to_owned()),
        ("a comment over 64 KiB", "x".repeat(64 * 1024 + 1)),
    ] {
        let refused = w
            .core
            .comment_issue(CommentIssue {
                body,
                ..comment(TrackerKind::Gitlab, "team/app")
            })
            .await
            .map(|_| ());
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{what}: {refused:?}"
        );
        assert_eq!(source.writes(), 1, "{what}: nothing was written");
    }
}

#[tokio::test]
async fn a_reaction_takes_a_plain_comment_id_and_answers_the_issue_with_its_counts() {
    let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
    let detail = w
        .core
        .react_issue(react(TrackerKind::Gitlab, "team/app"))
        .await
        .unwrap();
    let reactions = detail.reactions.expect("the write route reports reactions");
    assert_eq!(reactions.len(), 1, "one reaction per write");
    let heart = reactions
        .iter()
        .find(|reaction| reaction.content == "Heart")
        .expect("the Heart reaction");
    assert_eq!(heart.count, 1);
    assert_eq!(source.writes(), 1);
    for comment_id in ["bad\nid".to_owned(), String::new()] {
        let refused = w
            .core
            .react_issue(ReactIssue {
                comment_id: Some(comment_id),
                ..react(TrackerKind::Gitlab, "team/app")
            })
            .await
            .map(|_| ());
        assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
        assert_eq!(source.writes(), 1, "a refused id wrote nothing");
    }
}

#[tokio::test]
async fn a_scope_outside_the_connection_is_refused_and_nothing_is_written() {
    let (w, source) = connected(TrackerKind::Gitlab, "team/app", true).await;
    for (what, refused) in [
        (
            "create",
            w.core
                .create_issue(create(TrackerKind::Gitlab, "other/repo"))
                .await
                .map(|_| ()),
        ),
        (
            "comment",
            w.core
                .comment_issue(comment(TrackerKind::Gitlab, "other/repo"))
                .await
                .map(|_| ()),
        ),
        (
            "react",
            w.core
                .react_issue(react(TrackerKind::Gitlab, "other/repo"))
                .await
                .map(|_| ()),
        ),
    ] {
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "{what}: {refused:?}"
        );
    }
    assert_eq!(
        source.writes(),
        0,
        "nothing was written outside the connection"
    );
}

fn template(id: &str, body: &str) -> IssueTemplate {
    IssueTemplate {
        id: id.into(),
        name: format!("Template {id}"),
        description: None,
        body: body.into(),
        labels: vec![],
    }
}

fn labeled_template(id: &str, body: &str, labels: &[&str]) -> IssueTemplate {
    IssueTemplate {
        id: id.into(),
        name: format!("Template {id}"),
        description: None,
        body: body.into(),
        labels: labels.iter().map(|label| (*label).to_owned()).collect(),
    }
}

#[tokio::test]
async fn a_template_fills_a_missing_body_and_a_given_body_wins() {
    use crate::source_control::attribution::append_body_attribution;
    let (w, _source) = connected(TrackerKind::Gitlab, "team/app", true).await;
    let source = Writes::with_templates(
        true,
        vec![labeled_template("bug", "Steps: one.", &["template-label"])],
    );
    w.core
        .issues
        .set_source(TrackerKind::Gitlab, source.clone());
    let filled = w
        .core
        .create_issue(CreateIssue {
            template: Some("bug".into()),
            body: None,
            ..create(TrackerKind::Gitlab, "team/app")
        })
        .await
        .unwrap();
    assert_eq!(filled.body, append_body_attribution("Steps: one."));
    let given = w
        .core
        .create_issue(CreateIssue {
            template: Some("bug".into()),
            body: Some("Mine.".into()),
            ..create(TrackerKind::Gitlab, "team/app")
        })
        .await
        .unwrap();
    assert_eq!(given.body, append_body_attribution("Mine."));
    assert_eq!(source.writes(), 2);
    assert_eq!(
        source.sent_labels.lock().unwrap().clone(),
        vec![vec!["bug".to_owned()], vec!["bug".to_owned()]],
        "a template fills only a missing body: its labels are never merged into the create's"
    );
}

#[tokio::test]
async fn an_unknown_template_id_is_invalid_and_creates_nothing() {
    let (w, _source) = connected(TrackerKind::Gitlab, "team/app", true).await;
    let source = Writes::with_templates(true, vec![template("bug", "Body")]);
    w.core
        .issues
        .set_source(TrackerKind::Gitlab, source.clone());
    let refused = w
        .core
        .create_issue(CreateIssue {
            template: Some("missing".into()),
            ..create(TrackerKind::Gitlab, "team/app")
        })
        .await
        .map(|_| ());
    assert!(
        matches!(&refused, Err(CoreError::Invalid(message)) if message == "Unknown issue template."),
        "{refused:?}"
    );
    assert_eq!(source.writes(), 0, "an unknown template creates nothing");
    // A tracker with no templates is the same: every id is unknown.
    let source = Writes::new(true);
    w.core
        .issues
        .set_source(TrackerKind::Gitlab, source.clone());
    let refused = w
        .core
        .create_issue(CreateIssue {
            template: Some("bug".into()),
            ..create(TrackerKind::Gitlab, "team/app")
        })
        .await
        .map(|_| ());
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert_eq!(source.writes(), 0);
}

/// A world whose connected tracker's source builds its edits and declares an open and a closed state. GitLab stands in for
/// the one built tracker: connecting GitHub needs a real `gh`, and the core's rules do not depend on which tracker edits.
async fn editing() -> (World, Arc<Writes>) {
    let (w, _) = connected(TrackerKind::Gitlab, "team/app", true).await;
    let source = Writes::editing();
    w.core
        .issues
        .set_source(TrackerKind::Gitlab, source.clone());
    (w, source)
}

fn update(kind: TrackerKind, scope: &str) -> IssueUpdateInput {
    IssueUpdateInput {
        tracker: kind,
        scope: scope.to_owned(),
        key: "7".into(),
        title: Some("New title".into()),
        body: None,
        labels: None,
        assignees: None,
    }
}

#[tokio::test]
async fn an_update_with_nothing_to_change_is_refused_and_sends_nothing() {
    let (w, source) = editing().await;
    let mut empty = update(TrackerKind::Gitlab, "team/app");
    empty.title = None;
    let error = w.core.update_issue(empty).await.map(|_| ()).unwrap_err();
    assert_eq!((error.status(), error.code()), (400, "invalid_input"));
    assert_eq!(source.writes(), 0);
    // One present field is written.
    w.core
        .update_issue(update(TrackerKind::Gitlab, "team/app"))
        .await
        .unwrap();
    assert_eq!(source.writes(), 1);
}

#[tokio::test]
async fn a_tracker_without_edits_answers_422_unsupported_for_all_three_edit_calls() {
    for (kind, scope) in [
        (TrackerKind::Gitlab, "team/app"),
        (TrackerKind::Forgejo, "team/app"),
        (TrackerKind::AzureDevops, "acme/app"),
        (TrackerKind::Linear, "ENG"),
    ] {
        let (w, source) = connected(kind, scope, true).await;
        let wanted = format!(
            "{} issue edits arrive in a later update.",
            display_name(kind)
        );
        let update = w.core.update_issue(update(kind, scope)).await.map(|_| ());
        let state = w
            .core
            .set_state_issue(IssueSetStateInput {
                tracker: kind,
                scope: scope.to_owned(),
                key: "7".into(),
                state: "Open".into(),
                close_reason: None,
            })
            .await
            .map(|_| ());
        let candidates = w.core.issue_candidates(kind, scope).await.map(|_| ());
        for (what, refused) in [
            ("update", update),
            ("state", state),
            ("candidates", candidates),
        ] {
            let Err(error) = refused else {
                panic!("{kind:?} {what} answered a success");
            };
            assert_eq!(error.status(), 422, "{kind:?} {what}: {error:?}");
            assert_eq!(error.code(), "unsupported", "{kind:?} {what}");
            assert_eq!(error.public_message(), wanted, "{kind:?} {what}");
        }
        assert_eq!(source.writes(), 0, "{kind:?}: nothing reached the tracker");
    }
}

#[tokio::test]
async fn a_close_reason_on_an_open_state_or_an_unknown_state_is_refused_before_a_write() {
    let (w, source) = editing().await;
    let state = |name: &str, reason: Option<IssueCloseReason>| IssueSetStateInput {
        tracker: TrackerKind::Gitlab,
        scope: "team/app".into(),
        key: "7".into(),
        state: name.to_owned(),
        close_reason: reason,
    };
    for (what, input) in [
        (
            "a reason on an open state",
            state("Open", Some(IssueCloseReason::NotPlanned)),
        ),
        ("a state the issue does not declare", state("Wontfix", None)),
    ] {
        let error = w.core.set_state_issue(input).await.map(|_| ()).unwrap_err();
        assert_eq!(
            (error.status(), error.code()),
            (400, "invalid_input"),
            "{what}"
        );
    }
    assert_eq!(source.writes(), 0);
    // A closed state takes a reason, and an open one none.
    w.core
        .set_state_issue(state("Closed", Some(IssueCloseReason::NotPlanned)))
        .await
        .unwrap();
    w.core.set_state_issue(state("Open", None)).await.unwrap();
    assert_eq!(source.writes(), 2);
}

#[tokio::test]
async fn candidates_are_cut_to_200_of_each_and_say_so() {
    let (w, _source) = editing().await;
    let candidates = w
        .core
        .issue_candidates(TrackerKind::Gitlab, "team/app")
        .await
        .unwrap();
    assert_eq!(candidates.labels.len(), 200);
    assert_eq!(candidates.assignees.len(), 200);
    assert!(
        candidates.truncated,
        "a source that sent more than 200 is marked"
    );
}
