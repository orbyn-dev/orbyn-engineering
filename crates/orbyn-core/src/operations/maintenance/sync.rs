use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git, text};
use crate::store::AuditRecord;

impl Core {
    /// Fast-forwards a clean default branch. Anything else is left alone.
    pub async fn pull_project(
        &self,
        project_id: &str,
        actor: &str,
    ) -> Result<orbyn_contracts::ProjectPull> {
        let project = self.store.project(project_id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let cwd = Path::new(&project.path);
        if !text(&git(cwd, &["status", "--porcelain"]).await?).is_empty() {
            return Err(CoreError::Invalid(
                "This checkout has local changes.".into(),
            ));
        }
        let branch = text(&git(cwd, &["branch", "--show-current"]).await?);
        if branch.is_empty() {
            return Err(CoreError::Invalid(
                "This checkout is not on a branch.".into(),
            ));
        }
        // The configured upstream, read from the branch's own settings: its remote-tracking ref may be missing, and the
        // pull's fetch is what brings it back.
        let upstream = configured_upstream(cwd, &branch).await;
        if upstream.is_empty() {
            return Err(CoreError::Invalid(
                "This branch has no upstream to pull from.".into(),
            ));
        }
        // A branch with no commit yet has no HEAD to read: the pull creates it.
        let before = git(cwd, &["rev-parse", "--verify", "--quiet", "HEAD"])
            .await
            .ok()
            .map(|raw| text(&raw))
            .filter(|head| !head.is_empty());
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "git.pull".into(),
            target: project.path.clone(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: Value::Null,
        })?;
        crate::source_control::scm::git_user(
            cwd,
            &["pull", "--ff-only", "-q"],
            Duration::from_secs(120),
        )
        .await?;
        let after = text(&git(cwd, &["rev-parse", "HEAD"]).await?);
        Ok(orbyn_contracts::ProjectPull {
            status: if before.as_deref() == Some(after.as_str()) {
                orbyn_contracts::ProjectPullStatus::UpToDate
            } else {
                orbyn_contracts::ProjectPullStatus::Pulled
            },
            branch,
            upstream,
        })
    }

    /// One pass of automatic pull, for projects that asked. Only a checkout sitting
    /// on the remote's default branch moves, and a failure waits for the next pass.
    pub async fn auto_pull(&self) {
        let projects = match self.store.list_projects() {
            Ok(projects) => projects,
            Err(error) => {
                tracing::debug!(%error, "could not list projects for automatic pull");
                return;
            }
        };
        for project in projects {
            if !project.is_git || !project.trusted {
                continue;
            }
            let wanted = match self.preference("auto_pull", Some(&project.id)) {
                Ok(wanted) => wanted,
                Err(error) => {
                    tracing::debug!(
                        %error,
                        project_id = %project.id,
                        "could not read auto_pull preference"
                    );
                    continue;
                }
            };
            if wanted != json!(true) {
                continue;
            }
            let cwd = Path::new(&project.path);
            let current = git(cwd, &["branch", "--show-current"])
                .await
                .map(|t| text(&t));
            let default = git(
                cwd,
                &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
            )
            .await
            .map(|t| text(&t));
            if let (Ok(current), Ok(default)) = (current, default)
                && default.strip_prefix("origin/") == Some(current.as_str())
                && let Err(error) = self.pull_project(&project.id, "system:auto-pull").await
            {
                tracing::debug!(%error, "automatic pull skipped");
            }
        }
    }
}

/// One git config value of this checkout, empty when it is not set.
async fn config_value(cwd: &Path, key: &str) -> String {
    git(cwd, &["config", "--get", key])
        .await
        .map(|raw| text(&raw))
        .unwrap_or_default()
}

/// The name the branch's upstream goes by, empty when the branch has none. Git's own answer wins while the remote-tracking
/// ref exists; otherwise it comes from the branch's settings: a branch with no remote has none, and
/// the remote's fetch mapping says where its branches land (`refs/heads/*` into `refs/remotes/company/*` makes `company/main`).
async fn configured_upstream(cwd: &Path, branch: &str) -> String {
    if let Ok(raw) = git(
        cwd,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .await
    {
        let name = text(&raw);
        if !name.is_empty() {
            return name;
        }
    }
    let merge = config_value(cwd, &format!("branch.{branch}.merge")).await;
    if merge.is_empty() {
        return String::new();
    }
    let remote = config_value(cwd, &format!("branch.{branch}.remote")).await;
    if remote == "." {
        return merge
            .strip_prefix("refs/heads/")
            .unwrap_or(&merge)
            .to_owned();
    }
    if remote.is_empty() {
        // `git pull` itself refuses a branch with a merge setting and no remote, so there is nothing to name.
        return String::new();
    }
    let fetch = git(
        cwd,
        &["config", "--get-all", &format!("remote.{remote}.fetch")],
    )
    .await
    .map(|raw| text(&raw))
    .unwrap_or_default();
    let tracked = fetch.lines().find_map(|spec| map_refspec(spec, &merge));
    match tracked {
        Some(target) => target
            .strip_prefix("refs/remotes/")
            .unwrap_or(&target)
            .to_owned(),
        None => format!(
            "{remote}/{}",
            merge.strip_prefix("refs/heads/").unwrap_or(&merge)
        ),
    }
}

/// Where a fetch refspec such as `+refs/heads/*:refs/remotes/company/*` puts one remote ref; `None` when it does not match.
pub(super) fn map_refspec(spec: &str, reference: &str) -> Option<String> {
    let (source, destination) = spec.trim_start_matches('+').split_once(':')?;
    match (source.split_once('*'), destination.split_once('*')) {
        (Some((head, tail)), Some((to_head, to_tail))) => {
            let middle = reference.strip_prefix(head)?.strip_suffix(tail)?;
            Some(format!("{to_head}{middle}{to_tail}"))
        }
        (None, None) if source == reference && !destination.is_empty() => {
            Some(destination.to_owned())
        }
        _ => None,
    }
}
