//! A bounded replay of two histories in a supplied model. Only a witnessed
//! collision in complete, restarted state can open a product decision.
//! This does not infer a storage model from an arbitrary repository.
use std::time::{Duration, Instant};

mod model;
pub use model::{
    Action, Behavior, Domain, Fixture, Outcome, Pair, Replay, Report, Rule, Snapshot, Storage,
    Value,
};

#[cfg(test)]
mod pilot;
#[cfg(test)]
mod tests;

const MAX_HISTORIES: usize = 16;
const MAX_DURATION: Duration = Duration::from_secs(60);

/// No provider calls, subprocesses or disk writes. A history starts at reset,
/// is saved once at its end, then reads from the snapshot alone after restart.
pub fn run(fixture: &Fixture) -> Report {
    let start = Instant::now();
    search(fixture, || start.elapsed() >= MAX_DURATION)
}

fn search(fixture: &Fixture, expired: impl Fn() -> bool) -> Report {
    let incomplete = |reason: &str, histories_examined| Report {
        outcome: Outcome::Inconclusive,
        reason: reason.to_owned(),
        histories_examined,
        pair: None,
        legacy_ambiguous: fixture.has_legacy_rows,
    };
    if fixture.initial_default.domain() != fixture.domain
        || fixture.future_default.domain() != fixture.domain
        || fixture.initial_default == fixture.future_default
    {
        return incomplete("The event must change a default within this setting.", 0);
    }
    if fixture.storage == Storage::Incomplete {
        return incomplete("A persistent source is inaccessible after restart.", 0);
    }
    if fixture.actions.is_empty() {
        return incomplete("No actions were available to replay.", 0);
    }

    // Breadth-first, in the declared action order. The smallest pair is chosen
    // only after checking the entire search for truncation or missing evidence.
    let actions = &fixture.actions;
    let histories = std::iter::once(vec![])
        .chain(actions.iter().map(|&action| vec![action]))
        .chain(
            actions
                .iter()
                .flat_map(|&first| actions.iter().map(move |&second| vec![first, second])),
        );
    let mut observed = Vec::with_capacity(MAX_HISTORIES);
    for history in histories {
        if expired() {
            return incomplete("The local replay timed out.", observed.len());
        }
        if observed.len() == MAX_HISTORIES {
            return incomplete(
                "The 16-history limit interrupted the search.",
                observed.len(),
            );
        }
        let Some(replay) = fixture.replay(history) else {
            return incomplete(
                "The candidate reads an unavailable override field.",
                observed.len(),
            );
        };
        observed.push(replay);
    }

    let pair = observed
        .iter()
        .enumerate()
        .flat_map(|(i, first)| observed[i + 1..].iter().map(move |second| (first, second)))
        .filter(|(a, b)| a.before == b.before && a.explicit_wins != b.explicit_wins)
        .min_by_key(|(a, b)| {
            (
                a.persisted != b.persisted,
                a.actions.len() + b.actions.len(),
            )
        })
        .map(|(a, b)| Pair {
            first: a.clone(),
            second: b.clone(),
        });
    if expired() {
        return incomplete("The local replay timed out.", observed.len());
    }

    let (outcome, reason) = if let Some(rule) = fixture.settled_policy {
        let regression = observed
            .iter()
            .find(|replay| replay.actual != replay.required(rule));
        if let Some(failure) = regression {
            return Report {
                outcome: Outcome::Regression,
                reason: format!(
                    "After {:?}, the candidate returned {:?}. The agreed rule requires {:?}.",
                    failure.actions,
                    failure.actual,
                    failure.required(rule)
                ),
                pair,
                histories_examined: observed.len(),
                legacy_ambiguous: fixture.has_legacy_rows,
            };
        }
        (
            Outcome::Settled,
            "All replayed histories satisfy the agreed rule.",
        )
    } else {
        let Some(witness) = &pair else {
            return incomplete(
                "No histories with conflicting outcomes were found within two actions.",
                observed.len(),
            );
        };
        if witness.first.persisted == witness.second.persisted {
            (
                Outcome::Decision,
                "Saving only the resolved value erases whether the person chose it. Should an explicit choice survive a change to the default?",
            )
        } else {
            (
                Outcome::Preserved,
                "The persistent state distinguishes the histories after restart.",
            )
        }
    };

    Report {
        outcome,
        pair,
        reason: reason.to_owned(),
        histories_examined: observed.len(),
        legacy_ambiguous: fixture.has_legacy_rows,
    }
}

impl Fixture {
    fn replay(&self, actions: Vec<Action>) -> Option<Replay> {
        let mut choice = None;
        for action in &actions {
            choice = match action {
                Action::ChooseInitial => Some(self.initial_default),
                Action::ChooseAlternative => Some(self.future_default),
                Action::Inherit => None,
                Action::Save => choice,
            };
        }
        let resolved = choice.unwrap_or(self.initial_default);
        let persisted = match self.storage {
            Storage::ResolvedOnly => Snapshot::ResolvedOnly { resolved },
            Storage::ResolvedAndOverride => Snapshot::ResolvedAndOverride { resolved, choice },
            Storage::ResolvedAndSource => Snapshot::ResolvedAndSource {
                resolved,
                explicit: choice.is_some(),
            },
            Storage::Incomplete => return None,
        };
        // Only the policy predictions below see pre-save intent.
        let actual = persisted.restart(self.behavior, self.future_default)?;
        Some(Replay {
            actions,
            before: resolved,
            persisted,
            actual,
            explicit_wins: choice.unwrap_or(self.future_default),
            current_default_wins: self.future_default,
        })
    }
}

impl Snapshot {
    fn restart(self, behavior: Behavior, default: Value) -> Option<Value> {
        match behavior {
            Behavior::FollowDefault => Some(default),
            Behavior::KeepSaved => match self {
                Self::ResolvedOnly { resolved }
                | Self::ResolvedAndOverride { resolved, .. }
                | Self::ResolvedAndSource { resolved, .. } => Some(resolved),
            },
            Behavior::UseOverride => match self {
                Self::ResolvedOnly { .. } => None,
                Self::ResolvedAndOverride { choice, .. } => Some(choice.unwrap_or(default)),
                Self::ResolvedAndSource { resolved, explicit } => {
                    Some(if explicit { resolved } else { default })
                }
            },
        }
    }
}

impl Replay {
    fn required(&self, rule: Rule) -> Value {
        match rule {
            Rule::ExplicitWins => self.explicit_wins,
            Rule::CurrentDefaultWins => self.current_default_wins,
        }
    }
}
