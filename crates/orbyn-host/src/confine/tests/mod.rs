use std::path::Path;

use orbyn_contracts::EngineTier;

use super::*;

#[cfg(target_os = "macos")]
mod macos_tests;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn seed_fixture_data(data: &Path) -> Confinement {
    for dir in [
        "runs/mine",
        "runs/other",
        "workspace/repo/p",
        "workspace/lib",
    ] {
        std::fs::create_dir_all(data.join(dir)).unwrap();
    }
    for (file, text) in [
        ("orbyn.sqlite3", "store"),
        ("service.json", "{}"),
        ("runs/mine/mcp.json", "mine"),
        ("runs/other/mcp.json", "other"),
        ("workspace/lib/skill.md", "skill"),
    ] {
        std::fs::write(data.join(file), text).unwrap();
    }
    Confinement::new(
        data,
        &data.join("runs/mine"),
        &[&data.join("workspace/lib")],
        &[&data.join("workspace/repo/p")],
    )
    .unwrap()
}

/// The message of a refusal to confine a worker; any other result fails the test.
pub(super) fn refused<T: std::fmt::Debug>(result: Result<T>) -> String {
    match result {
        Err(CoreError::EngineUnavailable(message)) => message,
        other => panic!("expected EngineUnavailable, got {other:?}"),
    }
}

/// A refusal that says why: a refusal for another reason (a setup slip) does not pass.
pub(super) fn assert_refused<T: std::fmt::Debug>(result: Result<T>, reason: &str) {
    let message = refused(result);
    assert!(
        message.contains(reason),
        "wanted {reason:?}, got {message:?}"
    );
}

