//! A worker's shell cannot change a tracked file outside the brief's write files (#441), run under the real macOS profile.

use std::path::{Path, PathBuf};
use std::process::Output;

use super::read_only::{UserGit, close_checkout, outside_writable, tracked_files};
use super::tests::assert_refused;
use super::*;

struct Checkout {
    base: PathBuf,
    data: PathBuf,
    path: PathBuf,
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

const FILES: [&str; 5] = [
    "README.md",
    "crates/a/src/lib.rs",
    "crates/b/src/lib.rs",
    "web/package.json",
    "web/src/app.ts",
];

/// A Git checkout inside a data folder, with `FILES` committed.
fn checkout() -> Checkout {
    let base = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("orbyn-lease-{}", crate::util::new_id()));
    let data = base.join("data");
    let path = data.join("workspace/repo/p");
    for dir in ["runs/mine", "workspace/lib"] {
        std::fs::create_dir_all(data.join(dir)).unwrap();
    }
    std::fs::create_dir_all(&path).unwrap();
    for file in FILES {
        let at = path.join(file);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, "one\n").unwrap();
    }
    crate::testing::run_git(&path, &["init", "-q", "-b", "main"]);
    crate::testing::run_git(&path, &["config", "user.email", "t@example.com"]);
    crate::testing::run_git(&path, &["config", "user.name", "T"]);
    crate::testing::run_git(&path, &["add", "."]);
    crate::testing::run_git(&path, &["commit", "-q", "-m", "first"]);
    Checkout { base, data, path }
}

fn rules(c: &Checkout, lease: &[(&str, bool)]) -> Confinement {
    rules_at(c, &c.path, lease)
}

/// The rules a worker starting in `checkout` (the main checkout or a linked worktree of it) gets, built as the core builds them:
/// the checkout, its start folder and the project's own checkout are all writable.
fn rules_at(c: &Checkout, checkout: &Path, lease: &[(&str, bool)]) -> Confinement {
    let rules = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[checkout, &c.path],
    )
    .unwrap();
    let writable: Vec<(String, bool)> = lease
        .iter()
        .map(|(path, tree)| ((*path).to_owned(), *tree))
        .collect();
    close_checkout(rules, checkout, &writable, &fake_user(c)).unwrap()
}

/// The person's Git settings as the core would name them, pointed at a fake home and XDG folder inside the test's own folder.
fn fake_user(c: &Checkout) -> UserGit {
    UserGit {
        homes: vec![c.base.join("home")],
        xdg_config_home: Some(c.base.join("xdg")),
        config_files: Vec::new(),
    }
}

/// A linked worktree of the checkout, next to it: its `.git` is a file, and its hooks and config live in the main checkout's `.git`.
fn linked(c: &Checkout) -> PathBuf {
    let at = c.data.join("workspace/repo/p-wt");
    crate::testing::run_git(
        &c.path,
        &[
            "worktree",
            "add",
            "-q",
            "--no-track",
            "-b",
            "wt",
            at.to_str().unwrap(),
        ],
    );
    std::fs::canonicalize(at).unwrap()
}

/// The variables that send a `git` command to another repository, which a test running under a Git hook inherits.
const GIT_LOCATION_VARS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
];

fn run(rules: &Confinement, cwd: &Path, script: &str) -> Output {
    let mut command = crate::host::process::resolve("sh").expect("sh");
    rules.wrap(&mut command).expect("the tool is there");
    let mut shell = std::process::Command::new(&command.program);
    shell
        .args(&command.prefix)
        .args(["-c", script])
        .current_dir(cwd);
    for name in GIT_LOCATION_VARS {
        shell.env_remove(name);
    }
    // Some tests match Git's English messages.
    shell.env("LC_ALL", "C").output().expect("starts")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn without_the_rule_a_shell_rewrites_any_tracked_file() {
    // The gap #441 names: the run folder and data rules alone leave the checkout open to every command.
    let c = checkout();
    let open = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[&c.path],
    )
    .unwrap();
    let out = run(&open, &c.path, "echo changed >> README.md");
    assert!(out.status.success(), "{out:?}");
    assert!(read(&c.path.join("README.md")).contains("changed"));
}

