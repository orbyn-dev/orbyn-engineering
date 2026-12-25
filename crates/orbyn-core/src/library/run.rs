//! Running a workflow (docs/execution-profiles-and-library.md, Part 2). It goes through the terminal machinery that typing the command
//! in a thread's terminal uses: the same folder-trust rule, an audit row first, and a fixed POSIX `/bin/sh` rather than the person's own
//! `$SHELL`, because the rendered command quotes each value for POSIX. It adds two things a typed command has not: the saved values of
//! the sets the workflow lists, in the child's environment only, and a mask over the run's output that hides those exact values. A run
//! with sets needs the person's acknowledgement of the `env_values` grant. Only a Person route reaches it; no Crew or Autopilot path
//! calls it.

use std::collections::BTreeMap;

use orbyn_contracts::{
    ApplyEnvSet, EnvKeychain, ProfileGrant, RunWorkflow, RunWorkflowAnswer, Thread,
};
use serde_json::json;
use zeroize::Zeroizing;

use super::{ENV_SETS_PER_WORKFLOW, keychain_error, params};
use crate::app::Core;
use crate::credentials::{EnvError, EnvSecret, VaultService};
use crate::error::{CoreError, Result};
use crate::host::terminal::{
    PtySpec, RunSecrets, TerminalLabel, default_shell, library_shell_command,
};
use crate::redaction::LiteralMasker;
use crate::store::{AuditRecord, EnvSetRow};
use crate::util::new_id;

/// The grant codes a run needs. The one place the list is decided: `untrusted_source` for an entry that was not written here and
/// whose command is not acknowledged, `env_values` when sets are attached. None for a local entry with no sets.
pub(crate) fn needed_grants(untrusted: bool, sets_attached: bool) -> Vec<ProfileGrant> {
    let mut grants = Vec::new();
    if untrusted {
        grants.push(ProfileGrant::UntrustedSource);
    }
    if sets_attached {
        grants.push(ProfileGrant::EnvValues);
    }
    grants
}

fn grant_codes(grants: &[ProfileGrant]) -> Vec<String> {
    grants
        .iter()
        .filter_map(|grant| serde_json::to_value(grant).ok())
        .filter_map(|code| code.as_str().map(str::to_owned))
        .collect()
}

impl Core {
    fn resolve_target_thread(
        &self,
        thread_id: Option<&str>,
        project_id: Option<&str>,
    ) -> Result<Thread> {
        let thread = match (thread_id, project_id) {
            (Some(thread), None) => self.store.thread(thread)?,
            (None, Some(project)) => {
                // Terminals belong to threads: a project's most recently changed one hosts the run.
                let mut threads = self.store.list_all_threads(project)?;
                threads.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
                threads.pop().ok_or_else(|| {
                    CoreError::Invalid("project_id: open a thread in this project first.".into())
                })?
            }
            _ => {
                return Err(CoreError::Invalid(
                    "thread_id: give exactly one of thread_id and project_id.".into(),
                ));
            }
        };
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(thread)
    }

    fn build_run_secrets(
        &self,
        sets: &[EnvSetRow],
        unavailable_is_error: bool,
        include_vault_project: Option<&str>,
    ) -> Result<Option<RunSecrets>> {
        let mut secrets: Vec<EnvSecret> = Vec::new();
        let mut vault_cache: Option<BTreeMap<String, Zeroizing<String>>> = None;
        if let Some(project_id) = include_vault_project {
            // Local Vault EnvSecret/ApiToken entries load first; explicit env sets override on collision.
            let vault_env = self.vault().resolve_runtime_env(Some(project_id))?;
            vault_cache = Some(
                vault_env
                    .iter()
                    .map(|e| (e.key.clone(), Zeroizing::new(e.expose().into())))
                    .collect(),
            );
            secrets.extend(vault_env);
        }
        for set in sets {
            match self.env_sets.spawn_values(&set.id, &set.fields.keys) {
                Ok(values) => {
                    for value in values {
                        let value =
                            if let Some(key) = VaultService::parse_vault_ref(value.expose())? {
                                if vault_cache.is_none() {
                                    let loaded =
                                        self.vault().resolve_runtime_env(include_vault_project)?;
                                    vault_cache = Some(
                                        loaded
                                            .into_iter()
                                            .map(|e| {
                                                let v = Zeroizing::new(e.expose().into());
                                                (e.key, v)
                                            })
                                            .collect(),
                                    );
                                }
                                let resolved = vault_cache
                                    .as_ref()
                                    .and_then(|map| map.get(key))
                                    .cloned()
                                    .ok_or_else(|| {
                                        CoreError::Invalid(format!(
                                            "Vault secret `{key}` was not found."
                                        ))
                                    })?;
                                EnvSecret::new(value.key, resolved)
                            } else {
                                value
                            };
                        // A later set wins over an earlier one with the same key.
                        secrets.retain(|one| one.key != value.key);
                        secrets.push(value);
                    }
                }
                Err(EnvError::Unavailable) if !unavailable_is_error => {}
                Err(error) => return Err(keychain_error(error)),
            }
        }
        if secrets.is_empty() {
            return Ok(None);
        }
        let pairs: Vec<(&str, &str)> = secrets
            .iter()
            .map(|one| (one.key.as_str(), one.expose()))
            .collect();
        Ok(Some(RunSecrets {
            mask: LiteralMasker::new(&pairs)?,
            env: secrets,
        }))
    }

