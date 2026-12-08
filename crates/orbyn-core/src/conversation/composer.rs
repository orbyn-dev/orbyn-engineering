//! What a message needs before it can be sent: attachments and their limits,
//! mention lookups and the slash command list. Attachments live in app data,
//! never in a target.

use std::path::{Path, PathBuf};

use orbyn_contracts::{
    Attachment, AttachmentSource, EngineTier, Mentions, SlashCommand, ThreadMention,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::git;
use crate::tools::claude_skills::{self, ClaudeSkill};
use crate::tools::pi_skills::{self, PiSkill};
use crate::util::{new_id, now};

pub const MAX_PROMPT_CHARS: usize = 120_000;
pub const MAX_ATTACHMENTS: usize = 100;
pub const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_IMAGES_TOTAL: u64 = 80 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_SOURCE_APP_NAME_CHARS: usize = 255;
pub const MAX_SOURCE_WINDOW_TITLE_CHARS: usize = 1_000;
pub const MAX_SOURCE_APP_ID_CHARS: usize = 255;
pub const MAX_SOURCE_ACCESSIBLE_TEXT_CHARS: usize = 32_000;
pub const MAX_SOURCE_CAPTURED_AT_CHARS: usize = 64;
const MAX_FILE_RESULTS: usize = 50;
const MAX_THREAD_RESULTS: usize = 20;
const MAX_WALKED_FILES: usize = 50_000;
const MAX_COMMAND_FILES: usize = 500;

pub fn check_prompt(prompt: &str) -> Result<()> {
    if prompt.trim().is_empty() {
        return Err(CoreError::Invalid("Enter a prompt to start a run.".into()));
    }
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(CoreError::Invalid(format!(
            "Messages can be up to {MAX_PROMPT_CHARS} characters."
        )));
    }
    Ok(())
}

fn is_image(mime: &str) -> bool {
    mime.starts_with("image/")
}

fn unsupported_source_type() -> CoreError {
    CoreError::Refused {
        status: 422,
        code: "unsupported_type",
        message: "Only an image can carry a Snap Shot source.".into(),
        detail: serde_json::Value::Null,
    }
}

/// Checks an attachment source against its limits, counted in characters.
fn check_source(source: &AttachmentSource) -> Result<()> {
    let AttachmentSource::SnapShot {
        captured_at,
        app_name,
        window_title,
        app_id,
        accessible_text,
    } = source;
    if app_name.is_empty() {
        return Err(CoreError::Invalid(
            "Give the Snap Shot its app's name.".into(),
        ));
    }
    if captured_at.is_empty() {
        return Err(CoreError::Invalid(
            "The Snap Shot's captured time is missing.".into(),
        ));
    }
    let fields: [(&'static str, &str, usize); 5] = [
        ("app_name", app_name.as_str(), MAX_SOURCE_APP_NAME_CHARS),
        (
            "window_title",
            window_title.as_str(),
            MAX_SOURCE_WINDOW_TITLE_CHARS,
        ),
        (
            "app_id",
            app_id.as_deref().unwrap_or_default(),
            MAX_SOURCE_APP_ID_CHARS,
        ),
        (
            "accessible_text",
            accessible_text.as_deref().unwrap_or_default(),
            MAX_SOURCE_ACCESSIBLE_TEXT_CHARS,
        ),
        (
            "captured_at",
            captured_at.as_str(),
            MAX_SOURCE_CAPTURED_AT_CHARS,
        ),
    ];
    for (field, text, limit) in fields {
        if text.chars().count() > limit {
            return Err(CoreError::SourceTooLarge { field, limit });
        }
    }
    Ok(())
}

/// The file name alone, so a name cannot steer where the upload lands.
pub(crate) fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "attachment".to_owned()
    } else {
        trimmed.chars().take(200).collect()
    }
}

fn check_limits(existing: &[Attachment], mime: &str, size: u64) -> Result<()> {
    if existing.len() >= MAX_ATTACHMENTS {
        return Err(CoreError::Invalid(
            "A thread can hold 100 attachments.".into(),
        ));
    }
    if is_image(mime) {
        if size > MAX_IMAGE_BYTES {
            return Err(CoreError::Invalid("Images can be up to 10 MiB.".into()));
        }
        let total: u64 = existing
            .iter()
            .filter(|attachment| is_image(&attachment.mime))
            .map(|attachment| attachment.size)
            .sum();
        if total + size > MAX_IMAGES_TOTAL {
            return Err(CoreError::Invalid("Images can total up to 80 MiB.".into()));
        }
    } else if size > MAX_FILE_BYTES {
        return Err(CoreError::Invalid("Files can be up to 50 MiB.".into()));
    }
    Ok(())
}

