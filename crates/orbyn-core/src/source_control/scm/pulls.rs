//! Reading and linking pull requests for a thread or a project: lists, details, checks, conversation and files.

use super::check_state;
use super::forges::ensure_host_enabled_for;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;
use crate::source_control::branch_names;
use crate::source_control::forge::auth_context::with_optional_forge_auth;
use crate::source_control::forge::cache::DetailCache;
use crate::source_control::forge::{
    self, DETAIL_FIELDS, DETAILS_ROW_LIMIT, DetailsOutcome, Forge, PullFilter, fetch_pull,
    forge_of, no_such_pull,
};
use crate::source_control::git::{git, text};
use orbyn_contracts::{
    BranchDetail, Project, PullChangeBreakdown, PullCheck, PullConversation, PullDetails,
    PullDetailsRequest, PullDetailsResponse, PullFile, PullList, PullListEntry, PullListFailure,
    PullRequest, PullRequestDetail, PullRevision, PullTimelineEvent, SubmitReview, Thread,
};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// A check log answers with its last at most this many bytes: a failure ends a log.
const CHECK_LOG_BYTES: usize = 32 * 1024;

/// What one `git for-each-ref --format=%(refname) refs/heads refs/remotes/origin` listing says about
/// a branch: whether the checkout has it as a local branch, and the `origin` ref that already holds
/// it. A local branch that happens to be named `origin/main` is not a remote ref.
pub(super) fn branch_refs(listing: &str, branch: &str) -> (bool, Option<String>) {
    let mut local = false;
    let mut remote = None;
    for name in listing.lines() {
        if name.strip_prefix("refs/heads/") == Some(branch) {
            local = true;
        } else if name.strip_prefix("refs/remotes/origin/") == Some(branch) {
            remote = Some(format!("origin/{branch}"));
        }
    }
    (local, remote)
}

/// A project and, for a repository other than its own, that repository's id.
type DetailsSite<'a> = (&'a str, Option<&'a str>);

impl Core {
    pub async fn link_pull(&self, id: &str, number: u64) -> Result<PullRequest> {
        let thread = self.scm_thread(id)?;
        let repo = self.pull_repo(id)?;
        let cwd = Path::new(&thread.cwd);
        let forge = forge_of(cwd).await?;
        self.ensure_host_enabled(forge)?;
        // The forge's own "no such pull request" answer is a 404; every other failure stays as it is.
        let pull = fetch_pull(forge, cwd, number)
            .await
            .map_err(|error| match error {
                CoreError::Git(message) if no_such_pull(forge, &message) => {
                    CoreError::NotFound("pull request".into())
                }
                other => other,
            })?;
        self.store.link_pull(id, &repo, &pull)?;
        for link in crate::util::link_scan::extract_forge_links(&pull.url) {
            if link.kind == orbyn_contracts::LinkSuggestionKind::Pull {
                let _ = self.store.delete_link_suggestion(
                    id,
                    orbyn_contracts::LinkSuggestionKind::Pull,
                    &link.target_key,
                );
            }
        }
        self.scm_reads.pull_changed(&thread.project_id, number);
        Ok(pull)
    }

    /// Deletes a thread's link to a pull request, and tells the windows so every list and
    /// screen that shows it reads again.
    pub fn unlink_pull(&self, id: &str, number: u64) -> Result<()> {
        let thread = self.scoped_thread(id)?;
        let repo = self.pull_repo(id)?;
        self.store.unlink_pull(id, &repo, number)?;
        self.scm_reads.pull_changed(&thread.project_id, number);
        Ok(())
    }

