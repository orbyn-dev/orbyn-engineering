//! Thread creation, worktree options, and custom branch naming for [`Core`].

use std::collections::BTreeMap;
use std::path::Path;

use orbyn_contracts::{ModelSelection, PermissionMode, SelectionRecord, Thread, UpdateThread};

use crate::agents::driver::EngineDriver;
use crate::crew::profile::protocol_selection::ThreadSelection;
use crate::error::{CoreError, Result};
use crate::source_control::branch_names::{Naming, NamingMode};
use crate::source_control::git;
use crate::store::{NewSetup, NewThread};
use crate::util::new_id;

use super::Core;

/// A title a caller or person set, as opposed to the default the store fills in. Semantic
/// branch naming uses it; a default title names nothing, so the purpose is the seed instead.
fn real_title(title: Option<&str>) -> Option<String> {
    title
        .map(str::trim)
        .filter(|title| !title.is_empty() && *title != crate::agents::titles::NEW_THREAD_TITLE)
        .map(str::to_owned)
}

enum ThreadPurpose {
    Conversation,
    Job,
}

fn normalize_effort(effort: Option<&str>) -> Option<String> {
    effort
        .map(str::trim)
        .filter(|raw| !raw.is_empty() && !raw.eq_ignore_ascii_case("default"))
        .map(str::to_owned)
}

fn is_default_effort_sentinel(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default")
}

/// One account default as a thread selection: the Orbyn-only default for the engine or
/// connection, with Default effort kept absent and an explicit Off kept explicit.
fn account_record_selection(record: &SelectionRecord) -> ModelSelection {
    let model = record.model.trim();
    ModelSelection {
        model: (!model.is_empty() && !crate::agents::selection::is_default_model_sentinel(model))
            .then(|| model.to_owned()),
        effort: normalize_effort(record.effort.as_ref().map(|effort| effort.id.as_str())),
        options: record.options.clone(),
    }
}

/// Picks a new thread's selection from the request, the project's default, the account's
/// Orbyn-only default, the remembered selection and the harness default. Effort and options
/// carry only with the model they belong to, so an account default applies its effort and
/// options only when its own model is the chosen one and the project did not set them.
fn resolve_new_thread_selection(
    request: &orbyn_contracts::CreateThread,
    project_default: Option<ModelSelection>,
    account: Option<ModelSelection>,
    remembered: ModelSelection,
) -> (Option<String>, Option<String>, BTreeMap<String, String>) {
    let explicit_default = request.model.as_deref().is_some_and(|raw| {
        raw.trim().is_empty() || crate::agents::selection::is_default_model_sentinel(raw)
    });
    let request_model =
        crate::agents::selection::explicit_model(request.model.as_deref()).map(str::to_owned);
    let model = if explicit_default {
        None
    } else {
        request_model
            .or(project_default
                .as_ref()
                .and_then(|default| default.model.clone()))
            .or(account.as_ref().and_then(|account| account.model.clone()))
            .or(remembered.model.clone())
    };
    let model = crate::agents::selection::explicit_model(model.as_deref()).map(str::to_owned);
    let defaulted = project_default.filter(|default| {
        crate::agents::selection::explicit_model(default.model.as_deref()) == model.as_deref()
    });
    let accounted = account.filter(|account| {
        crate::agents::selection::explicit_model(account.model.as_deref()) == model.as_deref()
    });
    let carried = (crate::agents::selection::explicit_model(remembered.model.as_deref())
        == model.as_deref())
    .then_some(remembered);
    let explicit_default_effort = request
        .effort
        .as_deref()
        .is_some_and(is_default_effort_sentinel);
    let effort = if explicit_default_effort {
        None
    } else {
        normalize_effort(request.effort.as_deref())
            .or(defaulted
                .as_ref()
                .and_then(|default| default.effort.clone()))
            .or(accounted
                .as_ref()
                .and_then(|account| account.effort.clone()))
            .or(carried.as_ref().and_then(|last| last.effort.clone()))
    };
    let effort = normalize_effort(effort.as_deref());
    let options = if !request.options.is_empty() {
        request.options.clone()
    } else if let Some(default) = defaulted.filter(|default| !default.options.is_empty()) {
        default.options
    } else if let Some(account) = accounted.filter(|account| !account.options.is_empty()) {
        account.options
    } else {
        carried.map(|last| last.options).unwrap_or_default()
    };
    if request.engine == crate::agents::selection::HARNESS {
        let alias = crate::agents::selection::LEGACY_EFFORT;
        let mut options = options;
        if let Some(explicit) = &request.effort {
            options.remove(alias);
            // A named provider default suppresses the saved model preference.
            // An empty value clears the thread override and inherits it again.
            if explicit.trim().eq_ignore_ascii_case("default") {
                return (model, Some("default".into()), options);
            }
        } else if request.options.contains_key(alias) {
            return (model, None, options);
        }
        return (model, effort, options);
    }
    (model, effort, options)
}

