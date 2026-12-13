use super::*;

/// A lock updates the effective value in the saved row. Whether removing the
/// lock can recover the old choice depends on what else the frozen row stores.
fn lock(snapshot: Snapshot, policy: Setting) -> Snapshot {
    match snapshot {
        Snapshot::ResolvedOnly { .. } => Snapshot::ResolvedOnly { resolved: policy },
        Snapshot::ResolvedAndOverride { choice, .. } => Snapshot::ResolvedAndOverride {
            resolved: policy,
            choice,
        },
        Snapshot::ResolvedAndSource { explicit, .. } => Snapshot::ResolvedAndSource {
            resolved: policy,
            explicit,
        },
    }
}

pub(super) fn read(snapshot: Snapshot, default: Setting) -> Setting {
    match snapshot {
        Snapshot::ResolvedOnly { resolved } => resolved,
        Snapshot::ResolvedAndOverride { choice, .. } => choice.unwrap_or(default),
        Snapshot::ResolvedAndSource { resolved, explicit } => {
            if explicit {
                resolved
            } else {
                default
            }
        }
    }
}

// The second worker operates only on serialized rows and executes the exact
// restricted patch shown in the report. This also checks the typed worker
// against field-name drift without starting another engine.
fn replay_patch(before: Snapshot, operations: &[Value]) -> Option<Snapshot> {
    let mut row = serde_json::to_value(before).ok()?;
    for op in operations {
        match (op["op"].as_str()?, op["path"].as_str()?) {
            ("add", "/policyLocked") => row["policyLocked"] = op["value"].clone(),
            ("replace", "/resolved") if row["policyLocked"] == true => {
                row["resolved"] = op["value"].clone();
            }
            ("remove", "/policyLocked") => {
                row.as_object_mut()?.remove("policyLocked")?;
            }
            _ => return None,
        }
    }
    serde_json::from_value(row).ok()
}

fn trial(
    worker: &str,
    before: Snapshot,
    policy: Setting,
    expected: Setting,
    operations: &[Value],
) -> Value {
    let start = Instant::now();
    let persisted = if worker == "localA" {
        Some(lock(before, policy))
    } else {
        replay_patch(before, operations)
    };
    let restored = persisted.map(|snapshot| read(snapshot, policy));
    json!({
        "worker":worker, "before":before, "locked":persisted,
        "restored":restored, "expected":expected, "passed":restored == Some(expected),
        "elapsedMicros":start.elapsed().as_micros()
    })
}

fn restored_choice(first: &Value, second: &Value) -> Option<bool> {
    if first["restored"].is_null()
        || first["locked"].is_null()
        || first["restored"] != second["restored"]
        || first["locked"] != second["locked"]
        || first["passed"] != second["passed"]
    {
        return None;
    }
    first["passed"].as_bool()
}

fn freeze(mut fixture: Fixture, storage: Storage) -> Fixture {
    fixture.storage = storage;
    fixture.behavior = Behavior::UseOverride;
    fixture.settled_policy = Some(Rule::ExplicitWins);
    fixture
}

pub(super) fn compare(fixture: Fixture) -> Value {
    // Freeze both candidates before applying the same follow-up. Workers are
    // independent local model executions, with no model or checkout access.
    let frozen = [
        freeze(fixture.clone(), Storage::ResolvedAndOverride),
        freeze(fixture, Storage::ResolvedAndSource),
    ];
    let mut candidates = Vec::new();
    let mut consistent = true;
    for (index, candidate) in frozen.iter().enumerate() {
        let name = if index == 0 {
            "Separate override"
        } else {
            "Source flag"
        };
        let baseline = paradox::run(candidate);
        let Some(explicit) = baseline
            .pair
            .as_ref()
            .and_then(|pair| {
                [&pair.first, &pair.second]
                    .into_iter()
                    .find(|item| item.explicit_wins != candidate.future_default)
            })
            .filter(|_| baseline.outcome == Outcome::Settled)
        else {
            candidates.push(json!({"name":name, "baseline":baseline, "excluded":true}));
            consistent = false;
            continue;
        };
        let operations = [
            json!({"op":"add","path":"/policyLocked","value":true}),
            json!({"op":"replace","path":"/resolved","value":candidate.future_default}),
            json!({"op":"remove","path":"/policyLocked"}),
        ];
        let mut trials = Vec::new();
        for worker in if index == 0 {
            ["localA", "localB"]
        } else {
            ["localB", "localA"]
        } {
            trials.push(trial(
                worker,
                explicit.persisted,
                candidate.future_default,
                explicit.explicit_wins,
                &operations,
            ));
        }
        let restored = restored_choice(&trials[0], &trials[1]);
        consistent &= restored.is_some();
        candidates.push(json!({
            "name":name, "baseline":baseline, "excluded":false, "trials":trials,
            "restoredChoice":restored,
            "patch":{
                "target":"synthetic settings row",
                "operations":operations,
                "input":explicit.persisted,
                "interfaces":["save","read after restart","unlock"],
                "storage":candidate.storage
            },
            "failedChecks":if restored == Some(false) { vec!["restore explicit choice after unlock"] } else { vec![] },
        }));
    }
    json!({
        "outcome":if consistent { "completed" } else { "inconclusive" },
        "reason":if consistent { "Both local replays agreed for each candidate. Inspect the restored value after removing the lock." }
            else { "A candidate failed the baseline or the two local replays disagreed." },
        "followUp":"Enforce the new default, restart and remove the lock.",
        "candidates":candidates, "consistent":consistent,
        "workers":{"localA":"Typed snapshot", "localB":"Serialized patch replay"}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disagreement_or_missing_replay_leaves_the_result_unknown() {
        let first = json!({"locked":{"resolved":"light"},"restored":"dark","passed":true});
        let second = json!({"locked":{"resolved":"light"},"restored":"light","passed":false});
        assert_eq!(restored_choice(&first, &second), None);
        assert_eq!(restored_choice(&first, &Value::Null), None);
        assert_eq!(restored_choice(&Value::Null, &Value::Null), None);
    }
}
