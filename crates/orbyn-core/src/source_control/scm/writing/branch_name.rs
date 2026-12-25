//! Structured branch-name generation across static, semantic, and custom modes.

use std::path::Path;
use std::time::Duration;

use orbyn_scm::branch_names::{
    MAX_EXISTING_BRANCHES, Naming, NamingMode, branch_name, generation_prompt, is_valid_branch_name,
};
use orbyn_scm::commit_text::branch_reply;
use serde_json::json;

use super::candidate::{read_git, utf8};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::AuditRecord;

pub(crate) const BRANCH_NAME_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_CUSTOM_INSTRUCTIONS: &str =
    "Use a concise lowercase kebab-case branch name with a short prefix such as feat/ or fix/.";

async fn local_branches(cwd: &Path) -> Vec<String> {
    let Ok(raw) = read_git(
        cwd,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )
    .await
    else {
        return Vec::new();
    };
    let Ok(text) = utf8(raw) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(MAX_EXISTING_BRANCHES)
        .map(str::to_owned)
        .collect()
}

impl Core {
    /// Generates a branch name for `message` using the project's `branch_naming_mode`
    /// (`static`, `semantic`, or `custom`), `branch_name_prefix`, and `branch_name_instructions`.
    pub async fn generate_branch_name(
        &self,
        project_id: &str,
        engine: &str,
        model: Option<&str>,
        message: &str,
        actor: &str,
    ) -> Result<String> {
        let project = self.store.project(project_id)?;
        let message = message.trim();
        if message.is_empty() {
            return Err(CoreError::Invalid(
                "Enter a message to generate a branch name.".into(),
            ));
        }
        let text = |key: &str| -> Result<String> {
            Ok(self
                .preference(key, Some(project_id))?
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned())
        };
        let mode = NamingMode::parse(&text("branch_naming_mode")?);
        let prefix = text("branch_name_prefix")?;
        let existing = if project.is_git {
            local_branches(Path::new(&project.path)).await
        } else {
            Vec::new()
        };
        match mode {
            NamingMode::Static => {
                if is_valid_branch_name(message) {
                    Ok(branch_name(
                        &Naming {
                            mode: NamingMode::Static,
                            prefix,
                            custom: None,
                        },
                        None,
                        message,
                        &existing,
                    ))
                } else {
                    Ok(branch_name(
                        &Naming {
                            mode: NamingMode::Semantic,
                            prefix,
                            custom: None,
                        },
                        Some(message),
                        "change",
                        &existing,
                    ))
                }
            }
            NamingMode::Semantic => Ok(branch_name(
                &Naming {
                    mode: NamingMode::Semantic,
                    prefix,
                    custom: None,
                },
                Some(message),
                "change",
                &existing,
            )),
            NamingMode::Custom => {
                let instructions = text("branch_name_instructions")?;
                let effective = if instructions.is_empty() {
                    DEFAULT_CUSTOM_INSTRUCTIONS
                } else {
                    &instructions
                };
                self.request_custom_branch_name(
                    project_id, engine, model, None, effective, message, actor, "user",
                )
                .await
            }
        }
    }

