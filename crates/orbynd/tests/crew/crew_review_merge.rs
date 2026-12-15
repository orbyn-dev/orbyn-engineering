//! M31: a passed confined fake-Claude crew task lands a real crew-made merge row in
//! `GET /api/crew/autopilot/review` via `POST /api/crew/tasks/{id}/merge` (`queue` then `process`)
//! with a local `gh` stand-in, a bare git remote, and `GIT_SSH_COMMAND`.
//!
//! Workers require the macOS restriction; elsewhere the core refuses a worker before it starts.

#![cfg(any(target_os = "macos", target_os = "linux"))]

use crate::support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, canonical, run_git, setup, text_of};

const REMOTE: &str = "git@github.com:o/r.git";
const DIRECTIVE: &str = "[crew-worker:docs/note.md:the note is committed]";

fn git_stdout(cwd: &Path, args: &[&str]) -> String {
    orbyn_core::crew::fixtures::git(cwd, args).trim().to_owned()
}

fn write_executable(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Creates a local project on `main` with `.orbyn/crew.json`, pushes `main` to a bare remote,
/// and configures `origin` + `refs/remotes/origin/HEAD` so pinned-ref resolution matches GitHub.
/// Returns `(checkout, bare_remote, base_sha)`.
fn setup_repos(dir: &TempDir) -> (PathBuf, PathBuf, String) {
    let checkout = dir.path().join("project");
    std::fs::create_dir_all(checkout.join(".orbyn")).unwrap();
    run_git(&checkout, &["init", "-q", "-b", "main"]);
    run_git(&checkout, &["config", "user.email", "test@example.com"]);
    run_git(&checkout, &["config", "user.name", "Test"]);
    run_git(&checkout, &["config", "commit.gpgsign", "false"]);
    std::fs::write(checkout.join("base.txt"), "base\n").unwrap();
    std::fs::write(
        checkout.join(".orbyn/crew.json"),
        r#"{"checks":[{"run":"true"}]}"#,
    )
    .unwrap();
    run_git(&checkout, &["add", "."]);
    run_git(&checkout, &["commit", "-q", "-m", "base"]);
    let base_sha = git_stdout(&checkout, &["rev-parse", "HEAD"]);

    let bare = dir.path().join("remote.git");
    run_git(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    run_git(
        &checkout,
        &["push", "-q", bare.to_str().unwrap(), "main:main"],
    );
    run_git(&checkout, &["remote", "add", "origin", REMOTE]);
    run_git(
        &checkout,
        &["update-ref", "refs/remotes/origin/main", &base_sha],
    );
    run_git(
        &checkout,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );

    (canonical(&checkout), canonical(&bare), base_sha)
}

/// Installs the `ssh` wrapper (handling both fetch and push against `bare`) and the `gh` stand-in,
/// returning `(bin_dir, ssh_path, gh_log, gh_state)`.
fn install_forge_stand_ins(dir: &TempDir, bare: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let bin = dir.path().join("bin");
    let gh_log = dir.path().join("gh-log");
    let gh_state = dir.path().join("gh-state");
    std::fs::write(&gh_log, "").unwrap();

    write_executable(
        &bin.join("gh"),
        r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$GH_LOG"

read_state() {
  {
    IFS= read -r head_ref
    IFS= read -r head_sha
    IFS= read -r base_ref
    IFS= read -r base_sha
    IFS= read -r pr_state
    IFS= read -r merged
    IFS= read -r merge_sha
  } < "$GH_STATE"
}

write_state() {
  printf '%s\n%s\n%s\n%s\n%s\n%s\n%s\n' \
    "$1" "$2" "$3" "$4" "$5" "$6" "$7" > "$GH_STATE"
}

case "${1:-} ${2:-}" in
  "api repos/o/r/commits/main")
    sha="$(git -C "$GH_BARE" rev-parse refs/heads/main)"
    printf '{"sha":"%s"}\n' "$sha"
    ;;
  "pr create")
    head_ref=""
    base_ref="main"
    shift 2
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --head) head_ref="$2"; shift 2 ;;
        --base) base_ref="$2"; shift 2 ;;
        --title|--body|--repo) shift 2 ;;
        *) shift ;;
      esac
    done
    [ -n "$head_ref" ] || { echo "gh pr create: missing --head" >&2; exit 1; }
    head_sha="$(git -C "$GH_BARE" rev-parse "refs/heads/$head_ref")"
    base_sha="$(git -C "$GH_BARE" rev-parse "refs/heads/$base_ref")"
    write_state "$head_ref" "$head_sha" "$base_ref" "$base_sha" "open" "false" ""
    printf 'https://github.com/o/r/pull/1\n'
    ;;
  "api repos/o/r/pulls?"*)
    if [ -f "$GH_STATE" ]; then
      read_state
      printf '[{"number":1,"head":{"ref":"%s","repo":{"full_name":"o/r"}},"base":{"ref":"%s","repo":{"full_name":"o/r"}}}]\n' \
        "$head_ref" "$base_ref"
    else
      printf '[]\n'
    fi
    ;;
  "api repos/o/r/pulls/1")
    [ -f "$GH_STATE" ] || { echo "Could not resolve to a PullRequest with the number of 1" >&2; exit 1; }
    read_state
    if [ "$merged" = "true" ]; then
      merge_json="\"$merge_sha\""
    else
      merge_json="null"
    fi
    printf '{"number":1,"state":"%s","merged":%s,"merge_commit_sha":%s,"head":{"ref":"%s","sha":"%s","repo":{"full_name":"o/r"}},"base":{"ref":"%s","sha":"%s","repo":{"full_name":"o/r"}}}\n' \
      "$pr_state" "$merged" "$merge_json" "$head_ref" "$head_sha" "$base_ref" "$base_sha"
    ;;
  "api repos/o/r/commits/"*"/check-runs?"*)
    sha="${2#repos/o/r/commits/}"
    sha="${sha%%/check-runs*}"
    printf '{"check_runs":[{"name":"ci","head_sha":"%s","status":"completed","conclusion":"success"}]}\n' "$sha"
    ;;
  "api repos/o/r/commits/"*"/status?"*)
    sha="${2#repos/o/r/commits/}"
    sha="${sha%%/status*}"
    printf '{"sha":"%s","total_count":0,"statuses":[]}\n' "$sha"
    ;;
  "pr merge")
    [ "${3:-}" = "1" ] || { echo "gh pr merge: unexpected PR ${3:-}" >&2; exit 1; }
    match_head=""
    shift 3
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --match-head-commit) match_head="$2"; shift 2 ;;
        --repo|--subject|--body) shift 2 ;;
        *) shift ;;
      esac
    done
    [ -f "$GH_STATE" ] || { echo "gh pr merge: no PR state" >&2; exit 1; }
    read_state
    [ "$match_head" = "$head_sha" ] || { echo "gh pr merge: head mismatch ($match_head != $head_sha)" >&2; exit 1; }
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    git clone -q --branch "$base_ref" "$GH_BARE" "$work"
    git -C "$work" fetch -q "$GH_BARE" "refs/heads/$head_ref"
    git -C "$work" -c user.name="GitHub" -c user.email="noreply@github.com" -c commit.gpgsign=false \
      merge --no-ff -q -m "Merge pull request #1 from o/$head_ref" FETCH_HEAD
    merge_sha="$(git -C "$work" rev-parse HEAD)"
    git -C "$work" push -q "$GH_BARE" "HEAD:refs/heads/$base_ref"
    write_state "$head_ref" "$head_sha" "$base_ref" "$base_sha" "closed" "true" "$merge_sha"
    ;;
  *)
    echo "gh stand-in: unexpected args: $*" >&2
    exit 1
    ;;