    /// Reads each linked pull request again. A merge settles the thread when the
    /// rules say so; a thread still running or opted out stays as it is.
    pub async fn refresh_pulls(&self, id: &str) -> Result<Vec<PullRequest>> {
        let thread = self.scm_thread(id)?;
        let repo = self.pull_repo(id)?;
        // Snapshot before the first await. A link removed during branch
        // discovery must not be mistaken for a newly discovered pull request.
        let linked = self.store.linked_pulls(id, &repo)?;
        let cwd = Path::new(&thread.cwd);
        let forge = forge_of(cwd).await?;
        self.ensure_host_enabled(forge)?;
        self.link_branch_pull(id, &repo, forge, cwd, &linked).await;
        let mut merged = Vec::new();
        for pull in self.store.linked_pulls(id, &repo)? {
            if pull.state != "open" {
                continue;
            }
            let fresh = fetch_pull(forge, cwd, pull.number).await?;
            if fresh.number != pull.number || !self.store.refresh_linked_pull(id, &repo, &fresh)? {
                continue;
            }
            // Only a pull request that changed loses what is kept for it, so a pass that
            // finds nothing new leaves every open pull request screen as it was. The link
            // keeps these fields only, so only they can be compared with what was read.
            let changed = (
                &fresh.title,
                &fresh.state,
                &fresh.head,
                &fresh.base,
                &fresh.url,
            ) != (&pull.title, &pull.state, &pull.head, &pull.base, &pull.url)
                || fresh.author != pull.author;
            if changed {
                self.scm_reads.pull_dropped(&thread.project_id, pull.number);
            }
            if fresh.state == "merged" {
                merged.push(pull.number);
            }
        }
        // A link can disappear while another pull's forge read is in flight.
        let linked = self.store.linked_pulls(id, &repo)?;
        let still_merged = linked
            .iter()
            .any(|pull| pull.state == "merged" && merged.contains(&pull.number));
        let on_merge = self.preference("auto_settle_on_merge", Some(&thread.project_id))?
            == serde_json::json!(true);
        let opted_out = thread.lifecycle.as_ref().and_then(|l| l.auto_settle) == Some(false);
        if still_merged && on_merge && !opted_out && thread.active_run.is_none() {
            let settle = orbyn_contracts::UpdateThread {
                settled: Some(true),
                ..Default::default()
            };
            self.update_thread(id, &settle, "system:auto-settle")?;
        }
        Ok(linked)
    }

    /// Links the open pull request of the checkout's branch, if there is one.
    async fn link_branch_pull(
        &self,
        id: &str,
        repo: &str,
        forge: Forge,
        cwd: &Path,
        linked: &[PullRequest],
    ) {
        let Ok(branch) = git(cwd, &["branch", "--show-current"]).await else {
            return;
        };
        let branch = text(&branch);
        if branch.is_empty() {
            return;
        }
        let filter = PullFilter {
            state: "open".into(),
            head: Some(branch),
            ..PullFilter::default()
        };
        if let Ok(pulls) = forge::list_pulls(forge, cwd, &filter).await
            && let Some(pull) = pulls.first()
            && pull.state == "open"
            && !linked.iter().any(|known| known.number == pull.number)
            && let Err(error) = self.store.link_pull(id, repo, pull)
        {
            tracing::debug!(%error, "could not link the branch's pull request");
        }
    }

