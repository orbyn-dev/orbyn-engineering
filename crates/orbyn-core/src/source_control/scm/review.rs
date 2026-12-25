//! Acting on a pull request: comments, reviews, people, labels, updates, merges and bulk actions.

use super::check_opaque;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::auth_context::with_optional_forge_auth;
use crate::source_control::forge::{self, fetch_pull, forge_of};
use orbyn_contracts::{
    AddPullComment, EditPullComment, MergePull, PullBulkResult, PullCandidate, PullRequestDetail,
    PullWorkItems, ReactPullComment, SetFilesViewed, SetPullPeople, SetPullWorkItem, SubmitReview,
    UpdatePull,
};
use serde_json::json;
use std::path::Path;

impl Core {
    pub async fn merge_pull(
        &self,
        id: &str,
        number: u64,
        options: &MergePull,
        actor: &str,
    ) -> Result<()> {
        let thread = self.scm_thread(id)?;
        let cwd = Path::new(&thread.cwd);
        let forge = forge_of(cwd).await?;
        self.ensure_host_enabled(forge)?;
        let auth = self
            .enforce_checkout_forge_write(cwd, Some(&thread.project_id))
            .await?;
        self.scm_audit(actor, "git.merge", &number.to_string(), Some(id))?;
        let options = self.resolve_merge_options(&thread.project_id, options)?;
        let outcome =
            with_optional_forge_auth(auth, forge::merge(forge, cwd, number, &options)).await;
        self.scm_reads.pull_changed(&thread.project_id, number);
        outcome?;
        self.refresh_pulls(id).await.map(|_| ())
    }

    fn resolve_merge_options(&self, project_id: &str, options: &MergePull) -> Result<MergePull> {
        let mut resolved = options.clone();
        let setting =
            self.preference("remove_agent_credits_on_merge", Some(project_id))? == json!(true);
        resolved.strip_credits = strips_credits(&resolved, setting);
        Ok(resolved)
    }

    pub async fn pull_work_items(&self, project_id: &str, number: u64) -> Result<PullWorkItems> {
        let (project, forge) = self.pull_site(project_id).await?;
        forge::pull_work_items(forge, Path::new(&project.path), number).await
    }

