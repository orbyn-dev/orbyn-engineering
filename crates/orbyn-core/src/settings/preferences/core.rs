use std::collections::BTreeMap;

use orbyn_contracts::{ModelSelection, PreferenceView};
use serde_json::{Value, json};

use super::*;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::AuditRecord;

impl Core {
    pub(crate) fn project_lifecycle_settings(
        &self,
    ) -> Result<BTreeMap<String, (Option<i64>, bool)>> {
        let snapshot = self.store.settings_snapshot()?;
        snapshot
            .projects
            .iter()
            .map(|project| {
                let views = scoped::resolved_views(&snapshot, &BTreeMap::new(), Some(&project.id))?;
                let value = |key: &str| {
                    &views
                        .iter()
                        .find(|view| view.key == key)
                        .expect("fixed catalog")
                        .value
                };
                let days = value("auto_settle_after_days")
                    .as_i64()
                    .map(|days| days * 24 * 60 * 60);
                Ok((
                    project.id.clone(),
                    (
                        days,
                        value("auto_settle_keep_pull_requests") == &json!(true),
                    ),
                ))
            })
            .collect()
    }

    /// Every setting as it applies globally, or in `project_id`.
    pub fn preferences(&self, project_id: Option<&str>) -> Result<Vec<PreferenceView>> {
        stored_preferences(&self.store, project_id)
    }

    /// One setting's effective value.
    pub fn preference(&self, key: &str, project_id: Option<&str>) -> Result<Value> {
        stored_preference(&self.store, key, project_id)
    }

    /// Validates every value, then commits all preference changes in one transaction.
    pub fn set_preferences(
        &self,
        project_id: Option<&str>,
        values: &BTreeMap<String, Value>,
    ) -> Result<()> {
        if let Some(id) = project_id {
            self.store.project(id)?;
        }
        for (key, value) in values {
            let definition = writable(key)?;
            if project_id.is_some() && !definition.project {
                return Err(CoreError::Invalid(format!("{key} is not set per project.")));
            }
            if key == CREW_MIN_FREE_GB && value.is_null() {
                return Err(CoreError::Invalid("Enter a number from 1 to 500.".into()));
            }
            if !value.is_null() {
                check(definition, value)?;
                refuse_agent_device_access(key, value)?;
                if key == crate::agents::text_models::SETTING {
                    crate::agents::text_models::check_offered(&self.engines, value)?;
                }
            }
            if key == crate::agents::engines::instances::PREFERENCE && !value.is_null() {
                let list = crate::agents::engines::instances::parse(value)?;
                self.engines.check_instances(&list)?;
            }
        }
        let _cleanup_policy =
            self.cleanup_policy_write(values.keys().map(String::as_str), project_id.is_none())?;
        let gate = values
            .contains_key(crate::agents::engines::instances::PREFERENCE)
            .then(|| self.engines.configuration_gate())
            .transpose()?;
        self.store.change_settings(|snapshot| {
            if let Some(id) = project_id
                && !snapshot.projects.iter().any(|project| project.id == id)
            {
                return Err(CoreError::NotFound("project".into()));
            }
            let mut writes = Vec::new();
            for (key, value) in values {
                scoped::prepare_write(
                    &mut writes,
                    key,
                    project_id,
                    (!value.is_null()).then_some(value),
                );
            }
            Ok(((), writes))
        })?;
        // The whole batch has committed, so a refused or conflicted batch never leaves a change in the log.
        if let Some(floor) = values.get(CREW_MIN_FREE_GB) {
            self.audit_disk_floor(floor)?;
        }
        drop(gate);
        if project_id.is_none() && values.contains_key("default_theme") {
            self.notify_environment_theme();
        }
        self.apply_login_preference()
    }

    /// Read and update a service-owned global value under the same store transaction.
    pub(crate) fn update_service_preference(
        &self,
        key: &str,
        update: impl FnOnce(Value) -> Result<Option<Value>>,
    ) -> Result<()> {
        let definition = definition(key)?;
        self.store.change_settings(|snapshot| {
            let value = update(scoped::global_value(snapshot, key)?.unwrap_or(Value::Null))?;
            if let Some(value) = &value {
                check(definition, value)?;
            }
            let mut writes = Vec::new();
            scoped::prepare_write(&mut writes, key, None, value.as_ref());
            Ok(((), writes))
        })
    }

