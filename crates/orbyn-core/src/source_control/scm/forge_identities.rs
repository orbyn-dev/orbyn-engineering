//! Machine-local forge identity rules and project repository identity resolution.

use std::path::Path;

use orbyn_contracts::{
    ForgeIdentityRule, ForgeIdentityScope, ForgeProvider, ForgeStatus, ResolvedForgeIdentity,
    SetProjectForgeIdentity, UpsertForgeIdentityRule,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::identity::{
    ResolveForgeIdentityInput, inspect_origin, provider_to_forge, resolve_forge_identity,
};

#[cfg(any(test, feature = "test-support"))]
fn forge_status_id(provider: ForgeProvider) -> &'static str {
    match provider {
        ForgeProvider::Github => "github",
        ForgeProvider::Gitlab => "gitlab",
        ForgeProvider::AzureDevops => "azure",
        ForgeProvider::Forgejo => "forgejo",
    }
}

/// Returns `(available_accounts, has_unavailable_accounts)` for `host`.
/// For GitHub, never falls back from empty `host_accounts` to flat `accounts`.
pub(super) fn observed_accounts_for_host(
    status: &ForgeStatus,
    provider: ForgeProvider,
    host: &str,
) -> (Vec<String>, bool) {
    let mut available = Vec::new();
    let mut has_unavailable = false;
    for entry in &status.host_accounts {
        if entry.host.eq_ignore_ascii_case(host) {
            if entry.available {
                available.push(entry.account.clone());
            } else {
                has_unavailable = true;
            }
        }
    }
    if provider == ForgeProvider::Github {
        return (available, has_unavailable);
    }
    if !available.is_empty() || has_unavailable {
        return (available, has_unavailable);
    }
    if status.host_accounts.is_empty() {
        return (status.accounts.clone(), false);
    }
    (Vec::new(), false)
}

impl Core {
    /// Lists all machine-local forge identity rules.
    pub fn list_forge_identity_rules(&self) -> Result<Vec<ForgeIdentityRule>> {
        self.store.list_forge_identity_rules()
    }

    /// Creates or updates a machine-local forge identity rule.
    pub fn upsert_forge_identity_rule(
        &self,
        request: &UpsertForgeIdentityRule,
        actor: &str,
    ) -> Result<ForgeIdentityRule> {
        let rule = self.store.upsert_forge_identity_rule(request)?;
        let target = format!("{}:{}", rule.host, rule.target);
        self.scm_audit(actor, "forge_identity.upsert", &target, None)?;
        self.invalidate_pending_forge_approvals(None, "system:forge_identity_changed")?;
        Ok(rule)
    }

    /// Deletes a machine-local forge identity rule by id.
    pub fn delete_forge_identity_rule(&self, id: &str, actor: &str) -> Result<()> {
        let id = id.trim();
        if id.is_empty() {
            return Err(CoreError::Invalid("Rule id is required.".into()));
        }
        if !self.store.delete_forge_identity_rule(id)? {
            return Err(CoreError::NotFound("Forge identity rule not found.".into()));
        }
        self.scm_audit(actor, "forge_identity.delete", id, None)?;
        self.invalidate_pending_forge_approvals(None, "system:forge_identity_changed")?;
        Ok(())
    }

    pub(super) async fn live_forge_status(&self, provider: ForgeProvider) -> ForgeStatus {
        #[cfg(any(test, feature = "test-support"))]
        {
            let key = crate::util::swr::key(&["forges"]);
            if let Some(seeded) = self.scm_reads.forges.peek(&key)
                && let Some(found) = seeded
                    .into_iter()
                    .find(|status| status.id == forge_status_id(provider))
            {
                return found;
            }
        }
        crate::source_control::forge::forge_status(provider_to_forge(provider)).await
    }