impl Core {
    /// The model, effort and options a new thread on `engine` inherits when the request names
    /// none: project default > account Orbyn-only default > remembered selection. The Crew
    /// protocol's own lead threads use the same fallback so they cannot bypass account defaults.
    pub(crate) fn inherited_thread_selection(
        &self,
        engine: &str,
        project_id: &str,
    ) -> Result<ThreadSelection> {
        let driver = self.engines.driver(engine)?;
        let remembered = self.store.remembered_selection(engine)?;
        let default = self.project_default_selection(engine, project_id)?;
        let account = crate::agents::defaults::account_default(&self.store, engine)?
            .filter(|record| {
                crate::agents::defaults::provider_matches(record, engine, &driver.family())
            })
            .map(|record| account_record_selection(&record));
        let request = orbyn_contracts::CreateThread {
            project_id: Some(project_id.to_owned()),
            engine: engine.to_owned(),
            model: None,
            title: None,
            worktree: None,
            branch_name_seed: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: BTreeMap::new(),
        };
        Ok(resolve_new_thread_selection(
            &request, default, account, remembered,
        ))
    }

    /// Creates a thread, with a worktree when asked. `git worktree add` runs repo
    /// hooks, so it needs a trusted folder like an engine does.
    pub async fn create_thread(&self, request: orbyn_contracts::CreateThread) -> Result<Thread> {
        self.create_thread_in(request, None).await
    }

    /// Only callers executing a configured job use its own engine and selection.
    /// This choice is not part of the public CreateThread payload.
    pub(crate) async fn create_job_thread(
        &self,
        request: orbyn_contracts::CreateThread,
    ) -> Result<Thread> {
        self.create_thread_for(request, None, ThreadPurpose::Job)
            .await
    }

    /// `create_thread`, optionally in a folder the caller made and under an id it chose: a multi-repository
    /// thread's task folder, which is not a repository.
    pub(crate) async fn create_thread_in(
        &self,
        request: orbyn_contracts::CreateThread,
        task_folder: Option<(String, String)>,
    ) -> Result<Thread> {
        self.create_thread_for(request, task_folder, ThreadPurpose::Conversation)
            .await
    }

    async fn create_thread_for(
        &self,
        request: orbyn_contracts::CreateThread,
        task_folder: Option<(String, String)>,
        purpose: ThreadPurpose,
    ) -> Result<Thread> {
        self.workspace.root()?;
        let project = match self.scratch_request(&request)? {
            Some(scratch) => scratch,
            None => self
                .store
                .project(request.project_id.as_deref().unwrap_or_default())?,
        };
        let chief = if project.scratch || matches!(purpose, ThreadPurpose::Job) {
            None
        } else {
            self.new_chief_selection(&project.id, &request.engine, Some(&request))
                .await?
        };
        let driver = self.engines.driver(&request.engine)?;
        self.check_engine_enabled(&request.engine, &project.id)?;
        if let Some(profile) = request.skill_profile.as_deref()
            && profile != crate::tools::skills::DEFAULT_PROFILE
            && self.store.profile(profile)?.is_none()
        {
            return Err(CoreError::NotFound("skill profile".into()));
        }
        // Taken at the last moment before `git worktree add`: naming can wait on an
        // engine, and a cleanup pass need not wait for that. It is held through thread
        // registration so a pass either misses the new worktree or sees its thread.
        let mut admission: Option<tokio::sync::RwLockReadGuard<'_, ()>> = None;
        let worktree = match &request.worktree {
            Some(purpose) => {
                if !project.trusted {
                    return Err(CoreError::FolderUntrusted);
                }
                if !project.is_git {
                    return Err(CoreError::Invalid(
                        "Worktrees need a Git repository.".into(),
                    ));
                }
                let mut options = self.worktree_options(&project.id, &request)?;
                // A reused worktree keeps the branch it already has, so its name is not
                // written. The purpose is checked first, so a purpose Git would refuse
                // never spends an engine call.
                let named = options.naming.mode == NamingMode::Custom
                    && !git::reuses_worktree(Path::new(&project.path), purpose).await?;
                if named {
                    if !git::valid_purpose(purpose) {
                        return Err(CoreError::Invalid(git::PURPOSE_RULE.into()));
                    }
                    options.naming.custom = self
                        .custom_branch_name(&project.id, purpose, &request, driver.as_ref())
                        .await?;
                }
                // Lock order: this read side never awaits the write side, and a cleanup
                // pass never creates a thread, so neither can wait on the other.
                admission = Some(self.cleanup_policy_gate.read().await);
                Some(git::create_worktree(Path::new(&project.path), purpose, &options).await?)
            }
            None => None,
        };
        let (thread_id_chosen, cwd) = match task_folder {
            Some((id, folder)) => (Some(id), folder),
            None => (
                None,
                worktree
                    .as_ref()
                    .map_or_else(|| project.path.clone(), |worktree| worktree.path.clone()),
            ),
        };
        let project_id = project.id.clone();
        let (model, effort, options) = if let Some(selection) = chief {
            (selection.model, selection.effort, selection.options)
        } else {
            let remembered = self.store.remembered_selection(&request.engine)?;
            let default = self.project_default_selection(&request.engine, &project_id)?;
            let account = crate::agents::defaults::account_default(&self.store, &request.engine)?
                .filter(|record| {
                    crate::agents::defaults::provider_matches(
                        record,
                        &request.engine,
                        &driver.family(),
                    )
                })
                .map(|record| account_record_selection(&record));
            resolve_new_thread_selection(&request, default, account, remembered)
        };
        let setup_script = if worktree.is_some() {
            self.project_file_at(&project_id, Path::new(&cwd))?
                .scripts
                .into_iter()
                .find(|script| script.run_on_worktree_create)
        } else {
            None
        };
        let setup = setup_script.as_ref().map(|script| NewSetup {
            name: script.name.clone(),
            wait_for_exit: !script.asynchronous,
            script: Some(script.clone()),
        });
        let thread_id = thread_id_chosen.unwrap_or_else(new_id);
        let registration = setup.as_ref().map(|_| self.setups.registration(&thread_id));
        let mode = self.preference("default_permission_mode", None)?;
        let mode: PermissionMode = serde_json::from_value(mode)?;
        let thread = self.store.create_registered_thread_with_mode(
            &thread_id,
            NewThread {
                project_id: project.id,
                title: request
                    .title
                    .unwrap_or_else(|| crate::agents::titles::NEW_THREAD_TITLE.to_owned()),
                engine: request.engine,
                model,
                cwd,
                worktree,
                skill_profile: request.skill_profile,
                parent_thread_id: None,
                relation: None,
                scratch: project.scratch,
            },
            setup.as_ref(),
            mode,
        )?;
        // The worktree now belongs to a stored thread, which a pass can see and keep.
        drop(admission);
        let patch = UpdateThread {
            effort,
            options: Some(options).filter(|options| !options.is_empty()),
            ..UpdateThread::default()
        };
        let thread = if patch == UpdateThread::default() {
            thread
        } else {
            self.store.update_thread(&thread.id, &patch, "system")?
        };
        if let Some((script, registration)) = setup_script.zip(registration) {
            match self.start_setup_script(&thread, &script) {
                Ok(()) => registration.complete(),
                Err(error) => tracing::warn!(%error, "could not start project setup"),
            }
        }
        Ok(thread)
    }