    /// Owner-only write of a service-owned preference (`SERVICE_OWNED` keeps generic routes and
    /// MCP tools out). The owner validates the value before this call; `None` clears it.
    pub(crate) fn write_service_preference(
        &self,
        key: &str,
        project_id: Option<&str>,
        value: Option<Value>,
    ) -> Result<()> {
        let definition = definition(key)?;
        if let Some(id) = project_id {
            self.store.project(id)?;
            if !definition.project {
                return Err(CoreError::Invalid(format!("{key} is not set per project.")));
            }
        }
        if let Some(value) = &value {
            check(definition, value)?;
        }
        self.store.change_settings(|snapshot| {
            if let Some(id) = project_id
                && !snapshot.projects.iter().any(|project| project.id == id)
            {
                return Err(CoreError::NotFound("project".into()));
            }
            let mut writes = Vec::new();
            scoped::prepare_write(&mut writes, key, project_id, value.as_ref());
            Ok(((), writes))
        })
    }

    /// Owner-only write for `CREW_BACKTEST_SETTINGS` (`SERVICE_OWNED` keeps generic preference routes and MCP tools out).
    pub(crate) fn set_crew_backtest_settings_internal(
        &self,
        project_id: &str,
        value: Value,
    ) -> Result<()> {
        let definition = definition(CREW_BACKTEST_SETTINGS)?;
        check(definition, &value)?;
        self.store.project(project_id)?;
        let audit = crate::crew::backtest::settings_audit_record(project_id, &value);
        self.store.append_audit(&audit)?;
        self.store.change_settings(|snapshot| {
            if !snapshot
                .projects
                .iter()
                .any(|project| project.id == project_id)
            {
                return Err(CoreError::NotFound("project".into()));
            }
            let mut writes = Vec::new();
            scoped::prepare_write(
                &mut writes,
                CREW_BACKTEST_SETTINGS,
                Some(project_id),
                Some(&value),
            );
            Ok(((), writes))
        })
    }

    /// Spawning has no store, so this preference is handed to it directly.
    pub(crate) fn apply_login_preference(&self) -> Result<()> {
        let prefer = self.preference("prefer_saved_login", None)?;
        crate::host::child_env::set_prefer_saved_login(prefer == json!(true));
        Ok(())
    }