esac
"#,
    );

    let ssh = dir.path().join("ssh-bin/ssh");
    write_executable(
        &ssh,
        &format!(
            r#"#!/bin/sh
set -eu
last=""
for arg in "$@"; do
  last="$arg"
done
case "$last" in
  git-upload-pack*) exec git upload-pack '{bare}' ;;
  git-receive-pack*) exec git receive-pack '{bare}' ;;
  *) echo "ssh stand-in: unexpected args: $*" >&2; exit 1 ;;
esac
"#,
            bare = bare.display(),
        ),
    );

    (bin, ssh, gh_log, gh_state)
}

fn options(
    checkout: &Path,
    bare: &Path,
    bin: &Path,
    ssh: &Path,
    gh_log: &Path,
    gh_state: &Path,
) -> Options {
    let path_env = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let claude = checkout.parent().unwrap().join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    Options {
        env: vec![
            ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
            (
                "CLAUDE_CONFIG_DIR".to_owned(),
                claude.to_string_lossy().into_owned(),
            ),
            (
                "ORBYN_CREW_REQUIRED_CHECKS".to_owned(),
                r#"["ci"]"#.to_owned(),
            ),
            (
                "ORBYN_FAKE_CHECKOUT".to_owned(),
                checkout.to_string_lossy().into_owned(),
            ),
            (
                "GIT_SSH_COMMAND".to_owned(),
                ssh.to_string_lossy().into_owned(),
            ),
            ("PATH".to_owned(), path_env),
            ("GH_LOG".to_owned(), gh_log.to_string_lossy().into_owned()),
            (
                "GH_STATE".to_owned(),
                gh_state.to_string_lossy().into_owned(),
            ),
            ("GH_BARE".to_owned(), bare.to_string_lossy().into_owned()),
        ],
        ..Options::default()
    }
}