#[test]
fn terminal_engines_and_codex_are_refused_and_others_are_not() {
    assert!(engine_refusal(EngineTier::Terminal, "any").is_some());
    assert_eq!(
        engine_refusal(EngineTier::Native, "codex").is_some(),
        !CODEX_WORKERS_ALLOWED
    );
    assert!(engine_refusal(EngineTier::Native, "claude").is_none());
    assert!(engine_refusal(EngineTier::Acp, "acp-agent").is_none());
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[test]
fn where_no_restriction_exists_nothing_is_wrapped_and_the_reason_is_plain() {
    assert_eq!(unavailable().as_deref(), Some(UNSUPPORTED_PLATFORM));
    let dir = orbyn_util::testing::TempDir::new();
    let run = dir.path().join("runs");
    std::fs::create_dir_all(&run).unwrap();
    let rules = Confinement::new(dir.path(), &run, &[], &[]).unwrap();
    let mut command = ResolvedCommand {
        program: "engine".into(),
        prefix: Vec::new(),
        path: "engine".into(),
    };
    assert_refused(rules.wrap(&mut command), UNSUPPORTED_PLATFORM);
    assert_eq!(command.program, Path::new("engine"), "left as it was");
}

#[test]
fn a_path_that_does_not_resolve_is_an_error() {
    let dir = orbyn_util::testing::TempDir::new();
    assert_refused(
        Confinement::new(&dir.path().join("missing"), dir.path(), &[], &[]),
        "did not resolve",
    );
    let run = dir.path().join("runs");
    std::fs::create_dir_all(&run).unwrap();
    assert_refused(
        Confinement::new(dir.path(), &run, &[&dir.path().join("missing")], &[]),
        "did not resolve",
    );
    assert!(Confinement::new(dir.path(), &run, &[], &[]).is_ok());
}

#[test]
fn no_allowance_may_overlap_the_skills_local_area() {
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    let inner = data.join("workspace");
    let area = data.join(orbyn_util::util::primitives::LOCAL_SKILLS_AREA_DIR);
    let skill = area.join("redirect-checks");
    let sibling = data.join("skills-local-notes");
    for folder in [&inner, &skill, &sibling] {
        std::fs::create_dir_all(folder).unwrap();
    }
    // The area, and anything inside it, would let a worker write the skills it later reads.
    for overlap in [area.as_path(), skill.as_path()] {
        assert_refused(
            Confinement::new(&data, &inner, &[overlap], &[]),
            "skills-local",
        );
        assert_refused(
            Confinement::new(&data, &inner, &[], &[overlap]),
            "skills-local",
        );
        assert_refused(Confinement::new(&data, overlap, &[], &[]), "skills-local");
    }
    // A neighbour with a similar name is not the area.
    assert!(Confinement::new(&data, &inner, &[&sibling], &[&sibling]).is_ok());
}

#[test]
fn an_allowance_that_contains_the_data_folder_is_refused() {
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    let inner = data.join("workspace");
    std::fs::create_dir_all(&inner).unwrap();
    // Equal to, or above, the data folder: refused for every kind of allowance.
    for wide in [data.as_path(), dir.path()] {
        assert_refused(
            Confinement::new(&data, &inner, &[wide], &[]),
            "contains Orbyn's data folder",
        );
        assert_refused(
            Confinement::new(&data, &inner, &[], &[wide]),
            "contains Orbyn's data folder",
        );
        assert_refused(
            Confinement::new(&data, wide, &[], &[]),
            "contains Orbyn's data folder",
        );
    }
    // Inside the data folder, such as the managed workspace, is fine.
    assert!(Confinement::new(&data, &inner, &[&inner], &[&inner]).is_ok());
}

#[test]
fn an_installed_agent_may_run_from_its_own_folder_only() {
    let dir = orbyn_util::testing::TempDir::new();
    let agent = dir.path().join("acp-agents/one");
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::write(agent.join("bin"), "").unwrap();
    let run = dir.path().join("runs");
    std::fs::create_dir_all(&run).unwrap();
    let rules = Confinement::new(dir.path(), &run, &[], &[]).unwrap();
    assert_eq!(
        rules.for_program(&agent.join("bin")).allow_exec,
        [std::fs::canonicalize(&agent).unwrap()]
    );
    assert!(
        rules
            .for_program(Path::new("/bin/sh"))
            .allow_exec
            .is_empty()
    );
}

#[test]
fn the_env_scrub_drops_the_data_folder_variable() {
    let dir = orbyn_util::testing::TempDir::new();
    let run = dir.path().join("runs");
    std::fs::create_dir_all(&run).unwrap();
    let rules = Confinement::new(dir.path(), &run, &[], &[]).unwrap();
    let mut command = Command::new("true");
    command.env("ORBYN_DATA_DIR", "/somewhere");
    rules.scrub_env(&mut command);
    let value = command
        .get_envs()
        .find(|(name, _)| *name == std::ffi::OsStr::new("ORBYN_DATA_DIR"))
        .map(|(_, value)| value.map(ToOwned::to_owned));
    assert_eq!(value, Some(None), "removed, not set");
}

#[cfg(unix)]
/// A Claude folder with the shapes of the real one: a lead's transcript and a worker's own,
/// another project's, the auto-memory folder and the prompt history.
pub(super) fn claude_folder(base: &Path) -> PathBuf {
    // Characters a pattern would read as operators, and a space, on purpose.
    let config = base.join("claude cfg (1)+x.y");
    for dir in [
        "projects/-work-app/own/subagents",
        "projects/-work-app/memory",
        "projects/-work-other",
    ] {
        std::fs::create_dir_all(config.join(dir)).unwrap();
    }
    for (file, text) in [
        ("projects/-work-app/lead.jsonl", "lead thread text"),
        ("projects/-work-app/own.jsonl", "own"),
        ("projects/-work-app/own/subagents/a.jsonl", "sub"),
        ("projects/-work-app/memory/MEMORY.md", "memory"),
        ("projects/-work-other/x.jsonl", "other project"),
        ("history.jsonl", "typed prompts"),
        (".claude.json", "login state"),
    ] {
        std::fs::write(config.join(file), text).unwrap();
    }
    config
}

#[cfg(unix)]
#[test]
fn transcript_rules_fail_closed_when_the_folder_or_the_id_is_unusable() {
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("runs/mine")).unwrap();
    let rules = Confinement::new(&data, &data.join("runs/mine"), &[], &[]).unwrap();
    let config = claude_folder(dir.path());
    let projects = config.join("projects");
    assert!(
        rules
            .clone()
            .with_claude_transcripts(&projects, Some("own"), Path::new("/"))
            .is_ok()
    );
    // The configuration folder does not resolve, or is relative.
    let missing = dir.path().join("nowhere/projects");
    assert_refused(
        rules
            .clone()
            .with_claude_transcripts(&missing, Some("own"), Path::new("/")),
        "did not resolve",
    );
    assert_refused(
        rules
            .clone()
            .with_claude_transcripts(Path::new("projects"), None, Path::new("/")),
        "is not an absolute folder",
    );
    // An id that could change the pattern, or is empty, is refused.
    for bad in ["", "a/b", "a.b", "a)b", "../x", "a b", "a*"] {
        let message = refused(rules.clone().with_claude_transcripts(
            &projects,
            Some(bad),
            Path::new("/"),
        ));
        assert!(
            message.contains("its Claude session id is not usable"),
            "{bad:?}: {message}"
        );
    }
    // Folders that overlap the data folder in either direction are refused.
    let inside = data.join("claude/projects");
    std::fs::create_dir_all(&inside).unwrap();
    assert_refused(
        rules
            .clone()
            .with_claude_transcripts(&inside, Some("own"), Path::new("/")),
        "overlaps Orbyn's data folder",
    );
    let outer = dir.path().join("c2/projects");
    let inner = outer.join("data");
    std::fs::create_dir_all(inner.join("run")).unwrap();
    let above = Confinement::new(&inner, &inner.join("run"), &[], &[]).unwrap();
    assert_refused(
        above.with_claude_transcripts(&outer, Some("own"), Path::new("/")),
        "overlaps Orbyn's data folder",
    );
}

