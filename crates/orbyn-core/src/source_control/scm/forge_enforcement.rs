//! Fail-closed forge identity enforcement for authenticated GitHub writes and approval invalidation.

use std::path::Path;

use orbyn_contracts::{
    ActionKind, ApprovalState, ForgeIdentityStatus, ForgeProvider, ForgeStatus, Project,
    ResolvedForgeIdentity,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::Forge;
use crate::source_control::forge::auth_context::{ForgeWriteAuth, resolve_github_token};
use crate::source_control::forge::identity::{
    ResolveForgeIdentityInput, inspect_origin, resolve_forge_identity,
};

fn is_scm_write_ask(kind: ActionKind, target: &str, summary: &str) -> bool {
    let target = target.to_ascii_lowercase();
    match kind {
        ActionKind::Command => {
            let cmd = format!("{target} {}", summary.to_ascii_lowercase());
            [
                "git push",
                "gh pr ",
                "gh issue ",
                "gh release ",
                "gh repo ",
                "gh api ",
                "gh workflow ",
            ]
            .iter()
            .any(|needle| cmd.contains(needle))
        }
        ActionKind::Tool => ["git.", "scm.", "forge.", "pull_"]
            .iter()
            .any(|prefix| target.starts_with(prefix)),
        _ => false,
    }
}

/// Populates `detail["forge_identity"]` with a full [`ResolvedForgeIdentity`] on SCM write
/// approvals so `ApprovalCard` displays the exact host, repository, status, and account.
pub(crate) async fn enrich_scm_approval_detail(
    store: &crate::store::Store,
    scope: &crate::governance::approvals::RunScope,
    ask: &crate::governance::approvals::ActionAsk,
    detail: &mut Value,
) {
    enrich_scm_approval_detail_with_status(store, scope, ask, detail, None).await;
}

pub(crate) async fn enrich_scm_approval_detail_with_status(
    store: &crate::store::Store,
    scope: &crate::governance::approvals::RunScope,
    ask: &crate::governance::approvals::ActionAsk,
    detail: &mut Value,
    seeded_status: Option<&ForgeStatus>,
) {
    if detail.get("forge_identity").is_some()
        || !is_scm_write_ask(ask.kind, &ask.target, &ask.summary)
    {
        return;
    }
    let cwd = scope
        .write_scope
        .as_ref()
        .map(|ws| ws.checkout.clone())
        .or_else(|| store.thread(&scope.thread_id).ok().map(|t| t.cwd.into()));
    let Some(cwd) = cwd else { return };
    let Ok(origin) = inspect_origin(&cwd).await else {
        return;
    };
    if origin.provider != ForgeProvider::Github {
        return;
    }
    let Ok(rules) = store.list_forge_identity_rules() else {
        return;
    };
    let live_status;
    let status = match seeded_status {
        Some(s) => s,
        None => {
            live_status = crate::source_control::forge::forge_status(Forge::GitHub).await;
            &live_status
        }
    };
    let (available_accounts, has_unavailable_accounts) =
        super::forge_identities::observed_accounts_for_host(
            status,
            ForgeProvider::Github,
            &origin.host,
        );
    let resolved = resolve_forge_identity(&ResolveForgeIdentityInput {
        provider: ForgeProvider::Github,
        host: &origin.host,
        repository: &origin.repository,
        current_origin_id: Some(&origin.origin_id),
        transport_supported: origin.transport_supported,
        rules: &rules,
        available_accounts: &available_accounts,
        has_unavailable_accounts,
    });
    let Ok(payload) = serde_json::to_value(&resolved) else {
        return;
    };
    if !detail.is_object() {
        *detail = json!({});
    }
    if let Some(obj) = detail.as_object_mut() {
        obj.insert("forge_identity".to_owned(), payload);
    }
}

impl Core {
    /// Invalidates pending SCM write approvals for `project_id` (or all projects when `None`).
    /// Non-SCM approvals are left untouched.
    pub fn invalidate_pending_forge_approvals(
        &self,
        project_id: Option<&str>,
        actor: &str,
    ) -> Result<usize> {
        let mut expired = Vec::new();
        for approval in self.store.list_approvals(Some(ApprovalState::Pending))? {
            let target = approval
                .detail
                .get("command")
                .or_else(|| approval.detail.get("target"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let is_scm = approval.detail.get("forge_identity").is_some()
                || is_scm_write_ask(approval.kind, target, &approval.summary);
            if !is_scm {
                continue;
            }
            let affected = match project_id {
                Some(pid) => self
                    .store
                    .thread(&approval.thread_id)
                    .map(|t| t.project_id == pid)
                    .unwrap_or(false),
                None => true,
            };
            if affected {
                expired.push(self.store.expire_approval(&approval.id, actor)?);
            }
        }
        let count = expired.len();
        if !expired.is_empty() {
            self.gate.settle(&expired);
        }
        Ok(count)
    }

    /// Resolves `pull_site` and enforces the repository-scoped GitHub write identity.
    pub(super) async fn pull_write_site(
        &self,
        project_id: &str,
    ) -> Result<(Project, Forge, Option<ForgeWriteAuth>)> {
        let (project, forge) = self.pull_site(project_id).await?;
        let auth = self
            .enforce_checkout_forge_write(Path::new(&project.path), Some(project_id))
            .await?;
        Ok((project, forge, auth))
    }

    /// Enforces repository-scoped GitHub identity for `project_id` (optionally scoped to `repo_id`).
    pub async fn enforce_project_forge_write(
        &self,
        project_id: &str,
        repo_id: Option<&str>,
    ) -> Result<Option<ForgeWriteAuth>> {
        let project = match repo_id {
            Some(rid) => {
                crate::in_repo(Some(rid.to_owned()), async {
                    self.repo_project(project_id)
                })
                .await?
            }
            None => self.repo_project(project_id)?,
        };
        self.enforce_checkout_forge_write(Path::new(&project.path), Some(project_id))
            .await
    }

    /// Enforces repository-scoped GitHub identity for a checkout directory `cwd`.
    pub async fn enforce_checkout_forge_write(
        &self,
        cwd: &Path,
        project_id: Option<&str>,
    ) -> Result<Option<ForgeWriteAuth>> {
        let origin = inspect_origin(cwd).await?;
        if origin.provider != ForgeProvider::Github {
            return Ok(None);
        }
        let resolved = self.resolve_checkout_forge_identity(cwd).await?;
        self.authorize_resolved_github_write(&resolved, project_id)
            .await
            .map(Some)
    }

    /// Enforces GitHub identity when publishing an origin-less project.
    pub(crate) async fn enforce_publish_forge_write(
        &self,
        forge: Forge,
        name: &str,
        project_id: Option<&str>,
    ) -> Result<Option<ForgeWriteAuth>> {
        if forge != Forge::GitHub {
            return Ok(None);
        }
        let rules = self.store.list_forge_identity_rules()?;
        let status = self.live_forge_status(ForgeProvider::Github).await;
        let (available_accounts, has_unavailable_accounts) =
            super::forge_identities::observed_accounts_for_host(
                &status,
                ForgeProvider::Github,
                "github.com",
            );
        let repo = if name.contains('/') {
            name.to_ascii_lowercase()
        } else {
            format!("_/{}", name.to_ascii_lowercase())
        };
        let resolved = resolve_forge_identity(&ResolveForgeIdentityInput {
            provider: ForgeProvider::Github,
            host: "github.com",
            repository: &repo,
            current_origin_id: None,
            transport_supported: true,
            rules: &rules,
            available_accounts: &available_accounts,
            has_unavailable_accounts,
        });
        self.authorize_resolved_github_write(&resolved, project_id)
            .await
            .map(Some)
    }

    async fn authorize_resolved_github_write(
        &self,
        resolved: &ResolvedForgeIdentity,
        project_id: Option<&str>,
    ) -> Result<ForgeWriteAuth> {
        let invalidate = |actor: &str| {
            if let Some(pid) = project_id {
                let _ = self.invalidate_pending_forge_approvals(Some(pid), actor);
            }
        };
        match resolved.status {
            ForgeIdentityStatus::Ready => {
                let Some(account) = resolved.account.clone() else {
                    return Err(CoreError::PolicyDenied(
                        "No resolved GitHub account is available for this repository.".into(),
                    ));
                };
                match resolve_github_token(&resolved.host, &account).await {
                    Ok(token) => Ok(ForgeWriteAuth {
                        provider: ForgeProvider::Github,
                        host: resolved.host.clone(),
                        repository: resolved.repository.clone(),
                        account,
                        token,
                    }),
                    Err(error) => {
                        invalidate("system:forge_identity_invalidated");
                        Err(error)
                    }
                }
            }
            ForgeIdentityStatus::RemoteChanged => {
                invalidate("system:forge_identity_remote_changed");
                Err(CoreError::SettingsConflict)
            }
            ForgeIdentityStatus::AccountUnavailable => {
                invalidate("system:forge_identity_unavailable");
                Err(CoreError::PolicyDenied(
                    resolved.problem.clone().unwrap_or_else(|| {
                        format!("GitHub account for {} is unavailable.", resolved.repository)
                    }),
                ))
            }
            ForgeIdentityStatus::MissingMapping | ForgeIdentityStatus::UnsupportedTransport => Err(
                CoreError::PolicyDenied(resolved.problem.clone().unwrap_or_else(|| {
                    format!(
                        "Choose a valid GitHub account for {} before writing.",
                        resolved.repository
                    )
                })),
            ),
        }
    }
}

#[cfg(test)]
#[path = "forge_enforcement_tests.rs"]
pub(super) mod tests;
