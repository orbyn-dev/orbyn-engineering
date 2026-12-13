//! Which forge CLIs are installed and signed in, and publishing a project through one.

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::{self, ALL_FORGES, Forge};
use crate::source_control::git::git;
use orbyn_contracts::{ForgeStatus, PublishProject};
use std::path::Path;

/// Whether a host id is not in the person's turned-off list.
fn host_enabled(disabled: &[String], id: &str) -> bool {
    !disabled.iter().any(|host| host.as_str() == id)
}

/// Refuses work through a host the person turned off.
pub(crate) fn ensure_host_enabled_for(disabled: &[String], forge: Forge) -> Result<()> {
    if !host_enabled(disabled, forge.id()) {
        return Err(CoreError::Invalid(format!(
            "{} is turned off in Settings > Source control.",
            forge.name()
        )));
    }
    Ok(())
}

impl Core {
    /// The hosts turned off for this computer, as the global setting holds them.
    pub(crate) fn disabled_source_control_hosts(&self) -> Result<Vec<String>> {
        Ok(self
            .preference("disabled_source_control_hosts", None)?
            .as_array()
            .map(|hosts| {
                hosts
                    .iter()
                    .filter_map(|host| host.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Refuses forge work when the person turned this host off in Settings.
    pub(crate) fn ensure_host_enabled(&self, forge: Forge) -> Result<()> {
        ensure_host_enabled_for(&self.disabled_source_control_hosts()?, forge)
    }

    /// Creates the remote and pushes, through the origin-less project's chosen forge.
    pub async fn publish_project(
        &self,
        project_id: &str,
        request: &PublishProject,
        actor: &str,
    ) -> Result<()> {
        let project = self.store.project(project_id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let cwd = Path::new(&project.path);
        if git(cwd, &["remote", "get-url", "origin"]).await.is_ok() {
            return Err(CoreError::Invalid(
                "This project already has a remote.".into(),
            ));
        }
        let name = request.name.as_deref().unwrap_or(&project.name);
        if name.starts_with('-') {
            return Err(CoreError::Invalid(
                "That is not a valid repository name.".into(),
            ));
        }
        let forge = match request.forge.as_deref() {
            None | Some("github") => Forge::GitHub,
            Some("gitlab") => Forge::GitLab,
            Some("azure") => Forge::Azure,
            Some("forgejo") => Forge::Forgejo,
            Some(_) => {
                return Err(CoreError::Unsupported(
                    "Choose GitHub, GitLab, Azure DevOps or Forgejo to publish.".into(),
                ));
            }
        };
        self.ensure_host_enabled(forge)?;
        self.scm_audit(actor, "git.publish", name, None)?;
        match forge {
            Forge::Azure | Forge::Forgejo => {
                forge::publish::create_and_push(forge, cwd, name, request).await
            }
            _ => forge::publish(forge, cwd, name, request.private).await,
        }
    }

    /// Every forge and what its CLI says about itself. The last answer is served at once
    /// and read again in the background after a minute. A sign-in happens in the CLI,
    /// outside this service, so `rescan` asks the CLIs again and waits; that also finds
    /// one installed a moment ago.
    pub async fn forges(&self, rescan: bool) -> Vec<ForgeStatus> {
        if rescan {
            // A rescan is how a switch of forge account is picked up, and nothing read
            // through the old one still holds.
            self.scm_reads.everything_changed();
        }
        let read = || async {
            let reads: Vec<_> = ALL_FORGES.into_iter().map(forge::forge_status).collect();
            Ok(futures_util::future::join_all(reads).await)
        };
        let mut forges = self
            .scm_reads
            .forges
            .get(&crate::util::swr::key(&["forges"]), "forges", rescan, read)
            .await
            .unwrap_or_default();
        let disabled = self.disabled_source_control_hosts().unwrap_or_default();
        for status in &mut forges {
            status.enabled = host_enabled(&disabled, &status.id);
        }
        forges
    }
}
