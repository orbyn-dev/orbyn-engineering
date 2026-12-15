//! The debug-only merge seed over a real `orbynd` process (M31): with `ORBYN_DEV_SEED_MERGES=1` the route stores Review
//! queue rows for commits that already exist in the project's checkout and the existing Review routes act on them
//! against real git; without the flag the route is absent (404). A build without debug assertions ignores the variable.
//! The service is the real binary from `support`, so the env flag is read at start as production reads it.

#![cfg_attr(not(debug_assertions), allow(dead_code, unused_imports))]

use crate::support;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git};

fn options(seed: bool) -> Options {
    let mut env = vec![("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned())];
    if seed {
        env.push(("ORBYN_DEV_SEED_MERGES".to_owned(), "1".to_owned()));
    }
    Options {
        env,
        ..Options::default()
    }
}

fn out(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// One merge of `crew-main`: its commits, as the seed body names them.
struct Made {
    before: String,
    merge: String,
    candidate: String,
}

/// A side branch that rewrites `file`, merged into `crew-main` with a merge commit.
fn merge(repo: &Path, name: &str, file: &str, content: &str) -> Made {
    let before = out(repo, &["rev-parse", "HEAD"]);
    run_git(repo, &["checkout", "-q", "-b", name]);
    std::fs::write(repo.join(file), content).unwrap();
    run_git(repo, &["commit", "-q", "-am", name]);
    let candidate = out(repo, &["rev-parse", "HEAD"]);
    run_git(repo, &["checkout", "-q", "crew-main"]);
    run_git(repo, &["merge", "-q", "--no-ff", "-m", name, name]);
    Made {
        before,
        merge: out(repo, &["rev-parse", "HEAD"]),
        candidate,
    }
}

/// The history the seed names, then the checkout parked on `main` so `crew-main` is not checked out: a real revert moves
/// that branch. `a` and `b` change the same file, `c` is reverted by a real commit, `d` is followed by a plain commit on
/// its line, so a revert of `d` conflicts.
struct History {
    a: Made,
    b: Made,
    c: Made,
    c_revert: String,
    d: Made,
    e: Made,
}

fn history(repo: &Path) -> History {
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.email", "test@example.com"]);
    run_git(repo, &["config", "user.name", "Test"]);
    run_git(repo, &["config", "commit.gpgsign", "false"]);
    for (file, content) in [
        ("x.txt", "one\ntwo\nthree\n"),
        ("z.txt", "z\n"),
        ("w.txt", "w1\nw2\nw3\n"),
        ("y.txt", "y\n"),
    ] {
        std::fs::write(repo.join(file), content).unwrap();
    }
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", "base"]);
    run_git(repo, &["checkout", "-q", "-b", "crew-main"]);
    let a = merge(repo, "a", "x.txt", "ONE\ntwo\nthree\n");
    let b = merge(repo, "b", "x.txt", "ONE\ntwo\nTHREE\n");
    let c = merge(repo, "c", "z.txt", "z changed\n");
    run_git(repo, &["revert", "-m", "1", "--no-edit", &c.merge]);
    let c_revert = out(repo, &["rev-parse", "HEAD"]);
    let d = merge(repo, "d", "w.txt", "w1\nD\nw3\n");
    std::fs::write(repo.join("w.txt"), "w1\nlater\nw3\n").unwrap();
    run_git(
        repo,
        &["commit", "-q", "-am", "a later change on the same line"],
    );
    let e = merge(repo, "e", "y.txt", "Y\n");
    run_git(repo, &["checkout", "-q", "main"]);
    History {
        a,
        b,
        c,
        c_revert,
        d,
        e,
    }
}

fn spec(branch: &str, made: &Made) -> Value {
    json!({
        "branch": branch,
        "before_commit": made.before,
        "merge_commit": made.merge,
        "candidate": made.candidate,
    })
}

struct Rig {
    _dir: TempDir,
    service: Service,
    folder: PathBuf,
    repo: String,
    lead: String,
    history: History,
}

async fn rig(seed: bool) -> Rig {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(seed));
    let folder = support::canonical({
        let folder = dir.path().join("project");
        std::fs::create_dir_all(&folder).unwrap();
        folder
    });
    let history = history(&folder);
    let repo = service.project(&folder, true).await;
    let lead = service.thread(&repo, "codex").await;
    Rig {
        _dir: dir,
        service,
        folder,
        repo,
        lead,
        history,
    }
}

async fn seed(rig: &Rig, merges: Vec<Value>) -> (u16, Value) {
    rig.service
        .send(
            "/api/crew/dev/seed-merges",
            json!({ "repo": rig.repo, "lead": rig.lead, "merges": merges }),
        )
        .await
}

async fn queue(rig: &Rig) -> Vec<Value> {
    rig.service.json("/api/crew/autopilot/review").await["items"]
        .as_array()
        .unwrap()
        .clone()
}

async fn answer(rig: &Rig, task: &str, verb: &str, body: Value) -> (u16, Value) {
    rig.service
        .send(&format!("/api/crew/autopilot/review/{task}/{verb}"), body)
        .await
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn dev_seed_with_the_flag_fills_the_queue_and_a_revert_acts_on_real_git() {
    let rig = rig(true).await;
    let h = &rig.history;
    let mut c = spec("crew-main", &h.c);
    c["reverted_commit"] = json!(h.c_revert);
    c["reverted_reason"] = json!("It broke the build.");
    let (status, seeded) = seed(
        &rig,
        vec![
            spec("crew-main", &h.a),
            spec("crew-main", &h.b),
            c,
            spec("crew-main", &h.d),
            spec("crew-main", &h.e),
        ],
    )
    .await;
    assert_eq!(status, 200, "{seeded}");
    let tasks: Vec<String> = seeded["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(tasks.len(), 5);

    // The Review read lists every row, the reverted one with its real commit and reason.
    let items = queue(&rig).await;
    assert_eq!(items.len(), 5, "{items:?}");
    let reverted = items
        .iter()
        .find(|item| item["task_id"] == tasks[2].as_str())
        .unwrap();
    assert_eq!(reverted["review_state"], "reverted");
    assert_eq!(reverted["revert_commit"], h.c_revert.as_str());
    assert_eq!(reverted["reverted_reason"], "It broke the build.");
    assert_eq!(reverted["merge_commit"], h.c.merge.as_str());
    let first = items
        .iter()
        .find(|item| item["task_id"] == tasks[0].as_str())
        .unwrap();
    assert_eq!(first["review_state"], "pending");
    assert_eq!(first["before_commit"], h.a.before.as_str());

    // The revert check reads real git: `b` shares `x.txt` with `a`, the others do not.
    let check = rig
        .service
        .json(&format!(
            "/api/crew/autopilot/review/{}/revert-check",
            tasks[0]
        ))
        .await;
    let later = check["later_merges"].as_array().unwrap();
    let depends: Vec<(&str, bool)> = later
        .iter()
        .map(|m| {
            (
                m["task_id"].as_str().unwrap(),
                m["depends"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        depends,
        vec![
            (tasks[1].as_str(), true),
            (tasks[3].as_str(), false),
            (tasks[4].as_str(), false)
        ],
        "{check}"
    );

    // Alone is held while `b` depends on it; nothing moved.
    let tip = out(&rig.folder, &["rev-parse", "crew-main"]);
    let (status, held) = answer(
        &rig,
        &tasks[0],
        "revert",
        json!({ "merge_commit": h.a.merge, "scope": "alone" }),
    )
    .await;
    assert_eq!(status, 400, "{held}");
    assert!(
        held["message"]
            .as_str()
            .unwrap()
            .contains("cannot be reverted alone"),
        "{held}"
    );
    assert_eq!(out(&rig.folder, &["rev-parse", "crew-main"]), tip);

    // A revert git refuses stays an error with the service's sentence: a plain commit changed `d`'s line.
    let (status, conflict) = answer(
        &rig,
        &tasks[3],
        "revert",
        json!({ "merge_commit": h.d.merge }),
    )
    .await;
    assert_eq!(status, 400, "{conflict}");
    assert!(
        conflict["message"]
            .as_str()
            .unwrap()
            .contains("cannot be reverted cleanly"),
        "{conflict}"
    );
    assert_eq!(out(&rig.folder, &["rev-parse", "crew-main"]), tip);

    // Together really reverts both, newest first, and moves the branch.
    let (status, together) = answer(
        &rig,
        &tasks[0],
        "revert",
        json!({ "merge_commit": h.a.merge, "scope": "with_later", "reason": "Wrong default." }),
    )
    .await;
    assert_eq!(status, 200, "{together}");
    assert_eq!(together["review_state"], "reverted");
    assert_eq!(together["revert_commits"].as_array().unwrap().len(), 2);
    assert_ne!(out(&rig.folder, &["rev-parse", "crew-main"]), tip);
    assert_eq!(
        out(&rig.folder, &["show", "crew-main:x.txt"]),
        "one\ntwo\nthree"
    );

    // Looks good and a comment preview answer on the seeded rows.
    let (status, good) = answer(
        &rig,
        &tasks[4],
        "looks-good",
        json!({ "merge_commit": h.e.merge }),
    )
    .await;
    assert_eq!(status, 200, "{good}");
    assert_eq!(good["review_state"], "looks_good");

    // A typo is loud: a sha that is no commit of the checkout, a bad sha, a seventh merge and an unknown lead.
    let mut unknown = spec("crew-main", &h.a);
    unknown["merge_commit"] = json!("1".repeat(40));
    let (status, refused) = seed(&rig, vec![unknown]).await;
    assert_eq!(status, 400, "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("not a commit in the project's checkout"),
        "{refused}"
    );
    let mut short = spec("crew-main", &h.a);
    short["merge_commit"] = json!("abc");
    assert_eq!(seed(&rig, vec![short]).await.0, 400);
    assert_eq!(seed(&rig, vec![]).await.0, 400);
    assert_eq!(seed(&rig, vec![spec("crew-main", &h.a); 7]).await.0, 400);
    let (status, again) = seed(&rig, vec![spec("crew-main", &h.a)]).await;
    assert_eq!(status, 400, "a merge already in the queue: {again}");
    let (status, other) = rig
        .service
        .send(
            "/api/crew/dev/seed-merges",
            json!({ "repo": rig.repo, "lead": "no-such-thread", "merges": [spec("crew-main", &h.a)] }),
        )
        .await;
    assert_eq!(status, 404, "{other}");
    let (status, extra) = rig
        .service
        .send(
            "/api/crew/dev/seed-merges",
            json!({ "repo": rig.repo, "lead": rig.lead, "merges": [], "extra": true }),
        )
        .await;
    assert_eq!((status, &extra["code"]), (400, &json!("invalid_input")));

    // One audit row per successful use, counts only.
    let audit = rig.service.json("/api/audit?limit=500").await;
    let rows: Vec<&Value> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["action"] == "crew.dev.seed_merges")
        .collect();
    assert_eq!(rows.len(), 1, "{audit}");
    assert_eq!(rows[0]["detail"], json!({ "merges": 5, "reverted": 1 }));
    rig.service.stop().await;
}

/// `needs_person` makes the seeded merge an item of the needs-you field, so the notification claim has something to give;
/// a merge seeded without it waits in the Review queue only.
#[cfg(debug_assertions)]
#[tokio::test]
async fn a_seeded_merge_with_needs_person_is_a_needs_you_item_and_one_without_is_not() {
    let rig = rig(true).await;
    let h = &rig.history;
    let mut a = spec("crew-main", &h.a);
    a["risk"] = json!("high");
    a["needs_person"] = json!("A person must look at this merge.");
    let (status, seeded) = seed(&rig, vec![a, spec("crew-main", &h.b)]).await;
    assert_eq!(status, 200, "{seeded}");
    let waits = seeded["tasks"][0].as_str().unwrap().to_owned();

    let needs = rig.service.json("/api/crew/needs-you").await;
    let items = needs["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{needs}");
    assert_eq!(items[0]["kind"], "merge_waiting", "{needs}");
    assert_eq!(items[0]["id"], waits.as_str(), "{needs}");
    rig.service.stop().await;
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn without_the_flag_the_merge_seed_route_is_absent() {
    let rig = rig(false).await;
    let (status, answer) = seed(&rig, vec![spec("crew-main", &rig.history.a)]).await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["code"], "not_found");
    assert_eq!(queue(&rig).await.len(), 0);
    rig.service.stop().await;
}

/// A build without debug assertions has neither the field nor the route, whatever the environment says. Run with
/// `cargo test --release -p orbynd --test dev_seed_merges`. A release service has no development person-key bypass, so
/// the shared rig (which adds a project) cannot run there: this case starts the service with the variable on and asks
/// for the route with a body that would be valid in a debug build.
#[cfg(not(debug_assertions))]
#[tokio::test]
async fn a_release_build_ignores_the_variable() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(true));
    let sha = "1".repeat(40);
    let (status, answer) = service
        .send(
            "/api/crew/dev/seed-merges",
            json!({ "repo": "p", "lead": "t", "merges": [{
                "branch": "crew-main", "before_commit": sha, "merge_commit": sha,
            }] }),
        )
        .await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["code"], "not_found");
    service.stop().await;
}