/// A link is not followed by a rule by path and could be swapped later, so nothing starts.
#[cfg(unix)]
#[test]
fn a_linked_projects_folder_or_history_file_refuses_the_worker() {
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("runs/mine")).unwrap();
    let rules = Confinement::new(&data, &data.join("runs/mine"), &[], &[]).unwrap();
    let config = claude_folder(dir.path());
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("hist"), "h").unwrap();
    // A linked history file.
    std::fs::remove_file(config.join("history.jsonl")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("hist"), config.join("history.jsonl")).unwrap();
    let projects = config.join("projects");
    assert_refused(
        rules
            .clone()
            .with_claude_transcripts(&projects, Some("own"), Path::new("/")),
        "is a link",
    );
    assert_refused(
        rules.clone().with_closed_claude_folder(&projects),
        "is a link",
    );
    std::fs::remove_file(config.join("history.jsonl")).unwrap();
    assert!(
        rules
            .clone()
            .with_claude_transcripts(&projects, Some("own"), Path::new("/"))
            .is_ok()
    );
    // A linked projects folder.
    std::fs::rename(&projects, dir.path().join("real-projects")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("real-projects"), &projects).unwrap();
    assert_refused(
        rules
            .clone()
            .with_claude_transcripts(&projects, Some("own"), Path::new("/")),
        "is a link",
    );
    assert_refused(rules.with_closed_claude_folder(&projects), "is a link");
}

/// A link in front of the configuration folder, or above it, could be swapped for another
/// folder that the rules do not name: the worker is refused. So is a start folder whose
/// Claude name cannot be told with confidence.
#[cfg(unix)]
#[test]
fn a_linked_configuration_folder_or_an_uncertain_start_folder_refuses_the_worker() {
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("runs/mine")).unwrap();
    let rules = Confinement::new(&data, &data.join("runs/mine"), &[], &[]).unwrap();
    let real = claude_folder(dir.path());
    let linked = dir.path().join("linked-config");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    // The link itself is refused; a config folder under the link does not resolve at all.
    for (config, transcripts_reason) in [
        (linked.clone(), "goes through a link"),
        (linked.join("nested"), "did not resolve"),
    ] {
        let projects = config.join("projects");
        assert_refused(
            rules
                .clone()
                .with_claude_transcripts(&projects, Some("own"), Path::new("/")),
            transcripts_reason,
        );
        assert_refused(
            rules.clone().with_closed_claude_folder(&projects),
            "goes through a link",
        );
    }
    let projects = real.join("projects");
    assert!(
        rules
            .clone()
            .with_claude_transcripts(&projects, Some("own"), Path::new("/"))
            .is_ok()
    );
    // A long start folder (Claude shortens the name) and a non-ASCII one are refused.
    let long = dir.path().join("x".repeat(210));
    std::fs::create_dir_all(&long).unwrap();
    assert_refused(
        rules
            .clone()
            .with_claude_transcripts(&projects, Some("own"), &long),
        "is not certain",
    );
    let accent = dir.path().join("caf\u{e9}");
    std::fs::create_dir_all(&accent).unwrap();
    assert_refused(
        rules
            .clone()
            .with_claude_transcripts(&projects, Some("own"), &accent),
        "is not certain",
    );
    // A start folder that does not exist is refused too.
    assert_refused(
        rules.with_claude_transcripts(&projects, Some("own"), &dir.path().join("nope")),
        "did not resolve",
    );
}

