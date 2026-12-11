//! Thread titles from a short engine call. Each call spends the person's engine
//! usage, so there are two ways in: the first message of a thread, unless
//! `auto_thread_titles` is off, and an explicit request.

use orbyn_contracts::Thread;
use serde_json::json;

use crate::agents::driver::EngineDriver;
use crate::agents::engines::EngineManager;
use crate::agents::text_models::text_model_for;
use crate::error::{CoreError, Result};
use crate::settings::preferences::stored_preference;
use crate::store::{AuditRecord, Store};

pub const NEW_THREAD_TITLE: &str = "New thread";
pub const AUTO_TITLES_SETTING: &str = "auto_thread_titles";

/// How much of a first message a title sees; the start names the task.
const FIRST_MESSAGE_CHARS: usize = 2_000;
const TITLE_MAX_CHARS: usize = 80;
const FALLBACK_TITLE_MAX_CHARS: usize = 60;

/// What a generated title is drawn from.
pub struct TitleCall<'a> {
    pub thread: &'a Thread,
    pub conversation: &'a str,
    pub actor: &'a str,
    pub source: &'a str,
}

/// Whether a thread in this project titles itself. An unknown project reads the
/// global value: scratch threads and the library have no project settings to win.
pub fn auto_titles_on(store: &Store, project_id: &str) -> bool {
    stored_preference(store, AUTO_TITLES_SETTING, Some(project_id))
        .or_else(|_| stored_preference(store, AUTO_TITLES_SETTING, None))
        .is_ok_and(|value| value == true)
}

/// What the first message of a thread gives a title to go on.
pub fn first_message(prompt: &str) -> String {
    prompt.chars().take(FIRST_MESSAGE_CHARS).collect()
}

/// Asks the engine for a title and saves it. A rename that lands while the engine
/// is answering wins, because the save names the title it replaces.
pub async fn generate_title(
    store: &Store,
    engines: &std::sync::Arc<EngineManager>,
    driver: &dyn EngineDriver,
    call: TitleCall<'_>,
) -> Result<bool> {
    let TitleCall {
        thread,
        conversation,
        actor,
        source,
    } = call;
    if !driver.supports_one_shot() {
        // An engine with no one-shot path is never called or audited; fall back
        // deterministically from the conversation when naming a new thread, and
        // return an explicit refusal on manual Regenerate title for already-titled threads.
        if source == "user" {
            if thread.title == NEW_THREAD_TITLE
                && let Some(title) = fallback_title(conversation)
            {
                return store.apply_generated_title(&thread.id, &thread.title, &title);
            }
            return Err(CoreError::Unsupported(
                "This engine does not support automatic title generation.".into(),
            ));
        }
        let Some(title) = fallback_title(conversation) else {
            return Ok(false);
        };
        return store.apply_generated_title(&thread.id, &thread.title, &title);
    }
    let own = crate::settings::preferences::stored_preference(
        store,
        "project_title_instructions",
        Some(&thread.project_id),
    )?;
    let instructions = own
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned);
    let prompt = format!(
        "Write a short title of at most eight words for this conversation. \
         Reply with only the title.{}\n\n<conversation>\n{conversation}\n</conversation>\n",
        instructions.map_or_else(String::new, |text| format!("\n\n{text}"))
    );
    let model = text_model_for(
        store,
        engines,
        &thread.engine,
        Some(&thread.project_id),
        thread.model.as_deref(),
    )
    .await
    .ok()
    .flatten()
    .map(|choice| choice.model);
    store.append_audit(&AuditRecord {
        actor: actor.to_owned(),
        action: "engine.one_shot".into(),
        target: thread.engine.clone(),
        decision: None,
        source: source.to_owned(),
        thread_id: Some(thread.id.clone()),
        run_id: None,
        detail: json!({ "purpose": "title", "model": model }),
    })?;
    let reply = driver.one_shot(&prompt, model.as_deref()).await?;
    let title = clean_title(&reply)
        .ok_or_else(|| CoreError::EngineUnavailable("The engine returned no title.".into()))?;
    if title == NEW_THREAD_TITLE {
        return Ok(false);
    }
    store.apply_generated_title(&thread.id, &thread.title, &title)
}

