use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::issues::shared::frame;
use crate::issues::shared::source::{
    IssueEdit, IssueSource, NewIssue, display_name, write_may_have_changed,
};
use crate::issues::shared::validate::{
    checked_assignees, checked_body, checked_comment, checked_id, checked_labels, checked_state,
    checked_title,
};
use orbyn_contracts::{
    CommentIssue, CreateIssue, CreateThread, IssueCloseReason, IssueComment, IssueDetail,
    IssueDraft, IssueKey, IssueRef, IssueSetStateInput, IssueStateCategory, IssueSummary,
    IssueUpdateInput, ReactIssue, StartIssueThread, Thread, TrackerKind,
};
use std::collections::BTreeMap;
use std::sync::Arc;

impl Core {
    /// Creates one issue (docs/issues.md, "Create, comment, react") and answers it as the tracker stored it. One
    /// call creates one issue: a call whose outcome is unknown answers `tracker_unavailable` saying the issue was
    /// possibly created, and nothing here retries. A template id is looked up in the tracker's templates: a missing
    /// body is filled from the named template and an unknown id is `400 invalid_input`.
    pub async fn create_issue(&self, input: CreateIssue) -> Result<IssueDetail> {
        self.require_connected(input.tracker).await?;
        self.check_issue_scope(input.tracker, &input.scope).await?;
        let source = self.writing_source(input.tracker)?;
        let title = checked_title(&input.title)?;
        let body = self.create_issue_body(&input).await?;
        checked_labels(&input.labels)?;
        checked_assignees(&input.assignees)?;
        let created = source
            .create(
                &input.scope,
                &NewIssue {
                    title: &title,
                    body: &body,
                    labels: &input.labels,
                    assignees: &input.assignees,
                },
            )
            .await;
        if write_may_have_changed(&created) {
            self.issues.scope_changed(input.tracker, &input.scope);
        }
        created
    }

    /// Writes one comment on one issue and answers it as the tracker stored it. Editing or deleting a comment is
    /// not part of this route.
    pub async fn comment_issue(&self, input: CommentIssue) -> Result<IssueComment> {
        self.require_connected(input.tracker).await?;
        self.check_issue_scope(input.tracker, &input.scope).await?;
        let body = checked_comment(&input.body)?;
        let written = self
            .writing_source(input.tracker)?
            .comment(&input.scope, &input.key, body)
            .await;
        if write_may_have_changed(&written) {
            self.issues.scope_changed(input.tracker, &input.scope);
        }
        written
    }

    /// Adds or takes back one reaction and answers the issue with the tracker's reaction counts. Both directions are
    /// idempotent on the tracker; the same call twice answers the same issue. A reaction changes no field a listing
    /// carries and no order it sorts by, so the cached pages stay.
    pub async fn react_issue(&self, input: ReactIssue) -> Result<IssueDetail> {
        self.require_connected(input.tracker).await?;
        self.check_issue_scope(input.tracker, &input.scope).await?;
        if let Some(comment) = &input.comment_id {
            checked_id(comment, "comment")?;
        }
        let source = self.writing_source(input.tracker)?;
        let mut detail = source
            .react(
                &input.scope,
                &input.key,
                input.comment_id.as_deref(),
                input.reaction,
                input.on,
            )
            .await?;
        detail.linked_threads = self.store.threads_linking(&IssueKey {
            tracker: input.tracker,
            scope: input.scope,
            key: input.key,
        })?;
        Ok(detail)
    }

