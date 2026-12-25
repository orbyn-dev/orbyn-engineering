//! Per-run GitHub CLI and Git credential isolation for concurrent agent subprocesses.
//!
//! Never places raw tokens into child process environment variables or confinement frames:
//! only non-secret path and metadata variables (`GH_CONFIG_DIR`, `GIT_CONFIG_GLOBAL`,
//! `GH_PROMPT_DISABLED`, `ORBYN_FORGE_ACCOUNT`, `ORBYN_FORGE_HOST`) cross process boundaries.

use std::path::Path;

use orbyn_contracts::{ForgeIdentityStatus, ForgeProvider};

use crate::agents::driver::RunForgeIdentity;
use crate::error::{CoreError, Result};
use crate::source_control::forge::auth_context::{
    AMBIENT_GITHUB_ENV_VARS, create_private_dir, git_helper_command, resolve_github_token_blocking,
    write_cred_helper_script, write_private_file,
};
use crate::source_control::forge::identity::{
    ResolveForgeIdentityInput, inspect_origin, resolve_forge_identity,
};
use crate::source_control::forge::{Forge, forge_status};
use crate::store::Store;

/// Removes ambient GitHub credential variables from a child command before applying per-run env.
pub fn strip_ambient_forge_env(command: &mut std::process::Command) {
    for var in AMBIENT_GITHUB_ENV_VARS {
        command.env_remove(var);
    }
}

/// Resolves a checkout's GitHub forge identity for a `RunSpec` (`None` for non-GitHub checkouts).
pub async fn resolve_run_forge_identity(
    store: &Store,
    checkout: &Path,
) -> Option<RunForgeIdentity> {
    let origin = inspect_origin(checkout).await.ok()?;
    if origin.provider != ForgeProvider::Github {
        return None;
    }
    let Ok(rules) = store.list_forge_identity_rules() else {
        return Some(RunForgeIdentity {
            host: origin.host,
            repository: origin.repository,
            account: None,
            rule_label: "identity store unavailable".into(),
            origin_id: Some(origin.origin_id),
            status: ForgeIdentityStatus::AccountUnavailable,
        });
    };
    let status = forge_status(Forge::GitHub).await;
    let (mut available, mut has_unavailable) = (Vec::new(), false);
    for entry in &status.host_accounts {
        if entry.host.eq_ignore_ascii_case(&origin.host) {
            if entry.available {
                available.push(entry.account.clone());
            } else {
                has_unavailable = true;
            }
        }
    }
    let resolved = resolve_forge_identity(&ResolveForgeIdentityInput {
        provider: ForgeProvider::Github,
        host: &origin.host,
        repository: &origin.repository,
        current_origin_id: Some(&origin.origin_id),
        transport_supported: origin.transport_supported,
        rules: &rules,
        available_accounts: &available,
        has_unavailable_accounts: has_unavailable,
    });
    Some(RunForgeIdentity {
        host: resolved.host,
        repository: resolved.repository,
        account: resolved.account,
        rule_label: resolved.rule_label,
        origin_id: resolved.origin_id,
        status: resolved.status,
    })
}