    /// Resolves the forge identity for a checkout directory using live CLI status.
    pub(crate) async fn resolve_checkout_forge_identity(
        &self,
        cwd: &Path,
    ) -> Result<ResolvedForgeIdentity> {
        let origin = inspect_origin(cwd).await?;
        let rules = self.store.list_forge_identity_rules()?;
        let status = self.live_forge_status(origin.provider).await;
        let (available_accounts, has_unavailable_accounts) =
            observed_accounts_for_host(&status, origin.provider, &origin.host);
        Ok(resolve_forge_identity(&ResolveForgeIdentityInput {
            provider: origin.provider,
            host: &origin.host,
            repository: &origin.repository,
            current_origin_id: Some(&origin.origin_id),
            transport_supported: origin.transport_supported,
            rules: &rules,
            available_accounts: &available_accounts,
            has_unavailable_accounts,
        }))
    }

    /// Resolves the forge identity for the selected repository of `project_id` using live CLI status.
    pub async fn project_forge_identity(&self, project_id: &str) -> Result<ResolvedForgeIdentity> {
        let project = self.repo_project(project_id)?;
        self.resolve_checkout_forge_identity(Path::new(&project.path))
            .await
    }

    /// Sets or clears the repository-scoped forge identity override for the selected repository
    /// of `project_id`. Rejects blank or stale `origin_id`.
    pub async fn set_project_forge_identity(
        &self,
        project_id: &str,
        request: &SetProjectForgeIdentity,
        actor: &str,
    ) -> Result<ResolvedForgeIdentity> {
        let project = self.repo_project(project_id)?;
        let cwd = Path::new(&project.path);
        let origin = inspect_origin(cwd).await?;
        if let Some(raw_origin) = request.origin_id.as_deref() {
            let trimmed = raw_origin.trim();
            if trimmed.is_empty() {
                return Err(CoreError::Invalid("origin_id cannot be blank.".into()));
            }
            if trimmed != origin.origin_id {
                return Err(CoreError::SettingsConflict);
            }
        }
        let account = request
            .account
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());

        if account.is_some() && !origin.transport_supported {
            return Err(CoreError::Invalid(
                "This repository's remote transport is not supported for scoped forge identities."
                    .into(),
            ));
        }

        // Re-check origin immediately before writing to avoid writing against a moved remote.
        let prewrite_origin = inspect_origin(cwd).await?;
        if prewrite_origin.origin_id != origin.origin_id {
            return Err(CoreError::SettingsConflict);
        }

        let audit_target = format!("{}:{}", origin.host, origin.repository);
        if let Some(account) = account {
            self.store
                .upsert_forge_identity_rule(&UpsertForgeIdentityRule {
                    provider: origin.provider,
                    host: origin.host.clone(),
                    scope: ForgeIdentityScope::Repository,
                    target: origin.repository.clone(),
                    account: account.to_owned(),
                    origin_id: Some(origin.origin_id.clone()),
                })?;
            self.scm_audit(actor, "forge_identity.project_set", &audit_target, None)?;
        } else {
            if !origin.host.is_empty() && !origin.repository.is_empty() {
                self.store.delete_forge_identity_rule_by_key(
                    origin.provider,
                    &origin.host,
                    ForgeIdentityScope::Repository,
                    &origin.repository,
                )?;
            }
            self.scm_audit(actor, "forge_identity.project_clear", &audit_target, None)?;
        }

        self.invalidate_pending_forge_approvals(Some(project_id), "system:forge_identity_changed")?;
        self.project_forge_identity(project_id).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_forges_for_test(&self, forges: Vec<ForgeStatus>) {
        let key = crate::util::swr::key(&["forges"]);
        self.scm_reads.forges.put(&key, forges);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{ForgeHostAccount, ForgeIdentityStatus};
    use std::process::Command;

    fn git_init_with_origin(dir: &Path, remote_url: &str) {
        let status = Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(status.success());
        let status = Command::new("git")
            .args(["remote", "add", "origin", remote_url])
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(status.success());
    }

    fn seed_synthetic_github_status(
        core: &Core,
        accounts: Vec<String>,
        host_accounts: Vec<ForgeHostAccount>,
    ) {
        let status = ForgeStatus {
            id: "github".into(),
            name: "GitHub".into(),
            program: Some("gh".into()),
            installed: true,
            version: Some("gh version 2.60.0".into()),
            signed_in: host_accounts.iter().any(|a| a.available),
            enabled: true,
            accounts,
            host_accounts,
            viewer: None,
            problem: None,
        };
        core.seed_forges_for_test(vec![status]);
    }

    fn setup_project(dir: &Path, remote_url: &str) -> (Core, String) {
        let repo_dir = dir.join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        git_init_with_origin(&repo_dir, remote_url);
        let mut config = crate::app::CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: repo_dir.to_str().unwrap(),
                name: "demo-app",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "tester").unwrap();
        (core, project.id)
    }

