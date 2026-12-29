//! Stacked pull requests: finding a stack, acting on it, and checking out or working on a pull request.

use super::{FORGE_TIMEOUT, PUSH_TIMEOUT, git_user};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::{self, Forge, fetch_pull};
use crate::source_control::git::{git, text};
use orbyn_contracts::{
    CheckoutPull, MergePull, PullBulkResult, PullCheckout, PullRequest, PullStack, StackAction,
    Thread, WorkOnPull,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(super) fn pull_ref(forge: Forge) -> &'static str {
    match forge {
        Forge::GitLab => "merge-requests",
        _ => "pull",
    }
}

pub(super) fn stack_of(pulls: &[PullRequest], number: u64) -> Option<PullStack> {
    let start = pulls.iter().find(|pull| pull.number == number)?;
    let by_head: HashMap<&str, &PullRequest> = pulls
        .iter()
        .map(|pull| (pull.head.as_str(), pull))
        .collect();
    let mut layers = vec![start.clone()];
    let mut below = by_head.get(start.base.as_str());
    while let Some(pull) = below {
        if layers.iter().any(|layer| layer.number == pull.number) {
            break;
        }
        layers.insert(0, (*pull).clone());
        below = by_head.get(pull.base.as_str());
    }
    let mut top = start.clone();
    while let Some(next) = pulls.iter().find(|pull| {
        pull.base == top.head && !layers.iter().any(|layer| layer.number == pull.number)
    }) {
        layers.push(next.clone());
        top = next.clone();
    }
    let position = layers.iter().position(|pull| pull.number == number)?;
    Some(PullStack { layers, position })
}

/// Validates that `layers` forms a single acyclic, ready-to-merge pull request chain
/// and returns it in strict base-first merge order.
pub fn plan_ordered_stack_merge(layers: &[PullRequest]) -> Result<Vec<PullRequest>> {
    if layers.is_empty() {
        return Err(CoreError::Invalid("Pull request stack is empty.".into()));
    }

    let mut seen_numbers = HashSet::with_capacity(layers.len());
    let mut by_head: HashMap<&str, &PullRequest> = HashMap::with_capacity(layers.len());

    for pull in layers {
        let head = pull.head.trim();
        let base = pull.base.trim();
        if head.is_empty() || base.is_empty() {
            return Err(CoreError::Invalid(format!(
                "Pull request #{} is missing a branch name.",
                pull.number
            )));
        }
        if head == base {
            return Err(CoreError::Invalid(format!(
                "Pull request #{} targets its own head branch.",
                pull.number
            )));
        }
        if !seen_numbers.insert(pull.number) {
            return Err(CoreError::Invalid(format!(
                "Pull request #{} appears more than once in the stack.",
                pull.number
            )));
        }
        if by_head.insert(head, pull).is_some() {
            return Err(CoreError::Invalid(format!(
                "Duplicate head branch '{head}' in pull request stack."
            )));
        }
        if pull.state != "open" {
            return Err(CoreError::Invalid(format!(
                "Pull request #{} is {} and cannot be merged in stack order.",
                pull.number, pull.state
            )));
        }
        if pull.draft {
            return Err(CoreError::Invalid(format!(
                "Pull request #{} is a draft and cannot be merged in stack order.",
                pull.number
            )));
        }
    }

    let mut children_by_base: HashMap<&str, Vec<&PullRequest>> = HashMap::new();
    let mut roots: Vec<&PullRequest> = Vec::new();

    for pull in layers {
        let base = pull.base.trim();
        if by_head.contains_key(base) {
            let children = children_by_base.entry(base).or_default();
            children.push(pull);
            if children.len() > 1 {
                return Err(CoreError::Invalid(format!(
                    "Pull request stack branches at '{base}' and cannot be merged in a single order."
                )));
            }
        } else {
            roots.push(pull);
        }
    }

    if roots.is_empty() {
        return Err(CoreError::Invalid(
            "Pull request stack contains a cycle.".into(),
        ));
    }
    if roots.len() > 1 {
        return Err(CoreError::Invalid(
            "Pull request stack has a missing base link.".into(),
        ));
    }

    let mut ordered = Vec::with_capacity(layers.len());
    let mut visited = HashSet::with_capacity(layers.len());
    let mut current = Some(roots[0]);

    while let Some(pull) = current {
        if !visited.insert(pull.number) {
            return Err(CoreError::Invalid(
                "Pull request stack contains a cycle.".into(),
            ));
        }
        ordered.push(pull.clone());
        current = children_by_base
            .get(pull.head.trim())
            .and_then(|children| children.first().copied());
    }

    if ordered.len() != layers.len() {
        return Err(CoreError::Invalid(
            "Pull request stack contains a cycle or missing base link.".into(),
        ));
    }

    Ok(ordered)
}