/// Materializes isolated per-run `GH_CONFIG_DIR` and `GIT_CONFIG_GLOBAL` inside `run_dir`
/// and returns ONLY non-secret environment variables safe for confinement frames.
/// Fails closed if the per-run isolation directories or config files cannot be written.
pub fn prepare_run_forge_env(
    run_dir: &Path,
    identity: Option<&RunForgeIdentity>,
) -> Result<Vec<(String, String)>> {
    let Some(identity) = identity else {
        return Ok(Vec::new());
    };
    let (gh_dir, git_dir) = (run_dir.join("forge-gh"), run_dir.join("forge-git"));
    create_private_dir(&gh_dir).map_err(|e| {
        CoreError::EngineUnavailable(format!("Could not isolate per-run GitHub config: {e}"))
    })?;
    create_private_dir(&git_dir).map_err(|e| {
        CoreError::EngineUnavailable(format!("Could not isolate per-run Git config: {e}"))
    })?;
    let gitconfig = git_dir.join("gitconfig");
    let mut env = vec![
        (
            "GH_CONFIG_DIR".into(),
            gh_dir.to_string_lossy().into_owned(),
        ),
        (
            "GIT_CONFIG_GLOBAL".into(),
            gitconfig.to_string_lossy().into_owned(),
        ),
        ("GH_PROMPT_DISABLED".into(), "1".into()),
    ];

    if identity.status == ForgeIdentityStatus::Ready
        && let Some(account) = identity.account.as_deref().filter(|a| !a.is_empty())
        && let Ok(token) = resolve_github_token_blocking(&identity.host, account)
    {
        let q_token = serde_json::to_string(token.expose()).map_err(|e| {
            CoreError::EngineUnavailable(format!("Could not serialize forge token: {e}"))
        })?;
        let q_account = serde_json::to_string(account).map_err(|e| {
            CoreError::EngineUnavailable(format!("Could not serialize forge account: {e}"))
        })?;
        let hosts_yml = format!(
            "{}:\n    oauth_token: {q_token}\n    user: {q_account}\n    git_protocol: https\n",
            identity.host,
        );
        let token_file = git_dir.join("token");
        write_private_file(&gh_dir.join("hosts.yml"), hosts_yml.as_bytes())?;
        write_private_file(&token_file, token.expose().as_bytes())?;
        let helper = write_cred_helper_script(&git_dir, &token_file)?;
        let helper_cfg = git_helper_command(&helper);
        let gitcfg = format!(
            "[credential]\n\thelper =\n[credential \"https://{}\"]\n\thelper = {helper_cfg}\n",
            identity.host,
        );
        write_private_file(&gitconfig, gitcfg.as_bytes())?;
        env.push(("ORBYN_FORGE_ACCOUNT".into(), account.to_owned()));
        env.push(("ORBYN_FORGE_HOST".into(), identity.host.clone()));
        return Ok(env);
    }

    // Blocked / unmapped / revoked: empty GH_CONFIG_DIR and cleared git credential helper.
    let _ = std::fs::remove_file(gh_dir.join("hosts.yml"));
    write_private_file(&gitconfig, b"[credential]\n\thelper =\n")?;
    Ok(env)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_contracts::ForgeIdentityStatus;
    use orbyn_scm::forge::auth_context::with_sync_token_resolver;

    use super::*;

    #[test]
    fn ready_identity_writes_private_run_dir_config_and_returns_zero_secret_env_vars() {
        let dir = crate::testing::TempDir::new();
        let secret = "gho_synth_red_111111111111";
        let id = RunForgeIdentity {
            host: "github.com".into(),
            repository: "org-a/repo-1".into(),
            account: Some("acct-red".into()),
            rule_label: "repository rule".into(),
            origin_id: Some("origin-1".into()),
            status: ForgeIdentityStatus::Ready,
        };
        let resolver = Arc::new(|host: &str, account: &str| {
            assert_eq!((host, account), ("github.com", "acct-red"));
            Ok(secret.to_owned())
        });
        let env = with_sync_token_resolver(resolver, || {
            prepare_run_forge_env(dir.path(), Some(&id)).unwrap()
        });
        for (k, v) in &env {
            assert!(!k.to_ascii_uppercase().contains("TOKEN"), "key {k}");
            assert!(!v.contains(secret), "secret leaked in {k}");
        }
        assert!(
            env.iter()
                .any(|(k, v)| k == "ORBYN_FORGE_ACCOUNT" && v == "acct-red")
        );
        assert!(
            env.iter()
                .any(|(k, v)| k == "ORBYN_FORGE_HOST" && v == "github.com")
        );
        assert!(
            std::fs::read_to_string(dir.path().join("forge-gh/hosts.yml"))
                .unwrap()
                .contains(secret)
        );
        let gitcfg = std::fs::read_to_string(dir.path().join("forge-git/gitconfig")).unwrap();
        assert!(gitcfg.contains("[credential \"https://github.com\"]") && !gitcfg.contains(secret));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(dir.path().join("forge-gh"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(dir.path().join("forge-git/token"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let gh_dir = dir.path().join("forge-gh");
        drop(dir);
        assert!(!gh_dir.exists());
    }

    #[test]
    fn blocked_or_unmapped_identity_isolates_to_empty_unauthenticated_dir() {
        for status in [
            ForgeIdentityStatus::MissingMapping,
            ForgeIdentityStatus::AccountUnavailable,
            ForgeIdentityStatus::RemoteChanged,
        ] {
            let dir = crate::testing::TempDir::new();
            let id = RunForgeIdentity {
                host: "github.com".into(),
                repository: "org-a/repo-1".into(),
                account: None,
                rule_label: "unmapped".into(),
                origin_id: None,
                status,
            };
            let env = prepare_run_forge_env(dir.path(), Some(&id)).unwrap();
            assert!(env.iter().any(|(k, _)| k == "GH_CONFIG_DIR"));
            assert!(env.iter().any(|(k, _)| k == "GIT_CONFIG_GLOBAL"));
            assert!(!env.iter().any(|(k, _)| k == "ORBYN_FORGE_ACCOUNT"));
            assert!(!dir.path().join("forge-gh/hosts.yml").exists());
            assert!(
                std::fs::read_to_string(dir.path().join("forge-git/gitconfig"))
                    .unwrap()
                    .contains("helper =")
            );
        }
    }

    #[test]
    fn fails_closed_when_isolation_dir_cannot_be_created() {
        let dir = crate::testing::TempDir::new();
        let blocker = dir.path().join("not-a-dir");
        std::fs::write(&blocker, b"file").unwrap();
        let id = RunForgeIdentity {
            host: "github.com".into(),
            repository: "org-a/repo-1".into(),
            account: Some("acct-red".into()),
            rule_label: "repository rule".into(),
            origin_id: Some("origin-1".into()),
            status: ForgeIdentityStatus::Ready,
        };
        assert!(prepare_run_forge_env(&blocker, Some(&id)).is_err());
    }
}
