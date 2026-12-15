//! Data classes (slice 4i, routing): host notes, strict file parsing, pinned reads, and class intersections.

use std::sync::Arc;

use orbyn_contracts::RejectionWhy;
use serde_json::{Value, json};

use super::support::{
    commit, commit_crew, fakes, file, found, git_out, route_row, rule, stage, two,
};
use crate::crew::classes::{
    ENGINES_MAX, FILE_MAX, GLOBS_MAX, NAME_MAX, REASON_MAX, RULES_MAX, base_commit, parse_file,
    read_class_file,
};
use crate::crew::tests::support::harness::{Turn, brief, key, world_with};
use crate::testing::run_git;

#[test]
fn host_notes_are_nonblocking_indexed_and_do_not_echo_values() {
    let (rules, notes) = parse_file(
        r#"{"allowed_hosts":["collector.internal","private:443","*.com","*.co.uk","*.internal"]}"#,
    )
    .unwrap();
    assert!(rules.is_empty());
    assert_eq!(notes.len(), 3);
    // Each note names the entry it is about, so a test finds the note by that key, not by the order
    // the fixture listed the hosts in.
    let note = |entry: &str| found(&notes, entry, |note| note.contains(entry));
    assert!(note("allowed_hosts[1]").contains("ignored"));
    assert!(!notes.join(" ").contains("private:443"));
    assert!(note("allowed_hosts[2]").contains("base host and all descendants"));
    assert!(note("allowed_hosts[4]").contains("base host and all descendants"));
}

