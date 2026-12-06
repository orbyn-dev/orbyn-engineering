use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Output;

use super::linux::{
    Access, build_bwrap_args, build_landlock_plan, bwrap_available, landlock_abi,
    proof_unavailable_with, resolve_helper_bin, target_access, unavailable_with, wrap_proof_at,
};
use super::*;
use crate::agents::driver::pipes::spawn_engine_confined;
use crate::testing::TempDir;

struct Setup {
    guard: TempDir,
    data: PathBuf,
    rules: Confinement,
}

fn setup() -> Setup {
    let guard = TempDir::new();
    let base = std::fs::canonicalize(guard.path()).unwrap();
    let data = base.join("data");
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
    let rules = Confinement::new(
        &data,
        &data.join("runs/mine"),
        &[&data.join("workspace/lib")],
        &[&data.join("workspace/repo/p")],
    )
    .unwrap();
    Setup { guard, data, rules }
}

fn claude_folder(base: &Path) -> PathBuf {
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

fn run(rules: &Confinement, cwd: &Path, script: &str) -> Output {
    let mut command = crate::host::process::resolve("sh").expect("sh");
    rules.wrap(&mut command).expect("confinement wrap");
    std::process::Command::new(&command.program)
        .args(&command.prefix)
        .args(["-c", script])
        .current_dir(cwd)
        .output()
        .expect("starts")
}

fn run_proof(
    rules: &Confinement,
    cwd: &Path,
    home: Option<OsString>,
    account: Option<PathBuf>,
    script: &str,
) -> Result<Output> {
    let mut command = crate::host::process::resolve("sh").expect("sh");
    wrap_proof_at(rules, &mut command, home, account)?;
    Ok(std::process::Command::new(&command.program)
        .args(&command.prefix)
        .args(["-c", script])
        .current_dir(cwd)
        .output()
        .expect("starts"))
}

#[test]
fn planner_subtracts_data_and_grants_allowances() {
    let s = setup();
    let plan = build_landlock_plan(&s.rules, None).expect("expressible in Landlock");
    assert!(!plan.deny_net);
    assert!(
        !plan.rules.iter().any(|r| r.path == s.data),
        "data folder itself must not be granted"
    );
    assert!(
        !plan.rules.iter().any(|r| r.path == Path::new("/")),
        "root must not be granted"
    );
    assert!(
        plan.rules
            .iter()
            .any(|r| r.path == s.rules.run_dir && r.access == Access::ReadWrite && r.required)
    );
    assert!(
        plan.rules
            .iter()
            .any(|r| r.path == s.rules.allow_read[0] && r.access == Access::ReadOnly && r.required)
    );
    assert!(
        plan.rules.iter().any(|r| r.path == s.rules.allow_write[0]
            && r.access == Access::ReadWrite
            && r.required)
    );
    assert_eq!(
        target_access(&s.data.join("orbyn.sqlite3"), &s.rules, None),
        Access::Deny
    );
    assert_eq!(
        target_access(&s.rules.run_dir.join("x"), &s.rules, None),
        Access::ReadWrite
    );
    assert_eq!(
        target_access(&s.rules.allow_read[0].join("skill.md"), &s.rules, None),
        Access::ReadOnly
    );
}

#[test]
fn planner_allows_whole_read_only_dir_but_rejects_file_or_missing_in_writable_dir() {
    let s = setup();
    let checkout = s.rules.allow_write[0].clone();
    let ro_dir = checkout.join("locked-dir");
    let rw_dir = checkout.join("open-dir");
    std::fs::create_dir_all(&ro_dir).unwrap();
    std::fs::create_dir_all(&rw_dir).unwrap();
    std::fs::write(ro_dir.join("a.txt"), "one").unwrap();
    std::fs::write(checkout.join("README.md"), "readme").unwrap();

    let dir_only = s
        .rules
        .clone()
        .with_read_only(&checkout, &["locked-dir".to_owned()])
        .unwrap();
    let plan = build_landlock_plan(&dir_only, None).expect("whole dir is Landlock-expressible");
    assert!(
        !plan.rules.iter().any(|r| r.path == checkout),
        "checkout itself must not be emitted when it has a tighter child"
    );
    assert!(
        plan.rules
            .iter()
            .any(|r| r.path == ro_dir && r.access == Access::ReadExec)
    );
    assert!(
        plan.rules
            .iter()
            .any(|r| r.path == rw_dir && r.access == Access::ReadWrite)
    );

    let with_file = s
        .rules
        .clone()
        .with_read_only(&checkout, &["README.md".to_owned()])
        .unwrap();
    assert!(
        build_landlock_plan(&with_file, None).is_err(),
        "regular file inside writable dir must fail closed for Landlock"
    );

    let with_missing = s
        .rules
        .clone()
        .with_read_only(&checkout, &["does-not-exist".to_owned()])
        .unwrap();
    assert!(
        build_landlock_plan(&with_missing, None).is_err(),
        "nonexistent read_only path inside writable dir must fail closed for Landlock"
    );

    // A read_only file inside an already non-writable allow_read directory is fine.
    let lib_file = s.rules.allow_read[0].join("skill.md");
    let in_lib = s.rules.clone().with_git_control(&[lib_file]).unwrap();
    assert!(build_landlock_plan(&in_lib, None).is_ok());
}

#[test]
fn planner_handles_transcripts_and_fails_closed_on_fresh_session() {
    let s = setup();
    let base = std::fs::canonicalize(s.guard.path()).unwrap();
    let config = claude_folder(&base);
    let projects = config.join("projects");
    let checkout = s.rules.allow_write[0].clone();

    let resumed = s
        .rules
        .clone()
        .with_claude_transcripts(&projects, Some("own"), &PathBuf::from("/work/app"))
        .unwrap_or_else(|_| {
            // `/work/app` may not exist on the host; use `checkout` and pre-create `own` there.
            let name =
                crate::agents::claude_history::project_folder_name(&checkout.to_string_lossy());
            let dir = projects.join(name);
            std::fs::create_dir_all(dir.join("own")).unwrap();
            std::fs::write(dir.join("own.jsonl"), "own").unwrap();
            s.rules
                .clone()
                .with_claude_transcripts(&projects, Some("own"), &checkout)
                .unwrap()
        });
    let plan = build_landlock_plan(&resumed, None).expect("existing session is expressible");
    assert!(!plan.rules.iter().any(|r| r.path == projects));
    assert!(
        plan.rules
            .iter()
            .any(|r| r.path.ends_with("own.jsonl") && r.access == Access::ReadWrite)
    );
    assert!(
        plan.rules
            .iter()
            .any(|r| r.path.ends_with("own") && r.access == Access::ReadWrite)
    );

    let fresh = s
        .rules
        .clone()
        .with_claude_transcripts(&projects, None, &checkout)
        .unwrap();
    assert!(
        build_landlock_plan(&fresh, None).is_err(),
        "fresh session must fail closed for Landlock"
    );

    let closed = s
        .rules
        .clone()
        .with_closed_claude_folder(&projects)
        .unwrap();
    let closed_plan = build_landlock_plan(&closed, None).expect("closed folder is expressible");
    assert!(!closed_plan.rules.iter().any(|r| r.path == projects));
    assert!(
        !closed_plan
            .rules
            .iter()
            .any(|r| r.path == config.join("history.jsonl"))
    );
}

#[test]
fn planner_for_proof_isolates_proc_allows_dev_null_and_denies_secrets() {
    let s = setup();
    let base = std::fs::canonicalize(s.guard.path()).unwrap();
    let secret_dir = base.join("home/.ssh");
    std::fs::create_dir_all(&secret_dir).unwrap();
    let plan =
        build_landlock_plan(&s.rules, Some(std::slice::from_ref(&secret_dir))).expect("proof plan");
    assert!(plan.deny_net);
    assert!(
        plan.rules
            .iter()
            .any(|r| r.path == Path::new("/dev/null") && r.access == Access::ReadWrite)
    );
    assert!(
        !plan.rules.iter().any(|r| r.path == Path::new("/proc")),
        "/proc itself must not be granted wholesale"
    );
    assert!(
        !plan.rules.iter().any(|r| {
            r.path.parent() == Some(Path::new("/proc"))
                && r.path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        }),
        "numeric /proc/<pid> entries must be omitted"
    );
    assert!(!plan.rules.iter().any(|r| r.path == secret_dir));
}

#[test]
fn bwrap_builder_orders_mounts_and_handles_missing_optional_paths() {
    let s = setup();
    let base = std::fs::canonicalize(s.guard.path()).unwrap();
    let checkout = s.rules.allow_write[0].clone();
    std::fs::write(checkout.join("README.md"), "readme").unwrap();
    let missing = checkout.join("nonexistent-ro");
    let rules = s
        .rules
        .clone()
        .with_read_only(
            &checkout,
            &["README.md".to_owned(), "nonexistent-ro".to_owned()],
        )
        .unwrap();
    let args = build_bwrap_args(&rules, None).unwrap();
    let rendered: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(&rendered[..2], ["--bind", "/"]);
    let tmpfs_idx = rendered
        .windows(2)
        .position(|w| w == ["--tmpfs", s.data.to_str().unwrap()])
        .expect("--tmpfs data");
    let run_idx = rendered
        .windows(3)
        .position(|w| {
            w == [
                "--bind",
                s.rules.run_dir.to_str().unwrap(),
                s.rules.run_dir.to_str().unwrap(),
            ]
        })
        .expect("--bind run_dir");
    let ro_idx = rendered
        .windows(3)
        .position(|w| {
            w == [
                "--ro-bind",
                checkout.join("README.md").to_str().unwrap(),
                checkout.join("README.md").to_str().unwrap(),
            ]
        })
        .expect("--ro-bind README.md");
    assert!(tmpfs_idx < run_idx && run_idx < ro_idx);
    assert!(
        !rendered.iter().any(|a| a == missing.to_str().unwrap()),
        "nonexistent read_only path must not be passed to bwrap"
    );

    let secret = base.join("secret-dir");
    std::fs::create_dir_all(&secret).unwrap();
    let proof_args: Vec<String> = build_bwrap_args(&s.rules, Some(&[secret]))
        .unwrap()
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(&proof_args[..2], ["--ro-bind", "/"]);
    assert!(proof_args.contains(&"--unshare-net".to_owned()));
    assert!(proof_args.contains(&"--unshare-pid".to_owned()));
}

#[test]
fn unavailable_and_proof_unavailable_fail_closed_without_backends() {
    let helper = Path::new("/tmp/helper");
    let bwrap = Path::new("/usr/bin/bwrap");
    assert!(unavailable_with(None, None, None).is_some());
    assert!(unavailable_with(Some(4), None, None).is_some());
    assert!(unavailable_with(Some(1), Some(helper), None).is_none());
    assert!(unavailable_with(None, None, Some(bwrap)).is_none());

    assert!(proof_unavailable_with(Ok(Vec::new()), Some(3), Some(helper), None).is_some());
    assert!(proof_unavailable_with(Ok(Vec::new()), Some(4), None, None).is_some());
    assert!(proof_unavailable_with(Ok(Vec::new()), Some(4), Some(helper), None).is_none());
    assert!(proof_unavailable_with(Ok(Vec::new()), Some(3), None, Some(bwrap)).is_none());
    assert!(
        proof_unavailable_with(
            Err(CoreError::EngineUnavailable("missing HOME".into())),
            Some(4),
            Some(helper),
            Some(bwrap)
        )
        .is_some()
    );
}

#[test]
fn non_landlock_rules_fail_closed_when_bwrap_is_absent_and_probe_is_ready() {
    assert_eq!(
        unavailable(),
        None,
        "Linux test host must support confinement"
    );
    if !bwrap_available() {
        assert!(
            resolve_helper_bin().is_some(),
            "orbyn-confine helper must be resolved when bwrap is absent"
        );
    }
    if !bwrap_available() && landlock_abi().is_some() {
        let s = setup();
        let checkout = s.rules.allow_write[0].clone();
        std::fs::write(checkout.join("README.md"), "readme").unwrap();
        let rules = s
            .rules
            .clone()
            .with_read_only(&checkout, &["README.md".to_owned()])
            .unwrap();
        let mut command = crate::host::process::resolve("sh").unwrap();
        assert!(
            matches!(
                rules.wrap(&mut command),
                Err(CoreError::EngineUnavailable(_))
            ),
            "without bwrap, regular file read_only inside writable checkout must fail closed"
        );
    }
}

#[test]
fn data_denial_allowances_and_read_only_dir_are_enforced() {
    let s = setup();
    let cwd = s.rules.allow_write[0].clone();
    for denied in ["orbyn.sqlite3", "service.json", "runs/other/mcp.json"] {
        let out = run(
            &s.rules,
            &cwd,
            &format!("cat '{}'", s.data.join(denied).display()),
        );
        assert!(!out.status.success(), "{denied} was readable: {out:?}");
        assert!(out.stdout.is_empty(), "{denied}");
    }
    let out = run(&s.rules, &cwd, &format!("ls '{}'", s.data.display()));
    assert!(!out.status.success());
    let out = run(
        &s.rules,
        &cwd,
        &format!("echo x > '{}/new'", s.data.display()),
    );
    assert!(!out.status.success());
    assert!(!s.data.join("new").exists());

    // Allowances work.
    let out = run(
        &s.rules,
        &cwd,
        &format!("cat '{}'", s.data.join("runs/mine/mcp.json").display()),
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"mine");
    let out = run(
        &s.rules,
        &cwd,
        &format!("echo ok > '{}/runs/mine/note'", s.data.display()),
    );
    assert!(out.status.success(), "{out:?}");
    let out = run(
        &s.rules,
        &cwd,
        &format!("cat '{}'", s.data.join("workspace/lib/skill.md").display()),
    );
    assert_eq!(out.stdout, b"skill");
    let out = run(
        &s.rules,
        &cwd,
        &format!("echo x > '{}/workspace/lib/new'", s.data.display()),
    );
    assert!(!out.status.success());

    // Whole read-only directory inside writable checkout works on both Landlock and bwrap.
    let locked = cwd.join("locked");
    let writable = cwd.join("writable");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::create_dir_all(&writable).unwrap();
    std::fs::write(locked.join("keep.txt"), "keep").unwrap();
    let rules = s
        .rules
        .clone()
        .with_read_only(&cwd, &["locked".to_owned()])
        .unwrap();
    let out = run(
        &rules,
        &cwd,
        "cat locked/keep.txt && echo ok > writable/out.txt",
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"keep");
    let out = run(&rules, &cwd, "echo bad >> locked/keep.txt");
    assert!(!out.status.success(), "{out:?}");
    let out = run(&rules, &cwd, "mv locked locked-moved");
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(
        std::fs::read_to_string(locked.join("keep.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn piped_engine_spawn_is_confined_and_scrubs_data_dir_env() {
    let s = setup();
    let sh = crate::host::process::resolve("sh").unwrap();
    let script = format!(
        "test -z \"$ORBYN_DATA_DIR\" && cat '{}' || echo denied",
        s.data.join("orbyn.sqlite3").display()
    );
    let args = [OsString::from("-c"), OsString::from(script)];
    let mut process =
        spawn_engine_confined(&sh, &args, &s.rules.allow_write[0], &[], Some(&s.rules))
            .expect("starts under Linux confinement");
    let mut out = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut process.stdout, &mut out)
        .await
        .unwrap();
    process.child.wait().await.unwrap();
    assert_eq!(out.trim(), "denied");
}

#[test]
fn data_folder_and_ancestors_cannot_be_renamed_and_closed_folder_is_denied() {
    let guard = TempDir::new();
    let base = std::fs::canonicalize(guard.path()).unwrap();
    let data = base.join("home/apps/Orbyn");
    let closed = base.join("closed-codex");
    std::fs::create_dir_all(data.join("runs/mine")).unwrap();
    std::fs::create_dir_all(&closed).unwrap();
    std::fs::write(data.join("service.json"), "secret").unwrap();
    std::fs::write(closed.join("auth.json"), "token").unwrap();

    let rules = Confinement::new(&data, &data.join("runs/mine"), &[], &[])
        .unwrap()
        .with_closed_folder(&closed)
        .unwrap();
    let cwd = data.join("runs/mine");
    for ancestor in data.ancestors().take_while(|a| a.starts_with(&base)) {
        let out = run(
            &rules,
            &cwd,
            &format!("mv '{0}' '{0}-moved'", ancestor.display()),
        );
        assert!(!out.status.success(), "{} was renamed", ancestor.display());
        assert!(ancestor.exists());
    }
    let out = run(
        &rules,
        &cwd,
        &format!("cat '{}'", closed.join("auth.json").display()),
    );
    assert!(!out.status.success() && out.stdout.is_empty());
    let out = run(&rules, &cwd, &format!("ls '{}'", closed.display()));
    assert!(!out.status.success());
}

#[test]
fn transcripts_with_existing_session_and_closed_claude_folder_are_isolated() {
    let s = setup();
    let base = std::fs::canonicalize(s.guard.path()).unwrap();
    let config = claude_folder(&base);
    let projects = config.join("projects");
    let cwd = s.rules.allow_write[0].clone();
    let app = projects.join("-work-app");
    let project_name = crate::agents::claude_history::project_folder_name(&cwd.to_string_lossy());
    let worker_project = projects.join(project_name);
    std::fs::create_dir_all(worker_project.join("own/subagents")).unwrap();
    std::fs::write(worker_project.join("own.jsonl"), "own").unwrap();
    std::fs::write(worker_project.join("own/subagents/a.jsonl"), "sub").unwrap();
    std::fs::write(worker_project.join("lead.jsonl"), "lead").unwrap();

    let rules = s
        .rules
        .clone()
        .with_claude_transcripts(&projects, Some("own"), &cwd)
        .unwrap();

    for denied in [
        worker_project.join("lead.jsonl"),
        app.join("lead.jsonl"),
        projects.join("-work-other/x.jsonl"),
        config.join("history.jsonl"),
    ] {
        let out = run(&rules, &cwd, &format!("cat '{}'", denied.display()));
        assert!(!out.status.success() && out.stdout.is_empty(), "{denied:?}");
    }
    for dir in [&worker_project, &projects] {
        let out = run(&rules, &cwd, &format!("ls '{}'", dir.display()));
        assert!(!out.status.success(), "{dir:?}");
    }
    let out = run(
        &rules,
        &cwd,
        &format!("cat '{}'", config.join(".claude.json").display()),
    );
    assert_eq!(out.stdout, b"login state");

    let own = worker_project.join("own.jsonl");
    let out = run(
        &rules,
        &cwd,
        &format!(
            "cat '{o}' && echo more >> '{o}' && cat '{w}/own/subagents/a.jsonl'",
            o = own.display(),
            w = worker_project.display(),
        ),
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"ownsub");
    assert_eq!(std::fs::read(&own).unwrap(), b"ownmore\n");

    // Non-Claude worker gets the whole folder closed.
    let closed_rules = s
        .rules
        .clone()
        .with_closed_claude_folder(&projects)
        .unwrap();
    let out = run(&closed_rules, &cwd, &format!("cat '{}'", own.display()));
    assert!(!out.status.success() && out.stdout.is_empty());
}

#[test]
fn proof_denies_linked_secrets_and_account_home_while_keeping_toolchain() {
    if proof_unavailable().is_some() {
        return;
    }
    let guard = TempDir::new();
    let base = std::fs::canonicalize(guard.path()).unwrap();
    let data = base.join("data");
    let run_dir = data.join("runs/p");
    std::fs::create_dir_all(&run_dir).unwrap();
    let rules = Confinement::new(&data, &run_dir, &[], &[]).unwrap();

    let home = base.join("home");
    let account = base.join("account");
    let dotfiles = base.join("dotfiles");
    for folder in [".ssh", ".cargo", ".local/share/keyrings"] {
        std::fs::create_dir_all(dotfiles.join(folder)).unwrap();
        std::fs::write(dotfiles.join(folder).join("file"), "val").unwrap();
    }
    std::fs::create_dir_all(&home).unwrap();
    for folder in [".ssh", ".cargo", ".local/share/keyrings"] {
        let link = home.join(folder);
        if let Some(parent) = link.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::os::unix::fs::symlink(dotfiles.join(folder), link).unwrap();
    }
    std::fs::create_dir_all(account.join(".aws")).unwrap();
    std::fs::write(account.join(".aws/credentials"), "key").unwrap();
    std::fs::create_dir_all(home.join(".gnupg")).unwrap();
    std::fs::write(dotfiles.join("gnupg-key"), "gpg").unwrap();
    std::os::unix::fs::symlink(dotfiles.join("gnupg-key"), home.join(".gnupg/key")).unwrap();

    for denied in [
        home.join(".ssh/file"),
        dotfiles.join(".ssh/file"),
        home.join(".local/share/keyrings/file"),
        dotfiles.join(".local/share/keyrings/file"),
        dotfiles.join("gnupg-key"),
        account.join(".aws/credentials"),
    ] {
        let out = run_proof(
            &rules,
            &run_dir,
            Some(home.clone().into_os_string()),
            Some(account.clone()),
            &format!("cat '{}'", denied.display()),
        )
        .unwrap();
        assert!(!out.status.success() && out.stdout.is_empty(), "{denied:?}");
    }
    let cargo_out = run_proof(
        &rules,
        &run_dir,
        Some(home.clone().into_os_string()),
        Some(account.clone()),
        &format!("cat '{}'", home.join(".cargo/file").display()),
    )
    .unwrap();
    assert!(cargo_out.status.success(), "{cargo_out:?}");
    assert_eq!(cargo_out.stdout, b"val");
}

#[test]
fn helper_rejects_malformed_args_and_never_runs_unconfined() {
    let Some(helper) = resolve_helper_bin() else {
        return;
    };
    let out = std::process::Command::new(&helper)
        .args(["__orbyn_confine_exec", "--bogus-flag", "--", "/bin/true"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn crew_worker_linked_worktree_with_user_git_and_fresh_transcripts_starts() {
    if !bwrap_available() {
        return;
    }
    let guard = TempDir::new();
    let base = std::fs::canonicalize(guard.path()).unwrap();
    let project = base.join("project");
    let data = base.join("data");
    let run_dir = data.join("runs/w");
    let lib = data.join("library");
    let wt = data.join("crew/worktrees/t1");
    let claude = base.join("claude/projects");
    for dir in [&project, &run_dir, &lib, claude.parent().unwrap()] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(project.join("base.txt"), "base\n").unwrap();
    crate::testing::run_git(&project, &["init", "-q", "-b", "main"]);
    crate::testing::run_git(&project, &["config", "user.email", "t@example.com"]);
    crate::testing::run_git(&project, &["config", "user.name", "T"]);
    crate::testing::run_git(&project, &["add", "."]);
    crate::testing::run_git(&project, &["commit", "-q", "-m", "base"]);
    crate::testing::run_git(
        &project,
        &[
            "worktree",
            "add",
            "-q",
            "--no-track",
            "-b",
            "t1",
            wt.to_str().unwrap(),
        ],
    );
    let rules = Confinement::new(&data, &run_dir, &[&lib], &[&wt, &project]).unwrap();
    let rules = super::read_only::close_checkout(
        rules,
        &wt,
        &[("note.txt".to_owned(), false)],
        &super::read_only::UserGit::from_process(),
    )
    .unwrap()
    .with_claude_transcripts(&claude, None, &wt)
    .unwrap();
    let out = run(&rules, &wt, "git status --short && echo ok > note.txt");
    assert!(out.status.success(), "{out:?}");
}
