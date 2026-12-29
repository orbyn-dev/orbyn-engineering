//! The Crew forge watch reaching a certain run, through the real `orbynd` process. Main is broken by a Crew merge: the watch
//! runs the repository's checks on local commits (tip, boundary, a bisect, the culprit twice and its parent), finds that the
//! culprit is a Crew merge, and records `main_broken` with the run that made the cause certain, without writing anything to
//! the forge.
//!
//! Crew workers run on macOS only, so a task cannot be Passed and merged here. The watch reads no worker, only the store's
//! rows: a Crew task and its run, the merge record and the forge intent that merge left. This case writes exactly those rows
//! with the core's own store between two starts of the service (the service is stopped while the rows are written), over a
//! real Git history whose `origin` is a GitHub SSH URL. Nothing else is faked: the `gh` on PATH answers the one read the
//! watch makes (the tip of the branch), and a `GIT_SSH_COMMAND` program serves the watch's fetch from a local bare
//! repository, because Git expands `insteadOf` inside `git remote get-url`, which the watch compares with its stored remote.
//! Autopilot is Off, so the certain culprit is recorded for the person and no corrective task is prepared.

#![cfg(unix)]

use crate::support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use orbyn_contracts as wire;
use orbyn_core::crew::{Stamper, fixtures};
use orbyn_core::store::{ForgeMerge, ForgePhase, MergeRecord, Store};
use serde_json::{Value, json};
use support::{Options, Service, TempDir, canonical};

const REMOTE: &str = "git@github.com:o/r.git";
const CHECK: &str = "git grep --no-index -q GOOD -- src/state.txt";

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// One merge on `main`: a side branch that writes `file`, merged with a merge commit.
fn merge(repo: &Path, name: &str, file: &str, text: &str) {
    git(repo, &["checkout", "-q", "-b", name, "main"]);
    std::fs::write(repo.join(file), text).unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", name]);
    git(repo, &["checkout", "-q", "main"]);
    git(
        repo,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            &format!("merge {name}"),
            name,
        ],
    );
}

