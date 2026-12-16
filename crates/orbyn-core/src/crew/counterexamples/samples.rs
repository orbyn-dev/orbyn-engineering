//! Closed-shape validation for runner observations, shared by single runs and comparisons.

use orbyn_contracts::{CounterexampleSample, CounterexampleScenario};

/// Runner samples may name only scenario item keys and known frame phases. A malformed or
/// modified runner observation is refused before judging or persisting anything, so raw observer,
/// DOM or repository text never reaches a report, question, decision or thread event.
pub(super) fn validate_samples(
    scenario: &CounterexampleScenario,
    samples: &[CounterexampleSample],
) -> std::result::Result<(), &'static str> {
    let keys: Vec<&str> = scenario
        .spec
        .items
        .iter()
        .map(|item| item.key.as_str())
        .collect();
    let known_phase = |phase: &str| {
        matches!(
            phase,
            "idle" | "loading" | "settling" | "switching" | "settled"
        )
    };
    let malformed = samples.iter().any(|sample| {
        !known_phase(&sample.phase)
            || sample
                .actions
                .iter()
                .any(|key| !keys.contains(&key.as_str()))
            || [
                sample.selected.as_deref(),
                sample.detail.as_deref(),
                sample.body.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(|key| !keys.contains(&key))
    });
    if malformed {
        Err("The runner reported an item or phase that is not part of the scenario.")
    } else {
        Ok(())
    }
}
