//! Data classes (slice 4i, routing): the file's strict parse, how it is read at the pinned commit, the lease against a class,
//! and what a start does with it. Fake engines only; the only processes are `git`.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::crew::classes::{PathClasses, base_commit, classify, pinned_ref, read_class_file};
use crate::crew::tests::support::harness::{Turn, World, world_with};
use crate::testing::run_git;

pub(in crate::crew::tests) fn rule(name: &str, paths: &[&str], engines: &[&str]) -> Value {
    json!({ "name": name, "paths": paths, "engines": engines, "reason": format!("{name} stays with its engines.") })
}

pub(in crate::crew::tests) fn file(rules: Vec<Value>) -> String {
    json!({ "classes": { "version": 1, "rules": rules } }).to_string()
}

/// The fixture item `f` selects, or a panic naming it: a test finds a parsed item by the id, name or
/// key the fixture gives it, never by the position the fixture happens to list it in.
pub(super) fn found<'a, T>(items: &'a [T], what: &str, f: impl Fn(&T) -> bool) -> &'a T {
    items
        .iter()
        .find(|item| f(*item))
        .unwrap_or_else(|| panic!("no fixture item for {what}"))
}

pub(super) fn git_out(repo: &Path, args: &[&str]) -> String {
    let out = crate::testing::git(repo, args);
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// Stores `content` as a blob and puts it in the index at `path` with `mode`, with no file in the checkout.
pub(super) fn stage(repo: &Path, mode: &str, path: &str, content: &str) {
    let mut child = Command::new("git")
        .args(["hash-object", "-w", "--stdin"])
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), content.as_bytes()).unwrap();
    let sha = String::from_utf8(child.wait_with_output().unwrap().stdout)
        .unwrap()
        .trim()
        .to_owned();
    run_git(
        repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("{mode},{sha},{path}"),
        ],
    );
}

pub(super) fn commit(repo: &Path, message: &str) {
    run_git(
        repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.test",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            message,
        ],
    );
}

/// Writes `.orbyn/crew.json` in the checkout, and commits it.
pub(in crate::crew::tests) fn commit_crew(repo: &Path, text: &str) {
    std::fs::create_dir_all(repo.join(".orbyn")).unwrap();
    std::fs::write(repo.join(".orbyn/crew.json"), text).unwrap();
    run_git(repo, &["add", "-f", ".orbyn/crew.json"]);
    commit(repo, "rules");
}

pub(in crate::crew::tests) async fn two() -> World {
    world_with(
        true,
        Arc::new(|_, _| Turn::Hang),
        &[("alpha", false), ("bravo", false)],
    )
    .await
}

/// The rejections of the fake engines. The world also lists Claude and Codex, which are not installed and which a rule blocks as it does the rest.
pub(super) fn fakes(
    rejected: &[orbyn_contracts::RouteRejection],
) -> Vec<&orbyn_contracts::RouteRejection> {
    rejected
        .iter()
        .filter(|r| ["alpha", "bravo", "charlie"].contains(&r.engine.as_str()))
        .collect()
}

pub(super) fn rows(w: &World, task: &str) -> Vec<crate::store::AutopilotEvent> {
    w.core
        .store
        .crew_autopilot_events(task)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "route_class")
        .collect()
}

/// The one class-routing row a start wrote for `task`, found by the task it records, not by position.
pub(super) fn route_row(w: &World, task: &str) -> crate::store::AutopilotEvent {
    let rows = rows(w, task);
    assert_eq!(rows.len(), 1, "one row per routing");
    rows.into_iter()
        .find(|row| row.task_id == task)
        .expect("the task's routing row")
}

pub(super) async fn classes_of(w: &World, patterns: &[&str]) -> PathClasses {
    let base = base_commit(&w.repo).await;
    let file = read_class_file(&w.repo, base.as_deref()).await;
    assert!(!file.invalid(), "{:?}", file.problems);
    let patterns: Vec<String> = patterns.iter().map(|p| (*p).to_owned()).collect();
    classify(&w.repo, base.as_deref(), file, &patterns).await
}

pub(super) fn names(classes: &PathClasses) -> Vec<String> {
    classes
        .hits
        .iter()
        .map(|h| classes.rule(h).name.clone())
        .collect()
}

/// Makes `origin/main` a remote-tracking ref at HEAD and points `origin/HEAD` at it, with no remote to fetch from.
pub(in crate::crew::tests) fn pin_origin_here(repo: &Path) {
    let head = git_out(repo, &["rev-parse", "HEAD"]);
    run_git(repo, &["update-ref", "refs/remotes/origin/main", &head]);
    run_git(
        repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
}

pub(super) fn reasons_text(w: &World, task: &str) -> String {
    let decision = w
        .core
        .store
        .crew_route_decisions(task)
        .unwrap()
        .pop()
        .unwrap();
    format!("{:?}", decision.reasons)
}

pub(super) async fn three() -> World {
    world_with(
        true,
        Arc::new(|_, _| Turn::Hang),
        &[("alpha", false), ("bravo", false), ("charlie", false)],
    )
    .await
}

pub(super) async fn classes_of_pinned(w: &World, patterns: &[&str]) -> PathClasses {
    let own = classes_of(w, patterns).await;
    let pin = pinned_ref(&w.repo).await.unwrap();
    let there = read_class_file(&w.repo, Some(&pin.commit)).await;
    let patterns: Vec<String> = patterns.iter().map(|p| (*p).to_owned()).collect();
    let side = classify(&w.repo, Some(&pin.commit), there, &patterns).await;
    own.with_pinned(pin.name, pin.commit, side)
}

/// Issue #795: a write task reads `.orbyn/crew.json` at the commit it starts from for the repository's own checks,
/// so a file that cannot be read there refuses the start before any engine is routed; a file that cannot be read only on
/// the default branch still lets the class screen block every engine. Either way no task starts on a file nobody can read.
pub(super) async fn with_origin_url() -> World {
    let w = two().await;
    run_git(
        &w.repo,
        &[
            "config",
            "remote.origin.url",
            "https://example.invalid/r.git",
        ],
    );
    w
}
