use super::*;

const MAX_OFFLINE_UPDATES: usize = 8;
const REPEATS: usize = 2;

/// Each trial restarts from the same persisted state. The synthetic client
/// receives updates while connected and otherwise restarts from its stale cache.
fn replay(fixture: &Fixture, offline_updates: usize) -> Setting {
    let initial = Snapshot::ResolvedOnly {
        resolved: fixture.initial_default,
    };
    let saved = if offline_updates == 0 {
        Snapshot::ResolvedOnly {
            resolved: fixture.future_default,
        }
    } else {
        initial
    };
    // Restart discards the live policy. The only input is the stored row.
    super::rehearse::read(saved, fixture.initial_default)
}

pub(super) fn probe(fixture: Fixture) -> Value {
    sweep(&fixture, MAX_OFFLINE_UPDATES, |count| {
        replay(&fixture, count)
    })
}

fn sweep(fixture: &Fixture, limit: usize, mut execute: impl FnMut(usize) -> Setting) -> Value {
    let mut attempts = Vec::new();
    let mut first_failure = None;
    let mut classification = "limitReached";
    let mut last = 0;
    for count in 0..=limit.min(MAX_OFFLINE_UPDATES) {
        last = count;
        let observations: [Setting; REPEATS] = std::array::from_fn(|_| execute(count));
        attempts.push(json!({"offlineUpdates":count, "observations":observations, "expected":fixture.future_default}));
        if observations
            .iter()
            .any(|&value| value != fixture.future_default)
        {
            first_failure = Some(count);
            classification = if observations[0] == observations[1] {
                "reproduced"
            } else {
                "intermittent"
            };
            break;
        }
    }
    json!({
        "outcome":if classification == "reproduced" { "completed" } else { "inconclusive" },
        "reason":match classification {
            "reproduced" => "Two fresh trials returned the same stale value after restart.",
            "intermittent" => "The fresh trials disagreed. The failure is intermittent.",
            _ => "The bounded trials found no failure. This does not prove reliability."
        },
        "testedRange":[0,last], "maxOfflineUpdates":limit.min(MAX_OFFLINE_UPDATES), "firstFailure":first_failure,
        "attempts":attempts, "classification":classification,
        "assumption":"A restarted offline client immediately sees a changed organization default.",
        "replay":{"initial":fixture.initial_default,"changedTo":fixture.future_default,"missedUpdates":first_failure,
            "steps":["Reset local data","Disconnect before the update","Change the policy","Restart from cache","Read the setting"]}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intermittent_trials_and_exhausted_ranges_are_inconclusive() {
        let fixture = Fixture::theme();
        let mut observations = [Setting::Light, Setting::Dark].into_iter();
        let intermittent = sweep(&fixture, 3, |_| observations.next().unwrap());
        assert_eq!(intermittent["classification"], "intermittent");
        assert_eq!(intermittent["outcome"], "inconclusive");
        let clean = sweep(&fixture, usize::MAX, |_| Setting::Light);
        assert_eq!(clean["testedRange"], json!([0, MAX_OFFLINE_UPDATES]));
        assert_eq!(clean["classification"], "limitReached");
        assert!(clean["firstFailure"].is_null());
    }
}
