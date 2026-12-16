//! Data classes (slice 4i): lease classification via walk listing, symlinks, path folding, and recorded routing.

use std::sync::Arc;

use serde_json::{Value, json};

use super::support::{
    classes_of, commit, commit_crew, file, found, git_out, names, rule, stage, two,
};
use crate::crew::classes::BUILT_IN;
use crate::crew::tests::support::harness::{Turn, brief, key, world_with};
use crate::testing::run_git;

#[tokio::test]
async fn a_lease_is_checked_against_a_class_by_walk_listing_and_symlinks() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![
            rule("keys", &["crates/keys/**"], &["bravo"]),
            rule("auth", &["**/auth/**"], &["bravo"]),
            rule("env", &["*.env"], &["bravo"]),
        ]),
    );
    // A lease above a class's directory may hold it; a lease beside it does not.
    assert_eq!(
        names(&classes_of(&w, &["crates/**"]).await),
        ["keys", "auth"]
    );
    assert_eq!(
        names(&classes_of(&w, &["docs/**"]).await),
        ["auth"],
        "a floating pattern may be made anywhere"
    );
    // An exact file is matched as a path, folded.
    assert_eq!(names(&classes_of(&w, &["prod.ENV"]).await), ["env"]);
    assert!(names(&classes_of(&w, &["src/lib.rs"]).await).is_empty());

    // A tracked symlink in a lease reaches what it points to, inside the tree.
    stage(&w.repo, "100644", "crates/keys/k.txt", "k\n");
    stage(&w.repo, "120000", "notes/shortcut", "../crates/keys");
    commit(&w.repo, "links");
    let reached = classes_of(&w, &["notes/**"]).await;
    assert!(
        names(&reached).contains(&"keys".to_owned()),
        "{:?}",
        names(&reached)
    );
    assert!(reached.unknown.is_none());
    // One that points outside, or at nothing, counts as every class.
    stage(&w.repo, "120000", "notes/out", "../../etc/passwd");
    commit(&w.repo, "out");
    let out = classes_of(&w, &["notes/**"]).await;
    assert!(
        out.unknown.as_deref().unwrap().contains("outside"),
        "{:?}",
        out.unknown
    );
    assert_eq!(names(&out), ["keys", "auth", "env"]);
    run_git(&w.repo, &["rm", "-q", "--cached", "notes/out"]);
    stage(&w.repo, "120000", "notes/gone", "../nowhere/at/all");
    commit(&w.repo, "dangling");
    let dangling = classes_of(&w, &["notes/**"]).await;
    assert!(
        dangling
            .unknown
            .as_deref()
            .unwrap()
            .contains("not in the repository"),
        "{:?}",
        dangling.unknown
    );
    // A symlink on the way to an exact path leads somewhere too.
    run_git(&w.repo, &["rm", "-q", "--cached", "notes/gone"]);
    commit(&w.repo, "tidy");
    let through = classes_of(&w, &["notes/shortcut/k.txt"]).await;
    assert!(names(&through).contains(&"keys".to_owned()));
}