    /// `POST /api/library/workflows/{id}/run` (Person).
    pub async fn run_workflow(&self, id: &str, body: &RunWorkflow) -> Result<RunWorkflowAnswer> {
        let thread =
            self.resolve_target_thread(body.thread_id.as_deref(), body.project_id.as_deref())?;
        let row = self.store.library_workflow(id)?;
        let command = params::render_command(
            &row.fields.command,
            &row.fields.params,
            &body.values,
            params::Shell::native(),
        )?;

        let requested_ids: Vec<String> = match &body.env_set_ids {
            Some(ids) => {
                let mut unique = Vec::new();
                for set_id in ids {
                    if !unique.contains(set_id) {
                        unique.push(set_id.clone());
                    }
                }
                if unique.len() > ENV_SETS_PER_WORKFLOW {
                    return Err(CoreError::Invalid(format!(
                        "env_set_ids: list at most {ENV_SETS_PER_WORKFLOW} sets."
                    )));
                }
                unique
            }
            None => row.fields.env_set_ids.clone(),
        };

        let mut sets = Vec::new();
        for set_id in &requested_ids {
            if let Ok(set) = self.store.library_env_set(set_id) {
                sets.push(set);
            }
        }
        let vault_keys = self.vault().runtime_env_keys(Some(&thread.project_id))?;
        let untrusted = super::needs_ack(&row);
        let needed = needed_grants(untrusted, !sets.is_empty() || !vault_keys.is_empty());
        let wrong = needed.len() != body.ack_grants.len()
            || needed.iter().any(|grant| !body.ack_grants.contains(grant));
        if wrong {
            // Names only: what the run would inject, never a value.
            let mut detail = json!({
                "grants": needed,
                "env_sets": sets.iter().map(|set| json!({ "name": set.fields.name, "keys": set.fields.keys })).collect::<Vec<_>>(),
            });
            if !vault_keys.is_empty() {
                detail["vault_keys"] = json!(vault_keys);
            }
            return Err(CoreError::Refused {
                status: 409,
                code: "confirm_required",
                message: "Confirm what this run grants before it starts.".into(),
                detail,
            });
        }

        let vault_project = (needed.contains(&ProfileGrant::EnvValues) && !vault_keys.is_empty())
            .then_some(thread.project_id.as_str());
        let run_secrets = self.build_run_secrets(&sets, false, vault_project)?;

        let terminal = new_id();
        if untrusted {
            // The acknowledgement stays on the entry until its command or parameters change.
            self.store
                .ack_library_workflow(&row.id, &super::command_hash(&row.fields))?;
        }
        self.store.append_audit(&AuditRecord {
            actor: "user".into(),
            action: "library.run".into(),
            target: row.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread.id.clone()),
            run_id: None,
            detail: json!({
                "workflow": row.id,
                "name": row.fields.name,
                "terminal": terminal,
                "grants": grant_codes(&needed),
                "source": row.source,
                "env_sets": sets.iter().map(|set| set.fields.name.clone()).collect::<Vec<_>>(),
                "vault_keys": if vault_project.is_some() { vault_keys } else { Vec::new() },
            }),
        })?;
        let (program, args) = library_shell_command(&command);
        self.terminals.open_named_with(
            &thread.id,
            &terminal,
            TerminalLabel {
                title: Some(row.fields.name.clone()),
                ..TerminalLabel::default()
            },
            PtySpec {
                program,
                args,
                cwd: thread.cwd.clone().into(),
                cols: 120,
                rows: 32,
                engine: false,
            },
            run_secrets,
        )?;
        Ok(RunWorkflowAnswer {
            terminal_id: terminal,
        })
    }

    /// `POST /api/library/env-sets/{id}/apply` (Person): opens a shell terminal in the thread
    /// with the environment set's saved values injected and masked on output.
    pub async fn apply_env_set(&self, id: &str, body: &ApplyEnvSet) -> Result<RunWorkflowAnswer> {
        let thread =
            self.resolve_target_thread(body.thread_id.as_deref(), body.project_id.as_deref())?;
        let set = self.store.library_env_set(id)?;
        if self.env_sets.state() == EnvKeychain::Unavailable {
            return Err(keychain_error(EnvError::Unavailable));
        }
        let run_secrets = self
            .build_run_secrets(std::slice::from_ref(&set), true, None)?
            .ok_or_else(|| {
                CoreError::Invalid(
                    "This environment set has no saved values on this computer yet.".into(),
                )
            })?;
        let applied_keys: Vec<String> = run_secrets.env.iter().map(|one| one.key.clone()).collect();
        let terminal = new_id();
        self.store.append_audit(&AuditRecord {
            actor: "user".into(),
            action: "library.env_set.applied".into(),
            target: set.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread.id.clone()),
            run_id: None,
            detail: json!({
                "env_set": set.id,
                "name": set.fields.name,
                "keys": applied_keys,
                "terminal": terminal,
            }),
        })?;
        self.terminals.open_named_with(
            &thread.id,
            &terminal,
            TerminalLabel {
                title: Some(set.fields.name.clone()),
                ..TerminalLabel::default()
            },
            PtySpec {
                program: default_shell(),
                args: Vec::new(),
                cwd: thread.cwd.into(),
                cols: 120,
                rows: 32,
                engine: false,
            },
            Some(run_secrets),
        )?;
        Ok(RunWorkflowAnswer {
            terminal_id: terminal,
        })
    }
}

