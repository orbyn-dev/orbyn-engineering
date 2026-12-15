//! `licence_scan` (#793): the allowed licences are the project's own data in `.orbyn/crew.json`, read at
//! the commit the task started from; Orbyn ships no default list. With no list the check is skipped as
//! not configured and never passes or fails. Licences come from what is on disk: `cargo metadata
//! --offline` for Rust and the installed packages' `package.json` for npm. An unknown or missing
//! licence is a finding, never a pass.

use std::path::Path;

use orbyn_contracts::{CheckOutcome, CrewCheck};
use serde_json::{Value, json};

use crate::crew::checks::{Ran, Site, run_check};
use crate::testing::{TempDir, run_git};

fn scan() -> CrewCheck {
    serde_json::from_value(json!({
        "id": "chk-licence",
        "kind": "licence_scan",
        "proves": "Every dependency's licence is one the project allows.",
        "params": {}
    }))
    .unwrap()
}

fn site_of<'a>(root: &'a Path, base: Option<&'a str>) -> Site<'a> {
    Site {
        worktree: root,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(120),
        base,
    }
}

fn repo() -> TempDir {
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(dir.path(), &["config", "core.autocrlf", "false"]);
    std::fs::write(dir.path().join("base.txt"), "base\n").unwrap();
    dir
}

fn write(root: &Path, path: &str, text: &str) {
    let full = root.join(path);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, text).unwrap();
}

fn policy(root: &Path, allowed: &[&str]) {
    write(
        root,
        ".orbyn/crew.json",
        &json!({ "licences": { "allowed": allowed } }).to_string(),
    );
}

/// Commits everything and returns the commit a task would have started from.
async fn commit(root: &Path, message: &str) -> String {
    crate::crew::tests::review::support::commit_all(root, message);
    crate::crew::classes::base_commit(root).await.unwrap()
}

/// One path dependency with the given `license` field (none when `None`).
fn rust_dep(root: &Path, name: &str, license: Option<&str>) {
    let field = license.map_or(String::new(), |text| format!("license = \"{text}\"\n"));
    write(
        root,
        &format!("{name}/Cargo.toml"),
        &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{field}"),
    );
    write(root, &format!("{name}/src/lib.rs"), "");
}

/// A Rust project whose only dependencies are path crates, so `cargo metadata --offline` needs no
/// registry. The project's own licence is not one of the findings: it is a workspace member.
fn rust_project(root: &Path, deps: &[(&str, Option<&str>)]) {
    let mut manifest = String::from(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"PolyForm-Strict-1.0.0\"\n\n[dependencies]\n",
    );
    for (name, license) in deps {
        rust_dep(root, name, *license);
        manifest.push_str(&format!("{name} = {{ path = \"{name}\" }}\n"));
    }
    write(root, "Cargo.toml", &manifest);
    write(root, "src/lib.rs", "");
    let status = std::process::Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(root)
        .status()
        .unwrap();
    assert!(status.success(), "cargo generate-lockfile --offline");
}

fn npm_package(root: &Path, dir: &str, manifest: &Value) {
    write(root, &format!("{dir}/package.json"), &manifest.to_string());
}

/// A project that declares `dependencies` and has them installed with the given licence fields.
fn npm_project(root: &Path, installed: &[(&str, Value)]) {
    let deps: serde_json::Map<String, Value> = installed
        .iter()
        .map(|(name, _)| ((*name).to_owned(), json!("1.0.0")))
        .collect();
    write(
        root,
        "package.json",
        &json!({ "name": "app", "version": "1.0.0", "dependencies": deps }).to_string(),
    );
    for (name, manifest) in installed {
        npm_package(root, &format!("node_modules/{name}"), manifest);
    }
}

async fn ran_at(root: &Path, base: &str) -> Ran {
    run_check(&scan(), &site_of(root, Some(base))).await
}

fn reason(ran: &Ran) -> String {
    ran.reason.clone().unwrap_or_default()
}