    /// The project's default model with its effort and options, when it applies to
    /// this engine. Effort and options belong to that model and to no other.
    pub fn project_default_selection(
        &self,
        engine: &str,
        project_id: &str,
    ) -> Result<Option<ModelSelection>> {
        let views = self.preferences(Some(project_id))?;
        let view = |key: &str| {
            views
                .iter()
                .find(|v| v.key == key)
                .ok_or_else(|| CoreError::Invalid(format!("Unknown setting {key}.")))
        };
        let text = |key: &str| -> Result<String> {
            Ok(view(key)?.value.as_str().unwrap_or_default().to_owned())
        };
        let default_engine = text("default_engine")?;
        let model = text("default_model")?;
        if !(default_engine.is_empty() || default_engine == engine) || model.is_empty() {
            return Ok(None);
        }
        let local_model = engine == crate::agents::selection::HARNESS
            && view("default_model")?.source == "project";
        let effort = if local_model && view("default_effort")?.source != "project" {
            String::new()
        } else {
            text("default_effort")?
        };
        let mut options: BTreeMap<String, String> = view("default_model_options")?
            .value
            .as_object()
            .map(|options| {
                options
                    .iter()
                    .filter_map(|(id, value)| Some((id.clone(), value.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        if local_model && view("default_model_options")?.source != "project" {
            options.remove(crate::agents::selection::LEGACY_EFFORT);
        }
        Ok(Some(ModelSelection {
            model: Some(model),
            effort: (!effort.is_empty()).then_some(effort),
            options,
        }))
    }

    /// Refuses an engine this project turned off.
    pub fn check_engine_enabled(&self, engine: &str, project_id: &str) -> Result<()> {
        self.engines.check_enabled(engine)?;
        let disabled = self.preference("disabled_engines", Some(project_id))?;
        let off = disabled
            .as_array()
            .is_some_and(|list| list.iter().any(|item| item.as_str() == Some(engine)));
        if off {
            return Err(CoreError::Invalid(format!(
                "{} is turned off for this project.",
                self.engines.display_name(engine)
            )));
        }
        Ok(())
    }

    /// The engine's models with custom ones added and hidden ones removed, in the
    /// saved order, then the engine's own.
    pub async fn engine_models(
        &self,
        id: &str,
        refresh: bool,
    ) -> Result<orbyn_contracts::EngineModels> {
        self.all_models(id, refresh, false).await
    }

    /// The same list with the person's hidden models kept when asked, for Settings to name them.
    pub async fn all_models(
        &self,
        id: &str,
        refresh: bool,
        include_hidden: bool,
    ) -> Result<orbyn_contracts::EngineModels> {
        let mut models = self.engines.models(id, refresh).await?;
        let list = |key: &str| -> Result<Vec<Value>> {
            Ok(self
                .preference(key, None)?
                .as_array()
                .cloned()
                .unwrap_or_default())
        };
        for custom in list("custom_models")? {
            let field = |key: &str| custom.get(key).and_then(Value::as_str);
            let (Some(engine), Some(model)) = (field("engine"), field("id")) else {
                continue;
            };
            if engine == id && !models.models.iter().any(|known| known.id == model) {
                models.models.push(orbyn_contracts::ModelInfo {
                    id: model.to_owned(),
                    label: field("label").unwrap_or(model).to_owned(),
                    description: None,
                    is_default: false,
                    custom: true,
                    options: Vec::new(),
                    input_modalities: Vec::new(),
                    context_window: None,
                    supports_tools: None,
                    upgrade: None,
                });
            }
        }
        let named = |model: &str| json!(format!("{id}:{model}"));
        if !include_hidden {
            let hidden = list("hidden_models")?;
            models
                .models
                .retain(|model| !hidden.contains(&named(&model.id)));
        }
        let order = list("model_order")?;
        models.models.sort_by_key(|model| {
            order
                .iter()
                .position(|entry| *entry == named(&model.id))
                .unwrap_or(usize::MAX)
        });
        let remembered = self.store.remembered_selection(id)?;
        models.remembered =
            (!crate::agents::selection::is_empty(&remembered)).then_some(remembered);
        // Per-account favourites are a UI convenience; they never filter or reorder the list and
        // custom or not-currently-listed IDs stay in the saved readback.
        crate::agents::model_favorites::attach_favorites(&self.store, id, &mut models)?;
        Ok(models)
    }

    /// The engine's models plus on-demand variant options for the selected/allowed models. A
    /// model beyond the catalog-wide probe cap is probed when it is selected; only accepted
    /// values are offered, and the notes explain a discovered, absent or failed probe for a
    /// behavior readback. Unprobed models still offer no variant rather than a generic list.
    pub async fn engine_models_for(
        &self,
        id: &str,
        models: &[Option<&str>],
    ) -> Result<(orbyn_contracts::EngineModels, Vec<String>)> {
        let mut catalog = self.engine_models(id, false).await?;
        let notes = self
            .engines
            .probe_models_into(id, &mut catalog, models)
            .await;
        Ok((catalog, notes))
    }

    pub(super) fn audit_disk_floor(&self, floor: &Value) -> Result<()> {
        self.store.append_audit(&AuditRecord {
            actor: "user".into(),
            action: "crew.disk_floor.set".into(),
            target: "crew_min_free_gb".into(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({"gb": floor}),
        })?;
        Ok(())
    }

    pub(super) fn validate_scoped_edit(
        &self,
        key: &str,
        edit: &orbyn_contracts::PreferenceEdit,
        per_project: bool,
    ) -> Result<()> {
        let def = writable(key)?;
        if per_project && !def.project {
            return Err(CoreError::Invalid(format!("{key} is not set per project.")));
        }
        if key == CREW_MIN_FREE_GB
            && !matches!(edit, orbyn_contracts::PreferenceEdit::Set { value } if !value.is_null())
        {
            return Err(CoreError::Invalid("Enter a number from 1 to 500.".into()));
        }
        if let orbyn_contracts::PreferenceEdit::SetDisabledEngine { engine, .. } = edit
            && (key != "disabled_engines"
                || engine.trim().is_empty()
                || engine.trim() != engine
                || engine.len() > 128)
        {
            return Err(CoreError::Invalid(
                "Choose a valid provider to enable or disable.".into(),
            ));
        }
        if let orbyn_contracts::PreferenceEdit::Set { value } = edit {
            if value.to_string().len() > 64 * 1024 {
                return Err(CoreError::Invalid("Setting value is too large.".into()));
            }
            if key == "worktree_cleanup" {
                super::worktree_cleanup::validate_patch(value)?;
            } else {
                check(def, value)?;
            }
            refuse_agent_device_access(key, value)?;
            if key == crate::agents::engines::instances::PREFERENCE {
                self.engines
                    .check_instances(&crate::agents::engines::instances::parse(value)?)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod disk_floor_tests {
    use orbyn_contracts::{
        PreferenceEdit, ProjectScopesQuery, ScopedPreferencesChange, ScopedPreferencesQuery,
        WorkspaceSetup,
    };

    use super::*;
    use crate::CoreConfig;
    use crate::testing::TempDir;

    #[test]
    fn set_preferences_does_not_audit_disk_floor_when_cleanup_gate_conflicts() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();

        let _hold = core.cleanup_policy_gate.try_write().unwrap();
        let err = core
            .set_preferences(
                None,
                &BTreeMap::from([
                    (CREW_MIN_FREE_GB.to_owned(), json!(12)),
                    ("storage_cleanup".to_owned(), Value::Null),
                ]),
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::SettingsConflict), "{err:?}");
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(5));
        let audit = core.store.list_audit(None, 20).unwrap();
        assert!(
            audit.iter().all(|row| row.action != "crew.disk_floor.set"),
            "a conflicted batch must not emit a crew.disk_floor.set audit row"
        );
    }

    #[tokio::test]
    async fn scoped_preferences_enforces_disk_floor_non_clear_and_audit() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let root = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();

        let scoped = core
            .scoped_preferences(&ScopedPreferencesQuery {
                scope: ProjectScopesQuery::default(),
                keys: vec![CREW_MIN_FREE_GB.into()],
            })
            .await
            .unwrap();
        let revision = scoped.rows[0].revision.clone();

        let clear_err = core
            .change_scoped_preferences(&ScopedPreferencesChange {
                scope: ProjectScopesQuery::default(),
                membership_version: scoped.catalog.version.clone(),
                if_match: BTreeMap::from([(CREW_MIN_FREE_GB.into(), revision.clone())]),
                edits: BTreeMap::from([(CREW_MIN_FREE_GB.into(), PreferenceEdit::Inherit {})]),
            })
            .await
            .unwrap_err();
        assert!(matches!(
            &clear_err,
            CoreError::Invalid(message) if message == "Enter a number from 1 to 500."
        ));

        core.change_scoped_preferences(&ScopedPreferencesChange {
            scope: ProjectScopesQuery::default(),
            membership_version: scoped.catalog.version,
            if_match: BTreeMap::from([(CREW_MIN_FREE_GB.into(), revision)]),
            edits: BTreeMap::from([(
                CREW_MIN_FREE_GB.into(),
                PreferenceEdit::Set { value: json!(18) },
            )]),
        })
        .await
        .unwrap();
        assert_eq!(core.preference(CREW_MIN_FREE_GB, None).unwrap(), json!(18));
        let audit = core.store.list_audit(None, 20).unwrap();
        let row = audit
            .iter()
            .find(|row| row.action == "crew.disk_floor.set")
            .expect("scoped crew_min_free_gb update must be audited");
        assert_eq!(row.detail, json!({"gb": 18}));
    }
}

pub(super) fn scoped_edit_value(
    snapshot: &crate::store::scoped_settings::SettingsSnapshot,
    files: &scoped::Files,
    key: &str,
    project: Option<&str>,
    edit: &orbyn_contracts::PreferenceEdit,
) -> Result<Option<Value>> {
    use orbyn_contracts::PreferenceEdit as E;
    match edit {
        E::Set { value } => Ok(Some(scoped::set_value(
            snapshot, files, key, project, value,
        )?)),
        E::Inherit {} => Ok(None),
        E::SetDisabledEngine { engine, disabled } => {
            if key != "disabled_engines" {
                return Err(CoreError::Invalid(
                    "Provider edits apply only to disabled_engines.".into(),
                ));
            }
            let cur = scoped::resolved_views(snapshot, files, project)?
                .into_iter()
                .find(|v| v.key == key)
                .expect("key")
                .value;
            let mut list: Vec<String> = cur
                .as_array()
                .ok_or_else(|| CoreError::Invalid("disabled_engines is not a list.".into()))?
                .iter()
                .map(|v| {
                    v.as_str().map(ToOwned::to_owned).ok_or_else(|| {
                        CoreError::Invalid("disabled_engines contains a non-string.".into())
                    })
                })
                .collect::<Result<_>>()?;
            if *disabled && !list.iter().any(|e| e == engine) {
                list.push(engine.clone());
            } else if !*disabled {
                list.retain(|e| e != engine);
            }
            let next = Value::Array(list.into_iter().map(Value::String).collect());
            Ok(Some(scoped::set_value(
                snapshot, files, key, project, &next,
            )?))
        }
        E::AddProjectScript { .. }
        | E::UpdateProjectScript { .. }
        | E::RemoveProjectScript { .. } => Ok(Some(scoped::script_value(
            snapshot, files, key, project, edit,
        )?)),
        E::ResetOverrides { .. } => Err(CoreError::Invalid(
            "Choose explicit project overrides from All projects.".into(),
        )),
    }
}

#[cfg(test)]
#[path = "disabled_engines_tests.rs"]
mod disabled_engines_tests;