/// The repository: a base that passes the check, a Crew merge that keeps it passing, a Crew merge that breaks it, and a later
/// commit by a person. Returns the path and the three first-parent commits after the base, oldest first.
fn history(dir: &Path) -> (PathBuf, String, Vec<String>) {
    let repo = dir.join("project");
    std::fs::create_dir_all(repo.join(".orbyn")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(
        repo.join(".orbyn/crew.json"),
        serde_json::to_string(&json!({ "checks": [{ "run": CHECK }] })).unwrap(),
    )
    .unwrap();
    std::fs::write(repo.join("src/state.txt"), "GOOD\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    merge(&repo, "feature-a", "src/a.txt", "a\n");
    merge(&repo, "feature-b", "src/state.txt", "BAD\n");
    std::fs::write(repo.join("src/c.txt"), "c\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "a later commit by a person"]);
    let commits: Vec<String> = git(
        &repo,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            &format!("{base}..main"),
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(commits.len(), 3, "{commits:?}");
    (canonical(&repo), base, commits)
}

/// A task with a stored brief and answer key, as the Crew queue leaves one.
pub(super) fn seed_task(store: &Store, label: &str) -> String {
    let stamper = Stamper {
        crew_id: wire::CrewId::new("crew-1").unwrap(),
        engine: wire::CrewToken::new("claude").unwrap(),
        member: wire::CrewMember::new("lead-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": format!("Task {label}."),
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": format!("echo key-check-{label}") },
                    "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &brief.id,
        )
        .unwrap();
    store
        .create_crew_task(&brief, &key, &format!("run-{label}"))
        .unwrap()
        .id
}

/// The rows one Crew forge merge leaves: the task and its run, the merge record and the confirmed forge intent.
fn seed_merge(
    store: &Store,
    thread: &str,
    repo: &str,
    label: &str,
    merge_commit: &str,
    pull: u64,
) -> String {
    let task = seed_task(store, label);
    store.add_crew_run(&task, thread, "member-01").unwrap();
    let mut record: MergeRecord = fixtures::merge_record(&task, repo, "main", "A Crew merge.");
    record.before_commit = git(
        Path::new(repo),
        &["rev-parse", &format!("{merge_commit}^1")],
    );
    record.candidate = git(
        Path::new(repo),
        &["rev-parse", &format!("{merge_commit}^2")],
    );
    record.merge_commit = merge_commit.to_owned();
    store.add_crew_merge(&record).unwrap();
    let mut intent = ForgeMerge {
        task_id: task.clone(),
        repo: repo.to_owned(),
        remote: REMOTE.to_owned(),
        branch: "main".to_owned(),
        source: format!("crew/{}", task.replace(':', "-")),
        candidate: record.candidate.clone(),
        base: record.before_commit.clone(),
        combined: None,
        pull: None,
        phase: ForgePhase::Prepared,
        merge_commit: None,
        evidence: Vec::new(),
        note: None,
        merge_sent: false,
        pull_url: None,
        revision: 0,
    };
    store.add_crew_forge_merge(&intent).unwrap();
    intent.combined = Some(merge_commit.to_owned());
    intent.evidence = vec![format!("sha256:{}", "ab".repeat(32))];
    intent.phase = ForgePhase::Publishing;
    store.save_crew_forge_merge(&mut intent).unwrap();
    intent.pull = Some(pull);
    intent.phase = ForgePhase::AwaitingCi;
    store.save_crew_forge_merge(&mut intent).unwrap();
    intent.merge_sent = true;
    intent.phase = ForgePhase::MergeRequested;
    store.save_crew_forge_merge(&mut intent).unwrap();
    intent.merge_commit = Some(merge_commit.to_owned());
    intent.phase = ForgePhase::Merged;
    store.save_crew_forge_merge(&mut intent).unwrap();
    task
}

fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Waits until the service's watch read says one merge is broken.
async fn broken_watch(service: &Service) -> Value {
    for _ in 0..600 {
        let watch = service.json("/api/crew/autopilot/watch").await;
        if watch["broken"].as_u64() == Some(1) {
            return watch;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "the forge watch never recorded a break: {}",
        service.json("/api/crew/autopilot/watch").await
    );
}

#[tokio::test]
async fn the_forge_watch_records_a_crew_merge_that_broke_main_with_the_run_that_made_it_certain() {
    let dir = TempDir::new();
    let (repo, _base, commits) = history(dir.path());
    let repo_text = repo.to_string_lossy().into_owned();

    // The first start only registers the project and its lead thread through the service's own routes.
    let first = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned())],
            ..Options::default()
        },
    );
    let project = first.project(&repo, true).await;
    let thread = first.thread(&project, "codex").await;
    first.stop().await;

    // The forge: a bare repository the watch fetches from over a stand-in SSH program, and a GitHub-shaped origin.
    let bare = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    git(&repo, &["push", "-q", bare.to_str().unwrap(), "main:main"]);
    git(&repo, &["remote", "add", "origin", REMOTE]);
    let tip = git(&repo, &["rev-parse", "main"]);
    assert_eq!(tip, commits[2]);

    // The rows the two Crew merges left, and Autopilot Off so a certain culprit waits for the person.
    let database = dir.path().join("data/orbyn.sqlite3");
    let store = Store::open(&database, "fixture").unwrap();
    store.set_crew_autopilot_mode("default", "off").unwrap();
    let kept = seed_merge(&store, &thread, &repo_text, "kept", &commits[0], 11);
    let culprit = seed_merge(&store, &thread, &repo_text, "culprit", &commits[1], 12);
    drop(store);

    let bin = dir.path().join("bin");
    let log = dir.path().join("gh-log");
    let tip_file = dir.path().join("gh-tip");
    std::fs::write(&log, "").unwrap();
    std::fs::write(&tip_file, &tip).unwrap();
    script(
        &bin.join("gh"),
        r#"#!/bin/sh
echo "$*" >> "$GH_LOG"
case "$1 $2" in
  "api repos/o/r/commits/main") printf '{"sha":"%s"}\n' "$(cat "$GH_TIP")" ;;
  *) echo "gh stand-in: no answer for $*" >&2; exit 1 ;;
esac
"#,
    );
    let ssh = dir.path().join("ssh-bin/ssh");
    script(
        &ssh,
        &format!("#!/bin/sh\nexec git upload-pack '{}'\n", bare.display()),
    );
    let service = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![
                ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
                (
                    "PATH".to_owned(),
                    format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
                ),
                ("GH_LOG".to_owned(), log.to_string_lossy().into_owned()),
                ("GH_TIP".to_owned(), tip_file.to_string_lossy().into_owned()),
                (
                    "GIT_SSH_COMMAND".to_owned(),
                    ssh.to_string_lossy().into_owned(),
                ),
            ],
            ..Options::default()
        },
    );

    // The service's own startup watch decides from local runs; nothing here calls a watch route.
    let watch = broken_watch(&service).await;
    assert_eq!(watch["unwatched"], 1, "{watch}");
    let row = |task: &str| {
        watch["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["task_id"] == task)
            .unwrap_or_else(|| panic!("no watch row for {task}: {watch}"))
            .clone()
    };
    assert_eq!(row(&culprit)["watch"], "broken");
    assert_eq!(
        row(&culprit)["needs_person"],
        "Autopilot is Off. A person must request the corrective PR."
    );
    assert_eq!(row(&culprit)["merge_commit"], commits[1].as_str());
    assert_eq!(
        row(&kept)["watch"],
        "unknown",
        "the earlier merge is not blamed"
    );

    // The ledger holds one `main_broken` row for the culprit, certain, with the failing check and the run that settled it.
    let ledger = service
        .json(&format!(
            "/api/crew/approvals?task={culprit}&kind=main_broken"
        ))
        .await;
    assert_eq!(ledger["total"], 1, "{ledger}");
    let broken = &ledger["rows"][0];
    assert_eq!(broken["body"]["certain"], true, "{broken}");
    // Tip, boundary, two bisect steps, then the culprit's two confirming runs: the second made it certain.
    assert_eq!(broken["body"]["certain_run"]["run"], 6, "{broken}");
    assert_eq!(
        broken["body"]["certain_run"]["reason"],
        "Bisect found this change as the first failing commit."
    );
    assert_eq!(broken["failing_check"]["command"], CHECK, "{broken}");
    assert_eq!(broken["failing_check"]["exit_code"], 1, "{broken}");
    assert!(
        watch["recent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["kind"] == "person_told" && row["task_id"] == culprit.as_str() }),
        "the person is told: {watch}"
    );

    // The Review queue carries the run on the culprit's row only.
    let queue = service.json("/api/crew/autopilot/review").await;
    let item = |task: &str| {
        queue["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["task_id"] == task)
            .unwrap_or_else(|| panic!("no review row for {task}: {queue}"))
            .clone()
    };
    assert_eq!(item(&culprit)["watch"], "broken");
    assert_eq!(item(&culprit)["certain_run"]["run"], 6);
    assert!(item(&kept)["certain_run"].is_null(), "{}", item(&kept));

    // The watch read the forge once and wrote nothing to it.
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls
            .lines()
            .any(|line| line.starts_with("api repos/o/r/commits/main")),
        "{calls}"
    );
    for line in calls.lines() {
        assert!(
            line.starts_with("api ") && !line.contains("-X") && !line.contains("--method"),
            "a write reached the forge: {line}"
        );
    }
}