impl Core {
    /// The chain of open pull requests through `number`: each layer's base is the
    /// head of the one below it.
    pub async fn pull_stack(
        &self,
        project_id: &str,
        number: u64,
        refresh: bool,
    ) -> Result<PullStack> {
        self.cached_stack(project_id, number, refresh).await
    }

    /// Merges from the bottom, or rebases each layer on the one below, stopping at
    /// the first failure. Earlier layers stand.
    pub async fn stack_action(
        &self,
        project_id: &str,
        number: u64,
        action: &StackAction,
        actor: &str,
    ) -> Result<Vec<PullBulkResult>> {
        if !matches!(action.action.as_str(), "merge" | "rebase") {
            return Err(CoreError::Invalid("Choose merge or rebase.".into()));
        }
        let stack = self.pull_stack(project_id, number, true).await?;
        let layers = if action.action == "merge" {
            plan_ordered_stack_merge(&stack.layers)?
        } else {
            stack.layers
        };
        let mut results = Vec::new();
        for layer in &layers {
            let outcome = if action.action == "merge" {
                let options = MergePull {
                    method: action.method.clone().unwrap_or_else(|| "merge".to_owned()),
                    auto: false,
                    delete_branch: false,
                    subject: None,
                    body: None,
                    strip_credits: false,
                    remove_agent_credits: None,
                    expected_head: None,
                };
                self.merge_project_pull(project_id, layer.number, &options, actor)
                    .await
            } else {
                self.pull_action(project_id, layer.number, "rebase", actor)
                    .await
            };
            let failed = outcome.is_err();
            results.push(PullBulkResult {
                number: layer.number,
                ok: !failed,
                message: outcome.err().map(|error| error.public_message()),
            });
            if failed {
                break;
            }
        }
        Ok(results)
    }

    /// Checks a pull request out, in place or in a worktree of its own, and warns
    /// when the local head is not the forge's latest.
    pub async fn checkout_pull(
        &self,
        project_id: &str,
        number: u64,
        request: &CheckoutPull,
        actor: &str,
    ) -> Result<PullCheckout> {
        let (project, forge) = self.pull_site(project_id).await?;
        let cwd = PathBuf::from(&project.path);
        let detail = forge::pull_detail(forge, &cwd, number).await?;
        let head = detail.pull.head.clone();
        git(&cwd, &["check-ref-format", "--branch", &head])
            .await
            .map_err(|_| CoreError::Git("The pull request's branch name is not valid.".into()))?;
        self.scm_audit(actor, "git.pull_checkout", &number.to_string(), None)?;
        // Git won't move a branch a checkout is on; the warning below says if it's behind.
        let worktrees = git(&cwd, &["worktree", "list", "--porcelain"]).await?;
        let held = format!("branch refs/heads/{head}");
        if !String::from_utf8_lossy(&worktrees)
            .lines()
            .any(|line| line == held)
        {
            let spec = format!("+refs/{}/{number}/head:refs/heads/{head}", pull_ref(forge));
            let fetched = git_user(&cwd, &["fetch", "origin", &spec], PUSH_TIMEOUT).await;
            if fetched.is_err() {
                let spec = format!("+refs/heads/{head}:refs/heads/{head}");
                git_user(&cwd, &["fetch", "origin", &spec], PUSH_TIMEOUT).await?;
            }
        }
        let path = if request.worktree {
            let purpose = format!("pr-{number}");
            let path = crate::source_control::git::worktree_path(
                &crate::source_control::git::primary_checkout(&cwd).await?,
                &purpose,
            )?;
            if !path.exists() {
                let target = path.to_string_lossy().into_owned();
                git_user(
                    &cwd,
                    &["worktree", "add", "-q", &target, &head],
                    PUSH_TIMEOUT,
                )
                .await?;
            }
            path
        } else {
            git_user(&cwd, &["switch", "-q", &head], FORGE_TIMEOUT).await?;
            cwd
        };
        let local = text(&git(&path, &["rev-parse", "HEAD"]).await?);
        let warning = detail
            .head_sha
            .filter(|sha| *sha != local)
            .map(|_| "This checkout is not on the pull request's latest commit.".to_owned());
        Ok(PullCheckout {
            path: path.to_string_lossy().into_owned(),
            branch: head,
            warning,
        })
    }