async fn put_json(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let mut request = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body);
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// Starts a confined fake-Claude task leasing `docs/note.md` (`Risk::Low`) and returns its task id.
async fn start_docs_task(service: &Service, lead: &str) -> String {
    let brief = json!({
        "kind": "implement",
        "outcome": format!("Write docs/note.md, commit it and report it. {DIRECTIVE}"),
        "inputs": [],
        "files": [{ "path": "docs/note.md", "mode": "write" }],
        "allowed_effects": ["read_repo", "write_leased"],
        "stop_when": ["The note is committed."],
        "budget": { "turns": 10, "minutes": 10 },
        "engine": { "id": "claude", "model": "default", "assigned_by": "lead" }
    });
    let answer_key = json!({
        "checks": [{
            "id": "chk-ok",
            "kind": "command",
            "params": { "run": "exit 0" },
            "proves": "The command exits 0."
        }],
        "protected_paths": []
    });
    let call = json!({ "brief": brief, "answer_key": answer_key });
    service
        .admit(lead, &format!("[mcp-call:crew_start]{call}[/mcp-call]"))
        .await;
    assert_eq!(service.finished(lead).await, "completed");
    let reply = text_of(&service.all_events(lead).await);
    assert!(reply.contains("tool error=false"), "{reply}");
    let started: Value = serde_json::from_str(
        reply
            .rsplit("tool error=false ")
            .next()
            .expect("the tool reply text")
            .trim(),
    )
    .unwrap_or_else(|error| panic!("the crew_start reply is not JSON ({error}): {reply}"));
    assert_eq!(started["state"], "running", "{started}");
    started["task"]
        .as_str()
        .unwrap_or_else(|| panic!("the crew_start reply names no task: {started}"))
        .to_owned()
}