    /// The settings for a new worktree use the shared preference resolver.
    pub(super) fn worktree_options(
        &self,
        project_id: &str,
        request: &orbyn_contracts::CreateThread,
    ) -> Result<git::WorktreeOptions> {
        self.worktree_options_for(
            project_id,
            request.base_branch.as_deref(),
            real_title(request.branch_name_seed.as_deref())
                .or_else(|| real_title(request.title.as_deref())),
        )
    }

    /// [`Self::worktree_options`] from the commit to start at and the title naming may read,
    /// shared by a thread's worktree and a crew writer's (issue #436): one resolver, no second
    /// copy of the preference reads.
    pub(crate) fn worktree_options_for(
        &self,
        project_id: &str,
        base: Option<&str>,
        seed: Option<String>,
    ) -> Result<git::WorktreeOptions> {
        let text = |key: &str| -> Result<String> {
            Ok(self
                .preference(key, Some(project_id))?
                .as_str()
                .unwrap_or_default()
                .to_owned())
        };
        Ok(git::WorktreeOptions {
            naming: Naming {
                mode: NamingMode::parse(&text("branch_naming_mode")?),
                prefix: text("branch_name_prefix")?,
                custom: None,
            },
            base: base.map(str::to_owned),
            from_origin: self.preference("new_worktrees_start_from_origin", Some(project_id))?
                == serde_json::json!(true),
            submodules: text("worktree_submodules")?,
            seed,
        })
    }

    /// The name an engine writes for custom branch naming, from the request's
    /// `branch_name_seed` (or its title, then the worktree's purpose) and the project's
    /// `branch_name_instructions`. `None` keeps the purpose as the complete name: no
    /// instruction is set, the engine has no one-shot path, its one-shot path refuses
    /// or fails, its reply is not one valid ref, or the wait runs out. A model that
    /// cannot answer never fails the thread. The name is still checked against the
    /// project's branches when it is used.
    async fn custom_branch_name(
        &self,
        project_id: &str,
        purpose: &str,
        request: &orbyn_contracts::CreateThread,
        driver: &dyn EngineDriver,
    ) -> Result<Option<String>> {
        let engine = request.engine.as_str();
        let instructions = self
            .preference("branch_name_instructions", Some(project_id))?
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if instructions.is_empty() || (!driver.supports_writing() && !driver.supports_one_shot()) {
            return Ok(None);
        }
        let message = real_title(request.branch_name_seed.as_deref())
            .or_else(|| real_title(request.title.as_deref()))
            .unwrap_or_else(|| purpose.to_owned());
        match self
            .request_custom_branch_name(
                project_id,
                engine,
                None,
                request.model.as_deref(),
                &instructions,
                &message,
                "system:branch_name",
                "system",
            )
            .await
        {
            Ok(name) => Ok(Some(name)),
            Err(error) => {
                tracing::warn!(%error, "the engine could not write a branch name");
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod tests;
