//! A repository check is explicit. Discovery alone must not send a request to a
//! guessed GitHub Enterprise host or imply that a signed-in account can push.
use super::{Forge, azure, custom_host_candidate, forgejo, process};
use crate::error::{CoreError, Result};
use crate::source_control::git::{git, git_raw, text};
use crate::util::{json::field, sha256_hex};
use orbyn_contracts::{RepositoryForgeAccess, SetRepositoryForge};
use std::path::Path;

#[cfg(test)]
mod tests;

const LOGIN: &str = "Sign in to this Forgejo instance with gt auth login.";
const AUTO: &str = "If this repository uses Forgejo, choose Forgejo for this origin.";

fn config_error() -> CoreError {
    CoreError::Git("Could not read or save this repository’s source control host.".into())
}

async fn origin(cwd: &Path) -> Result<String> {
    let raw = git(cwd, &["remote", "get-url", "origin"])
        .await
        .map_err(|_| CoreError::Invalid("This repository needs an origin remote.".into()))?;
    let remote = text(&raw);
    if remote.is_empty() || remote.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "Check this repository’s origin URL.".into(),
        ));
    }
    Ok(remote)
}

fn key(remote: &str) -> String {
    format!("orbyn.forgejo-{}", sha256_hex(remote.as_bytes()))
}

/// Never accept an override from a global setting or a config include.
/// A changed origin cannot inherit another repository's routing decision.
pub(super) async fn mapped(cwd: &Path, remote: &str) -> Result<bool> {
    let result = git_raw(
        cwd,
        &[
            "config",
            "--local",
            "--no-includes",
            "--get-all",
            &key(remote),
        ],
    )
    .await
    .map_err(|_| config_error())?;
    match result.status.code() {
        Some(1) if result.stderr.is_empty() => Ok(false),
        Some(0) if text(&result.stdout) == "true" => Ok(true),
        _ => Err(config_error()),
    }
}

/// Only known Forgejo hosts can use tea. A gt account can disappear
/// between custom-host classification and dispatch.
pub(super) async fn allow_legacy(cwd: &Path) -> Result<()> {
    let remote = origin(cwd).await?;
    if Forge::of_remote(&remote) == Forge::GitHub && custom_host_candidate(&remote) {
        return Err(CoreError::Unsupported(LOGIN.into()));
    }
    Ok(())
}

struct Origin {
    remote: String,
    detected: Forge,
    host: String,
    repository: String,
    can_map: bool,
}

impl Origin {
    async fn read(cwd: &Path) -> Result<Self> {
        let remote = origin(cwd).await?;
        let detected = Forge::of_remote(&remote);
        let (host, repository) = if detected == Forge::Azure {
            let (host, project, name) = azure::origin(&remote)
                .ok_or_else(|| CoreError::Invalid("Use an Azure DevOps Services origin.".into()))?;
            (host, format!("{project}/{name}"))
        } else {
            forgejo::origin(&remote).map_err(|_| {
                CoreError::Invalid("Use an HTTPS or SSH origin without credentials.".into())
            })?
        };
        let can_map = detected == Forge::GitHub && custom_host_candidate(&remote);
        Ok(Self {
            remote,
            detected,
            host,
            repository,
            can_map,
        })
    }
}

pub(crate) async fn save(cwd: &Path, request: &SetRepositoryForge) -> Result<()> {
    let target = Origin::read(cwd).await?;
    if request.origin_id != sha256_hex(target.remote.as_bytes()) {
        return Err(CoreError::SettingsConflict);
    }
    if !target.can_map {
        return Err(CoreError::Invalid(
            "Only a custom host can be mapped to Forgejo.".into(),
        ));
    }
    let key = key(&target.remote);
    let args: &[&str] = match request.mapping.as_str() {
        "forgejo" => &["--replace-all", &key, "true"],
        "auto" => &["--unset-all", &key],
        _ => {
            return Err(CoreError::Invalid(
                "Choose automatic detection or Forgejo.".into(),
            ));
        }
    };
    let mut command = vec!["config", "--local", "--no-includes"];
    command.extend_from_slice(args);
    let out = git_raw(cwd, &command).await.map_err(|_| config_error())?;
    // git config --unset-all returns 5 for a key that is already absent.
    if out.status.success() || (request.mapping == "auto" && out.status.code() == Some(5)) {
        Ok(())
    } else {
        Err(config_error())
    }
}

async fn check_gt(repo: &forgejo::Repository<'_>) -> Result<()> {
    let user = repo.request("GET", "user", None).await?;
    let user: serde_json::Value = serde_json::from_str(&user).map_err(|_| config_error())?;
    if !field(&user, "login").eq_ignore_ascii_case(repo.user()) {
        return Err(CoreError::Unsupported(LOGIN.into()));
    }
    let info = repo.get("").await?;
    let expected = format!("{}/{}", repo.base(), repo.repo());
    if !field(&info, "full_name").eq_ignore_ascii_case(repo.repo())
        || !field(&info, "html_url").eq_ignore_ascii_case(&expected)
        || info["id"].as_u64().is_none_or(|id| id == 0)
        || info["permissions"]["pull"] == false
    {
        return Err(CoreError::Invalid(
            "Check the repository and account.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn inspect(
    cwd: &Path,
    disabled: &[String],
    expected_origin: Option<&str>,
) -> Result<RepositoryForgeAccess> {
    let target = Origin::read(cwd).await?;
    let origin_id = sha256_hex(target.remote.as_bytes());
    // A save authorizes a readback only through the origin the person checked.
    // Reject a changed remote before invoking any account or provider CLI.
    if expected_origin.is_some_and(|expected| expected != origin_id) {
        return Err(CoreError::SettingsConflict);
    }
    let pinned = target.can_map && mapped(cwd, &target.remote).await?;
    let forge = if pinned {
        Forge::Forgejo
    } else {
        target.detected
    };
    let mut access = RepositoryForgeAccess {
        forge: forge.id().into(),
        host: target.host,
        repository: target.repository,
        account: None,
        readable: false,
        problem: None,
        mapping: if pinned { "forgejo" } else { "auto" }.into(),
        can_map: target.can_map,
        origin_id,
    };
    let provider = if target.can_map {
        Forge::Forgejo
    } else {
        forge
    };
    let message = if disabled.iter().any(|id| id == provider.id()) {
        Some(format!(
            "{} is turned off in Settings > Source control.",
            provider.name()
        ))
    } else if provider == Forge::Azure {
        match azure::Target::resolve_remote(cwd, &target.remote).await {
            Ok(repo) => {
                access.account = azure::viewer_for(cwd, &repo).await;
                None
            }
            Err(_) => Some(
                "Check the Azure DevOps extension, organization login and repository permissions."
                    .into(),
            ),
        }
    } else if provider == Forge::Forgejo {
        let repo = if process::gt_ready(cwd).await {
            forgejo::Repository::from_url(cwd, &target.remote)
                .await
                .ok()
        } else {
            None
        };
        if let Some(repo) = repo {
            access.forge = provider.id().into();
            if check_gt(&repo).await.is_ok() {
                access.account = Some(repo.user().into());
                None
            } else {
                Some("Check the active gt account and repository permissions.".into())
            }
        } else if target.can_map && !pinned {
            Some(AUTO.into())
        } else {
            Some(LOGIN.into())
        }
    } else {
        Some("Repository checks are available for Azure DevOps and Forgejo.".into())
    };
    if origin(cwd).await? != target.remote {
        return Err(CoreError::SettingsConflict);
    }
    access.readable = message.is_none();
    access.problem = message;
    Ok(access)
}
