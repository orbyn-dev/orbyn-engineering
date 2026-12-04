//! A worker's shell cannot change a tracked file outside the brief's write files (#441), run under the real macOS profile.

use std::path::{Path, PathBuf};
use std::process::Output;

use super::read_only::{outside_writable, tracked_files};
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
    let rules = Confinement::new(
        &c.data,
        &c.data.join("runs/mine"),
        &[&c.data.join("workspace/lib")],
        &[&c.path],
    )
    .unwrap();
    let writable: Vec<(String, bool)> = lease
        .iter()
        .map(|(path, tree)| ((*path).to_owned(), *tree))
        .collect();
    let tracked = tracked_files(&c.path).unwrap().expect("a work tree");
    rules
        .with_read_only(&c.path, &outside_writable(&tracked, &writable))
        .unwrap()
}

fn run(rules: &Confinement, cwd: &Path, script: &str) -> Output {
    let mut command = crate::host::process::resolve("sh").expect("sh");
    rules.wrap(&mut command).expect("the tool is there");
    std::process::Command::new(&command.program)
        .args(&command.prefix)
        .args(["-c", script])
        .current_dir(cwd)
        .output()
        .expect("starts")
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