    /// Writes the present fields of one issue (docs/issues.md, "Issue writes and list controls") and answers the
    /// issue as the tracker stored it. A field that is absent is not written; `labels` and `assignees` are the
    /// whole new set, so an empty list clears them. A body with none of the four present is `400 invalid_input`, and
    /// every field is checked before the tracker is sent anything.
    pub async fn update_issue(&self, input: IssueUpdateInput) -> Result<IssueDetail> {
        self.require_connected(input.tracker).await?;
        self.check_issue_scope(input.tracker, &input.scope).await?;
        let title = input.title.as_deref().map(checked_title).transpose()?;
        if let Some(body) = &input.body {
            checked_body(body, "The issue body")?;
        }
        if let Some(labels) = &input.labels {
            checked_labels(labels)?;
        }
        if let Some(assignees) = &input.assignees {
            checked_assignees(assignees)?;
        }
        if title.is_none()
            && input.body.is_none()
            && input.labels.is_none()
            && input.assignees.is_none()
        {
            return Err(CoreError::Invalid(
                "Nothing to change: send a title, a body, labels or assignees.".into(),
            ));
        }
        let source = self.editing_source(input.tracker)?;
        let written = source
            .update(
                &input.scope,
                &input.key,
                &IssueEdit {
                    title: title.as_deref(),
                    body: input.body.as_deref(),
                    labels: input.labels.as_deref(),
                    assignees: input.assignees.as_deref(),
                },
            )
            .await;
        if write_may_have_changed(&written) {
            self.issues.scope_changed(input.tracker, &input.scope);
        }
        let mut detail = written?;
        detail.linked_threads = self.store.threads_linking(&IssueKey {
            tracker: input.tracker,
            scope: input.scope,
            key: input.key,
        })?;
        Ok(detail)
    }

    /// Moves one issue to one of the states its own detail declares and answers it as the tracker stored it
    /// (docs/issues.md, "Issue writes and list controls"). The detail is read first, so a name the issue does not
    /// offer and a `close_reason` on an open state are refused before anything is written.
    pub async fn set_state_issue(&self, input: IssueSetStateInput) -> Result<IssueDetail> {
        self.require_connected(input.tracker).await?;
        self.check_issue_scope(input.tracker, &input.scope).await?;
        checked_state(&input.state)?;
        let source = self.editing_source(input.tracker)?;
        let key = IssueKey {
            tracker: input.tracker,
            scope: input.scope.clone(),
            key: input.key.clone(),
        };
        let states = self.issue(&key).await?.states.unwrap_or_default();
        let wanted = states
            .iter()
            .find(|state| state.name == input.state)
            .ok_or_else(|| CoreError::Invalid("That state is not one this issue offers.".into()))?;
        let closed = wanted.category == IssueStateCategory::Closed;
        if !closed && input.close_reason.is_some() {
            return Err(CoreError::Invalid(
                "A close reason is only for a closed state.".into(),
            ));
        }
        // A closed state closes as `completed` unless the person said `not_planned`; a tracker that cannot say
        // `not_planned` answers what it stored.
        let close_reason =
            closed.then_some(input.close_reason.unwrap_or(IssueCloseReason::Completed));
        let written = source
            .set_state(&input.scope, &input.key, &wanted.name, close_reason)
            .await;
        if write_may_have_changed(&written) {
            self.issues.scope_changed(input.tracker, &input.scope);
        }
        let mut detail = written?;
        detail.linked_threads = self.store.threads_linking(&key)?;
        Ok(detail)
    }

    /// The source that may write for this tracker. All five trackers this build reads also write (create, comment and
    /// react: GitHub in R15 PR1, the rest in R15 PR1b), each tested against its own fake server and none against a real
    /// tracker. A source that reports it cannot write answers the API's `422 unsupported` with one fixed sentence that
    /// names it, and nothing is sent.
    fn writing_source(&self, kind: TrackerKind) -> Result<Arc<dyn IssueSource>> {
        let source = self.issue_source(kind)?;
        if source.can_write() {
            return Ok(source);
        }
        Err(CoreError::Unsupported(format!(
            "{} issue writes arrive in a later update.",
            display_name(kind)
        )))
    }

    /// The source that may edit an issue and offer candidates for this tracker. All five trackers edit (update, state
    /// and candidates: GitHub in R15 PR3, GitLab PR4, Forgejo PR5, Azure DevOps PR6, Linear PR7), each with its own
    /// limits: only GitHub stores a close reason, and Azure DevOps and Linear take one assignee. A source that reports
    /// it cannot edit answers the API's `422 unsupported` with one fixed sentence that names it, and nothing is sent.
    pub(super) fn editing_source(&self, kind: TrackerKind) -> Result<Arc<dyn IssueSource>> {
        let source = self.issue_source(kind)?;
        if source.can_edit() {
            return Ok(source);
        }
        Err(CoreError::Unsupported(format!(
            "{} issue edits arrive in a later update.",
            display_name(kind)
        )))
    }

