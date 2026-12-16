use std::path::Path;
use std::time::Instant;

use futures_util::StreamExt;
use orbyn_contracts::{
    AcpRegistryEntry, CustomEngine, EngineStatus, EngineTier, EngineUpdateProgress, InstallKind,
};
use sha2::{Digest, Sha256};

use super::*;
use crate::agents::engines::Finish;
use crate::agents::engines::outcomes::{Attempt, Ran, hide};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::AuditRecord;
use crate::util::new_id;

impl Core {
    pub(super) async fn registry_agents(&self) -> Result<Vec<Agent>> {
        let url = &self.config.acp_registry_url;
        if !fetchable(url) {
            return Err(CoreError::Invalid(
                "The ACP registry URL is not usable.".into(),
            ));
        }
        let now = Instant::now();
        if let Some(fresh) = REGISTRY_CACHE.get_fresh(url, now) {
            return Ok(fresh);
        }
        match fetch_registry_agents(&self.http, url).await {
            Ok(agents) => {
                REGISTRY_CACHE.put(url, agents.clone(), Instant::now());
                Ok(agents)
            }
            Err(error) => {
                if let Some(stale) = REGISTRY_CACHE.get_stale(url, Instant::now()) {
                    return Ok(stale);
                }
                Err(error)
            }
        }
    }

    /// Agents matching every word of `query`, by name, id or description.
    pub async fn search_acp_registry(&self, query: &str) -> Result<Vec<AcpRegistryEntry>> {
        let engines = self.store.list_custom_engines()?;
        let agents = rank_agents(self.registry_agents().await?, query);
        Ok(agents
            .into_iter()
            .map(|agent| {
                let engine = resolved_registry_engine(&agent.id, &engines, |id| {
                    crate::agents::engines::known::known_engine(id)
                        .is_some_and(crate::agents::engines::known::KnownEngine::is_installed)
                });
                AcpRegistryEntry {
                    installable: installable(&agent).into_iter().map(str::to_owned).collect(),
                    engine,
                    id: agent.id,
                    name: agent.name,
                    version: agent.version,
                    description: agent.description,
                }
            })
            .collect())
    }