#[cfg(unix)]
#[test]
fn a_first_turn_gets_a_new_uuid_and_a_later_turn_keeps_its_session() {
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("runs/mine")).unwrap();
    let rules = Confinement::new(&data, &data.join("runs/mine"), &[], &[]).unwrap();
    let projects = claude_folder(dir.path()).join("projects");
    let first = rules
        .clone()
        .with_claude_transcripts(&projects, None, Path::new("/"))
        .unwrap();
    let id = first
        .fresh_session()
        .expect("a first turn names its session");
    let parts: Vec<usize> = id.split('-').map(str::len).collect();
    assert_eq!(parts, [8, 4, 4, 4, 12], "{id}");
    assert!(id.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
    assert_eq!(&id[14..15], "4", "version 4");
    let second = rules
        .clone()
        .with_claude_transcripts(&projects, None, Path::new("/"))
        .unwrap();
    assert_ne!(second.fresh_session(), Some(id), "not reused");
    let later = rules
        .with_claude_transcripts(&projects, Some("own"), Path::new("/"))
        .unwrap();
    assert_eq!(
        later.fresh_session(),
        None,
        "a resumed session keeps its id"
    );
    assert_eq!(later.transcripts.unwrap().session.as_deref(), Some("own"));
}

#[test]
fn a_read_only_path_inside_a_read_allowance_is_fine_but_one_holding_it_or_in_the_run_folder_is_not()
{
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    let run = data.join("workspace");
    let library = dir.path().join("library");
    let hooks = library.join("repo/project/.git/hooks");
    for folder in [&run, &hooks] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let library = library.canonicalize().unwrap();
    let hooks = hooks.canonicalize().unwrap();
    let rules = Confinement::new(&data, &run, &[&library], &[]).unwrap();
    // The checkout of a crew task sits inside the library; its hooks may be made unwritable.
    assert!(
        rules
            .clone()
            .with_git_control(std::slice::from_ref(&hooks))
            .is_ok()
    );
    // A path that holds the allowance, or lies in the run folder, is a conflict.
    assert_refused(
        rules
            .clone()
            .with_git_control(&[dir.path().canonicalize().unwrap()]),
        "overlaps a place the worker needs",
    );
    assert_refused(
        rules.with_git_control(&[run.canonicalize().unwrap().join("x")]),
        "overlaps a place the worker needs",
    );
}

#[test]
fn with_read_only_enforces_combined_max_paths_across_calls() {
    let dir = orbyn_util::testing::TempDir::new();
    let data = dir.path().join("data");
    let run = data.join("runs/mine");
    let checkout = data.join("workspace/repo");
    for folder in [&run, &checkout] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let rules = Confinement::new(&data, &run, &[], &[&checkout]).unwrap();
    let canonical = std::fs::canonicalize(&checkout).unwrap();
    let half = read_only::MAX_PATHS / 2 + 1;
    let git_paths: Vec<PathBuf> = (0..half)
        .map(|idx| canonical.join(format!("git-control-{idx}")))
        .collect();
    let rel_paths: Vec<String> = (0..half).map(|idx| format!("extra-ro-{idx}")).collect();
    assert_refused(
        rules
            .with_git_control(&git_paths)
            .unwrap()
            .with_read_only(&checkout, &rel_paths),
        "more than a profile can name",
    );
}