fn clean_title(reply: &str) -> Option<String> {
    let line = reply.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line.trim_matches(['"', '\'', '`', '#', '*', ' ']);
    let title: String = line.chars().take(TITLE_MAX_CHARS).collect();
    let title = title.trim().trim_end_matches('.').to_owned();
    (!title.is_empty()).then_some(title)
}

fn strip_markdown_prefix(line: &str) -> &str {
    let mut text = line.trim();
    loop {
        let stripped = text
            .trim_start_matches(['#', '>', '-', '*', '+'])
            .trim_start();
        if stripped.len() == text.len() {
            break;
        }
        text = stripped;
    }
    // Drop leading numbered list markers like `1. ` or `2) `.
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0
        && let Some(rest) = text[digits..].strip_prefix(['.', ')'])
        && rest.starts_with(char::is_whitespace)
    {
        text = rest.trim_start();
    }
    text.trim_matches(['"', '\'', '`', '*', '_', ' '])
}

fn truncate_on_word(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let slice: String = text.chars().take(max_chars).collect();
    let cut = slice
        .rfind(char::is_whitespace)
        .filter(|&at| at >= slice.len() / 3)
        .map_or(slice.as_str(), |at| &slice[..at]);
    cut.trim_end_matches([',', ':', ';', '-', '(', ' '])
        .to_owned()
}