#[test]
fn host_note_shapes_caps_and_secret_guard_preserve_class_validation() {
    for source in [
        r#"{"allowed_hosts":null}"#,
        r#"{"allowed_hosts":["collector",7]}"#,
    ] {
        let (_, notes) = parse_file(source).unwrap();
        assert_eq!(notes.len(), 1);
        assert!(
            notes
                .iter()
                .any(|note| note.contains("no configured hosts are allowed")),
            "{notes:?}"
        );
    }
    let source = json!({"allowed_hosts": vec!["bad:443"; 30]}).to_string();
    let (_, notes) = parse_file(&source).unwrap();
    assert_eq!(notes.len(), 17);
    // Order is the contract here: the counted footer replaces the last note, after the first 16 entries.
    assert!(notes.last().unwrap().contains("omitted"));
    assert!(!notes.join(" ").contains("bad:443"));
    for source in [
        r#"{}"#,
        r#"{"allowed_hosts":[]}"#,
        r#"{"allowed_hosts":["collector","10.0.0.7","[fd00::7]","*.logs.internal"]}"#,
    ] {
        assert!(parse_file(source).unwrap().1.is_empty());
    }
    assert!(
        parse_file(r#"{"allowed_hosts":["bad:443"],"classes":{"version":99,"rules":[]}}"#).is_err()
    );
    let secret =
        json!({"allowed_hosts": [format!("sk-{}", "a".repeat(30)), "bad:443"]}).to_string();
    let why = parse_file(&secret).unwrap_err();
    assert!(!why.contains("allowed_hosts[") && !why.contains("aaaaaaaa"));
}

#[test]
fn the_file_is_parsed_strictly() {
    let ok = |rules: Vec<Value>| parse_file(&file(rules));
    let bad = |text: String, words: &str| {
        let Err(why) = parse_file(&text) else {
            panic!("a file that should be refused was accepted");
        };
        assert!(why.contains(words), "the refusal should mention {words:?}");
    };
    let (rules, notes) = ok(vec![
        rule("auth-paths", &["**/auth/**", "crates/keys/**"], &["claude"]),
        rule("locked", &["secrets/**"], &[]),
    ])
    .unwrap();
    assert_eq!(rules.len(), 2);
    assert!(
        found(&rules, "the locked rule", |rule| rule.name == "locked")
            .engines
            .is_empty(),
        "no engines is valid and blocks all"
    );
    assert!(notes.is_empty());
    // Other slices' keys are read elsewhere; an unknown one is only noted.
    let (_, notes) =
        parse_file(r#"{"lanes":[],"future":1,"classes":{"version":1,"rules":[]}}"#).unwrap();
    assert_eq!(notes.len(), 1);
    assert!(
        notes.iter().any(|note| note.contains("future")),
        "{notes:?}"
    );
    // No `classes` is no rules.
    assert!(parse_file(r#"{"lanes":[]}"#).unwrap().0.is_empty());

    bad("not json".into(), "not valid JSON");
    bad("[]".into(), "JSON object");
    bad(
        r#"{"classes":{"version":2,"rules":[]}}"#.into(),
        "version 2",
    );
    bad(r#"{"classes":{"rules":[]}}"#.into(), "version");
    bad(
        r#"{"classes":{"version":1,"rules":[],"extra":1}}"#.into(),
        "extra",
    );
    let mut unknown = rule("a", &["a/**"], &[]);
    unknown["colour"] = json!("red");
    bad(file(vec![unknown]), "colour");
    bad(
        file(
            (0..=RULES_MAX)
                .map(|n| rule(&format!("r{n}"), &["a/**"], &[]))
                .collect(),
        ),
        "rules",
    );
    let many_paths: Vec<String> = (0..=GLOBS_MAX).map(|n| format!("d{n}/**")).collect();
    let many_paths: Vec<&str> = many_paths.iter().map(String::as_str).collect();
    bad(file(vec![rule("a", &many_paths, &[])]), "paths");
    bad(file(vec![rule("a", &[], &[])]), "paths");
    let many_engines: Vec<String> = (0..=ENGINES_MAX).map(|n| format!("e{n}")).collect();
    let many_engines: Vec<&str> = many_engines.iter().map(String::as_str).collect();
    bad(file(vec![rule("a", &["a/**"], &many_engines)]), "engines");
    for name in [
        "",
        "Upper",
        "has space",
        "under_score",
        &"a".repeat(NAME_MAX + 1),
    ] {
        bad(file(vec![rule(name, &["a/**"], &[])]), "name");
    }
    bad(
        file(vec![rule("a", &["a/**"], &[]), rule("a", &["b/**"], &[])]),
        "used twice",
    );
    let mut long = rule("a", &["a/**"], &[]);
    long["reason"] = json!("x".repeat(REASON_MAX + 1));
    bad(file(vec![long]), "reason");
    let mut empty = rule("a", &["a/**"], &[]);
    empty["reason"] = json!("  ");
    bad(file(vec![empty]), "reason");
    bad(
        file(vec![rule("a", &["a/**"], &["Not An Id"])]),
        "engine id",
    );
    for glob in [
        "a/?.rs", "a/[x]", "a/{b,c}", "/abs", "a\\b", "C:/x", "a/../b", "a//b",
    ] {
        bad(file(vec![rule("a", &[glob], &[])]), "path");
    }
    // A secret anywhere in the file refuses it, and the message names its class, never the text.
    let mut secret = rule("a", &["a/**"], &[]);
    secret["reason"] = json!(format!("token sk-{}", "a".repeat(30)));
    let why = parse_file(&file(vec![secret])).unwrap_err();
    assert!(
        why.contains("secret") || why.contains("key") || why.contains("token"),
        "the refusal names the class of secret"
    );
    assert!(!why.contains("aaaaaaaa"), "the refusal repeats the secret");
}

#[tokio::test]
async fn the_file_is_read_at_the_commit_and_only_when_it_is_a_plain_small_blob() {
    let w = two().await;
    let repo = w.repo.clone();
    let base = base_commit(&repo).await;
    // Nothing committed: no file, and not a problem.
    let none = read_class_file(&repo, base.as_deref()).await;
    assert!(!none.invalid() && none.rules.is_empty() && none.blob.is_none());
    assert_eq!(none.commit, base);
    // No commit to read at.
    assert!(read_class_file(&repo, None).await.invalid());

    commit_crew(&repo, &file(vec![rule("a", &["src/**"], &["alpha"])]));
    let at = base_commit(&repo).await;
    let good = read_class_file(&repo, at.as_deref()).await;
    assert!(!good.invalid(), "{:?}", good.problems);
    assert_eq!(
        good.blob.as_deref(),
        Some(git_out(&repo, &["rev-parse", "HEAD:.orbyn/crew.json"]).as_str())
    );
    // Over 64 KiB is refused before the blob is read.
    let big = format!(
        "{{\"classes\":{{\"version\":1,\"rules\":[]}},\"pad\":\"{}\"}}",
        "x".repeat(FILE_MAX as usize)
    );
    commit_crew(&repo, &big);
    let huge = read_class_file(&repo, base_commit(&repo).await.as_deref()).await;
    assert!(
        huge.invalid() && huge.problem_text().contains("64 KiB"),
        "{:?}",
        huge.problems
    );
    // The earlier commit still reads as it did: a read is pinned to its commit.
    let before = read_class_file(&repo, at.as_deref()).await;
    assert!(!before.invalid());

    // A symlink or a submodule in the place of the file is invalid, not missing.
    for (mode, what) in [("120000", "symlink"), ("160000", "submodule")] {
        commit_crew(&repo, &file(vec![]));
        run_git(&repo, &["rm", "-q", "--cached", ".orbyn/crew.json"]);
        if mode == "120000" {
            stage(&repo, mode, ".orbyn/crew.json", "../elsewhere.json");
        } else {
            let head = git_out(&repo, &["rev-parse", "HEAD"]);
            run_git(
                &repo,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("{mode},{head},.orbyn/crew.json"),
                ],
            );
        }
        commit(&repo, "swap the file");
        let read = read_class_file(&repo, base_commit(&repo).await.as_deref()).await;
        assert!(read.invalid(), "{what}");
        assert!(read.problem_text().contains(what), "{:?}", read.problems);
    }
}

#[tokio::test]
async fn an_orbyn_folder_that_is_a_symlink_blocks_instead_of_reading_as_missing() {
    let w = two().await;
    stage(&w.repo, "120000", ".orbyn", "elsewhere");
    commit(&w.repo, "a link");
    let read = read_class_file(&w.repo, base_commit(&w.repo).await.as_deref()).await;
    assert!(read.invalid());
    assert!(
        read.problem_text().contains(".orbyn is a symlink"),
        "{:?}",
        read.problems
    );
}

#[tokio::test]
async fn a_start_without_the_file_routes_as_before_and_still_writes_its_row() {
    let w = two().await;
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["route"]["engine"], "alpha");
    // The lead is told the tier and role too, so it can say what the run costs before the person is surprised.
    assert_eq!(answer["route"]["tier"], "worker");
    assert_eq!(answer["route"]["role"], "builder");
    assert!(answer["route"]["model"].is_string(), "{answer}");
    let id = answer["task"].as_str().unwrap();
    let decision = w
        .core
        .store
        .crew_route_decisions(id)
        .unwrap()
        .pop()
        .unwrap();
    assert!(
        decision
            .reasons
            .iter()
            .all(|r| r.code.as_str() != "path_classes")
    );
    let row = route_row(&w, id);
    assert_eq!(row.body["chosen"], "alpha");
    assert_eq!(row.body["commit"], git_out(&w.repo, &["rev-parse", "HEAD"]));
    assert!(row.body["blob"].is_null() && row.body["classes"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_class_keeps_the_other_engines_out_and_the_decision_and_the_row_name_the_file() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![rule("auth-paths", &["src/**"], &["bravo"])]),
    );
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    assert_eq!(
        answer["route"]["engine"], "bravo",
        "alpha would have won on id"
    );
    let id = answer["task"].as_str().unwrap();
    let decision = w
        .core
        .store
        .crew_route_decisions(id)
        .unwrap()
        .pop()
        .unwrap();
    let rejected = fakes(&decision.rejected);
    assert_eq!(rejected.len(), 1);
    let blocked = found(&rejected, "alpha's rejection", |rejected| {
        rejected.engine.as_str() == "alpha"
    });
    assert_eq!(
        (blocked.engine.as_str(), blocked.why),
        ("alpha", RejectionWhy::PathClass)
    );
    assert!(
        blocked.text.as_str().starts_with(
            "Blocked by rule: auth-paths \u{2014} allowed engines: bravo. auth-paths stays"
        ),
        "{}",
        blocked.text
    );
    let blob = git_out(&w.repo, &["rev-parse", "HEAD:.orbyn/crew.json"]);
    let head = git_out(&w.repo, &["rev-parse", "HEAD"]);
    let reason = decision
        .reasons
        .iter()
        .find(|r| r.code.as_str() == "path_classes")
        .unwrap();
    assert!(
        reason.text.as_str().contains(&blob) && reason.text.as_str().contains(&head),
        "{}",
        reason.text
    );
    let row = route_row(&w, id);
    let body = &row.body;
    assert_eq!(
        (body["commit"].as_str(), body["blob"].as_str()),
        (Some(head.as_str()), Some(blob.as_str()))
    );
    let class = found(
        body["classes"].as_array().expect("the classes list"),
        "the auth-paths class",
        |class| class["name"] == "auth-paths",
    );
    assert_eq!(class["pattern"], "src/**");
    let blocked = found(
        body["blocked"].as_array().expect("the blocked list"),
        "alpha's block",
        |blocked| blocked["engine"] == "alpha",
    );
    assert_eq!(blocked["rule"], "auth-paths");
    assert_eq!(body["chosen"], "bravo");
    // The pinned base is the commit the rules were read at.
    assert_eq!(
        w.core
            .store
            .crew_run(id)
            .unwrap()
            .unwrap()
            .base_commit
            .as_deref(),
        Some(head.as_str())
    );
    // The routing as the route serves it.
    let view = w.core.crew_route_view(id).unwrap();
    assert_eq!(view.decision.unwrap().engine.as_str(), "bravo");
    assert!(view.refusal.is_none() && view.rows.len() == 1);
    let row = found(&view.rows, "the row that chose bravo", |row| {
        row.chosen.as_deref() == Some("bravo")
    });
    let blocked = found(&row.blocked, "alpha's block", |blocked| {
        blocked.engine == "alpha"
    });
    assert_eq!(blocked.rule, "auth-paths");
}

#[tokio::test]
async fn two_classes_leave_only_what_both_allow() {
    let w = world_with(
        true,
        Arc::new(|_, _| Turn::Hang),
        &[("alpha", false), ("bravo", false), ("charlie", false)],
    )
    .await;
    commit_crew(
        &w.repo,
        &file(vec![
            rule("one", &["src/**"], &["alpha", "bravo"]),
            rule("two", &["src/base.txt"], &["bravo", "charlie"]),
        ]),
    );
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap();
    assert_eq!(answer["route"]["engine"], "bravo");
    let decision = w
        .core
        .store
        .crew_route_decisions(id)
        .unwrap()
        .pop()
        .unwrap();
    let blocked: Vec<(&str, RejectionWhy)> = fakes(&decision.rejected)
        .iter()
        .map(|r| (r.engine.as_str(), r.why))
        .collect();
    assert_eq!(
        blocked,
        [
            ("alpha", RejectionWhy::PathClass),
            ("charlie", RejectionWhy::PathClass)
        ]
    );
    let row = route_row(&w, id);
    let body = &row.body;
    let classes = body["classes"].as_array().expect("the classes list");
    assert_eq!(classes.len(), 2, "both matching classes are listed");
    let names: Vec<&str> = classes
        .iter()
        .map(|class| class["name"].as_str().unwrap())
        .collect();
    for name in ["one", "two"] {
        assert!(names.contains(&name), "{names:?}");
    }
    let two = found(classes, "the two class", |class| class["name"] == "two");
    assert!(
        two["samples"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "src/base.txt")
    );
}

#[tokio::test]
async fn an_empty_intersection_starts_nothing_and_keeps_every_rejection_for_the_person() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![
            rule("only-alpha", &["src/**"], &["alpha"]),
            rule("only-bravo", &["src/**"], &["bravo"]),
        ]),
    );
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    assert_eq!(
        (answer["state"].as_str(), answer["routed"].as_bool()),
        (Some("needs_person"), Some(false))
    );
    let id = answer["task"].as_str().unwrap();
    assert!(answer["refusal"]["rejected"].as_array().unwrap().len() >= 2);
    assert!(
        answer["refusal"]["message"]
            .as_str()
            .unwrap()
            .contains("only-alpha"),
        "{answer}"
    );
    assert!(w.core.store.crew_route_decisions(id).unwrap().is_empty());
    assert!(
        w.core
            .store
            .crew_run(id)
            .unwrap()
            .unwrap()
            .worker_thread_id
            .is_none()
    );
    assert!(w.prompts.lock().unwrap().is_empty(), "nothing was started");
    let row = route_row(&w, id);
    assert!(row.body["chosen"].is_null());
    let all = row.body["rejected"].as_array().unwrap().len();
    assert!(
        all >= 2,
        "every rejected engine is kept, not only the sentence"
    );
    assert_eq!(row.body["blocked"].as_array().unwrap().len(), all);
    // The route serves the same refusal as the item shows.
    let view = w.core.crew_route_view(id).unwrap();
    assert_eq!(view.state, "needs_person");
    let refusal = view.refusal.unwrap();
    assert_eq!(fakes(&refusal.rejected).len(), 2);
    assert!(
        refusal
            .rejected
            .iter()
            .all(|r| r.why == RejectionWhy::PathClass)
    );
    assert_eq!(
        refusal.message,
        answer["refusal"]["message"].as_str().unwrap()
    );
}