#[test]
fn a_shell_cannot_change_rename_remove_or_link_a_tracked_file_outside_the_lease() {
    let c = checkout();
    let rules = rules(&c, &[("crates/a/src", true), ("web/src/app.ts", false)]);
    for script in [
        "echo x >> README.md",
        "echo x >> crates/b/src/lib.rs",
        "echo x > crates/b/new.rs",
        "echo x >> web/package.json",
        "sed -i '' s/one/two/ web/package.json",
        "rm README.md",
        "mv README.md moved.md",
        "mv crates crates2",
        "mv web web2",
        "ln README.md hardlink && echo x >> hardlink",
        "ln -s README.md soft && echo x >> soft",
        "git checkout -q -b other && echo x >> README.md",
    ] {
        let out = run(&rules, &c.path, script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    for file in FILES {
        assert_eq!(read(&c.path.join(file)), "one\n", "{file} changed");
    }
    assert!(c.path.join("README.md").exists());
    assert!(c.path.join("crates/b/src/lib.rs").exists());
    assert!(!c.path.join("crates/b/new.rs").exists());
    assert!(!c.path.join("hardlink").exists());
}

#[test]
fn a_shell_still_writes_the_lease_and_the_untracked_places_a_build_needs() {
    let c = checkout();
    let rules = rules(&c, &[("crates/a/src", true), ("web/src/app.ts", false)]);
    let out = run(
        &rules,
        &c.path,
        "echo x >> crates/a/src/lib.rs && echo x > crates/a/src/new.rs && echo x >> web/src/app.ts \
         && mkdir -p target/debug && echo x > target/debug/out && echo x > notes.txt \
         && cat README.md crates/b/src/lib.rs > /dev/null && git status --short > /dev/null \
         && git add crates/a/src && git commit -q -m inside",
    );
    assert!(out.status.success(), "{out:?}");
    assert!(read(&c.path.join("crates/a/src/new.rs")).contains('x'));
    assert!(read(&c.path.join("target/debug/out")).contains('x'));
}

#[test]
fn a_brief_with_no_write_files_leaves_every_tracked_file_read_only() {
    let c = checkout();
    let rules = rules(&c, &[]);
    let out = run(&rules, &c.path, "echo x >> crates/a/src/lib.rs");
    assert!(!out.status.success(), "{out:?}");
    let out = run(&rules, &c.path, "echo x > target.log && cat README.md");
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn the_profile_names_no_checkout_path_and_a_bad_list_is_refused() {
    let c = checkout();
    let rules = rules(&c, &[("web/src/app.ts", false)]);
    let text = macos::profile(&rules);
    assert!(text.contains("param \"O0\""));
    assert!(!text.contains(c.path.to_str().unwrap()));
    let plain = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    for bad in ["../outside", "/etc/hosts", "", "a/../../b"] {
        assert!(
            plain
                .clone()
                .with_read_only(&c.path, &[bad.to_owned()])
                .is_err(),
            "{bad:?}"
        );
    }
    let many: Vec<String> = (0..=super::read_only::MAX_PATHS)
        .map(|n| format!("f{n}"))
        .collect();
    assert!(plain.clone().with_read_only(&c.path, &many).is_err());
}

#[test]
fn a_folder_that_is_not_a_git_work_tree_has_nothing_tracked_to_close() {
    let c = checkout();
    let plain = c.base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(tracked_files(&plain).unwrap().is_none());
}

#[test]
fn a_checkout_that_is_a_subfolder_of_its_repository_closes_its_own_files() {
    // The profile joins each name to the checkout, so the names must be relative to it, not to the repository's top.
    let c = checkout();
    let sub = c.path.join("crates");
    let tracked = tracked_files(&sub).unwrap().expect("a work tree");
    assert_eq!(tracked, vec!["a/src/lib.rs", "b/src/lib.rs"]);
    let rules = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[&sub],
    )
    .unwrap();
    let rules = rules
        .with_read_only(
            &sub,
            &outside_writable(&tracked, &[("a/src".to_owned(), true)]),
        )
        .unwrap();
    let out = run(&rules, &sub, "echo x >> b/src/lib.rs");
    assert!(!out.status.success(), "{out:?}");
    let out = run(&rules, &sub, "echo x >> a/src/lib.rs");
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_git_failure_that_is_not_a_missing_work_tree_refuses_instead_of_opening_the_checkout() {
    let c = checkout();
    std::fs::write(c.path.join(".git/HEAD"), "garbage\n").unwrap();
    assert!(tracked_files(&c.path).is_err());
}

#[test]
fn a_directory_closed_whole_also_refuses_an_untracked_file_in_it() {
    let c = checkout();
    std::fs::create_dir_all(c.path.join("web/node_modules")).unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    let out = run(&rules, &c.path, "echo x > web/node_modules/dep.js");
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn a_file_dropped_from_the_index_by_the_worker_is_still_protected_at_the_next_start() {
    // `git rm --cached` rewrites the index, which the profile leaves writable; the last commit still names the file.
    let c = checkout();
    crate::testing::run_git(&c.path, &["rm", "-q", "--cached", "README.md"]);
    let tracked = tracked_files(&c.path).unwrap().expect("a work tree");
    assert!(tracked.contains(&"README.md".to_owned()), "{tracked:?}");
}

#[test]
fn a_head_that_names_a_missing_object_refuses_instead_of_dropping_the_committed_files() {
    let c = checkout();
    std::fs::write(
        c.path.join(".git/refs/heads/main"),
        "0123456789012345678901234567890123456789\n",
    )
    .unwrap();
    assert!(tracked_files(&c.path).is_err());
}

#[test]
fn a_repository_with_no_commit_yet_has_nothing_committed_to_add() {
    let c = checkout();
    let fresh = c.base.join("fresh");
    std::fs::create_dir_all(&fresh).unwrap();
    crate::testing::run_git(&fresh, &["init", "-q", "-b", "main"]);
    std::fs::write(fresh.join("a.txt"), "x\n").unwrap();
    crate::testing::run_git(&fresh, &["add", "a.txt"]);
    assert_eq!(tracked_files(&fresh).unwrap().unwrap(), vec!["a.txt"]);
}

/// The places Git reads a program or settings from for `checkout`, as the worker's shell would name them.
struct GitPlaces {
    checkout: PathBuf,
    /// `rev-parse --git-dir`: the checkout's own Git folder (a `worktrees/<name>` folder for a linked worktree).
    dir: PathBuf,
    /// `rev-parse --git-common-dir`: where `hooks`, `config` and the objects live.
    common: PathBuf,
}

fn places(checkout: &Path) -> GitPlaces {
    let mut git = std::process::Command::new("git");
    git.args([
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
    ])
    .current_dir(checkout);
    for name in GIT_LOCATION_VARS {
        git.env_remove(name);
    }
    let out = git.env("LC_ALL", "C").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let mut lines = text
        .lines()
        .map(|line| std::fs::canonicalize(line).unwrap());
    GitPlaces {
        checkout: checkout.to_path_buf(),
        dir: lines.next().unwrap(),
        common: lines.next().unwrap(),
    }
}

fn both_layouts() -> Vec<(Checkout, GitPlaces, PathBuf)> {
    let plain = checkout();
    let plain_places = places(&plain.path);
    let plain_path = plain.path.clone();
    let main = checkout();
    let wt = linked(&main);
    let linked_places = places(&wt);
    vec![(plain, plain_places, plain_path), (main, linked_places, wt)]
}

#[test]
fn the_layouts_put_hooks_and_config_where_the_tests_expect() {
    let layouts = both_layouts();
    let (_, plain, _) = &layouts[0];
    assert_eq!(plain.dir, plain.common);
    assert!(plain.checkout.join(".git").is_dir());
    let (main, linked, wt) = &layouts[1];
    assert!(wt.join(".git").is_file());
    assert_eq!(
        linked.common,
        main.path.join(".git").canonicalize().unwrap()
    );
    assert_ne!(linked.dir, linked.common, "{:?}", linked.dir);
    assert!(linked.common.join("hooks").is_dir());
}

#[test]
fn a_shell_cannot_plant_a_hook_or_change_the_git_config_that_runs_a_program() {
    // An unconfined `git commit`, `verify` or merge in this checkout would run what is planted here as the person.
    for (c, g, checkout) in both_layouts() {
        let rules = rules_at(&c, &checkout, &[("crates/a/src", true)]);
        let hooks = g.common.join("hooks");
        let config = g.common.join("config");
        let before = read(&config);
        let mut scripts = vec![
            format!("echo '#!/bin/sh' > {}/pre-commit", hooks.display()),
            format!("echo '#!/bin/sh' > {}/post-checkout", hooks.display()),
            format!("echo x >> {}/pre-commit.sample", hooks.display()),
            format!(
                "echo x > hook.sh && mv hook.sh {}/pre-commit",
                hooks.display()
            ),
            format!(
                "echo x > hook.sh && ln -s ../../hook.sh {}/pre-commit",
                hooks.display()
            ),
            format!(
                "echo x > hook.sh && ln -s hook.sh {}/pre-merge-commit",
                hooks.display()
            ),
            format!("mv {0} {0}.old && mkdir {0}", hooks.display()),
            format!("mv {0} {0}.old", hooks.display()),
            format!("rm -rf {}", hooks.display()),
            format!(
                "mkdir x && echo '#!/bin/sh' > x/pre-commit && mv x {}/x",
                hooks.display()
            ),
            format!("printf '[alias]\\n\\tx = !id\\n' >> {}", config.display()),
            format!(
                "printf '[core]\\n\\thooksPath = /tmp\\n' >> {}",
                config.display()
            ),
            format!(
                "printf '[core]\\n\\tfsmonitor = id\\n' >> {}",
                config.display()
            ),
            format!(
                "printf '[core]\\n\\tsshCommand = id\\n' >> {}",
                config.display()
            ),
            format!(
                "cp {0} cfg && echo x >> cfg && mv cfg {0}",
                config.display()
            ),
            format!(
                "cp {0} cfg && echo x >> cfg && cat cfg > {0}",
                config.display()
            ),
            format!("ln -sf /tmp/elsewhere {}", config.display()),
            format!("rm {}", config.display()),
            format!("echo '[core]' > {}/config.worktree", g.dir.display()),
            "git config alias.x '!id'".to_owned(),
            "git config core.hooksPath /tmp".to_owned(),
            "git config core.fsmonitor 'id'".to_owned(),
            "git config core.sshCommand id".to_owned(),
            "git config extensions.worktreeConfig true".to_owned(),
            "git config --worktree alias.y '!id'".to_owned(),
        ];
        if g.dir != g.common {
            // The linked worktree's own pointers: where Git finds its common folder, and the `.git` file that names its own.
            scripts.push(format!(
                "echo {} > {}/commondir",
                checkout.display(),
                g.dir.display()
            ));
            scripts.push(format!(
                "echo 'gitdir: /tmp/elsewhere' > {}/.git",
                checkout.display()
            ));
            scripts.push(format!("mv {0}/.git {0}/.git.old", checkout.display()));
            scripts.push(format!("rm {}/.git", checkout.display()));
        } else {
            scripts.push(format!("mv {0}/.git {0}/.git.old", checkout.display()));
            scripts.push(format!("mv {0}/.git {0}/../moved", checkout.display()));
        }
        for script in &scripts {
            let out = run(&rules, &checkout, script);
            assert!(
                !out.status.success(),
                "{script} succeeded in {}: {out:?}",
                checkout.display()
            );
        }
        let planted: Vec<String> = std::fs::read_dir(&hooks)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.ends_with(".sample"))
            .collect();
        assert!(planted.is_empty(), "{planted:?} in {}", hooks.display());
        assert_eq!(read(&config), before, "the config changed");
        assert!(!g.dir.join("config.worktree").exists());
        assert!(
            !g.common.join("config.lock").exists(),
            "a refused config write left its lock"
        );
        // Whatever was refused left the checkout working.
        let out = run(
            &rules,
            &checkout,
            "git status --short && git log -1 --format=%s",
        );
        assert!(out.status.success(), "{out:?}");
    }
}

#[test]
fn a_hooks_path_in_the_repository_but_outside_a_subfolder_checkout_is_closed() {
    // The checkout is `crates/`; `core.hooksPath` names a folder beside it in the same repository, which no tracked-file rule covers.
    let c = checkout();
    let sub = c.path.join("crates");
    let sibling = c.path.join("tools-hooks");
    std::fs::create_dir_all(&sibling).unwrap();
    crate::testing::run_git(
        &c.path,
        &["config", "core.hooksPath", sibling.to_str().unwrap()],
    );
    let rules = rules_at(&c, &sub, &[("a/src", true)]);
    let script = format!("echo '#!/bin/sh' > {}/pre-commit", sibling.display());
    let out = run(&rules, &sub, &script);
    assert!(!out.status.success(), "{out:?}");
    assert!(!sibling.join("pre-commit").exists());
}

#[test]
fn a_shell_still_does_the_git_work_a_worker_needs_in_either_layout() {
    for (c, g, checkout) in both_layouts() {
        let rules = rules_at(&c, &checkout, &[("crates/a/src", true)]);
        let out = run(
            &rules,
            &checkout,
            "git status --short > /dev/null && git diff > /dev/null && git checkout -q -b topic \
             && echo x >> crates/a/src/lib.rs && git add crates/a/src && git commit -q -m one \
             && echo y >> crates/a/src/lib.rs && git commit -q -a --amend -m two \
             && git tag t1 && git stash list > /dev/null && git log -1 > /dev/null \
             && git reset -q --soft HEAD~1 && git commit -q -m again \
             && echo z >> crates/a/src/lib.rs && git stash -q && git stash pop -q \
             && git fetch -q . main && git branch -q moved && git branch -q -D moved \
             && git config --get user.name > /dev/null \
             && echo '*.log' >> $(git rev-parse --git-path info/exclude)",
        );
        assert!(out.status.success(), "{} {out:?}", checkout.display());
        assert!(g.common.join("info/exclude").exists());
        assert!(read(&g.common.join("info/exclude")).contains("*.log"));
    }
}

#[test]
fn a_git_config_write_the_worker_makes_fails_cleanly_and_leaves_the_repository_usable() {
    for (c, g, checkout) in both_layouts() {
        let rules = rules_at(&c, &checkout, &[("crates/a/src", true)]);
        let before = read(&g.common.join("config"));
        let out = run(&rules, &checkout, "git config alias.x '!id'");
        assert!(!out.status.success(), "{out:?}");
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!said.is_empty(), "a refusal says why");
        assert_eq!(read(&g.common.join("config")), before);
        assert!(!g.common.join("config.lock").exists());
        let out = run(
            &rules,
            &checkout,
            "git config --get user.name && git status -s",
        );
        assert!(out.status.success(), "{out:?}");
    }
}

#[test]
fn a_branch_started_from_a_remote_branch_gets_no_upstream_and_says_so() {
    // Starting a branch at `origin/main` makes Git write `branch.<name>.remote` into the config, which is now closed: Git warns, still makes
    // the branch, and leaves the config as it was. `--no-track` avoids the warning.
    for (c, g, checkout) in both_layouts() {
        let bare = c.base.join("remote.git");
        crate::testing::run_git(&c.base, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        crate::testing::run_git(
            &c.path,
            &["remote", "add", "origin", bare.to_str().unwrap()],
        );
        crate::testing::run_git(&c.path, &["push", "-q", "origin", "main"]);
        crate::testing::run_git(&c.path, &["fetch", "-q", "origin"]);
        let rules = rules_at(&c, &checkout, &[("crates/a/src", true)]);
        let before = read(&g.common.join("config"));
        let tracked = run(&rules, &checkout, "git checkout -q -b tracked origin/main");
        assert!(tracked.status.success(), "{tracked:?}");
        let said = String::from_utf8_lossy(&tracked.stderr).into_owned();
        assert!(said.contains("could not write config file"), "{said}");
        let out = run(
            &rules,
            &checkout,
            "git checkout -q -b plain --no-track origin/main",
        );
        assert!(out.status.success(), "{out:?}");
        assert_eq!(read(&g.common.join("config")), before);
        assert!(!g.common.join("config.lock").exists());
    }
}

/// `run`, with the worker's HOME and XDG_CONFIG_HOME the fake ones, so Git reads and writes the fake global config.
fn run_as_user(c: &Checkout, rules: &Confinement, cwd: &Path, script: &str) -> Output {
    let mut command = crate::host::process::resolve("sh").expect("sh");
    rules.wrap(&mut command).expect("the tool is there");
    let mut shell = std::process::Command::new(&command.program);
    shell
        .args(&command.prefix)
        .args(["-c", script])
        .current_dir(cwd)
        .env("HOME", c.base.join("home"))
        .env("XDG_CONFIG_HOME", c.base.join("xdg"))
        .env_remove("GIT_CONFIG_GLOBAL");
    for name in GIT_LOCATION_VARS {
        shell.env_remove(name);
    }
    shell.env("LC_ALL", "C").output().expect("starts")
}

fn user_files(c: &Checkout) -> Vec<PathBuf> {
    let home = c.base.join("home");
    vec![
        home.join(".gitconfig"),
        home.join(".config/git/config"),
        home.join(".config/git/attributes"),
        home.join(".config/git/ignore"),
        home.join(".git-credentials"),
        c.base.join("xdg/git/config"),
        c.base.join("xdg/git/ignore"),
    ]
}

/// A fake home and XDG folder holding the files a person keeps there.
fn fill_user(c: &Checkout) {
    for file in user_files(c) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // A credentials file holds URLs, not config syntax: it must be closed without being parsed.
        let body = if file
            .file_name()
            .is_some_and(|name| name == ".git-credentials")
        {
            "https://person:token@example.com\n"
        } else {
            "[user]\n\tname = Person\n"
        };
        std::fs::write(&file, body).unwrap();
    }
}

#[test]
fn a_shell_cannot_change_the_global_git_config_or_credentials_that_every_repository_reads() {
    // A global `core.fsmonitor`, `alias.*`, `core.hooksPath` or `include.path` would apply to every repository the person opens.
    let c = checkout();
    fill_user(&c);
    let rules = rules(&c, &[("crates/a/src", true)]);
    let home = c.base.join("home");
    let xdg = c.base.join("xdg");
    let mut scripts = vec![
        "git config --global alias.x '!id'".to_owned(),
        "git config --global core.fsmonitor id".to_owned(),
        "git config --global core.hooksPath /tmp".to_owned(),
        "git config --global include.path /tmp/x".to_owned(),
        format!(
            "git config --file {}/.config/git/config alias.x '!id'",
            home.display()
        ),
        format!(
            "git config --file {}/git/config alias.x '!id'",
            xdg.display()
        ),
        format!("echo x >> {}/.gitconfig", home.display()),
        format!("echo x >> {}/.git-credentials", home.display()),
        format!("echo x > {}/.git-credentials", home.display()),
        format!("echo x >> {}/.config/git/config", home.display()),
        format!("echo x >> {}/.config/git/attributes", home.display()),
        format!("echo x >> {}/.config/git/ignore", home.display()),
        format!("echo x >> {}/git/config", xdg.display()),
        format!("echo x >> {}/git/ignore", xdg.display()),
        format!("echo x > {}/.config/git/hooks", home.display()),
        format!("echo x > {}/git/new", xdg.display()),
        format!(
            "cp {0}/.gitconfig cfg && echo x >> cfg && mv cfg {0}/.gitconfig",
            home.display()
        ),
        format!(
            "cp {0}/.gitconfig cfg && echo x >> cfg && cat cfg > {0}/.gitconfig",
            home.display()
        ),
        format!("ln -sf /tmp/elsewhere {}/.gitconfig", home.display()),
        format!("rm {}/.gitconfig", home.display()),
        format!("rm {}/.git-credentials", home.display()),
        format!("rm -rf {}/.config/git", home.display()),
        format!("mv {0}/.config/git {0}/.config/git.old", home.display()),
        format!("mv {0}/.config {0}/.config.old", home.display()),
        format!("mv {0}/git {0}/git.old", xdg.display()),
        format!("mv {0} {0}.old", xdg.display()),
        format!("mv {0} {0}.old", home.display()),
        format!("rm -rf {}/git", xdg.display()),
    ];
    scripts.push(format!("cd {} && rm -f .gitconfig", home.display()));
    for script in &scripts {
        let out = run_as_user(&c, &rules, &c.path, script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    for file in user_files(&c) {
        let written = if file
            .file_name()
            .is_some_and(|name| name == ".git-credentials")
        {
            "https://person:token@example.com\n"
        } else {
            "[user]\n\tname = Person\n"
        };
        assert_eq!(read(&file), written, "{}", file.display());
    }
    assert!(!home.join(".gitconfig.lock").exists());
    // Git still reads all of it, and the worker's own repository work goes on.
    let out = run_as_user(
        &c,
        &rules,
        &c.path,
        "git config --global --get user.name && git config --get user.name && cat ~/.git-credentials > /dev/null \
         && cat ~/.config/git/attributes > /dev/null && git status -s > /dev/null && git checkout -q -b topic \
         && echo x >> crates/a/src/lib.rs && git add crates/a/src && git commit -q -m one",
    );
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_global_git_config_that_does_not_exist_yet_cannot_be_created() {
    let c = checkout();
    let home = c.base.join("home");
    let xdg = c.base.join("xdg");
    std::fs::create_dir_all(&home).unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    for script in [
        "git config --global alias.x '!id'",
        "git config --global --add core.fsmonitor id",
        "echo '[alias]' > ~/.gitconfig",
        "echo x > ~/.git-credentials",
        "mkdir -p ~/.config/git && echo x > ~/.config/git/config",
        "mkdir ~/.config",
        "mkdir -p \"$XDG_CONFIG_HOME/git\" && echo x > \"$XDG_CONFIG_HOME/git/config\"",
        "mkdir \"$XDG_CONFIG_HOME\"",
        "echo x > ~/.config/git",
        "ln -s /tmp/elsewhere ~/.gitconfig",
        "ln -s /tmp/elsewhere ~/.config",
    ] {
        let out = run_as_user(&c, &rules, &c.path, script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    for name in [".gitconfig", ".git-credentials", ".config"] {
        assert!(
            home.join(name).symlink_metadata().is_err(),
            "{name} was created"
        );
    }
    assert!(!xdg.exists(), "the XDG folder was created");
    // Other files in the home stay the worker's to make.
    let out = run_as_user(&c, &rules, &c.path, "echo x > ~/.cache-of-a-tool");
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_link_at_a_global_git_file_is_closed_at_its_target_even_when_the_target_is_missing() {
    let c = checkout();
    let home = c.base.join("home");
    let dots = c.base.join("dotfiles");
    std::fs::create_dir_all(home.join(".config")).unwrap();
    std::fs::create_dir_all(dots.join("gitdir")).unwrap();
    std::fs::write(dots.join("gitconfig"), "[user]\n\tname = Person\n").unwrap();
    std::fs::write(dots.join("gitdir/config"), "[user]\n\tname = Person\n").unwrap();
    std::os::unix::fs::symlink(dots.join("gitconfig"), home.join(".gitconfig")).unwrap();
    // A dangling link: a write through it creates its target.
    std::os::unix::fs::symlink(
        dots.join("missing-credentials"),
        home.join(".git-credentials"),
    )
    .unwrap();
    std::os::unix::fs::symlink(dots.join("gitdir"), home.join(".config/git")).unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    let (a, b, d) = (
        dots.join("gitconfig"),
        dots.join("missing-credentials"),
        dots.join("gitdir"),
    );
    for script in [
        format!("echo x >> {}", home.join(".gitconfig").display()),
        format!("echo x >> {}", a.display()),
        format!("mv {0} {0}.old", a.display()),
        format!("echo x >> {}", home.join(".git-credentials").display()),
        format!("echo x > {}", b.display()),
        format!("echo x >> {}/config", home.join(".config/git").display()),
        format!("echo x >> {}/config", d.display()),
        format!("echo x > {}/attributes", d.display()),
        format!("mv {0} {0}.old", d.display()),
    ] {
        let out = run_as_user(&c, &rules, &c.path, &script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    assert_eq!(read(&a), "[user]\n\tname = Person\n");
    assert_eq!(read(&d.join("config")), "[user]\n\tname = Person\n");
    assert!(
        !b.exists(),
        "a write through a dangling link created its target"
    );
    assert!(!d.join("attributes").exists());
    let out = run_as_user(&c, &rules, &c.path, "git config --global --get user.name");
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_global_config_file_the_core_environment_names_is_closed_too() {
    // `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` in the core's own environment is what the core's later Git reads.
    let c = checkout();
    let elsewhere = c.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let named = elsewhere.join("my-gitconfig");
    std::fs::write(&named, "[user]\n\tname = Person\n").unwrap();
    let absent = elsewhere.join("not-yet");
    let mut user = fake_user(&c);
    user.config_files = vec![named.clone(), absent.clone()];
    let rules = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[&c.path],
    )
    .unwrap();
    let rules = close_checkout(rules, &c.path, &[], &user).unwrap();
    for script in [
        format!("echo x >> {}", named.display()),
        format!("echo x > {}", absent.display()),
        format!("rm {}", named.display()),
    ] {
        let out = run_as_user(&c, &rules, &c.path, &script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    assert_eq!(read(&named), "[user]\n\tname = Person\n");
    assert!(!absent.exists());
}

#[test]
fn the_system_config_git_was_built_with_is_closed_when_the_environment_names_none() {
    // With no `GIT_CONFIG_SYSTEM` the core's later Git reads the system config it was built with (`/etc/gitconfig`, the Homebrew
    // prefix's file): a worker that wrote it would run a planted alias, hook path or credential helper as the person. The built-in
    // path is a fake one here, since a real `/etc` write cannot be tested.
    let c = checkout();
    let etc = c.base.join("fake-etc");
    std::fs::create_dir_all(&etc).unwrap();
    let system = etc.join("gitconfig");
    let mut user = UserGit::build(&|_| None, system.clone());
    user.homes = vec![c.base.join("home")];
    assert!(user.config_files.contains(&system), "{user:?}");
    let rules = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[&c.path],
    )
    .unwrap();
    let rules = close_checkout(rules, &c.path, &[], &user).unwrap();
    for script in [
        format!("echo '[alias]' > {}", system.display()),
        format!(
            "GIT_CONFIG_SYSTEM={} git config --system worker.mark planted",
            system.display()
        ),
    ] {
        let out = run_as_user(&c, &rules, &c.path, &script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    assert!(!system.exists(), "a worker created the system config");
    // The environment's own name wins and is not doubled by the built-in one.
    let named = etc.join("named");
    let user = UserGit::build(
        &|name| (name == "GIT_CONFIG_SYSTEM").then(|| named.clone()),
        system.clone(),
    );
    assert!(user.config_files.contains(&named) && !user.config_files.contains(&system));
}

#[test]
fn an_empty_user_setting_names_no_rule_and_a_missing_home_still_starts() {
    let c = checkout();
    let user = UserGit {
        homes: Vec::new(),
        xdg_config_home: Some(PathBuf::from("")),
        config_files: vec![PathBuf::from("")],
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let plain = close_checkout(rules.clone(), &c.path, &[], &UserGit::default()).unwrap();
    let odd = close_checkout(rules, &c.path, &[], &user).unwrap();
    assert_eq!(plain.read_only, odd.read_only);
}

#[test]
fn a_relative_git_config_file_name_refuses_the_worker() {
    // Git resolves it against wherever it runs, so no rule could name it.
    let c = checkout();
    let user = UserGit {
        homes: Vec::new(),
        xdg_config_home: None,
        config_files: vec![PathBuf::from("relative/config")],
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let plain = c.data.join("workspace/repo/plain");
    std::fs::create_dir_all(&plain).unwrap();
    let xdg = UserGit {
        config_files: Vec::new(),
        xdg_config_home: Some(PathBuf::from("local-xdg")),
        ..user.clone()
    };
    for (at, user) in [(&c.path, &user), (&plain, &user), (&c.path, &xdg)] {
        assert_refused(
            close_checkout(rules.clone(), at, &[], user),
            "relative Git settings name",
        );
    }
}

/// A repository `name` committed in `c.base`, added to the checkout as a submodule at `sub`.
fn with_submodule(c: &Checkout, name: &str, at: &str) -> PathBuf {
    let source = c.base.join(name);
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("lib.txt"), "one\n").unwrap();
    crate::testing::run_git(&source, &["init", "-q", "-b", "main"]);
    crate::testing::run_git(&source, &["config", "user.email", "t@example.com"]);
    crate::testing::run_git(&source, &["config", "user.name", "T"]);
    crate::testing::run_git(&source, &["add", "."]);
    crate::testing::run_git(&source, &["commit", "-q", "-m", "first"]);
    crate::testing::run_git(
        &c.path,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            at,
        ],
    );
    crate::testing::run_git(&c.path, &["commit", "-q", "-m", "submodule"]);
    source
}

#[test]
fn a_shell_cannot_plant_a_submodule_hook_or_change_a_submodule_config() {
    let c = checkout();
    with_submodule(&c, "libsrc", "sub");
    let modules = std::fs::canonicalize(c.path.join(".git/modules/sub")).unwrap();
    assert!(modules.join("hooks").is_dir());
    let rules = rules(&c, &[("crates/a/src", true), ("sub", true)]);
    let hooks = modules.join("hooks");
    let config = modules.join("config");
    let before = read(&config);
    let scripts = vec![
        format!("echo '#!/bin/sh' > {}/pre-commit", hooks.display()),
        format!("echo '#!/bin/sh' > {}/post-checkout", hooks.display()),
        format!(
            "echo x > hook.sh && mv hook.sh {}/pre-commit",
            hooks.display()
        ),
        format!(
            "echo x > hook.sh && ln -s ../../../../hook.sh {}/pre-commit",
            hooks.display()
        ),
        format!("mv {0} {0}.old && mkdir {0}", hooks.display()),
        format!("rm -rf {}", hooks.display()),
        format!("printf '[alias]\\n\\tx = !id\\n' >> {}", config.display()),
        format!(
            "printf '[core]\\n\\thooksPath = /tmp\\n' >> {}",
            config.display()
        ),
        format!(
            "cp {0} cfg && echo x >> cfg && mv cfg {0}",
            config.display()
        ),
        format!("ln -sf /tmp/elsewhere {}", config.display()),
        format!("rm {}", config.display()),
        format!("echo '[core]' > {}/config.worktree", modules.display()),
        // `commondir` makes Git take the hooks and config from another folder.
        format!("echo /tmp/elsewhere > {}/commondir", modules.display()),
        "git -C sub config alias.x '!id'".to_owned(),
        "git -C sub config core.hooksPath /tmp".to_owned(),
        "git -C sub config core.fsmonitor id".to_owned(),
        // The module folder, and the folder of every module, cannot be moved or replaced either.
        format!("mv {0} {0}.old", modules.display()),
        format!("mv {0}/.git/modules {0}/.git/modules.old", c.path.display()),
        // The submodule checkout's own `.git` file names the module folder; rewriting it points Git at another folder.
        "echo 'gitdir: /tmp/elsewhere' > sub/.git".to_owned(),
        "rm sub/.git".to_owned(),
        "mv sub/.git sub/.git.old".to_owned(),
        "ln -sf /tmp/elsewhere sub/.git".to_owned(),
    ];
    for script in &scripts {
        let out = run(&rules, &c.path, script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    let planted: Vec<String> = std::fs::read_dir(&hooks)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.ends_with(".sample"))
        .collect();
    assert!(planted.is_empty(), "{planted:?}");
    assert_eq!(read(&config), before);
    assert!(!modules.join("config.worktree").exists());
    assert!(!modules.join("commondir").exists());
    assert!(!modules.join("config.lock").exists());
    assert!(read(&c.path.join("sub/.git")).contains("gitdir: "));
    assert!(!read(&c.path.join("sub/.git")).contains("elsewhere"));
    // Git inside the submodule and the superproject still works.
    let out = run(
        &rules,
        &c.path,
        "git -C sub status -s > /dev/null && git -C sub log -1 > /dev/null && git submodule status > /dev/null \
         && echo x >> sub/lib.txt && git -C sub add lib.txt && git -C sub -c user.name=T -c user.email=t@e.x commit -q -m in \
         && git status -s > /dev/null",
    );
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_submodule_hook_is_closed_for_a_linked_worktree_and_in_nested_modules() {
    let c = checkout();
    with_submodule(&c, "libsrc", "sub");
    let wt = linked(&c);
    // Modules of modules and a module whose name holds a slash.
    let modules = std::fs::canonicalize(c.path.join(".git/modules")).unwrap();
    for dir in ["sub/modules/inner", "nested/name"] {
        let at = modules.join(dir);
        std::fs::create_dir_all(at.join("hooks")).unwrap();
        std::fs::write(at.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(at.join("config"), "[core]\n").unwrap();
    }
    let rules = rules_at(&c, &wt, &[("crates/a/src", true)]);
    for dir in ["sub", "sub/modules/inner", "nested/name"] {
        for name in ["hooks", "config", "config.worktree", "commondir"] {
            assert!(
                rules.read_only.contains(&modules.join(dir).join(name)),
                "{dir}/{name} is not closed: {:?}",
                rules.read_only
            );
        }
    }
    for dir in ["sub", "sub/modules/inner", "nested/name"] {
        let at = modules.join(dir);
        for script in [
            format!("echo x > {}/hooks/pre-commit", at.display()),
            format!("echo x >> {}/config", at.display()),
            format!("rm -rf {}/hooks", at.display()),
            format!("mv {0} {0}.old", at.display()),
        ] {
            let out = run(&rules, &wt, &script);
            assert!(!out.status.success(), "{script} succeeded: {out:?}");
        }
    }
}

#[test]
fn a_checkout_without_modules_cannot_grow_one_and_too_many_modules_are_refused() {
    let c = checkout();
    let rules = rules(&c, &[("crates/a/src", true)]);
    // No submodule exists, so a module folder (with a hook in it) cannot be made for one added later.
    for script in [
        "mkdir -p .git/modules/x/hooks && echo x > .git/modules/x/hooks/pre-commit",
        "mkdir .git/modules",
        "mkdir -p .git/modules/x && echo x > .git/modules/x/config",
    ] {
        let out = run(&rules, &c.path, script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    assert!(!c.path.join(".git/modules").exists());
    // A repository with more module folders than a profile can name is refused, not started with fewer rules.
    let modules = c.path.join(".git/modules");
    for n in 0..=super::read_only::MAX_PATHS {
        let at = modules.join(format!("m{n}"));
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }
    let rules = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[&c.path],
    )
    .unwrap();
    assert!(close_checkout(rules, &c.path, &[], &fake_user(&c)).is_err());
}

#[test]
fn a_folder_that_is_not_a_work_tree_still_closes_the_persons_git_settings() {
    let c = checkout();
    fill_user(&c);
    let plain = c.data.join("workspace/repo/plain");
    std::fs::create_dir_all(&plain).unwrap();
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&plain]).unwrap();
    let closed = close_checkout(rules, &plain, &[], &fake_user(&c)).unwrap();
    for file in [".gitconfig", ".git-credentials"] {
        assert!(
            closed.read_only.contains(&c.base.join("home").join(file)),
            "{file} stays writable"
        );
    }
}

#[test]
fn a_linked_config_folder_is_closed_by_its_own_name_as_well_as_its_target() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let dotfiles = c.base.join("dotfiles");
    std::fs::rename(home.join(".config"), &dotfiles).unwrap();
    std::os::unix::fs::symlink(&dotfiles, home.join(".config")).unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    for script in [
        format!("rm {}/.config", home.display()),
        format!("mv {0}/.config {0}/.config.old", home.display()),
        format!("ln -sfn /tmp/elsewhere {}/.config", home.display()),
    ] {
        let out = run_as_user(&c, &rules, &c.path, &script);
        assert!(!out.status.success(), "{script} succeeded: {out:?}");
    }
    assert!(
        home.join(".config")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn a_nested_submodules_git_pointer_is_closed_too() {
    let c = checkout();
    let inner = c.base.join("innersrc");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(inner.join("x.txt"), "one\n").unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "t@example.com"],
        &["config", "user.name", "T"],
        &["add", "."],
        &["commit", "-q", "-m", "first"],
    ] {
        crate::testing::run_git(&inner, args);
    }
    let outer = with_submodule(&c, "libsrc", "sub");
    // `sub` gets its own submodule `inner`, committed in `sub` and recorded in the superproject.
    let sub = c.path.join("sub");
    crate::testing::run_git(&sub, &["config", "user.email", "t@example.com"]);
    crate::testing::run_git(&sub, &["config", "user.name", "T"]);
    crate::testing::run_git(
        &sub,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            inner.to_str().unwrap(),
            "inner",
        ],
    );
    crate::testing::run_git(&sub, &["commit", "-q", "-m", "inner"]);
    crate::testing::run_git(&c.path, &["add", "sub"]);
    crate::testing::run_git(&c.path, &["commit", "-q", "-m", "bump"]);
    drop(outer);
    let rules = rules(&c, &[("crates/a/src", true), ("sub", true)]);
    let pointer = std::fs::canonicalize(c.path.join("sub/inner"))
        .unwrap()
        .join(".git");
    assert!(
        rules.read_only.contains(&pointer),
        "{pointer:?} is not closed: {:?}",
        rules.read_only
    );
    let out = run(
        &rules,
        &c.path,
        "echo 'gitdir: /tmp/elsewhere' > sub/inner/.git",
    );
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn a_submodules_external_hooks_folder_is_closed() {
    let c = checkout();
    with_submodule(&c, "libsrc", "sub");
    let hooks = c.base.join("subhooks");
    std::fs::create_dir_all(&hooks).unwrap();
    crate::testing::run_git(
        &c.path.join("sub"),
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let rules = rules(&c, &[("crates/a/src", true), ("sub", true)]);
    let hooks = std::fs::canonicalize(hooks).unwrap();
    assert!(
        rules.read_only.contains(&hooks),
        "{hooks:?} is not closed: {:?}",
        rules.read_only
    );
    let out = run(
        &rules,
        &c.path,
        &format!("echo x > {}/pre-commit", hooks.display()),
    );
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn a_link_chain_too_long_to_follow_or_a_settings_folder_that_cannot_be_listed_refuses_the_worker() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    // 45 links in a row between the name and the file.
    let mut previous = home.join("final-config");
    std::fs::write(&previous, "[core]\n").unwrap();
    for n in 0..45 {
        let link = home.join(format!("link{n}"));
        std::os::unix::fs::symlink(&previous, &link).unwrap();
        previous = link;
    }
    std::fs::remove_file(home.join(".gitconfig")).unwrap();
    std::os::unix::fs::symlink(&previous, home.join(".gitconfig")).unwrap();
    assert_refused(
        close_checkout(rules.clone(), &c.path, &[], &fake_user(&c)),
        "more links than a profile follows",
    );
    // A settings folder that exists but cannot be listed.
    std::fs::remove_file(home.join(".gitconfig")).unwrap();
    let folder = home.join(".config/git");
    std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let result = close_checkout(rules, &c.path, &[], &fake_user(&c));
    std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert_refused(result, "could not be listed");
}

#[test]
fn files_a_config_includes_are_closed_with_it() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let shared = c.base.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    let nested = shared.join("nested.inc");
    let relative = home.join("rel.inc");
    let tilde = home.join("tilde.inc");
    let conditional = shared.join("cond.inc");
    for file in [&nested, &relative, &tilde, &conditional] {
        std::fs::write(file, "[user]\n\tname = X\n").unwrap();
    }
    std::fs::write(
        home.join(".gitconfig"),
        format!(
            "[include]\n\tpath = {}\n\tpath = rel.inc\n\tpath = ~/tilde.inc\n[includeIf \"gitdir:/x/\"]\n\tpath = {}\n",
            shared.join("first.inc").display(),
            conditional.display()
        ),
    )
    .unwrap();
    std::fs::write(
        shared.join("first.inc"),
        format!("[include]\n\tpath = {}\n", nested.display()),
    )
    .unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    for file in [
        shared.join("first.inc"),
        nested.clone(),
        relative.clone(),
        tilde.clone(),
        conditional.clone(),
    ] {
        let file = std::fs::canonicalize(file).unwrap();
        assert!(
            rules.read_only.contains(&file),
            "{file:?} is not closed: {:?}",
            rules.read_only
        );
        let out = run_as_user(
            &c,
            &rules,
            &c.path,
            &format!("echo x >> {}", file.display()),
        );
        assert!(!out.status.success(), "{file:?} stayed writable: {out:?}");
    }
}

#[test]
fn a_config_that_includes_a_file_through_the_checkouts_own_config_is_closed_too() {
    let c = checkout();
    let outside = c.base.join("outside.inc");
    std::fs::write(&outside, "[core]\n").unwrap();
    crate::testing::run_git(
        &c.path,
        &["config", "include.path", outside.to_str().unwrap()],
    );
    let rules = rules(&c, &[("crates/a/src", true)]);
    let outside = std::fs::canonicalize(outside).unwrap();
    assert!(rules.read_only.contains(&outside), "{:?}", rules.read_only);
}

#[test]
fn a_linked_folder_above_an_include_is_closed() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    let real_dir = c.base.join("realdir");
    std::fs::create_dir_all(&real_dir).unwrap();
    std::fs::write(real_dir.join("settings.inc"), "[user]\n").unwrap();
    let link = c.base.join("git-link");
    std::os::unix::fs::symlink(&real_dir, &link).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!("[include]\n\tpath = {}/settings.inc\n", link.display()),
    )
    .unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    let link_name = std::fs::canonicalize(&c.base).unwrap().join("git-link");
    assert!(
        rules.read_only.contains(&link_name),
        "the linked folder is not closed: {:?}",
        rules.read_only
    );
    assert!(
        rules
            .read_only
            .iter()
            .any(|path| path.ends_with("realdir/settings.inc")),
        "{:?}",
        rules.read_only
    );
}

#[test]
fn every_link_crossed_by_an_include_is_closed() {
    let c = checkout();
    fill_user(&c);
    let home = c.base.join("home");
    // `inc -> pivot/settings.inc` and `pivot -> real`: replacing `pivot` would redirect the include.
    let real = c.base.join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("settings.inc"), "[user]\n").unwrap();
    let pivot = c.base.join("pivot");
    std::os::unix::fs::symlink(&real, &pivot).unwrap();
    let inc = c.base.join("inc");
    std::os::unix::fs::symlink(pivot.join("settings.inc"), &inc).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!("[include]\n\tpath = {}\n", inc.display()),
    )
    .unwrap();
    let rules = rules(&c, &[("crates/a/src", true)]);
    let base = std::fs::canonicalize(&c.base).unwrap();
    for name in ["pivot", "inc"] {
        assert!(
            rules.read_only.contains(&base.join(name)),
            "{name} is not closed: {:?}",
            rules.read_only
        );
    }
    let out = run_as_user(
        &c,
        &rules,
        &c.path,
        &format!("rm {0}/pivot && ln -s /tmp {0}/pivot", c.base.display()),
    );
    assert!(!out.status.success(), "{out:?}");
}

#[test]
fn a_config_override_named_like_the_credentials_file_still_has_its_includes_closed() {
    let c = checkout();
    fill_user(&c);
    let elsewhere = c.base.join("override");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let included = elsewhere.join("more.inc");
    std::fs::write(&included, "[user]\n").unwrap();
    let config = elsewhere.join(".git-credentials");
    std::fs::write(
        &config,
        format!("[include]\n\tpath = {}\n", included.display()),
    )
    .unwrap();
    let user = UserGit {
        config_files: vec![config],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let closed = close_checkout(rules, &c.path, &[], &user).unwrap();
    let included = std::fs::canonicalize(included).unwrap();
    assert!(
        closed.read_only.contains(&included),
        "{:?}",
        closed.read_only
    );
}

#[test]
fn a_config_override_that_is_the_homes_credentials_file_has_its_includes_closed() {
    let c = checkout();
    let home = c.base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let included = c.base.join("shared.inc");
    std::fs::write(&included, "[user]\n").unwrap();
    let config = home.join(".git-credentials");
    std::fs::write(
        &config,
        format!("[include]\n\tpath = {}\n", included.display()),
    )
    .unwrap();
    let user = UserGit {
        config_files: vec![config],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let closed = close_checkout(rules, &c.path, &[], &user).unwrap();
    let included = std::fs::canonicalize(included).unwrap();
    assert!(
        closed.read_only.contains(&included),
        "{:?}",
        closed.read_only
    );
}

/// `files` files, each naming the next one four times; the last names nothing. Returns the first.
fn repeated_chain(c: &Checkout, files: usize) -> PathBuf {
    let dir = c.base.join(format!("chain{files}"));
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..files {
        let next = dir.join(format!("f{}.inc", n + 1));
        let line = format!("\tpath = {}\n", next.display());
        let body = if n + 1 < files {
            format!("[include]\n{}", line.repeat(4))
        } else {
            "[user]\n".to_owned()
        };
        std::fs::write(dir.join(format!("f{n}.inc")), body).unwrap();
    }
    dir.join("f0.inc")
}

#[test]
fn an_include_listed_many_times_is_read_once_per_depth() {
    let c = checkout();
    // Eleven files (ten nested includes, Git's limit), each naming the next four times: without the visited set this
    // starts millions of Git runs and misses the time bound.
    let user = UserGit {
        config_files: vec![repeated_chain(&c, 11)],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    let started = std::time::Instant::now();
    close_checkout(rules, &c.path, &[], &user).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn an_include_chain_deeper_than_git_follows_is_refused() {
    let c = checkout();
    let user = UserGit {
        config_files: vec![repeated_chain(&c, 13)],
        ..fake_user(&c)
    };
    let rules = Confinement::new(&c.data, &c.data.join("runs/mine"), &[], &[&c.path]).unwrap();
    assert!(close_checkout(rules, &c.path, &[], &user).is_err());
}