impl Core {
    fn attachments_dir(&self) -> PathBuf {
        self.config.data_dir.join("attachments")
    }

    /// Stores an upload. The record exists only once the bytes are in place, so a
    /// message can never reference a half-written file.
    pub fn add_attachment(
        &self,
        thread_id: &str,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<Attachment> {
        self.store.thread(thread_id)?;
        let existing: Vec<Attachment> = self
            .store
            .list_attachments(thread_id)?
            .into_iter()
            .map(|(attachment, _)| attachment)
            .collect();
        check_limits(&existing, mime, bytes.len() as u64)?;
        let id = new_id();
        let name = safe_name(name);
        let dir = self.attachments_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{id}-{name}"));
        let partial = dir.join(format!("{id}.partial"));
        std::fs::write(&partial, bytes)?;
        std::fs::rename(&partial, &path)?;
        let attachment = Attachment {
            id,
            thread_id: thread_id.to_owned(),
            name,
            mime: mime.to_owned(),
            size: bytes.len() as u64,
            created_at: now(),
            source: None,
        };
        if let Err(error) = self
            .store
            .add_attachment(&attachment, &path.to_string_lossy())
        {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        Ok(attachment)
    }

    pub fn remove_attachment(&self, id: &str) -> Result<()> {
        let path = self.store.remove_attachment(id)?;
        let _ = std::fs::remove_file(path);
        Ok(())
    }

    /// The route that serves an attachment's bytes, for `POST /api/assets/url`. The store's
    /// own record and stored file are the existence rule, so a removed, unknown or missing
    /// id is not found; the route is the content route the owner already serves and keeps
    /// its rule, including that an attachment answers by id with no project in the path.
    pub fn attachment_url(&self, id: &str) -> Result<String> {
        let (_, path) = self.store.attachment(id)?;
        if !std::fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
            return Err(CoreError::NotFound("attachment".into()));
        }
        Ok(format!("/api/attachments/{id}/content"))
    }

    /// Keeps what the page knows about an image's origin, before it is sent. An attachment a
    /// queued message or a run already names is no longer a draft, so it answers like an
    /// unknown one.
    pub fn set_attachment_source(
        &self,
        attachment_id: &str,
        source: AttachmentSource,
    ) -> Result<Attachment> {
        let (attachment, _) = self.store.attachment(attachment_id)?;
        if self
            .store
            .attachment_is_sent(attachment_id, &attachment.thread_id)?
        {
            return Err(CoreError::NotFound("attachment".into()));
        }
        if !is_image(&attachment.mime) {
            return Err(unsupported_source_type());
        }
        check_source(&source)?;
        self.store.set_attachment_source(attachment_id, &source)?;
        Ok(self.store.attachment(attachment_id)?.0)
    }

    pub async fn mentions(&self, thread_id: &str, query: &str) -> Result<Mentions> {
        let thread = self.store.thread(thread_id)?;
        let needle = query.to_lowercase();
        let driver = self.engines.driver(&thread.engine)?;
        let route = self.skills.route(
            &driver.descriptor().capabilities.skill_delivery,
            thread.skill_profile.as_deref(),
        );
        // A library still being set up has no skills, but files still resolve.
        let mut skills: Vec<String> = route
            .map(|route| route.selection)
            .unwrap_or_default()
            .into_iter()
            .filter(|name| name.to_lowercase().contains(&needle))
            .collect();
        let trusted = self
            .store
            .project(&thread.project_id)
            .is_ok_and(|project| project.trusted);
        for (name, _) in self.engine_skills(&driver.family(), Path::new(&thread.cwd), trusted) {
            if name.to_lowercase().contains(&needle) && !skills.contains(&name) {
                skills.push(name);
            }
        }
        let threads = self
            .store
            .list_threads(Some(&thread.project_id), false)?
            .into_iter()
            .filter(|other| other.id != thread.id)
            .filter(|other| other.title.to_lowercase().contains(&needle))
            .take(MAX_THREAD_RESULTS)
            .map(|other| ThreadMention {
                id: other.id,
                title: other.title,
            })
            .collect();
        Ok(Mentions {
            skills,
            files: matching_files(Path::new(&thread.cwd), &needle).await,
            threads,
        })
    }

    /// What `/` can offer here: the commands Orbyn handles, the commands the
    /// engine reported at its last start, and custom command files, which are
    /// only listed and never run by Orbyn. `with_skills` adds the library skills.
    pub async fn slash_commands(
        &self,
        thread_id: &str,
        with_skills: bool,
    ) -> Result<Vec<SlashCommand>> {
        let thread = self.store.thread(thread_id)?;
        // Asking for the list also fills in commands and agents for an engine that
        // has not had a session yet. A failure just leaves what is stored.
        self.engines.models(&thread.engine, false).await?;
        let driver = self.engines.driver(&thread.engine)?;
        let descriptor = driver.descriptor();
        let native = descriptor.tier == EngineTier::Native;
        let family = driver.family();
        let trusted = self
            .store
            .project(&thread.project_id)
            .is_ok_and(|project| project.trusted);
        let mut commands = Vec::new();
        let mut push = |name: &str, description: &str, source: &str| {
            if !commands.iter().any(|c: &SlashCommand| c.name == name) {
                commands.push(SlashCommand {
                    name: name.to_owned(),
                    description: description.to_owned(),
                    source: source.to_owned(),
                });
            }
        };
        let supports_orbyn_compact =
            native || matches!(family.as_str(), "pi" | "kiro" | "muse" | "cursor");
        if supports_orbyn_compact {
            push(
                "compact",
                "Summarize the conversation to free up context",
                "orbyn",
            );
        }
        if native {
            push(
                "goal",
                "Keep working across turns until this is true",
                "orbyn",
            );
        }
        push("usage-limits", "Show what is left of your limits", "orbyn");
        let is_fx = family == "fx" || thread.engine == "fx";
        for (name, description) in self.store.engine_commands(&thread.engine)? {
            if is_fx && name == "compact" {
                continue;
            }
            push(&name, &description, "engine");
        }
        for agent in self.store.engine_agents(&thread.engine)? {
            push(&agent.name, &agent.description, "agent");
        }
        let base = self.workspace.root().ok();
        for folder in command_folders(&family, Path::new(&thread.cwd), base.as_deref(), trusted) {
            for (name, description) in command_files(&folder) {
                push(&name, &description, "engine");
            }
        }
        if with_skills {
            let route = self.skills.route(
                &descriptor.capabilities.skill_delivery,
                thread.skill_profile.as_deref(),
            );
            for name in route.map(|route| route.selection).unwrap_or_default() {
                push(&name, "Library skill", "skill");
            }
            for (name, description) in self.engine_skills(&family, Path::new(&thread.cwd), trusted)
            {
                push(&name, &description, "skill");
            }
        }
        Ok(commands)
    }

    fn engine_skills(&self, family: &str, checkout: &Path, trusted: bool) -> Vec<(String, String)> {
        match family {
            "claude" => self
                .claude_skills(checkout)
                .into_iter()
                .map(|skill| (skill.name, skill.description))
                .collect(),
            "pi" => self
                .pi_skills(checkout, trusted)
                .into_iter()
                .map(|skill| (skill.name, skill.description))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The Claude CLI's own skills for this thread: its config directory, the start
    /// folder (the checkout) and the library it adds. Discovery reads only; the CLI
    /// loads them.
    fn claude_skills(&self, checkout: &Path) -> Vec<ClaudeSkill> {
        let Ok(base) = self.workspace.root() else {
            return Vec::new();
        };
        let Some(config) = claude_skills::config_dir(&base) else {
            return Vec::new();
        };
        let plugin_cache = std::env::var_os(claude_skills::PLUGIN_CACHE_ENV).map(PathBuf::from);
        claude_skills::discover(&config, checkout, &base, plugin_cache.as_deref())
    }

    /// Pi's own skills for this thread: `$PI_CODING_AGENT_DIR/skills` (or
    /// `~/.pi/agent/skills`), `~/.agents/skills`, and — only when `trusted` is true —
    /// `<checkout>/.pi/skills` and `<checkout>/.agents/skills`.
    fn pi_skills(&self, checkout: &Path, trusted: bool) -> Vec<PiSkill> {
        let base = self.workspace.root().ok();
        let agent_dir = pi_skills::agent_dir(base.as_deref());
        let home = claude_skills::home();
        pi_skills::discover(agent_dir.as_deref(), home.as_deref(), checkout, trusted)
    }
}

/// Where this engine keeps custom commands. Target files are only read.
fn command_folders(
    engine: &str,
    checkout: &Path,
    base: Option<&Path>,
    trusted: bool,
) -> Vec<PathBuf> {
    let dir = |name: &str, fallback: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| claude_skills::home().map(|home| home.join(fallback)))
    };
    match engine {
        "claude" => [
            Some(checkout.join(".claude/commands")),
            dir("CLAUDE_CONFIG_DIR", ".claude").map(|base| base.join("commands")),
        ]
        .into_iter()
        .flatten()
        .collect(),
        "codex" => dir("CODEX_HOME", ".codex")
            .map(|base| base.join("prompts"))
            .into_iter()
            .collect(),
        "pi" => command_folders_for_pi(checkout, trusted, pi_skills::agent_dir(base)),
        _ => Vec::new(),
    }
}

fn command_folders_for_pi(
    checkout: &Path,
    trusted: bool,
    agent_dir: Option<PathBuf>,
) -> Vec<PathBuf> {
    trusted
        .then(|| checkout.join(".pi/prompts"))
        .into_iter()
        .chain(agent_dir.map(|dir| dir.join("prompts")))
        .collect()
}

/// `name.md` files with the `description:` line of their front matter, sorted.
fn command_files(folder: &Path) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(String, String)> = entries
        .flatten()
        .take(MAX_COMMAND_FILES)
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("md") {
                return None;
            }
            let name = path.file_stem()?.to_str()?.to_owned();
            Some((name, front_matter_description(&path).unwrap_or_default()))
        })
        .collect();
    found.sort();
    found
}