    use super::super::forge_enforcement::tests::acct;

    #[tokio::test]
    async fn project_forge_identity_set_clear_and_rejects_blank_or_stale_origin_id() {
        let dir = crate::testing::TempDir::new();
        let (core, project_id) =
            setup_project(dir.path(), "https://github.com/orbyn-dev/demo-app.git");

        seed_synthetic_github_status(
            &core,
            vec!["alice-work".into(), "alice-oss".into()],
            vec![
                acct("github.com", "alice-work", true, true),
                acct("github.com", "alice-oss", false, true),
            ],
        );

        let initial = core.project_forge_identity(&project_id).await.unwrap();
        assert_eq!(initial.status, ForgeIdentityStatus::MissingMapping);
        assert_eq!(initial.host, "github.com");
        assert_eq!(initial.repository, "orbyn-dev/demo-app");
        let origin_id = initial.origin_id.clone().unwrap();

        let blank_err = core
            .set_project_forge_identity(
                &project_id,
                &SetProjectForgeIdentity {
                    account: Some("alice-work".into()),
                    origin_id: Some("   ".into()),
                },
                "tester",
            )
            .await
            .unwrap_err();
        assert!(matches!(blank_err, CoreError::Invalid(_)));

        let err = core
            .set_project_forge_identity(
                &project_id,
                &SetProjectForgeIdentity {
                    account: Some("alice-work".into()),
                    origin_id: Some("stale-origin".into()),
                },
                "tester",
            )
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::SettingsConflict));

        let pinned = core
            .set_project_forge_identity(
                &project_id,
                &SetProjectForgeIdentity {
                    account: Some("alice-work".into()),
                    origin_id: Some(origin_id.clone()),
                },
                "tester",
            )
            .await
            .unwrap();
        assert_eq!(pinned.status, ForgeIdentityStatus::Ready);
        assert_eq!(pinned.account.as_deref(), Some("alice-work"));
        assert_eq!(pinned.rule_scope, Some(ForgeIdentityScope::Repository));

        let cleared = core
            .set_project_forge_identity(
                &project_id,
                &SetProjectForgeIdentity {
                    account: None,
                    origin_id: Some(origin_id),
                },
                "tester",
            )
            .await
            .unwrap();
        assert_eq!(cleared.status, ForgeIdentityStatus::MissingMapping);
        assert_eq!(cleared.account, None);
    }

    #[tokio::test]
    async fn github_failed_and_cross_host_logins_fail_closed_without_flat_fallback() {
        let dir = crate::testing::TempDir::new();
        let (core, project_id) =
            setup_project(dir.path(), "https://github.com/orbyn-dev/demo-app.git");

        for (flat, host_accts, expected) in [
            (
                vec!["stale-flat".into()],
                vec![],
                ForgeIdentityStatus::AccountUnavailable,
            ),
            (
                vec![],
                vec![acct("github.com", "alice-expired", false, false)],
                ForgeIdentityStatus::AccountUnavailable,
            ),
            (
                vec!["alice-work".into()],
                vec![
                    acct("github.com", "alice-work", true, true),
                    acct("github.com", "alice-expired", false, false),
                ],
                ForgeIdentityStatus::MissingMapping,
            ),
            (
                vec!["corp-user".into()],
                vec![acct("ghe.corp.example", "corp-user", true, true)],
                ForgeIdentityStatus::AccountUnavailable,
            ),
        ] {
            seed_synthetic_github_status(&core, flat, host_accts);
            let res = core.project_forge_identity(&project_id).await.unwrap();
            assert_eq!(res.status, expected);
            assert_eq!(res.account, None);
        }
    }

    #[tokio::test]
    async fn clearing_stale_override_succeeds_after_remote_transport_becomes_unsupported() {
        let dir = crate::testing::TempDir::new();
        let (core, project_id) =
            setup_project(dir.path(), "https://github.com/orbyn-dev/demo-app.git");
        let repo_dir = dir.path().join("repo");

        seed_synthetic_github_status(
            &core,
            vec!["alice-work".into()],
            vec![acct("github.com", "alice-work", true, true)],
        );

        let initial = core.project_forge_identity(&project_id).await.unwrap();
        let pinned = core
            .set_project_forge_identity(
                &project_id,
                &SetProjectForgeIdentity {
                    account: Some("alice-work".into()),
                    origin_id: initial.origin_id.clone(),
                },
                "tester",
            )
            .await
            .unwrap();
        assert_eq!(pinned.rule_scope, Some(ForgeIdentityScope::Repository));
        assert_eq!(core.list_forge_identity_rules().unwrap().len(), 1);

        // Switch origin to an unsupported HTTP transport.
        let status = Command::new("git")
            .args([
                "remote",
                "set-url",
                "origin",
                "http://github.com/orbyn-dev/demo-app.git",
            ])
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success());

        let unsupported = core.project_forge_identity(&project_id).await.unwrap();
        assert_eq!(
            unsupported.status,
            ForgeIdentityStatus::UnsupportedTransport
        );

        // Setting a new override still fails on unsupported transport.
        let set_err = core
            .set_project_forge_identity(
                &project_id,
                &SetProjectForgeIdentity {
                    account: Some("alice-work".into()),
                    origin_id: unsupported.origin_id.clone(),
                },
                "tester",
            )
            .await
            .unwrap_err();
        assert!(matches!(set_err, CoreError::Invalid(_)));

        // Clearing the stale override succeeds and deletes the stored rule.
        let cleared = core
            .set_project_forge_identity(
                &project_id,
                &SetProjectForgeIdentity {
                    account: None,
                    origin_id: unsupported.origin_id.clone(),
                },
                "tester",
            )
            .await
            .unwrap();
        assert_eq!(cleared.status, ForgeIdentityStatus::UnsupportedTransport);
        assert!(core.list_forge_identity_rules().unwrap().is_empty());
    }

    #[tokio::test]
    async fn bitbucket_and_originless_repos_report_unsupported() {
        let dir = crate::testing::TempDir::new();
        let (bb_core, bb_project) =
            setup_project(dir.path(), "https://bitbucket.org/orbyn-dev/demo-app.git");
        let bb_err = bb_core
            .project_forge_identity(&bb_project)
            .await
            .unwrap_err();
        assert!(matches!(bb_err, CoreError::Unsupported(_)));

        let local_dir = crate::testing::TempDir::new();
        let repo_dir = local_dir.path().join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let status = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .unwrap();
        assert!(status.success());
        let mut config =
            crate::app::CoreConfig::new(local_dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: repo_dir.to_str().unwrap(),
                name: "local-only",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "tester").unwrap();

        let missing_origin_err = core.project_forge_identity(&project.id).await.unwrap_err();
        assert!(matches!(missing_origin_err, CoreError::Unsupported(_)));
    }

    #[test]
    fn forge_identity_rule_mutations_propagate_approval_invalidation_errors() {
        let dir = crate::testing::TempDir::new();
        let mut config =
            crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let req = UpsertForgeIdentityRule {
            provider: ForgeProvider::Github,
            host: "github.com".into(),
            scope: ForgeIdentityScope::HostDefault,
            target: "github.com".into(),
            account: "alice".into(),
            origin_id: None,
        };
        let rule = core.upsert_forge_identity_rule(&req, "tester").unwrap();
        core.store
            .writer_for_test()
            .execute_batch("DROP TABLE approvals")
            .unwrap();
        assert!(core.upsert_forge_identity_rule(&req, "tester").is_err());
        assert!(core.delete_forge_identity_rule(&rule.id, "tester").is_err());
    }
}