#[tokio::test]
async fn paths_are_folded_and_a_bad_path_is_refused_by_the_tester() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![rule("auth", &["src/Auth/**"], &["bravo"])]),
    );
    let paths: Vec<String> = [
        "SRC/auth/Login.rs",
        "src/cafe\u{301}.rs",
        "src/../x",
        "a\\b",
        "C:/x",
        "/abs",
        "docs/a.md",
    ]
    .iter()
    .map(|p| (*p).to_owned())
    .collect();
    let test = w
        .core
        .crew_class_test(Some(&w.lead), None, &paths)
        .await
        .unwrap();
    let by = |path: &str| test.paths.iter().find(|p| p.path == path).unwrap();
    let hit = by("SRC/auth/Login.rs");
    assert!(hit.valid);
    assert!(
        hit.classes.iter().any(|class| class.name == "auth"),
        "{:?}",
        hit.classes
    );
    let engines: Vec<&str> = hit
        .allowed_engines
        .as_ref()
        .unwrap()
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(engines, ["bravo"]);
    assert!(
        hit.route_card
            .starts_with("auth: auth stays with its engines. Allowed engines: bravo."),
        "{}",
        hit.route_card
    );
    assert!(by("docs/a.md").classes.is_empty() && by("docs/a.md").allowed_engines.is_none());
    assert!(by("docs/a.md").route_card.starts_with(BUILT_IN));
    for bad in ["src/../x", "a\\b", "C:/x", "/abs"] {
        let one = by(bad);
        assert!(!one.valid && one.problem.is_some(), "{bad}");
    }
    assert!(
        w.core
            .crew_class_test(Some(&w.lead), None, &[])
            .await
            .is_err()
    );
    let eleven: Vec<String> = (0..11).map(|n| format!("p{n}")).collect();
    assert!(
        w.core
            .crew_class_test(Some(&w.lead), None, &eleven)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_views_exist_only_with_the_preview_flag() {
    let w = world_with(false, Arc::new(|_, _| Turn::Hang), &[("alpha", false)]).await;
    assert!(w.core.crew_classes_view(Some(&w.lead), None).await.is_err());
    assert!(
        w.core
            .crew_class_test(Some(&w.lead), None, &["a".to_owned()])
            .await
            .is_err()
    );
    assert!(w.core.crew_route_view("t").is_err());
}

#[tokio::test]
async fn a_lease_is_keyed_on_its_literal_spelling_and_a_case_variant_counts_as_every_class() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![
            rule("keys", &["crates/keys/**"], &["bravo"]),
            rule("secret", &["crates/secret/**"], &[]),
        ]),
    );
    stage(&w.repo, "100644", "crates/keys/k.txt", "k\n");
    stage(&w.repo, "100644", "docs/a.md", "a\n");
    stage(&w.repo, "120000", "docs/link", "../crates/keys");
    commit(&w.repo, "docs and a link");
    // The lease spelled as the folder is: the link under it is followed, and nothing else is pulled in.
    let plain = classes_of(&w, &["docs/**"]).await;
    assert!(plain.unknown.is_none(), "{:?}", plain.unknown);
    assert_eq!(names(&plain), ["keys"]);
    // Spelled in another case it lists nothing, yet names the folder on a case-folding file system: every class.
    for spelled in [
        &["DOCS/**"][..],
        &["Docs/**"],
        &["Docs/**", "docs/**"],
        &["docs/**", "Docs/**"],
    ] {
        let out = classes_of(&w, spelled).await;
        assert!(
            out.unknown
                .as_deref()
                .unwrap()
                .contains("only when case is ignored"),
            "{spelled:?}: {:?}",
            out.unknown
        );
        assert_eq!(names(&out), ["keys", "secret"], "{spelled:?}");
    }
    // A folder that exists under no spelling is one the worker would create: not unknown.
    let fresh = classes_of(&w, &["Newdir/**"]).await;
    assert!(fresh.unknown.is_none() && fresh.hits.is_empty());
}

#[tokio::test]
async fn a_huge_tree_or_many_patterns_end_as_every_class_never_as_none() {
    let w = two().await;
    // 64 rules of 32 patterns each: every path costs 2,048 glob tests, so a few hundred files are over the brief's budget.
    let rules: Vec<Value> = (0..64)
        .map(|r| {
            let paths: Vec<String> = (0..32).map(|p| format!("zz{r}-{p}/**")).collect();
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            rule(&format!("r{r}"), &paths, &[])
        })
        .collect();
    commit_crew(&w.repo, &file(rules));
    std::fs::create_dir_all(w.repo.join("big")).unwrap();
    for n in 0..1100 {
        std::fs::write(w.repo.join(format!("big/f{n}.txt")), "x\n").unwrap();
    }
    std::fs::create_dir_all(w.repo.join("small")).unwrap();
    std::fs::write(w.repo.join("small/a.txt"), "x\n").unwrap();
    run_git(&w.repo, &["add", "big", "small"]);
    commit(&w.repo, "files");
    let started = std::time::Instant::now();
    let big = classes_of(&w, &["big/**"]).await;
    assert!(
        big.unknown.as_deref().unwrap().contains("too many"),
        "{:?}",
        big.unknown
    );
    assert_eq!(big.hits.len(), 64, "over the budget, every class counts");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "bounded work"
    );
    // A small lease under the same rules is told as usual: in none of them.
    let small = classes_of(&w, &["small/**"]).await;
    assert!(
        small.unknown.is_none() && small.hits.is_empty(),
        "{:?}",
        small.unknown
    );
    // Many leases add up: the budget is per brief, not per lease.
    let many: Vec<String> = (0..600).map(|n| format!("big/f{n}.txt")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let all = classes_of(&w, &many).await;
    assert!(
        all.unknown.as_deref().unwrap().contains("too many"),
        "{:?}",
        all.unknown
    );
}

