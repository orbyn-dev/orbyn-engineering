//! Pi's own skills, in the places Pi reads them: `$PI_CODING_AGENT_DIR/skills`
//! (default `~/.pi/agent/skills`), `~/.agents/skills`, and — when the checkout is
//! trusted — `<checkout>/.pi/skills` and `<checkout>/.agents/skills`. Discovery reads
//! only to offer their names in the composer; nothing is copied, run or written.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::tools::claude_skills::{expand_home_with, frontmatter, home};
use crate::util::canonicalize;

pub const AGENT_DIR_ENV: &str = "PI_CODING_AGENT_DIR";

/// A skill Pi can find for this thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PiSkill {
    pub name: String,
    pub description: String,
}

/// Pi's agent configuration directory (`PI_CODING_AGENT_DIR`, else `~/.pi/agent`).
pub fn agent_dir(base: Option<&Path>) -> Option<PathBuf> {
    let inherited = std::env::var_os(AGENT_DIR_ENV);
    resolve_agent_dir(inherited.as_deref(), home().as_deref(), base)
}

pub(crate) fn resolve_agent_dir(
    value: Option<&OsStr>,
    home_dir: Option<&Path>,
    base: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        let path = expand_home_with(Path::new(value), home_dir);
        if path.is_absolute() {
            return Some(path);
        }
        if let Some(base) = base {
            return Some(base.join(path));
        }
        return std::env::current_dir()
            .ok()
            .map(|cwd| cwd.join(&path))
            .or(Some(path));
    }
    home_dir.map(|home| home.join(".pi/agent"))
}

/// Discovers Pi skills in deterministic precedence order (first-found wins, sorted
/// by name): `$PI_CODING_AGENT_DIR/skills` (or `~/.pi/agent/skills`),
/// `~/.agents/skills`, and — only when `include_checkout` is true —
/// `<checkout>/.pi/skills` and `<checkout>/.agents/skills`. Every root and skill
/// file is canonicalized so symlinks cannot escape outside their root.
pub fn discover(
    agent_dir: Option<&Path>,
    home_dir: Option<&Path>,
    checkout: &Path,
    include_checkout: bool,
) -> Vec<PiSkill> {
    let mut found = BTreeMap::new();
    let mut seen_roots = BTreeSet::new();
    let checkout_bound = include_checkout
        .then(|| canonicalize(checkout).ok())
        .flatten();

    let mut roots: Vec<(PathBuf, Option<&Path>)> = Vec::new();
    if let Some(dir) = agent_dir {
        roots.push((dir.join("skills"), None));
    }
    if let Some(dir) = home_dir {
        roots.push((dir.join(".agents/skills"), None));
    }
    if let Some(bound) = checkout_bound.as_deref() {
        roots.push((checkout.join(".pi/skills"), Some(bound)));
        roots.push((checkout.join(".agents/skills"), Some(bound)));
    }

    for (root, bound) in roots {
        let Ok(canon_root) = canonicalize(&root) else {
            continue;
        };
        if !canon_root.is_dir() {
            continue;
        }
        if let Some(bound) = bound
            && !canon_root.starts_with(bound)
        {
            continue;
        }
        if !seen_roots.insert(canon_root.clone()) {
            continue;
        }
        read_root(&canon_root, &mut found);
    }

    found.into_values().collect()
}

fn read_root(canon_root: &Path, found: &mut BTreeMap<String, PiSkill>) {
    let Ok(entries) = std::fs::read_dir(canon_root) else {
        return;
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            dirs.push(path);
        } else if path.extension().and_then(OsStr::to_str) == Some("md")
            && path.file_name().and_then(OsStr::to_str) != Some("SKILL.md")
        {
            files.push(path);
        }
    }
    dirs.sort();
    files.sort();

    // Standard `dirname/SKILL.md` entries take precedence over top-level `*.md`
    // files if both resolve to the same skill name inside one root.
    for dir in dirs {
        let Some(fallback) = dir.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        insert_skill(canon_root, &dir.join("SKILL.md"), fallback, found);
    }
    for file in files {
        let Some(fallback) = file.file_stem().and_then(OsStr::to_str) else {
            continue;
        };
        insert_skill(canon_root, &file, fallback, found);
    }
}

