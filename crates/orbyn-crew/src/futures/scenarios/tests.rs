use super::*;
use FuturesBehavior::{ExplicitOverride, FollowPolicy, ImmediatePolicy, OfflineAccess};
use FuturesFixture::{Notifications, Permissions, Theme};

#[test]
fn rehearsal_compares_the_same_lock_across_both_assignments() {
    for fixture in [Theme, Notifications, Permissions] {
        let report = run(&FuturesOperation::Rehearse { fixture }).unwrap();
        assert_eq!(report["outcome"], "completed");
        let a = &report["candidates"][0];
        let b = &report["candidates"][1];
        assert_eq!(a["baseline"]["outcome"], "settled");
        assert_eq!(b["baseline"]["outcome"], "settled");
        assert_eq!(a["trials"][0]["worker"], b["trials"][1]["worker"]);
        assert_ne!(a["trials"][0]["worker"], a["trials"][1]["worker"]);
        for index in 0..2 {
            assert_eq!(a["trials"][index]["passed"], true);
            assert_eq!(b["trials"][index]["passed"], false);
            assert_eq!(
                a["trials"][index]["expected"],
                b["trials"][index]["expected"]
            );
        }
        assert_eq!(report["providerCalls"], 0);
        assert_eq!(a["restoredChoice"], true);
        assert_eq!(b["restoredChoice"], false);
        for candidate in [a, b] {
            assert!(candidate.get("migrationRequired").is_none());
            let bytes = serde_json::to_vec(&candidate["patch"]).unwrap();
            let patch: Value = serde_json::from_slice(&bytes).unwrap();
            let mut row = patch["input"].clone();
            for op in patch["operations"].as_array().unwrap() {
                let path = op["path"].as_str().unwrap();
                match op["op"].as_str().unwrap() {
                    "add" => row[path.strip_prefix('/').unwrap()] = op["value"].clone(),
                    "replace" => *row.pointer_mut(path).unwrap() = op["value"].clone(),
                    "remove" => {
                        row.as_object_mut()
                            .unwrap()
                            .remove(path.strip_prefix('/').unwrap())
                            .unwrap();
                    }
                    _ => panic!("Unexpected patch operation"),
                }
            }
            for trial in candidate["trials"].as_array().unwrap() {
                assert_eq!(row, trial["locked"]);
            }
        }
    }
}

fn combine(behaviors: Vec<FuturesBehavior>) -> Result<Value, String> {
    run(&FuturesOperation::Combine {
        fixture: Theme,
        behaviors,
    })
}

#[test]
fn independent_examples_are_checked_against_one_combined_candidate() {
    let report = combine(vec![ExplicitOverride, OfflineAccess]).unwrap();
    assert_eq!(report["outcome"], "completed");
    let mut patched = report["patch"]["base"].clone();
    for operation in report["patch"]["operations"].as_array().unwrap() {
        let path = operation["path"].as_str().unwrap();
        *patched.pointer_mut(path).unwrap() = operation["value"].clone();
    }
    assert_eq!(patched, report["patch"]["result"]);
    assert_eq!(report["patch"]["result"]["afterChange"], "dark");
    assert_eq!(report["patch"]["result"]["whileDisconnected"], "dark");
    assert!(report["previews"][0]["whileDisconnected"].is_null());
    assert_eq!(report["previews"][1]["afterChange"], "light");
    assert_eq!(report["checks"].as_array().unwrap().len(), 2);
    assert!(
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|check| check["passed"] == true)
    );
    let alternate = combine(vec![FollowPolicy, ImmediatePolicy]).unwrap();
    assert_eq!(alternate["patch"]["result"]["afterChange"], "light");
    assert!(alternate["patch"]["result"]["whileDisconnected"].is_null());
}

#[test]
fn contradictory_behavior_requests_explain_the_conflict_without_a_patch() {
    for behaviors in [
        vec![OfflineAccess, ImmediatePolicy],
        vec![ExplicitOverride, FollowPolicy],
    ] {
        let report = combine(behaviors).unwrap();
        assert_eq!(report["outcome"], "decision");
        assert!(report["patch"].is_null());
        let examples = &report["counterexample"]["requirements"];
        assert_ne!(examples[0]["expected"], examples[1]["expected"]);
    }
    assert!(combine(vec![ExplicitOverride]).is_err());
    assert!(combine(vec![FollowPolicy, FollowPolicy]).is_err());
}

#[test]
fn offline_restarts_expose_a_minimal_reproducible_failure() {
    for fixture in [Theme, Notifications, Permissions] {
        let report = run(&FuturesOperation::Stress { fixture }).unwrap();
        assert_eq!(report["classification"], "reproduced");
        assert_eq!(report["testedRange"], json!([0, 1]));
        assert_eq!(report["firstFailure"], 1);
        let first = &report["attempts"][0];
        let second = &report["attempts"][1];
        assert_eq!(first["observations"][0], first["expected"]);
        assert_eq!(second["observations"][0], second["observations"][1]);
        assert_ne!(second["observations"][0], second["expected"]);
    }
}

#[test]
fn paradox_uses_its_own_executor() {
    assert!(run(&FuturesOperation::Paradox { fixture: Theme }).is_err());
}
