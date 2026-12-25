use std::path::{Path, PathBuf};

use orbyn_contracts::{EngineTier, SlashCommand};

use crate::app::Core;
use crate::error::Result;
use crate::tools::antigravity_skills::{self, AntigravitySkill};
use crate::tools::claude_skills::{self, ClaudeSkill};
use crate::tools::fx_skills::{self, FxSkill};
use crate::tools::pi_skills::{self, PiSkill};

const MAX_COMMAND_FILES: usize = 500;

impl Core {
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
        let route = crate::agents::context_recovery::route_for(
            &self.store,
            &thread.engine,
            driver.as_ref(),
        );
        if route.offers_orbyn_compact() {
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
        for (name, description) in self.store.engine_commands(&thread.engine)? {
            if name == "compact" && route.static_unsupported() {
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

    pub(super) fn engine_skills(
        &self,
        family: &str,
        checkout: &Path,
        trusted: bool,
    ) -> Vec<(String, String)> {
        let key = (
            family.to_owned(),
            checkout.to_path_buf(),
            trusted,
            crate::app::discovery::stamps(
                [
                    ".gemini/skills",
                    ".claude/skills",
                    ".fx/skills",
                    "skills",
                    ".pi/skills",
                    ".agents/skills",
                ]
                .into_iter()
                .filter(|_| trusted)
                .map(|dir| checkout.join(dir)),
            ),
        );
        self.discovery.skills.read(key, || match family {
            "antigravity" => self
                .antigravity_skills(checkout, trusted)
                .into_iter()
                .map(|skill| (skill.display_name.unwrap_or(skill.name), skill.description))
                .collect(),
            "claude" => self
                .claude_skills(checkout)
                .into_iter()
                .map(|skill| (skill.name, skill.description))
                .collect(),
            "fx" => self
                .fx_skills(checkout, trusted)
                .into_iter()
                .map(|skill| (skill.name, skill.description))
                .collect(),
            "pi" => self
                .pi_skills(checkout, trusted)
                .into_iter()
                .map(|skill| (skill.name, skill.description))
                .collect(),
            _ => Vec::new(),
        })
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

    /// fx's own skills for this thread: `~/.fx/skills`, workspace `.fx/skills`
    /// and `skills/` (only when `trusted` is true), and compatibility roots.
    fn fx_skills(&self, checkout: &Path, trusted: bool) -> Vec<FxSkill> {
        let home = claude_skills::home();
        fx_skills::discover(home.as_deref(), checkout, trusted)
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

    fn antigravity_skills(&self, checkout: &Path, trusted: bool) -> Vec<AntigravitySkill> {
        let home = claude_skills::home();
        let managed = self
            .config
            .data_dir
            .join("providers")
            .join("antigravity")
            .join(crate::util::sha256_hex(b"antigravity"));
        let profile = if managed.is_dir() {
            managed
        } else if let Some(h) = &home {
            h.join(".gemini")
        } else {
            managed
        };
        antigravity_skills::discover(checkout, home.as_deref(), &profile, trusted, true)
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

pub(super) fn command_folders_for_pi(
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
pub(super) fn command_files(folder: &Path) -> Vec<(String, String)> {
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

#[cfg(test)]
mod antigravity_tests {
    use crate::app::{Core, CoreConfig};
    use crate::testing::TempDir;

    #[test]
    fn antigravity_engine_skills_respects_trusted_checkout_flag() {
        let dir = TempDir::new();
        let checkout = dir.path().join("checkout");
        let skill_dir = checkout.join(".gemini/skills/local-agy");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: local-agy\ndescription: Local skill\n---\n",
        )
        .unwrap();

        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.known_engine_ids = Some(Vec::new());
        let core = Core::open(config).unwrap();

        let untrusted = core.engine_skills("antigravity", &checkout, false);
        assert!(!untrusted.iter().any(|(name, _)| name == "local-agy"));

        let trusted = core.engine_skills("antigravity", &checkout, true);
        assert!(
            trusted
                .iter()
                .any(|(name, desc)| name == "local-agy" && desc == "Local skill")
        );
    }
}
