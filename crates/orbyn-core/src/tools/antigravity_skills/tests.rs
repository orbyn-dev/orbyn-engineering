use super::*;
use crate::testing::TempDir;

fn write_skill(dir: &Path, body: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("SKILL.md");
    std::fs::write(&p, body).unwrap();
    p
}

#[test]
fn discovers_roots_plugins_configs_and_blocks_escapes() {
    let tmp = TempDir::new();
    let (cwd, home, profile, outside) = (
        tmp.path().join("w"),
        tmp.path().join("h"),
        tmp.path().join("p"),
        tmp.path().join("o"),
    );
    std::fs::create_dir_all(&cwd).unwrap();
    write_skill(
        &home.join(".gemini/config/skills/cfg"),
        "---\nname: cfg\ndescription: A: B\n---\n",
    );
    write_skill(&cwd.join(".gemini/skills/proj"), "---\nname: proj\n---\n");
    write_skill(
        &home.join(".gemini/antigravity-cli/skills/cli"),
        "---\nname: cli\n---\n",
    );
    write_skill(
        &cwd.join(".agents/skills/agent-s"),
        "---\nname: agent-s\n---\n",
    );
    write_skill(
        &cwd.join(".agents/skills"),
        "---\nname: root-ignored\n---\n",
    );
    write_skill(
        &profile.join("antigravity-acp/builtin/skills/sys"),
        "---\nname: sys\n---\n",
    );

    let plugins = profile.join("config/plugins");
    write_skill(&plugins.join("demo/skills/d1"), "---\nname: d1\n---\n");
    write_skill(&plugins.join("demo/extra/d2"), "---\nname: d2\n---\n");
    write_skill(&plugins.join("off/skills/o1"), "---\nname: o1\n---\n");
    write_skill(&plugins.join("re_on/skills/r1"), "---\nname: r1\n---\n");
    std::fs::create_dir_all(plugins.join("demo/.antigravity-plugin")).unwrap();
    std::fs::write(
        plugins.join("demo/.antigravity-plugin/plugin.json"),
        r#"{"skills":["./extra","../o"]}"#,
    )
    .unwrap();
    std::fs::write(plugins.join("off/plugin.json"), r#"{"disabled":true}"#).unwrap();
    std::fs::create_dir_all(plugins.join("re_on/.gemini-plugin")).unwrap();
    std::fs::write(
        plugins.join("re_on/.gemini-plugin/plugin.json"),
        r#"{"disabled":true}"#,
    )
    .unwrap();
    std::fs::write(
        profile.join("config/config.json"),
        r#"{"plugins":{"re_on":{"enabled":true}}}"#,
    )
    .unwrap();
    write_skill(&outside.join("escaped"), "---\nname: escaped\n---\n");

    std::fs::create_dir_all(home.join(".gemini/config")).unwrap();
    write_skill(&home.join("shared/s1"), "---\nname: s1\n---\n");
    write_skill(&home.join("shared/skip"), "---\nname: skip\n---\n");
    std::fs::write(
        home.join("inh.json"),
        r#"{"entries":[{"path":"~/shared","exclude":["skip"]}]}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(".gemini/config/skills.json"),
        format!(
            r#"{{"inherits":[{{"path":"{}"}}]}}"#,
            home.join("inh.json").display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("escaped"), cwd.join(".agents/skills/escaped"))
        .unwrap();

    let names = |trusted| {
        discover(&cwd, Some(&home), &profile, trusted, true)
            .into_iter()
            .map(|s| s.display_name.unwrap_or(s.name))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(true),
        [
            "agent-s", "cfg", "cli", "demo:d1", "demo:d2", "proj", "re_on:r1", "s1", "sys"
        ]
    );
    assert_eq!(
        names(false),
        ["cfg", "cli", "demo:d1", "demo:d2", "re_on:r1", "s1", "sys"]
    );
}

#[test]
fn enforces_max_skill_bytes_and_inherit_depth() {
    let tmp = TempDir::new();
    let (cwd, profile) = (tmp.path().join("w"), tmp.path().join("p"));
    let dir = cwd.join(".agents/skills/big");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!(
            "---\nname: big\ndescription: {}\n---\n",
            "x".repeat(MAX_SKILL_BYTES)
        ),
    )
    .unwrap();
    assert_eq!(
        discover_checked(&cwd, None, &profile, true, true),
        Err(AntigravitySkillsError::ScanBudgetExhausted)
    );

    // Budget exhaustion in builtin skills must also propagate from discover_checked.
    let tmp_builtin = TempDir::new();
    let (cwd2, profile2) = (tmp_builtin.path().join("w"), tmp_builtin.path().join("p"));
    let builtin_big = profile2.join("antigravity-acp/builtin/skills/big");
    std::fs::create_dir_all(&builtin_big).unwrap();
    std::fs::write(
        builtin_big.join("SKILL.md"),
        format!(
            "---\nname: big\ndescription: {}\n---\n",
            "x".repeat(MAX_SKILL_BYTES)
        ),
    )
    .unwrap();
    assert_eq!(
        discover_checked(&cwd2, None, &profile2, true, true),
        Err(AntigravitySkillsError::ScanBudgetExhausted)
    );
}