fn front_matter_description(path: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(path).ok()?;
    let mut lines = BufReader::new(file)
        .lines()
        .take(20)
        .map_while(|line| line.ok());
    if lines.next()?.trim() != "---" {
        return None;
    }
    lines
        .take_while(|line| line.trim() != "---")
        .find_map(|line| {
            line.strip_prefix("description:")
                .map(|text| text.trim().trim_matches(['"', '\'']).to_owned())
        })
}

/// Lower is better: a name match beats a path match, a prefix beats a substring,
/// and a shorter path breaks the tie.
fn match_rank(path: &str, needle: &str) -> Option<(u8, usize)> {
    let lower = path.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let tier = if needle.is_empty() {
        3
    } else if name == needle {
        0
    } else if name.starts_with(needle) {
        1
    } else if name.contains(needle) {
        2
    } else if lower.contains(needle) {
        3
    } else {
        return None;
    };
    Some((tier, path.len()))
}

fn rank_files(paths: impl Iterator<Item = String>, needle: &str) -> Vec<String> {
    let mut ranked: Vec<((u8, usize), String)> = paths
        .filter_map(|path| Some((match_rank(&path, needle)?, path)))
        .collect();
    ranked.sort();
    ranked
        .into_iter()
        .take(MAX_FILE_RESULTS)
        .map(|(_, path)| path)
        .collect()
}