fn insert_skill(
    canon_root: &Path,
    candidate: &Path,
    fallback: &str,
    found: &mut BTreeMap<String, PiSkill>,
) {
    let Ok(canon_file) = canonicalize(candidate) else {
        return;
    };
    if !canon_file.starts_with(canon_root)
        || !std::fs::metadata(&canon_file).is_ok_and(|meta| meta.is_file())
    {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&canon_file) else {
        return;
    };
    let Some(front) = frontmatter(&text) else {
        return;
    };
    if front.user_invocable == Some(false) {
        return;
    }
    let name = front
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.trim());
    if name.is_empty() || found.contains_key(name) {
        return;
    }
    found.insert(
        name.to_owned(),
        PiSkill {
            name: name.to_owned(),
            description: front.description.unwrap_or_default(),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn write_dir_skill(root: &Path, dir_name: &str, text: &str) {
        let dir = root.join(dir_name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), text).unwrap();
    }

    fn write_file_skill(root: &Path, file_name: &str, text: &str) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join(file_name), text).unwrap();
    }

    fn pairs(skills: &[PiSkill]) -> Vec<(&str, &str)> {
        skills
            .iter()
            .map(|skill| (skill.name.as_str(), skill.description.as_str()))
            .collect()
    }

    #[test]
    fn agent_dir_resolves_env_tilde_relative_and_fallback() {
        let home = Path::new("/people/ana");
        let base = Path::new("/library");
        assert_eq!(
            resolve_agent_dir(Some(OsStr::new("/custom/pi")), Some(home), Some(base)),
            Some(PathBuf::from("/custom/pi"))
        );
        assert_eq!(
            resolve_agent_dir(Some(OsStr::new("~/pi-alt")), Some(home), Some(base)),
            Some(PathBuf::from("/people/ana/pi-alt"))
        );
        assert_eq!(
            resolve_agent_dir(Some(OsStr::new(".pi-local")), Some(home), Some(base)),
            Some(PathBuf::from("/library/.pi-local"))
        );
        assert_eq!(
            resolve_agent_dir(Some(OsStr::new("")), Some(home), Some(base)),
            Some(PathBuf::from("/people/ana/.pi/agent"))
        );
        assert_eq!(
            resolve_agent_dir(None, Some(home), Some(base)),
            Some(PathBuf::from("/people/ana/.pi/agent"))
        );
        assert_eq!(resolve_agent_dir(None, None, Some(base)), None);
    }

    #[test]
    fn discovers_roots_in_precedence_order_and_dedupes_deterministically() {
        let dir = TempDir::new();
        let agent = dir.path().join("pi-agent");
        let home = dir.path().join("home");
        let checkout = dir.path().join("repo");

        write_dir_skill(
            &agent.join("skills"),
            "shared-all",
            "---\nname: shared-all\ndescription: from agent\n---\n",
        );
        write_dir_skill(
            &agent.join("skills"),
            "agent-only",
            "---\nname: agent-only\ndescription: agent\n---\n",
        );

        write_dir_skill(
            &home.join(".agents/skills"),
            "shared-all",
            "---\nname: shared-all\ndescription: from home-agents\n---\n",
        );
        write_dir_skill(
            &home.join(".agents/skills"),
            "shared-proj",
            "---\nname: shared-proj\ndescription: from home-agents\n---\n",
        );
        write_dir_skill(
            &home.join(".agents/skills"),
            "home-only",
            "---\nname: home-only\ndescription: home\n---\n",
        );

        write_dir_skill(
            &checkout.join(".pi/skills"),
            "shared-proj",
            "---\nname: shared-proj\ndescription: from checkout-pi\n---\n",
        );
        write_dir_skill(
            &checkout.join(".pi/skills"),
            "shared-repo",
            "---\nname: shared-repo\ndescription: from checkout-pi\n---\n",
        );
        write_dir_skill(
            &checkout.join(".pi/skills"),
            "checkout-pi-only",
            "---\nname: checkout-pi-only\ndescription: checkout-pi\n---\n",
        );

        write_dir_skill(
            &checkout.join(".agents/skills"),
            "shared-repo",
            "---\nname: shared-repo\ndescription: from checkout-agents\n---\n",
        );
        write_dir_skill(
            &checkout.join(".agents/skills"),
            "checkout-agents-only",
            "---\nname: checkout-agents-only\ndescription: checkout-agents\n---\n",
        );

        let found = discover(Some(&agent), Some(&home), &checkout, true);
        assert_eq!(
            pairs(&found),
            [
                ("agent-only", "agent"),
                ("checkout-agents-only", "checkout-agents"),
                ("checkout-pi-only", "checkout-pi"),
                ("home-only", "home"),
                ("shared-all", "from agent"),
                ("shared-proj", "from home-agents"),
                ("shared-repo", "from checkout-pi"),
            ]
        );
    }

    #[test]
    fn untrusted_checkout_omits_repo_local_skills_while_keeping_global_skills() {
        let dir = TempDir::new();
        let agent = dir.path().join("pi-agent");
        let home = dir.path().join("home");
        let checkout = dir.path().join("repo");

        write_dir_skill(
            &agent.join("skills"),
            "global-agent",
            "---\nname: global-agent\ndescription: agent\n---\n",
        );
        write_dir_skill(
            &home.join(".agents/skills"),
            "global-home",
            "---\nname: global-home\ndescription: home\n---\n",
        );
        write_dir_skill(
            &checkout.join(".pi/skills"),
            "repo-pi",
            "---\nname: repo-pi\ndescription: untrusted pi\n---\n",
        );
        write_dir_skill(
            &checkout.join(".agents/skills"),
            "repo-agents",
            "---\nname: repo-agents\ndescription: untrusted agents\n---\n",
        );

        let found = discover(Some(&agent), Some(&home), &checkout, false);
        assert_eq!(
            pairs(&found),
            [("global-agent", "agent"), ("global-home", "home")]
        );
    }

    #[test]
    fn supports_top_level_md_without_colliding_with_dir_skills_and_ignores_plain_docs() {
        let dir = TempDir::new();
        let agent = dir.path().join("pi-agent");
        let checkout = dir.path().join("repo");
        let skills_root = agent.join("skills");

        // Directory SKILL.md without `name` falls back to folder name and beats `alpha.md`.
        write_dir_skill(
            &skills_root,
            "alpha",
            "---\ndescription: from folder\n---\n",
        );
        write_file_skill(
            &skills_root,
            "alpha.md",
            "---\nname: alpha\ndescription: from top-level md\n---\n",
        );
        // Top-level `beta.md` without `name` falls back to file stem.
        write_file_skill(
            &skills_root,
            "beta.md",
            "---\ndescription: top-level\n---\n",
        );
        // Root `SKILL.md` and plain markdown without frontmatter are ignored.
        write_file_skill(
            &skills_root,
            "SKILL.md",
            "---\nname: root-skill\ndescription: should not load\n---\n",
        );
        write_file_skill(&skills_root, "README.md", "# Just docs\n");
        // `user-invocable: false` stays out.
        write_file_skill(
            &skills_root,
            "hidden.md",
            "---\nname: hidden\nuser-invocable: false\n---\n",
        );

        let found = discover(Some(&agent), None, &checkout, false);
        assert_eq!(
            pairs(&found),
            [("alpha", "from folder"), ("beta", "top-level")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_escape_their_root_or_checkout() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new();
        let agent = dir.path().join("pi-agent");
        let checkout = dir.path().join("repo");
        let outside = dir.path().join("outside");

        let skills_root = agent.join("skills");
        std::fs::create_dir_all(&skills_root).unwrap();
        std::fs::create_dir_all(&checkout).unwrap();

        // Outside skill targets that must never be loaded through symlinks.
        write_dir_skill(
            &outside,
            "escaped-dir",
            "---\nname: escaped-dir\ndescription: bad\n---\n",
        );
        write_file_skill(
            &outside,
            "escaped-file.md",
            "---\nname: escaped-file\ndescription: bad\n---\n",
        );
        let outside_checkout_skills = dir.path().join("outside-checkout-skills");
        write_dir_skill(
            &outside_checkout_skills,
            "escaped-root",
            "---\nname: escaped-root\ndescription: bad\n---\n",
        );

        // 1. Symlinked directory escaping `skills_root`.
        symlink(outside.join("escaped-dir"), skills_root.join("escaped-dir")).unwrap();
        // 2. Symlinked `SKILL.md` inside a real dir escaping `skills_root`.
        let wrapped = skills_root.join("wrapped-escape");
        std::fs::create_dir_all(&wrapped).unwrap();
        symlink(
            outside.join("escaped-dir/SKILL.md"),
            wrapped.join("SKILL.md"),
        )
        .unwrap();
        // 3. Symlinked top-level `*.md` escaping `skills_root`.
        symlink(
            outside.join("escaped-file.md"),
            skills_root.join("escaped-file.md"),
        )
        .unwrap();
        // 4. Symlinked `<checkout>/.pi/skills` escaping `<checkout>`.
        std::fs::create_dir_all(checkout.join(".pi")).unwrap();
        symlink(&outside_checkout_skills, checkout.join(".pi/skills")).unwrap();

        // Valid internal symlink inside `skills_root` stays allowed.
        let nested_real = skills_root.join("_shared/internal");
        std::fs::create_dir_all(&nested_real).unwrap();
        std::fs::write(
            nested_real.join("SKILL.md"),
            "---\nname: internal\ndescription: inside root\n---\n",
        )
        .unwrap();
        symlink(&nested_real, skills_root.join("internal-link")).unwrap();

        // Valid skill inside checkout.
        write_dir_skill(
            &checkout.join(".agents/skills"),
            "valid-repo",
            "---\nname: valid-repo\ndescription: ok\n---\n",
        );

        let found = discover(Some(&agent), None, &checkout, true);
        assert_eq!(
            pairs(&found),
            [("internal", "inside root"), ("valid-repo", "ok")]
        );
    }
}