/// Polls the task's Run page until `state == "passed"` with a commit, returning that page.
async fn wait_for_passed(service: &Service, task: &str) -> Value {
    let path = format!("/api/crew/flow/tasks/{task}/run");
    for _ in 0..1_200 {
        let page = service.json(&path).await;
        match page["state"].as_str().unwrap_or_default() {
            "passed" if page["commit"].is_string() => return page,
            "failed" | "changed_approach" | "needs_person" | "stopped" | "cancelled" => {
                panic!("the crew task did not pass: {page}")
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let page = service.json(&path).await;
    panic!("the crew task did not pass in time: {page}");
}

#[tokio::test]
async fn passed_crew_task_merges_and_lands_a_review_queue_row() {
    if !orbyn_core::host::confine::supports_checkout_confinement() {
        return;
    }
    let dir = TempDir::new();
    let (checkout, bare, base_sha) = setup_repos(&dir);
    let (bin, ssh, gh_log, gh_state) = install_forge_stand_ins(&dir, &bare);

    let (service, lead) = setup(
        &dir,
        options(&checkout, &bare, &bin, &ssh, &gh_log, &gh_state),
        "codex",
    )
    .await;

    let (mode_status, mode_body) = put_json(
        &service,
        "/api/crew/autopilot/mode",
        json!({ "scope": "default", "mode": "on" }),
    )
    .await;
    assert_eq!(mode_status, 200, "{mode_body}");

    let task = start_docs_task(&service, &lead).await;
    let run_page = wait_for_passed(&service, &task).await;
    let candidate = run_page["commit"]
        .as_str()
        .expect("the Run page names the passed commit")
        .to_owned();

    let (queue_status, queue_body) = service
        .send(
            &format!("/api/crew/tasks/{task}/merge"),
            json!({ "operation": "queue", "branch": "main" }),
        )
        .await;
    assert_eq!(queue_status, 200, "{queue_body}");
    assert_eq!(queue_body["queued"], true, "{queue_body}");

    let (process_status, process_body) = service
        .send(
            &format!("/api/crew/tasks/{task}/merge"),
            json!({ "operation": "process", "branch": "main" }),
        )
        .await;
    assert_eq!(process_status, 200, "{process_body}");
    let outcomes = process_body
        .as_array()
        .unwrap_or_else(|| panic!("process response is not an array: {process_body}"));
    assert_eq!(outcomes.len(), 1, "{process_body}");
    assert_eq!(outcomes[0]["task_id"], task.as_str(), "{process_body}");
    assert_eq!(outcomes[0]["state"], "merged", "{process_body}");
    let merge_commit = outcomes[0]["merge_commit"]
        .as_str()
        .expect("merge outcome carries merge_commit")
        .to_owned();

    // Bare remote main moved to merge_commit with parents [base_sha, candidate] and docs/note.md.
    assert_eq!(
        git_stdout(&bare, &["rev-parse", "refs/heads/main"]),
        merge_commit
    );
    let parents = git_stdout(&bare, &["show", "-s", "--format=%P", &merge_commit]);
    let parent_list: Vec<&str> = parents.split_whitespace().collect();
    assert_eq!(
        parent_list,
        vec![base_sha.as_str(), candidate.as_str()],
        "merge commit parents mismatch: {parents}"
    );
    run_git(
        &bare,
        &["cat-file", "-e", &format!("{merge_commit}:docs/note.md")],
    );

    let gh_calls = std::fs::read_to_string(&gh_log).unwrap();
    assert!(
        gh_calls.lines().any(|line| line.starts_with("pr create ")),
        "expected pr create in gh log:\n{gh_calls}"
    );
    assert!(
        gh_calls.lines().any(|line| line.starts_with("pr merge ")),
        "expected pr merge in gh log:\n{gh_calls}"
    );

    // The merged task appears in the after-merge Review queue with watch == "green".
    let review = service.json("/api/crew/autopilot/review").await;
    assert_eq!(review["total"], 1, "{review}");
    let items = review["items"].as_array().expect("review items array");
    assert_eq!(items.len(), 1, "{review}");
    let row = &items[0];
    assert_eq!(row["task_id"], task.as_str(), "{row}");
    assert_eq!(row["merge_commit"], merge_commit.as_str(), "{row}");
    assert_eq!(row["before_commit"], base_sha.as_str(), "{row}");
    assert_eq!(row["candidate"], candidate.as_str(), "{row}");
    assert_eq!(row["risk"], "low", "{row}");
    assert_eq!(row["review_state"], "pending", "{row}");
    assert_eq!(row["watch"], "green", "{row}");
    assert_eq!(row["needs_person"], Value::Null, "{row}");

    // Answering "Looks good" clears the row from the Review queue.
    let (lg_status, lg_body) = service
        .send(
            &format!("/api/crew/autopilot/review/{task}/looks-good"),
            json!({ "merge_commit": merge_commit }),
        )
        .await;
    assert_eq!(lg_status, 200, "{lg_body}");

    let after = service.json("/api/crew/autopilot/review").await;
    assert_eq!(after["total"], 0, "{after}");
    assert_eq!(after["items"], json!([]), "{after}");

    service.stop().await;
}