    async fn fetch_archive(&self, url: &str, to: &Path, digest: &str) -> Result<()> {
        if !fetchable(url) {
            return Err(CoreError::Unsupported(
                "That agent's archive is not on https.".into(),
            ));
        }
        let failed =
            || CoreError::EngineUnavailable("That agent's archive could not be downloaded.".into());
        let response = self
            .http
            .get(url)
            .timeout(ARCHIVE_TIMEOUT)
            .send()
            .await
            .map_err(|_| failed())?;
        if !response.status().is_success() {
            return Err(failed());
        }
        let mut file = tokio::fs::File::create(to).await?;
        let (mut hasher, mut size) = (Sha256::new(), 0u64);
        let mut chunks = response.bytes_stream();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| failed())?;
            size += chunk.len() as u64;
            if size > MAX_ARCHIVE_BYTES {
                return Err(CoreError::Unsupported(
                    "That agent's archive is too large.".into(),
                ));
            }
            hasher.update(&chunk);
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
        }
        tokio::io::AsyncWriteExt::flush(&mut file).await?;
        if !crate::util::hex(&hasher.finalize()).eq_ignore_ascii_case(digest) {
            return Err(CoreError::Unsupported(
                "That agent's archive does not match its digest, so it was not installed.".into(),
            ));
        }
        Ok(())
    }

    /// Downloads, checks and unpacks into a staging folder, which becomes the install
    /// only once everything passed. Returns the command and its arguments.
    async fn install_binary(&self, agent: &Agent) -> Result<(String, Vec<String>)> {
        let target = binary_target(agent)
            .ok_or_else(|| CoreError::Unsupported("No build for this machine.".into()))?;
        let digest = target.sha256.as_deref().ok_or_else(|| {
            CoreError::Unsupported("That build gives no digest, so it cannot be checked.".into())
        })?;
        let parent = self.config.data_dir.join(AGENTS_DIR).join(&agent.id);
        std::fs::create_dir_all(&parent)?;
        let staging = parent.join(format!(".staging-{}", new_id()));
        std::fs::create_dir_all(&staging)?;
        let done = self.unpack(target, digest, &staging).await;
        let installed = done.and_then(|()| {
            let final_dir = parent.join(&agent.version);
            if final_dir.exists() {
                std::fs::remove_dir_all(&final_dir)?;
            }
            std::fs::rename(&staging, &final_dir)?;
            let command = command_path(&final_dir, &target.cmd)?;
            make_runnable(&command)?;
            Ok(command.to_string_lossy().into_owned())
        });
        match installed {
            Ok(command) => {
                let receipt = tool_dirs::InstallReceipt {
                    agent_id: agent.id.clone(),
                    version: agent.version.clone(),
                    distribution: "binary".to_owned(),
                    package: None,
                    binary_path: command.clone(),
                };
                tool_dirs::write_receipt(&self.config.data_dir, &receipt)?;
                Ok((command, target.args.clone()))
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(&staging);
                Err(error)
            }
        }
    }

    async fn unpack(&self, target: &BinaryTarget, digest: &str, staging: &Path) -> Result<()> {
        let name = reqwest::Url::parse(&target.archive)
            .ok()
            .and_then(|url| url.path_segments()?.next_back().map(str::to_owned))
            .filter(|name| safe_name(name))
            .unwrap_or_else(|| "agent.bin".to_owned());
        // Outside the staging folder's tree, so `check_tree` sees only what it unpacked.
        let archive = staging.with_extension(format!("{}.download", new_id()));
        let fetched = self.fetch_archive(&target.archive, &archive, digest).await;
        let unpacked = match fetched {
            Ok(()) => extract(&archive, &name, staging).await,
            Err(error) => Err(error),
        };
        let _ = std::fs::remove_file(&archive);
        unpacked?;
        check_tree(staging)?;
        command_path(staging, &target.cmd).map(|_| ())
    }

    /// Makes a registry agent a custom engine. It starts with no credential: an agent
    /// that needs a login says so when run, and that login stays its own.
    pub async fn install_acp_agent(
        &self,
        id: &str,
        distribution: Option<&str>,
        actor: &str,
    ) -> Result<EngineStatus> {
        let agent = self
            .registry_agents()
            .await?
            .into_iter()
            .find(|agent| agent.id == id)
            .ok_or_else(|| CoreError::NotFound("agent".into()))?;
        if let Some(known_id) = built_in_engine_for_registry_agent(&agent.id) {
            let in_custom = self
                .store
                .list_custom_engines()?
                .iter()
                .any(|engine| engine.id == known_id);
            let installed = crate::agents::engines::known::known_engine(known_id)
                .is_some_and(crate::agents::engines::known::KnownEngine::is_installed);
            if in_custom || installed {
                return self.engines.status(known_id).await;
            }
        }
        let usable = installable(&agent);
        let chosen = match distribution {
            Some(wanted) => usable.iter().copied().find(|kind| *kind == wanted),
            None => usable.first().copied(),
        }
        .ok_or_else(|| {
            CoreError::Unsupported("This machine cannot install that agent that way.".into())
        })?;
        let engine = engine_id(&agent.id);
        // One install of an agent at a time, and none while a thread runs on it: a reinstall
        // replaces the folder the run would be using. Both are refusals, not attempts.
        let lock = self.engines.installer_lock(&format!("acp:{}", agent.id));
        let Ok(_one_at_a_time) = lock.try_lock() else {
            return Err(CoreError::EngineBusy(engine));
        };
        if self.store.active_runs_for_engine(&engine)? > 0 {
            return Err(CoreError::EngineBusy(engine));
        }
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "acp.install".into(),
            target: agent.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: serde_json::json!({ "version": agent.version, "distribution": chosen }),
        })?;
        let command = launch_line(&agent, chosen);
        // Anything that went wrong from here on is an attempt that failed, and is kept.
        let attempt = Attempt::begin(&engine, InstallKind::Install, Some(&command), None);
        self.engines.emit(EngineUpdateProgress::Started {
            engine: engine.clone(),
            command: hide(&command),
        });
        // A dropped request still ends the attempt, so nothing is left showing "installing".
        let mut finish = Finish {
            engines: &self.engines,
            id: engine.clone(),
            attempt: Some(attempt),
            sent: false,
        };
        let result = self.install_chosen(agent, chosen, actor).await;
        finish.sent = true;
        if let Some(attempt) = finish.attempt.take() {
            self.engines.keep_outcome(
                &attempt.finish(
                    &Ran::default(),
                    result.as_ref().err(),
                    result
                        .as_ref()
                        .ok()
                        .and_then(|status| status.version.clone()),
                ),
            );
        }
        self.engines.emit(EngineUpdateProgress::Finished {
            engine,
            version: result
                .as_ref()
                .ok()
                .and_then(|status| status.version.clone()),
            error: result
                .as_ref()
                .err()
                .map(|error| hide(&error.public_message())),
        });
        result
    }

    /// Fetches or registers what `chosen` names, and makes it a custom engine.
    async fn install_chosen(
        &self,
        agent: Agent,
        chosen: &str,
        actor: &str,
    ) -> Result<EngineStatus> {
        let (target, args) = match chosen {
            "binary" => self.install_binary(&agent).await?,
            tool => {
                let package = if tool == "npx" {
                    agent.distribution.npx.as_ref()
                } else {
                    agent.distribution.uvx.as_ref()
                }
                .ok_or_else(|| CoreError::Internal("A listed package vanished.".into()))?;
                if !safe_package(&package.package) {
                    return Err(CoreError::Unsupported(
                        "That agent's package name is not usable.".into(),
                    ));
                }
                let isolated = if tool == "npx" {
                    tool_dirs::try_install_npm_pinned(
                        &self.config.data_dir,
                        &agent.id,
                        &agent.version,
                        package,
                    )
                    .await?
                } else {
                    tool_dirs::try_install_uv_pinned(
                        &self.config.data_dir,
                        &agent.id,
                        &agent.version,
                        package,
                    )
                    .await?
                };
                if let Some((bin_path, args, _receipt)) = isolated {
                    (bin_path, args)
                } else {
                    let mut args = if tool == "npx" {
                        vec!["-y".to_owned()]
                    } else {
                        Vec::new()
                    };
                    args.push(package.package.clone());
                    args.extend(package.args.iter().cloned());
                    let receipt = tool_dirs::InstallReceipt {
                        agent_id: agent.id.clone(),
                        version: agent.version.clone(),
                        distribution: tool.to_owned(),
                        package: Some(package.package.clone()),
                        binary_path: tool.to_owned(),
                    };
                    tool_dirs::write_receipt(&self.config.data_dir, &receipt)?;
                    (tool.to_owned(), args)
                }
            }
        };
        if args.len() > MAX_ARGS {
            return Err(CoreError::Unsupported(
                "That agent has too many arguments.".into(),
            ));
        }
        let engine = CustomEngine {
            id: engine_id(&agent.id),
            name: agent.name,
            tier: EngineTier::Acp,
            target,
            args,
        };
        self.store.save_custom_engine(&engine, actor)?;
        updates::clear_cached_update(&engine.id);
        self.engines.invalidate().await;
        self.engines.status(&engine.id).await
    }

    /// Removes the engine and any files it installed. Threads keep their history. Refused
    /// while a thread runs on it; a refusal is not an attempt and is not kept.
    pub async fn remove_acp_agent(&self, id: &str, actor: &str) -> Result<()> {
        if !safe_name(id) {
            return Err(CoreError::NotFound("agent".into()));
        }
        let engine = engine_id(id);
        if !self
            .store
            .list_custom_engines()?
            .iter()
            .any(|known| known.id == engine)
        {
            return Err(CoreError::NotFound("agent".into()));
        }
        self.remove_engine(&engine, actor, || {
            updates::clear_cached_update(&engine);
            let files = self.config.data_dir.join(AGENTS_DIR).join(id);
            match std::fs::remove_dir_all(files) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            }
        })
        .await
    }

    /// Removes a custom engine from Orbyn's list. Its own sign-in and sessions stay with it.
    pub async fn remove_custom_engine(&self, id: &str, actor: &str) -> Result<()> {
        self.remove_engine(id, actor, || Ok(())).await
    }

    /// The one removal: the engine's row goes (refused in the same transaction while a thread
    /// runs on it), then `files`. The attempt is kept whichever way it ended, except a refusal
    /// or an engine that is not there, which are not attempts.
    async fn remove_engine(
        &self,
        engine: &str,
        actor: &str,
        files: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let attempt = Attempt::begin(engine, InstallKind::Remove, None, None);
        let result = async {
            self.store.delete_custom_engine(engine, actor)?;
            self.engines.invalidate().await;
            files()
        }
        .await;
        if !matches!(
            result,
            Err(CoreError::EngineBusy(_) | CoreError::NotFound(_))
        ) {
            self.engines.keep_outcome(&attempt.finish(
                &Ran::default(),
                result.as_ref().err(),
                None,
            ));
        }
        result
    }
}