    /// Shared custom branch-name generation via `driver.write_text` (or `one_shot` fallback),
    /// audited under `engine.one_shot` with `purpose: "branch_name"` and parsed via `branch_reply`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn request_custom_branch_name(
        &self,
        project_id: &str,
        engine: &str,
        explicit_model: Option<&str>,
        thread_model: Option<&str>,
        instructions: &str,
        message: &str,
        actor: &str,
        source: &str,
    ) -> Result<String> {
        self.check_engine_enabled(engine, project_id)?;
        let driver = self.engines.driver(engine)?;
        let uses_writing = driver.supports_writing();
        if !uses_writing && !driver.supports_one_shot() {
            return Err(CoreError::Unsupported(
                "This engine cannot generate a branch name.".into(),
            ));
        }
        let explicit_model = explicit_model
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned);
        let resolved_model = match explicit_model {
            Some(m) => Some(m),
            None => {
                self.resolve_writing_text_model(engine, project_id, thread_model)
                    .await?
            }
        };
        self.store.append_audit(&AuditRecord {
            actor: actor.into(),
            action: "engine.one_shot".into(),
            target: engine.to_owned(),
            decision: None,
            source: source.into(),
            thread_id: None,
            run_id: None,
            detail: json!({
                "purpose": "branch_name",
                "model": resolved_model,
                "project_id": project_id,
            }),
        })?;
        let prompt = generation_prompt(instructions, message);
        let call = async {
            if uses_writing {
                driver.write_text(&prompt, resolved_model.as_deref()).await
            } else {
                driver.one_shot(&prompt, resolved_model.as_deref()).await
            }
        };
        let reply = tokio::time::timeout(BRANCH_NAME_TIMEOUT, call)
            .await
            .map_err(|_| {
                CoreError::EngineUnavailable(
                    "The engine did not answer the branch-name prompt in time.".into(),
                )
            })??;
        branch_reply(&reply)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use orbyn_contracts::{AuthState, EngineCapabilities, EngineTier, PermissionMode};
    use serde_json::json;

    use super::*;
    use crate::agents::driver::{
        EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, RunHandle, RunSpec,
    };
    use crate::app::CoreConfig;
    use crate::store::NewProject;
    use crate::testing::TempDir;

    pub(in crate::source_control::scm::writing) struct FakeWritingDriver {
        pub(in crate::source_control::scm::writing) id: String,
        pub(in crate::source_control::scm::writing) writes: bool,
        pub(in crate::source_control::scm::writing) reply: String,
        pub(in crate::source_control::scm::writing) seen_prompt: Option<Arc<Mutex<Option<String>>>>,
    }

    #[async_trait]
    impl EngineDriver for FakeWritingDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: self.id.clone(),
                name: self.id.clone(),
                tier: EngineTier::Native,
                capabilities: EngineCapabilities {
                    permission_modes: PermissionMode::ALL.to_vec(),
                    ..Default::default()
                },
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: Some(PathBuf::from("fake")),
                auth: Some(AuthState::LoggedIn),
                ..EngineProbe::default()
            }
        }

        async fn start_run(
            &self,
            _spec: RunSpec,
            _events: tokio::sync::mpsc::Sender<EngineEvent>,
        ) -> Result<RunHandle> {
            Err(CoreError::Unsupported("unused".into()))
        }

        fn supports_one_shot(&self) -> bool {
            self.writes
        }

        fn supports_writing(&self) -> bool {
            self.writes
        }

        async fn write_text(&self, prompt: &str, _model: Option<&str>) -> Result<String> {
            if let Some(seen) = &self.seen_prompt {
                *seen.lock().unwrap() = Some(prompt.to_owned());
            }
            Ok(self.reply.clone())
        }
    }

    pub(in crate::source_control::scm::writing) fn setup(dir: &TempDir) -> (Core, String) {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.known_engine_ids = Some(Vec::new());
        let core = Core::open(config).unwrap();
        let proj_dir = dir.path().join("proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: proj_dir.to_str().unwrap(),
                name: "proj",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        (core, project.id)
    }

    #[tokio::test]
    async fn generate_branch_name_handles_static_semantic_and_custom_modes() {
        let dir = TempDir::new();
        let (core, project_id) = setup(&dir);
        core.engines.register(Arc::new(FakeWritingDriver {
            id: "writer".into(),
            writes: true,
            reply: r#"{"branch":"release/oauth-login"}"#.into(),
            seen_prompt: None,
        }));

        // Static mode (default).
        core.set_preferences(
            Some(&project_id),
            &BTreeMap::from([
                ("branch_naming_mode".into(), json!("static")),
                ("branch_name_prefix".into(), json!("feat")),
            ]),
        )
        .unwrap();
        let name = core
            .generate_branch_name(&project_id, "writer", None, "fix-login", "user")
            .await
            .unwrap();
        assert_eq!(name, "feat/fix-login");

        // Semantic mode.
        core.set_preferences(
            Some(&project_id),
            &BTreeMap::from([
                ("branch_naming_mode".into(), json!("semantic")),
                ("branch_name_prefix".into(), json!("eng")),
            ]),
        )
        .unwrap();
        let name = core
            .generate_branch_name(&project_id, "writer", None, "Add OAuth Login!", "user")
            .await
            .unwrap();
        assert_eq!(name, "eng/add-oauth-login");

        // Custom mode uses driver.write_text, parses JSON via branch_reply, and audits engine.one_shot.
        core.set_preferences(
            Some(&project_id),
            &BTreeMap::from([
                ("branch_naming_mode".into(), json!("custom")),
                (
                    "branch_name_instructions".into(),
                    json!("Prefix with release/"),
                ),
            ]),
        )
        .unwrap();
        let name = core
            .generate_branch_name(&project_id, "writer", Some("mini"), "Add OAuth", "alice")
            .await
            .unwrap();
        assert_eq!(name, "release/oauth-login");

        let audits = core.store.list_audit(None, 20).unwrap();
        assert!(audits.iter().any(|row| {
            row.action == "engine.one_shot"
                && row.target == "writer"
                && row.actor == "alice"
                && row.detail["purpose"] == "branch_name"
                && row.detail["model"] == "mini"
        }));

        // Model preference lookup errors must propagate instead of silently falling back.
        core.store
            .writer_for_test()
            .execute_batch("DROP TABLE settings")
            .unwrap();
        assert!(
            core.request_custom_branch_name(
                &project_id,
                "writer",
                None,
                None,
                "Prefix with release/",
                "Add OAuth",
                "alice",
                "user",
            )
            .await
            .is_err()
        );
    }
}