/// A bounded walk for a folder Git does not track.
fn walk_files(root: &Path) -> Vec<String> {
    const SKIPPED: &[&str] = &[".git", "node_modules", "target", "dist", "build"];
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if found.len() >= MAX_WALKED_FILES {
                return found;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !SKIPPED.contains(&name) {
                    folders.push(entry.path());
                }
            } else if kind.is_file()
                && let Ok(relative) = entry.path().strip_prefix(root)
            {
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found
}

/// Tracked and untracked paths, ignoring what the repository ignores.
async fn matching_files(checkout: &Path, needle: &str) -> Vec<String> {
    let listing = git(
        checkout,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )
    .await;
    match listing {
        Ok(listing) => rank_files(
            listing
                .split(|byte| *byte == 0)
                .filter(|path| !path.is_empty())
                .map(|path| String::from_utf8_lossy(path).into_owned()),
            needle,
        ),
        Err(_) => {
            let root = checkout.to_path_buf();
            let walked = tokio::task::spawn_blocking(move || walk_files(&root))
                .await
                .unwrap_or_default();
            rank_files(walked.into_iter(), needle)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use orbyn_contracts::{AgUiEvent, AttachmentSource, ModelSelection};

    fn stored(mime: &str, size: u64) -> Attachment {
        Attachment {
            id: "a".into(),
            thread_id: "t".into(),
            name: "n".into(),
            mime: mime.into(),
            size,
            created_at: String::new(),
            source: None,
        }
    }

    #[test]
    fn file_matches_rank_names_above_paths() {
        let paths = [
            "src/app/main.rs",
            "main.rs",
            "docs/main-notes.md",
            "maintainers/a",
        ];
        let ranked = rank_files(paths.iter().map(|path| (*path).to_owned()), "main.rs");
        assert_eq!(ranked, ["main.rs", "src/app/main.rs"]);
        let ranked = rank_files(paths.iter().map(|path| (*path).to_owned()), "main");
        assert_eq!(ranked[0], "main.rs");
        assert_eq!(ranked.last().unwrap(), "maintainers/a");
    }

    #[test]
    fn command_files_keep_their_front_matter_description() {
        let dir = std::env::temp_dir().join(new_id());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("ship.md"),
            "---\ndescription: \"Ship it\"\n---\nbody",
        )
        .unwrap();
        std::fs::write(dir.join("plain.md"), "no front matter").unwrap();
        std::fs::write(dir.join("notes.txt"), "not a command").unwrap();
        assert_eq!(
            command_files(&dir),
            [
                ("plain".to_owned(), String::new()),
                ("ship".to_owned(), "Ship it".to_owned())
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn prompt_limit_counts_characters_not_bytes() {
        assert!(check_prompt(&"é".repeat(MAX_PROMPT_CHARS)).is_ok());
        assert!(check_prompt(&"x".repeat(MAX_PROMPT_CHARS + 1)).is_err());
        assert!(check_prompt("   ").is_err());
    }

    #[test]
    fn limits_follow_kind_and_totals() {
        assert!(check_limits(&[], "image/png", MAX_IMAGE_BYTES).is_ok());
        assert!(check_limits(&[], "image/png", MAX_IMAGE_BYTES + 1).is_err());
        assert!(check_limits(&[], "text/plain", MAX_FILE_BYTES).is_ok());
        assert!(check_limits(&[], "text/plain", MAX_FILE_BYTES + 1).is_err());
        let images = vec![stored("image/png", MAX_IMAGE_BYTES); 8];
        assert!(check_limits(&images, "image/png", 1).is_err());
        assert!(check_limits(&images, "text/plain", 1).is_ok());
        let full = vec![stored("text/plain", 1); MAX_ATTACHMENTS];
        assert!(check_limits(&full, "text/plain", 1).is_err());
    }

    #[test]
    fn names_cannot_steer_the_path() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name(r"C:\x\report.pdf"), "report.pdf");
        assert_eq!(safe_name(".."), "attachment");
        assert_eq!(safe_name(""), "attachment");
        assert_eq!(safe_name(".hidden"), "hidden");
    }

    struct SourceFixture {
        core: Core,
        thread: String,
        _dir: TempDir,
    }

    fn source_fixture() -> SourceFixture {
        let dir = TempDir::new();
        let mut config =
            crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: "/repo",
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "t").unwrap();
        let thread = core
            .store
            .create_thread(crate::store::NewThread {
                project_id: project.id,
                title: "t".into(),
                engine: "script".into(),
                model: None,
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        SourceFixture {
            _dir: dir,
            core,
            thread: thread.id,
        }
    }

    impl SourceFixture {
        fn image(&self) -> Attachment {
            self.core
                .add_attachment(&self.thread, "shot.png", "image/png", b"png")
                .unwrap()
        }
    }

    fn snap_shot(app_name: &str, title: &str, text: Option<&str>) -> AttachmentSource {
        AttachmentSource::SnapShot {
            captured_at: "2026-11-22T10:00:00Z".into(),
            app_name: app_name.into(),
            window_title: title.into(),
            app_id: Some("com.example.app".into()),
            accessible_text: text.map(str::to_owned),
        }
    }

    #[test]
    fn a_source_is_saved_and_replaces_the_one_before_it() {
        let f = source_fixture();
        let image = f.image();
        let first = snap_shot("Notes", "Weekly plan", Some("buy milk"));
        let saved = f
            .core
            .set_attachment_source(&image.id, first.clone())
            .unwrap();
        assert_eq!(saved.source, Some(first));

        let replacement = snap_shot("Browser", "Docs", None);
        let saved = f
            .core
            .set_attachment_source(&image.id, replacement.clone())
            .unwrap();
        assert_eq!(saved.source, Some(replacement));
    }

    #[test]
    fn an_unknown_attachment_is_not_found() {
        let f = source_fixture();
        assert!(matches!(
            f.core
                .set_attachment_source("missing", snap_shot("Notes", "Plan", None)),
            Err(CoreError::NotFound(what)) if what == "attachment"
        ));
    }

    #[test]
    fn only_an_image_takes_a_source() {
        let f = source_fixture();
        let file = f
            .core
            .add_attachment(&f.thread, "notes.txt", "text/plain", b"hi")
            .unwrap();
        assert!(matches!(
            f.core
                .set_attachment_source(&file.id, snap_shot("Notes", "Plan", None)),
            Err(CoreError::Refused {
                status: 422,
                code: "unsupported_type",
                ..
            })
        ));
    }

    #[test]
    fn an_attachment_a_queued_message_names_is_already_sent() {
        let f = source_fixture();
        let image = f.image();
        f.core
            .store
            .enqueue(
                &f.thread,
                "later",
                std::slice::from_ref(&image.id),
                &ModelSelection::default(),
            )
            .unwrap();
        assert!(matches!(
            f.core
                .set_attachment_source(&image.id, snap_shot("Notes", "Plan", None)),
            Err(CoreError::NotFound(what)) if what == "attachment"
        ));
    }

    #[test]
    fn an_attachment_a_sent_run_names_is_already_sent() {
        let f = source_fixture();
        let image = f.image();
        f.core
            .store
            .append_thread_event(
                &f.thread,
                &AgUiEvent::Custom {
                    name: "user.attachments".into(),
                    value: serde_json::json!({ "attachments": [{ "id": image.id.clone() }] }),
                },
            )
            .unwrap();
        assert!(matches!(
            f.core
                .set_attachment_source(&image.id, snap_shot("Notes", "Plan", None)),
            Err(CoreError::NotFound(what)) if what == "attachment"
        ));
    }

    #[test]
    fn the_source_limits_count_characters() {
        let f = source_fixture();
        let image = f.image();
        assert!(
            f.core
                .set_attachment_source(
                    &image.id,
                    AttachmentSource::SnapShot {
                        captured_at: "x".repeat(64),
                        app_name: "é".repeat(255),
                        window_title: "t".repeat(1000),
                        app_id: Some("a".repeat(255)),
                        accessible_text: Some("x".repeat(32_000)),
                    },
                )
                .is_ok()
        );
        for (source, field, limit) in [
            (
                AttachmentSource::SnapShot {
                    captured_at: "2026-11-22T10:00:00Z".into(),
                    app_name: "a".repeat(256),
                    window_title: String::new(),
                    app_id: None,
                    accessible_text: None,
                },
                "app_name",
                255,
            ),
            (
                AttachmentSource::SnapShot {
                    captured_at: "2026-11-22T10:00:00Z".into(),
                    app_name: "Notes".into(),
                    window_title: "a".repeat(1001),
                    app_id: None,
                    accessible_text: None,
                },
                "window_title",
                1000,
            ),
            (
                AttachmentSource::SnapShot {
                    captured_at: "2026-11-22T10:00:00Z".into(),
                    app_name: "Notes".into(),
                    window_title: String::new(),
                    app_id: Some("a".repeat(256)),
                    accessible_text: None,
                },
                "app_id",
                255,
            ),
            (
                AttachmentSource::SnapShot {
                    captured_at: "2026-11-22T10:00:00Z".into(),
                    app_name: "Notes".into(),
                    window_title: String::new(),
                    app_id: None,
                    accessible_text: Some("a".repeat(32_001)),
                },
                "accessible_text",
                32_000,
            ),
            (
                AttachmentSource::SnapShot {
                    captured_at: "a".repeat(65),
                    app_name: "Notes".into(),
                    window_title: String::new(),
                    app_id: None,
                    accessible_text: None,
                },
                "captured_at",
                64,
            ),
        ] {
            assert!(matches!(
                f.core.set_attachment_source(&image.id, source),
                Err(CoreError::SourceTooLarge {
                    field: found,
                    limit: max,
                }) if found == field && max == limit
            ));
        }
    }

    #[test]
    fn an_empty_app_name_or_capture_time_is_invalid() {
        let f = source_fixture();
        let image = f.image();
        for source in [
            snap_shot("", "Plan", None),
            AttachmentSource::SnapShot {
                captured_at: String::new(),
                app_name: "Notes".into(),
                window_title: "Plan".into(),
                app_id: None,
                accessible_text: None,
            },
        ] {
            assert!(matches!(
                f.core.set_attachment_source(&image.id, source),
                Err(CoreError::Invalid(_))
            ));
        }
    }

    #[test]
    fn pi_command_folders_gate_checkout_prompts_on_trust() {
        let checkout = Path::new("/repo");
        let agent = PathBuf::from("/people/ana/.pi/agent");
        assert_eq!(
            command_folders_for_pi(checkout, true, Some(agent.clone())),
            vec![
                PathBuf::from("/repo/.pi/prompts"),
                PathBuf::from("/people/ana/.pi/agent/prompts"),
            ]
        );
        assert_eq!(
            command_folders_for_pi(checkout, false, Some(agent)),
            vec![PathBuf::from("/people/ana/.pi/agent/prompts")]
        );
        assert!(command_folders_for_pi(checkout, false, None).is_empty());
    }

    fn write_pi_skill(root: &Path, name: &str, description: &str) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {description}\n---\n"),
        )
        .unwrap();
    }

    async fn pi_composer_fixture(trusted: bool) -> (TempDir, Core, String, PathBuf) {
        let dir = TempDir::new();
        let lib = crate::testing::library(&dir.path().join("library"));
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let mut config = crate::app::CoreConfig::new(data, "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.engine_host = crate::agents::driver::host::HostConfig::from_env(
            Some("/nonexistent/orbyn-engine-host".into()),
            Some("0"),
        )
        .map(|host| host.with_pi(Some("1")));
        let core = Core::open(config).unwrap();
        if core.engines.driver("pi").is_err() {
            core.store
                .save_custom_engine(
                    &orbyn_contracts::CustomEngine {
                        id: "pi".into(),
                        name: "Pi".into(),
                        tier: EngineTier::Acp,
                        target: "pi".into(),
                        args: Vec::new(),
                    },
                    "t",
                )
                .unwrap();
        }
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(lib.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let checkout = dir.path().join("checkout");
        std::fs::create_dir_all(&checkout).unwrap();
        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: &checkout.to_string_lossy(),
                name: "checkout",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        if trusted {
            core.store.trust_project(&project.id, "t").unwrap();
        }
        let thread = core
            .store
            .create_thread(crate::store::NewThread {
                project_id: project.id,
                title: "pi-thread".into(),
                engine: "pi".into(),
                model: None,
                cwd: checkout.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        (dir, core, thread.id, checkout)
    }

    fn seed_pi_checkout_assets(checkout: &Path) {
        // Collides with library skill `how`; library must win without duplicating.
        write_pi_skill(&checkout.join(".pi/skills"), "how", "Repo pi shadow");
        write_pi_skill(
            &checkout.join(".pi/skills"),
            "i48-shared-skill",
            "From repo pi",
        );
        write_pi_skill(
            &checkout.join(".agents/skills"),
            "i48-shared-skill",
            "From repo agents",
        );
        write_pi_skill(
            &checkout.join(".agents/skills"),
            "i48-agent-skill",
            "Only in repo agents",
        );
        let prompts = checkout.join(".pi/prompts");
        std::fs::create_dir_all(&prompts).unwrap();
        std::fs::write(
            prompts.join("i48-review.md"),
            "---\ndescription: Review staged diff\n---\nReview the diff.\n",
        )
        .unwrap();
    }

    #[tokio::test]
    async fn pi_thread_offers_compact_prompts_and_deduped_skills_when_trusted() {
        let (_dir, core, thread, checkout) = pi_composer_fixture(true).await;
        seed_pi_checkout_assets(&checkout);

        let all_mentions = core.mentions(&thread, "").await.unwrap();
        assert_eq!(
            all_mentions
                .skills
                .iter()
                .filter(|name| name.as_str() == "how")
                .count(),
            1,
            "{all_mentions:?}"
        );
        assert_eq!(
            all_mentions
                .skills
                .iter()
                .filter(|name| name.as_str() == "i48-shared-skill")
                .count(),
            1,
            "{all_mentions:?}"
        );
        assert!(
            all_mentions.skills.contains(&"i48-agent-skill".to_owned()),
            "{all_mentions:?}"
        );

        let filtered = core.mentions(&thread, "i48-agent").await.unwrap();
        assert_eq!(filtered.skills, ["i48-agent-skill"]);

        let commands_no_skills = core.slash_commands(&thread, false).await.unwrap();
        assert!(
            commands_no_skills
                .iter()
                .any(|c| c.name == "compact" && c.source == "orbyn"),
            "{commands_no_skills:?}"
        );
        assert!(
            !commands_no_skills.iter().any(|c| c.name == "goal"),
            "{commands_no_skills:?}"
        );
        assert!(
            commands_no_skills.iter().any(|c| c.name == "i48-review"
                && c.source == "engine"
                && c.description == "Review staged diff"),
            "{commands_no_skills:?}"
        );
        assert!(
            !commands_no_skills.iter().any(|c| c.source == "skill"),
            "{commands_no_skills:?}"
        );

        let commands_with_skills = core.slash_commands(&thread, true).await.unwrap();
        let how: Vec<_> = commands_with_skills
            .iter()
            .filter(|c| c.name == "how")
            .collect();
        assert_eq!(how.len(), 1, "{how:?}");
        assert_eq!(how[0].description, "Library skill");
        assert_eq!(how[0].source, "skill");

        let shared: Vec<_> = commands_with_skills
            .iter()
            .filter(|c| c.name == "i48-shared-skill")
            .collect();
        assert_eq!(shared.len(), 1, "{shared:?}");
        assert_eq!(shared[0].description, "From repo pi");
        assert_eq!(shared[0].source, "skill");

        assert!(
            commands_with_skills
                .iter()
                .any(|c| c.name == "i48-agent-skill"
                    && c.source == "skill"
                    && c.description == "Only in repo agents"),
            "{commands_with_skills:?}"
        );
    }

    #[tokio::test]
    async fn pi_thread_in_untrusted_checkout_omits_repo_skills_and_prompts() {
        let (_dir, core, thread, checkout) = pi_composer_fixture(false).await;
        seed_pi_checkout_assets(&checkout);

        let mentions = core.mentions(&thread, "").await.unwrap();
        assert!(mentions.skills.contains(&"how".to_owned()), "{mentions:?}");
        assert!(
            !mentions.skills.contains(&"i48-shared-skill".to_owned()),
            "{mentions:?}"
        );
        assert!(
            !mentions.skills.contains(&"i48-agent-skill".to_owned()),
            "{mentions:?}"
        );

        let commands = core.slash_commands(&thread, true).await.unwrap();
        assert!(
            commands
                .iter()
                .any(|c| c.name == "compact" && c.source == "orbyn"),
            "{commands:?}"
        );
        assert!(
            commands
                .iter()
                .any(|c| c.name == "how" && c.source == "skill"),
            "{commands:?}"
        );
        assert!(
            !commands.iter().any(|c| c.name == "i48-review"),
            "{commands:?}"
        );
        assert!(
            !commands.iter().any(|c| c.name == "i48-shared-skill"),
            "{commands:?}"
        );
        assert!(
            !commands.iter().any(|c| c.name == "i48-agent-skill"),
            "{commands:?}"
        );
    }

    #[tokio::test]
    async fn slash_commands_advertise_compact_by_engine_family_and_commands() {
        let dir = TempDir::new();
        let lib = crate::testing::library(&dir.path().join("library"));
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let mut config = crate::app::CoreConfig::new(data, "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "/nonexistent/claude".into();
        config.engines.codex_program = "/nonexistent/codex".into();
        config.engines.engine_host = None;
        let core = Core::open(config).unwrap();
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(lib.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let checkout = dir.path().join("checkout");
        std::fs::create_dir_all(&checkout).unwrap();
        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: &checkout.to_string_lossy(),
                name: "checkout",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();

        for id in ["pi", "kiro", "muse", "cursor", "opencode", "fx"] {
            core.store
                .save_custom_engine(
                    &orbyn_contracts::CustomEngine {
                        id: id.into(),
                        name: id.into(),
                        tier: EngineTier::Acp,
                        target: format!("/nonexistent/{id}"),
                        args: Vec::new(),
                    },
                    "t",
                )
                .unwrap();
        }
        let instances = vec![
            orbyn_contracts::ProviderInstance {
                id: "kiro-inst".into(),
                driver: "kiro".into(),
                name: Some("Kiro Inst".into()),
                accent: None,
                enabled: true,
                program: Some("/nonexistent/kiro-inst".into()),
                args: Vec::new(),
                auto_compact_window: None,
            },
            orbyn_contracts::ProviderInstance {
                id: "fx-inst".into(),
                driver: "fx".into(),
                name: Some("FX Inst".into()),
                accent: None,
                enabled: true,
                program: Some("/nonexistent/fx-inst".into()),
                args: Vec::new(),
                auto_compact_window: None,
            },
        ];
        core.store
            .set_setting(
                "pref:provider_instances",
                &serde_json::to_string(&instances).unwrap(),
            )
            .unwrap();

        let make_thread = |engine: &str| {
            core.store
                .create_thread(crate::store::NewThread {
                    project_id: project.id.clone(),
                    title: engine.into(),
                    engine: engine.into(),
                    model: None,
                    cwd: checkout.to_string_lossy().into_owned(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: None,
                    relation: None,
                    scratch: false,
                })
                .unwrap()
                .id
        };

        // Native and hosted-compact families advertise `compact` with source `"orbyn"`.
        for engine in [
            "claude",
            "codex",
            "pi",
            "kiro",
            "kiro-inst",
            "muse",
            "cursor",
        ] {
            let tid = make_thread(engine);
            let commands = core.slash_commands(&tid, false).await.unwrap();
            assert!(
                commands
                    .iter()
                    .any(|c| c.name == "compact" && c.source == "orbyn"),
                "expected compact for {engine}: {commands:?}"
            );
        }

        // Generic ACP (opencode) omits `compact` unless engine_commands provides it.
        let opencode_tid = make_thread("opencode");
        let commands = core.slash_commands(&opencode_tid, false).await.unwrap();
        assert!(
            !commands.iter().any(|c| c.name == "compact"),
            "unexpected compact for opencode without command: {commands:?}"
        );
        core.store
            .set_engine_commands("opencode", &[("compact".into(), "Compact session".into())])
            .unwrap();
        let commands = core.slash_commands(&opencode_tid, false).await.unwrap();
        assert!(
            commands
                .iter()
                .any(|c| c.name == "compact" && c.source == "engine"),
            "expected compact for opencode when engine advertises it: {commands:?}"
        );

        // `fx` and its instances never advertise `compact`, even when in engine_commands.
        for engine in ["fx", "fx-inst"] {
            core.store
                .set_engine_commands(
                    engine,
                    &[
                        ("compact".into(), "Broken compact".into()),
                        ("status".into(), "Show status".into()),
                    ],
                )
                .unwrap();
            let tid = make_thread(engine);
            let commands = core.slash_commands(&tid, false).await.unwrap();
            assert!(
                !commands.iter().any(|c| c.name == "compact"),
                "unexpected compact for {engine}: {commands:?}"
            );
            assert!(
                commands.iter().any(|c| c.name == "status"),
                "other commands remain for {engine}: {commands:?}"
            );
        }
    }
}