    /// A branch of a project's repository as its forge sees it: whether the `origin` remote
    /// already has it, and the pull request it already comes from or none (issue 506, frame
    /// `pr-detail-none`). The forge is asked only for a branch the remote holds, because a pull
    /// request comes from such a branch: a branch that is not pushed is answered without one, so
    /// the frame's own case needs no forge and no network.
    pub async fn branch_detail(
        &self,
        project_id: &str,
        repo_id: Option<&str>,
        branch: &str,
    ) -> Result<BranchDetail> {
        if !branch_names::is_valid_branch_name(branch) {
            return Err(CoreError::Invalid(
                "That is not a valid branch name.".into(),
            ));
        }
        let (repo_id, path) = self.branch_site(project_id, repo_id)?;
        let cwd = path.as_path();
        let listing = git(
            cwd,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads",
                "refs/remotes/origin",
            ],
        )
        .await?;
        let (local, remote_ref) = branch_refs(&text(&listing), branch);
        if !local && remote_ref.is_none() {
            return Err(CoreError::NotFound("branch".into()));
        }
        let pull_request = match remote_ref.is_some() {
            false => None,
            true => {
                let forge = forge_of(cwd).await?;
                self.ensure_host_enabled(forge)?;
                let filter = PullFilter {
                    state: "all".into(),
                    head: Some(branch.to_owned()),
                    ..PullFilter::default()
                };
                forge::list_pulls(forge, cwd, &filter)
                    .await?
                    .into_iter()
                    .max_by_key(|pull| (pull.state == "open", pull.number))
            }
        };
        let tip = if local {
            format!("refs/heads/{branch}")
        } else {
            format!("refs/remotes/origin/{branch}")
        };
        let changes = super::branch::branch_changes(cwd, branch, &tip).await;
        let title = super::branch::drafted_title(cwd, branch, changes.as_ref(), &tip).await;
        Ok(BranchDetail {
            repo_id,
            branch: branch.to_owned(),
            remote_ref,
            pull_request,
            title,
            changes,
        })
    }

    /// The repository of a project a branch is read or written in: the one asked for, else the project's own
    /// folder, which is its primary repository. It must be trusted and a Git checkout.
    pub(super) fn branch_site(
        &self,
        project_id: &str,
        repo_id: Option<&str>,
    ) -> Result<(String, PathBuf)> {
        let project = self.trusted_project(project_id)?;
        let (repo_id, path, is_git) = match repo_id {
            Some(id) if id != project.id => {
                let record = self
                    .store
                    .repo(&project.id, id)?
                    .ok_or_else(|| CoreError::NotFound("repository".into()))?;
                if !record.trusted {
                    return Err(CoreError::RepoUntrusted(
                        "Trust this repository before reading its branches.".into(),
                    ));
                }
                (record.id, PathBuf::from(record.path), record.is_git)
            }
            _ => (
                project.id.clone(),
                PathBuf::from(&project.path),
                project.is_git,
            ),
        };
        if !is_git {
            return Err(CoreError::NotFound("branch".into()));
        }
        Ok((repo_id, path))
    }

    /// The project's threads that linked this pull request, most recently changed
    /// first. The project owns the number: a link keeps only the number, and a pull
    /// request number belongs to one repository.
    pub fn linked_threads(&self, project_id: &str, number: u64) -> Result<Vec<Thread>> {
        self.store.project(project_id)?;
        let repo = crate::repos::asked_repo().unwrap_or_else(|| project_id.to_owned());
        if repo != project_id && self.store.repo(project_id, &repo)?.is_none() {
            return Err(CoreError::NotFound("repository".into()));
        }
        self.store
            .threads_linked_to_repo_pull(project_id, &repo, number)
    }

    pub async fn pull_detail(&self, id: &str, number: u64) -> Result<PullRequestDetail> {
        let thread = self.scm_thread(id)?;
        let cwd = Path::new(&thread.cwd);
        let forge = forge_of(cwd).await?;
        self.ensure_host_enabled(forge)?;
        forge::pull_detail(forge, cwd, number).await
    }

    /// Submits a review on a thread's pull request, enforcing the checkout's scoped forge identity
    /// for GitHub repositories before auditing or dispatching the write.
    ///
    /// Invalidates the pull request's cached reads once the write finishes.
    pub async fn review_pull(
        &self,
        id: &str,
        number: u64,
        review: &SubmitReview,
        actor: &str,
    ) -> Result<()> {
        let thread = self.scm_thread(id)?;
        let cwd = Path::new(&thread.cwd);
        let forge = forge_of(cwd).await?;
        self.ensure_host_enabled(forge)?;
        let auth = self
            .enforce_checkout_forge_write(cwd, Some(&thread.project_id))
            .await?;
        self.scm_audit(actor, "git.review", &number.to_string(), Some(id))?;
        let outcome =
            with_optional_forge_auth(auth, forge::submit_review(forge, cwd, number, review)).await;
        self.scm_reads.pull_changed(&thread.project_id, number);
        outcome
    }

    /// A trusted project's folder and forge.
    pub(super) async fn pull_site(&self, project_id: &str) -> Result<(Project, Forge)> {
        let project = self.repo_project(project_id)?;
        let forge = forge_of(Path::new(&project.path)).await?;
        self.ensure_host_enabled(forge)?;
        Ok((project, forge))
    }

    /// A project's pull requests, from the last known list while it is read again in the
    /// background. `refresh` reads them now.
    pub async fn project_pulls(
        &self,
        project_id: &str,
        filter: &PullFilter,
        refresh: bool,
    ) -> Result<Vec<PullRequest>> {
        check_state(&filter.state)?;
        let project = self.repo_project(project_id)?;
        let disabled = self.disabled_source_control_hosts()?;
        let key = crate::util::swr::key(&[
            &project.id,
            &format!("{filter:?}"),
            &project.path,
            &disabled.join(","),
        ]);
        let filter = filter.clone();
        self.scm_reads
            .project_list
            .get(&key, "pulls", refresh, move || async move {
                list_one(Path::new(&project.path), &filter, &disabled).await
            })
            .await
    }

    /// Pull requests across every trusted project with a remote. A project that
    /// cannot be read is named, so a partial list is never mistaken for a whole one.
    /// The last known list answers at once and is read again in the background; the
    /// projects it covers are part of its key, so adding or trusting one reads again.
    pub async fn all_pulls(&self, filter: &PullFilter, refresh: bool) -> Result<PullList> {
        check_state(&filter.state)?;
        let projects: Vec<Project> = self
            .store
            .list_projects()?
            .into_iter()
            .filter(|project| project.trusted && project.is_git)
            .collect();
        let covered: Vec<String> = projects
            .iter()
            .map(|project| format!("{}={}", project.id, project.path))
            .collect();
        let disabled = self.disabled_source_control_hosts()?;
        let key = crate::util::swr::key(&[
            "all",
            &format!("{filter:?}"),
            &covered.join(","),
            &disabled.join(","),
        ]);
        let filter = filter.clone();
        self.scm_reads
            .list
            .get(&key, "pulls", refresh, move || {
                read_all(projects, filter, disabled)
            })
            .await
    }

    /// What the base list leaves out, for pull requests the caller already shows. GitHub
    /// answers one batched request per project, and only for rows whose details are not
    /// already known (an unchanged `updated_at`, for at most ten minutes) unless the
    /// request is `fresh`. Repeated rows count once, and rows past the first 100 are
    /// ignored and so have no details. A project that cannot be read, a failed batch or a forge
    /// without details leaves those rows out whole. A spent rate limit pauses details for
    /// two minutes and leaves every row without them.
    pub async fn pull_details(&self, request: &PullDetailsRequest) -> Result<PullDetailsResponse> {
        // One group per project and repository: a number belongs to one repository, so the
        // project's own id names the same repository as an entry that names none.
        fn named(pull: &orbyn_contracts::PullDetailsRef) -> Option<&str> {
            pull.repo_id
                .as_deref()
                .filter(|repo| *repo != pull.project_id)
        }
        let mut projects: Vec<(DetailsSite<'_>, Vec<&orbyn_contracts::PullDetailsRef>)> =
            Vec::new();
        let mut rows = 0;
        for pull in &request.pulls {
            let site = (pull.project_id.as_str(), named(pull));
            let repeated = projects
                .iter()
                .any(|(id, refs)| *id == site && refs.iter().any(|r| r.number == pull.number));
            if repeated {
                continue;
            }
            if rows == DETAILS_ROW_LIMIT {
                break;
            }
            rows += 1;
            match projects.iter_mut().find(|(id, _)| *id == site) {
                Some((_, refs)) => refs.push(pull),
                None => projects.push((site, vec![pull])),
            }
        }
        // `left` is read by the caller, which holds the cache's lock: taking it here would wait on itself.
        let paused = |left: Option<std::time::Duration>| PullDetailsResponse {
            details: Vec::new(),
            paused: DETAIL_FIELDS
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            resume_at: left.and_then(|left| {
                let at = time::OffsetDateTime::now_utc() + left;
                at.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            }),
        };
        let mut found: Vec<PullDetails> = Vec::new();
        for ((project_id, repo_id), refs) in projects {
            let site = crate::in_repo(repo_id.map(str::to_owned), self.pull_site(project_id));
            let Ok((project, forge)) = site.await else {
                continue;
            };
            let scope = DetailCache::scope(project_id, &project.path);
            if forge != Forge::GitHub {
                continue;
            }
            let now = Instant::now();
            let mut known = Vec::new();
            let mut missing = Vec::new();
            {
                let cache = self.pull_details.lock().unwrap();
                if cache.paused(now) {
                    return Ok(paused(cache.resumes_in(now)));
                }
                for pull in refs {
                    let cached = if request.fresh {
                        None
                    } else {
                        cache.lookup(&scope, pull.number, pull.updated_at.as_deref(), now)
                    };
                    match cached {
                        Some(details) => known.push(details),
                        None => missing.push(pull),
                    }
                }
            }
            if !missing.is_empty() {
                let numbers: Vec<u64> = missing.iter().map(|pull| pull.number).collect();
                let cwd = Path::new(&project.path);
                match forge::github_details(forge, cwd, project_id, &numbers).await {
                    DetailsOutcome::Details(mut asked) => {
                        let now = Instant::now();
                        let mut cache = self.pull_details.lock().unwrap();
                        for pull in missing {
                            if let Some(mut details) = asked.remove(&pull.number) {
                                details.repo_id = repo_id.map(str::to_owned);
                                cache.store(
                                    &scope,
                                    details.clone(),
                                    pull.updated_at.as_deref(),
                                    now,
                                );
                                known.push(details);
                            }
                        }
                    }
                    DetailsOutcome::RateLimited => {
                        // GitHub's own reset time, when it will say; else the fixed pause.
                        let reset = forge::github_graphql_reset(cwd).await.map(|at| {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |since| since.as_secs());
                            std::time::Duration::from_secs(at.saturating_sub(now))
                        });
                        let left = {
                            let mut cache = self.pull_details.lock().unwrap();
                            match reset {
                                Some(span) => cache.pause_for(Instant::now(), span),
                                None => cache.pause(Instant::now()),
                            }
                            cache.resumes_in(Instant::now())
                        };
                        return Ok(paused(left));
                    }
                    // Nothing new; the cached rows below still stand.
                    DetailsOutcome::Unavailable => {}
                }
            }
            found.extend(known);
        }
        Ok(PullDetailsResponse {
            details: found,
            paused: Vec::new(),
            resume_at: None,
        })
    }

    pub async fn project_pull(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<PullRequestDetail> {
        self.cached_detail(project_id, number, refresh).await
    }

    pub async fn pull_checks(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<Vec<PullCheck>> {
        self.cached_checks(project_id, number, refresh).await
    }

    /// A request pinned to a displayed revision must not share the PR-only cache.
    pub async fn pull_checks_at(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
        expected_head: Option<&str>,
    ) -> Result<Vec<PullCheck>> {
        let Some(head) = expected_head else {
            return self.pull_checks(project_id, number, refresh).await;
        };
        if !forge::crew::is_commit(head) {
            return Err(CoreError::Invalid(
                "expected_head must be a full commit SHA.".into(),
            ));
        }
        let (project, forge) = self.pull_site(project_id).await?;
        forge::pull_checks_at(forge, Path::new(&project.path), number, Some(head)).await
    }

    pub async fn approve_workflow(&self, project_id: &str, run: u64, actor: &str) -> Result<()> {
        let (project, forge) = self.pull_site(project_id).await?;
        let cwd = Path::new(&project.path);
        let auth = self
            .enforce_checkout_forge_write(cwd, Some(project_id))
            .await?;
        self.scm_audit(actor, "git.workflow_approve", &run.to_string(), None)?;
        let outcome =
            with_optional_forge_auth(auth, forge::approve_workflow(forge, cwd, run)).await;
        self.scm_reads.project_all_changed(project_id);
        outcome
    }

    /// The failed jobs' log of one named check, redacted and then cut to its last
    /// 32 KiB. The scan runs over the whole log first, so the cut cannot leave the
    /// front of a secret that the shortened text no longer matches.
    pub async fn pull_check_log(
        &self,
        project_id: &str,
        number: u64,
        check: &str,
    ) -> Result<String> {
        let (project, forge) = self.pull_site(project_id).await?;
        let cwd = Path::new(&project.path);
        let log = if forge == Forge::GitHub {
            let run = self.check_run(project_id, number, check).await?;
            forge::check_log(forge, cwd, run).await?
        } else {
            forge::verified_job_log(forge, cwd, number, check).await?
        };
        let redacted = Redactor::locked().labelled(&log);
        Ok(tail_safely(&redacted, CHECK_LOG_BYTES))
    }

    /// Re-runs the failed jobs of one named check, and drops what was kept for the
    /// pull request so its next read sees the run again.
    pub async fn rerun_pull_checks(
        &self,
        project_id: &str,
        number: u64,
        check: &str,
        actor: &str,
    ) -> Result<()> {
        let (project, forge) = self.pull_site(project_id).await?;
        let cwd = Path::new(&project.path);
        let auth = self
            .enforce_checkout_forge_write(cwd, Some(project_id))
            .await?;
        let run = match forge {
            Forge::GitHub => Some(self.check_run(project_id, number, check).await?),
            Forge::Forgejo => None,
            _ => return Err(forge.unsupported("re-run a check")),
        };
        self.scm_audit(actor, "git.ci_rerun", &number.to_string(), None)?;
        let outcome = with_optional_forge_auth(auth, async {
            match run {
                Some(run) => forge::rerun_failed(forge, cwd, run).await,
                None => forge::rerun_verified_job(forge, cwd, number, check).await,
            }
        })
        .await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    /// The run of one named check, from a fresh read of the pull request's checks.
    async fn check_run(&self, project_id: &str, number: u64, check: &str) -> Result<u64> {
        let checks = self.pull_checks(project_id, number, true).await?;
        let found = checks.iter().find(|row| row.name == check).ok_or_else(|| {
            CoreError::Invalid("No check of that name on this pull request.".into())
        })?;
        found
            .url
            .as_deref()
            .and_then(forge::run_id_of)
            .ok_or_else(|| CoreError::Invalid("That check has no workflow run to read.".into()))
    }

    pub async fn pull_conversation(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<PullConversation> {
        self.cached_conversation(project_id, number, refresh).await
    }

    pub async fn pull_timeline(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<Vec<PullTimelineEvent>> {
        self.cached_timeline(project_id, number, refresh).await
    }

    /// Changed files. On GitHub a mark is GitHub's own viewed state; elsewhere, and while GitHub
    /// cannot be read, it is this service's mark.
    pub async fn pull_files(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<Vec<PullFile>> {
        self.pull_files_at(project_id, number, refresh, None).await
    }

    /// Scoped local marks cannot use a PR-only cache, even on a non-refresh read.
    pub async fn pull_files_at(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
        expected_head: Option<&str>,
    ) -> Result<Vec<PullFile>> {
        let (project, provider) = self.pull_site(project_id).await?;
        if !forge::viewed::scoped(provider) {
            // A pinned request came from a scoped detail. The origin or CLI may
            // have changed since then, so never fall back to a PR-only cache.
            if expected_head.is_some() {
                return Err(CoreError::PullHeadChanged);
            }
            return self.cached_files(project_id, number, refresh).await;
        }
        let repo_id = self.pull_repo_id(project_id);
        let mut read = forge::viewed::read(
            provider,
            Path::new(&project.path),
            project_id,
            &repo_id,
            number,
            expected_head,
        )
        .await?;
        if let Some(scope) = read.scope {
            let kept = self.store.viewed_files(project_id, &scope, number)?;
            for file in &mut read.files {
                file.viewed = kept.contains(&file.path);
                file.viewed_scope = Some(scope.clone());
            }
        }
        Ok(read.files)
    }

    /// Counts by change kind over the same file rows as the files read.
    pub async fn pull_change_breakdown(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<PullChangeBreakdown> {
        let files = self.pull_files(project_id, number, refresh).await?;
        Ok(change_breakdown(&files))
    }

    pub async fn pull_revisions(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<Vec<PullRevision>> {
        self.cached_revisions(project_id, number, refresh).await
    }

    /// One commit's files. Viewed marks belong to the whole pull request, not a commit.
    pub async fn revision_files(&self, project_id: &str, sha: &str) -> Result<Vec<PullFile>> {
        let (project, forge) = self.pull_site(project_id).await?;
        forge::revision_files(forge, Path::new(&project.path), sha).await
    }
}

/// The last at most `max` bytes of `text`, starting on a character boundary. Not
/// `redactor::cut_safely`, which keeps the head: a failed job's own end is what matters.
fn tail_safely(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

/// Counts one pull request's changed files by the kind of change. A status none of
/// these four names counts only in `files`; the line totals cover every file.
pub(super) fn change_breakdown(files: &[PullFile]) -> PullChangeBreakdown {
    let mut breakdown = PullChangeBreakdown {
        files: files.len() as u64,
        added: 0,
        modified: 0,
        deleted: 0,
        renamed: 0,
        additions: 0,
        deletions: 0,
    };
    for file in files {
        match file.status.as_str() {
            "added" => breakdown.added += 1,
            "modified" => breakdown.modified += 1,
            "deleted" => breakdown.deleted += 1,
            "renamed" => breakdown.renamed += 1,
            _ => {}
        }
        breakdown.additions += file.additions;
        breakdown.deletions += file.deletions;
    }
    breakdown
}

/// One project's list, read from its forge.
async fn list_one(
    cwd: &Path,
    filter: &PullFilter,
    disabled: &[String],
) -> Result<Vec<PullRequest>> {
    let forge = forge_of(cwd).await?;
    ensure_host_enabled_for(disabled, forge)?;
    forge::list_pulls(forge, cwd, filter).await
}

/// Reads pull requests across trusted projects with bounded concurrency.
async fn read_all(
    projects: Vec<Project>,
    filter: PullFilter,
    disabled: Vec<String>,
) -> Result<PullList> {
    use futures_util::stream::{self, StreamExt};
    let (filter, disabled) = (&filter, &disabled);
    let results: Vec<_> = stream::iter(projects)
        .map(|p| async move { (p.id, list_one(Path::new(&p.path), filter, disabled).await) })
        .buffered(4)
        .collect()
        .await;
    let (mut pulls, mut failed) = (Vec::new(), Vec::new());
    for (project_id, outcome) in results {
        match outcome {
            Ok(rows) => pulls.extend(rows.into_iter().map(|pull| PullListEntry {
                project_id: project_id.clone(),
                pull,
            })),
            Err(CoreError::Invalid(ref msg)) if msg == "This project has no origin remote." => {}
            Err(err) => failed.push(PullListFailure {
                project_id,
                message: err.public_message(),
            }),
        }
    }
    Ok(PullList { pulls, failed })
}