#[tokio::test]
async fn a_routing_that_fails_leaves_no_row_naming_an_engine() {
    let w = two().await;
    // A class named like the answer key's text makes the stored decision refuse itself (H1), after routing and before the row.
    commit_crew(
        &w.repo,
        &file(vec![rule(
            &crate::crew::tests::support::harness::KEY_MARKER.to_lowercase(),
            &["src/**"],
            &["alpha", "bravo"],
        )]),
    );
    let mut leaky = key();
    let checks = leaky["checks"].as_array_mut().expect("the checks list");
    let command = checks
        .iter_mut()
        .find(|check| check["id"] == "chk-run")
        .expect("the command check");
    command["params"]["run"] = json!(crate::crew::tests::support::harness::KEY_MARKER);
    let (answer, error) = w.start(brief(json!({})), leaky).await;
    assert!(error, "{answer}");
    let chosen: i64 = w
        .core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM crew_autopilot_events WHERE kind = 'route_class'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(chosen, 0);
}

#[tokio::test]
async fn a_recorded_routing_keeps_its_commit_blob_and_classes_when_head_and_the_file_move() {
    let w = two().await;
    commit_crew(&w.repo, &file(vec![rule("keep", &["src/**"], &["bravo"])]));
    let head = git_out(&w.repo, &["rev-parse", "HEAD"]);
    let blob = git_out(&w.repo, &["rev-parse", "HEAD:.orbyn/crew.json"]);
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    // The file changes in the checkout, is committed, and HEAD then goes back to an earlier commit.
    std::fs::write(w.repo.join(".orbyn/crew.json"), file(vec![])).unwrap();
    run_git(&w.repo, &["add", "-f", ".orbyn/crew.json"]);
    commit(&w.repo, "drop the rules");
    run_git(&w.repo, &["reset", "-q", "--hard", "HEAD~2"]);
    let view = w.core.crew_route_view(&id).unwrap();
    let row = found(&view.rows, "the row of the recorded commit", |row| {
        row.commit.as_deref() == Some(head.as_str())
    });
    assert_eq!(row.blob.as_deref(), Some(blob.as_str()));
    assert!(
        row.classes.iter().any(|class| class.name == "keep"),
        "the keep class is listed"
    );
    assert_eq!(view.decision.unwrap().engine.as_str(), "bravo");
}

#[tokio::test]
async fn an_exact_path_spelled_in_another_case_counts_as_every_class() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![
            rule("keys", &["crates/keys/**"], &["bravo"]),
            rule("secret", &["crates/secret/**"], &[]),
        ]),
    );
    stage(&w.repo, "100644", "crates/keys/k.txt", "k\n");
    stage(&w.repo, "120000", "docs/key", "../crates/keys/k.txt");
    stage(&w.repo, "120000", "docs/link", "../crates/keys");
    commit(&w.repo, "links");
    // Spelled as tracked, the link is followed into the class.
    assert_eq!(names(&classes_of(&w, &["docs/key"]).await), ["keys"]);
    assert_eq!(names(&classes_of(&w, &["docs/link/k.txt"]).await), ["keys"]);
    // Spelled in another case it lists nothing, yet opens the same file on a case-folding file system.
    for spelled in ["DOCS/key", "docs/KEY", "DOCS/link/k.txt", "Docs/Link/k.txt"] {
        let out = classes_of(&w, &[spelled]).await;
        assert!(
            out.unknown
                .as_deref()
                .unwrap()
                .contains("only when case is ignored"),
            "{spelled}: {:?}",
            out.unknown
        );
        assert_eq!(names(&out), ["keys", "secret"], "{spelled}");
    }
    // A new file in a tracked folder is still just a new file.
    let fresh = classes_of(&w, &["docs/new.txt"]).await;
    assert!(
        fresh.hits.is_empty(),
        "{:?} {:?}",
        fresh.unknown,
        fresh.hits
    );
}