    pub async fn set_pull_work_item(
        &self,
        project_id: &str,
        number: u64,
        change: &SetPullWorkItem,
        actor: &str,
    ) -> Result<PullWorkItems> {
        let (project, forge) = self.pull_site(project_id).await?;
        self.scm_audit(
            actor,
            "git.pull_work_item",
            &format!("{number}/{}", change.id),
            None,
        )?;
        let outcome =
            forge::set_pull_work_item(forge, Path::new(&project.path), number, change).await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn comment_pull(
        &self,
        project_id: &str,
        number: u64,
        request: &AddPullComment,
        actor: &str,
    ) -> Result<()> {
        if request.body.trim().is_empty() {
            return Err(CoreError::Invalid("Write a comment first.".into()));
        }
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.pull_comment", &number.to_string(), None)?;
        let outcome =
            with_optional_forge_auth(auth, forge::add_comment(forge, cwd, number, request)).await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn edit_pull_comment(
        &self,
        project_id: &str,
        number: u64,
        comment: &str,
        request: &EditPullComment,
        actor: &str,
    ) -> Result<()> {
        check_opaque(comment)?;
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.pull_comment_edit", comment, None)?;
        let outcome = with_optional_forge_auth(
            auth,
            forge::edit_comment(forge, cwd, number, comment, &request.kind, &request.body),
        )
        .await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn react_pull_comment(
        &self,
        project_id: &str,
        number: u64,
        comment: &str,
        request: &ReactPullComment,
    ) -> Result<()> {
        check_opaque(comment)?;
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        let outcome = with_optional_forge_auth(
            auth,
            forge::react(forge, cwd, number, comment, &request.kind, &request.content),
        )
        .await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn resolve_pull_thread(
        &self,
        project_id: &str,
        number: u64,
        thread: &str,
        resolved: bool,
        actor: &str,
    ) -> Result<()> {
        check_opaque(thread)?;
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.pull_thread_resolve", thread, None)?;
        let outcome = with_optional_forge_auth(
            auth,
            forge::set_thread_resolved(forge, cwd, number, thread, resolved),
        )
        .await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    /// Replies inside one review thread and/or sets its resolved state: one write and one audit
    /// row. A resolution that fails after the reply was posted says so, so a retry without the
    /// body does not post it twice.
    pub async fn respond_pull_thread(
        &self,
        project_id: &str,
        number: u64,
        thread: &str,
        body: Option<&str>,
        resolved: Option<bool>,
        actor: &str,
    ) -> Result<()> {
        check_opaque(thread)?;
        if body.is_some_and(|body| body.trim().is_empty()) {
            return Err(CoreError::Invalid("Write a reply first.".into()));
        }
        if body.is_none() && resolved.is_none() {
            return Err(CoreError::Invalid(
                "Name a reply, a resolved value, or both.".into(),
            ));
        }
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.pull_thread_respond", thread, None)?;
        let outcome = with_optional_forge_auth(auth, async {
            if let Some(body) = body {
                forge::reply_to_thread(forge, cwd, number, thread, body).await?;
            }
            if let Some(resolved) = resolved
                && let Err(error) =
                    forge::set_thread_resolved(forge, cwd, number, thread, resolved).await
            {
                if body.is_some() {
                    return Err(CoreError::Git(format!(
                        "The reply was posted, but setting the thread {} failed: {} Retry without body.",
                        if resolved { "resolved" } else { "unresolved" },
                        error.public_message()
                    )));
                }
                return Err(error);
            }
            Ok(())
        })
        .await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn submit_pull_review(
        &self,
        project_id: &str,
        number: u64,
        review: &SubmitReview,
        actor: &str,
    ) -> Result<()> {
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.review", &number.to_string(), None)?;
        let outcome =
            with_optional_forge_auth(auth, forge::submit_review(forge, cwd, number, review)).await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn pull_reviewers(
        &self,
        project_id: &str,
        refresh: bool,
    ) -> Result<Vec<PullCandidate>> {
        self.cached_candidates(project_id, false, refresh).await
    }

    pub async fn pull_labels(&self, project_id: &str, refresh: bool) -> Result<Vec<PullCandidate>> {
        self.cached_candidates(project_id, true, refresh).await
    }

    pub async fn set_pull_reviewers(
        &self,
        project_id: &str,
        number: u64,
        change: &SetPullPeople,
        actor: &str,
    ) -> Result<()> {
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.pull_reviewers", &number.to_string(), None)?;
        let outcome =
            with_optional_forge_auth(auth, forge::set_reviewers(forge, cwd, number, change)).await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn set_pull_labels(
        &self,
        project_id: &str,
        number: u64,
        change: &SetPullPeople,
        actor: &str,
    ) -> Result<()> {
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.pull_labels", &number.to_string(), None)?;
        let outcome =
            with_optional_forge_auth(auth, forge::set_labels(forge, cwd, number, change)).await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn update_pull(
        &self,
        project_id: &str,
        number: u64,
        update: &UpdatePull,
        actor: &str,
    ) -> Result<PullRequestDetail> {
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.pull_update", &number.to_string(), None)?;
        let outcome = with_optional_forge_auth(auth, async {
            match forge::update_pull(forge, cwd, number, update).await {
                Ok(()) => forge::pull_detail(forge, cwd, number).await,
                Err(error) => Err(error),
            }
        })
        .await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn merge_project_pull(
        &self,
        project_id: &str,
        number: u64,
        options: &MergePull,
        actor: &str,
    ) -> Result<()> {
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        self.scm_audit(actor, "git.merge", &number.to_string(), None)?;
        let options = self.resolve_merge_options(project_id, options)?;
        let outcome =
            with_optional_forge_auth(auth, forge::merge(forge, cwd, number, &options)).await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    pub async fn pull_action(
        &self,
        project_id: &str,
        number: u64,
        action: &str,
        actor: &str,
    ) -> Result<()> {
        let (project, forge, auth) = self.pull_write_site(project_id).await?;
        let cwd = Path::new(&project.path);
        // Deleting a branch needs its name, and only then is it worth a read.
        let head = if action == "delete_branch" {
            with_optional_forge_auth(auth.clone(), fetch_pull(forge, cwd, number))
                .await?
                .head
        } else {
            String::new()
        };
        self.scm_audit(
            actor,
            &format!("git.pull_{action}"),
            &number.to_string(),
            None,
        )?;
        let outcome =
            with_optional_forge_auth(auth, forge::pull_action(forge, cwd, number, action, &head))
                .await;
        self.scm_reads.pull_changed(project_id, number);
        outcome
    }

    /// Closes each in turn. One refusal does not stop the rest.
    pub async fn close_pulls(
        &self,
        project_id: &str,
        numbers: &[u64],
        actor: &str,
    ) -> Result<Vec<PullBulkResult>> {
        let mut results = Vec::with_capacity(numbers.len());
        for number in numbers {
            let outcome = self.pull_action(project_id, *number, "close", actor).await;
            results.push(PullBulkResult {
                number: *number,
                ok: outcome.is_ok(),
                message: outcome.err().map(|error| error.public_message()),
            });
        }
        Ok(results)
    }

    /// Marks files viewed or unviewed. GitHub keeps the viewer's own state, so there the mark is
    /// written to GitHub through its mutations; a mark GitHub refuses is kept by this service, and
    /// the error says so. Another forge has no viewed state to write, so the service keeps it.
    pub async fn set_files_viewed(
        &self,
        project_id: &str,
        number: u64,
        paths: &[String],
        viewed: bool,
        actor: &str,
    ) -> Result<()> {
        self.set_files_viewed_at(
            project_id,
            number,
            &SetFilesViewed {
                paths: paths.to_vec(),
                viewed,
                expected_head: None,
                viewed_scope: None,
            },
            actor,
        )
        .await
    }

    pub async fn set_files_viewed_at(
        &self,
        project_id: &str,
        number: u64,
        request: &SetFilesViewed,
        actor: &str,
    ) -> Result<()> {
        let (project, forge) = self.pull_site(project_id).await?;
        let repo_id = self.pull_repo_id(project_id);
        let paths = request.paths.as_slice();
        let viewed = request.viewed;
        if forge::viewed::scoped(forge) {
            let head = request
                .expected_head
                .as_deref()
                .ok_or(CoreError::PullHeadChanged)?;
            let scope = request
                .viewed_scope
                .as_deref()
                .ok_or(CoreError::PullHeadChanged)?;
            let read = forge::viewed::read(
                forge,
                Path::new(&project.path),
                project_id,
                &repo_id,
                number,
                Some(head),
            )
            .await?;
            let verified = read.verified_scope(Some(scope), paths)?;
            return self
                .store
                .set_files_viewed(project_id, verified, number, paths, viewed);
        }
        if request.expected_head.is_some() || request.viewed_scope.is_some() {
            return Err(CoreError::PullHeadChanged);
        }
        if forge != forge::Forge::GitHub || paths.is_empty() {
            return self
                .store
                .set_files_viewed(project_id, &repo_id, number, paths, viewed);
        }
        let cwd = Path::new(&project.path);
        let auth = self
            .enforce_checkout_forge_write(cwd, Some(project_id))
            .await?;
        self.scm_audit(actor, "git.pull_viewed", &number.to_string(), None)?;
        let node = match self.kept_pull_id(project_id, number) {
            Some(id) => Ok(id),
            None => {
                with_optional_forge_auth(auth.clone(), forge::pull_node_id(forge, cwd, number))
                    .await
            }
        };
        let mut failed: Vec<(String, String)> = Vec::new();
        for path in paths {
            let outcome = match &node {
                Ok(id) => {
                    with_optional_forge_auth(
                        auth.clone(),
                        forge::set_file_viewed(forge, cwd, id, path, viewed),
                    )
                    .await
                }
                Err(error) => Err(CoreError::Git(error.public_message())),
            };
            match outcome {
                Ok(()) => {
                    // GitHub has the mark now, so a copy this service kept is no longer needed,
                    // and the files read it kept already shows GitHub's new state.
                    self.store.set_files_viewed(
                        project_id,
                        &repo_id,
                        number,
                        std::slice::from_ref(path),
                        false,
                    )?;
                    self.file_viewed_changed(project_id, number, path, viewed);
                }
                Err(error) => {
                    if viewed {
                        // The person's mark is not lost: this service keeps it and the files read
                        // shows it, though GitHub does not have it.
                        self.store.set_files_viewed(
                            project_id,
                            &repo_id,
                            number,
                            std::slice::from_ref(path),
                            true,
                        )?;
                    }
                    failed.push((path.clone(), error.public_message()));
                }
            }
        }
        if failed.is_empty() {
            return Ok(());
        }
        let names: Vec<String> = failed.iter().map(|(path, _)| path.clone()).collect();
        let reason = failed
            .first()
            .map(|(_, message)| message.clone())
            .unwrap_or_default();
        let message = if viewed {
            format!(
                "GitHub did not save the viewed mark for {}. It is kept in Orbyn. {reason}",
                names.join(", ")
            )
        } else {
            format!(
                "GitHub did not clear the viewed mark for {}. Orbyn keeps showing the mark it had. {reason}",
                names.join(", ")
            )
        };
        Err(CoreError::Refused {
            status: 502,
            code: "viewed_unsynced",
            message,
            detail: json!({ "paths": names, "viewed": viewed }),
        })
    }
}

/// Whether this merge removes agent credit lines: the merge's own `remove_agent_credits` when it has one, else the
/// account setting or the older `strip_credits` flag.
fn strips_credits(options: &MergePull, setting: bool) -> bool {
    options
        .remove_agent_credits
        .unwrap_or(setting || options.strip_credits)
}

#[cfg(test)]
mod credit_tests {
    use super::*;

    fn merge(own: Option<bool>, old: bool) -> MergePull {
        MergePull {
            method: "squash".into(),
            auto: false,
            delete_branch: false,
            subject: None,
            body: None,
            strip_credits: old,
            remove_agent_credits: own,
            expected_head: None,
        }
    }

    #[test]
    fn the_merges_own_choice_wins_over_the_account_setting_in_both_directions() {
        // Setting on, switch off: the credits stay.
        assert!(!strips_credits(&merge(Some(false), false), true));
        assert!(!strips_credits(&merge(Some(false), true), true));
        // Setting off, switch on: they go.
        assert!(strips_credits(&merge(Some(true), false), false));
    }

    #[test]
    fn without_a_choice_the_setting_and_the_older_flag_apply_as_before() {
        assert!(strips_credits(&merge(None, false), true));
        assert!(strips_credits(&merge(None, true), false));
        assert!(!strips_credits(&merge(None, false), false));
    }
}
