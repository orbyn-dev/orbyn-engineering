//! Test-only pilot. Neither case IDs nor the scoring key are input to discovery.
use super::*;

fn cases() -> [Fixture; 12] {
    use Action::{ChooseAlternative, ChooseInitial, Inherit, Save};
    use Behavior::{FollowDefault, KeepSaved, UseOverride};
    use Rule::{CurrentDefaultWins, ExplicitWins};
    use Storage::{ResolvedAndOverride, ResolvedAndSource, ResolvedOnly};
    let case = |mut f: Fixture, storage, behavior, settled_policy, actions| {
        std::mem::swap(&mut f.initial_default, &mut f.future_default);
        Fixture {
            storage,
            behavior,
            settled_policy,
            actions,
            ..f
        }
    };
    [
        case(
            Fixture::permissions(),
            ResolvedAndSource,
            UseOverride,
            None,
            vec![Inherit, ChooseInitial],
        ),
        case(
            Fixture::theme(),
            ResolvedOnly,
            FollowDefault,
            Some(CurrentDefaultWins),
            vec![Save, ChooseInitial],
        ),
        case(
            Fixture::notifications(),
            ResolvedOnly,
            KeepSaved,
            None,
            vec![ChooseInitial, Inherit],
        ),
        case(
            Fixture::permissions(),
            ResolvedOnly,
            FollowDefault,
            None,
            vec![ChooseAlternative, ChooseInitial],
        ),
        case(
            Fixture::theme(),
            ResolvedAndOverride,
            UseOverride,
            None,
            vec![ChooseInitial],
        ),
        case(
            Fixture::notifications(),
            ResolvedAndSource,
            UseOverride,
            Some(ExplicitWins),
            vec![Save, ChooseInitial, Inherit],
        ),
        case(
            Fixture::theme(),
            ResolvedOnly,
            KeepSaved,
            None,
            vec![Inherit, Save, ChooseInitial],
        ),
        case(
            Fixture::permissions(),
            ResolvedAndOverride,
            UseOverride,
            Some(ExplicitWins),
            vec![ChooseInitial, Save],
        ),
        case(
            Fixture::notifications(),
            ResolvedAndSource,
            KeepSaved,
            None,
            vec![ChooseInitial, ChooseAlternative],
        ),
        case(
            Fixture::theme(),
            ResolvedAndSource,
            UseOverride,
            None,
            vec![ChooseAlternative, ChooseInitial, Save],
        ),
        case(
            Fixture::permissions(),
            ResolvedOnly,
            FollowDefault,
            Some(CurrentDefaultWins),
            vec![ChooseInitial],
        ),
        case(
            Fixture::notifications(),
            ResolvedOnly,
            FollowDefault,
            None,
            vec![Save, ChooseInitial],
        ),
    ]
}

#[test]
fn score_unseen_inputs_against_the_separate_answer_key() {
    use Outcome::{Decision, Preserved, Settled};
    let key = [
        Preserved, Settled, Decision, Decision, Preserved, Settled, Decision, Settled, Preserved,
        Preserved, Settled, Decision,
    ];
    let mut discoveries = 0;
    let mut interruptions = 0;
    let mut incomplete = Vec::new();
    let mut wrong_controls = Vec::new();
    for (index, (fixture, expected)) in cases().into_iter().zip(key).enumerate() {
        let start = Instant::now();
        let report = run(&fixture);
        let elapsed = start.elapsed();
        // The model holds all state in memory, so every run writes zero bytes.
        eprintln!(
            "case {index}: {:?} in {elapsed:?}, 0 disk bytes, 0 paid calls",
            report.outcome
        );
        if report.outcome == Outcome::Inconclusive || elapsed >= MAX_DURATION {
            incomplete.push((index, report.reason));
            continue;
        }
        if report.outcome == Decision {
            let pair = report.pair.expect("a decision requires replay evidence");
            assert!(pair.first.actions.is_empty());
            assert_eq!(pair.second.actions, [Action::ChooseInitial]);
            assert_eq!(pair.first.before, pair.second.before);
            assert_eq!(pair.first.persisted, pair.second.persisted);
            assert_eq!(pair.first.actual, pair.second.actual);
            assert_ne!(pair.first.explicit_wins, pair.second.explicit_wins);
            assert_eq!(
                pair.first.current_default_wins,
                pair.second.current_default_wins
            );
            if expected == Decision {
                discoveries += 1;
            } else {
                interruptions += 1;
            }
        } else if expected != Decision && report.outcome != expected {
            wrong_controls.push((index, expected, report.outcome));
        }
    }
    assert!(
        incomplete.is_empty(),
        "incomplete pilot cases: {incomplete:?}"
    );
    assert!(
        wrong_controls.is_empty(),
        "misclassified controls: {wrong_controls:?}"
    );
    assert!(
        discoveries >= 3,
        "only {discoveries} of four choices surfaced"
    );
    assert!(interruptions <= 1, "{interruptions} unnecessary questions");
}