#[cfg(test)]
mod vault_ref_tests {
    use super::*;
    use crate::credentials::*;
    use std::sync::Arc;
    #[test]
    fn build_run_secrets_resolves_vault_refs_and_fails_closed() {
        let dir = crate::testing::TempDir::new();
        let cfg = crate::app::CoreConfig::new(dir.path().into(), "http://127.0.0.1:0".into());
        let mut core = Core::open(cfg).unwrap();
        core.env_sets = EnvSets::new(Arc::new(MemoryBackend::default()), ENV_DEV_SERVICE);
        let mk = Arc::new(MemoryVaultKeyProvider::new());
        core.vault = Arc::new(VaultService::new(core.store.clone(), mk));
        let item = serde_json::from_value(json!({"name":"K","category":"env_secret","secret_value":"sk-42","env_var_name":"MY_KEY"})).unwrap();
        core.vault().create("person", &item).unwrap();
        let req = serde_json::from_value(json!({"name":"S","keys":["T"]})).unwrap();
        let id = core.create_env_set(&req).unwrap().id;
        let row = [core.store.library_env_set(&id).unwrap()];
        core.env_sets.save(&id, "T", "vault://MY_KEY").unwrap();
        let got = core.build_run_secrets(&row, true, None).unwrap().unwrap();
        assert_eq!(got.env[0].expose(), "sk-42");
        core.env_sets.save(&id, "T", "vault://MISSING").unwrap();
        assert!(core.build_run_secrets(&row, true, None).is_err());
        core.env_sets.save(&id, "T", "vault://sk-leak bad").unwrap();
        let err = core.build_run_secrets(&row, true, None).unwrap_err();
        assert!(!err.to_string().contains("sk-leak"));

        // Vault runtime env resolution failures must fail closed rather than launching without secrets.
        core.store
            .writer_for_test()
            .execute_batch("DROP TABLE vault_items")
            .unwrap();
        assert!(core.build_run_secrets(&[], false, Some("proj-1")).is_err());
    }
}
