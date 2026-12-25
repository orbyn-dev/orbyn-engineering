use std::path::{Path, PathBuf};
use std::time::Duration;

use orbyn_contracts::{EngineTier, SlashCommand};

use crate::app::Core;
use crate::error::Result;
use crate::plugins::cache::{PathStamp, SwrCache, mtimes};
use crate::tools::{antigravity_skills, claude_skills, fx_skills, pi_skills};

const MAX_COMMAND_FILES: usize = 500;
#[derive(Clone, PartialEq, Eq)]
struct SkillKey {
    family: &'static str,
    checkout: PathBuf,
    trusted: bool,
    data_dir: PathBuf,
    base: Option<PathBuf>,
    home: Option<PathBuf>,
    claude_config: Option<PathBuf>,
    claude_plugin_cache: Option<PathBuf>,
    pi_agent_dir: Option<PathBuf>,
}
type SkillList = Vec<(String, String)>;
static SKILL_CACHE: SwrCache<SkillKey, SkillList> = SwrCache::new(Duration::from_secs(5), 64);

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

    pub(super) fn engine_skills(&self, family: &str, checkout: &Path, trusted: bool) -> SkillList {
        let family = match family {
            "antigravity" => "antigravity",
            "claude" => "claude",
            "fx" => "fx",
            "pi" => "pi",
            _ => return Vec::new(),
        };
        let base = self.workspace.root().ok();
        let claude_config = base.as_deref().and_then(claude_skills::config_dir);
        let claude_plugin_cache = std::env::var_os(claude_skills::PLUGIN_CACHE_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let key = SkillKey {
            family,
            checkout: checkout.to_path_buf(),
            trusted,
            data_dir: self.config.data_dir.clone(),
            home: claude_skills::home(),
            claude_config,
            claude_plugin_cache,
            pi_agent_dir: pi_skills::agent_dir(base.as_deref()),
            base,
        };
        SKILL_CACHE.get_or_scan(key, skill_root_stamps, scan_family)
    }
}

fn scan_family(k: &SkillKey) -> SkillList {
    let home = k.home.as_deref();
    let checkout = k.checkout.as_path();
    match k.family {
        "antigravity" => {
            let managed = k
                .data_dir
                .join("providers/antigravity")
                .join(crate::util::sha256_hex(b"antigravity"));
            let profile = if managed.is_dir() {
                managed
            } else {
                home.map_or(managed, |h| h.join(".gemini"))
            };
            antigravity_skills::discover(checkout, home, &profile, k.trusted, true)
                .into_iter()
                .map(|s| (s.display_name.unwrap_or(s.name), s.description))
                .collect()
        }
        "claude" => match (k.claude_config.as_deref(), k.base.as_deref()) {
            (Some(cfg), Some(base)) => {
                claude_skills::discover(cfg, checkout, base, k.claude_plugin_cache.as_deref())
                    .into_iter()
                    .map(|s| (s.name, s.description))
                    .collect()
            }
            _ => Vec::new(),
        },
        "fx" => fx_skills::discover(home, checkout, k.trusted)
            .into_iter()
            .map(|s| (s.name, s.description))
            .collect(),
        "pi" => pi_skills::discover(k.pi_agent_dir.as_deref(), home, checkout, k.trusted)
            .into_iter()
            .map(|s| (s.name, s.description))
            .collect(),
        _ => Vec::new(),
    }
}

fn skill_root_stamps(k: &SkillKey) -> Vec<Option<PathStamp>> {
    let co = k.checkout.as_path();
    let h = |rel: &str| k.home.as_ref().map(|p| p.join(rel));
    let c = |rel: &str| k.trusted.then(|| co.join(rel));
    let mut roots: Vec<Option<PathBuf>> = match k.family {
        "claude" => vec![
            Some(co.join(".claude/skills")),
            Some(co.join(".claude/settings.json")),
            Some(co.join(".claude/settings.local.json")),
            k.base.as_ref().map(|b| b.join(".claude/skills")),
            k.claude_config.as_ref().map(|d| d.join("skills")),
            k.claude_config.as_ref().map(|d| d.join("settings.json")),
            k.claude_config
                .as_ref()
                .map(|d| d.join("plugins/installed_plugins.json")),
            k.claude_plugin_cache.clone(),
        ],
        "fx" => {
            let mut v = vec![
                h(".fx/skills"),
                h(".config/opencode/skills"),
                h(".codex/skills"),
                h(".claude/skills"),
                h(".agents/skills"),
                h(".claw/skills"),
            ];
            for rel in [
                ".fx/skills",
                "skills",
                ".opencode/skills",
                ".codex/skills",
                ".claude/skills",
                ".agents/skills",
                ".claw/skills",
            ] {
                v.push(c(rel));
            }
            v
        }
        "pi" => vec![
            k.pi_agent_dir.as_ref().map(|d| d.join("skills")),
            h(".agents/skills"),
            c(".pi/skills"),
            c(".agents/skills"),
        ],
        "antigravity" => {
            let m = k
                .data_dir
                .join("providers/antigravity")
                .join(crate::util::sha256_hex(b"antigravity"));
            vec![
                Some(k.data_dir.join("providers/antigravity")),
                Some(m.join("config/skills")),
                Some(m.join("config/skills.json")),
                Some(m.join("config/plugins")),
                Some(m.join("antigravity-cli/skills")),
                h(".gemini/config/skills"),
                h(".gemini/config/skills.json"),
                h(".gemini/config/plugins"),
                h(".gemini/antigravity-cli/skills"),
                h(".gemini/skills"),
                c(".gemini/skills"),
                c(".agents/skills"),
                c(".agent/skills"),
                c(".agents/skills.json"),
                c(".agent/skills.json"),
            ]
        }
        _ => Vec::new(),
    };
    mtimes(roots.drain(..).flatten())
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
        let extra = checkout.join(".gemini/skills/b");
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join("SKILL.md"), "---\nname: b\n---\n").unwrap();
        assert!(
            core.engine_skills("antigravity", &checkout, true)
                .iter()
                .any(|(n, _)| n == "b")
        );
        let alt = checkout.join("cfg-skill");
        std::fs::create_dir_all(&alt).unwrap();
        std::fs::write(alt.join("SKILL.md"), "---\nname: cfg-skill\n---\n").unwrap();
        std::fs::create_dir_all(checkout.join(".agents")).unwrap();
        std::fs::write(
            checkout.join(".agents/skills.json"),
            r#"{"entries":[{"path":"cfg-skill"}]}"#,
        )
        .unwrap();
        assert!(
            core.engine_skills("antigravity", &checkout, true)
                .iter()
                .any(|(n, _)| n == "cfg-skill")
        );
    }
}