    pub(in crate::issues) fn issue_ref(summary: &IssueSummary) -> IssueRef {
        IssueRef {
            tracker: summary.tracker,
            scope: summary.scope.clone(),
            key: summary.key.clone(),
            display_key: summary.display_key.clone(),
            title: summary.title.clone(),
            state: summary.state.clone(),
            labels: summary.labels.clone(),
        }
    }

    /// Every thread's linked issues, oldest link first.
    pub fn issue_links(&self) -> Result<BTreeMap<String, Vec<IssueRef>>> {
        use crate::issues::kernel::{IssuesThreadReadInput as In, IssuesThreadState as St};
        self.require_issues_enabled()?;
        if !self.kernel_read_selected(crate::issues::kernel::ISSUES_THREAD_STATE_QUERY_KEY) {
            return self.issue_links_original();
        }
        let mut out = BTreeMap::new();
        for (tid, preloaded) in self.store.issue_links()? {
            let fallback = preloaded.clone();
            let orig = || {
                Ok(St {
                    links: fallback,
                    ..Default::default()
                })
            };
            let links = self
                .read_issues_thread_state(&tid, In::Links(Some(preloaded)), orig)?
                .links;
            if !links.is_empty() {
                out.insert(tid, links);
            }
        }
        Ok(out)
    }

    pub(crate) fn issue_links_original(&self) -> Result<BTreeMap<String, Vec<IssueRef>>> {
        self.store.issue_links()
    }

    /// Adds a link between a thread and an issue the tracker has.
    pub async fn link_issue(&self, thread_id: &str, key: &IssueKey) -> Result<()> {
        self.store.thread(thread_id)?;
        let detail = self.issue(key).await?;
        self.store.put_issue_link(
            thread_id,
            &Self::issue_ref(&detail.summary),
            &crate::util::now(),
        )?;
        self.clear_issue_link_suggestion(thread_id, &detail.summary);
        Ok(())
    }

    /// Removes the link from this thread only. The issue is untouched.
    pub fn unlink_issue(&self, thread_id: &str, key: &IssueKey) -> Result<()> {
        self.store.thread(thread_id)?;
        self.store.delete_issue_link(thread_id, key)
    }

    /// The framed first message for a thread started from this issue.
    pub async fn issue_draft(&self, key: &IssueKey) -> Result<IssueDraft> {
        let detail = self.issue(key).await?;
        Ok(IssueDraft {
            message: frame::draft(&detail.summary, &detail.body),
        })
    }

    /// Creates the thread, links it to the issue and queues the person's message, in one write.
    pub async fn start_issue_thread(self: &Arc<Self>, input: StartIssueThread) -> Result<Thread> {
        let message = input.message.trim();
        if message.is_empty() {
            return Err(CoreError::Invalid("The first message is empty.".into()));
        }
        let key = IssueKey {
            tracker: input.tracker,
            scope: input.scope.clone(),
            key: input.key.clone(),
        };
        let detail = self.issue(&key).await?;
        self.store.project(&input.project_id)?;
        let engine = self
            .configured_chief_provider(&input.project_id)?
            .or(self
                .preference("default_engine", Some(&input.project_id))?
                .as_str()
                .filter(|e| !e.is_empty())
                .map(str::to_owned))
            .ok_or_else(|| CoreError::Invalid("Choose an engine in Settings first.".into()))?;
        let thread = self
            .create_thread(CreateThread {
                project_id: Some(input.project_id.clone()),
                engine,
                model: None,
                title: Some(
                    detail
                        .summary
                        .title
                        .chars()
                        .take(120)
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: BTreeMap::new(),
                branch_name_seed: None,
            })
            .await?;
        if let Err(error) = self.store.put_issue_link(
            &thread.id,
            &Self::issue_ref(&detail.summary),
            &crate::util::now(),
        ) {
            let _ = self.delete_thread(&thread.id, "issues");
            return Err(error);
        }
        if let Err(error) = self.runs.enqueue(&thread.id, message, &[]) {
            let _ = self.delete_thread(&thread.id, "issues");
            return Err(error);
        }
        Ok(thread)
    }
}