#[tokio::test]
async fn an_explicit_engine_a_rule_blocks_is_refused_never_swapped() {
    let w = two().await;
    commit_crew(&w.repo, &file(vec![rule("keep", &["src/**"], &["bravo"])]));
    let tagged = brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } }));
    let (answer, error) = w.start(tagged, key()).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["routed"], false);
    assert_eq!(answer["refusal"]["requested"]["engine"], "alpha");
    assert!(
        answer["refusal"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Blocked by rule: keep"),
        "{answer}"
    );
    let id = answer["task"].as_str().unwrap();
    assert!(
        w.core.store.crew_route_decisions(id).unwrap().is_empty(),
        "bravo was not put in its place"
    );
    // The tag on the engine the rule allows is routed.
    let allowed = brief(
        json!({ "outcome": "Another.", "engine": { "id": "bravo", "assigned_by": "person" } }),
    );
    let (answer, _) = w.start(allowed, key()).await;
    assert_eq!(answer["route"]["engine"], "bravo", "{answer}");
}

#[tokio::test]
async fn an_invalid_file_blocks_every_engine_and_says_why() {
    let w = two().await;
    commit_crew(&w.repo, r#"{"classes":{"version":3,"rules":[]}}"#);
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    assert_eq!(answer["state"], "needs_person");
    let message = answer["refusal"]["message"].as_str().unwrap();
    assert!(message.contains("version 3"), "{message}");
    let id = answer["task"].as_str().unwrap();
    let rejected = answer["refusal"]["rejected"].as_array().unwrap();
    assert!(rejected.len() >= 2);
    for one in rejected {
        assert_eq!(one["why"], "path_class");
        assert!(
            one["text"]
                .as_str()
                .unwrap()
                .starts_with("Blocked by rule: crew.json invalid"),
            "{one}"
        );
    }
    let row = route_row(&w, id);
    let body = &row.body;
    assert!(body["problem"].as_str().unwrap().contains("version 3"));
    assert!(
        body["blob"].is_string(),
        "the blob that was refused is recorded"
    );
    // The result item carries the sentence the person reads.
    let result = w.core.store.crew_results(id).unwrap().pop().unwrap();
    assert!(result.summary.contains("version 3"), "{}", result.summary);
}

#[tokio::test]
async fn an_edit_after_the_base_is_not_in_force_and_the_view_says_so() {
    let w = two().await;
    commit_crew(&w.repo, &file(vec![rule("keep", &["src/**"], &["bravo"])]));
    // The checkout's copy is loosened but not committed.
    std::fs::write(
        w.repo.join(".orbyn/crew.json"),
        file(vec![rule("keep", &["src/**"], &["alpha", "bravo"])]),
    )
    .unwrap();
    let view = w.core.crew_classes_view(Some(&w.lead), None).await.unwrap();
    assert!(view.working_copy_differs);
    assert!(
        view.working_copy_note
            .unwrap()
            .contains("not in force until it is committed")
    );
    assert_eq!(view.rules.len(), 1);
    assert_eq!(
        found(&view.rules, "the keep rule", |rule| rule.name == "keep")
            .engines
            .len(),
        1,
        "the committed rule, not the working copy"
    );
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "{answer}");
    assert_eq!(
        answer["route"]["engine"], "bravo",
        "the committed file decided"
    );
    // Committing it again later does not move a task that already started.
    let id = answer["task"].as_str().unwrap().to_owned();
    let before = route_row(&w, &id).body.clone();
    run_git(&w.repo, &["add", "-f", ".orbyn/crew.json"]);
    commit(&w.repo, "loosen");
    assert_eq!(route_row(&w, &id).body, before);
    let view = w.core.crew_classes_view(Some(&w.lead), None).await.unwrap();
    assert!(!view.working_copy_differs && view.working_copy_note.is_none());
    assert_eq!(
        found(&view.rules, "the keep rule", |rule| rule.name == "keep")
            .engines
            .len(),
        2
    );
}