/// Derives a concise deterministic title from the first meaningful line of a conversation
/// for engines without a one-shot path. Never calls an engine or audits usage.
pub(crate) fn fallback_title(conversation: &str) -> Option<String> {
    let mut in_fence = false;
    let raw = conversation.lines().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            return None;
        }
        if in_fence || trimmed.is_empty() {
            return None;
        }
        if trimmed.starts_with('<') && trimmed.ends_with('>') {
            return None;
        }
        let stripped = strip_markdown_prefix(trimmed);
        (!stripped.is_empty()).then_some(stripped)
    })?;
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated = truncate_on_word(&collapsed, FALLBACK_TITLE_MAX_CHARS);
    let title = clean_title(&truncated)?;
    (title != NEW_THREAD_TITLE).then_some(title)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use async_trait::async_trait;
    use orbyn_contracts::{AuthState, EngineCapabilities, EngineTier, PermissionMode};

    use super::*;
    use crate::agents::driver::{
        EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, RunHandle, RunSpec,
    };
    use crate::app::{Core, CoreConfig};
    use crate::store::{NewProject, NewThread};
    use crate::testing::TempDir;

    struct StubDriver {
        one_shot_reply: Option<String>,
    }

    #[async_trait]
    impl EngineDriver for StubDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: "stub".into(),
                name: "Stub".into(),
                tier: EngineTier::Acp,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    resume: false,
                    mcp: false,
                    sandbox: false,
                    managed: true,
                    skill_delivery: Vec::new(),
                    goal_control: false,
                    decline_feedback: false,
                    permission_modes: PermissionMode::ALL.to_vec(),
                },
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: Some(PathBuf::from("stub")),
                auth: Some(AuthState::Unknown),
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
            self.one_shot_reply.is_some()
        }

        async fn one_shot(&self, _prompt: &str, _model: Option<&str>) -> Result<String> {
            self.one_shot_reply
                .clone()
                .ok_or_else(|| CoreError::Unsupported("no one-shot".into()))
        }
    }

    fn test_core(dir: &TempDir) -> (Core, Thread) {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.known_engine_ids = Some(Vec::new());
        let absent = dir.path().join("absent-native");
        config.engines.claude_program = absent.join("claude").to_string_lossy().into_owned();
        config.engines.codex_program = absent.join("codex").to_string_lossy().into_owned();
        let core = Core::open(config).unwrap();
        let project_path = dir.path().join("project");
        std::fs::create_dir_all(&project_path).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: project_path.to_str().unwrap(),
                name: "demo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id,
                title: NEW_THREAD_TITLE.into(),
                engine: "stub".into(),
                model: None,
                cwd: project_path.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        (core, thread)
    }

    #[test]
    fn titles_lose_quotes_markup_and_extra_lines() {
        assert_eq!(
            clean_title("\n\"Fix the bug.\"\nmore").as_deref(),
            Some("Fix the bug")
        );
        assert_eq!(clean_title("## Heading").as_deref(), Some("Heading"));
        assert_eq!(clean_title("  \n \"\" "), None);
        assert_eq!(
            clean_title(&"x".repeat(200)).unwrap().len(),
            TITLE_MAX_CHARS
        );
    }

    #[test]
    fn a_first_message_is_cut_on_characters() {
        assert_eq!(
            first_message(&"é".repeat(5_000)).chars().count(),
            FIRST_MESSAGE_CHARS
        );
    }

    #[test]
    fn fallback_title_derives_clean_title_from_first_meaningful_line() {
        assert_eq!(
            fallback_title("## Fix ACP tool args bug.\n\nMore details").as_deref(),
            Some("Fix ACP tool args bug")
        );
        assert_eq!(
            fallback_title(
                "<context>\n```rust\nfn main() {}\n```\n1. Investigate ECONNREFUSED on OpenCode"
            )
            .as_deref(),
            Some("Investigate ECONNREFUSED on OpenCode")
        );
        let long = "Investigate why OpenCode ACP steer fails when cancelling a running prompt in long sessions";
        let derived = fallback_title(long).unwrap();
        assert!(
            derived.chars().count() <= FALLBACK_TITLE_MAX_CHARS,
            "{derived}"
        );
        assert!(!derived.ends_with(' '));
        assert_eq!(fallback_title("   \n\t  "), None);
        assert_eq!(fallback_title("New thread"), None);
    }

    #[tokio::test]
    async fn generate_title_uses_deterministic_fallback_without_auditing_when_one_shot_unsupported()
    {
        let dir = TempDir::new();
        let (core, thread) = test_core(&dir);
        let driver = StubDriver {
            one_shot_reply: None,
        };
        let changed = generate_title(
            &core.store,
            &core.engines,
            &driver,
            TitleCall {
                thread: &thread,
                conversation: "Investigate ACP ECONNREFUSED transport retries\nmore details",
                actor: "system:title",
                source: "system",
            },
        )
        .await
        .unwrap();
        assert!(changed);
        let updated = core.store.thread(&thread.id).unwrap();
        assert_eq!(
            updated.title,
            "Investigate ACP ECONNREFUSED transport retries"
        );
        let audit = core.store.list_audit(Some(&thread.id), 50).unwrap();
        assert!(
            !audit.iter().any(|row| row.action == "engine.one_shot"),
            "fallback title must not write an engine.one_shot audit row: {audit:?}"
        );

        // Explicit Regenerate title on an already-titled thread whose engine lacks one-shot
        // returns Unsupported instead of silently succeeding as a no-op.
        let err = generate_title(
            &core.store,
            &core.engines,
            &driver,
            TitleCall {
                thread: &updated,
                conversation: "Investigate ACP ECONNREFUSED transport retries",
                actor: "local",
                source: "user",
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CoreError::Unsupported(_)), "{err:?}");
    }

    #[tokio::test]
    async fn generate_title_uses_one_shot_and_audits_when_supported() {
        let dir = TempDir::new();
        let (core, thread) = test_core(&dir);
        let driver = StubDriver {
            one_shot_reply: Some("\"Fix ACP transport errors.\"".into()),
        };
        let changed = generate_title(
            &core.store,
            &core.engines,
            &driver,
            TitleCall {
                thread: &thread,
                conversation: "ECONNREFUSED when running OpenCode",
                actor: "system:title",
                source: "system",
            },
        )
        .await
        .unwrap();
        assert!(changed);
        assert_eq!(
            core.store.thread(&thread.id).unwrap().title,
            "Fix ACP transport errors"
        );
        let audit = core.store.list_audit(Some(&thread.id), 50).unwrap();
        assert!(audit.iter().any(|row| row.action == "engine.one_shot"));
    }
}