    /// A new thread on the pull request's own worktree, linked to it.
    pub async fn work_on_pull(
        &self,
        project_id: &str,
        number: u64,
        request: &WorkOnPull,
        actor: &str,
    ) -> Result<Thread> {
        let draft = orbyn_contracts::CreateThread {
            project_id: Some(project_id.to_owned()),
            engine: request.engine.clone(),
            model: request.model.clone(),
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: Default::default(),
            branch_name_seed: None,
        };
        let chief = self
            .new_chief_selection(project_id, &request.engine, Some(&draft))
            .await?;
        if chief.is_some() {
            self.check_engine_enabled(&request.engine, project_id)?;
        }
        let repo = crate::repos::asked_repo().unwrap_or_else(|| project_id.to_owned());
        let checkout = self
            .checkout_pull(project_id, number, &CheckoutPull { worktree: true }, actor)
            .await?;
        let (project, forge) = self.pull_site(project_id).await?;
        let pull = fetch_pull(forge, Path::new(&project.path), number).await?;
        let thread = self.store.create_thread(crate::store::NewThread {
            project_id: project_id.to_owned(),
            title: pull.title.clone(),
            engine: request.engine.clone(),
            model: chief
                .as_ref()
                .map_or_else(|| request.model.clone(), |choice| choice.model.clone()),
            cwd: checkout.path.clone(),
            worktree: Some(orbyn_contracts::Worktree {
                path: checkout.path,
                branch: checkout.branch,
                base: pull.base.clone(),
            }),
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })?;
        let thread = if let Some(choice) = chief {
            self.store.update_thread(
                &thread.id,
                &orbyn_contracts::UpdateThread {
                    effort: choice.effort,
                    ..Default::default()
                },
                "system",
            )?
        } else {
            thread
        };
        self.store.link_pull(&thread.id, &repo, &pull)?;
        Ok(thread)
    }
}

#[cfg(test)]
mod tests {
    use super::plan_ordered_stack_merge;
    use orbyn_contracts::PullRequest;

    fn sample_pull(number: u64, head: &str, base: &str) -> PullRequest {
        PullRequest {
            number,
            title: format!("PR #{number}"),
            url: format!("https://github.com/acme/repo/pull/{number}"),
            state: "open".into(),
            head: head.into(),
            base: base.into(),
            author: None,
            draft: false,
            updated_at: None,
            merged_at: None,
            labels: Vec::new(),
            review_state: None,
            checks_state: None,
            checks: None,
        }
    }

    #[test]
    fn ordered_merge_plan_sorts_valid_stack_base_first() {
        let layers = [
            sample_pull(30, "feat/c", "feat/b"),
            sample_pull(10, "feat/a", "main"),
            sample_pull(20, "feat/b", "feat/a"),
        ];
        let planned = plan_ordered_stack_merge(&layers).expect("valid stack should plan");
        let numbers: Vec<u64> = planned.iter().map(|pull| pull.number).collect();
        assert_eq!(numbers, [10, 20, 30]);
    }

    #[test]
    fn ordered_merge_plan_rejects_empty_stack() {
        let err = plan_ordered_stack_merge(&[]).unwrap_err();
        assert!(err.public_message().contains("empty"));
    }

    #[test]
    fn ordered_merge_plan_rejects_cycles() {
        let direct_cycle = [
            sample_pull(1, "feat/a", "feat/b"),
            sample_pull(2, "feat/b", "feat/a"),
        ];
        assert!(
            plan_ordered_stack_merge(&direct_cycle)
                .unwrap_err()
                .public_message()
                .contains("cycle")
        );

        let detached_cycle = [
            sample_pull(1, "feat/a", "main"),
            sample_pull(2, "feat/b", "feat/c"),
            sample_pull(3, "feat/c", "feat/b"),
        ];
        assert!(
            plan_ordered_stack_merge(&detached_cycle)
                .unwrap_err()
                .public_message()
                .contains("cycle")
        );

        let self_cycle = [sample_pull(1, "feat/a", "feat/a")];
        assert!(
            plan_ordered_stack_merge(&self_cycle)
                .unwrap_err()
                .public_message()
                .contains("own head branch")
        );
    }

    #[test]
    fn ordered_merge_plan_rejects_draft_and_non_open_pulls() {
        let mut draft = sample_pull(2, "feat/b", "feat/a");
        draft.draft = true;
        let err = plan_ordered_stack_merge(&[sample_pull(1, "feat/a", "main"), draft]).unwrap_err();
        assert!(err.public_message().contains("draft"));

        let mut closed = sample_pull(1, "feat/a", "main");
        closed.state = "closed".into();
        let err =
            plan_ordered_stack_merge(&[closed, sample_pull(2, "feat/b", "feat/a")]).unwrap_err();
        assert!(err.public_message().contains("closed"));
    }

    #[test]
    fn ordered_merge_plan_rejects_missing_base_links_and_branches() {
        let disconnected = [
            sample_pull(1, "feat/a", "main"),
            sample_pull(3, "feat/c", "feat/b"),
        ];
        assert!(
            plan_ordered_stack_merge(&disconnected)
                .unwrap_err()
                .public_message()
                .contains("missing base link")
        );

        let branching = [
            sample_pull(1, "feat/a", "main"),
            sample_pull(2, "feat/b1", "feat/a"),
            sample_pull(3, "feat/b2", "feat/a"),
        ];
        assert!(
            plan_ordered_stack_merge(&branching)
                .unwrap_err()
                .public_message()
                .contains("branches")
        );
    }
}