#[tokio::test]
async fn a_brief_with_no_files_counts_as_every_class_and_a_far_lease_as_none() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![rule("docs-only", &["docs/**"], &["bravo"])]),
    );
    let research = brief(json!({ "files": [], "allowed_effects": ["read_repo"] }));
    let (answer, error) = w.start(research, key()).await;
    assert!(!error, "{answer}");
    assert_eq!(
        answer["route"]["engine"], "bravo",
        "an unknown brief is checked against every class"
    );
    let id = answer["task"].as_str().unwrap();
    assert!(
        route_row(&w, id).body["unknown"]
            .as_str()
            .unwrap()
            .contains("no files")
    );
    // A lease on other files is in no class, so the default engine takes it.
    let (answer, _) = w.start(brief(json!({ "outcome": "Source." })), key()).await;
    assert_eq!(answer["route"]["engine"], "alpha", "{answer}");
    let id = answer["task"].as_str().unwrap();
    assert!(
        route_row(&w, id).body["classes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn the_dry_run_agrees_with_the_start() {
    let w = two().await;
    commit_crew(&w.repo, &file(vec![rule("keep", &["src/**"], &["bravo"])]));
    let (answer, error) = w
        .call(
            &w.lead_token,
            "crew_route",
            json!({ "brief": brief(json!({})) }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["decision"]["engine"], "bravo");
    let tagged = brief(json!({ "engine": { "id": "alpha", "assigned_by": "lead" } }));
    let (answer, _) = w
        .call(&w.lead_token, "crew_route", json!({ "brief": tagged }))
        .await;
    assert_eq!(answer["routed"], false);
    assert!(
        answer["refusal"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Blocked by rule: keep")
    );
}