/// No list, no verdict: the check is skipped as not configured, whatever the project depends on, and
/// it is never a pass or a fail.
#[tokio::test]
async fn with_no_allow_list_the_check_is_not_configured_and_never_passes_or_fails() {
    let dir = repo();
    let root = dir.path();
    npm_project(
        root,
        &[(
            "left-pad",
            json!({ "name": "left-pad", "license": "GPL-3.0-only" }),
        )],
    );
    let none = commit(root, "no policy file").await;
    let ran = ran_at(root, &none).await;
    assert_eq!(ran.outcome, CheckOutcome::Skipped, "{ran:?}");
    assert!(reason(&ran).contains("not configured"), "{}", reason(&ran));
    assert!(
        reason(&ran).contains(".orbyn/crew.json"),
        "{}",
        reason(&ran)
    );
    // A crew.json with other sections and no `licences` is the same.
    write(root, ".orbyn/crew.json", r#"{"checks":[{"run":"exit 0"}]}"#);
    let other = commit(root, "policy without licences").await;
    assert_eq!(ran_at(root, &other).await.outcome, CheckOutcome::Skipped);
    // So is a run with no starting commit: there is no policy to read, and nothing is decided.
    let unstarted = run_check(&scan(), &site_of(root, None)).await;
    assert_eq!(unstarted.outcome, CheckOutcome::Skipped, "{unstarted:?}");
    assert!(reason(&unstarted).contains("not configured"));
}

/// A malformed or empty list is a mistake to fix, not a policy: an error, never a pass.
#[tokio::test]
async fn a_malformed_or_empty_allow_list_is_an_error() {
    for text in [
        r#"{"licences":{"allowed":[]}}"#,
        r#"{"licences":{"allowed":"MIT"}}"#,
        r#"{"licences":{"allowed":["MIT",""]}}"#,
        r#"{"licences":{"allowed":["MIT"],"extra":1}}"#,
        r#"{"licences":["MIT"]}"#,
        "{",
    ] {
        let dir = repo();
        let root = dir.path();
        npm_project(root, &[("a", json!({ "name": "a", "license": "MIT" }))]);
        write(root, ".orbyn/crew.json", text);
        let base = commit(root, "bad policy").await;
        let ran = ran_at(root, &base).await;
        assert_eq!(ran.outcome, CheckOutcome::Error, "{text}: {ran:?}");
    }
}

#[tokio::test]
async fn installed_npm_packages_with_allowed_licences_pass() {
    let dir = repo();
    let root = dir.path();
    npm_project(
        root,
        &[
            (
                "a",
                json!({ "name": "a", "version": "1.0.0", "license": "MIT" }),
            ),
            (
                "@scope/b",
                json!({ "name": "@scope/b", "version": "2.0.0", "license": "(MIT OR GPL-3.0-only)" }),
            ),
            (
                "c",
                json!({ "name": "c", "version": "1.0.0", "license": { "type": "isc" } }),
            ),
            (
                "d",
                json!({ "name": "d", "version": "1.0.0", "licenses": [{ "type": "GPL-3.0-only" }, { "type": "Apache-2.0" }] }),
            ),
        ],
    );
    // A package nested under another one is read too.
    npm_package(
        root,
        "node_modules/a/node_modules/inner",
        &json!({ "name": "inner", "version": "0.1.0", "license": "Apache-2.0" }),
    );
    policy(root, &["MIT", "ISC", "Apache-2.0"]);
    let base = commit(root, "npm passes").await;
    let ran = ran_at(root, &base).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
    assert!(ran.log.contains("5 package"), "{}", ran.log);
}

#[tokio::test]
async fn an_npm_package_with_a_disallowed_unknown_or_missing_licence_fails() {
    let dir = repo();
    let root = dir.path();
    npm_project(
        root,
        &[
            (
                "good",
                json!({ "name": "good", "version": "1.0.0", "license": "MIT" }),
            ),
            (
                "copyleft",
                json!({ "name": "copyleft", "version": "3.0.0", "license": "GPL-3.0-only" }),
            ),
            (
                "both",
                json!({ "name": "both", "version": "1.0.0", "license": "MIT AND GPL-3.0-only" }),
            ),
            ("blank", json!({ "name": "blank", "version": "1.0.0" })),
            (
                "unlicensed",
                json!({ "name": "unlicensed", "version": "1.0.0", "license": "UNLICENSED" }),
            ),
            (
                "pointer",
                json!({ "name": "pointer", "version": "1.0.0", "license": "SEE LICENSE IN LICENSE.md" }),
            ),
        ],
    );
    policy(root, &["MIT"]);
    let base = commit(root, "npm fails").await;
    let ran = ran_at(root, &base).await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    let mut names = ran.names.clone();
    names.sort();
    assert_eq!(
        names,
        [
            "npm:blank@1.0.0",
            "npm:both@1.0.0",
            "npm:copyleft@3.0.0",
            "npm:pointer@1.0.0",
            "npm:unlicensed@1.0.0"
        ]
    );
    assert!(ran.log.contains("GPL-3.0-only"), "{}", ran.log);
    assert!(ran.log.contains("no licence"), "{}", ran.log);
    assert!(!ran.names.iter().any(|name| name.contains("good")));
}

/// Declared dependencies with nothing installed cannot be read offline: an error, not a pass.
#[tokio::test]
async fn declared_npm_dependencies_that_are_not_installed_are_an_error() {
    let dir = repo();
    let root = dir.path();
    write(
        root,
        "package.json",
        r#"{"name":"app","dependencies":{"left-pad":"1.0.0"}}"#,
    );
    policy(root, &["MIT"]);
    let base = commit(root, "not installed").await;
    let ran = ran_at(root, &base).await;
    assert_eq!(ran.outcome, CheckOutcome::Error, "{ran:?}");
    assert!(reason(&ran).contains("not installed"), "{}", reason(&ran));
}

/// A configured policy over a project with nothing the scan can read verified nothing: skipped.
#[tokio::test]
async fn a_project_with_no_rust_or_npm_dependency_is_skipped_not_passed() {
    let dir = repo();
    let root = dir.path();
    policy(root, &["MIT"]);
    let base = commit(root, "no dependencies").await;
    let ran = ran_at(root, &base).await;
    assert_eq!(ran.outcome, CheckOutcome::Skipped, "{ran:?}");
    assert!(reason(&ran).contains("No Rust or npm"), "{}", reason(&ran));
}

/// The list is read at the starting commit, so a worker's edit to the file cannot widen it.
#[tokio::test]
async fn the_allow_list_is_read_at_the_starting_commit() {
    let dir = repo();
    let root = dir.path();
    npm_project(
        root,
        &[(
            "copyleft",
            json!({ "name": "copyleft", "version": "1.0.0", "license": "GPL-3.0-only" }),
        )],
    );
    policy(root, &["MIT"]);
    let base = commit(root, "policy").await;
    policy(root, &["MIT", "GPL-3.0-only"]);
    assert_eq!(ran_at(root, &base).await.outcome, CheckOutcome::Fail);
}

#[tokio::test]
async fn rust_dependencies_with_allowed_licences_pass() {
    let dir = repo();
    let root = dir.path();
    rust_project(
        root,
        &[
            ("dep-mit", Some("MIT")),
            ("dep-or", Some("MIT OR GPL-3.0-only")),
            ("dep-slash", Some("MIT/Apache-2.0")),
        ],
    );
    policy(root, &["MIT", "Apache-2.0"]);
    let base = commit(root, "rust passes").await;
    let ran = ran_at(root, &base).await;
    assert_eq!(ran.outcome, CheckOutcome::Pass, "{ran:?}");
    assert!(ran.log.contains("3 package"), "{}", ran.log);
}

#[tokio::test]
async fn a_rust_dependency_with_a_disallowed_or_missing_licence_fails() {
    let dir = repo();
    let root = dir.path();
    rust_project(
        root,
        &[
            ("dep-mit", Some("MIT")),
            ("dep-gpl", Some("GPL-3.0-only")),
            ("dep-none", None),
        ],
    );
    policy(root, &["MIT"]);
    let base = commit(root, "rust fails").await;
    let ran = ran_at(root, &base).await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    let mut names = ran.names.clone();
    names.sort();
    assert_eq!(names, ["rust:dep-gpl@0.1.0", "rust:dep-none@0.1.0"]);
    // The project's own licence is not a finding.
    assert!(!ran.log.contains("PolyForm"), "{}", ran.log);
}

#[test]
fn spdx_expressions_are_judged_by_their_terms() {
    use std::collections::HashSet;
    let allowed: HashSet<String> = ["mit", "apache-2.0"].map(str::to_owned).into();
    let yes = |text: &str| crate::crew::licence::permitted(text, &allowed);
    assert!(yes("MIT"));
    assert!(yes("apache-2.0"));
    assert!(yes("MIT OR GPL-3.0-only"));
    assert!(yes("(GPL-3.0-only OR (MIT AND Apache-2.0))"));
    assert!(yes("MIT/Apache-2.0"));
    assert!(yes("GPL-3.0-only OR MIT"));
    assert!(yes("MIT WITH LLVM-exception"));
    assert!(!yes("GPL-3.0-only"));
    assert!(!yes("MIT AND GPL-3.0-only"));
    assert!(!yes("GPL-3.0-only WITH Classpath-exception-2.0"));
    assert!(!yes("MIT+"));
    // What does not parse is not covered, however much of it names an allowed licence.
    for broken in [
        "",
        "(",
        ")",
        "MIT OR",
        "OR MIT",
        "MIT AND",
        "(MIT",
        "MIT)",
        "MIT Apache-2.0",
        "SEE LICENSE IN LICENSE",
        "MIT WITH",
        "WITH",
    ] {
        assert!(!yes(broken), "{broken:?}");
    }
}
