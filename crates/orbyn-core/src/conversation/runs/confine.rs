use super::*;
use crate::host::confine::{Confinement, worker_refusal};

/// Where one worker's turn starts and what it resumes.
pub(super) struct Launch<'a> {
    pub library: &'a Path,
    /// The pinned/current skill library root when a validated revision is published;
    /// native discovery reads it, so a confined worker must be allowed to read it too.
    pub skill_library: &'a Path,
    pub checkout: &'a Path,
    pub start: &'a Path,
    pub run_dir: &'a Path,
    /// The engine's own session id from an earlier turn, none on the first.
    pub resume: Option<&'a str>,
}

impl RunManager {
    /// The restriction a run's engine process starts under: set for a crew worker, which
    /// runs as the person and must not read the core's data folder. A worker that cannot be
    /// restricted does not run at all (hard rule 7). A Claude worker also loses its sight of
    /// every saved Claude conversation but its own, which `resume` names (none on a first turn).
    pub(super) fn confinement_for(
        &self,
        thread: &Thread,
        driver: &dyn EngineDriver,
        launch: &Launch<'_>,
    ) -> Result<Option<Confinement>> {
        let Launch {
            library,
            skill_library,
            checkout,
            start,
            run_dir,
            resume,
        } = *launch;
        let Some((task, _)) = self.store.crew_task_for_worker(&thread.id)? else {
            return Ok(None);
        };
        // A worker whose core is not bound cannot be told apart from an unrestricted run.
        let Some(core) = self.crew.get().and_then(Weak::upgrade) else {
            return Err(CoreError::EngineUnavailable(
                "A crew worker could not be restricted: the core is not ready.".into(),
            ));
        };
        if !core.config.crew_confine_workers {
            return Ok(None);
        }
        if let Some(refusal) = worker_refusal(driver.descriptor().tier, &driver.family()) {
            return Err(CoreError::EngineUnavailable(refusal.reason));
        }
        let project = Path::new(&thread.cwd);
        let mut allow_read = vec![library];
        if skill_library != library {
            allow_read.push(skill_library);
        }
        let confinement = Confinement::new(
            &core.config.data_dir,
            run_dir,
            &allow_read,
            &[start, checkout, project],
        )?;
        // Tracked files outside the brief's write files cannot be written by the worker's own process, whatever tool it uses.
        let confinement = self.close_files_outside_lease(&task.id, checkout, confinement)?;
        let projects = crate::agents::usage::history_root(crate::agents::usage::Engine::Claude);
        let family = driver.family();
        let rules = close_transcripts(confinement, &family, projects, resume, start)?;
        if family == "codex" {
            // The worker's own home, its API-key login and the real home closed. The auth
            // rule runs before a folder is made, so a ChatGPT sign-in starts nothing.
            return rules.with_codex_worker_home(&task.id).map(Some);
        }
        Ok(Some(rules))
    }
}

impl RunManager {
    /// The brief's write files are the most a lease can ever hold (H10), so every tracked file of the checkout outside them is
    /// made read-only for the worker's process (#441). A checkout that is not a Git work tree has nothing tracked to close.
    /// A task without a brief cannot be told what it may write, so it is refused, never started unrestricted.
    fn close_files_outside_lease(
        &self,
        task_id: &str,
        checkout: &Path,
        confinement: Confinement,
    ) -> Result<Confinement> {
        use crate::host::confine::read_only::{UserGit, close_checkout};
        let Some(brief) = self.store.crew_brief(task_id)? else {
            return Err(CoreError::EngineUnavailable(
                "A crew worker could not be restricted to its files: its brief is not there."
                    .into(),
            ));
        };
        let writable: Vec<(String, bool)> = brief
            .files
            .iter()
            .filter(|grant| grant.mode == orbyn_contracts::LeaseMode::Write)
            .map(|grant| {
                let (path, tree) = grant.path.parts();
                (path.to_owned(), tree)
            })
            .collect();
        close_checkout(confinement, checkout, &writable, &UserGit::from_process())
    }
}

/// The lead's own transcript lives in the same folder as the worker's: for Claude, its saved
/// conversations are closed except the worker's own session. Any other engine gets the folder
/// closed outright; its own conversations are elsewhere and `docs/crew.md` lists them as not
/// covered.
fn close_transcripts(
    confinement: Confinement,
    family: &str,
    projects: Option<std::path::PathBuf>,
    resume: Option<&str>,
    start: &Path,
) -> Result<Confinement> {
    let projects = projects.ok_or_else(|| {
        CoreError::EngineUnavailable(
            "A crew worker could not be restricted: Claude's folder is unknown.".into(),
        )
    })?;
    if family != "claude" {
        // No allowance: an ACP agent that wraps Claude Code and writes its sessions here
        // cannot run as a worker until it can take a `--session-id`.
        return confinement.with_closed_claude_folder(&projects);
    }
    confinement.with_claude_transcripts(&projects, resume, start)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn only_a_claude_worker_gets_the_transcript_rules_and_a_missing_folder_refuses_it() {
        let dir = crate::testing::TempDir::new();
        let data = dir.path().join("data");
        let config = dir.path().join("claude");
        std::fs::create_dir_all(data.join("runs/w")).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let rules = Confinement::new(&data, &data.join("runs/w"), &[], &[]).unwrap();
        let projects = Some(config.join("projects"));
        let claude =
            close_transcripts(rules.clone(), "claude", projects.clone(), None, dir.path()).unwrap();
        assert!(
            claude.fresh_session().is_some(),
            "a first turn names its id"
        );
        let later = close_transcripts(
            rules.clone(),
            "claude",
            projects.clone(),
            Some("s1"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(later.transcripts.unwrap().session.as_deref(), Some("s1"));
        // Another engine gets the folder closed with no session of its own.
        let acp = close_transcripts(rules.clone(), "gemini", projects, None, dir.path()).unwrap();
        assert_eq!(acp.fresh_session(), None);
        assert_eq!(acp.transcripts.unwrap().session, None);
        // No home folder, or one that does not resolve: the worker is refused.
        assert!(close_transcripts(rules.clone(), "claude", None, None, dir.path()).is_err());
        let missing = Some(dir.path().join("none/projects"));
        assert!(close_transcripts(rules, "claude", missing, None, dir.path()).is_err());
    }
}
